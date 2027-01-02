// A build directory shaped as Cargo leaves it, dated by hand: units old and recent, chained through the
// fingerprint values their fingerprints name, some held by a checkout's target directory, beside incremental
// state, loose files and the target directories of checkouts live and gone (docs/deploy.md, 「The Cargo build
// directory」).

use std::collections::HashSet;
use std::fs::{DirEntry, File, FileTimes, Metadata};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bmo_testbed_core::left_state::CARGO_BUILD_LOCK_NAME;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::queue::try_flock;
use bmo_testbed_core::release_target::mark_release_target;
use bmo_testbed_suite::ceiling::Keepers;
use bmo_testbed_suite::crates::{
  CHECKOUT_RECORD_NAME, CLOSE_MARK_NAME, DEPLOYMENT_MARK_NAME, checkout_target_name,
};
use bmo_testbed_suite::incremental::{IncrementalTrim, Trimmed, deployment_idle_limit, idle_limit};
use bmo_testbed_suite::prune::{
  DAY_MS, HOUR_MS, PROJECTS_DIR_NAME, PRUNE_LOCK_NAME, PrunePlan, UnitFingerprint, plan_clear,
  read_fingerprint,
};
use bmo_testbed_suite::superseded::BUILT_UNITS_NAME;
use bmo_testbed_suite::taking::{self, Reading, TAKEN_DIR_NAME, TakeAsk, Taker};

use crate::stand::{git, now};

fn entries_of(dir: &Path) -> Vec<DirEntry> {
  std::fs::read_dir(dir).map(|read| read.flatten().collect()).unwrap_or_default()
}

fn is_dir(entry: &DirEntry) -> bool {
  entry.file_type().is_ok_and(|kind| kind.is_dir())
}

fn name_of(entry: &DirEntry) -> String {
  entry.file_name().to_string_lossy().into_owned()
}

fn modified_ms(held: &Metadata) -> i64 {
  held.mtime() * 1000 + held.mtime_nsec() / 1_000_000
}

fn accessed_ms(held: &Metadata) -> i64 {
  held.atime() * 1000 + held.atime_nsec() / 1_000_000
}

fn time_of(at: i64) -> SystemTime {
  UNIX_EPOCH + Duration::from_millis(at as u64)
}

// The file or directory at `path` read at `accessed` and changed at `modified`.
fn date_as(path: &Path, accessed: i64, modified: i64) {
  let times = FileTimes::new().set_accessed(time_of(accessed)).set_modified(time_of(modified));

  File::open(path).unwrap().set_times(times).unwrap();
}

// The prune over the build directory at `root` with the policy's spans and no deployment running, as the verb runs
// it unless told others.
// The plan carried out with nothing but the build locks keeping anything: what went.
fn apply(root: &Path, plan: &PrunePlan) -> PrunePlan {
  let keepers = Keepers::default;

  plan.apply(&mut Taker::new(TakeAsk {
    root,
    keepers: &keepers,
    delete: &taking::delete,
    remove: true,
  }))
}

fn plan_prune(root: &Path, now: i64) -> PrunePlan {
  plan_prune_deploying(root, now, &[])
}

// The same while deployments build in the checkouts `deploying`.
fn plan_prune_deploying(root: &Path, now: i64, deploying: &[PathBuf]) -> PrunePlan {
  bmo_testbed_suite::prune::plan_prune(
    root,
    PRUNE.older_than_days * DAY_MS,
    now,
    PRUNE.incremental_hours * HOUR_MS,
    deploying,
    Reading::ToTake,
  )
}

// The file or directory at `path` dated `at`, read and changed alike.
fn date(path: &Path, at: i64) {
  date_as(path, at, at);
}

// Every directory at and under `path` dated `at`, since making a file in one changes it.
fn date_dirs(path: &Path, at: i64) {
  for entry in entries_of(path) {
    if is_dir(&entry) {
      date_dirs(&entry.path(), at);
    }
  }

  date(path, at);
}

fn write(path: &Path, text: &str, at: i64) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, text).unwrap();
  date(path, at);
}

// A fingerprint value past what a double holds exactly, one per unit.
fn value_of(index: u64) -> u64 {
  18_000_000_000_000_000_000 + index
}

fn hex_of(value: u64) -> String {
  value.to_le_bytes().iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Unit {
  name: String,
  hash: String,
  value: u64,
}

// A library unit in the profile: its fingerprint directory, naming the units it was built from, and its
// library, all dated `at`.
fn unit(profile: &Path, index: u64, name: &str, at: i64, built_from: &[&Unit]) -> Unit {
  let hash = format!("{index:016x}");
  let fingerprint = profile.join(".fingerprint").join(format!("{name}-{hash}"));
  let deps: Vec<String> = built_from
    .iter()
    .map(|one| format!("[1,\"{}\",false,{}]", one.name, one.value))
    .collect();

  write(&fingerprint.join(format!("lib-{name}")), &hex_of(value_of(index)), at);
  write(
    &fingerprint.join(format!("lib-{name}.json")),
    &format!("{{\"rustc\":1,\"deps\":[{}]}}", deps.join(",")),
    at,
  );
  date(&fingerprint, at);
  write(&profile.join("deps").join(format!("lib{name}-{hash}.rlib")), name, at);

  Unit {
    name: name.to_owned(),
    hash,
    value: value_of(index),
  }
}

fn library(profile: &Path, made: &Unit) -> PathBuf {
  profile.join("deps").join(format!("lib{}-{}.rlib", made.name, made.hash))
}

// A checkout's target directory holding a hard link to a unit's library, with the checkout's path recorded
// where one is given.
fn checkout_dir(
  root: &Path,
  name: &str,
  profile: &Path,
  holds: &Unit,
  recorded: Option<&Path>,
  at: i64,
) -> PathBuf {
  let dir = root.join("checkouts").join(name);
  let link = dir.join("debug").join(format!("lib{}.rlib", holds.name));

  std::fs::create_dir_all(dir.join("debug")).unwrap();
  std::fs::hard_link(library(profile, holds), &link).unwrap();
  date(&link, at);

  if let Some(recorded) = recorded {
    write(&dir.join(CHECKOUT_RECORD_NAME), &recorded.to_string_lossy(), at);
  }

  date_dirs(&dir, at);
  dir
}

fn sorted(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
  paths.sort();
  paths
}

fn names_in(dir: &Path) -> Vec<String> {
  let mut names: Vec<String> = entries_of(dir).iter().map(name_of).collect();

  names.sort();
  names
}

#[test]
fn a_prune_removes_what_nobody_read_within_the_span_and_keeps_what_a_live_checkout_or_a_recent_build_stands_on()
 {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let recent = now - HOUR_MS;
  let root = scratch.path().join("one");
  let profile = root.join("debug");
  let live = scratch.path().join("live-checkout");

  std::fs::create_dir_all(&live).unwrap();

  // Old and alone; old under an old one; old under a recent one; old under what a live checkout holds; old and
  // held only by a gone checkout.
  let alone = unit(&profile, 1, "alone", old, &[]);
  let under_old = unit(&profile, 2, "under_old", old, &[]);
  let old_top = unit(&profile, 3, "old_top", old, &[&under_old]);
  let under_recent = unit(&profile, 4, "under_recent", old, &[]);
  let recent_top = unit(&profile, 5, "recent_top", recent, &[&under_recent]);
  let under_live = unit(&profile, 6, "under_live", old, &[]);
  let live_top = unit(&profile, 7, "live_top", old, &[&under_live]);
  let gone_top = unit(&profile, 8, "gone_top", old, &[]);
  let script = profile.join("build").join(format!("script-{}", alone.hash));

  write(&script.join("out").join("generated.rs"), "", old);
  date_dirs(&script, old);
  write(&profile.join("incremental/alone-0abc/s-old/dep-graph.bin"), "", old);
  date_dirs(&profile.join("incremental/alone-0abc"), old);
  write(&profile.join("incremental/recent_top-0def/s-new/dep-graph.bin"), "", recent);

  // Judged by modification time alone, in hours: a session made an hour past the policy's span and read since
  // goes, the one beside it made an hour ago stays.
  let past_span = now - (PRUNE.incremental_hours + 1) * HOUR_MS;

  write(&profile.join("incremental/mixed-0fed/s-old/dep-graph.bin"), "", past_span);
  date_as(&profile.join("incremental/mixed-0fed/s-old/dep-graph.bin"), recent, past_span);
  date_dirs(&profile.join("incremental/mixed-0fed/s-old"), past_span);
  write(&profile.join("incremental/mixed-0fed/s-new/dep-graph.bin"), "", recent);
  write(&profile.join("old-bin"), "", old);
  write(&profile.join("new-bin"), "", recent);
  write(&profile.join(CARGO_BUILD_LOCK_NAME), "", old);

  let gone_checkout = scratch.path().join("gone-checkout");
  let live_dir = checkout_dir(&root, &checkout_target_name(&live), &profile, &live_top, Some(&live), old);
  let gone_dir = checkout_dir(
    &root,
    &checkout_target_name(&gone_checkout),
    &profile,
    &gone_top,
    Some(&gone_checkout),
    old,
  );
  let idle_dir = checkout_dir(&root, "idle-0123456789ab", &profile, &alone, None, old);
  let busy_dir = checkout_dir(&root, "busy-0123456789ab", &profile, &under_recent, None, recent);
  let plan = plan_prune(&root, now);
  let mut gone: Vec<&str> = plan.units.iter().map(|one| one.hash.as_str()).collect();
  let mut expected: Vec<&str> =
    [&alone, &under_old, &old_top, &gone_top].iter().map(|one| one.hash.as_str()).collect();

  gone.sort_unstable();
  expected.sort_unstable();

  assert_eq!(gone, expected);
  assert_eq!(
    plan.units.iter().find(|one| one.hash == alone.hash).unwrap().paths,
    vec![
      profile.join(".fingerprint").join(format!("alone-{}", alone.hash)),
      script.clone(),
      library(&profile, &alone),
    ]
  );
  assert_eq!(
    sorted(plan.incremental.clone()),
    vec![profile.join("incremental/alone-0abc"), profile.join("incremental/mixed-0fed/s-old")]
  );
  assert_eq!(plan.loose, vec![profile.join("old-bin")]);
  assert_eq!(sorted(plan.checkouts.clone()), sorted(vec![gone_dir.clone(), idle_dir.clone()]));
  assert!(plan.bytes > 0);

  apply(&root, &plan);

  for kept in [&recent_top, &under_recent, &live_top, &under_live] {
    assert!(library(&profile, kept).exists(), "{}", kept.name);
  }

  assert!(!library(&profile, &alone).exists());
  assert!(!script.exists());
  assert!(profile.join("incremental/recent_top-0def").exists());
  assert!(profile.join("incremental/mixed-0fed/s-new").exists());
  assert!(profile.join("new-bin").exists());
  assert!(profile.join(CARGO_BUILD_LOCK_NAME).exists());
  assert!(live_dir.exists() && busy_dir.exists());
  assert!(!gone_dir.exists() && !idle_dir.exists());
}

#[test]
fn a_clear_removes_everything_but_the_profile_directories_locks_and_the_compile_cache_s_gate() {
  let scratch = tempfile::tempdir().unwrap();
  let recent = now() - HOUR_MS;
  let root = scratch.path().join("clear");
  let profile = root.join("debug");
  let live = scratch.path().join("clear-live");

  std::fs::create_dir_all(&live).unwrap();

  let recent_top = unit(&profile, 11, "recent_top", recent, &[]);

  write(&profile.join(CARGO_BUILD_LOCK_NAME), "", recent);
  write(&profile.join(".cargo-lock"), "", recent);
  std::fs::create_dir_all(profile.join(".cargo-build-lock.queue")).unwrap();
  write(&profile.join("service-core"), "", recent);
  write(&root.join(".rustc_info.json"), "{}", recent);
  write(&root.join("compile-cache/sccache"), "", recent);
  write(&root.join(PRUNE_LOCK_NAME), "", recent);
  checkout_dir(&root, &checkout_target_name(&live), &profile, &recent_top, Some(&live), recent);

  let plan = plan_clear(&root);

  apply(&root, &plan);

  assert!(plan.bytes > 0);
  assert_eq!(
    names_in(&root),
    [PRUNE_LOCK_NAME, TAKEN_DIR_NAME, "checkouts", "compile-cache", "debug"]
  );
  assert!(names_in(&root.join(TAKEN_DIR_NAME)).is_empty());
  assert_eq!(names_in(&root.join("compile-cache")), ["sccache"]);
  assert!(names_in(&root.join("checkouts")).is_empty());
  assert_eq!(names_in(&profile), [CARGO_BUILD_LOCK_NAME, ".cargo-build-lock.queue", ".cargo-lock"]);
}

#[test]
fn a_live_checkouts_own_target_is_a_stray_the_prune_takes_away_whole() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let recent = now - HOUR_MS;
  let root = scratch.path().join("hand");
  let checkout = scratch.path().join("hand-checkout");
  let own_target = checkout.join("target");
  let profile = own_target.join("debug");

  std::fs::create_dir_all(root.join("debug").join(".fingerprint")).unwrap();
  std::fs::create_dir_all(&checkout).unwrap();
  write(
    &root.join("checkouts").join(checkout_target_name(&checkout)).join(CHECKOUT_RECORD_NAME),
    &checkout.to_string_lossy(),
    recent,
  );
  // Whatever a build typed outside the Cargo verb left in the checkout's own target/, old or recent: every
  // build belongs to the shared directory, so the whole target/ goes.
  unit(&profile, 12, "hand_old", old, &[]);
  write(&profile.join("service-core"), "", old);
  write(&profile.join("build/script-0000000000000000/output"), "", recent);

  let plan = plan_prune(&root, now);

  assert_eq!(plan.stray_targets, vec![own_target.clone()]);
  assert!(plan.bytes > 0);

  apply(&root, &plan);

  assert!(!own_target.exists());
  assert!(checkout.exists());
}

// "nor a deployment's build tree's target/, which carries the release build's mark"; "each asked again just before
// it is removed": a build tree's target/ marked as its release build's own is no stray, and one the plan found
// before a deployment marked it is passed over when the plan is carried out.
#[test]
fn a_target_marked_as_a_deployment_s_release_build_is_no_stray_even_when_marked_after_the_plan() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let root = scratch.path().join("shared");
  let build_tree = scratch.path().join("deploy-expand");
  let own_target = build_tree.join("target");
  let binary = own_target.join("release").join("app");

  std::fs::create_dir_all(root.join("debug").join(".fingerprint")).unwrap();
  std::fs::create_dir_all(&build_tree).unwrap();
  write(
    &root
      .join("checkouts")
      .join(checkout_target_name(&build_tree))
      .join(CHECKOUT_RECORD_NAME),
    &build_tree.to_string_lossy(),
    now,
  );
  write(&binary, "built", now);

  let found = plan_prune(&root, now);

  assert_eq!(found.stray_targets, vec![own_target.clone()]);

  mark_release_target(&own_target).unwrap();
  apply(&root, &found);

  assert!(binary.exists());
  assert!(plan_prune(&root, now).stray_targets.is_empty());

  apply(&root, &plan_clear(&root));

  assert!(binary.exists());
}

// "no Cargo process and no testbed run is working in its checkout": a testbed run whose working directory is under
// the checkout keeps its target/, whether the run began before or after the plan, and it is a stray again once the
// run is over.
#[test]
fn a_target_is_no_stray_while_a_testbed_run_works_in_its_checkout() {
  use std::os::unix::process::CommandExt as _;

  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let root = scratch.path().join("shared");
  let checkout = scratch.path().join("live");
  let own_target = checkout.join("target");
  let binary = own_target.join("debug").join("app");

  std::fs::create_dir_all(root.join("debug").join(".fingerprint")).unwrap();
  std::fs::create_dir_all(checkout.join("client")).unwrap();
  write(
    &root.join("checkouts").join(checkout_target_name(&checkout)).join(CHECKOUT_RECORD_NAME),
    &checkout.to_string_lossy(),
    now,
  );
  write(&binary, "built", now);

  let found = plan_prune(&root, now);

  assert_eq!(found.stray_targets, vec![own_target.clone()]);

  let mut run = std::process::Command::new("sleep")
    .arg("600")
    .arg0("bmo-testbed")
    .current_dir(checkout.join("client"))
    .spawn()
    .unwrap();

  apply(&root, &found);

  assert!(binary.exists());
  assert!(plan_prune(&root, now).stray_targets.is_empty());

  run.kill().unwrap();
  run.wait().unwrap();

  assert_eq!(plan_prune(&root, now).stray_targets, vec![own_target]);
}

#[test]
fn reading_a_fingerprint_leaves_its_access_time_where_it_was() {
  let scratch = tempfile::tempdir().unwrap();
  let old = now() - (PRUNE.older_than_days + 1) * DAY_MS;
  let profile = scratch.path().join("quiet").join("debug");
  let other = Unit {
    name: "other".to_owned(),
    hash: String::new(),
    value: value_of(10),
  };
  let one = unit(&profile, 9, "quiet", old, &[&other]);
  let dir = profile.join(".fingerprint").join(format!("quiet-{}", one.hash));

  assert_eq!(
    read_fingerprint(&dir),
    UnitFingerprint {
      values: vec![value_of(9).to_string()],
      dependencies: vec![value_of(10).to_string()],
      unread: false,
    }
  );

  let json = std::fs::metadata(dir.join("lib-quiet.json")).unwrap();

  assert_eq!(accessed_ms(&json) / 1000, old / 1000);
}

#[test]
fn a_checkout_is_pruned_once_the_directory_its_target_directory_records_is_gone() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let root = scratch.path().join("recorded");
  let checkout = scratch.path().join("short-lived");
  let dir = root.join("checkouts").join(checkout_target_name(&checkout));

  std::fs::create_dir_all(&checkout).unwrap();
  std::fs::create_dir_all(root.join("debug").join(".fingerprint")).unwrap();
  write(&dir.join(CHECKOUT_RECORD_NAME), &checkout.to_string_lossy(), now);

  assert!(plan_prune(&root, now).checkouts.is_empty());

  std::fs::remove_dir_all(&checkout).unwrap();

  assert_eq!(plan_prune(&root, now).checkouts, vec![dir]);
}

#[test]
fn a_checkouts_own_unit_goes_once_no_record_names_it_however_lately_it_was_read_and_a_dependency_keeps_its_span()
 {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let recent = now - HOUR_MS;
  let before_grace = now - (PRUNE.own_grace_hours + 1) * HOUR_MS;
  let within_grace = now - (PRUNE.own_grace_hours - 1) * HOUR_MS;
  let root = scratch.path().join("own");
  let profile = root.join("debug");
  let checkout = scratch.path().join("own-checkout");
  let read_now = |made: &Unit| {
    let fingerprint = profile.join(".fingerprint").join(format!("{}-{}", made.name, made.hash));

    for path in [library(&profile, made), fingerprint.join(format!("lib-{}", made.name))] {
      let modified = modified_ms(&std::fs::metadata(&path).unwrap());

      date_as(&path, recent, modified);
    }
  };

  std::fs::create_dir_all(&checkout).unwrap();

  // A dependency read lately that nothing stands on, and one the recorded unit was built from. The grace and
  // the span are both past for these, so only what each rule reads keeps them.
  let loose = unit(&profile, 20, "loose_dep", old, &[]);
  let under = unit(&profile, 21, "used_dep", old, &[]);

  read_now(&loose);

  // The checkout's own crate: the unit its record names, an earlier one read lately, one built within the
  // grace, and one a build typed outside the verb handed back into the checkout's own target/. The checkout's
  // own target/ is a stray the prune takes away, so the hard link in it keeps nothing.
  let named = unit(&profile, 22, "own_crate", before_grace, &[&under]);
  let earlier = unit(&profile, 23, "own_crate", before_grace, &[]);

  unit(&profile, 24, "own_crate", within_grace, &[]);

  let handed = unit(&profile, 25, "own_crate", before_grace, &[]);

  read_now(&earlier);

  let dir = root.join("checkouts").join(checkout_target_name(&checkout));
  let record = serde_json::json!({
    "test": {
      "at": now,
      "wrapper": "wrapper",
      "generation": "one",
      "places": { "debug|crates/own|lib|own_crate|plain|build": format!("debug:{}", named.hash) },
    }
  });

  write(&dir.join(CHECKOUT_RECORD_NAME), &checkout.to_string_lossy(), recent);
  write(&dir.join(BUILT_UNITS_NAME), &record.to_string(), recent);
  std::fs::create_dir_all(checkout.join("target").join("debug")).unwrap();
  std::fs::hard_link(library(&profile, &handed), checkout.join("target/debug/libown_crate.rlib")).unwrap();

  let plan = plan_prune(&root, now);
  let gone: Vec<String> = {
    let mut hashes: Vec<String> = plan.units.iter().map(|one| one.hash.clone()).collect();

    hashes.sort();
    hashes
  };

  // The earlier own unit goes, and the one handed into the checkout's own target/ goes with it: that target/
  // is a stray, so its hard link protects nothing.
  let mut expected = vec![earlier.hash, handed.hash];

  expected.sort();

  assert_eq!(gone, expected);
  assert_eq!(plan.stray_targets, vec![checkout.join("target")]);
}

// "from a profile directory of a live checkout's own directory ... the same": a checkout builds in its own
// directory, where an earlier unit of its own crate goes once no record names it and its grace is past, and a
// dependency nothing stands on goes once unread for the span, while what the record names, what that was
// built from, a unit within the grace and a dependency read lately stay.
#[test]
fn a_live_checkouts_own_directory_keeps_what_its_record_names_and_what_was_read_within_the_span() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let recent = now - HOUR_MS;
  let before_grace = now - (PRUNE.own_grace_hours + 1) * HOUR_MS;
  let within_grace = now - (PRUNE.own_grace_hours - 1) * HOUR_MS;
  let root = scratch.path().join("within");
  let checkout = scratch.path().join("within-checkout");
  let dir = root.join("checkouts").join(checkout_target_name(&checkout));
  let profile = dir.join("debug");

  std::fs::create_dir_all(&checkout).unwrap();

  let unread = unit(&profile, 30, "unread_dep", old, &[]);
  let read = unit(&profile, 31, "read_dep", old, &[]);
  let under = unit(&profile, 32, "used_dep", old, &[]);
  let named = unit(&profile, 33, "own_crate", before_grace, &[&under]);
  let earlier = unit(&profile, 34, "own_crate", before_grace, &[]);

  unit(&profile, 35, "own_crate", within_grace, &[]);

  for path in [
    library(&profile, &read),
    profile
      .join(".fingerprint")
      .join(format!("{}-{}", read.name, read.hash))
      .join(format!("lib-{}", read.name)),
  ] {
    let modified = modified_ms(&std::fs::metadata(&path).unwrap());

    date_as(&path, recent, modified);
  }

  let record = serde_json::json!({
    "test": {
      "at": now,
      "wrapper": "wrapper",
      "generation": "one",
      "places": { "debug|crates/own|lib|own_crate|plain|build": format!("debug:{}", named.hash) },
    }
  });

  write(&dir.join(CHECKOUT_RECORD_NAME), &checkout.to_string_lossy(), recent);
  write(&dir.join(BUILT_UNITS_NAME), &record.to_string(), recent);

  let plan = plan_prune(&root, now);
  let mut gone: Vec<String> = plan.units.iter().map(|one| one.hash.clone()).collect();
  let mut expected = vec![unread.hash, earlier.hash];

  gone.sort();
  expected.sort();

  assert_eq!(gone, expected);
  assert!(plan.checkouts.is_empty());
}

#[test]
fn a_plan_is_made_holding_no_build_lock() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let root = scratch.path().join("locks");
  let profiles = [root.join("debug"), root.join("checkouts/live-0123456789ab/release")];

  for profile in &profiles {
    unit(profile, 1, "left_behind", old, &[]);
  }

  let _plans = [plan_prune(&root, now), plan_clear(&root)];

  for profile in &profiles {
    assert!(try_flock(&profile.join(CARGO_BUILD_LOCK_NAME)).is_some(), "{}", profile.display());
  }
}

#[test]
fn a_prune_and_a_clear_leave_a_profile_a_build_holds_and_a_checkout_that_came_back() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let root = scratch.path().join("build");
  let filled = |profile: PathBuf| {
    let made = unit(&profile, 1, "left_behind", old, &[]);

    write(&profile.join("loose"), "", old);
    date_dirs(&profile, old);

    library(&profile, &made)
  };
  let gone = |name: &str| {
    let dir = root.join("checkouts").join(checkout_target_name(&scratch.path().join(name)));

    write(&dir.join(CHECKOUT_RECORD_NAME), &scratch.path().join(name).to_string_lossy(), old);
    dir
  };
  let (busy_gone, idle_gone, returning) =
    (gone("removed-while-building"), gone("removed"), gone("returning"));
  let busy_library = filled(root.join("debug"));
  let idle_library = filled(root.join("release"));
  let busy_checkout_library = filled(busy_gone.join("debug"));

  filled(idle_gone.join("debug"));
  filled(returning.join("debug"));

  let _building = [root.join("debug"), busy_gone.join("debug")]
    .map(|profile| try_flock(&profile.join(CARGO_BUILD_LOCK_NAME)).unwrap());
  let pruned = plan_prune(&root, now);

  assert!(pruned.checkouts.contains(&returning), "{pruned:?}");
  std::fs::create_dir_all(scratch.path().join("returning")).unwrap();

  let went = apply(&root, &pruned);

  assert_eq!(went.checkouts, std::slice::from_ref(&idle_gone));
  assert!(!idle_library.exists() && !idle_gone.exists());
  assert!(busy_library.exists() && busy_checkout_library.exists() && returning.exists());

  apply(&root, &plan_clear(&root));

  assert!(busy_library.exists() && busy_checkout_library.exists());
  assert!(!returning.exists());
}

#[test]
fn a_deployment_s_checkout_counts_its_spans_back_from_its_last_build_and_a_running_one_loses_nothing() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let root = scratch.path().join("build");
  let lately = now - 2 * DAY_MS;
  let long_ago = now - PRUNE.deploy_build_days * DAY_MS - HOUR_MS;
  let checkout = |name: &str, built: Option<i64>| {
    let checkout = scratch.path().join(name);
    let dir = root.join("checkouts").join(checkout_target_name(&checkout));
    let at = built.unwrap_or(lately);
    let state = |name: &str, changed: i64| {
      let crate_state = dir.join("debug/incremental").join(name);

      write(&crate_state.join("s-session/dep-graph.bin"), "", changed);
      date_dirs(&crate_state, changed);
      crate_state
    };

    std::fs::create_dir_all(&checkout).unwrap();
    std::fs::create_dir_all(dir.join("debug/.fingerprint")).unwrap();
    write(&dir.join(CHECKOUT_RECORD_NAME), &checkout.to_string_lossy(), now);

    if let Some(built) = built {
      write(&dir.join(DEPLOYMENT_MARK_NAME), "", built);
    }

    let current = state("own_crate-0current", at - HOUR_MS);
    let moved = state("own_crate-0moved", at - (PRUNE.incremental_hours + 1) * HOUR_MS);

    (checkout, current, moved)
  };
  let (_, working_current, working_moved) = checkout("working", None);
  let (_, kept_current, kept_moved) = checkout("deployed-lately", Some(lately));
  let (_, released_current, released_moved) = checkout("deployed-long-ago", Some(long_ago));
  let (running, running_current, running_moved) = checkout("deploying", Some(lately));
  // A close bench rested for days keeps what its last close built.
  let (bench, bench_current, bench_moved) = checkout("bench", None);
  let bench_dir = root.join("checkouts").join(checkout_target_name(&bench));

  write(&bench_dir.join(CLOSE_MARK_NAME), "", lately);
  let plan = plan_prune_deploying(&root, now, &[running]);
  let goes = |path: &PathBuf| plan.incremental.contains(path);

  assert!(goes(&working_current) && goes(&working_moved), "{:?}", plan.incremental);
  assert!(!goes(&kept_current) && goes(&kept_moved), "{:?}", plan.incremental);
  assert!(goes(&released_current) && goes(&released_moved), "{:?}", plan.incremental);
  assert!(!goes(&bench_current) && goes(&bench_moved), "{:?}", plan.incremental);
  assert!(
    !plan
      .paths()
      .iter()
      .any(|path| path.starts_with(&running_current) || path.starts_with(&running_moved))
  );
}

// A unit kept whole under `build/<package>/`: its fingerprint, naming the units it was built from, and its
// library under `out/`, all dated `at`.
fn folder_unit(profile: &Path, index: u64, package: &str, at: i64, built_from: &[&Unit]) -> Unit {
  let hash = format!("{index:016x}");
  let folder = profile.join("build").join(package).join(&hash);
  let fingerprint = folder.join("fingerprint");
  let deps: Vec<String> = built_from
    .iter()
    .map(|one| format!("[1,\"{}\",false,{}]", one.name, one.value))
    .collect();

  write(&fingerprint.join(format!("lib-{package}")), &hex_of(value_of(index)), at);
  write(
    &fingerprint.join(format!("lib-{package}.json")),
    &format!("{{\"rustc\":1,\"deps\":[{}]}}", deps.join(",")),
    at,
  );
  write(&folder.join("out").join(format!("lib{package}.rlib")), package, at);
  date_dirs(&folder, at);

  Unit {
    name: package.to_owned(),
    hash,
    value: value_of(index),
  }
}

#[test]
fn a_prune_reads_units_kept_whole_under_their_package() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let unrecorded = now - (PRUNE.own_grace_hours + 1) * HOUR_MS;
  let root = scratch.path().join("one");
  let profile = root.join("debug");
  let live = scratch.path().join("live-checkout");

  std::fs::create_dir_all(&live).unwrap();
  write(&profile.join(CARGO_BUILD_LOCK_NAME), "", old);

  let alone = folder_unit(&profile, 1, "alone", old, &[]);
  let under_recent = folder_unit(&profile, 2, "under_recent", old, &[]);
  let recent_top = folder_unit(&profile, 3, "recent_top", now - HOUR_MS, &[&under_recent]);
  let linked = folder_unit(&profile, 4, "linked", old, &[]);
  let named = folder_unit(&profile, 5, "own", old, &[]);
  let unnamed = folder_unit(&profile, 6, "own", unrecorded, &[]);
  let folder = |unit: &Unit| profile.join("build").join(&unit.name).join(&unit.hash);
  let checkout = root.join("checkouts").join(checkout_target_name(&live));

  std::fs::create_dir_all(checkout.join("debug")).unwrap();
  std::fs::hard_link(folder(&linked).join("out/liblinked.rlib"), checkout.join("debug/liblinked.rlib"))
    .unwrap();
  write(&checkout.join(CHECKOUT_RECORD_NAME), &live.to_string_lossy(), old);
  write(
    &checkout.join(BUILT_UNITS_NAME),
    &format!("{{\"shape\":{{\"units\":[\"debug:{}\"]}}}}", named.hash),
    old,
  );

  let plan = plan_prune(&root, now);
  let gone = sorted(plan.units.iter().flat_map(|unit| unit.paths.clone()).collect());

  assert_eq!(gone, sorted(vec![folder(&alone), folder(&unnamed)]));
  assert!(folder(&recent_top).exists());
}

// A recorded cross build's unit, a crate of the checkout's own, long unread, in a named target's folder.
#[test]
fn a_named_targets_profile_directory_is_pruned_as_any_other_and_keeps_what_a_record_names() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let root = scratch.path().join("build");
  let dir = root.join("checkouts").join(checkout_target_name(scratch.path()));
  let profile = dir.join("x86_64-pc-windows-gnu/release");
  let recorded = unit(&profile, 1, "own", old, &[]);
  let left = unit(&profile, 2, "own", old, &[]);
  let stale = profile.join("incremental/own-0abc/s-old-a-b/dep-graph.bin");

  write(&stale, "", old);
  write(&dir.join(CHECKOUT_RECORD_NAME), &scratch.path().to_string_lossy(), old);
  write(
    &dir.join(BUILT_UNITS_NAME),
    &format!(
      r#"{{"shape":{{"at":0,"wrapper":"","generation":"","places":{{"one":"x86_64-pc-windows-gnu/release:{}"}}}}}}"#,
      recorded.hash
    ),
    old,
  );
  date_dirs(&profile, old);

  let pruned = plan_prune(&root, now);

  assert!(pruned.paths().contains(&library(&profile, &left).as_path()), "{pruned:?}");
  assert!(!pruned.paths().contains(&library(&profile, &recorded).as_path()), "{pruned:?}");
  assert!(pruned.incremental.iter().any(|path| stale.starts_with(path)), "{pruned:?}");
}

#[test]
fn a_named_targets_folder_a_build_holds_stays_through_a_prune_and_a_clear() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let root = scratch.path().join("build");
  let profile = root.join("x86_64-pc-windows-gnu/release");
  let made = unit(&profile, 1, "left_behind", old, &[]);

  date_dirs(&profile, old);

  let _building = try_flock(&profile.join(CARGO_BUILD_LOCK_NAME)).unwrap();

  apply(&root, &plan_prune(&root, now));
  assert!(library(&profile, &made).exists());

  apply(&root, &plan_clear(&root));
  assert!(library(&profile, &made).exists());
}

// One crate's session, finished unless `working`, with its lock, all written at `at`.
fn session(profile: &Path, krate: &str, time: &str, rest: &str, bytes: usize, at: i64) -> PathBuf {
  let dir = profile.join("incremental").join(krate).join(format!("s-{time}-r-{rest}"));

  write(&dir.join("dep-graph.bin"), &"x".repeat(bytes), at);
  write(&profile.join("incremental").join(krate).join(format!("s-{time}-r.lock")), "", at);
  date_dirs(&dir, at);
  dir
}

fn trim(root: &Path, now: i64, idle_limit: u64, keepers: &Keepers) -> Trimmed {
  trim_apart(root, now, idle_limit, None, keepers)
}

// The names of the checkouts whose state went, over every limit.
fn taken(trimmed: &Trimmed) -> Vec<&str> {
  trimmed.idle.iter().flat_map(|limit| &limit.names).map(String::as_str).collect()
}

fn trim_apart(
  root: &Path,
  now: i64,
  idle_limit: u64,
  deployment_limit: Option<u64>,
  keepers: &Keepers,
) -> Trimmed {
  let current = || keepers.clone();

  IncrementalTrim {
    root,
    now,
    idle_limit,
    deployment_limit,
    passed: &[],
  }
  .run(&mut Taker::new(TakeAsk {
    root,
    keepers: &current,
    delete: &taking::delete,
    remove: true,
  }))
}

// A unit of `package` compiling `target` from `from` to `to`, built from the units of the values `built_from`.
fn compiled(
  profile: &Path,
  index: u64,
  package: &str,
  target: &str,
  from: i64,
  to: i64,
  built_from: &[u64],
) {
  let fingerprint = profile.join(".fingerprint").join(format!("{package}-{index:016x}"));
  let deps: Vec<String> =
    built_from.iter().map(|one| format!("[1,\"dep\",false,{}]", value_of(*one))).collect();

  write(&fingerprint.join("invoked.timestamp"), "", from);
  write(&fingerprint.join(target), &hex_of(value_of(index)), to);
  write(
    &fingerprint.join(format!("{target}.json")),
    &format!("{{\"deps\":[{}]}}", deps.join(",")),
    to,
  );
}

#[test]
fn a_deployment_s_checkout_keeps_the_state_its_units_wrote_and_not_a_moved_hash_s() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let root = scratch.path().join("build");
  let hours = |count: i64| now - count * HOUR_MS;
  let checkout = |name: &str, deployed: bool| {
    let source = scratch.path().join(name);
    let dir = root.join("checkouts").join(checkout_target_name(&source));
    let profile = dir.join("debug");
    // State a compile that began at `from` wrote a minute later.
    let state = |krate: &str, from: i64| {
      let crate_dir = profile.join("incremental").join(krate);
      let at = from + 60_000;

      write(&crate_dir.join("s-one/dep-graph.bin"), "", at);
      date_dirs(&crate_dir, at);
      crate_dir
    };
    let ran = |index, package: &str, target: &str, from: i64, built_from: &[u64]| {
      compiled(&profile, index, package, target, from, from + 120_000, built_from);
    };

    std::fs::create_dir_all(&source).unwrap();
    write(&dir.join(CHECKOUT_RECORD_NAME), &source.to_string_lossy(), now);

    if deployed {
      write(&dir.join(DEPLOYMENT_MARK_NAME), "", now);
    }

    // A library, and a binary of the same crate name in another package built long after it.
    ran(1, "server", "lib-agency_server", hours(20), &[4, 6]);
    let library = state("agency_server-0lib", hours(20));
    ran(2, "programs", "bin-agency-server", hours(1), &[1]);
    let binary = state("agency_server-0bin", hours(1));
    // The same library under the hash it had before its dependencies moved.
    ran(3, "server", "lib-agency_server", hours(40), &[]);
    let moved = state("agency_server-0old", hours(40));
    // A sibling repository's package, which no record names, the library is built from.
    ran(4, "sibling", "lib-sibling", hours(30), &[]);
    let sibling = state("sibling-0sib", hours(30));
    // A unit whose last compile failed, its state from the one before.
    compiled(&profile, 5, "broken", "lib-broken", hours(5), hours(5), &[]);
    write(&profile.join(format!(".fingerprint/broken-{:016x}/lib-broken", 5)), "", hours(5));
    let broken = state("broken-0bad", hours(50));
    let unrecorded = state("agency_server-0gone", hours(60));
    // A build script of another package, named like a crate whose state no unit wrote.
    ran(6, "native", "build-script-build-script-main", hours(70), &[]);
    let namesake = state("main-0gone", hours(70));
    let record = format!(
      "{{\"shape\":{{\"at\":0,\"wrapper\":\"\",\"generation\":\"\",\"places\":{{\"a\":\"debug:{:016x}\",\"b\":\"debug:{:016x}\",\"c\":\"debug:{:016x}\"}}}}}}",
      1, 2, 5
    );

    write(&dir.join(BUILT_UNITS_NAME), &record, now);

    (library, binary, moved, sibling, broken, unrecorded, namesake)
  };
  let deployed = checkout("deployed", true);
  let working = checkout("working", false);
  let plan = plan_prune(&root, now);
  let goes = |path: &PathBuf| plan.incremental.contains(path);
  let (library, binary, moved, sibling, broken, unrecorded, namesake) = deployed;

  assert!(![&library, &binary, &sibling, &broken].into_iter().any(goes), "{:?}", plan.incremental);
  assert!([&moved, &unrecorded, &namesake].into_iter().all(goes), "{:?}", plan.incremental);
  assert!(goes(&working.0) && goes(&working.3), "{:?}", plan.incremental);
}

#[test]
fn a_crate_keeps_its_latest_finished_session_and_lock_alone_and_one_a_build_holds_is_left() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let root = scratch.path().join("build");
  let (free, busy) = (root.join("debug"), root.join("release"));

  for profile in [&free, &busy] {
    std::fs::create_dir_all(profile.join(".fingerprint")).unwrap();
    // Base 36: `zz` is earlier than `100`, though it sorts after it.
    session(profile, "own-1", "zz", "svh", 1, now);
    session(profile, "own-1", "100", "svh", 1, now);
    session(profile, "own-1", "101", "working", 1, now);
    session(profile, "unfinished-1", "100", "working", 1, now);
  }

  let _building = try_flock(&busy.join(CARGO_BUILD_LOCK_NAME)).unwrap();
  let trimmed = trim(&root, now, u64::MAX, &Keepers::default());

  assert_eq!(names_in(&free.join("incremental/own-1")), ["s-100-r-svh", "s-100-r.lock"]);
  assert_eq!(names_in(&free.join("incremental/unfinished-1")).len(), 2);
  assert_eq!(names_in(&busy.join("incremental/own-1")).len(), 6);
  assert_eq!(trimmed.superseded, 4);
}

#[test]
fn idle_checkouts_give_up_incremental_state_down_to_the_limit_and_one_lately_written_keeps_its_own() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let idle_at = now - (PRUNE.incremental_idle_hours + 1) * HOUR_MS;
  let root = scratch.path().join("build");
  let checkout = |name: &str, at: i64| {
    let dir = root.join("checkouts").join(name);
    let profile = dir.join("debug");

    std::fs::create_dir_all(profile.join(".fingerprint")).unwrap();
    // A superseded session, whose removal must not make the checkout look lately built.
    session(&profile, "own-1", "1", "svh", 4096, at - HOUR_MS);
    session(&profile, "own-1", "2", "svh", 4096, at);
    dir
  };
  let older = checkout("older", idle_at - HOUR_MS);
  let newer = checkout("newer", idle_at);
  let held = checkout("held", idle_at - 2 * HOUR_MS);
  let deployment = checkout("deployment", idle_at - 3 * HOUR_MS);
  let fresh = checkout("fresh", now);

  write(&deployment.join(DEPLOYMENT_MARK_NAME), "", now);

  let keepers = Keepers {
    turns: HashSet::from([held.clone()]),
    ..Keepers::default()
  };
  let kept = |dir: &Path| dir.join("debug/incremental").exists();
  // Room for three of the four idle checkouts' one block each.
  let trimmed = trim(&root, now, 3 * 4096, &keepers);

  assert_eq!(taken(&trimmed), ["older"]);
  assert!(!kept(&older));
  assert!([&newer, &held, &deployment, &fresh].into_iter().all(|dir| kept(dir)));

  let trimmed = trim(&root, now, 0, &keepers);

  assert_eq!(taken(&trimmed), ["newer", "deployment"]);
  assert!(kept(&held) && kept(&fresh));
}

#[test]
fn on_a_disk_with_room_the_deployments_checkouts_keep_their_state_to_a_limit_of_their_own() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let idle_at = now - (PRUNE.incremental_idle_hours + 1) * HOUR_MS;
  let root = scratch.path().join("build");
  let checkout = |name: &str, at: i64, deployed: bool| {
    let dir = root.join("checkouts").join(name);

    std::fs::create_dir_all(dir.join("debug/.fingerprint")).unwrap();
    session(&dir.join("debug"), "own-1", "1", "svh", 4096, at);

    if deployed {
      write(&dir.join(DEPLOYMENT_MARK_NAME), "", now);
    }

    dir
  };
  let working = checkout("working", idle_at, false);
  let older = checkout("older", idle_at - HOUR_MS, true);
  let newer = checkout("newer", idle_at, true);
  let kept = |dir: &Path| dir.join("debug/incremental").exists();

  let trimmed = trim_apart(&root, now, 0, Some(4096), &Keepers::default());

  assert_eq!(taken(&trimmed), ["working", "older"]);
  assert_eq!(trimmed.idle.iter().map(|limit| limit.limit).collect::<Vec<_>>(), [0, 4096]);
  assert!(!kept(&working) && !kept(&older) && kept(&newer));
}

#[test]
fn the_deployments_limit_follows_the_disk_and_is_none_where_its_room_is_taken() {
  let gigabytes = |count: u64| count * 1_000_000_000;
  let room = gigabytes(PRUNE.ceiling_room_gigabytes);
  let limit = |free, size| deployment_idle_limit(free, size, None);

  assert_eq!(
    limit(room, gigabytes(1000)),
    Some(gigabytes(10 * PRUNE.incremental_idle_deployment_percent))
  );
  assert_eq!(
    limit(room, gigabytes(500)),
    Some(gigabytes(5 * PRUNE.incremental_idle_deployment_percent))
  );
  assert_eq!(limit(room, gigabytes(100)), Some(idle_limit()));
  assert_eq!(limit(room - 1, gigabytes(1000)), None);
  assert_eq!(deployment_idle_limit(room, gigabytes(1000), Some(gigabytes(100))), None);
}

// A live checkout in a repository of its own with its build directory, and that of a project inside it.
fn with_project(scratch: &Path, root: &Path, project: &str, at: i64) -> (PathBuf, PathBuf, PathBuf) {
  let checkout = scratch.join("with-project");
  let folder = checkout.join(project);
  let checkout_dir = root.join("checkouts").join(checkout_target_name(&checkout));

  std::fs::create_dir_all(root.join("debug").join(".fingerprint")).unwrap();
  std::fs::create_dir_all(&folder).unwrap();
  git(&checkout, &["init", "--quiet"]);

  let project_dir = checkout_dir.join(PROJECTS_DIR_NAME).join(checkout_target_name(&folder));

  write(&checkout_dir.join(CHECKOUT_RECORD_NAME), &checkout.to_string_lossy(), at);
  write(&project_dir.join(CHECKOUT_RECORD_NAME), &folder.to_string_lossy(), at);

  (checkout, folder, project_dir)
}

#[test]
fn a_projects_unread_units_go_and_its_recent_ones_and_those_a_build_locks_stay() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let root = scratch.path().join("build");
  let (_, _, project_dir) = with_project(scratch.path(), &root, "app", now);
  let profiles = ["debug", "x86_64-pc-windows-gnu/debug"].map(|profile| project_dir.join(profile));
  let libraries = profiles.clone().map(|profile| {
    let unread = unit(&profile, 1, "unread", old, &[]);
    let fresh = unit(&profile, 2, "fresh", now - HOUR_MS, &[]);

    write(&profile.join(CARGO_BUILD_LOCK_NAME), "", now);
    (library(&profile, &unread), library(&profile, &fresh))
  });
  let found = plan_prune(&root, now);

  for (unread, fresh) in &libraries {
    assert!(found.paths().contains(&unread.as_path()), "{found:?}");
    assert!(!found.paths().contains(&fresh.as_path()), "{found:?}");
  }

  let _building = profiles.map(|profile| try_flock(&profile.join(CARGO_BUILD_LOCK_NAME)).unwrap());

  apply(&root, &plan_prune(&root, now));

  assert!(libraries.iter().all(|(unread, fresh)| unread.exists() && fresh.exists()));
}

#[test]
fn a_removed_projects_build_directory_goes_and_nothing_else_of_its_checkout() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let root = scratch.path().join("build");
  let (checkout, folder, project_dir) = with_project(scratch.path(), &root, "app", now);
  let kept = checkout.join("kept");
  let kept_dir = project_dir.with_file_name(checkout_target_name(&kept));
  let profile = project_dir.join("debug");

  std::fs::create_dir_all(&kept).unwrap();
  write(&kept_dir.join(CHECKOUT_RECORD_NAME), &kept.to_string_lossy(), now);
  unit(&profile, 1, "unread", old, &[]);
  write(&profile.join(CARGO_BUILD_LOCK_NAME), "", now);

  assert!(plan_prune(&root, now).checkouts.is_empty());

  std::fs::remove_dir_all(&folder).unwrap();

  let found = plan_prune(&root, now);

  assert_eq!(found.paths(), [project_dir.as_path()]);

  let _building = try_flock(&profile.join(CARGO_BUILD_LOCK_NAME)).unwrap();

  assert!(apply(&root, &found).checkouts.is_empty());
  assert!(project_dir.exists());
}

#[test]
fn a_projects_own_target_is_a_stray_unless_its_checkout_releases_or_runs() {
  use std::os::unix::process::CommandExt as _;

  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let root = scratch.path().join("build");
  let (checkout, folder, _) = with_project(scratch.path(), &root, "app", now);
  let own_target = folder.join("target");
  let binary = own_target.join("debug").join("app");

  write(&binary, "built", now);

  let found = plan_prune(&root, now);

  assert_eq!(found.stray_targets, vec![own_target.clone()]);

  let mut run = std::process::Command::new("sleep")
    .arg("600")
    .arg0("bmo-testbed")
    .current_dir(&checkout)
    .spawn()
    .unwrap();

  apply(&root, &found);

  assert!(binary.exists());
  assert!(plan_prune(&root, now).stray_targets.is_empty());

  run.kill().unwrap();
  run.wait().unwrap();

  std::fs::create_dir_all(checkout.join("target")).unwrap();
  mark_release_target(&checkout.join("target")).unwrap();

  assert!(plan_prune(&root, now).stray_targets.is_empty());

  std::fs::remove_dir_all(checkout.join("target")).unwrap();
  apply(&root, &plan_prune(&root, now));

  assert!(!own_target.exists());
}

#[test]
fn a_unit_read_after_the_plan_stays_and_one_left_alone_goes() {
  let scratch = tempfile::tempdir().unwrap();
  let now = now();
  let old = now - (PRUNE.older_than_days + 1) * DAY_MS;
  let root = scratch.path().join("build");
  let profile = root.join("debug");
  let read = unit(&profile, 1, "read", old, &[]);
  let alone = unit(&profile, 2, "alone", old, &[]);
  let plan = plan_prune(&root, now);

  std::fs::read(library(&profile, &read)).unwrap();

  let went = apply(&root, &plan);

  assert_eq!(went.units.iter().map(|unit| &unit.hash).collect::<Vec<_>>(), [&alone.hash]);
  assert!(library(&profile, &read).exists() && !library(&profile, &alone).exists());
}
