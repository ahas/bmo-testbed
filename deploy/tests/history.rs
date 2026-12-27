//! The deploy history (docs/deploy.md, 「The deploy history: `deploy_history`」; docs/boundary.md, `deploy`): the
//! record's deployments read newest first, one repository's where one is named, as many as asked, and each
//! printed as one line: when it started, its repository as the record names it, its commit cut to nine
//! characters, how it stands in the policy's words, and the sentence beside its outcome where one stands.

use bmo_testbed_client::{Deployment, DeploymentState};
use bmo_testbed_core::policy::record::RECORD;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_deploy::history::{history_lines, line_of, none_line};
use bmo_testbed_record::Record;

fn deployment(state: DeploymentState, reason: Option<&str>) -> Deployment {
  Deployment {
    id: 7,
    repository_name: Some("bmo-unit-a".to_owned()),
    unit_name: Some("deploy-unit-a".to_owned()),
    pid: 1,
    commit: Some("0123456789abcdef".to_owned()),
    state,
    plan: vec![],
    stages: vec![],
    steps: vec![],
    rolled_back: false,
    stopped_for: None,
    reason: reason.map(str::to_owned),
    started_at: 0,
    ended_at: None,
    rollback: None,
    urgent: None,
    held: Vec::new(),
    contained_in: None,
  }
}

#[test]
fn a_deployment_is_one_line_of_its_repository_commit_state_and_reason() {
  let live = line_of(&deployment(DeploymentState::Live, None));
  let failed = line_of(&deployment(DeploymentState::Failed, Some("the suite ended with exit 1")));
  // A deployment that laid nothing down names that, never live.
  let unchanged = line_of(&Deployment {
    urgent: None,
    held: Vec::new(),
    contained_in: Some("fedcba9876543210fedcba9876543210fedcba98".to_owned()),
    ..deployment(DeploymentState::Live, Some("nothing was laid down"))
  });

  assert!(
    unchanged
      .ends_with(&format!(" bmo-unit-a 012345678 {} · nothing was laid down", VERBS.history.nothing_laid)),
    "{unchanged}"
  );
  assert!(live.ends_with(&format!(" bmo-unit-a 012345678 {}", VERBS.history.live)), "{live}");
  assert!(
    failed
      .ends_with(&format!(" bmo-unit-a 012345678 {} · the suite ended with exit 1", VERBS.history.failed)),
    "{failed}"
  );

  // A deployment the record ended names the state it came to and the sentence beside it.
  let killed = line_of(&deployment(DeploymentState::Killed, Some(&RECORD.lines.deployment_killed)));
  let lost = line_of(&deployment(DeploymentState::Lost, Some(&RECORD.lines.deployment_lost)));

  assert!(
    killed.ends_with(&format!(
      " bmo-unit-a 012345678 {} · {}",
      VERBS.history.killed, RECORD.lines.deployment_killed
    )),
    "{killed}"
  );
  assert!(
    lost.ends_with(&format!(
      " bmo-unit-a 012345678 {} · {}",
      VERBS.history.lost, RECORD.lines.deployment_lost
    )),
    "{lost}"
  );
}

// "`--repository` keeps one repository's, named with or without a leading `bmo-`; `--limit` how many"
#[test]
fn the_history_keeps_one_repositorys_newest_first_as_many_as_asked() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("record.sqlite");
  let mut record = Record::open_file(&path).unwrap();
  let now = bmo_testbed_core::queue::now_ms();

  for (nth, repository) in ["bmo-unit-a", "bmo-unit-b", "bmo-unit-a"].into_iter().enumerate() {
    let nth = i64::try_from(nth).unwrap();

    record
      .write_deployment(&Deployment {
        id: 0,
        repository_name: Some(repository.to_owned()),
        pid: nth + 1,
        started_at: now + nth,
        ..deployment(DeploymentState::Live, None)
      })
      .unwrap();
  }

  let every = history_lines(&record, None, None).unwrap();
  let one = history_lines(&record, Some("unit-a"), None).unwrap();
  let prefixed = history_lines(&record, Some("bmo-unit-a"), Some(1)).unwrap();

  assert_eq!(every.len(), 3, "{every:?}");
  assert!(every[1].contains(" bmo-unit-b "), "{every:?}");
  assert_eq!(one.len(), 2, "{one:?}");
  assert!(one.iter().all(|line| line.contains(" bmo-unit-a ")), "{one:?}");
  assert_eq!(prefixed, one[..1]);
  assert!(history_lines(&record, Some("unit-c"), None).unwrap().is_empty());
  assert_eq!(
    none_line(Some("bmo-unit-c")),
    "deploy history: no deployment stands in the record for bmo-unit-c"
  );
}

// "a deployment recorded under the name without the prefix is kept by an ask naming either, and printed as
// the record names it"
#[test]
fn a_deployment_recorded_under_the_other_name_is_kept_by_both_asks() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("record.sqlite");
  let mut record = Record::open_file(&path).unwrap();
  let now = bmo_testbed_core::queue::now_ms();

  record
    .write_deployment(&Deployment {
      id: 0,
      repository_name: Some("unit-a".to_owned()),
      pid: 1,
      started_at: now,
      ..deployment(DeploymentState::Live, None)
    })
    .unwrap();

  let bare = history_lines(&record, Some("unit-a"), None).unwrap();
  let prefixed = history_lines(&record, Some("bmo-unit-a"), None).unwrap();

  assert_eq!(bare.len(), 1, "{bare:?}");
  assert!(bare[0].contains(" unit-a "), "{bare:?}");
  assert_eq!(prefixed, bare);
  assert!(history_lines(&record, Some("unit-b"), None).unwrap().is_empty());
}
