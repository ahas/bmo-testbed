//! The testbed's own logs (docs/boundary.md, 「`delete-log`」): a log may be removed only where it is a plain
//! `.log` file under the data root's `testbed/`, and a removal of several names removes all or none.

use std::path::Path;
use std::time::{Duration, SystemTime};

use bmo_testbed_core::logs::{NotRemovable, prune_logs, removable_log, remove_logs};

fn names(given: &[&str]) -> Vec<String> {
  given.iter().map(|one| (*one).to_owned()).collect()
}

// A data root holding one log at the top of `testbed/`, one in a folder under it, and files that are no log.
fn data_root(dir: &Path) -> std::path::PathBuf {
  let data = dir.join("data");

  std::fs::create_dir_all(data.join("testbed/suite-full/sample")).unwrap();
  std::fs::create_dir_all(data.join("testbed/record")).unwrap();
  std::fs::write(data.join("testbed/one.log"), "one\n").unwrap();
  std::fs::write(data.join("testbed/suite-full/sample/nightly.log"), "nightly\n").unwrap();
  std::fs::write(data.join("testbed/record/record.sqlite"), "").unwrap();
  std::fs::write(data.join("testbed/checkouts.toml"), "").unwrap();
  data
}

// "a bare name is read from the data root's testbed/, a path from where the verb runs, a folder under it among
// the logs"
#[test]
fn a_log_is_named_by_its_file_name_or_by_its_path_under_the_data_root() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let data = data_root(&dir);

  assert_eq!(removable_log(&data, &dir, "one.log"), Ok(data.join("testbed/one.log")));
  assert_eq!(
    removable_log(&data, &data, "testbed/suite-full/sample/nightly.log"),
    Ok(data.join("testbed/suite-full/sample/nightly.log"))
  );
}

// "only a plain .log file under the data root's testbed/ is removed, never a repository's file or another
// service's"
#[test]
fn a_file_outside_the_logs_or_no_log_is_never_removable() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let data = data_root(&dir);
  let repository = dir.join("repository");

  std::fs::create_dir_all(&repository).unwrap();
  std::fs::write(repository.join("build.log"), "kept\n").unwrap();
  std::fs::create_dir_all(data.join("supervise")).unwrap();
  std::fs::write(data.join("supervise/unit.log"), "kept\n").unwrap();
  std::os::unix::fs::symlink(repository.join("build.log"), data.join("testbed/linked.log")).unwrap();

  for (name, why) in [
    (repository.join("build.log").display().to_string(), NotRemovable::Outside),
    (data.join("supervise/unit.log").display().to_string(), NotRemovable::Outside),
    ("../repository/build.log".to_owned(), NotRemovable::Outside),
    ("testbed/../../repository/build.log".to_owned(), NotRemovable::Outside),
    ("checkouts.toml".to_owned(), NotRemovable::NotLog),
    ("linked.log".to_owned(), NotRemovable::NotLog),
    ("suite-full".to_owned(), NotRemovable::NotLog),
    ("absent.log".to_owned(), NotRemovable::Missing),
  ] {
    assert_eq!(removable_log(&data, &data, &name), Err(why), "{name}");
  }

  assert!(repository.join("build.log").is_file());
}

// "where any name names no such log, nothing is removed"
#[test]
fn a_removal_holding_one_name_it_may_not_remove_removes_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let data = data_root(&dir);

  let refused = remove_logs(&data, &dir, &names(&["one.log", "checkouts.toml", "absent.log"]));

  assert_eq!(
    refused,
    Err(vec![
      ("checkouts.toml".to_owned(), NotRemovable::NotLog),
      ("absent.log".to_owned(), NotRemovable::Missing),
    ])
  );
  assert!(data.join("testbed/one.log").is_file());

  let removed = remove_logs(&data, &dir, &names(&["one.log", "one.log"]));

  assert_eq!(removed, Ok(vec![data.join("testbed/one.log")]));
  assert!(!data.join("testbed/one.log").exists());
  assert!(data.join("testbed/suite-full/sample/nightly.log").is_file());
}

// "Logs older than a week go", and no other file of the folder goes with them, however old
#[test]
fn the_prune_takes_old_logs_and_no_other_file() {
  let dir = tempfile::tempdir().unwrap();
  let data = data_root(dir.path());
  let logs = data.join("testbed");

  std::fs::write(logs.join("setup-sample.json"), "{}\n").unwrap();

  prune_logs(&logs, SystemTime::now() + Duration::from_secs(8 * 24 * 60 * 60));

  assert!(!logs.join("one.log").exists());
  assert!(logs.join("checkouts.toml").is_file());
  assert!(logs.join("setup-sample.json").is_file());
  assert!(logs.join("record/record.sqlite").is_file());
}
