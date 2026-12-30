use std::path::Path;
use std::process::Command;

use bmo_testbed_core::leftovers::sweep;
use bmo_testbed_core::logs::logs_dir;
use bmo_testbed_core::process::{TIED_VARIABLE, TiedMark};

use crate::stand::TakenDown;

// A process carrying `mark`, ended with the test however it goes.
fn carrying(mark: &str) -> TakenDown {
  TakenDown(Command::new("sleep").arg("600").env(TIED_VARIABLE, mark).spawn().unwrap())
}

fn ended(process: &mut TakenDown) -> bool {
  process.0.try_wait().unwrap().is_some()
}

/// The mark of a tied run whose `placed` has ended.
pub(crate) fn gone_placed(data_root: &Path) -> String {
  let placed = TakenDown(Command::new("sleep").arg("600").spawn().unwrap());

  TiedMark::of(i64::from(placed.0.id()), data_root).unwrap().words()
}

#[test]
fn a_sweep_ends_what_a_gone_placed_of_its_data_root_left_and_logs_it() {
  let dir = tempfile::tempdir().unwrap();
  let other = tempfile::tempdir().unwrap();
  let standing = TiedMark::of(i64::from(std::process::id()), dir.path()).unwrap().words();
  let mut left = carrying(&gone_placed(dir.path()));
  let mut waited_for = carrying(&standing);
  let mut elsewhere = carrying(&gone_placed(other.path()));

  sweep(dir.path());

  assert!(ended(&mut left), "what the gone run left was ended");
  assert!(!ended(&mut waited_for), "a run whose placed stands is left");
  assert!(!ended(&mut elsewhere), "another data root's is left");

  let logs: Vec<String> = std::fs::read_dir(logs_dir(dir.path()))
    .unwrap()
    .flatten()
    .filter(|entry| entry.file_name().to_string_lossy().contains("-leftover-"))
    .map(|entry| std::fs::read_to_string(entry.path()).unwrap())
    .collect();

  assert_eq!(logs.len(), 1, "{logs:?}");
  assert!(logs[0].contains(&format!("pid {}, ", left.0.id())), "{}", logs[0]);
  assert!(logs[0].contains("sleep 600"), "{}", logs[0]);
}
