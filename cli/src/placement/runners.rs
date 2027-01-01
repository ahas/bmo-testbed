//! The sending side of GitHub Actions' runners (docs/boundary.md, 「GitHub Actions' runners」): a checkout made
//! into a commit the runners can fetch, everything that would go up checked before any of it is pushed, and
//! GitHub asked over its REST API.

mod binary;
mod clean;
mod code;
mod github;
mod holds;
mod jobs;
mod left;
mod outage;
mod plan;
mod run;
mod seats;
mod snapshot;

pub use crate::runner::{JobResult, Plan, PlanJob, PlanRepository, PlanTestbed, PlanTools};
pub use binary::{BINARY_ASSET, BINARY_BRANCH, Unbuilt, released};
use binary::{Mark, failed_build, from_now, set_aside, start, tag_of, url};
pub use clean::{Cleared, Screen};
pub use github::{Artifact, Fault, Github, Job, Run, Slug, Step};
pub(crate) use jobs::Awaiting;
pub use jobs::JobStands;
pub use left::{PUSHED_DIR, Pushed, trimmed};
use outage::kept;
pub use outage::{REST_DIR, Rest, note_start, rest, rest_late, rest_of, resting};
pub use plan::{
  Baseline, Content, Tree, mean_seconds, names_a_path, needed_programs, placed_trees, shares, splits,
  tools, trees, with_shared,
};
pub(crate) use run::Stance;
pub use run::{CommitAsk, RunnerPlacement, RunnersState, RunnersStep, Say};
pub use seats::Seats;
pub use snapshot::{Snapshot, Uploaded, held_commit, snapshot, snapshot_laid};
pub(super) use snapshot::{ignored_above, laid_tree};

use std::cell::RefCell;
use std::fs::{File, TryLockError};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_suite::consumers::GIT_PLACE_VARIABLES;

use super::{BENCH_BRANCH, LetGo, connection};

thread_local! {
  // What lets go of this thread's git commands before their time is up.
  static ENDED: RefCell<LetGo> = RefCell::new(LetGo::default());
}

/// `work` with every git command it runs on this thread ended once `let_go` is raised.
fn ended_by<T>(let_go: LetGo, work: impl FnOnce() -> T) -> T {
  let before = ENDED.replace(let_go);
  let done = work();

  ENDED.set(before);
  done
}

// Git run in `dir` under the variables given, none that would name another repository inherited; what it wrote,
// or the line saying what it said.
fn git(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<Vec<u8>, String> {
  git_fed(dir, args, envs, None, &[0])
}

// As `git`, `input` handed to it where given, any code of `ended` being an end it may come to.
fn git_fed(
  dir: &Path,
  args: &[&str],
  envs: &[(&str, &str)],
  input: Option<&[u8]>,
  ended: &[i32],
) -> Result<Vec<u8>, String> {
  let mut command = Command::new("git");

  command.arg("-C").arg(dir).args(args).stdin(Stdio::null());
  // A remote asking for a login fails rather than waiting at the terminal.
  command.env("GIT_TERMINAL_PROMPT", "0");

  for name in GIT_PLACE_VARIABLES {
    command.env_remove(name);
  }

  let failed = |said: &str| {
    fill_marks(&RUNNERS.words.git_failed, &[("command", args.first().unwrap_or(&"")), ("said", said)])
  };
  // Bounded, so a remote that stops answering never holds a run that has ended elsewhere.
  let until = Instant::now() + Duration::from_secs(RUNNERS.github.git_seconds);
  let bound = ENDED.with_borrow(Clone::clone).or(LetGo::when(move || Instant::now() >= until));
  let done = connection::output(command.envs(envs.iter().copied()), input, &bound)
    .map_err(|why| failed(&why.to_string()))?;

  if done.status.code().is_some_and(|code| ended.contains(&code)) {
    Ok(done.stdout)
  } else {
    Err(failed(String::from_utf8_lossy(&done.stderr).trim()))
  }
}

// Where the held commits stand: refs that are no branch, so no workflow starts on them.
const HELD_REFS: &str = "refs/bmo-bench/";

/// The one road of a push to GitHub: a spec writing any ref but the bench branch, the binary's branch or a held
/// commit's is refused before git runs.
pub fn push(dir: &Path, to: &str, spec: &str) -> Result<(), String> {
  if !writes_own_ref(spec) {
    return Err(fill_marks(&RUNNERS.words.refused_push, &[("spec", spec)]));
  }

  // Nothing the machine's git settings would add goes up beside the one spec.
  let alone = ["push", "--quiet", "--no-verify", "--no-follow-tags", "--recurse-submodules=no"];

  git(dir, &[&alone[..], &[to, spec]].concat(), &[]).map(drop)
}

fn writes_own_ref(spec: &str) -> bool {
  let Some((_, to)) = spec.split_once(':') else { return false };
  let branch = to.strip_prefix("refs/heads/");

  branch.is_some_and(|branch| branch == BENCH_BRANCH || branch == BINARY_BRANCH)
    || to
      .strip_prefix(HELD_REFS)
      .is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_digit() || c == '-'))
}

// The lock named `name` under the data root, waited for and held while the file stands open: one process at a
// time pushes a branch, since two forced pushes of one ref can be refused.
fn alone(data_root: &Path, name: &str) -> std::io::Result<File> {
  let locks = data_root.join("locks");

  std::fs::create_dir_all(&locks)?;

  let file = File::create(locks.join(format!("{name}.lock")))?;

  loop {
    match file.try_lock() {
      Ok(()) => return Ok(file),
      Err(TryLockError::Error(why)) => return Err(why),
      Err(TryLockError::WouldBlock) if ENDED.with_borrow(LetGo::raised) => {
        return Err(std::io::ErrorKind::Interrupted.into());
      }
      Err(TryLockError::WouldBlock) => std::thread::sleep(Stop::look_every()),
    }
  }
}

fn git_line(dir: &Path, args: &[&str]) -> Result<String, String> {
  git(dir, args, &[]).map(|out| String::from_utf8_lossy(&out).trim().to_owned())
}
