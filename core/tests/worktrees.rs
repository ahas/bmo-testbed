//! The lock a repository's `git worktree` commands run under (docs/deploy.md, 「The releases」).

use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;

use bmo_testbed_core::queue::try_flock;
use bmo_testbed_core::worktrees::locked;

use crate::stand::{PATIENCE, until};

fn git(dir: &Path, args: &[&str]) {
  let done = Command::new("git")
    .args(["-c", "user.name=tester", "-c", "user.email=tester@example.com"])
    .args(args)
    .current_dir(dir)
    .env_remove("GIT_DIR")
    .env_remove("GIT_WORK_TREE")
    .env_remove("GIT_INDEX_FILE")
    .stdin(Stdio::null())
    .output()
    .unwrap();

  assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
}

// Whether some thread stands waiting for the `flock` of this file, as the kernel lists it.
fn waited_for(path: &Path) -> bool {
  let inode = format!(":{} ", std::fs::metadata(path).unwrap().ino());

  std::fs::read_to_string("/proc/locks")
    .unwrap()
    .lines()
    .any(|line| line.contains("-> FLOCK") && line.contains(&inode))
}

#[test]
fn work_waits_for_the_repository_s_lock_from_the_checkout_and_from_a_worktree_of_it() {
  let home = tempfile::tempdir().unwrap();
  let checkout = home.path().join("repo");
  let worktree = home.path().join("repo-w2");

  git(home.path(), &["init", "-q", "repo"]);
  git(&checkout, &["commit", "-q", "--allow-empty", "-m", "start"]);
  git(&checkout, &["worktree", "add", "-q", "--detach", &worktree.to_string_lossy()]);

  let lock = checkout.join(".git/bmo-worktrees.lock");

  for from in [checkout, worktree] {
    let mut held = None;

    // A child another test spawns can hold a copy of the lock's descriptor for a moment past its release.
    until("the lock to be free", || {
      held = try_flock(&lock);
      held.is_some()
    });

    let (done, finished) = mpsc::channel();
    let work = std::thread::spawn(move || locked(&from, || done.send(())));

    until("the work to come to the lock", || {
      assert!(finished.try_recv().is_err(), "it went past a lock somebody else holds");
      waited_for(&lock)
    });

    drop(held);
    finished.recv_timeout(PATIENCE).unwrap();
    work.join().unwrap().unwrap();
  }
}

#[test]
fn work_in_a_folder_git_names_no_repository_for_runs_without_the_lock() {
  let home = tempfile::tempdir().unwrap();

  assert_eq!(locked(&home.path().join("absent"), || 7), 7);
}
