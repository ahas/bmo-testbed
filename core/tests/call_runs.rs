//! The runs recorded under a named call (docs/boundary.md, 「`call`」).

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use bmo_testbed_core::call_runs::{CALL_VARIABLE, CallState, runs_of, stand, started};
use bmo_testbed_core::turn::Env;

fn env(data: &Path, id: &str) -> Env {
  Env::from([
    ("BMO_DATA_DIR".to_owned(), data.to_string_lossy().into_owned()),
    (CALL_VARIABLE.to_owned(), id.to_owned()),
  ])
}

fn states(data: &Path, id: &str) -> Vec<CallState> {
  runs_of(data, id).iter().map(|run| run.state).collect()
}

fn words() -> Vec<String> {
  ["bmo-testbed", "run", "--", "true"].map(str::to_owned).to_vec()
}

#[test]
fn a_run_waits_until_it_starts_and_never_started_once_its_process_is_gone_first() {
  let data = tempfile::tempdir().unwrap();
  let data = data.path();

  stand(&env(data, "call-1"), &words(), data);
  assert_eq!(states(data, "call-1"), [CallState::Waiting]);

  // The record of a run whose process has ended.
  let mut gone = Command::new("true").spawn().unwrap();
  let pid = gone.id();

  gone.wait().unwrap();

  let calls = data.join("testbed/calls/call-1");
  let own = calls.join(format!("{}.json", std::process::id()));
  let mut record: serde_json::Value = serde_json::from_slice(&std::fs::read(&own).unwrap()).unwrap();

  record["pid"] = pid.into();
  record["mark"] = serde_json::Value::Null;
  std::fs::write(calls.join("gone.json"), record.to_string()).unwrap();
  std::fs::remove_file(&own).unwrap();
  assert_eq!(states(data, "call-1"), [CallState::NeverStarted]);

  stand(&env(data, "call-2"), &words(), data);
  started(&env(data, "call-2"));
  stand(&env(data, "call-2"), &words(), data);
  assert_eq!(states(data, "call-2"), [CallState::Started]);
}

#[test]
fn a_word_that_is_no_id_writes_nothing() {
  let data = tempfile::tempdir().unwrap();

  for id in ["", "../out", "a/b", "a b"] {
    stand(&env(data.path(), id), &words(), data.path());
  }

  assert!(!data.path().join("testbed").exists());
  assert!(!data.path().join("out").exists());
}

#[test]
fn a_start_that_cannot_be_written_leaves_the_call_unknown() {
  let data = tempfile::tempdir().unwrap();
  let env = env(data.path(), "call");
  let calls = data.path().join("testbed/calls/call");
  let allow = |mode| std::fs::set_permissions(&calls, std::fs::Permissions::from_mode(mode)).unwrap();

  stand(&env, &words(), data.path());
  // Nothing new can be made in the folder, so the record cannot be replaced.
  allow(0o500);
  started(&env);
  allow(0o700);

  assert!(runs_of(data.path(), "call").is_empty());
}
