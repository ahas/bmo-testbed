//! A gate or a build that fails puts nothing live, and a service that does not come up is rolled back onto the
//! release before; beside them what a workspace's release build covers, a declared quiet read to no effect, and a
//! major change running the dependents.

use super::*;
use bmo_testbed_core::policy::fill_shown;

// A gate that counts the dependent runs it is asked for.
#[derive(Default)]
struct Counted(RefCell<usize>);

impl Gate for Counted {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }

  fn dependents(&self, _: &GateAsk<'_>) -> GateOutcome {
    *self.0.borrow_mut() += 1;
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }
}

// "a gate that fails puts nothing live and says so to the hook"
#[test]
fn a_gate_that_fails_puts_nothing_live() {
  let scene = Scene::new();
  let hands = Hands::default();

  assert_eq!(scene.run_with(&DeployAsk::default(), &Told(false), &hands, &scene.env()), 1);
  assert!(!scene.deploy_dir().exists());
  assert!(hands.systemctl.borrow().is_empty());

  let events = scene.events();

  assert_eq!(scene.names(), ["deploy-failed"]);
  assert_eq!(scene.endings(), ["deploy-failed ended"]);
  assert_eq!(events[0]["detail"]["stage"], "check");
  assert!(events[0]["detail"]["reason"].as_str().unwrap().contains("a.test.ts"));
}

// The first name stands on the line whose leading space the runner trims away.
#[test]
fn a_refusal_of_an_unclean_tree_names_the_first_file_whole() {
  let scene = Scene::new();
  let changed = "units/app.service";
  let kept = std::fs::read_to_string(scene.source.join(changed)).unwrap();

  scene.write(changed, &format!("{kept}# edited\n"));

  let hands = Hands::default();

  assert_eq!(scene.run(&hands), 2, "{}", said(&hands));

  let refusal = fill_shown(&DEPLOY.tree.dirty, &[("named", &changed), ("rest", &"")]);

  assert!(said(&hands).contains(&refusal), "{}", said(&hands));
}

// "a service that does not come up is rolled back onto the release that was live before"
#[test]
fn a_service_that_does_not_come_up_is_rolled_back() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "false");
  scene.push("second");

  // Its health never answers, and systemd holds the service as one that gave up starting.
  let hands = Hands {
    gives_up: true,
    ..Hands::default()
  };

  assert_eq!(scene.run(&hands), 1, "{}", said(&hands));
  assert_eq!(
    std::fs::canonicalize(scene.deploy_dir()).unwrap(),
    std::fs::canonicalize(release_dir(&scene.deploy_dir(), &first)).unwrap()
  );
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, first);
  assert_eq!(scene.names()[1..], ["deploy-rolled-back", "deploy-failed"]);
  assert_eq!(scene.endings()[1..], ["deploy-rolled-back ended", "deploy-failed ended"]);

  let failed = &scene.events()[2];

  assert_eq!(failed["detail"]["rolled_back"], true);
  assert_eq!(failed["detail"]["stage"], "restart");

  let progress =
    read_deploy_progress(std::fs::read_to_string(scene.at("live/deploy-progress.json")).ok().as_deref());

  let progress = progress.unwrap();

  assert_eq!(progress.ending.unwrap().outcome, Outcome::RolledBack);
  assert_eq!(
    progress.stages.last().map(|at| at.stage),
    Some(bmo_testbed_deploy::progress::Stage::Rollback)
  );
}

// "a service that stays running and never answers its health is rolled back once the wait's bound passes"
#[test]
fn a_service_that_runs_and_never_answers_its_health_is_rolled_back_once_the_bound_passes() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "false");

  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write(
    "testbed.toml",
    &declared.replace("health = \"false\"\n", "health = \"false\"\nhealth_wait_seconds = 30\n"),
  );

  let second = scene.push("second");
  // Its health never answers and systemd holds the service running: only the declared bound, on a clock that
  // moves only while the deployment waits, ends the wait, after the restart and again after the rollback's.
  let hands = Hands::default();

  assert_eq!(scene.run_paused(&DeployAsk::default(), &hands), 1, "{}", said(&hands));
  assert_eq!(
    std::fs::canonicalize(scene.deploy_dir()).unwrap(),
    std::fs::canonicalize(release_dir(&scene.deploy_dir(), &first)).unwrap()
  );
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, first);
  assert_eq!(scene.names()[1..], ["deploy-rolled-back", "deploy-failed"]);

  let told = said(&hands);
  let bound = fill_marks(&DEPLOY.boot.ran_out, &[("bound", "30")]);

  assert!(
    told.contains(&fill_marks(&DEPLOY.rollback.ran_out, &[("commit", &short(&second))])),
    "{told}"
  );
  assert_eq!(told.matches(&bound).count(), 2, "{told}");

  let progress =
    read_deploy_progress(std::fs::read_to_string(scene.at("live/deploy-progress.json")).ok().as_deref())
      .unwrap();

  assert_eq!(progress.ending.unwrap().outcome, Outcome::RolledBack);
}

// "a release whose console face the probe refuses is rolled back, the point named in its events"
#[test]
fn a_release_whose_console_face_is_refused_is_rolled_back_naming_the_point() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);

  assert_eq!(scene.run(&Hands::default()), 0);

  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write("testbed.toml", &format!("{declared}\n[deploy.console]\nreach = \"true\"\n"));
  scene.push("second");

  // The face answers its module to a call with no role.
  let hands = Hands {
    console: Some(Face {
      open_without_role: true,
      ..Face::default()
    }),
    ..Hands::default()
  };

  assert_eq!(scene.run(&hands), 1, "{}", said(&hands));
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, first);
  assert!(
    said(&hands).contains("the console probe refused the release at the module with no role: GET /console-bundle/sample-1a2b.js answered 200 where the contract asks 403"),
    "{}",
    said(&hands)
  );
  assert_eq!(scene.names()[1..], ["deploy-rolled-back", "deploy-failed"]);

  let events = scene.events();

  assert!(
    events[1]["detail"]["reason"]
      .as_str()
      .unwrap()
      .starts_with("rolled back after a failed deployment: the console probe refused"),
    "{}",
    events[1]
  );
  assert_eq!(events[2]["detail"]["stage"], "after");
}

// "a build that fails stops the deployment with every service untouched"
#[test]
fn a_build_that_fails_flips_nothing_and_touches_no_service() {
  let scene = Scene::new();
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write("testbed.toml", &declared.replace("mkdir -p target/release &&", "exit 3 &&"));
  scene.push("broken build");

  let hands = Hands::default();

  assert_eq!(scene.run(&hands), 1, "{}", said(&hands));
  assert!(!scene.deploy_dir().exists());
  assert!(hands.systemctl.borrow().is_empty());
  assert!(read_deploy_record(&scene.at("live/deployed.json")).is_none());
  assert_eq!(scene.events()[0]["detail"]["stage"], "build");
}

// "a release carries every binary target of the Cargo workspace where the declaration names none"
#[test]
fn the_binaries_of_a_workspace_are_its_bin_targets() {
  let metadata = r#"{"packages":[
    {"targets":[{"name":"tool","kind":["bin"]},{"name":"tool","kind":["lib"]}]},
    {"targets":[{"name":"agent","kind":["bin"]},{"name":"tests","kind":["test"]},{"name":"tool","kind":["bin"]}]}
  ]}"#;

  assert_eq!(workspace_binaries(metadata).unwrap(), ["agent", "tool"]);
  assert!(workspace_binaries("warning: not json").is_err());
}

// "The Cargo release build covers every package in the workspace, not the root package alone"
#[test]
fn the_release_build_covers_every_package_of_the_workspace() {
  assert_eq!(
    release_build("release", Path::new("/build/target")),
    [
      "cargo",
      "build",
      "--workspace",
      "--locked",
      "--profile",
      "release",
      "--target-dir",
      "/build/target"
    ]
  );
}

// "a first deployment whose service will not restart is not rolled back, and fails"
#[test]
fn a_first_deployment_whose_service_will_not_restart_fails_unrolled() {
  let scene = Scene::new();
  let hands = Hands {
    refuse_restart: true,
    ..Hands::default()
  };

  assert_eq!(scene.run(&hands), 1, "{}", said(&hands));
  assert_eq!(scene.names(), ["deploy-failed"]);
  assert_eq!(scene.events()[0]["detail"]["rolled_back"], false);
}

// "a declared `quiet` is read and given no effect: a deployment proceeds at once, and every unit drains what it
// holds at its stop"
#[test]
fn a_declared_quiet_is_read_and_given_no_effect() {
  let scene = Scene::new();
  let marker = scene.at("quiet-ran");

  scene.declare_quiet_script(&format!("touch {}\n", marker.display()));
  scene.push("a quiet that would have waited");

  let hands = Hands::default();

  assert_eq!(scene.run(&hands), 0, "{}", said(&hands));
  assert!(!marker.exists(), "the quiet command was not run");
  assert!(scene.deploy_dir().exists(), "it went live at once");
}

// "a change is major where the version's major differs from the release before it"
#[test]
fn a_change_is_major_only_where_both_versions_name_a_major_and_they_differ() {
  assert_eq!(version_major("0.1.0-rev.7"), Some(0));
  assert_eq!(version_major("v12.4.1"), Some(12));
  assert_eq!(version_major("not a version"), None);

  assert!(major_change("2.0.0", "1.9.9"));
  assert!(!major_change("1.6.0", "1.9.9"));
  assert!(!major_change("2.0.0", ""));
  assert!(!major_change("", "1.9.9"));
}

// "a major change runs its consumers' suites, and a change of the same major does not"
#[test]
fn a_major_change_runs_the_dependents_and_a_minor_one_does_not() {
  let scene = Scene::new();
  let hands = Hands::default();

  scene.write("released.txt", "1.0.0\n");
  let released = scene.push("the first release");
  must(&["tag", "v1.0.0", &released], &scene.source);
  assert_eq!(scene.run_with(&DeployAsk::default(), &Told(true), &hands, &scene.env()), 0);

  scene.write("released.txt", "1.1.0\n");
  let released = scene.push("the same major");
  must(&["tag", "v1.1.0", &released], &scene.source);
  let counted = Counted::default();
  assert_eq!(scene.run_with(&DeployAsk::default(), &counted, &hands, &scene.env()), 0);
  assert_eq!(*counted.0.borrow(), 0);

  scene.write("released.txt", "2.0.0\n");
  let released = scene.push("the next major");
  must(&["tag", "v2.0.0", &released], &scene.source);
  let counted = Counted::default();
  assert_eq!(scene.run_with(&DeployAsk::default(), &counted, &hands, &scene.env()), 0);
  assert_eq!(*counted.0.borrow(), 1);
}
