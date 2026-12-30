//! A checkout made into the one commit that goes up to the runners.

use std::path::{Path, PathBuf};

use bmo_testbed_cli::placement::runners::{push, snapshot};

use crate::stand::{checkout, git};

// A bare repository holding one commit on main, and a clone of it.
pub(super) fn published(dir: &Path) -> (PathBuf, PathBuf) {
  let seed = dir.join("seed");
  let remote = dir.join("remote.git");
  let work = dir.join("work");

  checkout(&seed, "");
  git(dir, &["clone", "-q", "--bare", "seed", "remote.git"]);
  git(dir, &["clone", "-q", "remote.git", "work"]);
  (remote, work)
}

// "a clean checkout whose commit main holds goes up as that commit"
#[test]
fn a_clean_commit_of_main_goes_up_as_it_is() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let made = snapshot(&work, &remote.to_string_lossy()).unwrap();

  assert!(!made.made);
  assert_eq!(made.commit, git(&work, &["rev-parse", "HEAD"]));
}

// "else one commit of the whole tree on the point where it left main, under a neutral author and message, the
// checkout's index and branches left as they were"
#[test]
fn open_files_and_local_commits_go_up_as_one_neutral_commit() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let public = git(&work, &["rev-parse", "HEAD"]);

  std::fs::write(work.join("committed.txt"), "committed\n").unwrap();
  git(&work, &["add", "committed.txt"]);
  git(&work, &["commit", "-q", "-m", "local words"]);
  std::fs::write(work.join(".gitignore"), "ignored.txt\n").unwrap();
  std::fs::write(work.join("open.txt"), "open\n").unwrap();
  std::fs::write(work.join("ignored.txt"), "ignored\n").unwrap();

  // Main moves on after the checkout left it, and the checkout holds nothing of that.
  let other = dir.path().join("other");

  git(dir.path(), &["clone", "-q", "remote.git", "other"]);
  std::fs::write(other.join("later.txt"), "later\n").unwrap();
  git(&other, &["add", "."]);
  git(&other, &["commit", "-q", "-m", "later"]);
  git(&other, &["push", "-q", "origin", "main"]);

  let before = (
    git(&work, &["rev-parse", "HEAD", "origin/main"]),
    git(&work, &["status", "--porcelain"]),
    std::fs::read(work.join(".git/index")).unwrap(),
  );
  let made = snapshot(&work, &remote.to_string_lossy()).unwrap();
  let after = (
    git(&work, &["rev-parse", "HEAD", "origin/main"]),
    git(&work, &["status", "--porcelain"]),
    std::fs::read(work.join(".git/index")).unwrap(),
  );

  assert_eq!(after, before);
  assert!(made.holds(&public) && !made.holds("HEAD"));
  assert!(made.made);
  assert_eq!((made.fork.as_str(), made.main), (public.as_str(), git(&other, &["rev-parse", "HEAD"])));
  assert_eq!(
    git(&work, &["ls-tree", "-r", "--name-only", &made.commit]),
    ".gitignore\ncommitted.txt\nopen.txt\ntestbed.toml"
  );
  assert_eq!(
    git(
      &work,
      &["log", "--format=%P %an %ae %cn %ce %ad %cd %B", "--date=format:%z", "-1", &made.commit]
    ),
    format!(
      "{public} bmo-testbed testbed@example.invalid bmo-testbed testbed@example.invalid +0000 +0000 Tree under test"
    )
  );
}

// "a forced push outside the bench branch, the binary's branch and the held refs is impossible"
#[test]
fn a_push_writes_no_ref_but_the_senders_own() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let to = remote.to_string_lossy().into_owned();
  let main = git(&remote, &["rev-parse", "main"]);

  git(&work, &["commit", "-q", "--allow-empty", "-m", "local"]);

  for spec in [
    "+HEAD:refs/heads/main",
    "HEAD:main",
    "+HEAD:bmo-bench",
    "HEAD",
    ":refs/heads/main",
    "+HEAD:refs/heads/bmo-bench-other",
    "+HEAD:refs/tags/v1",
    "+refs/heads/*:refs/heads/*",
    "+HEAD:refs/bmo-bench/../heads/main",
  ] {
    assert!(push(&work, &to, spec).is_err(), "{spec}");
  }

  assert_eq!(
    git(&remote, &["for-each-ref", "--format=%(refname) %(objectname)"]),
    format!("refs/heads/main {main}")
  );

  for spec in [
    "+HEAD:refs/heads/bmo-bench",
    "+HEAD:refs/heads/bmo-bench-binary",
    "HEAD:refs/bmo-bench/1-2",
    ":refs/bmo-bench/1-2",
  ] {
    push(&work, &to, spec).unwrap();
  }
}
