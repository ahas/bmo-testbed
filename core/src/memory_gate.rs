//! What a command holding a seat takes of the machine's memory (docs/testbed.md, 「Memory」): its peak,
//! measured while it holds the seat, kept by its repository and command, and read back as what its next run
//! is expected to take.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use crate::declaration::Repository;
use crate::digest::digest_of;
use crate::memory::proc_number;
use crate::policy::lanes::LANES;
use crate::turn::{Env, descendants_of};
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
    let written = dir.join(format!(
      ".{}-{}",
      std::process::id(),
      WRITES.fetch_add(1, Ordering::Relaxed)
    ));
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
  let under: u64 = below.into_iter().map(process_bytes).sum();

  (under > 0).then(|| under + if alone { process_bytes(me) } else { 0 })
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

// A process's own memory, resident or swapped out; nothing for one that has gone.
fn process_bytes(pid: i64) -> u64 {
  let status = PathBuf::from(format!("/proc/{pid}/status"));
  let kilobytes: u64 = ["RssAnon", "VmSwap"].iter().filter_map(|name| proc_number(&status, name)).sum();

  kilobytes * 1024
}
