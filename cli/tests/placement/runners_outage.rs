//! The runners rest after a refusal or an unfit runner, and runs go on here.

use std::sync::atomic::Ordering;

use bmo_testbed_cli::placement::runners::{rest, resting};

use super::runners_stand::{Ways, stand};

// "once refused, the next run asks the API nothing and runs on this computer"
#[test]
fn a_refused_request_rests_the_runners_and_is_told_once() {
  let stand = stand(Ways::Refusing);

  assert_eq!(stand.run(|| stand.told()), (None, 1));

  let asked = stand.hub.asked.load(Ordering::SeqCst);

  assert_eq!(resting(&stand.root).len(), 1);
  assert_eq!(stand.run(|| {}), (None, 1));
  assert_eq!(stand.hub.asked.load(Ordering::SeqCst), asked);
  assert_eq!(stand.events(), "runners-resting\n");
  assert!(stand.bench().is_empty());
}

// "a runner lacking a program rests that repository alone, and the run is run again here"
#[test]
fn a_runner_unfit_for_the_repository_rests_it_alone() {
  let stand = stand(Ways::Lacking);

  assert_eq!(stand.run(|| stand.told()), (None, 1));

  let rests = resting(&stand.root);

  assert_eq!(rests.len(), 1);
  assert_eq!(rests[0].repository.as_deref(), Some("one/open"));
}

// "a rest begun by many at once is told once"
#[test]
fn a_rest_begun_by_many_at_once_is_told_once() {
  let stand = stand(Ways::Refusing);
  let hook = stand.runners().hook;

  std::thread::scope(|scope| {
    for _ in 0..8 {
      scope.spawn(|| rest(&stand.root, &hook, None, "refused", std::time::Duration::from_secs(60)));
    }
  });

  assert_eq!(stand.events(), "runners-resting\n");
}
