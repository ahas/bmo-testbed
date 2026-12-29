//! The sending side of GitHub Actions' runners (docs/boundary.md, 「GitHub Actions' runners」): a checkout made
//! into a commit the runners can fetch, everything that would go up checked before any of it is pushed, and
//! GitHub asked over its REST API.

mod clean;
mod github;
mod snapshot;

pub use clean::{Cleared, Screen};
pub use github::{Artifact, Fault, Github, Job, Run, Slug, Step};
pub use snapshot::{Snapshot, Uploaded, snapshot};

use std::path::Path;
use std::process::{Command, Stdio};

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_suite::consumers::GIT_PLACE_VARIABLES;

// Git run in `dir` under the variables given, none that would name another repository inherited; what it wrote,
// or the line saying what it said.
fn git(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<Vec<u8>, String> {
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
  let done = command.envs(envs.iter().copied()).output().map_err(|why| failed(&why.to_string()))?;

  if done.status.success() {
    Ok(done.stdout)
  } else {
    Err(failed(String::from_utf8_lossy(&done.stderr).trim()))
  }
}

fn git_line(dir: &Path, args: &[&str]) -> Result<String, String> {
  git(dir, args, &[]).map(|out| String::from_utf8_lossy(&out).trim().to_owned())
}
