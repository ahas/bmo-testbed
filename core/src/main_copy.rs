//! A repository's main copy (docs/checks.md, 「The main copies」): a work tree of a base checkout that builds of
//! other repositories read by path, told by the file `bmo-main-copy` in its git directory. That file is also the
//! lock the copy is moved under, alone, and read under, shared; its content is its keeper's and never written
//! here. A work tree without it is never moved.

use std::fs::File;
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::main_branch::GIT_PLACE_VARIABLES;
use crate::policy::fill_marks;
use crate::policy::main_copy::MAIN_COPY;

// The name every keeper of a main copy marks it by.
const MARK: &str = "bmo-main-copy";
// How often a lock held by another is tried again.
const LOOK: Duration = Duration::from_millis(50);

/// One marked work tree and the base checkout it is a work tree of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainCopy {
  pub base: PathBuf,
  pub tree: PathBuf,
  mark: PathBuf,
}

/// A copy held until this is dropped.
pub struct CopyLock(File);

// Let go by name: a child forked meanwhile holds a copy of the descriptor, which closing this one leaves locked.
impl Drop for CopyLock {
  fn drop(&mut self) {
    // SAFETY: the descriptor is the open file's own, and flock reads nothing else.
    unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
  }
}

impl MainCopy {
  /// The marked work trees of the repository whose base checkout stands at `base` that still stand.
  pub fn of_base(base: &Path) -> Vec<Self> {
    // A base checkout's own folder is told without asking git, which every registered base would cost.
    let own = base.join(".git");
    let common = if own.is_dir() { Some(own) } else { git_path(base, "--git-common-dir") };
    let Some(common) = common else {
      return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(common.join("worktrees")) else {
      return Vec::new();
    };

    entries
      .filter_map(Result::ok)
      .filter_map(|entry| {
        let mark = entry.path().join(MARK);
        // Git writes there the path of the work tree's own `.git` file.
        let linked = std::fs::read_to_string(entry.path().join("gitdir")).ok()?;
        let tree = std::fs::canonicalize(Path::new(linked.trim()).parent()?).ok()?;

        mark.is_file().then(|| Self {
          base: base.to_path_buf(),
          tree,
          mark,
        })
      })
      .collect()
  }

  /// The marked work tree the folder `path` stands in; none where it stands in no marked one.
  pub fn holding(path: &Path) -> Option<Self> {
    let mark = git_path(path, "--git-dir")?.join(MARK);
    let tree = git_path(path, "--show-toplevel")?;
    let base = git_path(path, "--git-common-dir")?.parent()?.to_path_buf();

    mark.is_file().then_some(Self { base, tree, mark })
  }

  /// The commit the copy stands at, read from its `HEAD` file, which holds the commit of a detached work tree.
  pub fn head(&self) -> Option<String> {
    let head = std::fs::read_to_string(self.mark.with_file_name("HEAD")).ok()?;

    Some(head.trim().to_owned())
  }

  /// Whether `commit` holds what the copy stands at, so a move there goes forward.
  pub fn precedes(&self, commit: &str) -> bool {
    git(&self.tree)
      .args(["merge-base", "--is-ancestor", "HEAD", commit])
      .status()
      .is_ok_and(|status| status.success())
  }

  /// The copy detached at `commit`, whatever was changed in it discarded; what git said where it was not. Its
  /// caller holds the copy alone.
  pub fn check_out(&self, commit: &str) -> Result<(), String> {
    let done = git(&self.tree)
      .args(["checkout", "--detach", "--force", "--quiet", commit])
      .output()
      .map_err(|why| why.to_string())?;

    if done.status.success() {
      Ok(())
    } else {
      Err(String::from_utf8_lossy(&done.stderr).split_whitespace().collect::<Vec<_>>().join(" "))
    }
  }

  /// The copy held alone, to move it, waited for up to `limit`.
  pub fn held_alone(&self, limit: Duration) -> Result<CopyLock, String> {
    self.locked(libc::LOCK_EX, limit)
  }

  /// The copy held still beside every other reader, waited for up to `limit`.
  pub fn held_still(&self, limit: Duration) -> Result<CopyLock, String> {
    self.locked(libc::LOCK_SH, limit)
  }

  // The mark is opened to be read alone, so its content stands as its keeper wrote it.
  fn locked(&self, kind: libc::c_int, limit: Duration) -> Result<CopyLock, String> {
    let file = File::open(&self.mark).map_err(|why| why.to_string())?;
    let started = Instant::now();

    loop {
      // SAFETY: the descriptor is the open file's own, and flock reads nothing else.
      if unsafe { libc::flock(file.as_raw_fd(), kind | libc::LOCK_NB) } == 0 {
        return Ok(CopyLock(file));
      }

      if started.elapsed() >= limit {
        return Err(fill_marks(&MAIN_COPY.locked, &[("seconds", &limit.as_secs().to_string())]));
      }

      std::thread::sleep(LOOK);
    }
  }
}

// Git run in a work tree, reading nothing from standard input.
fn git(dir: &Path) -> Command {
  let mut command = Command::new("git");

  for variable in GIT_PLACE_VARIABLES {
    command.env_remove(variable);
  }

  command.current_dir(dir).stdin(Stdio::null());
  command
}

// A path `git rev-parse` names for the folder, made whole.
fn git_path(dir: &Path, asked: &str) -> Option<PathBuf> {
  let done = git(dir).args(["rev-parse", "--path-format=absolute", asked]).output().ok()?;
  let named = String::from_utf8_lossy(&done.stdout).trim().to_owned();

  (done.status.success() && !named.is_empty()).then(|| std::fs::canonicalize(named).ok())?
}
