//! The machine's processes, and whether a number still stands for the process a record or an entry was
//! written for (docs/testbed.md, 「A holder that dies lets go」).
//!
//! A process number is recycled, so the number alone never says the entry's process stands: the machine's
//! own mark for it does, which is the machine's boot beside the kernel's moment for its start. An entry
//! takes that mark as it is stood and a later reader compares it, so a number taken up by a fresh process
//! never carries an entry that is nobody's.
//!
//! The kernel's line for a process is read here, its fields counted as `proc(5)` lays them out. No crate
//! the workspace holds reads it, and the mark is the kernel's own count rather than a moment the clock
//! could have been moved over: a machine whose clock is corrected after a process began still tells that
//! process by the same mark.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::OsStr;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::policy::lanes::LANES;

// The state a process stands in once it has ended and nothing has collected it: its number is still there,
// and its work is not.
const UNCOLLECTED: char = 'Z';

// What `process_state` says of a process of another account, whose record the machine will not let this one
// read: the number stands, the kernel's letter does not. It is no `proc(5)` letter, so a reader can tell it
// from one.
const UNREADABLE: char = '?';

// What the kernel's line for a process says of it.
struct KernelRecord {
  state: char,
  // Its processor time in user and system mode, in clock ticks.
  used_ticks: u64,
  // The kernel's own moment for its start, in clock ticks since the boot.
  start_ticks: u64,
}

/// The variable a tied `placed` run hands everything it starts, naming itself (`TiedMark`).
pub const TIED_VARIABLE: &str = "BMO_TESTBED_TIED";

/// The tied `placed` run a process belongs to: that run's process, its mark and its data root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiedMark {
  pid: i64,
  process_start: String,
  data_root: PathBuf,
}

impl TiedMark {
  /// The mark naming the living process `pid`; none where the machine marks no process of the number.
  pub fn of(pid: i64, data_root: &Path) -> Option<Self> {
    Some(Self {
      pid,
      process_start: process_mark(pid)?,
      data_root: data_root.to_path_buf(),
    })
  }

  /// The mark `words` hold, as `words` writes it.
  pub fn read(words: &str) -> Option<Self> {
    // The data root comes last, since it alone may hold spaces.
    let mut parts = words.splitn(4, ' ');
    let pid = parts.next()?.parse().ok()?;
    let (boot, start) = (parts.next()?, parts.next()?);

    Some(Self {
      pid,
      process_start: format!("{boot} {start}"),
      data_root: PathBuf::from(parts.next()?),
    })
  }

  pub fn words(&self) -> String {
    format!("{} {} {}", self.pid, self.process_start, self.data_root.display())
  }

  /// The number the run's `placed` process had.
  pub fn pid(&self) -> i64 {
    self.pid
  }

  pub fn data_root(&self) -> &Path {
    &self.data_root
  }

  /// Whether the run's `placed` process stands no more.
  pub fn gone(&self) -> bool {
    !process_named(self.pid, Some(&self.process_start), 0)
  }
}

/// The process `pid` and every process below it ended: each sent TERM, and whatever still stands once the silence
/// grace has passed sent KILL. A number that is no process is passed over.
pub fn end_tree(pid: i64) {
  end_all(&tree_of(pid));
}

/// A process ending a run met, and how it went.
#[derive(Debug, Clone)]
pub struct Ended {
  pub pid: i64,
  /// Its command line, as much of it as the hung line would name.
  pub command: String,
  /// When it began, in milliseconds since the epoch; none where the machine does not say.
  pub started_ms: Option<i64>,
  pub outcome: Outcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
  Term,
  Kill,
  /// It still stood a grace after the KILL.
  Standing,
}

/// How a run is ended: what a process is sent by, and how long it is given after the TERM, and again after the
/// KILL. A test hands in a short grace, and a `send` that loses a signal stands for a process it cannot end.
pub struct Ending {
  pub grace: Duration,
  pub send: fn(i64, i32),
}

impl Default for Ending {
  fn default() -> Self {
    Self {
      grace: Duration::from_secs(LANES.numbers.silence_grace_seconds),
      send: signal,
    }
  }
}

/// One tied run ended whole: every process below `placed`, every process carrying the run's mark and every
/// process below any of those, this one left out. Each is sent TERM as it is found and KILL once the silence
/// grace has passed; the call returns once none stands, or a second grace after the KILL, with each it met.
pub fn end_run(placed: Option<i64>, tied: Option<&TiedMark>, ending: &Ending) -> Vec<Ended> {
  let own = i64::from(std::process::id());
  let carried = tied.map(|tied| format!("{TIED_VARIABLE}={}", tied.words()));
  let kill_at = Instant::now() + ending.grace;
  // The second grace is counted from the first KILL, so no process is given up unsent.
  let mut given_up_at = None::<Instant>;
  // Each with its mark, so a number taken up by another process is never signalled, and its place in `met`.
  let mut found: HashMap<i64, (String, usize)> = HashMap::new();
  let mut met: Vec<Ended> = Vec::new();

  loop {
    // Before the walk: the processes below a number taken up anew are not this run's.
    found.retain(|pid, (mark, _)| process_mark(*pid).as_ref() == Some(mark));

    let killing = Instant::now() >= kill_at;
    // Kept across the looks: a process whose parent has ended is below nothing this run can still name.
    let mut roots: Vec<i64> = found.keys().copied().collect();

    roots.extend(placed.into_iter().flat_map(children_of));

    if let Some(carried) = &carried {
      roots.extend(carrying(carried));
    }

    let new: Vec<(i64, String)> = roots
      .into_iter()
      .flat_map(tree_of)
      .filter(|pid| *pid != own && !found.contains_key(pid))
      .filter_map(|pid| Some((pid, process_mark(pid)?)))
      .collect();

    for (pid, mark) in new {
      if let Entry::Vacant(slot) = found.entry(pid) {
        slot.insert((mark, met.len()));
        // Read before the TERM, after which there may be nothing to read.
        met.push(Ended {
          pid,
          command: command_line(pid)
            .unwrap_or_default()
            .chars()
            .take(LANES.numbers.hung_process_chars)
            .collect(),
          started_ms: kernel_record(pid).and_then(|record| process_started_ms(&record)),
          outcome: Outcome::Term,
        });

        if !killing {
          (ending.send)(pid, libc::SIGTERM);
        }
      }
    }

    if found.is_empty() || given_up_at.is_some_and(|at| Instant::now() >= at) {
      for (_, at) in found.values() {
        met[*at].outcome = Outcome::Standing;
      }

      return met;
    }

    if killing {
      given_up_at.get_or_insert_with(|| Instant::now() + ending.grace);

      for (pid, (mark, at)) in &found {
        if process_mark(*pid).as_ref() == Some(mark) {
          (ending.send)(*pid, libc::SIGKILL);
          met[*at].outcome = Outcome::Kill;
        }
      }
    }

    std::thread::sleep(std::time::Duration::from_millis(100));
  }
}

/// The tied runs some process of this machine carries the mark of, each once.
pub fn tied_marks() -> Vec<TiedMark> {
  let named = format!("{TIED_VARIABLE}=");
  let mut marks: Vec<TiedMark> = Vec::new();

  for (_, words) in environments() {
    let carried = words
      .split(|byte| *byte == 0)
      .find_map(|word| TiedMark::read(std::str::from_utf8(word.strip_prefix(named.as_bytes())?).ok()?));

    if let Some(mark) = carried
      && !marks.contains(&mark)
    {
      marks.push(mark);
    }
  }

  marks
}

// The processes whose environment holds the word `carried`.
fn carrying(carried: &str) -> Vec<i64> {
  environments()
    .filter(|(_, words)| words.split(|byte| *byte == 0).any(|word| word == carried.as_bytes()))
    .map(|(pid, _)| pid)
    .collect()
}

// Each process with its environment; one this account may not read holds nothing here.
fn environments() -> impl Iterator<Item = (i64, Vec<u8>)> {
  std::fs::read_dir("/proc")
    .into_iter()
    .flatten()
    .flatten()
    .filter_map(|process| process.file_name().to_str()?.parse::<i64>().ok())
    .filter_map(|pid| Some((pid, std::fs::read(format!("/proc/{pid}/environ")).ok()?)))
}

fn signal(pid: i64, sent: i32) {
  if let Ok(pid) = i32::try_from(pid) {
    // SAFETY: a signal to one process this machine's kernel named.
    unsafe { libc::kill(pid, sent) };
  }
}

// The process `pid` and every process below it, `pid` first.
fn tree_of(pid: i64) -> Vec<i64> {
  let mut tree = vec![pid];
  let mut at = 0;

  while at < tree.len() {
    tree.extend(children_of(tree[at]));
    at += 1;
  }

  tree
}

// The processes each sent TERM, and whatever still stands once the silence grace has passed sent KILL.
fn end_all(tree: &[i64]) {
  if tree.is_empty() {
    return;
  }

  let send = |sent: i32| tree.iter().for_each(|pid| signal(*pid, sent));

  send(libc::SIGTERM);

  let grace =
    std::time::Instant::now() + std::time::Duration::from_secs(LANES.numbers.silence_grace_seconds);

  while tree.iter().any(|pid| process_alive(*pid)) {
    if std::time::Instant::now() >= grace {
      send(libc::SIGKILL);
      break;
    }

    std::thread::sleep(std::time::Duration::from_millis(100));
  }
}

// The processes the kernel names as the children of `pid`, across its threads.
fn children_of(pid: i64) -> Vec<i64> {
  let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
    return Vec::new();
  };

  tasks
    .flatten()
    .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
    .flat_map(|children| {
      children.split_whitespace().filter_map(|child| child.parse().ok()).collect::<Vec<i64>>()
    })
    .collect()
}

/// Whether a process other than this one holds any of `files` open for writing, as `/proc/<pid>/fd` and
/// `fdinfo` say; a process this account may not look into holds nothing here.
pub fn written_by_another(files: &[PathBuf]) -> bool {
  let wanted: Vec<(u64, u64)> = files
    .iter()
    .filter_map(|file| std::fs::metadata(file).ok())
    .map(|held| (held.dev(), held.ino()))
    .collect();

  if wanted.is_empty() {
    return false;
  }

  let Ok(processes) = std::fs::read_dir("/proc") else { return false };
  let own = std::process::id();

  processes
    .flatten()
    .filter_map(|process| process.file_name().to_str()?.parse::<u32>().ok())
    .filter(|pid| *pid != own)
    .any(|pid| writes_one_of(pid, &wanted))
}

fn writes_one_of(pid: u32, wanted: &[(u64, u64)]) -> bool {
  let Ok(descriptors) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
    return false;
  };

  descriptors.flatten().any(|descriptor| {
    std::fs::metadata(descriptor.path()).is_ok_and(|held| wanted.contains(&(held.dev(), held.ino())))
      && opened_for_writing(pid, &descriptor.file_name())
  })
}

// The `flags:` line of `fdinfo` is the open call's flags in octal.
fn opened_for_writing(pid: u32, descriptor: &OsStr) -> bool {
  let Ok(info) = std::fs::read_to_string(Path::new(&format!("/proc/{pid}/fdinfo")).join(descriptor)) else {
    return false;
  };

  info
    .lines()
    .find_map(|line| line.strip_prefix("flags:"))
    .and_then(|flags| i32::from_str_radix(flags.trim(), 8).ok())
    .is_some_and(|flags| flags & libc::O_ACCMODE != libc::O_RDONLY)
}

/// Whether a process of this number stands: the machine has it, and it has not ended and gone uncollected.
/// A process of another account, whose record the machine will not let this one read, answers that it
/// stands.
pub fn process_alive(pid: i64) -> bool {
  if pid <= 0 {
    return false;
  }

  match kernel_record(pid) {
    Some(record) => record.state != UNCOLLECTED,
    None => number_stands(pid),
  }
}

/// The state the kernel last said for a process of this number, its `proc(5)` letter; none where no
/// process of the number stands. A process of another account, whose record the machine will not let this
/// one read, answers with none all the same, since the kernel says nothing of it here. A wait that has to
/// say what it could not wait out names this letter.
pub fn process_state(pid: i64) -> Option<char> {
  if pid <= 0 {
    return None;
  }

  match kernel_record(pid) {
    Some(record) => Some(record.state),
    None => number_stands(pid).then_some(UNREADABLE),
  }
}

/// The machine's mark for a living process of this number, or none where none stands: its boot and the
/// kernel's own moment for its start, in one word.
pub fn process_mark(pid: i64) -> Option<String> {
  let record = kernel_record(pid)?;

  (record.state != UNCOLLECTED).then(|| mark_of(&record))
}

// The machine's mark for a process the kernel has just described.
fn mark_of(record: &KernelRecord) -> String {
  format!("{} {}", boot_mark(), record.start_ticks)
}

/// This process's own mark, which an entry carries from the moment it is stood.
pub fn own_process_mark() -> Option<String> {
  process_mark(i64::from(std::process::id()))
}

/// The machine's boot, which every mark of this boot begins with; empty where the machine does not name
/// it, and then no mark can be told from another boot's.
pub fn boot_mark() -> &'static str {
  static BOOT: OnceLock<String> = OnceLock::new();

  BOOT.get_or_init(|| {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
      .map_or_else(|_| String::new(), |id| id.trim().to_owned())
  })
}

/// When this boot of the machine began, in milliseconds since the epoch; none where the machine does not
/// say. The answer is held once read, so a machine whose clock is moved over the running of a process
/// keeps telling the same moment for the start of every process of its boot.
pub fn boot_started_ms() -> Option<i64> {
  static BOOTED: OnceLock<Option<i64>> = OnceLock::new();

  *BOOTED.get_or_init(|| {
    std::fs::read_to_string("/proc/stat")
      .ok()?
      .lines()
      .find_map(|line| line.strip_prefix("btime"))
      .and_then(|seconds| seconds.trim().parse::<i64>().ok())
      .map(|seconds| seconds * 1000)
  })
}

/// Whether the process a record or an entry names is still the one it was written for: the number carries
/// the mark the entry holds, or, where the entry was stood before marks were written, the number stands
/// and its process began no later than the entry's own moment, within the lane policy's
/// `process_start_slack_seconds`. An entry whose number the machine will not describe keeps its process,
/// so a holder nobody can read is never cut.
pub fn process_named(pid: i64, mark: Option<&str>, since_ms: i64) -> bool {
  if pid <= 0 {
    return false;
  }

  let Some(record) = kernel_record(pid) else { return number_stands(pid) };

  if record.state == UNCOLLECTED {
    return false;
  }

  match mark {
    Some(written) => mark_of(&record) == written,
    None => match process_started_ms(&record) {
      Some(started) => started <= since_ms.saturating_add(slack_ms()),
      None => true,
    },
  }
}

/// How the machine says a process it no longer has went, for an entry written for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessLoss {
  /// The machine stood the while, so it saw the process go.
  Killed,
  /// The machine's own boot began after the entry was written, so nothing says how the process went.
  Lost,
}

/// How the machine tells an entry's process went once it finds it gone: the machine restarted between the
/// entry and the finding, or stood the while and so saw it go. `mark` is the entry's own where it carries
/// one and `since_ms` the entry's own moment; `this_boot` names the machine's current boot and
/// `boot_started` when it began. A machine that cannot name its boot never claims a restart, and an entry
/// written before marks stood is placed in a boot only by its own moment.
pub fn process_loss(
  mark: Option<&str>,
  since_ms: i64,
  this_boot: &str,
  boot_started: Option<i64>,
) -> ProcessLoss {
  let restarted = match (mark, this_boot) {
    (Some(written), boot) if !boot.is_empty() => !written.starts_with(boot),
    (None, _) => boot_started.is_some_and(|began| began > since_ms),
    _ => false,
  };

  if restarted { ProcessLoss::Lost } else { ProcessLoss::Killed }
}

/// A process's processor time in user and system mode, in clock ticks; none where it has gone.
pub(crate) fn processor_ticks(pid: i64) -> Option<u64> {
  kernel_record(pid).map(|record| record.used_ticks)
}

/// How long a process's threads now standing have been ready to run with no processor to run on, in nanoseconds;
/// none of it where the process has gone.
pub(crate) fn processor_wait_ns(pid: i64) -> u64 {
  let Ok(threads) = std::fs::read_dir(format!("/proc/{pid}/task")) else { return 0 };

  threads
    .flatten()
    .filter_map(|thread| std::fs::read_to_string(thread.path().join("schedstat")).ok())
    .filter_map(|line| line.split_whitespace().nth(1)?.parse::<u64>().ok())
    .sum()
}

// How much later than the entry's own moment a process may appear to have begun and still be the entry's:
// the machine's clock moved over the entry's own, and the entry's moment is taken after its process began.
fn slack_ms() -> i64 {
  i64::try_from(LANES.numbers.process_start_slack_seconds)
    .unwrap_or(i64::MAX)
    .saturating_mul(1000)
}

// Where in the machine's clock a process began, in milliseconds since the epoch: its start counted from
// the boot it belongs to. None where the machine does not say when that boot began.
fn process_started_ms(record: &KernelRecord) -> Option<i64> {
  let since_boot = record.start_ticks as f64 * 1000.0 / ticks_per_second();

  boot_started_ms().map(|booted| booted + since_boot as i64)
}

/// The kernel's clock ticks in a second, the unit it counts a process's start and its processor time in.
pub(crate) fn ticks_per_second() -> f64 {
  static TICKS: OnceLock<f64> = OnceLock::new();

  *TICKS.get_or_init(|| {
    // SAFETY: asks the kernel for a constant of the system.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };

    if ticks > 0 { ticks as f64 } else { 100.0 }
  })
}

// The kernel's own line for a process, as `proc(5)` lays it out: none where no process of the number
// stands or its line cannot be read. Its second field, the process's name in parentheses, is the one that
// may hold spaces or parentheses itself, so the fields are counted from the last closing parenthesis,
// which ends it.
fn kernel_record(pid: i64) -> Option<KernelRecord> {
  let line = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
  let fields: Vec<&str> = line[line.rfind(')')? + 1..].split_whitespace().collect();
  let state = fields.first()?.chars().next()?;
  let user: u64 = fields.get(11)?.parse().ok()?;
  let system: u64 = fields.get(12)?.parse().ok()?;
  let start_ticks: u64 = fields.get(19)?.parse().ok()?;

  Some(KernelRecord {
    state,
    used_ticks: user + system,
    start_ticks,
  })
}

// Whether the machine has a process of this number at all, told by the answer to a signal that asks for
// nothing: a refusal to send it for whose it is says one stands there.
fn number_stands(pid: i64) -> bool {
  let Ok(number) = i32::try_from(pid) else { return false };

  // SAFETY: signal 0 asks the kernel only whether the process exists.
  let answered = unsafe { libc::kill(number, 0) };

  answered == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// A process's command line as the kernel keeps it, its words joined by spaces; none where it has gone or holds
/// none. The kernel keeps the words one after another, each ended by a NUL byte.
pub fn command_line(pid: i64) -> Option<String> {
  let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
  let words: Vec<String> = bytes
    .split(|byte| *byte == 0)
    .filter(|word| !word.is_empty())
    .map(|word| String::from_utf8_lossy(word).into_owned())
    .collect();

  (!words.is_empty()).then(|| words.join(" "))
}

/// The environment a call to the user's service manager is handed: the runtime directory named where it is
/// missing, and the disabled bus address taken off.
pub fn user_bus() -> Vec<(String, String)> {
  let mut env: Vec<(String, String)> = std::env::vars()
    .filter(|(name, value)| !(name == "DBUS_SESSION_BUS_ADDRESS" && value == "disabled:"))
    .collect();

  if !env.iter().any(|(name, value)| name == "XDG_RUNTIME_DIR" && !value.is_empty()) {
    // SAFETY: getuid reads the process's own user and cannot fail.
    env.push(("XDG_RUNTIME_DIR".to_owned(), format!("/run/user/{}", unsafe { libc::getuid() })));
  }

  env
}
