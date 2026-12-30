//! The testbed binary the runners run: the release `runner-<commit>` of the testbed's repository, built there
//! by `binary.yml` where it is missing, since a binary built here holds this machine's paths.

use std::path::Path;
use std::time::Duration;

use bmo_testbed_core::policy::runners::{BINARY_WORKFLOW, PLAN_PATH, RUNNERS};
use bmo_testbed_core::queue::now_ms;
use serde::{Deserialize, Serialize};

use super::{Fault, Github, Slug, alone, ended_by, push};
use crate::placement::LetGo;

/// The branch a push to which starts the build.
pub const BINARY_BRANCH: &str = "bmo-bench-binary";

/// The name of the binary in its release.
pub const BINARY_ASSET: &str = "bmo-testbed";

const WORKFLOW_PATH: &str = ".github/workflows/binary.yml";

const MARKS: &str = "testbed/runners-binary";

// The build asked for one testbed commit.
#[derive(Serialize, Deserialize)]
struct Mark {
  /// When another build may be started, in milliseconds.
  next: i64,
  /// The commit pushed for the build under way; none once it failed.
  pushed: Option<String>,
}

fn mark_of(data_root: &Path, commit: &str) -> Option<Mark> {
  serde_json::from_str(&std::fs::read_to_string(data_root.join(MARKS).join(commit)).ok()?).ok()
}

fn keep(data_root: &Path, commit: &str, mark: &Mark) -> std::io::Result<()> {
  let text = serde_json::to_string(mark).map_err(std::io::Error::other)?;

  std::fs::write(data_root.join(MARKS).join(commit), text)
}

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

/// Whether the binary of `commit` stands released. Where it does not, the build is started unless its mark
/// says one may not be yet: the plan given, screened by the caller, is committed with the workflow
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

  let unmade = |why: std::io::Error| Unbuilt::Push(why.to_string());

  std::fs::create_dir_all(data_root.join(MARKS)).map_err(unmade)?;

  let _alone = alone(data_root, "runners-binary").map_err(unmade)?;

  if mark_of(data_root, commit).is_none_or(|mark| now_ms() >= mark.next) {
    // A build once asked for is wanted whatever becomes of this run.
    let pushed = ended_by(LetGo::default(), || start(from, to, plan)).map_err(Unbuilt::Push)?;
    let next = from_now(Duration::from_secs(RUNNERS.send.binary_seconds));

    keep(
      data_root,
      commit,
      &Mark {
        next,
        pushed: Some(pushed),
      },
    )
    .map_err(unmade)?;
  }

  Ok(false)
}

/// The moment `time` from now, in milliseconds.
pub(super) fn from_now(time: Duration) -> i64 {
  now_ms().saturating_add(i64::try_from(time.as_millis()).unwrap_or(i64::MAX))
}

/// The build of the binary of `commit` that ended with no release: the commit pushed for it and its run. None
/// while GitHub lists no run or the run goes on.
pub(super) async fn failed_build(
  github: &Github,
  testbed: &Slug,
  commit: &str,
  data_root: &Path,
) -> Result<Option<(String, u64)>, Fault> {
  let Some(pushed) = mark_of(data_root, commit).and_then(|mark| mark.pushed) else {
    return Ok(None);
  };
  let run = github.run_of(testbed, &pushed, BINARY_BRANCH, WORKFLOW_PATH).await?;
  let Some(run) = run.filter(|run| run.status == "completed") else { return Ok(None) };

  // It may have published between the last look and its end.
  if github.release_asset(testbed, &tag(commit), BINARY_ASSET).await? {
    return Ok(None);
  }

  Ok(Some((pushed, run.id)))
}

/// The failed build of `pushed` set aside: no other is started before `next`.
pub(super) fn set_aside(data_root: &Path, commit: &str, pushed: &str, next: i64) -> std::io::Result<()> {
  let _alone = alone(data_root, "runners-binary")?;

  // Another may have been started since.
  if mark_of(data_root, commit).and_then(|mark| mark.pushed).as_deref() != Some(pushed) {
    return Ok(());
  }

  keep(data_root, commit, &Mark { next, pushed: None })
}

// A commit of the workflow and the plan alone, with no parent.
fn start(from: &Path, to: &str, plan: &str) -> Result<String, String> {
  let commit =
    super::snapshot::commit_of(from, &[(WORKFLOW_PATH, BINARY_WORKFLOW), (PLAN_PATH, plan)], None)?;

  push(from, to, &format!("+{commit}:refs/heads/{BINARY_BRANCH}"))?;
  Ok(commit)
}
