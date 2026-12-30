//! The manager's scopes (docs/checks.md, 「The static check」; docs/suite.md, 「A fence of its own」): what one
//! holds its processes to, the calls that start one and move a process into it, and the seams a test stands in
//! for the manager through.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::policy::fill_marks;
use crate::policy::suite::SUITE;
use crate::process::user_bus;

const GIB: u64 = 1024 * 1024 * 1024;

/// What the scope holds the run to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FenceLimits {
  pub memory_gb: u64,
  pub swap_gb: u64,
  pub tasks: u64,
}

/// The manager's own call that moves a process already running into the scope `unit`, which it started.
pub fn attach_call(unit: &str, pid: u32) -> Vec<String> {
  [
    "busctl",
    "--user",
    "call",
    "org.freedesktop.systemd1",
    "/org/freedesktop/systemd1",
    "org.freedesktop.systemd1.Manager",
    "AttachProcessesToUnit",
    "ssau",
    unit,
    "",
    "1",
  ]
  .map(str::to_owned)
  .into_iter()
  .chain(std::iter::once(pid.to_string()))
  .collect()
}

/// The manager's own call that starts a scope around a process already running, in `slice`.
pub fn fence_call(unit: &str, slice: &str, pid: u32, limits: FenceLimits) -> Vec<String> {
  let properties = [
    ("MemoryMax", "t", (limits.memory_gb * GIB).to_string()),
    ("MemorySwapMax", "t", (limits.swap_gb * GIB).to_string()),
    ("TasksMax", "t", limits.tasks.to_string()),
    ("OOMPolicy", "s", "continue".to_owned()),
    ("Slice", "s", slice.to_owned()),
    ("CollectMode", "s", "inactive-or-failed".to_owned()),
    // Delegated, so the manager may move a process into it after it started: one from a login session's scope.
    ("Delegate", "b", "true".to_owned()),
  ];
  let mut call: Vec<String> = [
    "busctl",
    "--user",
    "call",
    "org.freedesktop.systemd1",
    "/org/freedesktop/systemd1",
    "org.freedesktop.systemd1.Manager",
    "StartTransientUnit",
    "ssa(sv)a(sa(sv))",
  ]
  .map(str::to_owned)
  .to_vec();

  call.extend([unit.to_owned(), "fail".to_owned(), (properties.len() + 1).to_string()]);
  call.extend(["PIDs", "au", "1"].map(str::to_owned));
  call.push(pid.to_string());

  for (name, kind, value) in properties {
    call.extend([name.to_owned(), kind.to_owned(), value]);
  }

  call.push("0".to_owned());
  call
}

/// Why the manager cannot be reached from such an environment, or none where it can.
pub fn user_bus_refusal(env: &[(String, String)]) -> Option<String> {
  let runtime = env
    .iter()
    .find(|(name, _)| name == "XDG_RUNTIME_DIR")
    .map_or("", |(_, value)| value.as_str());

  if runtime.is_empty() {
    return Some(SUITE.lines.no_runtime.clone());
  }

  let at = Path::new(runtime);

  if at.join("systemd").join("private").exists() || at.join("bus").exists() {
    return None;
  }

  Some(fill_marks(&SUITE.lines.no_socket, &[("runtime", runtime)]))
}

fn cgroup_of(pid: &str) -> String {
  std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default()
}

/// What the fence is built on, handed in so a test can stand in for the manager.
pub trait FenceSeams {
  fn pid(&self) -> u32;
  /// The environment a call to the manager is handed.
  fn env(&self) -> Vec<(String, String)>;
  /// The manager asked: whether it took the call, and what it said.
  fn call(&mut self, command: &[String], env: &[(String, String)]) -> (bool, String);
  /// A process's control group, as `/proc/<pid>/cgroup` names it.
  fn cgroup(&mut self, pid: u32) -> String;
  fn pause(&mut self);
  /// Raises the process's own OOM score to the most; its children inherit it.
  fn offer_first(&mut self);
  /// Whether a command started into a step's fence moves itself into it, or is moved there by the manager at
  /// once: a process in a login session's scope, such as a run over `ssh`, may not move itself.
  fn moves_itself(&self) -> bool {
    true
  }
}

/// The fence as this process stands.
pub struct LiveFence;

impl FenceSeams for LiveFence {
  fn pid(&self) -> u32 {
    std::process::id()
  }

  fn env(&self) -> Vec<(String, String)> {
    user_bus()
  }

  fn call(&mut self, command: &[String], env: &[(String, String)]) -> (bool, String) {
    let asked = Command::new(&command[0])
      .args(&command[1..])
      .env_clear()
      .envs(env.iter().map(|(name, value)| (name, value)))
      .stdin(Stdio::null())
      .output();

    match asked {
      Ok(output) => (
        output.status.success(),
        format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
          .trim()
          .to_owned(),
      ),
      Err(why) => (false, why.to_string()),
    }
  }

  fn cgroup(&mut self, pid: u32) -> String {
    cgroup_of(&pid.to_string())
  }

  fn pause(&mut self) {
    std::thread::sleep(Duration::from_millis(SUITE.numbers.fence_move_poll_ms));
  }

  fn offer_first(&mut self) {
    // A score that cannot be raised leaves the run as the kernel would have judged it anyway.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
  }
}

/// Asks the manager for the scope `unit` in `slice` around the process `pid`, and waits, briefly and bounded,
/// until that process's control group names it, since the manager answers before the move is carried out.
/// Answers the scope's group, its path under the cgroup root, or why the process does not stand in it.
pub fn start_scope(
  unit: &str,
  slice: &str,
  pid: u32,
  limits: FenceLimits,
  env: &[(String, String)],
  seams: &mut dyn FenceSeams,
) -> Result<String, String> {
  let (taken, said) = seams.call(&fence_call(unit, slice, pid, limits), env);

  if !taken {
    return Err(fill_marks(&SUITE.lines.fence_refused, &[("said", &said)]));
  }

  let scope = format!("/{unit}");
  let group = |seams: &mut dyn FenceSeams| {
    seams
      .cgroup(pid)
      .lines()
      .map(|line| line.trim_start_matches("0::").to_owned())
      .find(|path| path.ends_with(&scope))
  };

  for _ in 0..SUITE.numbers.fence_move_tries {
    if let Some(found) = group(seams) {
      return Ok(found);
    }

    seams.pause();
  }

  group(seams).ok_or_else(|| fill_marks(&SUITE.lines.fence_not_moved, &[("unit", unit)]))
}
