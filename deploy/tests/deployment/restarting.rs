//! The restart turn in a deployment run (docs/deploy.md, 「The restart turn」): deployments of different
//! repositories restart one after the other, and one a hold keeps lets the turn go while it waits.

use bmo_testbed_deploy::restart_turn::RestartTurn;

use super::holding::{asking, deploying, hears, held_scene, live};
use super::*;

fn turn(at: PathBuf) -> RestartTurn {
  RestartTurn {
    poll: Some(Duration::from_millis(5)),
    ..RestartTurn::under(&at)
  }
}

// Removes the file as it is dropped, so a failed assertion leaves no deployment waiting on it.
struct Gone(PathBuf);

impl Drop for Gone {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.0);
  }
}

fn taking(scene: &Scene, turn: &RestartTurn) -> DeployAsk {
  DeployAsk {
    restart: Some(turn.clone()),
    ..asking(scene, None)
  }
}

#[test]
fn a_deployment_flips_only_once_anothers_step_after_the_health_has_ended() {
  let first = Scene::new();
  let second = Scene::new();
  let turn = turn(first.at("data"));
  let blocked = first.at("blocked");
  let declared = std::fs::read_to_string(first.source.join("testbed.toml")).unwrap();

  first.write(
    "testbed.toml",
    &declared.replace(
      "command = \"touch ",
      &format!("command = \"while test -e {}; do sleep 0.01; done; touch ", blocked.display()),
    ),
  );

  let first_commit = first.push("a step after the health that waits");
  let second_commit = second.push_note("second");

  std::fs::write(&blocked, "").unwrap();

  std::thread::scope(|scope| {
    let release = Gone(blocked);
    let (running_first, heard_first) = deploying(scope, &first, taking(&first, &turn));

    hears(&heard_first, "flipped");

    let (running_second, heard_second) = deploying(scope, &second, taking(&second, &turn));

    hears(&heard_second, "waiting for another deployment's restart to end");
    assert!(read_deploy_record(&second.at("live/deployed.json")).is_none());
    drop(release);

    for running in [running_first, running_second] {
      let (code, said) = running.join().unwrap();

      assert_eq!(code, 0, "{said}");
    }
  });

  assert_eq!(live(&first), first_commit);
  assert_eq!(live(&second), second_commit);
}

#[test]
fn a_hold_rising_while_a_deployment_waits_for_the_turn_makes_it_let_the_turn_go() {
  let (scene, held) = held_scene();
  let turn = turn(scene.at("data"));
  let commit = scene.push_note("second");
  let other = DeployTicket::asked("other", &commit, None);
  let taken = turn.take(&other, false, &|_| {}).unwrap();

  std::thread::scope(|scope| {
    let release = Gone(held.clone());
    let (running, heard) = deploying(scope, &scene, taking(&scene, &turn));

    hears(&heard, "waiting for another deployment's restart to end");
    std::fs::write(&held, "").unwrap();
    drop(taken);
    hears(&heard, "waiting on the hold export");

    let free = RestartTurn {
      bound: Duration::from_secs(60),
      ..turn.clone()
    }
    .take(&other, false, &|_| {});

    assert!(free.is_some());
    assert_ne!(live(&scene), commit);
    drop(free);
    drop(release);

    let (code, said) = running.join().unwrap();

    assert_eq!(code, 0, "{said}");
  });

  assert_eq!(live(&scene), commit);
}

impl Scene {
  fn push_note(&self, note: &str) -> String {
    self.write("note", note);
    self.push(note)
  }
}
