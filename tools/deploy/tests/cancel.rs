//! `testbed/deploy_cancel` (docs/deploy.md, 「A waiting deployment cancelled: `deploy_cancel`」): the waiting
//! deployment found by its ticket, the deploy verb's `deploy cancel` run with its unit outside the harness, and its
//! unit waited on; nothing waiting refused before the verb runs, and one the record holds answered as begun.

use std::path::Path;

use bmo_testbed_client::{Deployment, DeploymentState};
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_deploy::line::{DeployTicket, RootTurn, leave_later};
use bmo_testbed_record::{Record, record_path};
use serde_json::json;

use crate::stand::{COMMIT, call_of, checkout, env, logged, registry, script, testbed, text, tool, write};

const UNIT: &str = "bmo-deploy-1793328193818";

// A ticket of a deployment of `agency` at the commit waiting in the machine's line under `data`, standing for this
// test's own process so the queue reads it as living.
fn waiting_in_line(data: &Path) {
  let ticket = DeployTicket::asked("bmo-agency", COMMIT, Some(UNIT));
  let name = format!("{:015}-000001-{}", now_ms(), std::process::id());

  write(
    &data.join("locks/deploy-line.lock.queue").join(name),
    &format!("{}\n", ticket.written()),
  );
}

fn asked() -> String {
  call_of(
    "testbed/deploy_cancel",
    json!({ "repository": "agency", "commit": "0123456", "why": "The batch is held" }),
  )
  .to_string()
}

// "It finds the waiting deployment's unit by its ticket and runs `deploy cancel` in the checkout with that unit, the
// reason and `--by` naming the session record's `holderName` ... It then asks the unit ... until it has ended";
// "`cancelled:` ... where the unit ended with the testbed's record holding no deployment of it"
#[test]
fn a_waiting_deployment_is_cancelled_through_the_verb_and_its_end_answered() {
  let dir = tempfile::tempdir().unwrap();
  let bin = dir.path().join("bin");
  let root = checkout(dir.path(), "agency", "bmo-agency");
  let env = env(dir.path(), &bin, &registry(dir.path(), &[&root]));

  testbed(&bin, "echo cancelled");
  script(&bin, "systemctl", "echo inactive\nexit 3");
  waiting_in_line(&dir.path().join("data"));

  let answer = tool(&asked(), &env).answer();

  assert_eq!(answer["isError"], false, "{}", text(&answer));
  assert!(
    text(&answer)
      .starts_with(&format!("cancelled: bmo-agency 0123456 in {UNIT}, by chat: The batch is held")),
    "{}",
    text(&answer)
  );
  assert_eq!(
    logged(dir.path(), "words").lines().collect::<Vec<_>>(),
    ["deploy", "cancel", UNIT, "--why=The batch is held", "--by=chat"]
  );
  assert_eq!(logged(dir.path(), "cwd").trim(), root.to_string_lossy());
  assert_eq!(logged(dir.path(), "harness"), "none none");
}

// "a commit no deployment of the repository waits for ... and whatever `deploy cancel` refuses"; "an error saying
// it had begun and runs to its own end where the record holds one"
#[test]
fn nothing_waiting_a_refused_cancel_and_one_begun_answer_errors() {
  let dir = tempfile::tempdir().unwrap();
  let bin = dir.path().join("bin");
  let root = checkout(dir.path(), "agency", "bmo-agency");
  let env = env(dir.path(), &bin, &registry(dir.path(), &[&root]));

  testbed(&bin, "echo 'refused: it holds the deployment line' >&2\nexit 2");
  script(&bin, "systemctl", "echo inactive\nexit 3");

  let none = tool(&asked(), &env).answer();

  assert_eq!(none["isError"], true);
  assert!(
    text(&none).starts_with("no deployment of bmo-agency at 0123456 waits"),
    "{}",
    text(&none)
  );
  assert!(logged(dir.path(), "words").is_empty(), "the verb never ran");

  waiting_in_line(&dir.path().join("data"));

  let refused = tool(&asked(), &env).answer();

  assert_eq!(refused["isError"], true);
  assert!(text(&refused).contains("it holds the deployment line"), "{}", text(&refused));

  testbed(&bin, "echo cancelled");
  Record::open_file(&record_path(&dir.path().join("data")))
    .unwrap()
    .write_deployment(&Deployment {
      id: 0,
      repository_name: Some("bmo-agency".to_owned()),
      unit_name: Some(UNIT.to_owned()),
      pid: 1,
      commit: Some(COMMIT.to_owned()),
      state: DeploymentState::Running,
      plan: Vec::new(),
      stages: Vec::new(),
      steps: Vec::new(),
      rolled_back: false,
      stopped_for: None,
      reason: None,
      started_at: now_ms(),
      ended_at: None,
      rollback: None,
      urgent: None,
      held: Vec::new(),
      contained_in: None,
    })
    .unwrap();

  let begun = tool(&asked(), &env).answer();

  assert_eq!(begun["isError"], true);
  assert!(
    text(&begun).starts_with(&format!("not cancelled: {UNIT} took its turn")),
    "{}",
    text(&begun)
  );
}

// "a commit a call left for a deployment already standing ... is refused saying it is already carried by that
// running deployment"
#[test]
fn a_commit_left_for_a_standing_deployment_is_refused_as_carried_by_it() {
  let dir = tempfile::tempdir().unwrap();
  let bin = dir.path().join("bin");
  let root = checkout(dir.path(), "agency", "bmo-agency");
  let env = env(dir.path(), &bin, &registry(dir.path(), &[&root]));
  let turn = RootTurn::under(&dir.path().join("agency-deploy")).lock;

  testbed(&bin, "echo cancelled");
  assert!(leave_later(&turn, "bmo-deploy-carrier", COMMIT));

  let answer = tool(&asked(), &env).answer();

  assert_eq!(answer["isError"], true);
  assert!(
    text(&answer).starts_with(
      "0123456 of bmo-agency is already carried by the running deployment in bmo-deploy-carrier"
    ),
    "{}",
    text(&answer)
  );
  assert!(logged(dir.path(), "words").is_empty(), "the verb never ran");
}
