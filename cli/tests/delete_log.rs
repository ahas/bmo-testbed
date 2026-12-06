//! The `delete-log` verb (docs/boundary.md, 「`delete-log`」): the log a run named removed and nothing beside it,
//! the record naming it no more, and a name that names no log removing nothing.

use std::path::{Path, PathBuf};

use crate::stand::{Ran, checkout, ran, testbed};

// The log a `run --json` named, and the test run it kept.
fn run_log(repo: &Path, data: &Path) -> (PathBuf, i64) {
  let printed = ran(&mut testbed(repo, data, &["run", "--json", "--", "sh", "-c", "echo done"]));
  let line = printed.out.lines().last().unwrap_or_default();
  let run: serde_json::Value =
    serde_json::from_str(line).unwrap_or_else(|why| panic!("not a json line: {line}: {why}"));

  (
    PathBuf::from(run["logPath"].as_str().expect("the run names its log")),
    run["testRunId"].as_i64().expect("the run kept its test run"),
  )
}

fn said(done: &Ran) -> String {
  format!("{}\n{}", done.out, done.err)
}

// "removes each testbed log named ... and touches nothing else"; a wait on the run afterwards names the log as
// removed, never by its old name
#[test]
fn the_log_a_run_named_is_removed_alone_and_named_no_more() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let data = dir.join("data");

  checkout(&repo, "testbed = 0\n");

  let (first, id) = run_log(&repo, &data);
  let (second, _) = run_log(&repo, &data);

  assert!(first.is_file() && second.is_file(), "{first:?} {second:?}");

  let removed = ran(&mut testbed(&repo, &data, &["delete-log", &first.display().to_string()]));

  assert_eq!(removed.code, 0, "{}", said(&removed));
  assert_eq!(removed.out.trim(), format!("removed: {}", first.display()));
  assert!(!first.exists());
  assert!(second.is_file());
  assert!(repo.join("testbed.toml").is_file());

  let waited = ran(&mut testbed(&repo, &data, &["wait", "run", &id.to_string()]));

  assert_eq!(waited.code, 0, "{}", said(&waited));
  assert!(waited.out.contains("log: removed since the run"), "{}", waited.out);
  assert!(!waited.out.contains(&first.display().to_string()), "{}", waited.out);
}

// "where any name names no such log, nothing is removed. Exits 1 then"
#[test]
fn a_name_that_names_no_log_removes_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let data = dir.join("data");

  checkout(&repo, "testbed = 0\n");

  let (log, _) = run_log(&repo, &data);
  let name = log.file_name().unwrap().to_string_lossy().into_owned();
  let refused = ran(&mut testbed(&repo, &data, &["delete-log", &name, "no-such.log", "--json"]));
  let answer: serde_json::Value = serde_json::from_str(refused.out.trim()).unwrap();

  assert_eq!(refused.code, 1, "{}", said(&refused));
  assert_eq!(answer["removed"], serde_json::json!([]));
  assert_eq!(answer["refused"], serde_json::json!([{ "name": "no-such.log", "why": "missing" }]));
  assert!(refused.err.contains("no-such.log: no file stands there"), "{}", refused.err);
  assert!(refused.err.contains("nothing removed"), "{}", refused.err);
  assert!(log.is_file());
}
