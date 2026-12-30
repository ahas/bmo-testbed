//! The gate run ahead of the deployment's turn: what it came to stands for the gate in line where it may, and
//! the gate runs in line where it may not.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use bmo_testbed_deploy::deployment::{Ahead, AheadAsk};

use super::*;

#[derive(Default)]
struct Seen {
  asked: AtomicUsize,
  seats: AtomicUsize,
  dropped: AtomicUsize,
  passes: AtomicUsize,
}

impl Seen {
  fn counts(&self) -> [usize; 4] {
    [&self.asked, &self.seats, &self.dropped, &self.passes].map(|count| count.load(Ordering::SeqCst))
  }
}

// A gate in line that passes, and ahead of its turn comes to what it is told.
struct Front {
  seen: Arc<Seen>,
  came: Option<GateOutcome>,
}

struct Told {
  seen: Arc<Seen>,
  came: Option<GateOutcome>,
}

impl Ahead for Told {
  fn failed(&self) -> bool {
    self.came.as_ref().is_some_and(|came| !came.passed)
  }

  fn seat_came(&self) {
    self.seen.seats.fetch_add(1, Ordering::SeqCst);
  }

  fn outcome(&self) -> Option<GateOutcome> {
    self.came.clone()
  }
}

impl Drop for Told {
  fn drop(&mut self) {
    self.seen.dropped.fetch_add(1, Ordering::SeqCst);
  }
}

impl Gate for Front {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    self.seen.passes.fetch_add(1, Ordering::SeqCst);
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }

  fn ahead(&self, _: &AheadAsk<'_>) -> Option<Box<dyn Ahead>> {
    self.seen.asked.fetch_add(1, Ordering::SeqCst);
    Some(Box::new(Told {
      seen: Arc::clone(&self.seen),
      came: self.came.clone(),
    }))
  }
}

fn front(came: Option<GateOutcome>) -> Front {
  Front {
    seen: Arc::default(),
    came,
  }
}

fn came(passed: bool, heads: &[&str]) -> GateOutcome {
  GateOutcome {
    passed,
    reason: if passed { String::new() } else { "the suite failed there".to_owned() },
    footing: Some(GateFooting {
      heads: heads.iter().map(|head| (*head).to_owned()).collect(),
      toolchains: "there".to_owned(),
      machine: Some("GitHub".to_owned()),
    }),
    ..GateOutcome::default()
  }
}

fn asking(scene: &Scene) -> DeployAsk {
  DeployAsk {
    line: Some(line_of(scene, Duration::from_secs(3600))),
    record: Some(scene.at("testbed-data")),
    ..DeployAsk::default()
  }
}

#[test]
fn a_pass_that_came_ahead_on_the_same_ground_is_not_judged_again() {
  let scene = Scene::new();
  let hands = Hands::default();
  let gate = front(Some(came(true, &[])));
  let code = scene.run_with(&asking(&scene), &gate, &hands, &scene.env());

  assert_eq!(code, 0, "{}", said(&hands));
  assert_eq!(gate.seen.counts(), [1, 1, 1, 0]);
}

// Broken, unclaimed as the seat came, or judged beside other sibling heads: the line's own gate judges.
#[test]
fn what_may_not_stand_leaves_the_gate_to_the_line() {
  let broken = GateOutcome {
    broken: true,
    ..came(false, &[])
  };

  for came in [None, Some(came(true, &["moved"])), Some(broken)] {
    let scene = Scene::new();
    let hands = Hands::default();
    let gate = front(came);
    let code = scene.run_with(&asking(&scene), &gate, &hands, &scene.env());

    assert_eq!(code, 0, "{}", said(&hands));
    assert_eq!(gate.seen.counts()[3], 1, "{}", said(&hands));
  }
}

#[test]
fn a_failure_ahead_leaves_the_line_and_ends_as_a_failed_gate() {
  let scene = Scene::new();
  let hands = Hands::default();
  let ask = asking(&scene);
  // The seat is never let go.
  let _held = ask.line.as_ref().unwrap().take(&earlier_ticket(), &|_| {}).unwrap();
  let gate = front(Some(came(false, &[])));
  let code = scene.run_with(&ask, &gate, &hands, &scene.env());
  let commit = must(&["rev-parse", "HEAD"], &scene.source);
  let name = Repository::read(&scene.source).unwrap().name();

  assert_ne!(code, 0, "{}", said(&hands));
  assert_eq!(gate.seen.counts(), [1, 0, 1, 0]);
  assert!(said(&hands).contains("the suite failed there"), "{}", said(&hands));
  let recorded = Record::open(&scene.at("testbed-data"))
    .unwrap()
    .newest_ended_deployment(&name, commit.trim())
    .unwrap()
    .unwrap();

  assert_eq!(
    (recorded.state, recorded.stopped_for),
    (DeploymentState::Stopped, Some(StopCode::Check))
  );
  assert!(!scene.deploy_dir().exists());
}

// A later commit asked for while the line was waited for takes the earlier's place, and its pass with it.
#[test]
fn a_pass_ahead_is_not_used_for_a_later_commit_joined_at_the_seat() {
  let scene = Scene::new();
  let ask = asking(&scene);
  let held = ask.line.as_ref().unwrap().take(&earlier_ticket(), &|_| {}).unwrap();
  let gate = front(Some(came(true, &[])));
  let seen = Arc::clone(&gate.seen);
  scene.write("notes.txt", "second\n");
  let earlier = scene.push("second");
  let (told, heard) = std::sync::mpsc::channel();
  let (told_later, heard_later) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);

  let asked = DeployAsk {
    commit: Some(earlier),
    unit: Some("bmo-deploy-earlier".to_owned()),
    ..ask.clone()
  };

  std::thread::scope(|scope| {
    let deploying = scope.spawn(|| {
      let hands = Hands {
        told: Some(told),
        ..Hands::default()
      };

      scene.run_with(&asked, &gate, &hands, &scene.env())
    });

    heard_until(&heard, &["waiting for the deployment line"], given_up);

    scene.write("notes.txt", "third\n");
    let later = scene.push("third");
    let asked_later = DeployAsk {
      commit: Some(later),
      unit: Some("bmo-deploy-later".to_owned()),
      ..ask.clone()
    };
    let (scene, gate) = (&scene, &Passed);
    let deploying_later = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_later),
        ..Hands::default()
      };

      scene.run_with(&asked_later, gate, &hands, &scene.env())
    });

    heard_until(&heard_later, &[words_of(&DEPLOY.run.root_waiting)], given_up);
    drop(held);
    assert_eq!((deploying.join().unwrap(), deploying_later.join().unwrap()), (0, 0));
  });

  assert_eq!(seen.counts(), [1, 1, 1, 1]);
}
