//! The machine's memory and the seats (docs/testbed.md, 「Memory」): what a command holding a seat takes,
//! its peak measured while it holds it, kept by its repository, folder and command and read back as what its next run
//! is expected to take, lowered to what it took once its tests had started as soon as they start again; and
//! whether the machine can start one more beside what the running ones still have to
//! take.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::command_record::{CommandKey, keep_record};
use crate::languages::LANGUAGES;
use crate::memory::{CGROUP_ROOT, machine_available_bytes, proc_number};
use crate::over_line::{moved_into, wide_full};
use crate::policy::lanes::LANES;
use crate::queue::{QueueTicket, queue_tickets, reword_ticket};
use crate::turn::{
  Env, Lane, Line, OWN_LINE, TurnEntry, descendants_short_of, lane_seats_held, lines, seat_free_bytes,
};

/// The file keeping the last peaks of one command in one folder of a repository, whatever checkout it ran in.
#[derive(Debug)]
pub struct PeakRecord {
  file: PathBuf,
}

impl PeakRecord {
  /// The record of `command` run in `checkout`; none where the command has no key.
  pub fn of(env: &Env, checkout: &str, command: &str) -> Option<Self> {
    CommandKey::of(env, checkout, command).map(|key| Self::keyed(&key))
  }

  /// The record of the peaks `command` run in `checkout` was seen to hold from the start of its tests on.
  pub fn of_tests(env: &Env, checkout: &str, command: &str) -> Option<Self> {
    CommandKey::of(env, checkout, command).map(|key| Self::keyed_tests(&key))
  }

  pub(crate) fn keyed(key: &CommandKey) -> Self {
    Self {
      file: key.file_in("memory-peaks"),
    }
  }

  pub(crate) fn keyed_tests(key: &CommandKey) -> Self {
    Self {
      file: key.file_in("test-peaks"),
    }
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

  /// A run's peak kept, the oldest past the policy's count let go.
  pub fn keep(&self, peak: u64) {
    let mut peaks = self.peaks();

    peaks.push(peak);

    let past = peaks.len().saturating_sub(LANES.memory_gate.kept_peaks);

    keep_record(&self.file, &serde_json::json!(peaks[past..]).to_string(), LANES.memory_gate.keep_days);
  }
}

// The seats this process holds now.
static SEATS_HELD: AtomicUsize = AtomicUsize::new(0);

/// What one seat's measuring keeps: the peaks of the whole run and of its tests, and the seat's ticket where
/// its expectation is lowered once the tests start.
pub(crate) struct Records {
  pub whole: PeakRecord,
  pub tests: PeakRecord,
  pub lowered: Option<PathBuf>,
  /// The lines whose seated holders are measured apart from this seat.
  pub lines: Vec<PathBuf>,
}

/// What a seat's tests have taken, as the looks at it saw them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TestsTook {
  pub seconds: f64,
  /// The largest held once the tests were seen; none where no look saw them.
  pub bytes: Option<u64>,
}

/// What the looks at a seat saw of its tests. What ran before them, a build, counts in neither figure: the time
/// is counted from the last look that saw no test, or from the seat taken.
#[derive(Clone, Copy, Debug)]
pub struct TestSpan {
  quiet: Instant,
  peak: Option<u64>,
}

impl TestSpan {
  pub fn from(taken: Instant) -> Self {
    Self {
      quiet: taken,
      peak: None,
    }
  }

  /// One look at `at`: whether tests run now, and what the seat holds. Tests once seen are taken to run to the
  /// end, so a build after them counts into their peak.
  pub fn look(&mut self, at: Instant, tests: bool, held: u64) {
    if tests || self.peak.is_some() {
      self.peak = Some(self.peak.unwrap_or(0).max(held));
    } else {
      self.quiet = at;
    }
  }

  pub fn seen(&self) -> bool {
    self.peak.is_some()
  }

  pub fn took(&self, at: Instant) -> TestsTook {
    TestsTook {
      seconds: at.saturating_duration_since(self.quiet).as_secs_f64(),
      bytes: self.peak.filter(|peak| *peak > 0),
    }
  }
}

// What the watcher has seen of the seat so far.
struct Seen {
  // The largest sum seen so far, 0 before the first.
  peak: AtomicU64,
  tests: Mutex<TestSpan>,
}

impl Seen {
  fn tests(&self) -> std::sync::MutexGuard<'_, TestSpan> {
    self.tests.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

/// One seat's measuring, from the seat taken until it is dropped, when the peaks seen are kept. It counts the
/// seat among this process's own whether or not there is a record to keep.
pub(crate) struct Measuring {
  watch: Option<(mpsc::Sender<()>, JoinHandle<()>)>,
  seen: Arc<Seen>,
}

impl Measuring {
  /// Started on the thread that took the seat, which starts the command.
  pub(crate) fn start(records: Option<Records>) -> Self {
    SEATS_HELD.fetch_add(1, Ordering::Relaxed);

    // SAFETY: asks for the calling thread's own number.
    let thread = unsafe { libc::gettid() };
    let seen = Arc::new(Seen {
      peak: AtomicU64::new(0),
      tests: Mutex::new(TestSpan::from(Instant::now())),
    });
    let watch = records.map(|records| {
      let seen = Arc::clone(&seen);
      let (stop, stopped) = mpsc::channel::<()>();
      let watcher = std::thread::spawn(move || watch_seat(thread, &records, &seen, &stopped));

      (stop, watcher)
    });

    Self { watch, seen }
  }

  /// What the seat's tests have taken until now; none where the seat is not watched.
  pub(crate) fn tests_took(&self) -> Option<TestsTook> {
    self.watch.as_ref().map(|_| self.seen.tests().took(Instant::now()))
  }

  /// The largest the seat's command was seen to hold; none before a look found one.
  pub(crate) fn peak(&self) -> Option<u64> {
    Some(self.seen.peak.load(Ordering::Relaxed)).filter(|peak| *peak > 0)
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

// Looks at what the seat taken on `thread` holds until told to stop, then keeps the peaks seen.
fn watch_seat(thread: libc::pid_t, records: &Records, seen: &Seen, stopped: &mpsc::Receiver<()>) {
  let look = Duration::from_secs(LANES.memory_gate.look_seconds);

  loop {
    let ended = stopped.recv_timeout(look) != Err(RecvTimeoutError::Timeout);
    let (below, held) = held_processes(thread, &seat_holders(&records.lines));
    let held = held.unwrap_or(0);
    let started = !seen.tests().seen() && below.iter().copied().any(runs_tests);

    if started
      && let Some(ticket) = &records.lowered
      && let Some(expected) = records.tests.expected_bytes()
    {
      lower_expected(ticket, expected);
    }

    seen.tests().look(Instant::now(), started, held);
    // Last, so a peak told means the look that saw it has settled the ticket.
    seen.peak.fetch_max(held, Ordering::Relaxed);

    if ended {
      break;
    }
  }

  let test_peak = seen.tests().peak;

  for (record, peak) in
    [(&records.whole, Some(seen.peak.load(Ordering::Relaxed))), (&records.tests, test_peak)]
  {
    if let Some(peak) = peak.filter(|peak| *peak > 0) {
      record.keep(peak);
    }
  }
}

// The processes of the seat taken on `thread` and what they hold now: this process's whole tree where it holds
// one seat, and only what that thread started where it holds more. No bytes while no command stands under it.
fn held_processes(thread: libc::pid_t, holders: &BTreeSet<i64>) -> (Vec<i64>, Option<u64>) {
  let me = i64::from(std::process::id());
  let alone = SEATS_HELD.load(Ordering::Relaxed) <= 1;
  let below = if alone { descendants_short_of(me, holders) } else { started_by(me, thread, holders) };
  let under: u64 = below.iter().map(|pid| process_bytes(*pid, &HELD_FIELDS)).sum();
  let held = (under > 0).then(|| under + if alone { process_bytes(me, &HELD_FIELDS) } else { 0 });

  (below, held)
}

// Whether a language reads the process as running tests; one gone or not ours to read runs none.
fn runs_tests(pid: i64) -> bool {
  let process = PathBuf::from(format!("/proc/{pid}"));
  let Ok(program) = std::fs::read_link(process.join("exe")) else { return false };
  let words: Vec<String> = std::fs::read(process.join("cmdline"))
    .unwrap_or_default()
    .split(|byte| *byte == 0)
    .map(|word| String::from_utf8_lossy(word).into_owned())
    .collect();

  LANGUAGES.iter().any(|language| language.runs_tests(&program, &words))
}

// A seated ticket's expectation brought down to `bytes` where it stands above; one that does not read is left.
fn lower_expected(ticket: &Path, bytes: u64) {
  let entry = std::fs::read_to_string(ticket)
    .ok()
    .and_then(|text| serde_json::from_str::<TurnEntry>(text.lines().next()?).ok());
  let Some(mut entry) = entry else { return };

  entry.expected_bytes = entry.expected_bytes.map(|expected| expected.min(bytes));

  if let Ok(words) = serde_json::to_string(&entry) {
    reword_ticket(ticket, &words);
  }
}

// The processes holding a seat in any of these lines.
fn seat_holders(lines: &[PathBuf]) -> BTreeSet<i64> {
  lines
    .iter()
    .flat_map(|path| queue_tickets(path))
    .filter(|ticket| ticket.seated)
    .map(|ticket| ticket.pid)
    .collect()
}

// The processes a thread of `pid` started, and every process under them, those in `apart` left out as
// `descendants_short_of` leaves them.
fn started_by(pid: i64, thread: libc::pid_t, apart: &BTreeSet<i64>) -> Vec<i64> {
  std::fs::read_to_string(format!("/proc/{pid}/task/{thread}/children"))
    .unwrap_or_default()
    .split_whitespace()
    .filter_map(|word| word.parse::<i64>().ok())
    .filter(|child| !apart.contains(child))
    .flat_map(|child| std::iter::once(child).chain(descendants_short_of(child, apart)))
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
  /// The caller builds a checkout's own binary, which needs what its runs took rather than the floor at least.
  pub own_build: bool,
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
  /// What the running short commands still have to take, told for a short command's caller alone.
  pub short_remaining: Option<u64>,
}

/// Whether a command starts now, and why it waits where it does not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Verdict {
  #[default]
  Start,
  Yield,
  /// Every wide seat is taken, counting the short commands past their time.
  Full,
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

  let needed = match readings.expected {
    Some(expected) if readings.own_build => expected,
    expected => expected.unwrap_or(0).max(readings.floor),
  };

  // A measured short command ends in seconds, long before the running large ones take what they still have
  // to, so it starts beside them where it and the floor fit in what the other short ones leave.
  if let (Some(available), Some(expected), Some(short)) =
    (readings.available, readings.expected, readings.short_remaining)
    && available.saturating_sub(short) >= expected.saturating_add(readings.floor)
  {
    return Verdict::Start;
  }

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

/// One seat held, as the gate counts it: what its command is expected to take, and whether it is a short
/// command's.
#[derive(Clone, Copy, Debug)]
pub struct Seated {
  pub expected: Option<u64>,
  pub short: bool,
}

/// What the running commands come to for the gate: whether any holds a seat, what they still have to take,
/// and what the memory available grows by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Running {
  pub held: bool,
  pub remaining: u64,
  pub given_back: u64,
}

/// The running commands, each process its seats and what its tree holds resident. `without_short` counts them
/// as though no short command ran: a process holding short seats alone gives its resident memory back, and one
/// holding others beside them has only theirs still to take.
pub fn running(processes: &[(Vec<Seated>, u64)], floor: u64, without_short: bool) -> Running {
  processes.iter().fold(Running::default(), |mut sum, (seats, resident)| {
    let expected: Vec<Option<u64>> = seats
      .iter()
      .filter(|seat| !(without_short && seat.short))
      .map(|seat| seat.expected)
      .collect();

    if expected.is_empty() {
      sum.given_back = sum.given_back.saturating_add(*resident);
    } else {
      sum.held = true;
      sum.remaining = sum.remaining.saturating_add(still_to_take(&expected, *resident, floor));
    }

    sum
  })
}

/// What the running short commands still have to take: a process holding short seats alone has its resident
/// memory taken off, and one holding others beside them counts its short seats whole, since its tree cannot be
/// split between them.
pub fn short_still_to_take(processes: &[(Vec<Seated>, u64)], floor: u64) -> u64 {
  processes.iter().fold(0u64, |sum, (seats, resident)| {
    let short: Vec<Option<u64>> =
      seats.iter().filter(|seat| seat.short).map(|seat| seat.expected).collect();
    let resident = if short.len() == seats.len() { *resident } else { 0 };

    sum.saturating_add(still_to_take(&short, resident, floor))
  })
}

/// Whether a short command, or an own build, gives way to a waiter ahead of it, `front` and `expected` that waiter's own: only
/// where the waiter would start on `readings` were no short command running among `processes`.
pub fn short_gives_way(
  front: bool,
  expected: Option<u64>,
  readings: &Readings,
  processes: &[(Vec<Seated>, u64)],
) -> bool {
  let others = running(processes, readings.floor, true);
  let theirs = Readings {
    front,
    own_build: false,
    yields: false,
    held: others.held,
    available: readings.available.map(|bytes| bytes.saturating_add(others.given_back)),
    remaining: others.remaining,
    expected,
    short_remaining: None,
    ..*readings
  };

  judge(&theirs) == Verdict::Start
}

/// The caller a seat is judged for: its lane, the lock it was handed in place of the lanes' own, and its
/// entry.
pub(crate) struct Caller<'a> {
  pub env: &'a Env,
  pub lane: Lane,
  pub path: Option<&'a Path>,
  pub entry: &'a TurnEntry,
  pub own_build: bool,
}

// Where a waiter stands among all of them: a deployment ahead of one standing next, that one ahead of the
// rest, each in the order they asked; the lines' own order settles two takers of one moment, so never both
// give way.
type Place = (u8, i64, i64, usize);

fn place(front: bool, next: bool, asked: i64, pid: i64, line: usize) -> Place {
  let rank = if front {
    0
  } else if next {
    1
  } else {
    2
  };

  (rank, asked, pid, line)
}

impl Caller<'_> {
  /// The verdict on the machine as it stands now, over the queues of every line, or of the caller's own lock
  /// alone where it was handed one.
  pub(crate) fn verdict(&self) -> Verdict {
    let floor = seat_free_bytes(self.env);
    let mut readings = Readings {
      floor,
      front: self.entry.front,
      own_build: self.own_build,
      yields: false,
      held: false,
      pressure: None,
      available: None,
      remaining: 0,
      expected: self.entry.expected_bytes,
      short_remaining: None,
    };
    let wide = self.lane == Lane::Wide
      && !self.entry.short
      && !self.own_build
      && !self.entry.front
      && self.path.is_none();

    // Ahead of the memory rules, which may be turned off.
    if wide && wide_full(self.env) {
      return Verdict::Full;
    }

    if floor == 0 || readings.front {
      return judge(&readings);
    }

    let lines = match self.path {
      Some(path) => vec![Line {
        path: path.to_path_buf(),
        seats: self.lane.seats(self.env),
        short: false,
      }],
      None => lines(self.env),
    };
    // A short command's own line stands after every lane's.
    let own = if self.entry.short {
      Lane::ALL.len()
    } else if self.own_build {
      OWN_LINE
    } else {
      self.lane as usize
    };
    let mine = place(self.entry.front, self.entry.next, self.entry.asked, self.entry.pid, own);
    let mut seated: BTreeMap<i64, Vec<Seated>> = BTreeMap::new();
    let mut ahead: Option<(Place, TurnEntry)> = None;

    for (at, line) in lines.iter().enumerate() {
      let tickets = queue_tickets(&line.path);

      seat(&mut seated, line.short, &tickets);

      // A lock handed to the caller is its own line, the only one read.
      if self.path.is_none() && at != own {
        let waiter = first_waiter(self.env, line, at, &tickets).filter(|(theirs, _)| *theirs < mine);

        ahead = ahead.into_iter().chain(waiter).min_by_key(|(theirs, _)| *theirs);
      }
    }

    let processes = with_resident(seated);
    let all = running(&processes, floor, false);

    readings.held = all.held;
    readings.pressure = memory_pressure();
    readings.available = machine_available_bytes();
    readings.remaining = all.remaining;
    readings.short_remaining = self.entry.short.then(|| short_still_to_take(&processes, floor));
    // A short command and an own build give way only to a waiter that would start were no short command
    // running; every other caller to any waiter ahead.
    readings.yields = ahead.is_some_and(|(_, waiter)| {
      !(self.entry.short || self.own_build)
        || short_gives_way(waiter.front, waiter.expected_bytes, &readings, &processes)
    });

    judge(&readings)
  }
}

// The seats a line's tickets hold, by the process holding them.
fn seat(seated: &mut BTreeMap<i64, Vec<Seated>>, short: bool, tickets: &[QueueTicket]) {
  for ticket in tickets.iter().filter(|ticket| ticket.seated) {
    let expected = entry_of(ticket).and_then(|entry| entry.expected_bytes);

    seated.entry(ticket.pid).or_default().push(Seated { expected, short });
  }
}

/// Each process's seats beside what its tree holds resident, another holder's tree counted as its own alone.
pub fn with_resident(seated: BTreeMap<i64, Vec<Seated>>) -> Vec<(Vec<Seated>, u64)> {
  let holders: BTreeSet<i64> = seated.keys().copied().collect();

  seated
    .into_iter()
    .map(|(pid, seats)| {
      let resident = std::iter::once(pid)
        .chain(descendants_short_of(pid, &holders))
        .map(|pid| process_bytes(pid, &RESIDENT_FIELDS))
        .sum();

      (seats, resident)
    })
    .collect()
}

/// The bytes a command starting on this machine now may take: what is available less what the running ones
/// still have to take, none while the machine thrashes, and no bound, `u64::MAX`, where no command holds a
/// seat, the gate is off or the machine gives no reading.
pub fn spare_bytes(env: &Env) -> u64 {
  let floor = seat_free_bytes(env);

  if floor == 0 {
    return u64::MAX;
  }

  let mut seated = BTreeMap::new();

  for line in lines(env) {
    seat(&mut seated, line.short, &queue_tickets(&line.path));
  }

  let all = running(&with_resident(seated), floor, false);

  if !all.held {
    return u64::MAX;
  }

  if memory_pressure().is_some_and(|percent| percent >= LANES.memory_gate.thrashing_percent as f64) {
    return 0;
  }

  machine_available_bytes().map_or(u64::MAX, |available| available.saturating_sub(all.remaining))
}

// The first waiter of a line that has a seat free for it, with where it stands; one that may be passed for want
// of memory is not it.
fn first_waiter(env: &Env, line: &Line, at: usize, tickets: &[QueueTicket]) -> Option<(Place, TurnEntry)> {
  let first = tickets.iter().find(|ticket| !ticket.seated && !ticket.passable)?;
  let entry = entry_of(first)?;
  let theirs = place(first.front, first.next, entry.asked, first.pid, at);

  let moved = if at == Lane::Wide as usize { moved_into(env) } else { 0 };

  (lane_seats_held(&line.path) + moved < line.seats).then_some((theirs, entry))
}

// The entry a ticket stands under; none for a taker outside the testbed, which names itself in words.
fn entry_of(ticket: &QueueTicket) -> Option<TurnEntry> {
  serde_json::from_str(&ticket.holder).ok()
}

fn memory_pressure() -> Option<f64> {
  unheld_pressure(Path::new("/proc/pressure/memory"), Path::new(CGROUP_ROOT))
}

/// The memory pressure the gate goes by: the machine's, read from `machine`, or, where a group under `root` is
/// held to a `memory.high`, the largest of the groups beside the held ones. A held group stalls on its own
/// limit, which says nothing of the room the others have, and pressures cannot be subtracted.
pub fn unheld_pressure(machine: &Path, root: &Path) -> Option<f64> {
  beside_held(root).unwrap_or_else(|| some_avg10(machine))
}

// None where nothing in the group is held; else the largest pressure of what stands beside the held groups.
fn beside_held(group: &Path) -> Option<Option<f64>> {
  if std::fs::read_to_string(group.join("memory.high")).is_ok_and(|high| high.trim() != "max") {
    return Some(None);
  }

  let below: Vec<(PathBuf, Option<Option<f64>>)> = subgroups(group)
    .map(|child| {
      let held = beside_held(&child);

      (child, held)
    })
    .collect();

  below.iter().any(|(_, held)| held.is_some()).then(|| {
    below
      .into_iter()
      .filter_map(|(child, held)| held.unwrap_or_else(|| some_avg10(&child.join("memory.pressure"))))
      .reduce(f64::max)
  })
}

/// The groups directly under a group; none for one that has gone.
pub fn subgroups(group: &Path) -> impl Iterator<Item = PathBuf> {
  std::fs::read_dir(group)
    .into_iter()
    .flatten()
    .flatten()
    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
    .map(|entry| entry.path())
}

/// The `some avg10` of a kernel pressure file.
// Its lines are `name=value` words no library of ours reads.
pub fn some_avg10(file: &Path) -> Option<f64> {
  std::fs::read_to_string(file)
    .ok()?
    .lines()
    .find_map(|line| line.strip_prefix("some "))?
    .split(' ')
    .find_map(|word| word.strip_prefix("avg10="))?
    .parse()
    .ok()
}
