// Files a shared unit's directory and checkouts' directories share by read-only hard link, as the prune and its
// ceiling count and order them (docs/deploy.md, 「The Cargo build directory」).

use std::fs::{File, FileTimes, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_suite::ceiling::{Ceiling, CeilingPlan, CeilingSetting, Enforcement, Keepers};
use bmo_testbed_suite::crates::CHECKOUT_RECORD_NAME;
use bmo_testbed_suite::prune::{DAY_MS, HOUR_MS, PrunePlan, directory_bytes, plan_prune};

use crate::stand::now;

const HASH: &str = "00000000000000aa";

fn date_as(path: &Path, accessed: i64, modified: i64) {
  let time = |at: i64| UNIX_EPOCH + Duration::from_millis(at as u64);
  let times = FileTimes::new().set_accessed(time(accessed)).set_modified(time(modified));

  File::open(path).unwrap().set_times(times).unwrap();
}

fn write(path: &Path, size: usize, at: i64) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, vec![b'u'; size]).unwrap();
  date_as(path, at, at);
}

// Every directory at and under `path` dated `at`.
fn date_dirs(path: &Path, at: i64) {
  for entry in std::fs::read_dir(path).unwrap().flatten() {
    if entry.file_type().unwrap().is_dir() {
      date_dirs(&entry.path(), at);
    }
  }

  date_as(path, at, at);
}

fn fingerprint(profile: &Path) -> PathBuf {
  profile.join(".fingerprint").join(format!("dep-{HASH}"))
}

fn library(profile: &Path) -> PathBuf {
  profile.join("deps").join(format!("libdep-{HASH}.rlib"))
}

// The unit in the profile directory: its own fingerprint, last used at `at`.
fn own_part(profile: &Path, at: i64) {
  write(&fingerprint(profile).join("lib-dep"), 16, at);
}

// The unit at the build root, its library read-only, and in each checkout a fingerprint of its own last used when
// given beside a link to that library. The library was read at `read`, as any of them may have just done.
fn shared(scratch: &Path, checkouts: &[(&str, i64)], read: i64) -> (PathBuf, PathBuf, Vec<PathBuf>) {
  let long_ago = now() - 90 * HOUR_MS;
  let root = scratch.join("build");
  let store = root.join("debug");

  own_part(&store, long_ago);
  write(&library(&store), 64 * 1024, long_ago);
  std::fs::set_permissions(library(&store), Permissions::from_mode(0o444)).unwrap();

  let profiles = checkouts
    .iter()
    .map(|(name, at)| {
      let dir = root.join("checkouts").join(name);
      let profile = dir.join("debug");

      own_part(&profile, *at);
      std::fs::create_dir_all(profile.join("deps")).unwrap();
      std::fs::hard_link(library(&store), library(&profile)).unwrap();
      std::fs::write(dir.join(CHECKOUT_RECORD_NAME), scratch.to_string_lossy().as_bytes()).unwrap();
      date_dirs(&dir, *at);
      profile
    })
    .collect();

  date_as(&library(&store), read, long_ago);
  date_dirs(&store, long_ago);
  (root, store, profiles)
}

fn pruned(root: &Path) -> PrunePlan {
  plan_prune(
    root,
    PRUNE.older_than_days * DAY_MS,
    now(),
    PRUNE.incremental_hours * HOUR_MS,
    &[],
    None,
  )
}

// The enforcement down to nothing once the prune's rules have removed `gone`.
fn emptied(root: &Path, gone: &[&Path], keepers: &Keepers, remove: bool) -> Enforcement {
  let held = directory_bytes(root) - gone.iter().map(|path| directory_bytes(path)).sum::<u64>();
  let setting = CeilingSetting {
    bytes: 0,
    named: true,
    deployments: None,
  };

  CeilingPlan::of(root, gone, Ceiling::of(setting, held, 0, None), held, now(), &[])
    .enforce(keepers, remove)
}

fn counts(enforcement: &Enforcement) -> Vec<usize> {
  enforcement.rules.iter().take(3).map(|rule| rule.count).collect()
}

#[test]
fn a_prune_counts_nothing_for_a_file_a_link_outside_it_keeps() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let profile = root.join("debug");
  let outside = scratch.path().join("outside.rlib");

  own_part(&profile, now() - 90 * DAY_MS);
  write(&library(&profile), 64 * 1024, now() - 90 * DAY_MS);
  std::fs::hard_link(library(&profile), &outside).unwrap();
  date_dirs(&profile, now() - 90 * DAY_MS);

  let plan = pruned(&root);

  assert!(plan.paths().contains(&library(&profile).as_path()));
  assert_eq!(plan.bytes, directory_bytes(&fingerprint(&profile)));
}

#[test]
fn an_idle_checkout_s_unit_goes_however_lately_another_read_its_shared_file_and_the_shared_unit_stays() {
  let scratch = tempfile::tempdir().unwrap();
  let idle = now() - 90 * DAY_MS;
  let (root, store, profiles) = shared(scratch.path(), &[("a-0123456789ab", idle)], now());

  pruned(&root).apply();

  assert!(!fingerprint(&profiles[0]).exists() && !library(&profiles[0]).exists());
  assert!(fingerprint(&store).exists() && library(&store).exists());
}

#[test]
fn a_unit_checkouts_share_outlasts_the_unit_rules_and_goes_from_the_build_root_once_they_are_emptied() {
  let scratch = tempfile::tempdir().unwrap();
  let both = [("a-0123456789ab", now() - HOUR_MS), ("b-0123456789ab", now() - 2 * HOUR_MS)];
  let (root, store, profiles) = shared(scratch.path(), &both, now());

  // One checkout held by its turn keeps linking the shared unit, which therefore stays.
  let holding = Keepers {
    turns: [root.join("checkouts").join("b-0123456789ab")].into(),
    ..Keepers::default()
  };
  let held = emptied(&root, &[], &holding, false);

  assert_eq!(counts(&held), [0, 0, 1], "{held:?}");

  let dry = emptied(&root, &[], &Keepers::default(), false);
  let run = emptied(&root, &[], &Keepers::default(), true);

  assert_eq!(dry, run);
  // The shared units' line counts its run after the checkouts' directories went; the units' rule took nothing.
  assert_eq!(counts(&run), [1, 0, 2], "{run:?}");
  // The later read of the two is `a`'s own, so the shared file read just now decides nothing: `b` goes first.
  assert_eq!(run.rules[2].names, ["b-0123456789ab", "a-0123456789ab"]);
  assert!(!library(&store).exists() && profiles.iter().all(|profile| !library(profile).exists()));
}

#[test]
fn the_links_the_prune_s_own_rules_remove_no_longer_keep_a_shared_unit() {
  let scratch = tempfile::tempdir().unwrap();
  let (root, _, profiles) = shared(scratch.path(), &[("a-0123456789ab", now() - HOUR_MS)], now());
  let gone = [fingerprint(&profiles[0]), library(&profiles[0])];
  let gone: Vec<&Path> = gone.iter().map(PathBuf::as_path).collect();
  let enforcement = emptied(&root, &gone, &Keepers::default(), false);

  assert_eq!(enforcement.rules[0].count, 1, "{enforcement:?}");
}
