//! The restart turn in a deployment run (docs/deploy.md, 「The restart turn」): deployments of different
//! repositories restart one after the other, and one a hold keeps lets the turn go while it waits. A step that
//! fails while another repository's service restarts runs again (「A step that fails while another service
//! restarts」).

use bmo_testbed_deploy::others::OthersPace;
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

// Another repository beside the scene's, its live release declaring the health given and its linked `bot`
// unit shown active for the seconds given.
struct Neighbour {
  checkout: PathBuf,
  shown: String,
}

fn neighbour(scene: &Scene, health: &str, active_for: i64) -> Neighbour {
  let checkout = scene.at("other");
  let tree = scene.at("other-live/deploy");
  let declared = format!(
    "testbed = 0\nname = \"other\"\n\n[deploy]\nroot = \"{}\"\ndata_root = \"{}\"\nhealth = \"{health}\"\n",
    scene.at("other-live").display(),
    scene.at("data").display(),
  );
  let unit = tree.join("other.service");

  std::fs::create_dir_all(&checkout).unwrap();
  std::fs::create_dir_all(&tree).unwrap();
  std::fs::write(checkout.join("testbed.toml"), &declared).unwrap();
  std::fs::write(tree.join("testbed.toml"), declared).unwrap();
  std::fs::write(&unit, "[Install]\nX-BMO-Deploy=bot\n").unwrap();
  std::os::unix::fs::symlink(&unit, scene.at("config/systemd/user/other.service")).unwrap();

  let since = Machine.now_ms() / 1000 - active_for;
  let shown = format!("Id=other.service\nActiveState=active\nNRestarts=0\nActiveEnterTimestamp=@{since}");

  Neighbour { checkout, shown }
}

// The scene's first release live, then a second commit whose step after the health runs the shell line given,
// each of its runs counted; the deployment of that second commit and its commit.
struct Stepping {
  scene: Scene,
  first: String,
  second: String,
}

impl Stepping {
  fn new(then: &str) -> Self {
    let scene = Scene::new();
    let first = scene.push_note("first release");

    assert_eq!(scene.run(&Hands::default()), 0);

    let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();
    let command = format!("command = \"cd {} && echo x >> runs && {then}\"", scene.at("").display());
    let touch = format!("command = \"touch {}\"", scene.at("after-ran").display());

    assert!(declared.contains(&touch));
    scene.write("testbed.toml", &declared.replace(&touch, &command));

    let second = scene.push("a step after the health that fails");

    Self {
      scene,
      first,
      second,
    }
  }

  // The second commit deployed beside the neighbour; its code and what it said.
  fn deploy(&self, other: &Neighbour, limit: Duration) -> (u8, String) {
    let hands = Hands {
      others: other.shown.clone(),
      ..Hands::default()
    };
    let mut ask = asking(&self.scene, None);

    ask.checkouts.push(other.checkout.clone());
    ask.others_pace = Some(OthersPace {
      limit,
      poll: Duration::from_millis(5),
      ..OthersPace::default()
    });

    let code = self.scene.run_with(&ask, &Told(true), &hands, &self.scene.env());

    (code, said(&hands))
  }

  fn runs(&self) -> usize {
    std::fs::read_to_string(self.scene.at("runs")).unwrap_or_default().lines().count()
  }
}

const LIMIT: Duration = Duration::from_secs(60);

#[test]
fn a_step_failing_while_anothers_service_restarts_runs_again_and_the_release_stays() {
  let stepping = Stepping::new("{ test -e failed || { touch failed; exit 1; }; }");
  let other = neighbour(&stepping.scene, "true", 1);
  let (code, said) = stepping.deploy(&other, LIMIT);

  assert_eq!(code, 0, "{said}");
  assert_eq!(stepping.runs(), 2);
  assert_eq!(live(&stepping.scene), stepping.second);
  assert!(said.contains("the step after failed while other.service was restarting"), "{said}");
}

#[test]
fn a_step_failing_by_its_own_fault_runs_once_and_is_rolled_back() {
  let stepping = Stepping::new("exit 1");
  let other = neighbour(&stepping.scene, "true", 3600);
  let (code, said) = stepping.deploy(&other, LIMIT);

  assert_eq!(code, 1, "{said}");
  assert_eq!(stepping.runs(), 1);
  assert_eq!(live(&stepping.scene), stepping.first);
}

#[test]
fn a_step_failing_again_after_anothers_restart_is_rolled_back() {
  let stepping = Stepping::new("exit 1");
  let other = neighbour(&stepping.scene, "true", 1);
  let (code, said) = stepping.deploy(&other, LIMIT);

  assert_eq!(code, 1, "{said}");
  assert_eq!(stepping.runs(), 2);
  assert_eq!(live(&stepping.scene), stepping.first);
  assert!(!said.contains("did not come back"), "{said}");
}

#[test]
fn a_service_that_never_comes_back_is_named_in_the_rollbacks_reason() {
  let stepping = Stepping::new("exit 1");
  let other = neighbour(&stepping.scene, "false", 1);
  let (code, said) = stepping.deploy(&other, Duration::from_millis(50));

  assert_eq!(code, 1, "{said}");
  assert_eq!(stepping.runs(), 1);
  assert_eq!(live(&stepping.scene), stepping.first);

  let events = stepping.scene.events();
  let rolled_back = events.iter().find(|event| event["event"] == "deploy-rolled-back").unwrap();

  assert!(rolled_back.to_string().contains("waited for other.service"), "{rolled_back}");
}

impl Scene {
  fn push_note(&self, note: &str) -> String {
    self.write("note", note);
    self.push(note)
  }
}
