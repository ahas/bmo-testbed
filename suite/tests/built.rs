use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_suite::built::{kind, lasted, record, seconds};
use bmo_testbed_suite::prune::DAY_MS;

const KIND: &str = "build:debug";

// A unit's fingerprint directory, its file written `after` the run's start.
fn unit(target: &Path, at: u8, started: SystemTime, after: u64) -> PathBuf {
  let dir = target.join(format!("debug/.fingerprint/sample-{at:016x}"));

  std::fs::create_dir_all(&dir).unwrap();
  File::create(dir.join("lib-sample"))
    .unwrap()
    .set_modified(started + Duration::from_secs(after))
    .unwrap();
  dir
}

#[test]
fn the_longest_build_stands_and_what_ran_after_the_last_unit_is_left_out() {
  let dir = tempfile::tempdir().unwrap();
  let target = dir.path();
  // The run ends long after its last unit was written, as one whose tests ran on.
  let started = SystemTime::now() - Duration::from_secs(1000);

  unit(target, 1, started, 40);
  unit(target, 2, started, 90);
  assert_eq!(lasted(target, KIND, started), 90);
  record(target, KIND, 90, now_ms());

  let again = started + Duration::from_secs(500);

  unit(target, 2, again, 5);
  record(target, KIND, lasted(target, KIND, again), now_ms());
  assert_eq!(seconds(target, KIND, now_ms()), Some(90));
  assert_eq!(seconds(target, "check:debug", now_ms()), None);
}

#[test]
fn a_mark_that_is_old_or_whose_units_are_gone_reads_as_no_build() {
  let dir = tempfile::tempdir().unwrap();
  let target = dir.path();
  let started = SystemTime::now() - Duration::from_secs(100);
  let units: Vec<PathBuf> = (0..10).map(|at| unit(target, at, started, 60)).collect();
  let now = now_ms();

  record(target, KIND, lasted(target, KIND, started), now);
  assert_eq!(seconds(target, KIND, now + (PRUNE.older_than_days + 1) * DAY_MS), None);

  for gone in &units[..2] {
    std::fs::remove_dir_all(gone).unwrap();
  }

  assert_eq!(seconds(target, KIND, now), Some(60));
  std::fs::remove_dir_all(&units[2]).unwrap();
  assert_eq!(seconds(target, KIND, now), None);
}

#[test]
fn a_kind_names_what_is_left_built_and_where() {
  let of = |line: &str| kind(&line.split(' ').map(str::to_owned).collect::<Vec<_>>(), None);

  assert_eq!(of("clippy --workspace").as_deref(), Some("check:debug"));
  assert_eq!(of("test --release -q").as_deref(), Some("build:release"));
  assert_eq!(of("fmt --check"), None);
}
