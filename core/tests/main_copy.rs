//! The main copies (docs/checks.md, 「The main copies」): a marked work tree alone is one, moved under its lock
//! and held still while it is read.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use bmo_testbed_core::main_copy::MainCopy;

fn git(dir: &Path, args: &[&str]) -> String {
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
  String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

#[test]
fn a_marked_work_tree_alone_is_a_copy_and_one_held_still_is_not_moved() {
  let dir = tempfile::tempdir().unwrap();
  let root = std::fs::canonicalize(dir.path()).unwrap();
  let base = root.join("base");

  git(&root, &["init", "-q", "-b", "main", "base"]);
  git(&base, &["commit", "-q", "--allow-empty", "-m", "first"]);
  let first = git(&base, &["rev-parse", "HEAD"]);
  git(&base, &["commit", "-q", "--allow-empty", "-m", "second"]);
  let second = git(&base, &["rev-parse", "HEAD"]);

  for name in ["copy", "job"] {
    git(&base, &["worktree", "add", "-q", "--detach", &format!("../{name}"), &first]);
  }

  let mark = base.join(".git/worktrees/copy/bmo-main-copy");

  std::fs::write(&mark, "set up at\n").unwrap();
  let copies = MainCopy::of_base(&base);

  assert_eq!(copies.iter().map(|copy| copy.tree.clone()).collect::<Vec<_>>(), [root.join("copy")]);
  assert_eq!(MainCopy::holding(&root.join("job")), None);

  let copy = MainCopy::holding(&root.join("copy")).unwrap();
  let soon = Duration::from_millis(100);
  let reading = copy.held_still(soon).unwrap();

  assert!(copy.held_still(soon).is_ok());
  assert!(copy.held_alone(soon).is_err());
  drop(reading);

  let alone = copy.held_alone(soon).unwrap();

  assert!(copy.precedes(&second));
  copy.check_out(&second).unwrap();
  drop(alone);
  assert_eq!(copy.head(), Some(second));
  assert_eq!(git(&root.join("job"), &["rev-parse", "HEAD"]), first);
  assert_eq!(std::fs::read_to_string(mark).unwrap(), "set up at\n");
}
