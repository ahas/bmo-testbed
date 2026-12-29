//! The repository's close line (docs/testbed.md, 「The close line」): every close of one repository on this
//! machine stands in it, a close stands in the lines of all its repositories at once, the first to ask goes
//! first, and the one first in every line of its own holds them all. A close waits its turn out while its harness
//! lives, saying where it stands as it waits, and leaves the lines once its harness is gone. And the close's hold
//! on the wide lane through each part of its check.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::declaration::Repository;
use crate::policy::close_line::CLOSE_LINE;
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::process::{own_process_mark, process_alive, process_named};
use crate::queue::{
  QueueTicket, holder_record_path, now_ms, queue_tickets, reword_ticket, stand_together, try_flock,
};
use crate::turn::{self, Env, Lane, TestbedTurn, TurnAsk, harness_pid, scope_of, watch_harness};

// The lock every stand in the lines is made under; its name keeps it out of the lines' own lock files.
const STAND_GATE: &str = "close-lines.stand";

/// Who stands in the line, or holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseEntry {
  /// The caller's opaque scope; lines an earlier binary wrote carry it as `place`.
  #[serde(alias = "place")]
  pub scope: Option<String>,
  pub checkout: String,
  /// When it asked for the line, and when its turn came, in milliseconds.
  pub asked: i64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub since: Option<i64>,
  pub pid: i64,
  /// The machine's mark for the process it stands on; an entry an earlier testbed wrote carries none
  /// (docs/testbed.md, 「A holder that dies lets go」).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub process_start: Option<String>,
  /// The commit its close stands on in this line, once it has said one.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub commit: Option<String>,
  /// The names of every repository its close holds.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub holds: Vec<String>,
  /// Whether its check passed; none for a close that takes its lines without saying.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub checked: Option<bool>,
}

impl CloseEntry {
  /// Where it stands, in a few words: its caller's scope and its checkout.
  pub fn words(&self) -> String {
    let parts: Vec<&str> = [self.scope.as_deref().unwrap_or(""), &self.checkout]
      .into_iter()
      .filter(|part| !part.is_empty())
      .collect();

    if parts.is_empty() {
      fill_marks(&CLOSE_LINE.line.pid, &[("pid", &self.pid.to_string())])
    } else {
      parts.join(&CLOSE_LINE.line.joiner)
    }
  }
}

/// The line as it stands: the close holding it, and behind it, each in order, the closes still checking and
/// those waiting for their turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CloseLine {
  pub holder: Option<CloseEntry>,
  pub checking: Vec<CloseEntry>,
  pub waiting: Vec<CloseEntry>,
}

// The record a close wrote beside its line: its holder, where the process it names still stands. One
// whose process is gone is nobody's, and is taken away.
fn read_holder(path: &Path) -> Option<CloseEntry> {
  let record = holder_record_path(path);
  let entry: CloseEntry = serde_json::from_str(&std::fs::read_to_string(&record).ok()?).ok()?;

  if process_named(entry.pid, entry.process_start.as_deref(), entry.asked) {
    return Some(entry);
  }

  let _ = std::fs::remove_file(&record);
  None
}

/// A close line one checkout of a close stands in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LineOf {
  pub lock: PathBuf,
  /// The repository's name: its declaration's, else its common git directory.
  pub repository: String,
  pub checkout: String,
}

/// The line of the repository the checkout at `from` stands in, one lock to a repository under the data root's
/// `locks/`. A repository is named by the name its declaration gives it, so every clone and worktree of it shares
/// the one line; by its common git directory, which its worktrees alone share, where the declaration names none or
/// does not read; none outside a repository.
pub fn close_line_of(data_root: &Path, from: &Path) -> Option<LineOf> {
  let common = common_git_dir(from)?;
  let declared = Repository::read(from).ok().and_then(|repository| repository.declaration.name);
  let (line, repository) = match declared {
    Some(name) => (format!("close:repository:{name}"), name),
    None => (format!("close:{common}"), common),
  };

  Some(LineOf {
    lock: data_root.join("locks").join(lock_file_name(&line)),
    repository,
    checkout: from.to_string_lossy().into_owned(),
  })
}

/// Where that line's lock is kept.
pub fn close_line_path(data_root: &Path, from: &Path) -> Option<PathBuf> {
  close_line_of(data_root, from).map(|line| line.lock)
}

/// The common git directory of the checkout a directory stands in, which every worktree of it shares; none
/// outside a repository.
fn common_git_dir(from: &Path) -> Option<String> {
  let done = Command::new("git")
    .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
    .current_dir(from)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()?;
  let common = String::from_utf8_lossy(&done.stdout).trim().to_owned();

  (done.status.success() && !common.is_empty()).then_some(common)
}

/// The file a lock of this name stands in: the name made safe for a file, cut from the front where it is
/// long, since the tail names the repository, with the digest of the whole name carrying what the cut threw
/// away.
pub fn lock_file_name(name: &str) -> String {
  let numbers = &CLOSE_LINE.numbers;
  let mut slug = String::new();
  let mut replacing = false;

  // Each run of characters a file name does not take becomes one dash.
  for char in name.chars() {
    let kept = char.is_ascii_alphanumeric() || matches!(char, '.' | '_' | '-');

    if kept {
      slug.push(char);
    } else if !replacing {
      slug.push('-');
    }

    replacing = !kept;
  }

  let slug = slug.trim_matches('-');
  let kept = slug[slug.len().saturating_sub(numbers.lock_name_chars)..].trim_start_matches('-');
  let digest = format!("{:x}", Sha256::digest(name.as_bytes()));

  format!(
    "{}-{}.lock",
    if kept.is_empty() { "root" } else { kept },
    &digest[..numbers.lock_digest_chars]
  )
}

/// The line read now. A holder record whose process is gone is nobody's.
pub fn read_close_line(path: &Path) -> CloseLine {
  let holder = read_holder(path);
  let (checking, waiting) = queue_tickets(path)
    .iter()
    .map(entry_of)
    .filter(|entry| holder.as_ref().is_none_or(|holder| holder.pid != entry.pid))
    .partition(|entry| entry.checked == Some(false));

  CloseLine {
    holder,
    checking,
    waiting,
  }
}

fn entry_of(ticket: &QueueTicket) -> CloseEntry {
  CloseEntry {
    pid: ticket.pid,
    ..serde_json::from_str::<CloseEntry>(&ticket.holder).unwrap_or_default()
  }
}

/// The checkouts standing in any close line under a data root, holding it, checking or waiting for it. A line's
/// lock file name is cut from the front, so a close line is told by entries that read as one and name a checkout.
pub fn close_line_checkouts(data_root: &Path) -> Vec<String> {
  let Ok(locks) = std::fs::read_dir(data_root.join("locks")) else { return Vec::new() };

  locks
    .filter_map(Result::ok)
    .map(|lock| lock.path())
    .filter(|path| path.extension().is_some_and(|extension| extension == "lock"))
    .flat_map(|path| {
      let line = read_close_line(&path);

      line.holder.into_iter().chain(line.checking).chain(line.waiting)
    })
    .map(|entry| entry.checkout)
    .filter(|checkout| !checkout.is_empty())
    .collect()
}

/// What a close stands on in one of its lines: the commit of the close just ahead of it, or the remote's main
/// where none is ahead.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Onto {
  pub checkout: String,
  pub commit: Option<String>,
  /// The checkout of the close that commit is in.
  pub from: Option<String>,
  /// The names of the repositories the closes ahead in this line hold.
  pub also_holds: Vec<String>,
}

// A close's ticket in one of its lines, and the words it stands under.
struct Stood {
  line: PathBuf,
  ticket: PathBuf,
  entry: CloseEntry,
}

impl Stood {
  // The living tickets ahead of this one in its line.
  fn ahead(&self) -> Vec<QueueTicket> {
    let own = self
      .ticket
      .file_name()
      .map(|name| name.to_string_lossy().into_owned())
      .unwrap_or_default();

    queue_tickets(&self.line).into_iter().take_while(|ticket| ticket.name < own).collect()
  }

  fn reword(&self) {
    reword_ticket(&self.ticket, &serde_json::to_string(&self.entry).unwrap_or_default());
  }
}

/// A close's place in the lines of all its repositories, given up when dropped: its records and tickets taken
/// away and the locks it holds let go.
pub struct CloseStand {
  stood: Vec<Stood>,
  held: Vec<File>,
}

impl CloseStand {
  /// Stood in every line of `lines` at once; `checked` is none for a close that takes its lines without saying
  /// where its check stands.
  pub fn stand(lines: &[LineOf], env: &Env, checked: Option<bool>) -> Self {
    let holds: Vec<String> = lines.iter().map(|line| line.repository.clone()).collect();
    let mark = own_process_mark();
    let entries: Vec<CloseEntry> = lines
      .iter()
      .map(|line| CloseEntry {
        scope: scope_of(env),
        checkout: line.checkout.clone(),
        asked: now_ms(),
        since: None,
        pid: i64::from(std::process::id()),
        process_start: mark.clone(),
        commit: None,
        holds: holds.clone(),
        checked,
      })
      .collect();
    let stands: Vec<(&Path, String)> = lines
      .iter()
      .zip(&entries)
      .map(|(line, entry)| (line.lock.as_path(), serde_json::to_string(entry).unwrap_or_default()))
      .collect();
    let gate = lines.first().map(|line| line.lock.with_file_name(STAND_GATE)).unwrap_or_default();
    let _ = gate.parent().map(std::fs::create_dir_all);
    let tickets = stand_together(&gate, &stands);

    // A line's lock file is how its standing closes are found (`close_line_checkouts`).
    for line in lines {
      let _ = OpenOptions::new().append(true).create(true).open(&line.lock);
    }
    let stood = lines
      .iter()
      .zip(tickets)
      .zip(entries)
      .map(|((line, ticket), entry)| Stood {
        line: line.lock.clone(),
        ticket,
        entry,
      })
      .collect();

    Self {
      stood,
      held: Vec::new(),
    }
  }

  /// What the close stands on in its `at`th line, none while the close just ahead has said no commit.
  pub fn onto(&self, at: usize) -> Option<Onto> {
    let stood = &self.stood[at];
    let ahead: Vec<CloseEntry> = stood.ahead().iter().map(entry_of).collect();
    let before = ahead.last();

    if before.is_some_and(|before| before.commit.is_none()) {
      return None;
    }

    let mut also_holds: Vec<String> = ahead.iter().flat_map(|one| one.holds.clone()).collect();

    also_holds.sort();
    also_holds.dedup();

    Some(Onto {
      checkout: stood.entry.checkout.clone(),
      commit: before.and_then(|before| before.commit.clone()),
      from: before.map(|before| before.checkout.clone()),
      also_holds,
    })
  }

  /// The close stands on `commit` in its `at`th line, its check still to pass; locks it held are let go.
  pub fn stands(&mut self, at: usize, commit: String) {
    self.let_go();
    self.stood[at].entry.commit = Some(commit);

    for stood in &mut self.stood {
      stood.entry.checked = Some(false);
      stood.reword();
    }
  }

  /// The check passed, which counts once the close stands on a commit in every line.
  pub fn checked(&mut self) {
    if self.stood.iter().any(|stood| stood.entry.commit.is_none()) {
      return;
    }

    for stood in &mut self.stood {
      stood.entry.checked = Some(true);
      stood.reword();
    }
  }

  /// Whether the close has still to pass its check.
  pub fn checking(&self) -> bool {
    self.stood.iter().any(|stood| stood.entry.checked == Some(false))
  }

  /// Takes every line's lock, where the close has nothing left to check and stands first in all of them: all or
  /// none, so no close keeps one while it waits for another. True only as they are taken.
  pub fn try_hold(&mut self) -> bool {
    if !self.held.is_empty() || self.checking() || self.stood.iter().any(|stood| !stood.ahead().is_empty())
    {
      return false;
    }

    let Some(held) = self.stood.iter().map(|stood| try_flock(&stood.line)).collect::<Option<Vec<_>>>()
    else {
      return false;
    };
    let since = Some(now_ms());

    for stood in &self.stood {
      let record = CloseEntry {
        since,
        ..stood.entry.clone()
      };
      let words = serde_json::to_string(&record).unwrap_or_default();
      let _ = std::fs::write(holder_record_path(&stood.line), words);
    }

    self.held = held;
    true
  }

  fn let_go(&mut self) {
    if self.held.is_empty() {
      return;
    }

    for stood in &self.stood {
      if read_holder(&stood.line).is_some_and(|holder| holder.pid == stood.entry.pid) {
        let _ = std::fs::remove_file(holder_record_path(&stood.line));
      }
    }

    self.held.clear();
  }

  /// The tickets ahead of the close in every line, each with its line.
  pub fn ahead(&self) -> Vec<(PathBuf, String)> {
    self
      .stood
      .iter()
      .flat_map(|stood| stood.ahead().into_iter().map(|ticket| (stood.line.clone(), ticket.name)))
      .collect()
  }

  /// Where the close stands after waiting since `came`, in the first of its lines it is not first in.
  pub fn waiting_words(&self, came: i64) -> String {
    let (at, ahead) = self
      .stood
      .iter()
      .enumerate()
      .map(|(at, stood)| (at, stood.ahead().len()))
      .find(|(_, ahead)| *ahead > 0)
      .unwrap_or_default();
    let holder = self.stood.get(at).and_then(|stood| read_holder(&stood.line)).map_or_else(
      || CLOSE_LINE.line.nobody.clone(),
      |holder| fill_marks(&CLOSE_LINE.line.held_by, &[("who", &holder.words())]),
    );

    fill_marks(
      &CLOSE_LINE.line.waiting,
      &[("seconds", &seconds_since(came)), ("ahead", &ahead.to_string()), ("holder", &holder)],
    )
  }
}

impl Drop for CloseStand {
  fn drop(&mut self) {
    self.let_go();

    for stood in &self.stood {
      let _ = std::fs::remove_file(&stood.ticket);
    }
  }
}

/// The whole seconds since a moment of `now_ms`, as a waiting line says them.
pub fn seconds_since(came: i64) -> String {
  (((now_ms() - came) as f64) / 1000.0).round().to_string()
}

/// When a close that is waiting next says so.
pub struct Notice {
  every: Duration,
  next: Instant,
}

impl Notice {
  pub fn every(seconds: Option<f64>) -> Self {
    let every = Duration::from_secs_f64(seconds.unwrap_or(CLOSE_LINE.numbers.notice_seconds as f64));

    Self {
      every,
      next: Instant::now() + every,
    }
  }

  /// Whether a whole interval has passed since the last time it was due.
  pub fn due(&mut self) -> bool {
    let due = Instant::now() >= self.next;

    if due {
      self.next = Instant::now() + self.every;
    }

    due
  }
}

/// How often a waiting close looks at its lines.
pub fn look_interval() -> Duration {
  Duration::from_millis(LANES.numbers.poll_milliseconds)
}

/// The lines had, let go when dropped, the watch on its harness stopped with them.
pub struct CloseTurn {
  _stand: CloseStand,
  watching: Option<Arc<AtomicBool>>,
}

impl Drop for CloseTurn {
  fn drop(&mut self) {
    if let Some(watching) = &self.watching {
      watching.store(false, Ordering::Relaxed);
    }
  }
}

/// A close's ask for its lines.
pub struct CloseLineAsk<'a> {
  pub lines: Vec<LineOf>,
  pub env: Env,
  pub say: &'a dyn Fn(&str),
  /// How often it says where it stands, and how often it looks; a test sets both short.
  pub notice_seconds: Option<f64>,
  pub poll: Option<Duration>,
  /// Whether the harness holding the lines is watched, so a harness that dies takes its close with it.
  pub watch: bool,
}

/// The close lines' turn, waited out: had once every close that asked before this one has left them, or none
/// where the harness this close runs for is gone before then.
pub fn take_close_line(ask: &CloseLineAsk<'_>) -> Option<CloseTurn> {
  let job = harness_pid(&ask.env);
  let came = now_ms();
  let mut notice = Notice::every(ask.notice_seconds);
  let mut stand = CloseStand::stand(&ask.lines, &ask.env, None);

  while !stand.try_hold() {
    if job.is_some_and(|job| !process_alive(job)) {
      return None;
    }

    if notice.due() {
      (ask.say)(&stand.waiting_words(came));
    }

    std::thread::sleep(ask.poll.unwrap_or_else(look_interval));
  }

  Some(CloseTurn {
    _stand: stand,
    watching: job.filter(|_| ask.watch).map(watch_harness),
  })
}

/// A seat of the testbed's wide lane held through a close's check, from its static check to the end of its
/// suite, so its steps never wait behind the line between them. It is taken standing next, and before each part
/// a deployment still waiting at the front, its own seat held by another deployment, goes first.
pub struct WideStretch<'a> {
  env: Env,
  checkout: String,
  say: &'a dyn Fn(&str),
  path: Option<PathBuf>,
  poll: Option<Duration>,
  held: Option<TestbedTurn>,
}

impl<'a> WideStretch<'a> {
  /// The stretch of a close standing next, with the environment its commands are handed.
  pub fn new(env: Env, checkout: String, say: &'a dyn Fn(&str)) -> Self {
    Self {
      env,
      checkout,
      say,
      path: None,
      poll: None,
      held: None,
    }
  }

  /// The same on a lock of a test's own, looked at as often as it says.
  pub fn on(mut self, path: PathBuf, poll: Duration) -> Self {
    self.path = Some(path);
    self.poll = Some(poll);
    self
  }

  fn lock(&self) -> PathBuf {
    self.path.clone().unwrap_or_else(|| turn::lock_path(&self.env, Lane::Wide))
  }

  /// Held, a deployment still waiting at the front let in first: false where the harness ended meanwhile.
  pub fn ready(&mut self) -> bool {
    if self.held.is_some() && queue_tickets(&self.lock()).iter().any(|one| one.front && !one.seated) {
      (self.say)(&CLOSE_LINE.stretch.front_first);
      self.release();
    }

    if self.held.is_some() {
      return true;
    }

    let turn = turn::take_lane_turn(&TurnAsk {
      command: CLOSE_LINE.stretch.command.clone(),
      invocation: None,
      lane: Lane::Wide,
      say: self.say,
      path: self.path.clone(),
      env: self.env.clone(),
      checkout: self.checkout.clone(),
      poll: self.poll,
      notice_seconds: None,
    });

    if !turn.had() {
      return false;
    }

    (self.say)(&fill_marks(&CLOSE_LINE.stretch.held, &[("words", &turn.words())]));
    self.held = Some(turn);
    true
  }

  /// The variable a command started inside the stretch is handed, so it runs inside it.
  pub fn held_variable(&self) -> Option<(&'static str, String)> {
    self.held.as_ref().and_then(TestbedTurn::held_variable)
  }

  pub fn release(&mut self) {
    self.held = None;
  }
}
