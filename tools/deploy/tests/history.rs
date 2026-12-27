//! `testbed/deploy_history` and the two entries that refuse to change it (docs/deploy.md, 「The deploy history:
//! `deploy_history`」): the record's deployments answered one a line, newest first, and every change refused
//! whatever it is handed, the record left as it stood.

use bmo_testbed_client::PageQuery;
use bmo_testbed_client::{Deployment, DeploymentState};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_record::{Record, record_path};
use serde_json::json;

use crate::stand::{COMMIT, call_of, env, registry, text, tool};

fn deployment(repository: &str, nth: i64) -> Deployment {
  Deployment {
    id: 0,
    repository_name: Some(repository.to_owned()),
    unit_name: Some(format!("bmo-deploy-{nth}")),
    pid: nth,
    commit: Some(COMMIT.to_owned()),
    state: DeploymentState::Live,
    plan: Vec::new(),
    stages: Vec::new(),
    steps: Vec::new(),
    rolled_back: false,
    stopped_for: None,
    reason: None,
    started_at: now_ms() + nth,
    ended_at: None,
    rollback: None,
    urgent: None,
    held: Vec::new(),
    contained_in: None,
  }
}

// "`testbed/deploy_history` reads it as `deploy history` prints it ... `repository`, a string, one repository's"
#[test]
fn the_history_answers_the_records_deployments_one_a_line() {
  let dir = tempfile::tempdir().unwrap();
  let env = env(dir.path(), &dir.path().join("bin"), &registry(dir.path(), &[]));
  let mut record = Record::open_file(&record_path(&dir.path().join("data"))).unwrap();

  for (nth, repository) in [(1, "bmo-agency"), (2, "bmo-job"), (3, "mail")] {
    record.write_deployment(&deployment(repository, nth)).unwrap();
  }

  let every = tool(&call_of("testbed/deploy_history", json!({})).to_string(), &env).answer();
  let one =
    tool(&call_of("testbed/deploy_history", json!({ "repository": "agency" })).to_string(), &env).answer();
  let old =
    tool(&call_of("testbed/deploy_history", json!({ "repository": "mail" })).to_string(), &env).answer();
  let old_prefixed = tool(
    &call_of("testbed/deploy_history", json!({ "repository": "bmo-mail" })).to_string(),
    &env,
  )
  .answer();
  let none =
    tool(&call_of("testbed/deploy_history", json!({ "repository": "post" })).to_string(), &env).answer();

  assert_eq!(every["isError"], false);
  assert_eq!(text(&every).lines().count(), 3, "{}", text(&every));
  assert!(text(&every).contains(" bmo-job 012345678 live"), "{}", text(&every));
  assert!(text(&every).contains(" bmo-agency 012345678 live"), "{}", text(&every));
  assert_eq!(text(&one).lines().count(), 1, "{}", text(&one));
  assert!(text(&one).contains(" bmo-agency 012345678 live"), "{}", text(&one));
  // A deployment recorded under the name without the prefix is kept by an ask naming either, and printed as
  // the record names it.
  assert_eq!(text(&old).lines().count(), 1, "{}", text(&old));
  assert!(text(&old).contains(" mail 012345678 live"), "{}", text(&old));
  assert_eq!(text(&old_prefixed), text(&old));
  assert!(text(&none).contains("no deployment stands in the record for post"), "{}", text(&none));
}

// "`testbed/deploy_history_set` and `testbed/deploy_history_remove` refuse whatever they are handed ... the
// history is the system's record that nobody may change"
#[test]
fn a_change_of_the_history_is_refused_and_the_record_left_as_it_stood() {
  let dir = tempfile::tempdir().unwrap();
  let env = env(dir.path(), &dir.path().join("bin"), &registry(dir.path(), &[]));
  let path = record_path(&dir.path().join("data"));

  Record::open_file(&path)
    .unwrap()
    .write_deployment(&deployment("bmo-agency", 1))
    .unwrap();

  for (entry, asked) in [("testbed/deploy_history_set", "set"), ("testbed/deploy_history_remove", "remove")]
  {
    for arguments in [json!({ "id": 1, "state": "failed" }), json!({})] {
      let answer = tool(&call_of(entry, arguments).to_string(), &env).answer();

      assert_eq!(answer["isError"], true, "{entry}");
      assert_eq!(text(&answer), fill_marks(&VERBS.history.unchanged, &[("asked", asked)]));
      assert!(text(&answer).contains("nobody may change it"), "{}", text(&answer));
    }
  }

  let kept = Record::open_file(&path).unwrap().deployments(&PageQuery::default()).unwrap();

  assert_eq!(kept.items.len(), 1);
  assert_eq!(kept.items[0].state, DeploymentState::Live);
}
