//! The runners' seats this machine counts, and how a run is split over them.

use std::sync::Barrier;
use std::sync::atomic::{AtomicU64, Ordering};

use bmo_testbed_cli::placement::runners::{Seats, shares, splits, words_for_runner};
use bmo_testbed_core::turn_runs::TurnRun;

use super::*;

// "several runs taking seats at once never hold more together than the limit"
#[test]
fn runs_taking_seats_at_once_hold_no_more_than_the_limit_together() {
  let dir = tempfile::tempdir().unwrap();
  let (held, most) = (AtomicU64::new(0), AtomicU64::new(0));
  let start = Barrier::new(8);

  std::thread::scope(|scope| {
    for _ in 0..8 {
      scope.spawn(|| {
        start.wait();

        for _ in 0..50 {
          if let Some(seats) = Seats::take(dir.path(), 5, 3) {
            let now = held.fetch_add(seats.count(), Ordering::SeqCst) + seats.count();

            most.fetch_max(now, Ordering::SeqCst);
            held.fetch_sub(seats.count(), Ordering::SeqCst);
          }
        }
      });
    }
  });

  assert!(most.load(Ordering::SeqCst) <= 5);

  // A process another test is starting holds a lock's file for the moment before it becomes that program.
  until(
    "every seat is free again",
    || Seats::take(dir.path(), 5, 9).is_some_and(|seats| seats.count() == 5),
    std::time::Duration::from_secs(30),
  );

  let all = Seats::take(dir.path(), 5, 9).unwrap();

  assert_eq!((all.count(), Seats::held(dir.path(), 5)), (5, 5));
  assert!(Seats::take(dir.path(), 5, 1).is_none());
}

// "the shares are the past time over the target a share, within the most; a command that runs no tests and one
// with no past are one"
#[test]
fn only_the_testbed_s_own_tests_split_and_by_their_past_time() {
  let past = |seconds: f64| TurnRun {
    waited_seconds: 0.0,
    ran_seconds: seconds,
    short: false,
    ended: 0,
  };
  let words = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();

  assert_eq!((shares(&[]), shares(&[past(130.0)]), shares(&[past(100_000.0)])), (1, 3, 8));

  for split in ["bmo-testbed cargo test", "bmo-testbed step --name=a --dir=. -- bmo-testbed suite"] {
    assert!(splits(&words(split)), "{split}");
  }

  for whole in [
    "bmo-testbed cargo clippy",
    "bmo-testbed cargo test --doc",
    "bmo-testbed step --name=a --dir=. -- cargo test",
    "bmo-testbed run -- sh -c true",
  ] {
    assert!(!splits(&words(whole)), "{whole}");
  }
}

// "the share a runner hands reaches the command a step runs"
#[test]
fn the_share_reaches_the_command_inside_a_step() {
  let dir = tempfile::tempdir().unwrap();

  checkout(dir.path(), "");

  let done = ran(
    testbed(
      dir.path(),
      dir.path(),
      &["step", "--name=a", "--dir=.", "--", "sh", "-c", "echo share=$BMO_TESTBED_SHARE"],
    )
    .env("BMO_TESTBED_SHARE", "2/3"),
  );

  assert!(done.out.contains("share=2/3"), "{}{}", done.out, done.err);
}

// "a check's step names this machine's testbed by its path; a runner is handed it by name, and any other path
// of the home keeps the run here"
#[test]
fn a_check_s_test_step_is_split_and_names_no_path_of_this_machine() {
  let home = std::path::Path::new("/home/one");
  let step = |last: &str| {
    [
      "bmo-testbed",
      "step",
      "--name=cargo test",
      "--dir=.",
      "--",
      "/home/one/bin/bmo-testbed",
      "cargo",
      "test",
      last,
    ]
    .map(str::to_owned)
  };
  let words = words_for_runner(&step("--locked"), home).unwrap();

  assert_eq!(words[5], "bmo-testbed");
  assert!(splits(&words));
  assert_eq!(words_for_runner(&step("--manifest-path=/home/one/x"), home), None);
}
