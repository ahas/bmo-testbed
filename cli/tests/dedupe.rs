//! The `dedupe` verb (docs/boundary.md, 「`dedupe`」): a data root where no settings stand says so and ends
//! with 0, settings that do not read are refused with exit 2, another run holding the lock ends with 75,
//! and a dry run says what it expects and changes no file.

use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::{Duration, SystemTime};

use bmo_testbed_core::queue::{LockWait, take_lock};

use crate::stand::{ran, testbed};

fn settings(data: &Path, text: &str) {
  std::fs::create_dir_all(data.join("env")).unwrap();
  std::fs::write(data.join("env/dedupe.toml"), text).unwrap();
}

#[test]
fn a_data_root_with_no_settings_says_nothing_is_merged_and_ends_well() {
  let dir = tempfile::tempdir().unwrap();
  let printed = ran(&mut testbed(dir.path(), dir.path(), &["dedupe"]));

  assert_eq!(printed.code, 0, "{}", printed.err);
  assert_eq!(printed.out.lines().count(), 1, "{}", printed.out);
  assert!(printed.out.starts_with("dedupe: nothing is merged"), "{}", printed.out);
}

#[test]
fn settings_that_do_not_read_are_refused_and_a_held_lock_ends_the_run_unrun() {
  let dir = tempfile::tempdir().unwrap();

  settings(dir.path(), "root = 3");

  let printed = ran(&mut testbed(dir.path(), dir.path(), &["dedupe"]));

  assert_eq!(printed.code, 2, "{}", printed.err);
  assert!(printed.err.contains("do not read"), "{}", printed.err);

  settings(dir.path(), &format!("root = \"{}\"\ndry_run = true", dir.path().display()));
  std::fs::create_dir_all(dir.path().join("locks")).unwrap();

  let _held = take_lock(&dir.path().join("locks/dedupe.lock"), 0.0, LockWait::default()).unwrap();
  let printed = ran(&mut testbed(dir.path(), dir.path(), &["dedupe"]));

  assert_eq!(printed.code, 75, "{}", printed.err);
}

#[test]
fn a_dry_run_says_each_sets_bytes_and_changes_no_file() {
  let dir = tempfile::tempdir().unwrap();
  let kept = dir.path().join("kept");

  std::fs::create_dir_all(&kept).unwrap();

  for name in ["a", "b"] {
    let path = kept.join(name);

    std::fs::write(&path, [7; 8192]).unwrap();
    // Rested: modified before now by longer than the set asks.
    std::fs::File::open(&path)
      .unwrap()
      .set_modified(SystemTime::now() - Duration::from_secs(600))
      .unwrap();
  }

  settings(
    dir.path(),
    &format!(
      "root = \"{}\"\ndry_run = false\n[[set]]\nfiles = [\"kept/*\"]\nsettle_minutes = 2",
      dir.path().display()
    ),
  );

  let printed = ran(&mut testbed(dir.path(), dir.path(), &["dedupe", "--dry-run"]));

  assert_eq!(printed.code, 0, "{}", printed.err);

  let lines: Vec<&str> = printed.out.lines().collect();

  assert_eq!(lines[0], "kept/*: 2 file(s), 16384 bytes before, 8192 after");
  assert!(
    lines[1].starts_with("dedupe (dry run, no file changed): 2 file(s), 16384 bytes now, 8192 expected"),
    "{}",
    printed.out
  );
  assert_eq!(std::fs::metadata(kept.join("a")).unwrap().nlink(), 1);
}
