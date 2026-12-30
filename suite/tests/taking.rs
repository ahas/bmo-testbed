// A prune's removals made one at a time: what was built or read since it was chosen stays, as does what a build
// holds, and nothing is deleted while a build lock is held.

use std::cell::Cell;
use std::fs::{File, FileTimes};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use bmo_testbed_core::queue::try_flock;
use bmo_testbed_suite::ceiling::{HeldBy, Keepers};
use bmo_testbed_suite::superseded::CARGO_BUILD_LOCK_NAME;
use bmo_testbed_suite::taking::{Left, ReadBy, Reading, Removal, TAKEN_DIR_NAME, TakeAsk, Taker};

// A file at `path` read and changed more than a day ago, so any read of it moves its access time.
fn write_old(path: &Path) {
  let at = SystemTime::now() - Duration::from_secs(30 * 60 * 60);

  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, vec![b'u'; 4096]).unwrap();
  File::open(path)
    .unwrap()
    .set_times(FileTimes::new().set_accessed(at).set_modified(at))
    .unwrap();
}

// A unit of the profile directory of `root`: its fingerprint directory and its library.
fn unit(root: &Path, profile: &str, name: &str) -> Vec<PathBuf> {
  let profile = root.join(profile);
  let fingerprint = profile.join(".fingerprint").join(name);
  let library = profile.join("deps").join(format!("lib{name}.rlib"));

  write_old(&fingerprint.join("lib-unit"));
  write_old(&library);
  vec![fingerprint, library]
}

fn chosen(root: &Path, profile: &str, paths: &[PathBuf]) -> Removal {
  let profile = root.join(profile);

  Removal::read(paths.to_vec(), vec![profile.clone()], &profile, ReadBy::EveryFile, Reading::ToTake)
}

fn delete(path: &Path) {
  if path.is_dir() {
    std::fs::remove_dir_all(path).unwrap();
  } else {
    std::fs::remove_file(path).unwrap();
  }
}

fn nothing_kept() -> Keepers {
  Keepers::default()
}

fn taker(root: &Path) -> Taker<'_> {
  Taker::new(TakeAsk {
    root,
    keepers: &nothing_kept,
    delete: &delete,
    remove: true,
  })
}

#[test]
fn a_unit_built_again_or_added_to_since_it_was_chosen_stays() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let built = unit(root, "debug", "built");
  let added = unit(root, "debug", "added");
  let removals = [chosen(root, "debug", &built), chosen(root, "debug", &added)];

  std::fs::write(&built[1], b"built again").unwrap();
  std::fs::write(added[0].join("new-output"), b"new").unwrap();

  let mut taker = taker(root);

  for removal in &removals {
    assert_eq!(taker.take(removal), Err(Left::Used));
  }

  assert!(built.iter().chain(&added).all(|path| path.exists()));
}

#[test]
fn a_unit_read_again_within_a_day_of_its_last_read_stays() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let paths = unit(root, "debug", "read");
  let fingerprint = paths[0].join("lib-unit");
  let began = Instant::now();

  std::fs::write(&fingerprint, b"built").unwrap();

  // Read until the access time stands past both others, as a unit a build read lately stands.
  loop {
    std::fs::read(&fingerprint).unwrap();

    let held = std::fs::metadata(&fingerprint).unwrap();
    let read = (held.atime(), held.atime_nsec());

    if read > (held.mtime(), held.mtime_nsec()) && read > (held.ctime(), held.ctime_nsec()) {
      break;
    }

    assert!(began.elapsed() < Duration::from_secs(5), "the disk keeps no access times");
    std::thread::sleep(Duration::from_millis(5));
  }

  let removal = chosen(root, "debug", &paths);

  // Past the step of the filesystem's clock, so the read below stamps another time.
  std::thread::sleep(Duration::from_millis(20));
  std::fs::read(&fingerprint).unwrap();

  assert_eq!(taker(root).take(&removal), Err(Left::Used));
  assert!(paths.iter().all(|path| path.exists()));
}

#[test]
fn a_build_holding_a_profile_keeps_it_and_nothing_is_deleted_under_a_lock() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let building = unit(root, "release", "held");
  let idle = unit(root, "debug", "idle");
  let building_lock = root.join("release").join(CARGO_BUILD_LOCK_NAME);
  let idle_lock = root.join("debug").join(CARGO_BUILD_LOCK_NAME);
  let _build = try_flock(&building_lock).unwrap();
  let deleted = Cell::new(0);
  let delete_unlocked = |path: &Path| {
    // A child another test's thread forks holds this process's lock files until it execs, so the lock is
    // waited for, with a bound.
    let began = Instant::now();

    while try_flock(&idle_lock).is_none() {
      assert!(began.elapsed() < Duration::from_secs(5), "deleted while the build lock was held");
      std::thread::sleep(Duration::from_millis(5));
    }

    deleted.set(deleted.get() + 1);
    delete(path);
  };
  let mut taker = Taker::new(TakeAsk {
    root,
    keepers: &nothing_kept,
    delete: &delete_unlocked,
    remove: true,
  });

  assert_eq!(
    taker.take(&chosen(root, "release", &building)),
    Err(Left::Held(root.join("release"), HeldBy::BuildLock))
  );
  assert!(taker.take(&chosen(root, "debug", &idle)).unwrap() > 0);
  assert!(building.iter().all(|path| path.exists()));
  assert!(idle.iter().all(|path| !path.exists()));
  assert_eq!(deleted.get(), idle.len());
}

#[test]
fn what_keeps_a_checkout_is_read_afresh_before_it_is_emptied() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let first = unit(root, "debug", "first");
  let second = unit(root, "debug", "second");
  let deployed = Cell::new(false);
  let keepers = || {
    let mut keepers = Keepers::default();

    if deployed.get() {
      keepers.deploying.insert(root.join("debug"));
    }

    keepers
  };
  let mut taker = Taker::new(TakeAsk {
    root,
    keepers: &keepers,
    delete: &delete,
    remove: true,
  });

  taker.take(&chosen(root, "debug", &first)).unwrap();
  deployed.set(true);

  let emptying = chosen(root, "debug", &second).emptying_its_checkout();

  assert_eq!(taker.take(&emptying), Err(Left::Held(root.join("debug"), HeldBy::Deployment)));
}

#[test]
fn a_count_removes_nothing_and_a_taker_deletes_what_an_earlier_one_left() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let paths = unit(root, "debug", "counted");
  let left = root.join(TAKEN_DIR_NAME).join("1-1");

  write_old(&left);

  let mut counting = Taker::new(TakeAsk {
    root,
    keepers: &nothing_kept,
    delete: &delete,
    remove: false,
  });

  assert!(counting.take(&chosen(root, "debug", &paths)).unwrap() > 0);
  assert!(left.exists() && paths.iter().all(|path| path.exists()));

  taker(root);

  assert!(!left.exists());
}
