//! The runners rest after a refusal or an unfit runner, and runs go on here.

use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bmo_testbed_cli::placement::runners::{rest, resting};

use super::runners_stand::{UNRUN_WHY, Ways, stand};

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

fn ms_from_now(span: Duration) -> i64 {
  i64::try_from((SystemTime::now().duration_since(UNIX_EPOCH).unwrap() + span).as_millis()).unwrap()
}

// "a runner that could not run a job, or a run ended before its command, rests that repository for ten
// minutes, and its next run is not pushed"
#[test]
fn a_run_that_broke_on_the_runner_rests_its_repository_alone_for_a_while() {
  for ways in [Ways::Unrun, Ways::Broken] {
    let stand = stand(ways);

    assert_eq!(stand.run(|| stand.told()), (None, 1));

    let rests = resting(&stand.root);
    let asked = stand.hub.asked.load(Ordering::SeqCst);

    assert_eq!(rests.len(), 1);
    assert_eq!(rests[0].repository.as_deref(), Some("one/open"));
    assert!(rests[0].until <= ms_from_now(Duration::from_secs(600)));
    assert_eq!(stand.run(|| {}), (None, 1));
    assert_eq!(stand.hub.asked.load(Ordering::SeqCst), asked);
  }
}

// "what a runner that ran no command said stays on this computer, and the rest names where"
#[test]
fn a_runner_that_ran_no_command_leaves_what_it_said_in_a_log_the_rest_names() {
  for ways in [Ways::Unrun, Ways::Lacking] {
    let stand = stand(ways);

    assert_eq!(stand.run(|| stand.told()), (None, 1));

    let (log, record) = std::fs::read_dir(stand.root.join("testbed"))
      .unwrap()
      .map(|entry| entry.unwrap().path())
      .filter(|path| path.extension().is_some_and(|extension| extension == "log"))
      .map(|path| (path.display().to_string(), std::fs::read_to_string(path).unwrap()))
      .find(|(_, text)| text.contains("said there"))
      .unwrap();
    let why = resting(&stand.root).remove(0).why;

    assert!(record.contains(UNRUN_WHY), "{record}");
    assert!(why.contains(UNRUN_WHY) && why.contains(&log), "{why}");
    assert!(stand.runners().state().lines().join("\n").contains(&log));
    assert!(std::fs::read_to_string(stand.root.join("payloads")).unwrap().contains(&log));
    assert_eq!(
      stand.hub.removed.load(Ordering::SeqCst),
      stand.hub.plan()["jobs"].as_array().unwrap().len()
    );
  }
}

#[test]
fn a_run_called_off_on_github_rests_nothing() {
  let stand = stand(Ways::CalledOff);

  assert_eq!(stand.run(|| stand.told()), (None, 1));
  assert!(resting(&stand.root).is_empty());
}

// "a rest begun by many at once is told once"
#[test]
fn a_rest_begun_by_many_at_once_is_told_once() {
  let stand = stand(Ways::Refusing);
  let hook = stand.runners().hook;

  std::thread::scope(|scope| {
    for _ in 0..8 {
      scope.spawn(|| rest(&stand.root, &hook, None, "refused", Duration::from_secs(60)));
    }
  });

  assert_eq!(stand.events(), "runners-resting\n");
}
