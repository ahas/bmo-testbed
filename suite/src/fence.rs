//! The fence a run of the suite stands in (docs/suite.md, 「A fence of its own」): once its turn has
//! come the run asks the user's service manager to move it into a transient scope of its own with a memory
//! ceiling, so a runaway test is killed there rather than filling the machine; and every process of the run
//! offers itself first to the kernel's OOM killer.

use std::path::Path;

use bmo_testbed_core::fence::{FenceLimits, FenceSeams, start_scope, user_bus_refusal};
use bmo_testbed_core::placement::DEPLOY_UNIT_VARIABLE;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::process::command_line;
use bmo_testbed_core::step_fence::{CHECK_SLICE, STEP_MARK, step_limits};
use bmo_testbed_core::turn::leading_number;

/// The start of the name of the scope a testbed run stands in.
pub const RUN_MARK: &str = "bmo-run-";

/// The limits: the gigabytes the declaration names unless `BMO_SUITE_MEMORY_GB` names another positive
/// number.
pub fn fence_limits(declared_gb: u64, memory: Option<&str>) -> FenceLimits {
  let named = memory.and_then(leading_number).filter(|given| *given > 0);

  FenceLimits {
    memory_gb: named.map_or(declared_gb, |given| given as u64),
    swap_gb: SUITE.numbers.fence_swap_gb,
    tasks: SUITE.numbers.fence_tasks,
  }
}

/// Cargo's jobs inside the fence: as many as its memory holds at a build job's peak, never more than the
/// run's width nor fewer than one. A caller's own smaller number stands.
pub fn fenced_build_jobs(limits: FenceLimits, width: usize, given: Option<&str>) -> usize {
  let held =
    (limits.memory_gb * 10 / SUITE.numbers.build_job_tenths_gb).clamp(1, width.max(1) as u64) as usize;

  match given.and_then(leading_number).filter(|named| *named > 0) {
    Some(named) => (named as usize).min(held),
    None => held,
  }
}

/// The slice the suite's units run in: a run's fence, the daily whole run and the test server, one of this
/// repository's `units/` (docs/deploy.md, 「The slices」).
pub const SUITE_SLICE: &str = "bmo-suite.slice";

const FENCE_MARK: &str = "bmo-suite-";

/// The scope a run with this process id stands in.
pub fn fence_unit(pid: u32) -> String {
  format!("{FENCE_MARK}{pid}.scope")
}

/// The pattern the user's service manager matches every run's scope by.
pub fn fence_units() -> String {
  format!("{FENCE_MARK}*.scope")
}

/// Whether the manager's listing of the scopes `fence_units` matches names one other than the scope of the
/// run with this process id.
pub fn other_fence_listed(listed: &str, pid: u32) -> bool {
  let own = fence_unit(pid);

  listed
    .lines()
    .filter_map(|line| line.split_whitespace().find(|word| word.starts_with(FENCE_MARK)))
    .any(|unit| unit != own)
}

fn none(why: &str) -> String {
  fill_marks(&SUITE.lines.fence_none, &[("mark", &SUITE.lines.mark), ("why", why)])
}

/// Moves the run into its scope and says, on one line under the mark, where it now stands. The manager
/// answers before the move is carried out, so the run waits, briefly and bounded, until its own control
/// group names the scope; a run that could not be moved says why and runs where it is.
pub fn fence_suite(limits: FenceLimits, seams: &mut dyn FenceSeams) -> String {
  seams.offer_first();

  let env = seams.env();

  if let Some(refused) = user_bus_refusal(&env) {
    return none(&refused);
  }

  let pid = seams.pid();
  let unit = fence_unit(pid);

  if let Err(why) = start_scope(&unit, SUITE_SLICE, pid, limits, &env, seams) {
    return none(&why);
  }

  fill_marks(
    &SUITE.lines.fence_held,
    &[
      ("mark", &SUITE.lines.mark),
      ("unit", &unit),
      ("memory", &limits.memory_gb.to_string()),
      ("swap", &limits.swap_gb.to_string()),
      ("tasks", &limits.tasks.to_string()),
    ],
  )
}

/// The scope of the testbed run with this process id.
pub fn run_unit(pid: u32) -> String {
  format!("{RUN_MARK}{pid}.scope")
}

/// Moves a testbed run into a scope of its own in the check slice, under a check step's limits, so what it
/// takes counts there and not against whoever asked for it. A run already in a testbed scope stays, as does a
/// deployment's, and one the manager gives no scope goes on where it stands.
pub fn fence_run(seams: &mut dyn FenceSeams) {
  let env = seams.env();
  let deployment = env.iter().any(|(name, value)| name == DEPLOY_UNIT_VARIABLE && !value.is_empty());
  let pid = seams.pid();

  if deployment || fenced(&seams.cgroup(pid)) || user_bus_refusal(&env).is_some() {
    return;
  }

  let _ = start_scope(&run_unit(pid), CHECK_SLICE, pid, step_limits(), &env, seams);
}

fn fenced(cgroup: &str) -> bool {
  cgroup.lines().flat_map(|line| line.split('/')).any(|part| {
    part.ends_with(".scope") && [RUN_MARK, STEP_MARK, FENCE_MARK].iter().any(|mark| part.starts_with(mark))
  })
}

/// What emptying the fence reads and kills, handed in so a test can stand in for the kernel.
pub trait ClearSeams {
  fn pid(&self) -> u32;
  /// The process's own control group, as `/proc/self/cgroup` names it.
  fn cgroup(&mut self) -> String;
  /// The processes in a control group, by its path under the cgroup root.
  fn members(&mut self, group: &str) -> Vec<u32>;
  /// A process's command line, empty once it has gone.
  fn command(&mut self, pid: u32) -> String;
  fn kill(&mut self, pid: u32);
}

/// The scope as the kernel holds it.
pub struct LiveClear;

impl ClearSeams for LiveClear {
  fn pid(&self) -> u32 {
    std::process::id()
  }

  fn cgroup(&mut self) -> String {
    std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default()
  }

  fn members(&mut self, group: &str) -> Vec<u32> {
    std::fs::read_to_string(
      Path::new("/sys/fs/cgroup").join(group.trim_start_matches('/')).join("cgroup.procs"),
    )
    .unwrap_or_default()
    .lines()
    .filter_map(|line| line.trim().parse().ok())
    .collect()
  }

  fn command(&mut self, pid: u32) -> String {
    command_line(i64::from(pid)).unwrap_or_default()
  }

  fn kill(&mut self, pid: u32) {
    // SAFETY: a kill of a process the run's own scope holds.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
  }
}

/// Kills whatever the files left in the run's own scope, so the scope goes with the run, and names them on
/// one line under the mark. A run that is not in its own scope shares its caller's control group and kills
/// nothing.
pub fn clear_fence(seams: &mut dyn ClearSeams) -> Option<String> {
  let me = seams.pid();
  let unit = fence_unit(me);
  let group = seams
    .cgroup()
    .lines()
    .map(|line| line.trim_start_matches("0::").to_owned())
    .find(|path| path.ends_with(&format!("/{unit}")))?;
  let left: Vec<u32> = seams.members(&group).into_iter().filter(|pid| *pid != me).collect();

  if left.is_empty() {
    return None;
  }

  let named: Vec<String> = left
    .iter()
    .map(|pid| {
      let command = seams.command(*pid);

      format!("{pid} {}", if command.is_empty() { SUITE.lines.gone.clone() } else { command })
    })
    .collect();

  for pid in &left {
    seams.kill(*pid);
  }

  Some(fill_marks(
    &SUITE.lines.fence_killed,
    &[
      ("mark", &SUITE.lines.mark),
      ("count", &left.len().to_string()),
      ("processes", if left.len() == 1 { &SUITE.lines.process } else { &SUITE.lines.processes }),
      ("unit", &unit),
      ("named", &named.join("; ")),
    ],
  ))
}
