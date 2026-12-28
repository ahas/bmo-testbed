//! A deployment kept by a hold (docs/deploy.md, 「A deployment that waits on a hold」): it waits before the swap
//! until the hold lets go, or goes at once where it is urgent.

use std::sync::mpsc;

use bmo_testbed_client::DeploymentRollback;
use bmo_testbed_deploy::hold::HoldPace;
use bmo_testbed_deploy::line::{make_urgent, status_lines, urgent_left};

use super::*;

const UNIT: &str = "bmo-deploy-1-1";
const LATER_UNIT: &str = "bmo-deploy-2-2";

// The scene with a live release declaring a hold of its own repository, and the file the hold stands on.
pub(super) fn held_scene() -> (Scene, PathBuf) {
  let scene = Scene::new();
  let held = scene.at("held");

  declare_hold(&scene, "v1", &format!("test ! -e {} || {{ echo busy; exit 1; }}", held.display()));
  scene.push("a hold");
  assert_eq!(scene.run_with(&asking(&scene, None), &Told(true), &Hands::default(), &scene.env()), 0);

  (scene, held)
}

fn declare_hold(scene: &Scene, version: &str, command: &str) {
  scene.declare(version, "true");

  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write(
    "testbed.toml",
    &format!(
      "{declared}\n[[deploy.hold]]\nid = \"export\"\ncommand = '{command}'\nrepositories = [\"sample\"]\n"
    ),
  );
}

pub(super) fn asking(scene: &Scene, unit: Option<&str>) -> DeployAsk {
  DeployAsk {
    checkouts: vec![scene.source.clone()],
    hold_pace: Some(HoldPace {
      poll: Duration::from_millis(5),
      ask: Duration::from_secs(60),
    }),
    unit: unit.map(str::to_owned),
    line: unit.map(|_| DeployLine {
      poll: Some(Duration::from_millis(5)),
      ..DeployLine::under(&scene.at("data"))
    }),
    root_poll: Some(Duration::from_millis(5)),
    ..DeployAsk::default()
  }
}

pub(super) fn live(scene: &Scene) -> String {
  read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit
}

fn progress(scene: &Scene) -> bmo_testbed_deploy::progress::DeployProgress {
  read_deploy_progress(std::fs::read_to_string(scene.at("live/deploy-progress.json")).ok().as_deref())
    .unwrap()
}

// A deployment run on a thread of its own, its lines heard as it says them.
pub(super) fn deploying<'scope>(
  scope: &'scope std::thread::Scope<'scope, '_>,
  scene: &'scope Scene,
  ask: DeployAsk,
) -> (std::thread::ScopedJoinHandle<'scope, (u8, String)>, mpsc::Receiver<String>) {
  let (told, heard) = mpsc::channel();
  let running = scope.spawn(move || {
    let hands = Hands {
      told: Some(told),
      ..Hands::default()
    };
    let code = scene.run_with(&ask, &Told(true), &hands, &scene.env());

    (code, said(&hands))
  });

  (running, heard)
}

pub(super) fn hears(heard: &mpsc::Receiver<String>, words: &str) {
  let line = heard_until(heard, &[words], Instant::now() + Duration::from_secs(60));

  assert!(line.is_some(), "never said: {words}");
}

#[test]
fn a_held_deployment_swaps_only_once_the_hold_lets_go() {
  let (scene, held) = held_scene();
  let before = live(&scene);

  std::fs::write(&held, "").unwrap();
  scene.write("note", "second");

  let second = scene.push("second");

  std::thread::scope(|scope| {
    let (running, heard) = deploying(scope, &scene, asking(&scene, None));

    hears(&heard, "waiting on the hold export of sample: busy");
    assert_eq!(live(&scene), before);
    assert_eq!(progress(&scene).held[0].id, "export");
    std::fs::remove_file(&held).unwrap();

    let (code, said) = running.join().unwrap();

    assert_eq!(code, 0, "{said}");
  });

  assert_eq!(live(&scene), second);
  assert!(progress(&scene).held.is_empty());
}

#[test]
fn a_hold_taken_after_the_build_is_waited_on_before_the_swap() {
  let (scene, held) = held_scene();
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write(
    "testbed.toml",
    &declared.replace("test -f bin/app", &format!("test -f bin/app && touch {}", held.display())),
  );

  let second = scene.push("a step the hold begins during");

  std::thread::scope(|scope| {
    let (running, heard) = deploying(scope, &scene, asking(&scene, None));

    hears(&heard, "waiting on the hold export");
    assert_ne!(live(&scene), second);
    std::fs::remove_file(&held).unwrap();
    assert_eq!(running.join().unwrap().0, 0);
  });

  assert_eq!(live(&scene), second);
}

#[test]
fn a_rollback_waits_on_the_hold_before_it_swaps() {
  let (scene, held) = held_scene();
  let first = live(&scene);

  scene.write("note", "second");

  let second = scene.push("second");

  assert_eq!(scene.run_with(&asking(&scene, None), &Told(true), &Hands::default(), &scene.env()), 0);
  std::fs::write(&held, "").unwrap();

  let ask = DeployAsk {
    commit: Some(first.clone()),
    message: Some("the newer release breaks".to_owned()),
    no_check: true,
    rollback: Some(DeploymentRollback {
      by: "tester".to_owned(),
      why: "the newer release breaks".to_owned(),
    }),
    ..asking(&scene, None)
  };

  std::thread::scope(|scope| {
    let (running, heard) = deploying(scope, &scene, ask);

    hears(&heard, "waiting on the hold export");
    assert_eq!(live(&scene), second);
    std::fs::remove_file(&held).unwrap();

    let (code, said) = running.join().unwrap();

    assert_eq!(code, 0, "{said}");
  });

  assert_eq!(live(&scene), first);
}

#[test]
fn an_urgent_deployment_goes_past_the_hold_and_records_who_and_why() {
  let (scene, held) = held_scene();

  std::fs::write(&held, "").unwrap();
  scene.write("note", "second");

  let second = scene.push("second");
  let ask = DeployAsk {
    urgent: Some(FirstMark::now("tester", "a broken page")),
    record: Some(scene.at("data")),
    ..asking(&scene, None)
  };
  let hands = Hands::default();

  assert_eq!(scene.run_with(&ask, &Told(true), &hands, &scene.env()), 0, "{}", said(&hands));
  assert_eq!(live(&scene), second);

  let urgent = progress(&scene).urgent.unwrap();

  assert_eq!((urgent.by.as_str(), urgent.why.as_str()), ("tester", "a broken page"));

  let recorded = Record::open(&scene.at("data")).unwrap().deployments(&PageQuery::default()).unwrap();

  assert_eq!(recorded.items[0].urgent, Some(urgent));
  assert_eq!(scene.events().last().unwrap()["detail"]["urgent"]["why"], "a broken page");
}

#[test]
fn a_deployment_made_urgent_while_it_is_held_goes() {
  let (scene, held) = held_scene();

  std::fs::write(&held, "").unwrap();
  scene.write("note", "second");

  let second = scene.push("second");
  let ask = asking(&scene, Some(UNIT));
  let line = ask.line.clone().unwrap().lock;

  std::thread::scope(|scope| {
    let (running, heard) = deploying(scope, &scene, ask);

    hears(&heard, "waiting on the hold export");

    let status = status_lines(&line, 0).join("\n");

    assert!(status.contains("on the hold export of sample: busy"), "{status}");

    let made = make_urgent(&MarkAsk {
      line: &line,
      unit: UNIT,
      mark: FirstMark::now("tester", "a broken page"),
      running: &|_| true,
      recorded: &|_| Ok(true),
    });

    assert!(made.is_ok(), "{made:?}");

    let (code, said) = running.join().unwrap();

    assert_eq!(code, 0, "{said}");
  });

  assert_eq!(live(&scene), second);
  assert_eq!(progress(&scene).urgent.unwrap().by, "tester");
  assert_eq!(urgent_left(&line, UNIT), None);
}

#[test]
fn an_urgent_deployment_releases_the_held_one_ahead_of_it() {
  let (scene, held) = held_scene();

  std::fs::write(&held, "").unwrap();
  scene.write("note", "second");
  scene.push("second");

  let earlier = asking(&scene, Some(UNIT));

  std::thread::scope(|scope| {
    let (running, heard) = deploying(scope, &scene, earlier);

    hears(&heard, "waiting on the hold export");
    scene.write("note", "third");

    let third = scene.push("third");
    let later = DeployAsk {
      urgent: Some(FirstMark::now("tester", "a broken page")),
      ..asking(&scene, Some(LATER_UNIT))
    };
    let hands = Hands::default();

    assert_eq!(scene.run_with(&later, &Told(true), &hands, &scene.env()), 0, "{}", said(&hands));
    assert_eq!(running.join().unwrap().0, 0);
    assert_eq!(live(&scene), third);
  });
}
