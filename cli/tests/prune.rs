//! The `prune` verb (docs/deploy.md, 「The Cargo build directory」): its spans read in days and hours, a clear
//! taking none, and a span too short to tell refused before anything is read; and the deployments' build trees
//! found through the registry of checkouts, whose target directories go once they outlived their span; and the
//! filesystem holding the build directory trimmed after a prune that is not a dry run where its trim is due; a
//! timed prune run only where one is due; and its ceiling enforced, what a running deployment builds in kept and
//! named in the event a directory left over sends, which goes out as it comes over and again only each due span;
//! and `build-disk-low` for a disk the prune leaves below its floor.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bmo_testbed_cli::cargo::{
  CeilingAsk, Deployments, not_due, prune_in, trim_then_not_due, trim_when_due,
};
use bmo_testbed_cli::words::{PruneArgs, Verb, read};
use bmo_testbed_core::events::Hook;
use bmo_testbed_core::left_state::CARGO_BUILD_LOCK_NAME;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::process::{TIED_VARIABLE, TiedMark};
use bmo_testbed_core::queue::{now_ms, try_flock};
use bmo_testbed_core::release_target::mark_release_target;
use bmo_testbed_deploy::expansion::{build_target, expansion_tree};
use bmo_testbed_deploy::progress::{DeployRun, DeployStart, Outcome, begin_deploy};
use bmo_testbed_suite::ceiling::CeilingSetting;
use bmo_testbed_suite::crates::{CHECKOUT_RECORD_NAME, checkout_target_name};
use bmo_testbed_suite::prune::{
  BUILD_LOW_SENT_MARK_NAME, HOUR_MS, OVER_SENT_MARK_NAME, PLACED_FLOOR_NAME, PRUNE_LOCK_NAME,
  PRUNED_MARK_NAME, TRIM_LOCK_NAME, TRIMMED_MARK_NAME, directory_bytes, mark, marked_at,
};
use serde_json::Value;

use crate::stand::{PATIENCE, install, ran, testbed, until};

fn prune_words(given: &[&str]) -> Result<PruneArgs, clap::Error> {
  let words = ["bmo-testbed", "prune"].iter().chain(given).map(OsString::from);

  read(words).map(|words| match words.verb {
    Verb::Prune(args) => args,
    other => panic!("read as {other:?}"),
  })
}

// A filesystem far roomier than the policy's ceiling and the room it leaves free, which the prune is handed in
// place of the disk the test runs on, so no ceiling here falls with that disk's free space.
fn roomy_disk(_: &Path) -> u64 {
  10_000 * 1_000_000_000
}

fn roomy_size(_: &Path) -> u64 {
  20_000 * 1_000_000_000
}

// The ceiling the policy sets, on a roomy disk, which no directory a test makes reaches.
fn policy_ceiling() -> CeilingAsk<'static> {
  CeilingAsk {
    setting: CeilingSetting::of(&HashMap::new()),
    free: &roomy_disk,
    size: &roomy_size,
    floor: None,
  }
}

// A ceiling of nothing, which every directory a test makes stands over.
fn no_room() -> CeilingAsk<'static> {
  CeilingAsk {
    setting: CeilingSetting {
      bytes: 0,
      named: true,
      deployments: None,
    },
    free: &roomy_disk,
    size: &roomy_size,
    floor: None,
  }
}

fn full_disk(_: &Path) -> u64 {
  0
}

// The policy's ceiling against a disk with nothing free, which leaves the directory a ceiling of nothing.
fn no_room_on_a_full_disk() -> CeilingAsk<'static> {
  CeilingAsk {
    free: &full_disk,
    ..policy_ceiling()
  }
}

fn no_hook() -> Hook {
  Hook {
    command: None,
    time: PATIENCE,
    repository: None,
    root: None,
  }
}

#[test]
fn a_clear_takes_no_span_and_a_prune_reads_its_spans_in_days_and_hours() {
  let spans = prune_words(&["--older-than", "3", "--incremental-older-than", "1.5", "--dry-run"]).unwrap();

  assert_eq!(
    (spans.older_than, spans.incremental_older_than, spans.dry_run),
    (Some(3.0), Some(1.5), true)
  );
  assert!(prune_words(&["--all", "--older-than", "3"]).is_err());
  assert!(prune_words(&["--all", "--incremental-older-than", "3"]).is_err());
  assert!(prune_words(&["stray"]).is_err());
}

#[test]
fn a_span_of_a_day_or_less_and_no_incremental_span_are_refused_before_anything_is_read() {
  let dir = tempfile::tempdir().unwrap();

  for given in [&["--older-than", "1"][..], &["--incremental-older-than", "0"]] {
    let args = prune_words(given).unwrap();

    assert_eq!(
      prune_in(
        &args,
        &dir.path().join("nowhere"),
        &Deployments::default(),
        &[],
        policy_ceiling(),
        &no_hook()
      )
      .code,
      2,
      "{given:?}"
    );
  }

  let gone = prune_in(
    &prune_words(&[]).unwrap(),
    &dir.path().join("nowhere"),
    &Deployments::default(),
    &[],
    policy_ceiling(),
    &no_hook(),
  );

  assert_eq!(gone.code, 0);
  assert!(gone.out[0].contains("nothing to remove"), "{:?}", gone.out);
}

// An environment naming `root` as the account's home, which a deployment's places are read under.
fn home_env(root: &Path) -> HashMap<String, String> {
  HashMap::from([("HOME".to_owned(), root.display().to_string())])
}

fn write(path: &Path, text: &str) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, text).unwrap();
}

// A checkout named `name` under `root` whose declaration deploys to `root/<name>-deployed`, last deployed at
// `at`, its build tree's target directory built.
fn deployed_checkout(root: &Path, name: &str, at: &str) {
  let deploy_root = root.join(format!("{name}-deployed"));

  write(
    &root.join(name).join("testbed.toml"),
    &format!(
      "testbed = 0\nname = \"{name}\"\n\n[deploy]\nroot = \"{}\"\ndata_root = \"{}\"\n",
      deploy_root.display(),
      root.join(format!("{name}-data")).display()
    ),
  );
  write(
    &deploy_root.join("deployed.json"),
    &format!(r#"{{ "commit": "c0ffee", "subject": "a change", "at": "{at}", "backup": "" }}"#),
  );
  write(
    &build_target(&deploy_root.join("deploy"), &root.join(name)).join("release/app"),
    "built",
  );
}

// "The same prune takes the deployments' build trees' target directories that have outlived their span. It finds
// the deploy roots through the machine's registry of checkouts ... a deploy root several checkouts name is read
// once. A registry that does not read is said and passed over"
#[test]
fn the_build_trees_of_the_registry_s_deployments_go_once_their_last_deployment_is_old_enough() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let env = home_env(root);

  deployed_checkout(root, "old", "2020-01-01T00:00:00.000Z");
  deployed_checkout(root, "fresh", &chrono::Utc::now().to_rfc3339());
  write(&root.join("plain/testbed.toml"), "testbed = 0\nname = \"plain\"\n");
  write(
    &root.join("checkouts.toml"),
    "checkouts = [\"old\", \"old\", \"fresh\", \"plain\", \"missing\"]\n",
  );

  let deployments = Deployments::of_registry(&root.join("checkouts.toml"), &env);
  let roots: Vec<_> = deployments.places.iter().map(|places| places.deploy_root.clone()).collect();

  assert_eq!(roots, [root.join("old-deployed"), root.join("fresh-deployed")]);
  assert_eq!(deployments.unread, None);

  let old = build_target(&root.join("old-deployed/deploy"), &root.join("old"));
  let fresh = build_target(&root.join("fresh-deployed/deploy"), &root.join("fresh"));
  let nowhere = root.join("nowhere");
  let dry = prune_in(
    &prune_words(&["--dry-run"]).unwrap(),
    &nowhere,
    &deployments,
    &[],
    policy_ceiling(),
    &no_hook(),
  );

  assert_eq!(dry.code, 0);
  assert!(
    dry
      .out
      .iter()
      .any(|line| line.contains("deploy build trees") && line.contains("(nothing removed)")),
    "{:?}",
    dry.out
  );
  assert!(
    dry.out.iter().any(|line| line.contains("1 target directories (old-deployed)")),
    "{:?}",
    dry.out
  );
  assert!(old.is_dir() && fresh.is_dir());

  let removed =
    prune_in(&prune_words(&[]).unwrap(), &nowhere, &deployments, &[], policy_ceiling(), &no_hook());

  assert_eq!(removed.code, 0);
  assert!(!old.exists(), "{:?}", removed.out);
  assert!(old.parent().unwrap().is_dir());
  assert!(fresh.is_dir());

  write(&root.join("broken.toml"), "checkouts = 3\n");

  let unread = Deployments::of_registry(&root.join("broken.toml"), &env);

  assert!(unread.places.is_empty());
  assert!(unread.unread.unwrap().contains("does not read"));
}

// A command at `at` standing for the trim: it writes the path it is handed into `trimmed` beside it, then says
// `said` and ends with `code`, its words on standard output where it ends 0 and on standard error otherwise.
fn trim_stand_in(at: &Path, said: &str, code: u8) -> Vec<String> {
  let stream = if code == 0 { "" } else { " >&2" };

  install(
    &format!(
      "#!/bin/sh\necho \"$1\" >> '{trimmed}'\necho '{said}'{stream}\nexit {code}\n",
      trimmed = at.with_file_name("trimmed").display(),
    ),
    at,
  );

  vec![at.to_string_lossy().into_owned()]
}

// "The filesystem is trimmed after every prune that removes ... the prune runs the prune policy's trim command
// ... on the build root"; "--dry-run ... trims nothing; --all ... trims after it"
#[test]
fn a_prune_trims_the_filesystem_holding_its_build_root_and_a_dry_run_trims_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("target");
  let trim = trim_stand_in(&dir.path().join("trim"), "1 GiB trimmed", 0);

  write(&root.join("debug/deps/unit-0123456789abcdef.rlib"), "built");

  let dry = prune_in(
    &prune_words(&["--all", "--dry-run"]).unwrap(),
    &root,
    &Deployments::default(),
    &trim,
    policy_ceiling(),
    &no_hook(),
  );

  assert_eq!(dry.code, 0);
  assert!(!dir.path().join("trimmed").exists(), "{:?}", dry.out);

  let cleared = prune_in(
    &prune_words(&["--all"]).unwrap(),
    &root,
    &Deployments::default(),
    &trim,
    policy_ceiling(),
    &no_hook(),
  );
  let shown = root.to_string_lossy();

  assert_eq!(cleared.code, 0);
  assert_eq!(std::fs::read_to_string(dir.path().join("trimmed")).unwrap(), format!("{shown}\n"));
  assert_eq!(
    cleared.out.last().unwrap(),
    &fill_marks(&VERBS.prune.trimmed, &[("path", &shown), ("said", "1 GiB trimmed")])
  );

  // "where the prune policy's trim span ... has passed since the last trim began, or no trim is recorded, and
  // after every --all. Otherwise the prune says on one line when the filesystem was last trimmed."
  let soon = prune_in(
    &prune_words(&[]).unwrap(),
    &root,
    &Deployments::default(),
    &trim,
    policy_ceiling(),
    &no_hook(),
  );

  assert_eq!(soon.code, 0);
  assert_eq!(std::fs::read_to_string(dir.path().join("trimmed")).unwrap(), format!("{shown}\n"));
  assert_eq!(
    soon.out.last().unwrap(),
    &fill_marks(
      &VERBS.prune.trim_waits,
      &[("path", &shown), ("minutes", "0"), ("hours", &PRUNE.trim_hours.to_string())]
    )
  );

  prune_in(
    &prune_words(&["--all"]).unwrap(),
    &root,
    &Deployments::default(),
    &trim,
    policy_ceiling(),
    &no_hook(),
  );

  assert_eq!(
    std::fs::read_to_string(dir.path().join("trimmed")).unwrap(),
    format!("{shown}\n{shown}\n")
  );
}

// "The timer runs prune --when-due ... prunes only where the directory holds more than its ceiling ... or the
// last prune ended at least the prune policy's span ago ... A build root holding no mark is due."
#[test]
fn a_prune_waiting_for_its_due_runs_only_over_its_ceiling_or_once_its_span_has_passed() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("target");
  let when_due = prune_words(&["--when-due"]).unwrap();

  std::fs::create_dir_all(&root).unwrap();

  assert_eq!(not_due(&when_due, &root, policy_ceiling(), now_ms()), None, "no mark of a prune is due");

  prune_in(&when_due, &root, &Deployments::default(), &[], policy_ceiling(), &no_hook());

  let now = now_ms();
  let shown = root.to_string_lossy();
  let waits =
    not_due(&when_due, &root, policy_ceiling(), now).expect("an empty directory just pruned waits");

  assert!(waits.starts_with(&format!("prune: {shown} holds 0.0 GB of its ceiling ")), "{waits}");
  assert_eq!(not_due(&prune_words(&[]).unwrap(), &root, policy_ceiling(), now), None, "run by hand");
  assert_eq!(
    not_due(&when_due, &root, policy_ceiling(), now + PRUNE.due_hours * HOUR_MS),
    None,
    "span passed"
  );

  write(&root.join("debug/deps/unit-0123456789abcdef.rlib"), "built");

  assert_eq!(not_due(&when_due, &root, no_room(), now), None, "over its ceiling");
  assert!(prune_words(&["--when-due", "--all"]).is_err());
}

// "prunes only where the directory holds more than its ceiling", the ceiling leaving free "the floor laid at its
// build root ... and the prune policy's margin"
#[test]
fn a_placement_floor_laid_at_the_build_root_makes_a_prune_due_sooner() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("target");
  let when_due = prune_words(&["--when-due"]).unwrap();
  let sixty_free = |_: &Path| 60 * 1_000_000_000;
  let due = || {
    let ceiling = CeilingAsk {
      free: &sixty_free,
      ..CeilingAsk::of(&HashMap::new(), &root)
    };

    not_due(&when_due, &root, ceiling, now_ms()).is_none()
  };

  write(&root.join("debug/deps/unit-0123456789abcdef.rlib"), "built");
  mark(&root.join(PRUNED_MARK_NAME));

  assert!(!due(), "no floor laid");

  write(&root.join(PLACED_FLOOR_NAME), "50000000000\n");

  assert!(due(), "less than the floor and its margin free");
}

// "Where sudo refuses, or the disk takes no trim, the prune says what was said on a line and sends a
// disk-trim-failed event naming the build root; the prune's outcome does not change."
#[test]
fn a_trim_that_is_refused_is_said_and_sends_disk_trim_failed_and_the_prune_still_succeeds() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("target");
  let refused = "sudo: a password is required";
  let trim = trim_stand_in(&dir.path().join("trim"), refused, 1);
  let hook_script = dir.path().join("hook");

  std::fs::create_dir_all(&root).unwrap();
  install(
    &format!(
      "#!/bin/sh\necho \"$1\" >> '{names}'\ncat >> '{payloads}'\n",
      names = dir.path().join("events").display(),
      payloads = dir.path().join("payloads").display(),
    ),
    &hook_script,
  );

  let hook = Hook {
    command: Some(hook_script.to_string_lossy().into_owned()),
    ..no_hook()
  };
  let pruned = prune_in(
    &prune_words(&["--all"]).unwrap(),
    &root,
    &Deployments::default(),
    &trim,
    policy_ceiling(),
    &hook,
  );
  let shown = root.to_string_lossy();
  let payload: Value =
    serde_json::from_str(&std::fs::read_to_string(dir.path().join("payloads")).unwrap()).unwrap();

  assert_eq!(pruned.code, 0);
  assert_eq!(
    pruned.out.last().unwrap(),
    &fill_marks(&VERBS.prune.trim_failed, &[("path", &shown), ("said", refused)])
  );
  assert_eq!(std::fs::read_to_string(dir.path().join("events")).unwrap(), "disk-trim-failed\n");
  assert_eq!(payload["detail"]["path"], shown.as_ref());
  assert_eq!(payload["detail"]["said"], refused);
}

// A hook at `dir/hook` writing each event's name into `dir/events` and its payload into `dir/payloads`.
fn recording_hook(dir: &Path) -> Hook {
  let script = dir.join("hook");

  install(
    &format!(
      "#!/bin/sh\necho \"$1\" >> '{names}'\ncat >> '{payloads}'\n",
      names = dir.join("events").display(),
      payloads = dir.join("payloads").display(),
    ),
    &script,
  );

  Hook {
    command: Some(script.to_string_lossy().into_owned()),
    ..no_hook()
  }
}

// A unit Cargo names by its hash in the profile directory, with the profile's build lock beside it.
fn built_unit(profile: &Path, name: &str) -> std::path::PathBuf {
  let library = profile.join("deps").join(format!("lib{name}-0123456789abcdef.rlib"));

  write(&library, &"built ".repeat(1000));
  write(&profile.join(".fingerprint").join(format!("{name}-0123456789abcdef")).join("lib"), "0");
  write(&profile.join(CARGO_BUILD_LOCK_NAME), "");
  library
}

// A deployment of the registry of checkouts under `root`, running while it builds in its checkout's directory under
// the build root at `target`: the deployments, that directory, the unit built there, and the run, held while it lives.
fn running_deployment(root: &Path, target: &Path) -> (Deployments, PathBuf, PathBuf, DeployRun) {
  deployed_checkout(root, "app", &chrono::Utc::now().to_rfc3339());
  write(&root.join("checkouts.toml"), "checkouts = [\"app\"]\n");

  let deployments = Deployments::of_registry(&root.join("checkouts.toml"), &home_env(root));
  let building = target.join("checkouts").join(checkout_target_name(&root.join("app")));
  let deploying = built_unit(&building.join("debug"), "app");
  let running = DeployStart {
    unit: None,
    pid: i64::from(std::process::id()),
    commit: None,
    plan: Vec::new(),
    now: 0,
    repository: None,
    record: None,
    rollback: None,
    urgent: None,
  };
  let run = begin_deploy(&deployments.places[0].progress, &running, || 0);

  (deployments, building, deploying, run)
}

// "the directory of the checkout or the build tree of a deployment of the machine's registry that is running" is
// never removed; "A timed prune that leaves the directory over its ceiling sends a cargo-target-over-ceiling
// event ... naming what holds what is left"; "A dry run sends nothing."
#[test]
fn over_its_ceiling_a_prune_keeps_what_a_running_deployment_builds_in_and_names_it_in_the_event() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let target = root.join("target");
  let shared = built_unit(&target.join("debug"), "shared");
  let (deployments, building, deploying, _run) = running_deployment(root, &target);
  let hook = recording_hook(root);
  let dry = prune_in(&prune_words(&["--dry-run"]).unwrap(), &target, &deployments, &[], no_room(), &hook);

  assert_eq!(dry.code, 0);
  assert!(shared.exists() && deploying.exists());
  assert!(!root.join("events").exists());
  assert!(
    dry
      .out
      .iter()
      .any(|line| line.contains("holds no more than") && line.contains("(nothing removed)")),
    "{:?}",
    dry.out
  );
  assert!(dry.out.iter().any(|line| line.contains("1 shared units")), "{:?}", dry.out);

  let pruned = prune_in(&prune_words(&[]).unwrap(), &target, &deployments, &[], no_room(), &hook);
  let payload: Value =
    serde_json::from_str(&std::fs::read_to_string(root.join("payloads")).unwrap()).unwrap();

  assert_eq!(pruned.code, 0);
  assert!(!shared.exists() && deploying.exists(), "{:?}", pruned.out);
  assert!(building.join("debug").join(CARGO_BUILD_LOCK_NAME).exists());
  assert_eq!(std::fs::read_to_string(root.join("events")).unwrap(), "cargo-target-over-ceiling\n");
  assert_eq!(payload["detail"]["ceiling_bytes"], 0);
  assert_eq!(payload["detail"]["holders"][0]["path"], building.to_string_lossy().as_ref());
  assert_eq!(payload["detail"]["holders"][0]["by"], "deployment");
  assert!(payload["detail"]["holders"][0]["bytes"].as_u64().unwrap() > 0);
}

// "It goes out once each time the directory comes to stand over, and again each due span it stays over ... A prune
// that leaves the directory within its ceiling ... take[s] the mark away, so the next time the directory stands over
// the event goes out at once."
#[test]
fn the_over_ceiling_event_goes_out_as_the_directory_comes_over_and_again_only_each_due_span() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let target = root.join("target");
  let (deployments, ..) = running_deployment(root, &target);
  let hook = recording_hook(root);
  let prune = |ceiling| prune_in(&prune_words(&[]).unwrap(), &target, &deployments, &[], ceiling, &hook);
  let sent = || std::fs::read_to_string(root.join("events")).unwrap_or_default().lines().count();
  let marked = target.join(OVER_SENT_MARK_NAME);

  prune(no_room());
  prune(no_room());

  assert_eq!(sent(), 1, "a second prune within the span sends nothing");

  let span_ago = SystemTime::now() - Duration::from_millis((PRUNE.due_hours * HOUR_MS) as u64);

  std::fs::File::options()
    .write(true)
    .open(&marked)
    .unwrap()
    .set_modified(span_ago)
    .unwrap();
  prune(no_room());

  assert_eq!(sent(), 2, "its span passed");

  prune(policy_ceiling());

  assert!(!marked.exists(), "within its ceiling");

  prune(no_room());

  assert_eq!(sent(), 3, "over again");
}

// A checkout at `checkout` the Cargo verb has built in under the build root at `target`, as its record there names
// it, its own `target/` holding the binary given.
fn recorded_checkout(target: &Path, checkout: &Path, binary: &str) -> std::path::PathBuf {
  let built = checkout.join("target/release").join(binary);

  write(&built, "built");
  write(
    &target.join("checkouts").join(checkout_target_name(checkout)).join(CHECKOUT_RECORD_NAME),
    &checkout.to_string_lossy(),
  );
  built
}

// "The build tree's target directory carries the release build's mark ... so only the mark keeps that window: from
// the start of the build until the binaries are placed, and past it until the span above, no rule of the prune
// takes the target directory"; "nor a deployment's build tree's target/, which carries the release build's mark":
// a deployment between its release build's end and its binaries' placement, its declared steps running and no
// Cargo process in the build tree, keeps the binary it is about to place through a prune over its ceiling, while
// an unmarked checkout's own target/ beside it goes as the stray it is.
#[test]
fn over_its_ceiling_a_prune_keeps_the_release_build_a_running_deployment_has_yet_to_place() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let target = root.join("target");
  let env = home_env(root);

  deployed_checkout(root, "app", &chrono::Utc::now().to_rfc3339());
  write(&root.join("checkouts.toml"), "checkouts = [\"app\"]\n");

  let deployments = Deployments::of_registry(&root.join("checkouts.toml"), &env);
  let build_tree = expansion_tree(&root.join("app-deployed/deploy"), &root.join("app"));
  let release_build = recorded_checkout(&target, &build_tree, "app");
  let stray = recorded_checkout(&target, &root.join("hand"), "hand");
  let shared = built_unit(&target.join("debug"), "shared");
  let running = DeployStart {
    unit: None,
    pid: i64::from(std::process::id()),
    commit: None,
    plan: Vec::new(),
    now: 0,
    repository: None,
    record: None,
    rollback: None,
    urgent: None,
  };

  mark_release_target(&build_tree.join("target")).unwrap();

  let run = begin_deploy(&deployments.places[0].progress, &running, || 0);
  let pruned = prune_in(&prune_words(&[]).unwrap(), &target, &deployments, &[], no_room(), &no_hook());

  assert_eq!(pruned.code, 0);
  assert!(!shared.exists() && !stray.exists(), "{:?}", pruned.out);
  assert_eq!(std::fs::read_to_string(&release_build).unwrap(), "built", "{:?}", pruned.out);

  // Once the deployment has ended the mark still keeps it, the build tree's own span the one that takes it.
  run.end(Outcome::Live, None);

  let after = prune_in(&prune_words(&[]).unwrap(), &target, &deployments, &[], no_room(), &no_hook());

  assert_eq!(after.code, 0);
  assert!(release_build.exists(), "{:?}", after.out);
}

#[test]
fn a_timed_prune_that_is_not_due_still_takes_superseded_sessions_unless_it_only_says_or_clears() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let krate = root.join("debug/incremental/own-1");
  let now = now_ms();

  std::fs::create_dir_all(root.join("debug/.fingerprint")).unwrap();
  write(&krate.join("s-1-r-svh/dep-graph.bin"), "old");
  write(&krate.join("s-2-r-svh/dep-graph.bin"), "new");
  mark(&root.join(PRUNED_MARK_NAME));

  let run = |given: &[&str]| {
    let args = prune_words(given).unwrap();

    trim_then_not_due(&args, &root, &Deployments::default(), policy_ceiling(), now)
  };

  run(&["--all"]);

  let (said, waits) = run(&["--when-due", "--dry-run"]);

  assert_eq!((said.len(), waits.is_some()), (1, true));
  assert!(krate.join("s-1-r-svh").exists());

  let (said, waits) = run(&["--when-due"]);

  // What went, then what the removal left and how long it held a build lock.
  assert_eq!((said.len(), waits.is_some()), (3, true));
  assert!(!krate.join("s-1-r-svh").exists() && krate.join("s-2-r-svh").exists());
}

// Lets the stand-in trim end as it is dropped, so a failed assertion leaves no thread waiting on it.
struct Release(PathBuf);

impl Drop for Release {
  fn drop(&mut self) {
    std::fs::write(&self.0, "").unwrap();
  }
}

// A trim that records its call into `calls` under `dir`, then ends once `release` stands there.
fn long_trim(dir: &Path) -> Vec<String> {
  let at = dir.join("long-trim");

  install(
    &format!(
      "#!/bin/sh\necho \"$1\" >> '{calls}'\nfor _ in $(seq 4800); do\n  [ -e '{release}' ] && break\n  sleep 0.05\ndone\necho done\n",
      calls = dir.join("calls").display(),
      release = dir.join("release").display(),
    ),
    &at,
  );

  vec![at.to_string_lossy().into_owned()]
}

// The last trim's mark set back past its span, so only the lock keeps a second trim from starting.
fn age_trim_mark(root: &Path) -> Option<i64> {
  let marked = root.join(TRIMMED_MARK_NAME);
  let past = Duration::from_millis((2 * PRUNE.trim_hours * HOUR_MS) as u64);

  std::fs::File::create(&marked).unwrap().set_modified(SystemTime::now() - past).unwrap();
  marked_at(&marked)
}

#[test]
fn while_a_long_trim_runs_timed_prunes_go_on_and_no_second_trim_starts() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("target");
  let trim = long_trim(dir.path());
  let calls = || std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default().lines().count();
  let prune = |given: &[&str], ceiling| {
    prune_in(&prune_words(given).unwrap(), &root, &Deployments::default(), &trim, ceiling, &no_hook())
  };
  let timed_prune_removes_a_unit = |name: &str| {
    let unit = built_unit(&root.join("debug"), name);

    assert_eq!(prune(&["--when-due"], no_room()).code, 0);
    assert!(!unit.exists(), "{}", unit.display());
  };
  let running = fill_marks(&VERBS.prune.trim_running, &[("path", &root.to_string_lossy())]);

  std::fs::create_dir_all(&root).unwrap();

  std::thread::scope(|scope| {
    let release = Release(dir.path().join("release"));
    let first = scope.spawn(|| prune(&[], policy_ceiling()));

    until("the trim to start", || calls() == 1, PATIENCE);

    let marked = age_trim_mark(&root);

    timed_prune_removes_a_unit("first");
    timed_prune_removes_a_unit("second");

    let second =
      trim_when_due(&prune_words(&[]).unwrap(), &root, &trim, &no_hook()).expect("a line on the trim");

    assert_eq!(second, running);
    assert_eq!(marked_at(&root.join(TRIMMED_MARK_NAME)), marked);
    assert_eq!(prune(&["--all"], policy_ceiling()).out.last(), Some(&running));
    assert_eq!(calls(), 1);

    drop(release);

    let first = first.join().unwrap();

    assert_eq!(first.code, 0);
    assert_eq!(
      first.out.last().unwrap(),
      &fill_marks(&VERBS.prune.trimmed, &[("path", &root.to_string_lossy()), ("said", "done")])
    );
  });

  age_trim_mark(&root);
  timed_prune_removes_a_unit("third");

  assert_eq!(calls(), 1, "a timed prune trims nothing even where a trim is due");
}

// The binary as its units start it, its home, build root and data root under `dir`, `sudo` found in `dir/bin`
// standing for the real one, and a placed machine named whose `ssh` records its calls and answers none.
fn timed(dir: &Path, args: &[&str]) -> std::process::Command {
  let ssh = dir.join("ssh");

  install(
    &format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 255\n", dir.join("asked").display()),
    &ssh,
  );
  write(
    &dir.join("env/placement.toml"),
    &format!("destination = \"stand\"\nssh = [\"{}\"]\n", ssh.display()),
  );

  let mut command = testbed(dir, dir, args);

  command
    .env("HOME", dir)
    .env("BMO_CARGO_TARGET_DIR", dir.join("target"))
    .env("PATH", format!("{}:/usr/bin:/bin", dir.join("bin").display()));
  command
}

// A `sudo` in `dir/bin` recording its call into `calls`, then ending once `release` stands or `dir` is gone.
fn long_sudo(dir: &Path) {
  std::fs::create_dir_all(dir.join("bin")).unwrap();
  install(
    &format!(
      "#!/bin/sh\necho \"$*\" >> '{dir}/calls'\nfor _ in $(seq 4800); do\n  [ -e '{dir}/release' ] && break\n  [ -d '{dir}' ] || break\n  sleep 0.05\ndone\n",
      dir = dir.display(),
    ),
    &dir.join("bin/sudo"),
  );
}

#[test]
fn the_timed_prune_runs_no_trim_and_reaches_no_placed_machine_which_their_own_words_do() {
  let dir = tempfile::tempdir().unwrap();
  let dir = dir.path();

  long_sudo(dir);
  write(&dir.join("release"), "");
  std::fs::create_dir_all(dir.join("target")).unwrap();

  let pruned = ran(&mut timed(dir, &["prune", "--when-due"]));

  assert_eq!(pruned.code, 0, "{}\n{}", pruned.out, pruned.err);
  assert!(!dir.join("calls").exists() && !dir.join("asked").exists(), "{}", pruned.out);

  let watched = ran(&mut timed(dir, &["prune", "--placed"]));

  assert_eq!(watched.code, 0, "{}\n{}", watched.out, watched.err);
  assert!(dir.join("asked").exists(), "{}", watched.out);
  assert!(!dir.join("calls").exists(), "{}", watched.out);

  write(&dir.join("env/placement.toml"), "destination = [");

  let mut unread = testbed(dir, dir, &["prune", "--placed"]);

  unread.env("HOME", dir).env("BMO_CARGO_TARGET_DIR", dir.join("target"));
  assert_eq!(ran(&mut unread).code, 2);
  assert!(prune_words(&["--trim", "--dry-run"]).is_err());
  assert!(prune_words(&["--placed", "--trim"]).is_err());
}

// "`prune --placed` sweeps the runners' records where the settings name the runners, and not otherwise"
#[test]
fn a_placed_prune_drops_a_day_old_push_record_where_runners_are_named() {
  let dir = tempfile::tempdir().unwrap();
  let dir = dir.path();
  let record = dir.join("testbed/runners-pushed/one_open-abc-1.json");
  let old = r#"{"repository":"https://github.com/one/open.git","commit":"abc","at_ms":0}"#;

  write(&record, old);

  let watched = ran(&mut timed(dir, &["prune", "--placed"]));

  assert_eq!(watched.code, 0, "{}\n{}", watched.out, watched.err);
  assert!(record.exists());

  let mut with_runners = timed(dir, &["prune", "--placed"]);
  let settings = std::fs::read_to_string(dir.join("env/placement.toml")).unwrap();

  write(&dir.join("env/placement.toml"), &format!("{settings}[runners]\n"));

  let swept = ran(&mut with_runners);

  assert_eq!(swept.code, 0, "{}\n{}", swept.out, swept.err);
  assert!(!record.exists(), "{}\n{}", swept.out, swept.err);
}

#[test]
fn a_trim_outliving_its_killed_prune_keeps_a_second_one_from_starting() {
  let dir = tempfile::tempdir().unwrap();
  let dir = dir.path();
  let root = dir.join("target");
  let calls = || std::fs::read_to_string(dir.join("calls")).unwrap_or_default().lines().count();

  long_sudo(dir);
  std::fs::create_dir_all(&root).unwrap();

  let release = Release(dir.join("release"));
  let mut first = timed(dir, &["prune", "--trim"])
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .unwrap();

  until("the trim to start", || calls() == 1, PATIENCE);
  first.kill().unwrap();
  first.wait().unwrap();

  let marked = age_trim_mark(&root);
  let second = ran(&mut timed(dir, &["prune", "--trim"]));

  assert_eq!(second.code, 0, "{}\n{}", second.out, second.err);
  assert_eq!(
    second.out.trim(),
    fill_marks(&VERBS.prune.trim_running, &[("path", &root.to_string_lossy())])
  );
  assert_eq!(calls(), 1);
  assert_eq!(marked_at(&root.join(TRIMMED_MARK_NAME)), marked);

  drop(release);
  until("the trim to end", || try_flock(&root.join(TRIM_LOCK_NAME)).is_some(), PATIENCE);
}

// The `build-disk-low` payloads the recording hook under `dir` was handed, in order.
fn low_told(dir: &Path) -> Vec<Value> {
  let payloads = std::fs::read_to_string(dir.join("payloads")).unwrap_or_default();

  serde_json::Deserializer::from_str(&payloads)
    .into_iter::<Value>()
    .map(Result::unwrap)
    .filter(|payload| payload["event"] == "build-disk-low")
    .collect()
}

#[test]
fn a_prune_leaving_its_disk_below_the_floor_tells_it_once_until_the_disk_recovers_by_the_margin() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("target");
  let hook = recording_hook(dir.path());
  let free = Cell::new(0);
  let read = |_: &Path| free.get() * 1_000_000_000;
  let ceiling = || CeilingAsk {
    free: &read,
    ..policy_ceiling()
  };
  let prune = |given: &[&str], free_gigabytes: u64| {
    free.set(free_gigabytes);
    prune_in(&prune_words(given).unwrap(), &root, &Deployments::default(), &[], ceiling(), &hook);
    low_told(dir.path()).len()
  };

  std::fs::create_dir_all(&root).unwrap();

  assert_eq!(prune(&["--dry-run"], 40), 0);
  assert_eq!(prune(&["--all"], 40), 0);
  assert_eq!(prune(&[], 50), 0, "at the floor");
  assert_eq!(prune(&[], 40), 1);
  assert_eq!(prune(&[], 40), 1, "told again within the span");
  assert_eq!(prune(&[], 55), 1);
  assert_eq!(prune(&[], 40), 1, "a little above its floor is no recovery");
  assert_eq!(prune(&[], 80), 1);
  assert_eq!(prune(&[], 40), 2, "below again after recovering");

  // A timed run with nothing due forgets a recovered disk as well.
  free.set(80);

  let (_, waits) = trim_then_not_due(
    &prune_words(&["--when-due"]).unwrap(),
    &root,
    &Deployments::default(),
    ceiling(),
    now_ms(),
  );

  assert!(waits.is_some());
  assert_eq!(prune(&[], 40), 3);

  let told = low_told(dir.path());

  assert_eq!(told[0]["detail"]["path"], root.to_string_lossy().as_ref());
  assert_eq!(told[0]["detail"]["free_bytes"], 40_000_000_000_u64);
  assert_eq!(told[0]["detail"]["floor_bytes"], 50_000_000_000_u64);
  assert!(
    told[0]["summary"].as_str().unwrap().ends_with(&VERBS.prune.disk_low_outside),
    "{told:?}"
  );

  // A floor laid at the build root stands in the room's place.
  let laid = CeilingAsk {
    floor: Some(100_000_000_000),
    ..ceiling()
  };

  std::fs::remove_file(root.join(BUILD_LOW_SENT_MARK_NAME)).unwrap();
  free.set(90);
  prune_in(&prune_words(&[]).unwrap(), &root, &Deployments::default(), &[], laid, &hook);

  assert_eq!(low_told(dir.path())[3]["detail"]["floor_bytes"], 100_000_000_000_u64);
}

#[test]
fn a_disk_left_low_by_what_the_prune_may_not_take_names_what_holds_it() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().canonicalize().unwrap();
  let target = root.join("target");
  let hook = recording_hook(&root);
  let (deployments, directory, unit, _run) = running_deployment(&root, &target);

  prune_in(&prune_words(&[]).unwrap(), &target, &deployments, &[], no_room_on_a_full_disk(), &hook);

  let told = low_told(&root);

  assert!(unit.exists());
  assert_eq!(told.len(), 1);
  assert_eq!(told[0]["detail"]["holders"][0]["path"], directory.to_string_lossy().as_ref());
  assert!(
    told[0]["summary"].as_str().unwrap().contains(directory.to_string_lossy().as_ref()),
    "{told:?}"
  );
}

#[test]
fn a_timed_prune_ends_what_a_gone_placed_left_and_a_dry_run_leaves_it() {
  let dir = tempfile::tempdir().unwrap();
  let dir = dir.path();

  std::fs::create_dir_all(dir.join("target")).unwrap();

  let mut placed = std::process::Command::new("sleep").arg("600").spawn().unwrap();
  let gone = TiedMark::of(i64::from(placed.id()), dir).unwrap().words();

  placed.kill().unwrap();
  placed.wait().unwrap();

  let mut left = std::process::Command::new("sleep").arg("600").env(TIED_VARIABLE, gone).spawn().unwrap();
  let dry = ran(&mut timed(dir, &["prune", "--when-due", "--dry-run"]));
  let after_dry = left.try_wait().unwrap();
  // A prune just ended leaves this one not due, which the sweep does not wait for.
  mark(&dir.join("target").join(PRUNED_MARK_NAME));

  let pruned = ran(&mut timed(dir, &["prune", "--when-due"]));
  let after = left.try_wait().unwrap();
  let _ = left.kill();
  let _ = left.wait();

  assert_eq!((dry.code, pruned.code), (0, 0), "{}\n{}", dry.err, pruned.err);
  assert!(after_dry.is_none(), "a dry run ends nothing");
  assert!(pruned.out.contains(" GB of its ceiling "), "not due: {}", pruned.out);
  assert!(after.is_some(), "what the gone run left was ended: {}", pruned.err);
}

#[test]
fn a_prune_emptied_below_its_ceiling_waits_while_the_directory_grows_a_little() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("target");
  let when_due = prune_words(&["--when-due"]).unwrap();
  let built = "built".repeat(20_000);
  let unit = |index: u32| root.join(format!("debug/deps/libunit-{index:016x}.rlib"));

  // What makes a folder a profile directory, whose units the enforcement takes.
  std::fs::create_dir_all(root.join("debug/.fingerprint")).unwrap();

  for index in 0..20 {
    write(&unit(index), &built);
  }

  let ceiling = directory_bytes(&root) - 1;
  let ask = || CeilingAsk {
    setting: CeilingSetting {
      bytes: ceiling,
      named: true,
      deployments: None,
    },
    free: &roomy_disk,
    size: &roomy_size,
    floor: None,
  };

  prune_in(&when_due, &root, &Deployments::default(), &[], ask(), &no_hook());

  assert!(directory_bytes(&root) < ceiling / 100 * 90);

  write(&unit(20), &built);

  assert!(not_due(&when_due, &root, ask(), now_ms()).is_some());
}

#[test]
fn a_prune_finding_another_under_way_removes_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = dir.path();
  let built = dir.join("target/debug/deps/libunit-0123456789abcdef.rlib");

  write(&built, "built");

  let _under_way = try_flock(&dir.join("target").join(PRUNE_LOCK_NAME)).unwrap();
  let line = fill_marks(&VERBS.prune.prune_running, &[("path", &dir.join("target").to_string_lossy())]);

  for (given, code) in [(&["prune", "--all"][..], 75), (&["prune", "--when-due"][..], 0)] {
    let run = ran(&mut timed(dir, given));

    assert_eq!((run.code, run.out.trim()), (code, line.as_str()), "{}", run.err);
    assert!(built.exists());
  }
}
