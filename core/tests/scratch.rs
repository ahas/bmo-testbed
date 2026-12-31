use std::fs::File;
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Command, Stdio};

use bmo_testbed_core::scratch::{SCRATCH_VARIABLE, sweep, test_variables};
use bmo_testbed_core::turn::{Env, Lane, lock_path};

// The kernel refuses a sync of a file under /proc/sys, so a sync that reaches it fails and one the library
// answers succeeds.
fn synced_by_the_kernel(library: &str, scratch: &str, how: &[&str]) -> bool {
  !Command::new("sync")
    .args(how)
    .arg("/proc/sys/kernel/ostype")
    .env("LD_PRELOAD", library)
    .env(SCRATCH_VARIABLE, scratch)
    .stderr(Stdio::null())
    .status()
    .unwrap()
    .success()
}

#[test]
fn only_a_file_in_the_scratch_folder_is_left_unsynced() {
  let handed: Env = test_variables(&Env::new()).into_iter().collect();
  let library = &handed["LD_PRELOAD"];
  let folder = std::fs::metadata(&handed[SCRATCH_VARIABLE]).unwrap();

  assert_eq!(folder.permissions().mode() & 0o7777, 0o1777);

  for how in [&[][..], &["-d"]] {
    assert!(!synced_by_the_kernel(library, "/proc/sys", how), "{how:?}");
    assert!(synced_by_the_kernel(library, "/proc/sy", how), "{how:?}");
    assert!(synced_by_the_kernel(library, &handed[SCRATCH_VARIABLE], how), "{how:?}");
  }
}

#[test]
fn a_sweep_takes_only_the_scratch_folders_nobody_holds() {
  let base = tempfile::tempdir().unwrap();
  let [left, held, other] = ["bmo-tb-00000001", "bmo-tb-00000002", "bmo-tb-notes"].map(|name| {
    let folder = base.path().join(name);
    std::fs::create_dir_all(folder.join("closed")).unwrap();
    std::fs::set_permissions(folder.join("closed"), std::fs::Permissions::from_mode(0o500)).unwrap();
    folder
  });
  let holder = File::open(&held).unwrap();
  holder.lock().unwrap();

  sweep(base.path());

  assert!(!left.exists());
  assert!(held.exists() && other.exists());

  for folder in [held, other] {
    std::fs::set_permissions(folder.join("closed"), std::fs::Permissions::from_mode(0o700)).unwrap();
  }
}

#[test]
fn the_lane_lock_is_the_same_inside_a_test_run_as_outside_it() {
  let env = |pairs: &[(&str, &str)]| -> Env {
    pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
  };
  let inside = [("TMPDIR", "/s"), (SCRATCH_VARIABLE, "/s"), ("BMO_TESTBED_TMPDIR", "/machine")];
  let own = [("TMPDIR", "/own"), (SCRATCH_VARIABLE, "/s"), ("BMO_TESTBED_TMPDIR", "/machine")];
  let outside = lock_path(&env(&[("TMPDIR", "/machine")]), Lane::Wide);

  assert_eq!(lock_path(&env(&inside), Lane::Wide), outside);
  assert_eq!(lock_path(&env(&own), Lane::Wide), lock_path(&env(&[("TMPDIR", "/own")]), Lane::Wide));
}
