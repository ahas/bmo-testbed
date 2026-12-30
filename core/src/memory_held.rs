//! The line stalled for memory (docs/testbed.md, 「Memory」): one mark under the data root's
//! `testbed/memory-held/`, begun and refreshed by the waiter refused for memory and taken away once a waiter
//! starts, and the telling of a stall that has stood too long, with the groups that hold the most memory.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, SecondsFormat};
use serde::Serialize;
use serde_json::json;

use crate::events::Event;
use crate::machine_hook::machine_hook;
use crate::memory::{CGROUP_ROOT, proc_number};
use crate::memory_gate::{Verdict, subgroups};
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::process::user_bus;
use crate::queue::{now_ms, queue_tickets};
use crate::turn::{Env, gigabytes};

/// The directory under the data root the stall's mark stands in.
pub const HELD_DIR: &str = "testbed/memory-held";
/// The event a stalled line is told with.
pub const HELD_EVENT: &str = "memory-line-held";

/// The stall of the line under a data root.
#[derive(Clone, Debug)]
pub struct Stall {
  data_root: PathBuf,
}

impl Stall {
  pub fn of(data_root: &Path) -> Self {
    Self {
      data_root: data_root.to_path_buf(),
    }
  }

  fn dir(&self) -> PathBuf {
    self.data_root.join(HELD_DIR)
  }

  /// A waiter refused for memory at `now`: the mark begun, or refreshed where it was refreshed lately enough.
  /// When the stall began, for the one caller that is to tell it, once it has stood its span.
  pub fn looked(&self, now: i64) -> Option<i64> {
    let gate = &LANES.memory_gate;
    let mark = self.dir().join("since");
    let seen = std::fs::metadata(&mark).and_then(|meta| meta.modified()).ok().and_then(millis);
    let standing = seen
      .filter(|seen| now - seen <= gate.held_gap_seconds as i64 * 1000)
      .and_then(|_| std::fs::read_to_string(&mark).ok()?.trim().parse::<i64>().ok());

    let Some(since) = standing else {
      self.ended();
      let _ = std::fs::create_dir_all(self.dir());
      let _ = std::fs::write(&mark, now.to_string());
      self.refresh(&mark, now);

      return None;
    };

    self.refresh(&mark, now);

    if now - since < gate.held_tell_seconds as i64 * 1000 {
      return None;
    }

    let told = self.dir().join(format!("told-{since}"));

    OpenOptions::new().write(true).create_new(true).open(told).ok().map(|_| since)
  }

  fn refresh(&self, mark: &Path, now: i64) {
    let at = UNIX_EPOCH + Duration::from_millis(u64::try_from(now).unwrap_or(0));
    let _ = OpenOptions::new().write(true).open(mark).and_then(|file| file.set_modified(at));
  }

  /// A waiter started, so the line moves: the stall is over.
  pub fn ended(&self) {
    let _ = std::fs::remove_dir_all(self.dir());
  }

  /// The stall told to the machine's hook from a thread of its own, so the wait goes on.
  pub(crate) fn tell(&self, env: &Env, since: i64, verdict: Verdict, lines: Vec<PathBuf>) -> Telling {
    let (data_root, env) = (self.data_root.clone(), env.clone());

    Telling(Some(std::thread::spawn(move || send(&data_root, &env, since, verdict, &lines))))
  }
}

fn millis(at: SystemTime) -> Option<i64> {
  at.duration_since(UNIX_EPOCH)
    .ok()
    .and_then(|since| i64::try_from(since.as_millis()).ok())
}

/// A telling under way, waited for when it goes, so a run that ends first does not cut it off.
#[derive(Debug, Default)]
pub struct Telling(Option<JoinHandle<()>>);

impl Telling {
  pub(crate) fn spawn(tell: impl FnOnce() + Send + 'static) -> Self {
    Self(Some(std::thread::spawn(tell)))
  }
}

impl Drop for Telling {
  fn drop(&mut self) {
    if let Some(telling) = self.0.take() {
      // A telling that panicked has said so.
      let _ = telling.join();
    }
  }
}

/// One control group holding memory: its unit, what it holds that cannot be dropped, and its largest program.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Holder {
  pub unit: String,
  pub description: String,
  pub memory_bytes: u64,
  pub swap_bytes: u64,
  pub program: String,
  pub pid: u32,
  #[serde(skip)]
  pub group: PathBuf,
}

/// The `most` groups under `root` holding the most anonymous and shared memory, swapped out or not: the deepest
/// groups that account for memory, each with the largest program anywhere below it, read from `proc`.
pub fn holders(root: &Path, proc: &Path, most: usize) -> Vec<Holder> {
  let mut found = Vec::new();

  accounted(root, &mut found);
  found.sort_by_key(|holder| std::cmp::Reverse(holder.memory_bytes + holder.swap_bytes));
  found.truncate(most);

  for holder in &mut found {
    if let Some((pid, program)) = largest_program(&holder.group, proc) {
      holder.pid = pid;
      holder.program = program;
    }
  }

  found
}

// Whether the group or one below it accounts for memory; the deepest that do are kept.
fn accounted(group: &Path, found: &mut Vec<Holder>) -> bool {
  let mut below = false;

  // Every child is walked, so none is skipped once one has been found to account.
  for child in subgroups(group) {
    below |= accounted(&child, found);
  }

  let counted = group.join("memory.current").is_file();

  if counted && !below {
    let stat = std::fs::read_to_string(group.join("memory.stat")).unwrap_or_default();
    let stat: BTreeMap<&str, u64> = stat
      .lines()
      .filter_map(|line| line.split_once(' '))
      .filter_map(|(name, value)| Some((name, value.parse().ok()?)))
      .collect();
    let swap = std::fs::read_to_string(group.join("memory.swap.current"));

    found.push(Holder {
      unit: group.file_name().unwrap_or_default().to_string_lossy().into_owned(),
      memory_bytes: ["anon", "shmem"].iter().filter_map(|name| stat.get(name)).sum(),
      swap_bytes: swap.ok().and_then(|swap| swap.trim().parse().ok()).unwrap_or(0),
      group: group.to_path_buf(),
      ..Holder::default()
    });
  }

  counted || below
}

// The process of the group, or of one below it, holding the most, by its number and its name alone: a command
// line may carry a secret.
fn largest_program(group: &Path, proc: &Path) -> Option<(u32, String)> {
  let mut pids = Vec::new();

  members(group, &mut pids);

  let held = |pid: &u32| {
    let status = proc.join(pid.to_string()).join("status");

    ["RssAnon", "VmSwap"].iter().filter_map(|name| proc_number(&status, name)).sum::<u64>()
  };
  let pid = pids.into_iter().max_by_key(held)?;
  let name = std::fs::read_to_string(proc.join(pid.to_string()).join("comm")).ok()?;

  Some((pid, name.trim().to_owned()))
}

fn members(group: &Path, pids: &mut Vec<u32>) {
  let procs = std::fs::read_to_string(group.join("cgroup.procs")).unwrap_or_default();

  pids.extend(procs.lines().filter_map(|line| line.parse::<u32>().ok()));
  subgroups(group).for_each(|child| members(&child, pids));
}

// The unit's description as its manager has it, the user's for a unit under a user's; none where it does not
// answer in time.
fn description(holder: &Holder) -> String {
  let users = holder.group.parent().is_some_and(|above| {
    above.components().any(|part| part.as_os_str().to_string_lossy().starts_with("user@"))
  });
  let asked = Command::new("timeout")
    .arg(LANES.memory_gate.held_describe_seconds.to_string())
    .arg("systemctl")
    .args(users.then_some("--user"))
    .args(["show", "--property=Description", "--value", "--", &holder.unit])
    .env_clear()
    .envs(user_bus())
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output();

  asked
    .ok()
    .filter(|output| output.status.success())
    .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    .unwrap_or_default()
}

fn send(data_root: &Path, env: &Env, since: i64, verdict: Verdict, lines: &[PathBuf]) {
  let words = &LANES.held;
  let waiting: usize = lines
    .iter()
    .map(|line| queue_tickets(line).iter().filter(|ticket| !ticket.seated).count())
    .sum();
  let mut groups = holders(Path::new(CGROUP_ROOT), Path::new("/proc"), LANES.memory_gate.held_groups);

  for group in &mut groups {
    group.description = description(group);
  }

  let (why, needed, available, remaining, percent) = match verdict {
    Verdict::Short {
      available,
      remaining,
      needed,
    } => {
      let why =
        fill_marks(&words.short, &[("needed", &gigabytes(needed)), ("available", &gigabytes(available))]);

      (why, Some(needed), Some(available), Some(remaining), None)
    }
    Verdict::Thrashing { percent } => {
      let why = fill_marks(&words.thrashing, &[("percent", &format!("{percent:.0}"))]);

      (why, None, None, None, Some(percent))
    }
    Verdict::Start | Verdict::Yield | Verdict::Full => return,
  };
  let largest = groups.first().map_or_else(
    || words.unread.clone(),
    |group| {
      fill_marks(
        &words.group,
        &[
          ("unit", &group.unit),
          ("memory", &gigabytes(group.memory_bytes)),
          ("swap", &gigabytes(group.swap_bytes)),
          ("program", &group.program),
          ("pid", &group.pid.to_string()),
        ],
      )
    },
  );
  let minutes = ((now_ms() - since) / 60_000).to_string();
  let summary = fill_marks(
    &words.summary,
    &[
      ("minutes", &minutes),
      ("waiting", &waiting.to_string()),
      ("why", &why),
      ("group", &largest),
    ],
  );
  let since =
    DateTime::from_timestamp_millis(since).map(|since| since.to_rfc3339_opts(SecondsFormat::Millis, true));

  machine_hook(data_root, env).send(&Event {
    name: HELD_EVENT,
    commit: None,
    summary,
    detail: json!({
      "since": since,
      "waiting": waiting,
      "needed_bytes": needed,
      "available_bytes": available,
      "remaining_bytes": remaining,
      "pressure_percent": percent,
      "groups": groups,
    }),
  });
}
