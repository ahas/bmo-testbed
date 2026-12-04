//! The progress record (docs/deploy.md, 「What a deployment says of itself as it runs」): begun by the
//! outermost run, carried on by a run in the same unit only while that run stands, written stage by stage
//! and step by step, and ended by the run that began it.

use std::path::Path;

use bmo_testbed_client::{DeploymentState, PageQuery, RestartsQuery, StageName, StepState, StopCode};
use bmo_testbed_core::process::process_mark;
use bmo_testbed_deploy::progress::{
  DeployProgress, DeployStart, Outcome, Part, Stage, StepAhead, begin_deploy, read_deploy_progress,
};
use bmo_testbed_record::Record;

use crate::stand::{Sleeper, sleeper};

fn now() -> i64 {
  1_760_418_900_000
}

// The number a sleeper run of the test stands under.
fn run_pid(run: &Sleeper) -> i64 {
  i64::from(run.0.id())
}

// The test process's own number, which stands for the whole while it runs.
fn own_pid() -> i64 {
  i64::from(std::process::id())
}

fn read(path: &Path) -> DeployProgress {
  read_deploy_progress(std::fs::read_to_string(path).ok().as_deref()).unwrap()
}

fn start(unit: Option<&str>, pid: i64, commit: Option<&str>) -> DeployStart {
  DeployStart {
    unit: unit.map(str::to_owned),
    pid,
    commit: commit.map(str::to_owned),
    plan: Stage::PLANNED.to_vec(),
    now: 1_760_418_000_000,
    repository: None,
    record: None,
    rollback: None,
  }
}

#[test]
fn a_run_writes_its_plan_its_stages_and_its_steps_and_ends() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("deploy-progress.json");
  let run = begin_deploy(&path, &start(Some("bmo-deploy-1"), 41, None), now);

  assert!(run.owner);
  assert_eq!(read(&path).plan, Stage::PLANNED);

  run.carries(&"c".repeat(40));
  run.stage(Stage::Check);
  run.stage(Stage::Check);
  run.passes_over(&[Stage::Build]);
  run.stage(Stage::Backup);
  run.steps_ahead(&[
    ("snapshot", Some(Part::Snapshot)),
    ("pack", Some(Part::Pack)),
    ("check", Some(Part::Check)),
  ]);
  run.began("snapshot", Some(Part::Snapshot));

  let record = read(&path);

  assert_eq!(record.commit.as_deref(), Some("c".repeat(40).as_str()));
  assert_eq!(
    record.stages.iter().map(|one| one.stage).collect::<Vec<_>>(),
    [Stage::Check, Stage::Backup]
  );
  assert!(!record.plan.contains(&Stage::Build));
  assert_eq!(record.running.as_ref().map(|step| step.name.as_str()), Some("snapshot"));
  assert_eq!(record.running.as_ref().and_then(|step| step.stage), Some(Stage::Backup));
  assert_eq!(
    record.ahead,
    [
      StepAhead {
        name: "pack".to_owned(),
        part: Some(Part::Pack),
      },
      StepAhead {
        name: "check".to_owned(),
        part: Some(Part::Check),
      },
    ]
  );

  run.step("snapshot", Some(Part::Snapshot), 0, 0.0, 1.5);
  run.stage(Stage::Tree);

  let record = read(&path);

  assert!(record.running.is_none() && record.ahead.is_empty());
  assert_eq!(record.steps.len(), 1);
  assert_eq!(record.steps[0].stage, Some(Stage::Backup));
  assert_eq!(record.steps[0].ran_seconds, 1.5);

  run.end(Outcome::Live, None);

  let ended = read(&path).ending.unwrap();

  assert_eq!(ended.outcome, Outcome::Live);
  assert_eq!(ended.at, now());

  // An ended record is written no more.
  run.stage(Stage::After);
  assert_eq!(read(&path).stages.len(), 3);
}

// The record of a run that stands is the one a run inside its unit carries on: the outer run keeps the
// record and ends it, and the inner one writes its stages into it (docs/deploy.md, 「What a deployment
// says of itself as it runs」).
#[test]
fn a_run_in_the_same_unit_carries_the_record_of_a_run_that_stands_and_the_first_ends_it() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("deploy-progress.json");
  let outer_process = sleeper(dir.path(), None);
  let outer = begin_deploy(&path, &start(Some("bmo-deploy-1"), run_pid(&outer_process), None), now);

  outer.stage(Stage::Check);

  let inner = begin_deploy(&path, &start(Some("bmo-deploy-1"), own_pid(), Some("abc")), now);

  assert!(!inner.owner);
  assert_eq!(read(&path).pid, run_pid(&outer_process));
  assert_eq!(read(&path).commit.as_deref(), Some("abc"));

  inner.stage(Stage::Restart);
  inner.rolled_back();
  inner.end(Outcome::Failed, Some("not answering"));
  assert!(read(&path).ending.is_none());

  outer.end(Outcome::Failed, Some("not answering"));

  let record = read(&path);

  assert_eq!(record.stages.len(), 2);
  assert!(record.rolled_back);
  assert_eq!(record.ending.unwrap().outcome, Outcome::RolledBack);
}

// Where the run that began the record has gone, nobody is left to end it, so a run inside the same unit
// begins a record of its own instead of carrying that one on (docs/deploy.md, 「What a deployment says of
// itself as it runs」).
#[test]
fn a_run_in_the_same_unit_begins_its_own_record_where_the_record_s_run_has_gone() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("deploy-progress.json");
  let mut outer_process = sleeper(dir.path(), None);
  let outer = begin_deploy(&path, &start(Some("bmo-deploy-1"), run_pid(&outer_process), Some("old")), now);

  outer.stage(Stage::Check);

  // The outer run ends before its record, which is left unended as it stands.
  outer_process.0.kill().unwrap();
  outer_process.0.wait().unwrap();

  let inner = begin_deploy(&path, &start(Some("bmo-deploy-1"), own_pid(), Some("new")), now);

  assert!(inner.owner, "the run that began the record is gone, so this one began it");

  let record = read(&path);

  assert_eq!(record.pid, own_pid());
  assert_eq!(record.unit.as_deref(), Some("bmo-deploy-1"));
  assert_eq!(record.commit.as_deref(), Some("new"));
  assert_eq!(record.plan, Stage::PLANNED);
  assert!(record.stages.is_empty(), "the gone run's stages are not carried into a fresh record");

  // The gone run writes no more: the record in the file is another run's.
  outer.stage(Stage::Restart);
  assert!(read(&path).stages.is_empty());

  inner.end(Outcome::Live, None);
  assert_eq!(read(&path).ending.unwrap().outcome, Outcome::Live);
}

// The number the record carries can stand under another process while the run it was written for has gone;
// the mark the record holds says so, and the run inside the unit begins its own record.
#[test]
fn a_run_in_the_same_unit_begins_its_own_record_where_the_number_carries_another_process() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("deploy-progress.json");
  let outer = begin_deploy(&path, &start(Some("bmo-deploy-1"), own_pid(), Some("old")), now);

  outer.stage(Stage::Check);

  let mut taken_up = read(&path);

  taken_up.process_start = Some("another boot of the machine 1".to_owned());
  std::fs::write(&path, serde_json::to_string(&taken_up).unwrap()).unwrap();

  let inner_process = sleeper(dir.path(), None);
  let inner = begin_deploy(&path, &start(Some("bmo-deploy-1"), run_pid(&inner_process), Some("new")), now);

  assert!(inner.owner, "a number carrying another process is a run that has gone");

  let record = read(&path);

  assert_eq!(record.pid, run_pid(&inner_process));
  assert_eq!(record.commit.as_deref(), Some("new"));
  assert!(record.stages.is_empty());

  outer.stage(Stage::Restart);
  assert!(read(&path).stages.is_empty(), "the record is no longer the one its run holds");
}

#[test]
fn a_run_in_another_unit_or_none_begins_afresh_and_the_old_run_writes_no_more() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("deploy-progress.json");
  let old = begin_deploy(&path, &start(Some("bmo-deploy-1"), 41, None), now);
  let new = begin_deploy(&path, &start(Some("bmo-deploy-2"), 43, None), now);

  assert!(new.owner);

  old.stage(Stage::Backup);
  assert!(read(&path).stages.is_empty());
  assert_eq!(read(&path).unit.as_deref(), Some("bmo-deploy-2"));

  let bare = begin_deploy(&path, &start(None, 44, None), now);

  assert!(bare.owner);
  assert_eq!(read(&path).pid, 44);
}

#[test]
fn a_record_that_does_not_read_is_none() {
  assert_eq!(read_deploy_progress(None), None);
  assert_eq!(read_deploy_progress(Some("not json")), None);
  assert_eq!(
    read_deploy_progress(Some(
      r#"{"unit":null,"pid":1,"commit":null,"startedAt":1,"stages":[{"stage":"lunch","at":1}]}"#
    )),
    None
  );

  let bare = read_deploy_progress(Some(r#"{"unit":null,"pid":1,"commit":null,"startedAt":1}"#)).unwrap();

  assert!(bare.plan.is_empty() && bare.ending.is_none() && !bare.rolled_back);
}

// "a run handed the testbed's data root is written there as a deployment, with its lines and restarts"
#[test]
fn a_run_handed_a_record_is_written_there_with_its_lines_and_restarts() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("deploy-progress.json");
  let started = DeployStart {
    repository: Some("repository".to_owned()),
    record: Some(dir.path().to_path_buf()),
    now: bmo_testbed_core::queue::now_ms(),
    ..start(Some("bmo-deploy-3"), i64::from(std::process::id()), Some("abc"))
  };
  let run = begin_deploy(&path, &started, now);
  let id = run.deployment_id().expect("the deployment is written as the run begins");

  run.stage(Stage::Check);
  run.steps_ahead(&[("types", None), ("tests", None)]);
  run.step("types", None, 0, 1.5, 2.0);
  run.said("the gate passed");
  run.stage(Stage::Restart);
  run.restarting("first.service", "deployment restarts it");

  let record = Record::open(dir.path()).unwrap();
  let under_way = record.deployment(id).unwrap().unwrap();

  assert_eq!(under_way.state, DeploymentState::Running);
  assert_eq!(under_way.repository_name.as_deref(), Some("repository"));
  assert_eq!(
    under_way.steps.iter().map(|step| (step.name.as_str(), step.state)).collect::<Vec<_>>(),
    vec![("types", StepState::Ended)]
  );
  assert_eq!((under_way.steps[0].waited_ms, under_way.steps[0].spent_ms), (Some(1500), Some(2000)));
  assert_eq!(under_way.stages.last().map(|at| at.stage), Some(StageName::Restart));

  run.end(Outcome::Failed, Some("the service did not come up"));

  let ended = record.deployment(id).unwrap().unwrap();
  let lines = record.log_lines(id, &PageQuery::default()).unwrap().unwrap();
  let restarts = record.restarts(&RestartsQuery::default()).unwrap();

  assert_eq!((ended.state, ended.stopped_for), (DeploymentState::Failed, Some(StopCode::Restart)));
  assert_eq!(ended.reason.as_deref(), Some("the service did not come up"));
  assert_eq!(
    lines.items.iter().map(|line| line.text.as_str()).collect::<Vec<_>>(),
    vec!["the gate passed"]
  );
  assert_eq!(
    restarts
      .items
      .iter()
      .map(|one| (one.unit_name.as_str(), one.deployment_id))
      .collect::<Vec<_>>(),
    vec![("first.service", id)]
  );
}

// "a refusal ends the deployment stopped, its code the refusal's"
#[test]
fn a_refusal_ends_the_deployment_stopped_for_the_refusal() {
  let dir = tempfile::tempdir().unwrap();
  let started = DeployStart {
    record: Some(dir.path().to_path_buf()),
    now: bmo_testbed_core::queue::now_ms(),
    ..start(None, i64::from(std::process::id()), None)
  };
  let run = begin_deploy(&dir.path().join("deploy-progress.json"), &started, now);

  run.refuse("the data root stands inside a checkout");

  let ended = Record::open(dir.path())
    .unwrap()
    .deployment(run.deployment_id().unwrap())
    .unwrap()
    .unwrap();

  assert_eq!((ended.state, ended.stopped_for), (DeploymentState::Stopped, Some(StopCode::Refused)));
}

// "A reader needs only the file and the run's process": the commit a record holds is under way while the
// process that wrote it stands behind the mark it carries, and is nobody's once its process is gone or the
// machine has given its number to another process (docs/testbed.md, 「A holder that dies lets go」).
#[test]
fn the_commit_under_way_stands_only_while_the_run_that_wrote_it_does() {
  let me = i64::from(std::process::id());
  let gone = i64::from(i32::MAX);
  let began = bmo_testbed_core::queue::now_ms();
  let mark = process_mark(me).expect("this process names itself");
  let record = |pid: i64, written: &str| {
    read_deploy_progress(Some(&format!(
      r#"{{"unit":null,"pid":{pid},"processStart":"{written}","commit":"abc","startedAt":{began}}}"#
    )))
    .expect("the record reads")
  };

  assert_eq!(record(me, &mark).under_way(), Some("abc"));

  // The number stands under another process: the deployment it was written for has gone.
  let taken_up = record(me, "another boot of the machine 1");

  assert!(!taken_up.process_standing());
  assert_eq!(taken_up.under_way(), None);

  // No process stands under the number at all.
  assert_eq!(record(gone, &mark).under_way(), None);

  // An ended record holds nothing under way, whatever its process.
  assert_eq!(
    read_deploy_progress(Some(&format!(
      r#"{{"unit":null,"pid":{me},"processStart":"{mark}","commit":"abc","startedAt":{began},
         "ending":{{"outcome":"live","at":{began},"why":null}}}}"#
    )))
    .expect("the record reads")
    .under_way(),
    None
  );
}
