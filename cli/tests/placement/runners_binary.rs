//! The runners' binary is built there once, and runs stay here until it stands.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use bmo_testbed_cli::placement::runners::{Ahead, REST_DIR, resting};
use serde_json::{Value, json};

use super::runners_stand::{Stand, Ways, stand};
use super::*;

fn built(stand: &Stand) -> String {
  git(
    &stand.testbed,
    &["for-each-ref", "--format=%(objectname)", "refs/heads/bmo-bench-binary"],
  )
}

// "with no file released the build is started once, and the run runs on this computer"
#[test]
fn a_missing_binary_starts_one_build_and_the_run_stays_here() {
  let stand = stand(Ways::Unbuilt);
  let within = Duration::from_secs(60);

  assert_eq!(
    stand.run(|| until("the build is asked for", || !built(&stand).is_empty(), within)),
    (None, 1)
  );
  assert_eq!(
    git(&stand.testbed, &["ls-tree", "-r", "--name-only", &built(&stand)]),
    ".github/workflows/binary.yml\nplan.json"
  );

  // Taken away, so a second start would be seen.
  git(&stand.testbed, &["update-ref", "-d", "refs/heads/bmo-bench-binary"]);

  let asked = stand.hub.releases.load(Ordering::SeqCst);

  // Asked twice more: once before the plan and once before the start.
  assert_eq!(
    stand.run(|| until(
      "the release is asked again",
      || stand.hub.releases.load(Ordering::SeqCst) >= asked + 2,
      within
    )),
    (None, 1)
  );
  assert_eq!(built(&stand), "");
  assert!(stand.bench().is_empty());
}

// Asked often enough that the run is past its send and waiting for the release.
fn waiting(stand: &Stand) {
  until(
    "the release is waited for",
    || stand.hub.releases.load(Ordering::SeqCst) >= 4,
    Duration::from_secs(60),
  );
}

// "a run that waits while the binary is built is sent once it stands"
#[test]
fn a_run_still_waiting_when_the_binary_stands_is_sent() {
  let stand = stand(Ways::Unbuilt);
  let release = || {
    waiting(&stand);
    stand.listen_again();
    stand.hub.released.store(true, Ordering::SeqCst);
    stand.told();
  };

  assert_eq!(stand.run(release), (Some(0), 0));
}

#[test]
fn a_seat_that_comes_before_the_binary_runs_the_run_here_once() {
  let stand = stand(Ways::Unbuilt);

  assert_eq!(stand.run(|| waiting(&stand)), (None, 1));
  assert!(stand.bench().is_empty());
}

#[test]
fn a_failed_build_rests_the_runners_and_is_told_once() {
  let stand = stand(Ways::Unbuildable);
  let within = Duration::from_secs(60);
  let rested = || until("the runners rest", || !resting(&stand.root).is_empty(), within);

  assert_eq!(stand.run(rested), (None, 1));

  let rests = resting(&stand.root);
  let why = &rests[0].why;

  assert_eq!((rests.len(), &rests[0].repository), (1, &None));
  assert!(why.contains("step build") && why.contains(".log"), "{why}");
  assert!(stand.runners().state().lines().iter().any(|line| line.contains(why.as_str())));
  assert_eq!(stand.events(), "runners-resting\n");

  // Taken away, so another build would be seen.
  git(&stand.testbed, &["update-ref", "-d", "refs/heads/bmo-bench-binary"]);
  assert_eq!(stand.run(|| stand.told_within(Duration::from_millis(500))), (None, 1));
  assert_eq!(built(&stand), "");

  // With the rest gone, the failed build is neither read again nor built again yet.
  std::fs::remove_dir_all(stand.root.join(REST_DIR)).unwrap();

  let asked = stand.hub.releases.load(Ordering::SeqCst);
  let asked_again = || stand.hub.releases.load(Ordering::SeqCst) >= asked + 3;

  assert_eq!(stand.run(|| until("the release is asked again", asked_again, within)), (None, 1));
  assert_eq!((built(&stand), resting(&stand.root).len()), (String::new(), 0));
  assert_eq!(stand.events(), "runners-resting\n");
}

// The testbed's tree at a release to come, a sibling beside it, and the commit it stands on.
fn to_come(stand: &Stand) -> (PathBuf, String) {
  let sibling = stand.root.join("sib");
  let tree = stand.root.join("build");

  checkout(&sibling, "testbed = 0\n");
  git(&sibling, &["remote", "add", "origin", "https://github.com/one/sib.git"]);
  git(&stand.root, &["clone", "-q", "testbed.git", "build"]);
  std::fs::write(tree.join("testbed.toml"), "testbed = 0\n[test]\nsibling_trees = [\"../sib\"]\n").unwrap();
  git(&tree, &["commit", "-q", "-a", "-m", "sibling"]);
  as_github(stand, &tree);

  let commit = git(&tree, &["rev-parse", "HEAD"]);

  (tree, commit)
}

fn as_github(stand: &Stand, tree: &Path) {
  let github = "https://github.com/one/testbed.git";

  git(tree, &["remote", "set-url", "origin", github]);
  git(tree, &["config", &format!("url.{}.insteadOf", stand.testbed.display()), github]);
}

fn ahead(stand: &Stand, (tree, commit): &(PathBuf, String)) -> Ahead {
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

  runtime.block_on(stand.runners().build_ahead(tree, commit))
}

// The release of `commit` put live, as a deployment's flip does.
fn flipped(stand: &Stand, commit: &str) {
  let release = stand.root.join("deploy-releases/bbbbbbbbbbbb");

  git(&stand.root, &["clone", "-q", "build", "deploy-releases/bbbbbbbbbbbb"]);
  as_github(stand, &release);
  std::fs::create_dir_all(release.join("bin")).unwrap();
  std::fs::write(release.join("bin/built-from"), commit).unwrap();
  std::fs::remove_file(stand.root.join("deploy")).unwrap();
  std::os::unix::fs::symlink("deploy-releases/bbbbbbbbbbbb", stand.root.join("deploy")).unwrap();
}

fn live_commit(stand: &Stand) -> String {
  std::fs::read_to_string(stand.root.join("deploy/bin/built-from")).unwrap()
}

fn mark(stand: &Stand, commit: &str) -> Value {
  let text = std::fs::read_to_string(stand.root.join("testbed/runners-binary").join(commit)).unwrap();

  serde_json::from_str(&text).unwrap()
}

fn marked(stand: &Stand, commit: &str, text: &str) {
  let marks = stand.root.join("testbed/runners-binary");

  std::fs::create_dir_all(&marks).unwrap();
  std::fs::write(marks.join(commit), text).unwrap();
}

fn pushed_plan(stand: &Stand) -> String {
  git(&stand.testbed, &["show", &format!("{}:plan.json", built(stand))])
}

// Taken away, so another push would be seen.
fn unpush(stand: &Stand) {
  git(&stand.testbed, &["update-ref", "-d", "refs/heads/bmo-bench-binary"]);
}

fn names(stand: &mut Stand, name: &str) {
  let file = stand.root.join("names");

  std::fs::write(&file, format!("{name}\n")).unwrap();
  stand.names = Some(file);
}

#[test]
fn a_build_ahead_is_pushed_once_for_each_state_of_the_siblings() {
  let stand = stand(Ways::Unbuilt);
  let next = to_come(&stand);
  let live = live_commit(&stand);

  assert_eq!(ahead(&stand, &next), Ahead::Going);

  let tag = mark(&stand, &next.1)["tag"].as_str().unwrap().to_owned();
  let plan: Value = serde_json::from_str(&pushed_plan(&stand)).unwrap();

  assert!(tag.starts_with(&format!("runner-{}-", next.1)), "{tag}");
  assert_eq!(plan["keep"], json!([format!("runner-{live}")]));
  unpush(&stand);
  assert_eq!((ahead(&stand, &next), built(&stand)), (Ahead::Going, String::new()));

  git(&stand.root.join("sib"), &["commit", "-q", "--allow-empty", "-m", "moved"]);
  assert_eq!(ahead(&stand, &next), Ahead::Going);
  assert!(!built(&stand).is_empty());
  assert_ne!(mark(&stand, &next.1)["tag"], json!(tag));

  // The live commit's runs keep the binary they have.
  unpush(&stand);
  assert_eq!((ahead(&stand, &(next.0.clone(), live)), built(&stand)), (Ahead::Ready, String::new()));
}

#[test]
fn the_release_put_live_runs_the_binary_built_ahead_of_it() {
  let stand = stand(Ways::Unbuilt);
  let next = to_come(&stand);

  assert_eq!(ahead(&stand, &next), Ahead::Going);

  let tag = mark(&stand, &next.1)["tag"].as_str().unwrap().to_owned();

  stand.hub.standing.lock().unwrap().push(tag.clone());
  assert_eq!(ahead(&stand, &next), Ahead::Ready);
  flipped(&stand, &next.1);
  stand.hub.tags.lock().unwrap().clear();
  stand.listen_again();

  assert_eq!(stand.run(|| stand.told()), (Some(0), 0));
  assert_eq!(*stand.hub.tags.lock().unwrap(), [tag.as_str()]);

  let release = stand.hub.plan()["testbed"]["release"].as_str().unwrap().to_owned();

  assert!(release.ends_with(&format!("/{tag}/bmo-testbed")), "{release}");
}

#[test]
fn two_failed_builds_ahead_leave_the_runners_unrested_and_the_release_builds_at_once() {
  let stand = stand(Ways::Unbuildable);
  let next = to_come(&stand);

  assert_eq!(ahead(&stand, &next), Ahead::Going);
  unpush(&stand);
  assert_eq!(ahead(&stand, &next), Ahead::Going);
  assert!(!built(&stand).is_empty());
  unpush(&stand);

  for _ in 0..2 {
    let given_up = ahead(&stand, &next);

    assert!(matches!(&given_up, Ahead::Failed(why) if why.contains("step build")), "{given_up:?}");
    assert_eq!(built(&stand), "");
  }

  assert!(resting(&stand.root).is_empty());

  let planned = mark(&stand, &next.1)["plan"].as_str().unwrap().to_owned();
  let within = Duration::from_secs(60);

  flipped(&stand, &next.1);
  assert_eq!(
    stand.run(|| until("the build is asked for", || !built(&stand).is_empty(), within)),
    (None, 1)
  );
  assert_eq!(pushed_plan(&stand), planned);
}

#[test]
fn a_listed_name_keeps_a_build_ahead_from_going() {
  let mut stand = stand(Ways::Unbuilt);
  let next = to_come(&stand);

  names(&mut stand, "one/sib");

  let held = ahead(&stand, &next);

  assert!(matches!(&held, Ahead::Failed(why) if why.contains("listed name")), "{held:?}");
  assert_eq!(built(&stand), "");
}

#[test]
fn a_stored_plan_holding_a_listed_name_is_not_pushed() {
  let mut stand = stand(Ways::Unbuilt);
  let live = live_commit(&stand);

  marked(
    &stand,
    &live,
    &json!({"next": 0, "pushed": null, "plan": "{\"at\": \"zebra-host\"}"}).to_string(),
  );
  names(&mut stand, "zebra-host");

  let screened = || {
    stand.told();
    stand.told_within(Duration::from_millis(500));
  };

  assert_eq!(stand.run(screened), (None, 1));
  assert_eq!(built(&stand), "");
}

// A mark written before marks were more than a time.
#[test]
fn a_mark_that_does_not_read_is_built_under_the_commits_plain_tag() {
  let stand = stand(Ways::Unbuilt);
  let live = live_commit(&stand);
  let within = Duration::from_secs(60);

  marked(&stand, &live, "1767139200000");

  assert_eq!(
    stand.run(|| until("the build is asked for", || !built(&stand).is_empty(), within)),
    (None, 1)
  );
  assert_eq!(stand.hub.tags.lock().unwrap()[0], format!("runner-{live}"));
  assert!(pushed_plan(&stand).contains(&format!("/runner-{live}/bmo-testbed")));
}
