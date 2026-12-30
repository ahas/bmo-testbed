use std::path::Path;
use std::process::Command;
use std::time::Duration;

use bmo_testbed_core::leftovers::sweep;
use bmo_testbed_core::logs::logs_dir;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::{Ending, TIED_VARIABLE, TiedMark};

use crate::stand::{TakenDown, until};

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

  sweep(dir.path(), &Ending::default());

  assert!(ended(&mut left), "what the gone run left was ended");
  assert!(!ended(&mut waited_for), "a run whose placed stands is left");
  assert!(!ended(&mut elsewhere), "another data root's is left");

  let logs = leftover_logs(dir.path());

  assert_eq!(logs.len(), 1, "{logs:?}");
  assert!(logs[0].contains(&format!("pid {}, ", left.0.id())), "{}", logs[0]);
  assert!(logs[0].contains("sleep 600"), "{}", logs[0]);
}

fn leftover_logs(data_root: &Path) -> Vec<String> {
  std::fs::read_dir(logs_dir(data_root))
    .unwrap()
    .flatten()
    .filter(|entry| entry.file_name().to_string_lossy().contains("-leftover-"))
    .map(|entry| std::fs::read_to_string(entry.path()).unwrap())
    .collect()
}

fn lose_the_kill(pid: i64, sent: i32) {
  if sent != libc::SIGKILL {
    // SAFETY: a signal to a process this test started.
    unsafe { libc::kill(pid as i32, sent) };
  }
}

// The log of one sweep, its grace short, of a process that takes the TERM and goes on, and whether it ended.
fn swept_deaf(send: fn(i64, i32)) -> (String, bool) {
  let dir = tempfile::tempdir().unwrap();
  let ready = dir.path().join("ready");
  let line = format!("trap '' TERM; : > {}; exec sleep 600", ready.display());
  let mut deaf = TakenDown(
    Command::new("sh")
      .args(["-c", &line])
      .env(TIED_VARIABLE, gone_placed(dir.path()))
      .spawn()
      .unwrap(),
  );

  until("the TERM is ignored", || ready.exists());
  sweep(
    dir.path(),
    &Ending {
      grace: Duration::from_millis(200),
      send,
    },
  );

  let logs = leftover_logs(dir.path());

  assert_eq!(logs.len(), 1, "{logs:?}");
  (logs[0].clone(), ended(&mut deaf))
}

#[test]
fn a_process_that_outlives_the_term_is_killed_and_logged_as_killed() {
  let kill = Ending::default().send;
  let (log, gone) = swept_deaf(kill);

  assert!(gone);
  assert!(log.contains(&format!("({})", LANES.leftover.kill)), "{log}");
}

#[test]
fn a_process_the_kill_does_not_end_is_logged_as_still_standing() {
  let (log, gone) = swept_deaf(lose_the_kill);

  assert!(!gone);
  assert!(log.contains(&format!("({})", LANES.leftover.standing)), "{log}");
}
