//! The repository's close line (docs/testbed.md, 「The close line」): every close of one repository on this
//! machine stands in it, a close stands in the lines of all its repositories at once, and it holds them all as
//! the line's order allows (`close_order`). A close waits its turn out while its harness lives, saying where it
//! stands as it waits, and leaves the lines once its harness is gone. And the close's hold on the wide lane
//! through each part of its check.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::close_order::{Ahead, Blocker, Why, choose, may_land, protected};
use crate::close_wait::{Blocked, CloseWait, Waits};
use crate::declaration::Repository;
use crate::memory_held::Telling;
use crate::policy::close_line::CLOSE_LINE;
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::process::{own_process_mark, process_alive, process_named};
use crate::queue::{
  QueueTicket, clear_passed, hold_gate, holder_record_path, mark_passed, now_ms, queue_tickets,
  reword_ticket, stand_together, ticket_path, try_flock,
};
use crate::turn::{self, Env, Lane, TestbedTurn, TurnAsk, harness_pid, scope_of, watch_harness};

// The lock every stand in the lines and every write of their tickets is made under; its name keeps it out of the lines' own lock files.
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
  /// The lock of every line its close stands in.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub locks: Vec<PathBuf>,
  /// The tickets of the closes its commits stand on; none until it has said a commit.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub under: Option<Vec<String>>,
  /// It failed over a close ahead, and stands on main alone.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub doubted: bool,
  /// It passes no close: a lock commit, or a push by hand.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub follows: bool,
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

/// What a close stands on in one of its lines: the commit of the newest close it stands on there, or the remote's
/// main where it stands on none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Onto {
  pub checkout: String,
  pub commit: Option<String>,
  /// The checkout of the close that commit is in.
  pub from: Option<String>,
  /// The names of the repositories the closes it stands on in this line hold.
  pub also_holds: Vec<String>,
  /// How many of the closes that passed this one have left.
  pub passed: usize,
}

// A close's ticket in one of its lines, and the words it stands under.
struct Stood {
  line: PathBuf,
  ticket: PathBuf,
  entry: CloseEntry,
}

impl Stood {
  // The ticket's name, the same in every line of its close.
  fn name(&self) -> String {
    self
      .ticket
      .file_name()
      .map(|name| name.to_string_lossy().into_owned())
      .unwrap_or_default()
  }

  // Those of its line's living tickets that stand ahead of its own.
  fn ahead_of(&self, queue: &[QueueTicket]) -> Vec<QueueTicket> {
    let own = self.name();

    queue.iter().take_while(|ticket| ticket.name < own).cloned().collect()
  }

  fn ahead(&self) -> Vec<QueueTicket> {
    self.ahead_of(&queue_tickets(&self.line))
  }

  fn reword(&self) {
    reword_ticket(&self.ticket, &serde_json::to_string(&self.entry).unwrap_or_default());
  }
}

// A close ahead as the order's rules read it, and its entry in each line it shares with the one looking.
#[derive(Default)]
struct Seen {
  order: Ahead,
  entries: BTreeMap<PathBuf, CloseEntry>,
}

// A close this one stands on, with the commits it was picked at.
struct Picked {
  name: String,
  commits: BTreeMap<PathBuf, String>,
}

/// A close's place in the lines of all its repositories, given up when dropped: its records and tickets taken
/// away and the locks it holds let go.
pub struct CloseStand {
  stood: Vec<Stood>,
  held: Vec<File>,
  gate: PathBuf,
  // The closes it stands on, none until they are settled; an empty pick stands on main.
  picked: Option<Vec<Picked>>,
  // The close whose commit the pick waits for, and the one that kept it from its lines at its last try.
  unsaid: Option<Blocked>,
  kept: Option<Blocked>,
  waits: Waits,
}

impl CloseStand {
  /// Stood in every line of `lines` at once; `checked` is none for a close that takes its lines without saying
  /// where its check stands.
  pub fn stand(lines: &[LineOf], env: &Env, checked: Option<bool>) -> Self {
    Self::stood(lines, env, checked, false)
  }

  /// The same for a stand that passes no close: a lock commit, or a push by hand.
  pub fn follow(lines: &[LineOf], env: &Env, checked: Option<bool>) -> Self {
    Self::stood(lines, env, checked, true)
  }

  fn stood(lines: &[LineOf], env: &Env, checked: Option<bool>, follows: bool) -> Self {
    let holds: Vec<String> = lines.iter().map(|line| line.repository.clone()).collect();
    let locks: Vec<PathBuf> = lines.iter().map(|line| line.lock.clone()).collect();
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
        locks: locks.clone(),
        under: None,
        doubted: false,
        follows,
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
      gate,
      picked: None,
      unsaid: None,
      kept: None,
      waits: Waits::default(),
    }
  }

  // The living tickets of each of its lines, read once for all that one look judges.
  fn queues(&self) -> Vec<Vec<QueueTicket>> {
    self.stood.iter().map(|stood| queue_tickets(&stood.line)).collect()
  }

  // The closes ahead in any of its lines, oldest first.
  fn seen(&self, queues: &[Vec<QueueTicket>]) -> Vec<Seen> {
    let mut seen: BTreeMap<String, Seen> = BTreeMap::new();

    for (stood, queue) in self.stood.iter().zip(queues) {
      let holder = read_holder(&stood.line);

      for ticket in stood.ahead_of(queue) {
        let entry = entry_of(&ticket);
        let one = seen.entry(ticket.name.clone()).or_default();
        let order = &mut one.order;

        order.name = ticket.name;
        order.lines.extend(entry.locks.iter().cloned().chain([stood.line.clone()]));
        if let Some(commit) = &entry.commit {
          order.commits.insert(stood.line.clone(), commit.clone());
        }
        order.under = entry.under.clone();
        order.doubted = entry.doubted;
        order.checked = entry.checked == Some(true);
        order.follows = entry.follows;
        order.passed = order.passed.max(ticket.passed.len());
        order.holding |= holder.as_ref().is_some_and(|holder| {
          (holder.pid, holder.asked, &holder.checkout) == (entry.pid, entry.asked, &entry.checkout)
        });
        one.entries.insert(stood.line.clone(), entry);
      }
    }

    seen.into_values().collect()
  }

  // The tickets that have passed it.
  fn passers(&self, queues: &[Vec<QueueTicket>]) -> BTreeSet<String> {
    let own = self.stood.first().map(Stood::name).unwrap_or_default();

    queues
      .iter()
      .flatten()
      .filter(|ticket| ticket.name == own)
      .flat_map(|ticket| ticket.passed.iter().cloned())
      .collect()
  }

  // What it stands on, kept while the closes picked stand at the same commits: one that left is dropped, and a
  // changed commit picks anew. A doubted close, and one passed as often as the line allows, stands on main.
  fn settle(&mut self, seen: &[Seen], passed: usize) {
    self.unsaid = None;

    let alone = self
      .stood
      .iter()
      .any(|stood| stood.entry.doubted || protected(stood.entry.follows, passed));

    if alone {
      self.picked = Some(Vec::new());
      return;
    }

    let standing = |name: &str| seen.iter().find(|one| one.order.name == name);
    let moved = self
      .picked
      .iter()
      .flatten()
      .any(|picked| standing(&picked.name).is_some_and(|one| one.order.commits != picked.commits));

    if let Some(picked) = self.picked.as_mut().filter(|_| !moved) {
      picked.retain(|picked| standing(&picked.name).is_some());
      return;
    }

    let own: BTreeSet<PathBuf> = self.stood.iter().map(|stood| stood.line.clone()).collect();
    let ahead: Vec<Ahead> = seen.iter().map(|one| one.order.clone()).collect();

    let chosen = choose(&own, &ahead);

    if let Err(blocker) = &chosen {
      self.unsaid = self.blocked_by(seen, blocker);
    }
    self.picked = chosen.ok().map(|names| {
      names
        .into_iter()
        .filter_map(|name| {
          let commits = seen.iter().find(|one| one.order.name == name)?.order.commits.clone();

          Some(Picked { name, commits })
        })
        .collect()
    });
  }

  // The repositories of a close that are this one's too.
  fn shared(&self, entry: &CloseEntry) -> Vec<String> {
    let own = self.stood.first().map(|stood| stood.entry.holds.as_slice()).unwrap_or_default();

    entry.holds.iter().filter(|held| own.contains(held)).cloned().collect()
  }

  fn blocked_by(&self, seen: &[Seen], blocker: &Blocker) -> Option<Blocked> {
    let one = seen.iter().find(|one| one.order.name == blocker.name)?;
    let entry = one.entries.values().next()?;

    Some(Blocked {
      ticket: blocker.name.clone(),
      lines: one.order.lines.clone(),
      entry: entry.clone(),
      why: blocker.why,
      repositories: self.shared(entry),
    })
  }

  // The close holding the line at `lock`, which may stand behind this one, having passed it.
  fn blocked_by_holder(&self, lock: &Path) -> Option<Blocked> {
    let holder = read_holder(lock)?;
    let ticket = queue_tickets(lock).into_iter().find(|ticket| {
      let entry = entry_of(ticket);

      (entry.pid, entry.asked, &entry.checkout) == (holder.pid, holder.asked, &holder.checkout)
    })?;

    Some(Blocked {
      ticket: ticket.name,
      lines: holder.locks.iter().cloned().chain([lock.to_path_buf()]).collect(),
      why: Why::Held,
      repositories: self.shared(&holder),
      entry: holder,
    })
  }

  /// The close this one waits for: the one that kept it from its lines, else the one whose commit it has still to
  /// stand on; none where neither.
  pub fn blocked(&self) -> Option<&Blocked> {
    self.kept.as_ref().or(self.unsaid.as_ref())
  }

  /// Counts the wait up to now against what keeps the close waiting. Asked once a look.
  pub fn note_wait(&mut self) {
    let blocked = self.kept.as_ref().or(self.unsaid.as_ref());

    self.waits.look(now_ms(), blocked);
  }

  /// How long it has waited behind each close, as far as counted.
  pub fn waits(&self) -> Vec<CloseWait> {
    self.waits.waited()
  }

  /// The wait behind one close told to the machine's hook, once it has lasted the policy's span and no close
  /// waiting behind that one has told it.
  pub fn tell_held(&mut self, data_root: &Path, env: &Env) -> Option<Telling> {
    let own = &self.stood.first()?.entry;
    let gate = &self.gate;

    self.waits.tell(now_ms(), &|| hold_gate(gate), data_root, env, own)
  }

  /// What the close stands on in each of its lines, in their order; none while a close it would stand on has
  /// said no commit.
  pub fn ontos(&mut self) -> Option<Vec<Onto>> {
    let _gate = hold_gate(&self.gate);
    let queues = self.queues();
    let seen = self.seen(&queues);
    let passers = self.passers(&queues);

    self.settle(&seen, passers.len());

    let picked: Vec<&Seen> = self
      .picked
      .as_ref()?
      .iter()
      .filter_map(|picked| seen.iter().find(|one| one.order.name == picked.name))
      .collect();
    let living: BTreeSet<&String> = queues.iter().flatten().map(|ticket| &ticket.name).collect();
    let passed = passers.iter().filter(|passer| !living.contains(passer)).count();

    Some(
      self
        .stood
        .iter()
        .map(|stood| {
          let here: Vec<&CloseEntry> =
            picked.iter().filter_map(|one| one.entries.get(&stood.line)).collect();
          let newest = here.last();
          let mut also_holds: Vec<String> = here.iter().flat_map(|one| one.holds.clone()).collect();

          also_holds.sort();
          also_holds.dedup();

          Onto {
            checkout: stood.entry.checkout.clone(),
            commit: newest.and_then(|newest| newest.commit.clone()),
            from: newest.map(|newest| newest.checkout.clone()),
            also_holds,
            passed,
          }
        })
        .collect(),
    )
  }

  /// The same in its `at`th line alone.
  pub fn onto(&mut self, at: usize) -> Option<Onto> {
    self.ontos()?.into_iter().nth(at)
  }

  /// The close stands on `commit` in its `at`th line, its check still to pass; locks it held are let go.
  pub fn stands(&mut self, at: usize, commit: String) {
    let _gate = hold_gate(&self.gate);

    if self.picked.is_none() {
      let queues = self.queues();

      self.settle(&self.seen(&queues), self.passers(&queues).len());
    }

    let under: Option<Vec<String>> =
      self.picked.as_ref().map(|picked| picked.iter().map(|one| one.name.clone()).collect());

    self.let_go();
    self.kept = None;
    self.stood[at].entry.commit = Some(commit);

    for stood in &mut self.stood {
      stood.entry.checked = Some(false);
      stood.entry.under.clone_from(&under);
      stood.reword();
    }
  }

  /// The check passed, which counts once the close stands on a commit in every line.
  pub fn checked(&mut self) {
    if self.stood.iter().any(|stood| stood.entry.commit.is_none()) {
      return;
    }

    let _gate = hold_gate(&self.gate);

    for stood in &mut self.stood {
      stood.entry.checked = Some(true);
      stood.reword();
    }
  }

  /// The close failed over a close ahead: it keeps its place, stands on main alone from now on with no commit
  /// said, and starts again as one nothing has passed.
  pub fn doubt(&mut self) {
    let _gate = hold_gate(&self.gate);

    self.let_go();
    self.picked = Some(Vec::new());
    self.unsaid = None;
    self.kept = None;

    for stood in &mut self.stood {
      stood.entry.commit = None;
      stood.entry.under = Some(Vec::new());
      stood.entry.doubted = true;
      stood.entry.checked = Some(false);
      stood.reword();
      clear_passed(&stood.ticket);
    }
  }

  /// Whether the close has still to pass its check.
  pub fn checking(&self) -> bool {
    self.stood.iter().any(|stood| stood.entry.checked == Some(false))
  }

  /// Whether it holds its lines.
  pub fn holds(&self) -> bool {
    !self.held.is_empty()
  }

  /// Whether any close stands ahead of it.
  pub fn behind(&self) -> bool {
    self.stood.iter().any(|stood| !stood.ahead().is_empty())
  }

  // What the order keeps it from its lines for, judged by what its commits stand on.
  fn judge(&self, seen: &[Seen]) -> Result<(), Blocker> {
    let Some(entry) = self.stood.first().map(|stood| &stood.entry) else { return Ok(()) };
    let ahead: Vec<Ahead> = seen.iter().map(|one| one.order.clone()).collect();

    may_land(entry.follows, entry.under.as_deref().unwrap_or_default(), &ahead)
  }

  /// Takes every line's lock, where the close has nothing left to check and may pass every close still ahead:
  /// all or none, so no close keeps one while it waits for another. Each close so passed is marked. True only as
  /// the locks are taken.
  pub fn try_hold(&mut self) -> bool {
    if self.holds() || self.checking() {
      self.kept = None;
      return false;
    }

    let seen = self.seen(&self.queues());

    if let Err(blocker) = self.judge(&seen) {
      self.kept = self.blocked_by(&seen, &blocker);
      return false;
    }

    let _gate = hold_gate(&self.gate);
    // Judged again where no ticket can change under it.
    let seen = self.seen(&self.queues());

    if let Err(blocker) = self.judge(&seen) {
      self.kept = self.blocked_by(&seen, &blocker);
      return false;
    }

    let mut held = Vec::new();

    for stood in &self.stood {
      let Some(lock) = try_flock(&stood.line) else {
        self.kept = self.blocked_by_holder(&stood.line);
        return false;
      };

      held.push(lock);
    }

    let since = Some(now_ms());

    for stood in &self.stood {
      let record = CloseEntry {
        since,
        ..stood.entry.clone()
      };
      let words = serde_json::to_string(&record).unwrap_or_default();
      let _ = std::fs::write(holder_record_path(&stood.line), words);
    }

    let own = self.stood.first().map(Stood::name).unwrap_or_default();

    for one in &seen {
      for lock in &one.order.lines {
        mark_passed(&ticket_path(lock, &one.order.name), &own);
      }
    }

    self.kept = None;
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

  /// Where the close stands: how long it has waited and for which close.
  pub fn waiting_words(&self) -> String {
    let came = self.waits.since().unwrap_or_else(now_ms);
    let blocked = self.blocked().map_or_else(|| CLOSE_LINE.line.nobody.clone(), Blocked::words);

    fill_marks(&CLOSE_LINE.line.waiting, &[("seconds", &seconds_since(came)), ("blocked", &blocked)])
  }
}

impl Drop for CloseStand {
  fn drop(&mut self) {
    let _gate = hold_gate(&self.gate);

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

/// The close lines' turn, waited out by a stand that passes no close: had once every close that asked before this
/// one has left them, or none where the harness this close runs for is gone before then.
pub fn take_close_line(ask: &CloseLineAsk<'_>) -> Option<CloseTurn> {
  let job = harness_pid(&ask.env);
  let mut notice = Notice::every(ask.notice_seconds);
  let mut stand = CloseStand::follow(&ask.lines, &ask.env, None);

  while !stand.try_hold() {
    if job.is_some_and(|job| !process_alive(job)) {
      return None;
    }

    stand.note_wait();
    if notice.due() {
      (ask.say)(&stand.waiting_words());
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
