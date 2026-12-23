//! The machine's memory and the seats (docs/testbed.md, 「Memory」): what a command holding a seat takes,
//! its peak measured while it holds it, kept by its repository and command and read back as what its next run
//! is expected to take; and whether the machine can start one more beside what the running ones still have to
//! take.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use crate::declaration::Repository;
use crate::digest::digest_of;
use crate::memory::{machine_available_bytes, proc_number};
use crate::policy::lanes::LANES;
use crate::queue::{QueueTicket, queue_tickets};
use crate::turn::{Env, Lane, TurnEntry, descendants_of, lock_path, seat_free_bytes};
use crate::verb::data_root_of;

/// The file keeping the last peaks of one command in one repository, whatever checkout it ran in.
#[derive(Debug)]
pub struct PeakRecord {
  file: PathBuf,
}

impl PeakRecord {
  /// The record of `command` run in `checkout`, under the data root `env` names; none where `env` names no
  /// data root or the checkout's declaration does not read.
  pub fn of(env: &Env, checkout: &str, command: &str) -> Option<Self> {
    let root = data_root_of(env).ok()?;
    let repository = Repository::read(Path::new(checkout)).ok()?.name();
    let key = digest_of(format!("{repository}\0{command}").as_bytes()).ok()?.sha256;

    Some(Self {
      file: root.join("testbed/memory-peaks").join(key),
    })
  }

  /// The bytes the command's next run is expected to take: the largest peak kept, none before the first.
  pub fn expected_bytes(&self) -> Option<u64> {
    self.peaks().into_iter().max()
  }

  // A record that does not read is no record.
  fn peaks(&self) -> Vec<u64> {
    std::fs::read_to_string(&self.file)
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default()
  }

  /// A run's peak kept, the oldest past the policy's count let go, and the records no run has written for the
  /// policy's days taken away.
  pub fn keep(&self, peak: u64) {
    static WRITES: AtomicU64 = AtomicU64::new(0);

    let Some(dir) = self.file.parent() else { return };
    let mut peaks = self.peaks();

    peaks.push(peak);

    let past = peaks.len().saturating_sub(LANES.memory_gate.kept_peaks);
    let written = dir.join(format!(".{}-{}", std::process::id(), WRITES.fetch_add(1, Ordering::Relaxed)));
    let text = serde_json::json!(peaks[past..]).to_string();

    // What the record says is for the runs after this one; a command never fails over it.
    let _ = std::fs::create_dir_all(dir)
      .and_then(|()| std::fs::write(&written, text))
      .and_then(|()| std::fs::rename(&written, &self.file));

    prune(dir, SystemTime::now());
  }
}

fn prune(dir: &Path, now: SystemTime) {
  let keep = Duration::from_secs(LANES.memory_gate.keep_days * 24 * 60 * 60);

  for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
    let old = entry
      .metadata()
      .and_then(|meta| meta.modified())
      .ok()
      .and_then(|modified| now.duration_since(modified).ok())
      .is_some_and(|age| age > keep);

    // Taken by another run's prune between the listing and the look, where it fails.
    if old {
      let _ = std::fs::remove_file(entry.path());
    }
  }
}

// The seats this process holds now.
static SEATS_HELD: AtomicUsize = AtomicUsize::new(0);

/// One seat's measuring, from the seat taken until it is dropped, when the peak seen is kept. It counts the
/// seat among this process's own whether or not there is a record to keep.
pub(crate) struct Measuring {
  watch: Option<(mpsc::Sender<()>, JoinHandle<()>)>,
}

impl Measuring {
  /// Started on the thread that took the seat, which starts the command.
  pub(crate) fn start(record: Option<PeakRecord>) -> Self {
    SEATS_HELD.fetch_add(1, Ordering::Relaxed);

    // SAFETY: asks for the calling thread's own number.
    let thread = unsafe { libc::gettid() };
    let watch = record.map(|record| {
      let (stop, stopped) = mpsc::channel::<()>();
      let watcher = std::thread::spawn(move || {
        let look = Duration::from_secs(LANES.memory_gate.look_seconds);
        let mut peak = None;

        loop {
          let ended = stopped.recv_timeout(look) != Err(RecvTimeoutError::Timeout);

          peak = peak.max(held_bytes(thread));

          if ended {
            break;
          }
        }

        if let Some(peak) = peak {
          record.keep(peak);
        }
      });

      (stop, watcher)
    });

    Self { watch }
  }
}

impl Drop for Measuring {
  fn drop(&mut self) {
    if let Some((stop, watcher)) = self.watch.take() {
      drop(stop);
      // A watcher that panicked has said so, and leaves no peak.
      let _ = watcher.join();
    }

    SEATS_HELD.fetch_sub(1, Ordering::Relaxed);
  }
}

// What the seat taken on `thread` holds now: this process's whole tree where it holds one seat, and only what
// that thread started where it holds more. None while no command stands under it.
fn held_bytes(thread: libc::pid_t) -> Option<u64> {
  let me = i64::from(std::process::id());
  let alone = SEATS_HELD.load(Ordering::Relaxed) <= 1;
  let below = if alone { descendants_of(me) } else { started_by(me, thread) };
  let under: u64 = below.into_iter().map(|pid| process_bytes(pid, &HELD_FIELDS)).sum();

  (under > 0).then(|| under + if alone { process_bytes(me, &HELD_FIELDS) } else { 0 })
}

// The processes a thread of `pid` started, and every process under them.
fn started_by(pid: i64, thread: libc::pid_t) -> Vec<i64> {
  std::fs::read_to_string(format!("/proc/{pid}/task/{thread}/children"))
    .unwrap_or_default()
    .split_whitespace()
    .filter_map(|word| word.parse::<i64>().ok())
    .flat_map(|child| std::iter::once(child).chain(descendants_of(child)))
    .collect()
}

// A process's own memory, resident or swapped out, and resident alone.
const HELD_FIELDS: [&str; 2] = ["RssAnon", "VmSwap"];
const RESIDENT_FIELDS: [&str; 1] = ["RssAnon"];

// What these lines of a process's status come to; nothing for one that has gone.
fn process_bytes(pid: i64, fields: &[&str]) -> u64 {
  let status = PathBuf::from(format!("/proc/{pid}/status"));
  let kilobytes: u64 = fields.iter().filter_map(|name| proc_number(&status, name)).sum();

  kilobytes * 1024
}

/// What the gate reads before a command takes a seat.
#[derive(Clone, Copy, Debug)]
pub struct Readings {
  /// What a command beside a running one is taken to need at least; nothing turns the gate off.
  pub floor: u64,
  /// The caller is a deployment's.
  pub front: bool,
  /// Another lane's first waiter asked ahead of this one and has a seat free there.
  pub yields: bool,
  /// A command holds a seat, in any lane.
  pub held: bool,
  /// The share of the last ten seconds, in percent, some task stood stalled on memory.
  pub pressure: Option<f64>,
  pub available: Option<u64>,
  /// What the running commands still have to take.
  pub remaining: u64,
  /// What the caller's command is expected to take, where it has been measured.
  pub expected: Option<u64>,
}

/// Whether a command starts now, and why it waits where it does not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Verdict {
  #[default]
  Start,
  Yield,
  Thrashing {
    percent: f64,
  },
  Short {
    available: u64,
    remaining: u64,
    needed: u64,
  },
}

/// The gate's rules in their order (docs/testbed.md, 「Memory」); a reading the machine does not give keeps
/// nobody out.
pub fn judge(readings: &Readings) -> Verdict {
  if readings.floor == 0 || readings.front {
    return Verdict::Start;
  }

  if readings.yields {
    return Verdict::Yield;
  }

  if !readings.held {
    return Verdict::Start;
  }

  if let Some(percent) = readings
    .pressure
    .filter(|percent| *percent >= LANES.memory_gate.thrashing_percent as f64)
  {
    return Verdict::Thrashing { percent };
  }

  let needed = readings.expected.unwrap_or(0).max(readings.floor);

  match readings.available {
    Some(available) if available.saturating_sub(readings.remaining) < needed => Verdict::Short {
      available,
      remaining: readings.remaining,
      needed,
    },
    _ => Verdict::Start,
  }
}

/// What one process's seats still have to take: the sum of what their commands are expected to take, a
/// command never measured taken as `floor`, less what its tree holds resident. Swapped out memory is wanted
/// back, so it is still to take.
pub fn still_to_take(expected: &[Option<u64>], resident: u64, floor: u64) -> u64 {
  expected
    .iter()
    .fold(0u64, |sum, one| sum.saturating_add(one.unwrap_or(floor)))
    .saturating_sub(resident)
}

/// The caller a seat is judged for: its lane, the lock it was handed in place of the lanes' own, and its
/// entry.
pub(crate) struct Caller<'a> {
  pub env: &'a Env,
  pub lane: Lane,
  pub path: Option<&'a Path>,
  pub entry: &'a TurnEntry,
}

impl Caller<'_> {
  /// The verdict on the machine as it stands now, over the queues of both lanes, or of the caller's own lock
  /// alone where it was handed one.
  pub(crate) fn verdict(&self) -> Verdict {
    let floor = seat_free_bytes(self.env);
    let mut readings = Readings {
      floor,
      front: self.entry.front,
      yields: false,
      held: false,
      pressure: None,
      available: None,
      remaining: 0,
      expected: self.entry.expected_bytes,
    };

    if floor == 0 || readings.front {
      return judge(&readings);
    }

    let lanes = match self.path {
      Some(path) => vec![(self.lane, path.to_path_buf())],
      None => Lane::ALL.map(|lane| (lane, lock_path(self.env, lane))).to_vec(),
    };
    let mut seated: BTreeMap<i64, Vec<Option<u64>>> = BTreeMap::new();

    for (lane, path) in lanes {
      let tickets = queue_tickets(&path);

      for ticket in tickets.iter().filter(|ticket| ticket.seated) {
        let expected = entry_of(ticket).and_then(|entry| entry.expected_bytes);

        seated.entry(ticket.pid).or_default().push(expected);
      }

      readings.yields |= lane != self.lane && self.gives_way(lane, &tickets);
    }

    readings.held = !seated.is_empty();
    readings.pressure = memory_pressure();
    readings.available = machine_available_bytes();
    readings.remaining = seated.iter().fold(0u64, |sum, (pid, expected)| {
      let resident = std::iter::once(*pid)
        .chain(descendants_of(*pid))
        .map(|pid| process_bytes(pid, &RESIDENT_FIELDS))
        .sum();

      sum.saturating_add(still_to_take(expected, resident, floor))
    });

    judge(&readings)
  }

  // Whether the first waiter of another lane stands ahead of this caller and has a seat free there: a
  // deployment ahead of a caller standing next, that one ahead of the rest, each in the order they asked. The
  // first deployment seated is in the deployment's own seat, so it fills none of the lane's.
  fn gives_way(&self, lane: Lane, tickets: &[QueueTicket]) -> bool {
    let Some(first) = tickets.iter().find(|ticket| !ticket.seated) else { return false };
    let Some(entry) = entry_of(first) else { return false };
    let seated = tickets.iter().filter(|ticket| ticket.seated);
    let filled = seated.clone().count() - usize::from(seated.clone().any(|ticket| ticket.front));
    let rank = |front: bool, next: bool| {
      if front {
        0
      } else if next {
        1
      } else {
        2
      }
    };
    // The lanes' own order settles two takers of one moment, so never both give way.
    let theirs = (rank(first.front, first.next), entry.asked, first.pid, lane as usize);
    let mine = (
      rank(self.entry.front, self.entry.next),
      self.entry.asked,
      self.entry.pid,
      self.lane as usize,
    );

    theirs < mine && filled < lane.seats(self.env)
  }
}

// The entry a ticket stands under; none for a taker outside the testbed, which names itself in words.
fn entry_of(ticket: &QueueTicket) -> Option<TurnEntry> {
  serde_json::from_str(&ticket.holder).ok()
}

// The `some avg10` of the kernel's memory pressure, a line of `name=value` words no library of ours reads.
fn memory_pressure() -> Option<f64> {
  std::fs::read_to_string("/proc/pressure/memory")
    .ok()?
    .lines()
    .find_map(|line| line.strip_prefix("some "))?
    .split(' ')
    .find_map(|word| word.strip_prefix("avg10="))?
    .parse()
    .ok()
}
