//! The runners rest after a refusal or an unfit runner, and runs go on here.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bmo_testbed_cli::placement::runners::{REST_DIR, note_start, rest, rest_late, resting};
use bmo_testbed_core::queue::now_ms;

use super::runners_stand::{HOLDS, UNRUN_WHY, Ways, stand};
use super::{git, writing_hook};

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

// Each log kept of a runner, with its path.
fn runner_logs(root: &Path) -> Vec<(String, String)> {
  std::fs::read_dir(root.join("testbed"))
    .into_iter()
    .flatten()
    .map(|entry| entry.unwrap().path())
    .filter(|path| path.to_string_lossy().contains("-runners-"))
    .filter(|path| path.extension().is_some_and(|extension| extension == "log"))
    .map(|path| (path.display().to_string(), std::fs::read_to_string(path).unwrap()))
    .collect()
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

    let (log, record) = runner_logs(&stand.root).remove(0);
    let why = resting(&stand.root).remove(0).why;

    assert!(record.contains(UNRUN_WHY) && record.contains("said there"), "{record}");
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
  assert!(runner_logs(&stand.root).is_empty());
}

// "a run that ended before its command names the failed step, and keeps that job's log here"
#[test]
fn a_run_that_broke_before_its_command_names_the_step_and_keeps_its_log() {
  let stand = stand(Ways::Broken);

  assert_eq!(stand.run(|| stand.told()), (None, 1));

  let (log, record) = runner_logs(&stand.root).remove(0);
  let why = resting(&stand.root).remove(0).why;

  assert!(why.contains("step packages of job bench 0"), "{why}");
  assert!(why.contains("E: Unable to locate package mold"), "{why}");
  assert!(why.contains("Process completed with exit code 100.") && why.contains(&log), "{why}");
  assert!(
    record.contains("env: listed in the group") && !why.contains("listed in the group"),
    "{why}"
  );
  assert!(!record.contains("ghp_"), "{record}");
}

#[test]
fn a_log_github_does_not_hold_still_rests_naming_the_step() {
  let stand = stand(Ways::Unlogged);

  assert_eq!(stand.run(|| stand.told()), (None, 1));

  let why = resting(&stand.root).remove(0).why;

  assert!(why.contains("step packages of job bench 0") && why.contains("404"), "{why}");
  assert!(runner_logs(&stand.root).is_empty());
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

// "with no list a run goes as ever and its results leave one; a run needing what that list does not hold stays
// here, nothing pushed and nothing rested, while another of the repository goes"
#[test]
fn a_run_needing_what_no_runner_has_stays_here_and_rests_nothing() {
  let stand = stand(Ways::Ends(0));
  let kept = stand.root.join("testbed/runners-holds.json");

  assert_eq!(stand.run_of(&["git", "--version"], || stand.told()), (Some(0), 0));
  assert_eq!(std::fs::read_to_string(&kept).unwrap(), HOLDS);

  let pushed = git(&stand.remote, &["rev-parse", "bmo-bench"]);

  assert_eq!(stand.run_of(&["git", "--version"], || {}), (None, 1));
  assert_eq!(git(&stand.remote, &["rev-parse", "bmo-bench"]), pushed);
  assert!(resting(&stand.root).is_empty());

  stand.listen_again();
  assert_eq!(stand.run(|| stand.told()), (Some(0), 0));
  assert_ne!(git(&stand.remote, &["rev-parse", "bmo-bench"]), pushed);
}

// "a package no runner has keeps the run here; a program a tool of the repository or the policy gives does not"
#[test]
fn a_declared_tool_counts_as_held_and_an_unlisted_package_does_not() {
  let stand = stand(Ways::Ends(0));
  let declared = |packages: &str| {
    format!(
      "testbed = 0\n[test]\nprograms = [\"stand-one\", \"uv\"]\npackages = [{packages}]\n[[test.tool]]\n\
       url = \"https://example.org/a.tar\"\nsha256 = \"{}\"\nprograms = {{ stand-one = \"one\" }}\n",
      "0f".repeat(32)
    )
  };

  std::fs::create_dir_all(stand.root.join("testbed")).unwrap();
  std::fs::write(stand.root.join("testbed/runners-holds.json"), HOLDS).unwrap();
  std::fs::write(stand.work.join("testbed.toml"), declared("\"libstand-dev\"")).unwrap();
  git(&stand.work, &["add", "testbed.toml"]);
  git(&stand.work, &["commit", "-q", "-m", "needs"]);
  git(&stand.work, &["push", "-q", "origin", "HEAD:main"]);

  assert_eq!(stand.run(|| {}), (None, 1));
  assert!(git(&stand.remote, &["branch", "--list", "bmo-bench"]).is_empty());

  std::fs::write(stand.work.join("testbed.toml"), declared("\"mold\"")).unwrap();
  stand.listen_again();
  assert_eq!(stand.run(|| stand.told()), (Some(0), 0));
}

// A run sent before now and one sent after, whatever the clock's millisecond.
fn late(root: &Path, sent_from_now_ms: i64) -> bool {
  rest_late(root, &writing_hook(root), now_ms() + sent_from_now_ms, "late")
}

fn events(root: &Path) -> String {
  std::fs::read_to_string(root.join("events")).unwrap_or_default()
}

#[test]
fn a_late_run_rests_nothing_where_another_started_since_it_was_sent() {
  let dir = tempfile::tempdir().unwrap();

  note_start(dir.path());

  assert!(!late(dir.path(), -1000));
  assert!(resting(dir.path()).is_empty());
  assert_eq!(events(dir.path()), "");
}

#[test]
fn late_starts_in_a_row_rest_longer_up_to_ten_minutes_and_a_start_begins_anew() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let rests_for = |seconds: u64| {
    let from = ms_from_now(Duration::from_secs(seconds));

    assert!(late(root, 1000));

    let until = resting(root).remove(0).until;

    assert!((from..=ms_from_now(Duration::from_secs(seconds))).contains(&until), "{seconds}");
    // One standing already is neither begun again nor counted.
    assert!(!late(root, 1000));
    std::fs::remove_dir_all(root.join(REST_DIR)).unwrap();
  };

  for seconds in [60, 120, 240, 480, 600, 600] {
    rests_for(seconds);
  }

  note_start(root);
  rests_for(60);
  assert_eq!(events(root), "runners-resting\n".repeat(7));
}

#[test]
fn a_start_lifts_the_rest_of_a_late_run_and_no_other() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();

  assert!(late(root, 1000));
  note_start(root);
  assert!(resting(root).is_empty());

  rest(root, &writing_hook(root), None, "refused", Duration::from_secs(600));
  note_start(root);
  assert_eq!(resting(root).len(), 1);
}

#[test]
fn a_refusal_replaces_the_rest_of_a_late_run_and_is_told() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();

  assert!(late(root, 1000));
  rest(root, &writing_hook(root), None, "refused", Duration::from_secs(600));

  let rests = resting(root);

  assert_eq!((rests.len(), rests[0].why.as_str()), (1, "refused"));
  assert!(rests[0].until > ms_from_now(Duration::from_secs(500)));
  assert_eq!(events(root), "runners-resting\n".repeat(2));
}

#[test]
fn a_refused_cache_removal_changes_nothing_of_the_run() {
  let stand = stand(Ways::Ends(0));

  assert_eq!(stand.run(|| stand.told()), (Some(0), 0));
  assert_eq!(stand.hub.caches_kept.load(Ordering::SeqCst), 1);
}
