//! What a gate builds ahead of a release is begun at the gate and waited for before the flip, for a bounded
//! time, and by no urgent deployment or one that judges nothing.

use std::sync::atomic::AtomicUsize;

use bmo_testbed_client::DeploymentRollback;
use bmo_testbed_deploy::deployment::BuiltAhead;
use bmo_testbed_deploy::line::make_urgent;

use super::holding::asking;
use super::*;

// A gate that passes, and answers each look at what it builds ahead as told, the looks counted from 0.
struct Building<'a> {
  looks: AtomicUsize,
  answer: &'a dyn Fn(usize) -> Option<BuiltAhead>,
}

impl Gate for Building<'_> {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }

  fn build_ahead(&self, _: &Path, _: &str) -> Option<BuiltAhead> {
    (self.answer)(self.looks.fetch_add(1, Ordering::SeqCst))
  }
}

// Deployed with those answers, the deployment having gone live: the looks asked and what was said.
fn deployed_on(
  scene: &Scene,
  ask: DeployAsk,
  hands: &Hands,
  answer: &dyn Fn(usize) -> Option<BuiltAhead>,
) -> (usize, String) {
  let gate = Building {
    looks: AtomicUsize::new(0),
    answer,
  };
  let ask = DeployAsk {
    build_ahead_poll: Some(Duration::from_millis(1)),
    ..ask
  };
  let code = scene.run_with(&ask, &gate, hands, &scene.env());

  assert_eq!(code, 0, "{}", said(hands));
  (gate.looks.load(Ordering::SeqCst), said(hands))
}

fn waited(said: &str) -> usize {
  said.matches(words_of(&DEPLOY.run.build_ahead_waiting)).count()
}

#[test]
fn the_flip_waits_until_what_is_built_ahead_is_ready() {
  let scene = Scene::new();
  let live = scene.deploy_dir();
  let answer = |look| {
    assert!(!live.exists(), "live at look {look}");
    Some(if look < 3 { BuiltAhead::Going } else { BuiltAhead::Ready })
  };
  let (looks, said) = deployed_on(&scene, DeployAsk::default(), &Hands::default(), &answer);

  assert_eq!((looks, waited(&said)), (4, 1), "{said}");
  assert!(live.exists());
}

#[test]
fn a_build_ahead_that_fails_is_told_and_the_release_goes_live() {
  let scene = Scene::new();
  let answer = |look| {
    Some(if look == 0 {
      BuiltAhead::Going
    } else {
      BuiltAhead::Failed("the build broke".to_owned())
    })
  };
  let (looks, said) = deployed_on(&scene, DeployAsk::default(), &Hands::default(), &answer);

  assert_eq!(looks, 2);
  assert!(said.contains("the build broke"), "{said}");
}

#[test]
fn a_build_ahead_still_going_at_the_bound_is_gone_past() {
  let scene = Scene::new();
  let hands = Hands::default();
  let late = hands.late_ms.clone();
  let bound_ms = i64::try_from(DEPLOY.numbers.build_ahead_wait_seconds).unwrap() * 1000;
  let answer = move |look| {
    if look == 2 {
      late.fetch_add(bound_ms, Ordering::Relaxed);
    }

    assert!(look < 5, "still waiting");
    Some(BuiltAhead::Going)
  };
  let (looks, said) = deployed_on(&scene, DeployAsk::default(), &hands, &answer);

  assert_eq!(looks, 3);
  assert!(said.contains(&DEPLOY.numbers.build_ahead_wait_seconds.to_string()), "{said}");
}

#[test]
fn an_urgent_mark_ends_the_wait_and_an_urgent_deployment_looks_once_and_does_not_wait() {
  let scene = Scene::new();
  let ask = asking(&scene, Some("bmo-deploy-1-1"));
  let line = ask.line.clone().unwrap().lock;
  let marked = |look| {
    if look == 2 {
      let made = make_urgent(&MarkAsk {
        line: &line,
        unit: "bmo-deploy-1-1",
        mark: FirstMark::now("tester", "a broken page"),
        running: &|_| true,
        recorded: &|_| Ok(true),
      });

      assert!(made.is_ok(), "{made:?}");
    }

    assert!(look < 5, "still waiting");
    Some(BuiltAhead::Going)
  };

  assert_eq!(deployed_on(&scene, ask, &Hands::default(), &marked).0, 3);

  let scene = Scene::new();
  let urgent = DeployAsk {
    urgent: Some(FirstMark::now("tester", "a broken page")),
    record: Some(scene.at("data")),
    ..DeployAsk::default()
  };
  let (looks, said) = deployed_on(&scene, urgent, &Hands::default(), &|_| Some(BuiltAhead::Going));

  // Once at the gate and once before the flip.
  assert_eq!((looks, waited(&said)), (2, 0), "{said}");
}

#[test]
fn a_gate_building_nothing_ahead_adds_no_wait() {
  let scene = Scene::new();
  let (looks, said) = deployed_on(&scene, DeployAsk::default(), &Hands::default(), &|_| None);

  assert_eq!((looks, waited(&said)), (2, 0), "{said}");
}

#[test]
fn a_deployment_that_judges_nothing_never_asks() {
  let never = |_| -> Option<BuiltAhead> { panic!("asked") };
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);
  let unchecked = DeployAsk {
    no_check: true,
    ..DeployAsk::default()
  };

  deployed_on(&scene, unchecked, &Hands::default(), &never);
  scene.write("note", "second");
  scene.push("second");
  deployed_on(&scene, DeployAsk::default(), &Hands::default(), &|_| None);

  let back = DeployAsk {
    commit: Some(first.trim().to_owned()),
    message: Some("the newer release breaks".to_owned()),
    rollback: Some(DeploymentRollback {
      by: "tester".to_owned(),
      why: "the newer release breaks".to_owned(),
    }),
    ..DeployAsk::default()
  };

  deployed_on(&scene, back, &Hands::default(), &never);

  let scene = Scene::new();
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write("testbed.toml", &declared.replace("[deploy]\n", "[deploy]\ngate = false\n"));
  scene.push("no gate");
  deployed_on(&scene, DeployAsk::default(), &Hands::default(), &never);
}
