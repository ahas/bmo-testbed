//! The `call` verb (docs/boundary.md, 「`call`」): the answer agency reads, and what it refuses.

use bmo_testbed_core::call_runs::CALL_VARIABLE;
use serde_json::{Value, json};

use crate::stand::{ran, testbed};

#[test]
fn each_call_answers_its_runs_and_a_word_that_is_no_id_is_refused() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let run = ran(testbed(&dir, &dir, &["run", "--", "sh", "-c", "exit 3"]).env(CALL_VARIABLE, "one"));

  assert_eq!(run.code, 3, "{}", run.err);

  let asked = ran(&mut testbed(&dir, &dir, &["call", "--json", "one", "-none-"]));

  assert_eq!(asked.code, 0, "{}", asked.err);
  assert_eq!(
    serde_json::from_str::<Value>(&asked.out).unwrap(),
    json!({ "calls": [
      { "id": "one", "runs": [{
        "words": ["bmo-testbed", "run", "--", "sh", "-c", "exit 3"],
        "cwd": dir,
        "state": "started",
      }] },
      { "id": "-none-", "runs": [] },
    ] })
  );
  assert_eq!(ran(&mut testbed(&dir, &dir, &["call", "one", "../one"])).code, 2);
}
