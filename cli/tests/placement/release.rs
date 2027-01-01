//! The testbed there held to the live testbed release: another release refused before any bench is made, brought
//! to the live release read at each asking and read back at its commit unless the caller keeps it as it stands,
//! and a run meeting one that cannot be brought passing on with its event.

use super::*;
use std::time::Instant;

const NEWER: &str = "3333333333333333333333333333333333333333";

// "where they differ, the run is not run and the deployment's stage fails, on a line naming the machine and both
// commits"; "Where they differ, or no such file reads there, it first brings the testbed there to the live
// release ... with the live release as the source"; "Where that does not take ... naming both commits and what
// the machine answered"; the copied testbed "run there once, so a copy that does not run there is found at once"
#[test]
fn a_testbed_there_of_another_release_is_brought_to_the_live_one_and_a_copy_that_does_not_run_is_refused() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");

  checkout(&repo, "testbed = 0\n");

  let machine = released(&dir, Some(FAR), Some(LIVE));
  let far_bin = dir.join("far/bin");
  let live_bin = release_of(&dir, LIVE).join("bin");
  let stale = fill_marks(
    &LANES.placed.stale,
    &[("machine", "machine-2"), ("far", &FAR[..12]), ("live", &LIVE[..12])],
  );
  let unbrought = |said: &str| fill_marks(&LANES.placed.unbrought, &[("stale", &stale), ("said", said)]);
  let uncarried = fill_marks(
    &LANES.placed.live_uncarried,
    &[
      ("release", &live_bin.parent().unwrap().to_string_lossy()),
      ("binary", "bin/bmo-testbed"),
    ],
  );

  // A bench asked for while the two differ is refused, and none is made.
  let commit = git(&repo, &["rev-parse", "HEAD"]);
  let refused = machine.ready(&repo, &commit, BenchFor::Deployment("repo")).map(|bench| bench.path);

  assert_eq!(refused, Err(stale.clone()));
  assert!(!dir.join("bench").exists());
  assert!(!dir.join("deploy-bench").exists());

  assert_eq!(machine.brought_live(), Err(unbrought(&uncarried)));
  assert_eq!(std::fs::read_to_string(far_bin.join("built-from")).unwrap().trim(), FAR);

  install(
    "#!/bin/sh\necho 'cannot execute binary file' >&2\nexit 126\n",
    &live_bin.join("bmo-testbed"),
  );

  let unrun = fill_marks(&LANES.placed.testbed_unrun, &[("said", "cannot execute binary file")]);

  assert_eq!(machine.brought_live(), Err(unbrought(&unrun)));

  install(RUNS, &live_bin.join("bmo-testbed"));

  assert_eq!(machine.brought_live(), Ok(()));
  assert_eq!(std::fs::read_to_string(far_bin.join("bmo-testbed")).unwrap(), RUNS);
  assert_eq!(std::fs::read_to_string(far_bin.join("built-from")).unwrap().trim(), LIVE);
  assert_eq!(machine.live_there(), Ok(()));
}

// "The live release is the one the testbed's deploy tree names now, read at the moment of asking, never the release
// of the process that asks: a process started from an older release ... sees the newer release live and never
// brings that machine back to its own"
#[test]
fn a_process_that_outlives_its_release_brings_the_machine_to_the_newer_live_one_never_back() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  // The process asking started while LIVE was live, and goes on asking after NEWER went live.
  let machine = released(&dir, Some(FAR), Some(LIVE));
  let far_built_from = dir.join("far/bin/built-from");

  install(RUNS, &release_of(&dir, LIVE).join("bin/bmo-testbed"));
  assert_eq!(machine.brought_live(), Ok(()));
  assert_eq!(std::fs::read_to_string(&far_built_from).unwrap().trim(), LIVE);

  install(RUNS, &go_live(&dir, NEWER).join("bin/bmo-testbed"));
  assert_eq!(machine.brought_live(), Ok(()));
  assert_eq!(std::fs::read_to_string(&far_built_from).unwrap().trim(), NEWER);
  assert_eq!(machine.brought_live(), Ok(()), "a machine on the live release is left as it stands");
  assert_eq!(std::fs::read_to_string(&far_built_from).unwrap().trim(), NEWER);
}

// "where no such file reads there, the run is not run"; "a testbed running from no release compares nothing"
#[test]
fn the_live_release_passes_one_naming_none_is_refused_and_none_live_compares_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();

  assert_eq!(released(&dir, Some(LIVE), Some(LIVE)).live_there(), Ok(()));

  std::fs::remove_file(dir.join("far/bin/built-from")).unwrap();

  let unreleased = released(&dir, None, Some(LIVE)).live_there().unwrap_err();
  let file = dir.join("far/bin/built-from");
  let opening =
    fill_marks(&LANES.placed.unreleased, &[("machine", "machine-2"), ("file", &file.to_string_lossy())]);

  assert!(unreleased.starts_with(opening.split("{said}").next().unwrap()), "{unreleased}");
  assert!(unreleased.contains(&LIVE[..12]), "{unreleased}");
  assert_eq!(released(&dir, None, None).live_there(), Ok(()));
}

// "copies that binary onto `testbed` there and the release's `bin/built-from` beside it, then reads that
// `built-from` back and checks it names the commit put live"; "Nothing is copied where ... the caller sets
// `BMO_TESTBED_PLACEMENT` empty"; "a machine that cannot be reached ... is said on a line naming the machine and
// what it answered"
#[test]
fn the_testbed_there_is_brought_to_a_release_carrying_one_and_read_back_at_its_commit() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let release = dir.join("release");
  let machine = || released(&dir, None, None);
  let far_bin = dir.join("far/bin");

  // The machine there holds no testbed yet, so its `bin/` is made too.
  let unmade = machine();

  std::fs::remove_dir_all(&far_bin).unwrap();
  std::fs::create_dir_all(release.join("bin")).unwrap();
  install("#!/bin/sh\necho released\n", &release.join("bin/bmo-testbed"));
  std::fs::write(release.join("bin/built-from"), format!("{LIVE}\n")).unwrap();

  let far = |name: &str| far_bin.join(name).to_string_lossy().into_owned();

  assert_eq!(
    bringing(unmade, true).bring_testbed(&release, LIVE),
    vec![("machine-2".to_owned(), Ok(vec![far("bmo-testbed"), far("built-from")]))]
  );

  for name in ["bmo-testbed", "built-from"] {
    assert_eq!(
      std::fs::read(far_bin.join(name)).unwrap(),
      std::fs::read(release.join("bin").join(name)).unwrap()
    );
  }

  let mode = std::os::unix::fs::PermissionsExt::mode(
    &std::fs::metadata(far_bin.join("bmo-testbed")).unwrap().permissions(),
  );

  assert_eq!(mode & 0o777, 0o755);
  assert_eq!(
    bringing(machine(), true).bring_testbed(&release, FAR),
    vec![(
      "machine-2".to_owned(),
      Err(fill_marks(&LANES.placed.testbed_other, &[("far", &LIVE[..12]), ("live", &FAR[..12])]))
    )]
  );
  assert_eq!(bringing(machine(), false).bring_testbed(&release, LIVE), []);
  assert_eq!(bringing(machine(), true).bring_testbed(&dir.join("no-release"), LIVE), []);

  let refusing = dir.join("refusing-ssh");
  let mut unreached = machine();

  install("#!/bin/sh\necho 'no route to stand' >&2\nexit 255\n", &refusing);
  unreached.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  assert_eq!(
    bringing(unreached, true).bring_testbed(&release, LIVE),
    vec![(
      "machine-2".to_owned(),
      Err(fill_marks(&LANES.placed.testbed_unreached, &[("said", "no route to stand")]))
    )]
  );

  // A machine away leaves the others brought all the same.
  let mut away = machine();

  away.settings.machine = Some("machine-3".to_owned());
  away.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let brought = gates(vec![away, machine()], true).bring_testbed(&release, LIVE);
  let ended: Vec<_> = brought.iter().map(|(label, files)| (label.as_str(), files.is_ok())).collect();

  assert_eq!(ended, [("machine-3", false), ("machine-2", true)]);

  let env = |placement: Option<&str>| -> Env {
    placement
      .map(|value| ("BMO_TESTBED_PLACEMENT".to_owned(), value.to_owned()))
      .into_iter()
      .collect()
  };

  assert!(!brings_testbed(&env(Some(""))));
  assert!(brings_testbed(&env(None)));
  assert!(brings_testbed(&env(Some("http://placement.invalid/place"))));
}

// "Where that does not take while the machine answers ... a `run`, a suite, a change check or a Cargo verb passes
// on down the order and sends `placed-release-failed`"
#[test]
fn a_run_whose_machine_cannot_be_brought_to_the_live_release_passes_on_and_sends_its_event() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let marker = dir.join("ran-here");

  checkout(&repo, "testbed = 0\n");

  let command = vec!["touch".to_owned(), marker.to_string_lossy().into_owned()];
  let env = data_env(&dir);
  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: repo.clone(),
    env: &env,
    turn: None,
    invocation: None,
    begun: None,
    build: None,
  };
  let mut machine = released(&dir, Some(FAR), Some(LIVE));

  machine.hook = writing_hook(&dir);

  // The live release holds no testbed to copy, so the run passes on and nothing is laid there.
  assert_eq!(alone(&machine).place(&ask), None);
  assert!(!dir.join("bench").exists());
  assert!(!marker.exists());

  let (events, payload) = sent(&dir);

  assert_eq!(events, "placed-release-failed\n");
  assert_eq!(payload["detail"]["machine"], "machine-2");
  assert_eq!(payload["detail"]["live"], LIVE);
  assert_eq!(payload["detail"]["far"], FAR);
  assert_eq!(payload["detail"]["command"], json!(command));
}

// "Sent once for each live release ... A run that finds the testbed there at the live release clears this, so a
// failure after it is sent again"
#[test]
fn a_release_failure_is_told_once_for_each_live_release_and_again_once_a_run_found_it_brought() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let built_from = dir.join("far/bin/built-from");
  let command = vec!["true".to_owned()];
  let env = data_env(&dir);
  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: dir.clone(),
    env: &env,
    turn: None,
    invocation: None,
    begun: None,
    build: None,
  };
  let mut machine = released(&dir, Some(FAR), Some(LIVE));
  let events = || std::fs::read_to_string(dir.join("events")).unwrap();

  machine.hook = writing_hook(&dir);

  // The live release holds no testbed to copy, so the testbed there is never brought.
  assert!(!machine.ready_for(&ask));
  assert!(!machine.ready_for(&ask));
  assert_eq!(events(), "placed-release-failed\n", "one live release's failure is told once");

  go_live(&dir, NEWER);
  assert!(!machine.ready_for(&ask));
  assert_eq!(events(), "placed-release-failed\n".repeat(2), "a newer live release's is told again");

  std::fs::write(&built_from, format!("{NEWER}\n")).unwrap();
  assert!(machine.ready_for(&ask));
  std::fs::write(&built_from, format!("{FAR}\n")).unwrap();
  assert!(!machine.ready_for(&ask));
  assert_eq!(
    events(),
    "placed-release-failed\n".repeat(3),
    "a failure after the testbed was brought is told again"
  );
}
