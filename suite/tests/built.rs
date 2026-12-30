use std::fs::File;
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_suite::built::{kind, record, stands};
use bmo_testbed_suite::prune::DAY_MS;

const KIND: &str = "build:debug";

// A unit's fingerprint directory with a file in it.
fn unit(target: &Path, at: u8) -> PathBuf {
  let dir = target.join(format!("debug/.fingerprint/sample-{at:016x}"));

  std::fs::create_dir_all(&dir).unwrap();
  File::create(dir.join("lib-sample")).unwrap();
  dir
}

#[test]
fn a_mark_that_is_old_or_whose_units_are_gone_reads_as_no_build() {
  let dir = tempfile::tempdir().unwrap();
  let target = dir.path();
  let units: Vec<PathBuf> = (0..10).map(|at| unit(target, at)).collect();
  let now = now_ms();

  record(target, KIND, now);
  assert!(stands(target, KIND, now));
  assert!(!stands(target, "check:debug", now));
  assert!(!stands(target, KIND, now + (PRUNE.older_than_days + 1) * DAY_MS));

  for gone in &units[..2] {
    std::fs::remove_dir_all(gone).unwrap();
  }

  assert!(stands(target, KIND, now));
  std::fs::remove_dir_all(&units[2]).unwrap();
  assert!(!stands(target, KIND, now));
}

#[test]
fn a_kind_names_what_is_left_built_and_where() {
  let of = |line: &str| kind(&line.split(' ').map(str::to_owned).collect::<Vec<_>>(), None);

  assert_eq!(of("clippy --workspace").as_deref(), Some("check:debug"));
  assert_eq!(of("test --release -q").as_deref(), Some("build:release"));
  assert_eq!(of("fmt --check"), None);
}
