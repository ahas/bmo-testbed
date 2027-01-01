//! A check that runs past the policy's time is told once, whether the gate passed or not, and the deployment
//! goes on as it would have.

use std::sync::Arc;

use bmo_testbed_client::{LongTest, PartTime};

use super::*;

// A gate that takes as long as it is told on the deployment's clock, then passes or fails.
struct Took {
  late_ms: Arc<AtomicI64>,
  minutes: i64,
  passed: bool,
}

impl Gate for Took {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    self.late_ms.fetch_add(self.minutes * 60 * 1000, Ordering::Relaxed);

    let part = |name: &str, seconds: i64| PartTime {
      name: name.to_owned(),
      millis: seconds * 1000,
      long_tests: Vec::new(),
    };
    let test = |name: &str, seconds: i64| LongTest {
      name: name.to_owned(),
      seconds,
      running_since: None,
    };
    let mut app = part("app/", 400);

    app.long_tests = vec![test("short", 11), test("waits", 240), test("slow", 70), test("slower", 90)];

    GateOutcome {
      passed: self.passed,
      reason: "failed".to_owned(),
      parts: vec![part("lint", 5), app, part("build", 90), part("web/", 200)],
      ..GateOutcome::default()
    }
  }
}

// The deployment run with its slow check told to the scene's hook, the gate taking the minutes given.
fn run_taking(scene: &Scene, minutes: i64, passed: bool) -> u8 {
  let hands = Hands::default();
  let gate = Took {
    late_ms: Arc::clone(&hands.late_ms),
    minutes,
    passed,
  };
  let ask = DeployAsk {
    slow_hook: Some(scene.hook()),
    ..DeployAsk::default()
  };

  scene.run_with(&ask, &gate, &hands, &scene.env())
}

fn slow(scene: &Scene) -> Vec<Value> {
  scene
    .events()
    .into_iter()
    .filter(|event| event["event"] == "deploy-check-slow")
    .collect()
}

#[test]
fn a_check_past_the_limit_is_told_once_with_its_longest_parts_and_the_commit_goes_live() {
  let scene = Scene::new();

  let began = std::time::Instant::now();

  assert_eq!(run_taking(&scene, 12, true), 0);

  // The gate's minutes on the deployment's clock and no more than the run really took, rounded as they are told.
  let most = ((12.0 * 60.0 + began.elapsed().as_secs_f64()) / 6.0).round() / 10.0;

  let [event] = slow(&scene).try_into().unwrap();

  assert_eq!(event["repository"], "sample");
  // The deployment's own work before the gate is real time on top of the gate's.
  let minutes = event["detail"]["minutes"].as_f64().unwrap();

  assert!((12.0..=most).contains(&minutes), "{minutes} of {most}");
  assert_eq!(
    event["detail"]["longest"],
    serde_json::json!([
      { "name": "app/", "seconds": 400, "tests": [
        { "name": "waits", "seconds": 240 },
        { "name": "slower", "seconds": 90 },
        { "name": "slow", "seconds": 70 },
      ] },
      { "name": "web/", "seconds": 200, "tests": [] },
      { "name": "build", "seconds": 90, "tests": [] },
    ])
  );
  let summary = event["summary"].as_str().unwrap();

  assert!(
    summary.contains("app/ 400 s (waits 240 s, slower 90 s, slow 70 s), web/ 200 s, build 90 s"),
    "{summary}"
  );
  assert!(scene.names().contains(&"deployed".to_owned()), "{:?}", scene.names());
}

#[test]
fn a_check_within_the_limit_is_not_told_and_a_slow_failed_one_is_told_once() {
  let scene = Scene::new();

  assert_eq!(run_taking(&scene, 6, true), 0);
  assert!(slow(&scene).is_empty(), "{:?}", scene.names());

  scene.declare("v2", "true");
  scene.push("second");

  assert_ne!(run_taking(&scene, 12, false), 0);
  assert_eq!(slow(&scene).len(), 1, "{:?}", scene.names());
}
