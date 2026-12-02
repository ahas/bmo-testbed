//! Every deploy run runs in a transient user unit of its own (docs/deploy.md, 「Where a deployment runs」).
//! A deployment moves the deploy tree and restarts the repository's services, and a run that is its
//! caller's child dies with that caller — a shell's command timeout, a closed terminal — leaving it half
//! laid. Where the caller stands is never read: a run not already inside a deployment's unit starts one and
//! ends, whoever called it.
//!
//! This is the mechanism alone. What a verb's unit is called, what it is handed and which of its runs go
//! through here are the verb's own.

use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;

use crate::run::{Ran, run_quiet};

/// The variable a deployment's unit is started with, naming the unit; every process in it inherits it.
pub const DEPLOY_UNIT_MARKER: &str = "BMO_DEPLOY_UNIT";

/// What every deployment's unit is called by, which is how a reader finds the ones at work.
pub const DEPLOY_UNIT_PREFIX: &str = "bmo-deploy-";

/// What the unit a deployment starts its backup upload in is called by.
pub const UPLOAD_UNIT_PREFIX: &str = "bmo-backup-upload-";

/// The slice every deployment's unit runs in, one of this repository's `units/` (docs/deploy.md, 「The
/// slices」).
pub const DEPLOY_SLICE: &str = "bmo-deploy.slice";

/// The slice a deployment's backup upload runs in, beside the data backup's services.
pub const BACKUP_SLICE: &str = "bmo-backup.slice";

/// The unit this process stands in as a deployment, or none where it stands in none.
pub fn deploy_unit_of_process() -> Option<String> {
  std::env::var(DEPLOY_UNIT_MARKER).ok().filter(|unit| !unit.is_empty())
}

/// The control group this process stands in, as the unified hierarchy names it; none where it names none.
pub fn own_cgroup() -> Option<String> {
  std::fs::read_to_string("/proc/self/cgroup")
    .ok()?
    .lines()
    .find_map(|line| line.strip_prefix("0::"))
    .map(str::trim)
    .filter(|path| !path.is_empty())
    .map(str::to_owned)
}

/// Puts this process back into a control group it stood in before, so what it says afterwards is read from
/// the journal of the unit that group belongs to. A process already there is left alone, and a move the
/// kernel refuses is reported with nothing changed about the run.
pub fn move_to_cgroup(cgroup: &str) -> Result<(), String> {
  if own_cgroup().as_deref() == Some(cgroup) {
    return Ok(());
  }

  let at = Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/')).join("cgroup.procs");

  std::fs::write(&at, format!("{}\n", std::process::id())).map_err(|why| why.to_string())
}

/// A fresh deployment unit's name: `bmo-deploy-<stamp>-<call>`. `now_ms` is the millisecond the call asked,
/// written as the stamp, and `call` the process the call runs in, written beside it: the service manager
/// refuses a unit whose name already stands, and two calls asked in one millisecond are two processes.
pub fn deploy_unit_name(now_ms: i64, call: u32) -> String {
  format!("{DEPLOY_UNIT_PREFIX}{now_ms}-{call}")
}

/// A fresh backup upload unit's name: `bmo-backup-upload-<stamp>-<call>`, its parts as a deployment unit's.
pub fn upload_unit_name(now_ms: i64, call: u32) -> String {
  format!("{UPLOAD_UNIT_PREFIX}{now_ms}-{call}")
}

/// The moment a deployment unit's name carries, none where it carries none: the stamp part, standing
/// between the prefix and the call.
pub fn deploy_unit_stamp(unit: &str) -> Option<i64> {
  unit.strip_prefix(DEPLOY_UNIT_PREFIX)?.split('-').next()?.parse().ok()
}

/// What a deployment's unit is started with.
#[derive(Debug, Clone)]
pub struct DeployUnitStart {
  pub unit: String,
  /// The slice the unit runs in, which says in the journal what kind of work it is.
  pub slice: String,
  /// The tree the run starts in.
  pub cwd: PathBuf,
  /// The command the unit runs, the program first.
  pub command: Vec<String>,
  /// What the unit is handed beyond `PATH` and the marker: the roots the caller resolved.
  pub env: Vec<(String, String)>,
}

/// The whole systemd-run line. A transient unit is started by the user manager rather than by the caller,
/// so it inherits nothing of the caller's environment but what is named here.
pub fn deploy_unit_line(start: &DeployUnitStart, path: &str) -> Vec<String> {
  let mut line = vec![
    "systemd-run".to_owned(),
    "--user".to_owned(),
    "--quiet".to_owned(),
    "--collect".to_owned(),
    format!("--unit={}", start.unit),
    format!("--slice={}", start.slice),
    format!("--setenv={DEPLOY_UNIT_MARKER}={}", start.unit),
    format!("--setenv=PATH={path}"),
  ];

  line.extend(start.env.iter().map(|(name, value)| format!("--setenv={name}={value}")));
  line.push(format!("--working-directory={}", start.cwd.display()));
  line.extend(start.command.iter().cloned());

  line
}

/// How a caller is told where its run went.
pub fn deploy_unit_notice(unit: &str) -> String {
  fill_shown(&DEPLOY.unit.notice, &[("unit", &unit)])
}

/// Starts the unit with the `PATH` it is handed, reaching the user bus from whatever line the caller was
/// run on.
pub fn start_deploy_unit(start: &DeployUnitStart, path: &str) -> Ran {
  run_quiet(&deploy_unit_line(start, path), None)
}

/// The one ending of a run that was called outside a deployment's unit: the unit is started and the caller
/// told where to read it, exiting 0, or the start failed, nothing runs in the caller's place, and the run
/// is refused.
pub fn hand_off(start: &DeployUnitStart, path: &str, say: &dyn Fn(&str)) -> u8 {
  let started = start_deploy_unit(start, path);

  if !started.ok {
    say(&fill_shown(
      &DEPLOY.unit.not_started,
      &[("unit", &start.unit), ("said", &first_chars(&started.out, DEPLOY.numbers.quoted_chars))],
    ));

    return REFUSED_EXIT_CODE;
  }

  say(&deploy_unit_notice(&start.unit));

  0
}

/// The command a verb runs itself again with in its unit: this binary and the words it was given.
pub fn this_again() -> Vec<String> {
  let binary = std::env::current_exe()
    .map(|path| path.to_string_lossy().into_owned())
    .unwrap_or_else(|_| std::env::args().next().unwrap_or_default());

  std::iter::once(binary).chain(std::env::args().skip(1)).collect()
}

/// The first characters of a text, as a line quotes what a command said.
pub fn first_chars(text: &str, count: usize) -> String {
  text.chars().take(count).collect()
}

/// The last characters of a text, as a line quotes what a command that failed said: a command ends with why
/// it failed, so the end of a long output is the part a reader needs and its start is build noise.
pub fn last_chars(text: &str, count: usize) -> String {
  let length = text.chars().count();

  if length <= count {
    return text.to_owned();
  }

  text.chars().skip(length - count).collect()
}
