//! The lock one `git worktree` command at a time runs under in a repository (docs/deploy.md, 「The releases」).
//! Two commands at once can take each other's registrations: a removal drops its by name after the files.

use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::main_branch::GIT_PLACE_VARIABLES;

// Every other program taking turns with the testbed's worktree commands locks the file of this name.
const WORKTREES_LOCK: &str = "bmo-worktrees.lock";

/// `work` run holding the lock of the repository `checkout` is of, waited for. Where git names no repository
/// there or the lock cannot be taken, the work runs without it. Work already under the lock never asks for it
/// again, which would wait on itself.
pub fn locked<T>(checkout: &Path, work: impl FnOnce() -> T) -> T {
  let _held = Held::take(checkout);

  work()
}

struct Held(File);

impl Held {
  fn take(checkout: &Path) -> Option<Self> {
    let path = common_dir(checkout)?.join(WORKTREES_LOCK);
    let file = OpenOptions::new().append(true).create(true).open(path).ok()?;

    loop {
      // SAFETY: the descriptor is the open file's own, and flock reads nothing else.
      if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
        return Some(Self(file));
      }

      if std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
        return None;
      }
    }
  }
}

// Let go by name: a child forked meanwhile holds a copy of the descriptor, which closing this one leaves locked.
impl Drop for Held {
  fn drop(&mut self) {
    // SAFETY: the descriptor is the open file's own, and flock reads nothing else.
    unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
  }
}

// The git directory every worktree of the checkout's repository shares.
fn common_dir(checkout: &Path) -> Option<PathBuf> {
  let mut command = Command::new("git");

  for variable in GIT_PLACE_VARIABLES {
    command.env_remove(variable);
  }

  let done = command
    .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
    .current_dir(checkout)
    .stdin(Stdio::null())
    .output()
    .ok()
    .filter(|done| done.status.success())?;

  Path::new(String::from_utf8_lossy(&done.stdout).trim()).canonicalize().ok()
}
