//! The testbed binary the runners run: the release `runner-<commit>` of the testbed's repository, built there
//! by `binary.yml` where it is missing, since a binary built here holds this machine's paths.

use std::path::Path;
use std::time::Duration;

use bmo_testbed_core::policy::runners::{BINARY_WORKFLOW, PLAN_PATH, RUNNERS};
use bmo_testbed_core::queue::now_ms;

use super::{Fault, Github, Slug, ended_by, push};
use crate::placement::LetGo;

/// The branch a push to which starts the build.
pub const BINARY_BRANCH: &str = "bmo-bench-binary";

/// The name of the binary in its release.
pub const BINARY_ASSET: &str = "bmo-testbed";

const WORKFLOW_PATH: &str = ".github/workflows/binary.yml";

const MARKS: &str = "testbed/runners-binary";

/// The release's tag for a testbed commit.
pub fn tag(commit: &str) -> String {
  format!("runner-{commit}")
}

/// Where a runner downloads the binary of `commit`.
pub fn url(testbed: &Slug, commit: &str) -> String {
  format!("https://github.com/{testbed}/releases/download/{}/{BINARY_ASSET}", tag(commit))
}

/// Why the build could not be asked for.
#[derive(Debug)]
pub enum Unbuilt {
  Github(Fault),
  Push(String),
}

/// Whether the binary of `commit` stands released. Where it does not, the build is started unless one was
/// started within the workflow's time: the plan given, screened by the caller, is committed with the workflow
/// in the repository at `from`, which holds no part of it, and pushed to `to`.
pub async fn released(
  github: &Github,
  testbed: &Slug,
  commit: &str,
  data_root: &Path,
  (from, to, plan): (&Path, &str, &str),
) -> Result<bool, Unbuilt> {
  if github
    .release_asset(testbed, &tag(commit), BINARY_ASSET)
    .await
    .map_err(Unbuilt::Github)?
  {
    return Ok(true);
  }

  let marks = data_root.join(MARKS);
  let unmade = |why: std::io::Error| Unbuilt::Push(why.to_string());

  std::fs::create_dir_all(&marks).map_err(unmade)?;

  let lock = std::fs::File::create(marks.join("lock")).map_err(unmade)?;

  lock.lock().map_err(unmade)?;

  let mark = marks.join(commit);
  let started = std::fs::read_to_string(&mark).ok().and_then(|text| text.trim().parse::<i64>().ok());
  let time = Duration::from_secs(RUNNERS.send.binary_seconds).as_millis() as i64;

  if started.is_none_or(|at| now_ms() - at >= time) {
    // A build once asked for is wanted whatever becomes of this run.
    ended_by(LetGo::default(), || start(from, to, plan)).map_err(Unbuilt::Push)?;
    std::fs::write(&mark, now_ms().to_string()).map_err(unmade)?;
  }

  Ok(false)
}

// A commit of the workflow and the plan alone, with no parent.
fn start(from: &Path, to: &str, plan: &str) -> Result<(), String> {
  let commit =
    super::snapshot::commit_of(from, &[(WORKFLOW_PATH, BINARY_WORKFLOW), (PLAN_PATH, plan)], None)?;

  push(from, to, &format!("+{commit}:refs/heads/{BINARY_BRANCH}"))
}
