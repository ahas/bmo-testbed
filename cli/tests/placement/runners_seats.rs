//! The runners' seats this machine counts, and how a run is split over them.

use std::sync::Barrier;
use std::sync::atomic::{AtomicU64, Ordering};

use bmo_testbed_cli::placement::runners::{Seats, mean_seconds, names_a_path, shares, splits, trees};
use bmo_testbed_core::turn_runs::TurnRun;

use std::cell::RefCell;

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
  let all = RefCell::new(None);

  until(
    "every seat is free again",
    || {
      // What a short take held is let go before the next ask.
      all.replace(None);
      all.replace(Seats::take(dir.path(), 5, 9));
      all.borrow().as_ref().is_some_and(|seats| seats.count() == 5)
    },
    std::time::Duration::from_secs(30),
  );

  let all = all.into_inner().unwrap();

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
    ..TurnRun::default()
  };
  let words = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();

  assert_eq!((shares(None), shares(mean_seconds(&[past(130.0)])), shares(Some(100_000.0))), (1, 3, 8));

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

// "a command naming an absolute path, its own checkout's among them, never goes to the runners"
#[test]
fn a_command_naming_a_path_of_this_machine_is_known() {
  let dir = tempfile::tempdir().unwrap();
  let top = std::fs::canonicalize(dir.path()).unwrap();
  let home = std::path::Path::new("/srv/one");
  let named = |last: String| {
    let words = ["bmo-testbed", "cargo", "test", &last].map(str::to_owned);

    names_a_path(&words, &top, home)
  };

  assert!(named(format!("--manifest-path={}/Cargo.toml", top.display())));
  assert!(named("--manifest-path=/srv/one/x".to_owned()));
  assert!(named("--target-dir=/var/x".to_owned()));
  assert!(!named("--locked".to_owned()));
}

// "a sibling tree is placed where the checkout names it, whatever a link there points to"
#[test]
fn a_linked_sibling_tree_is_placed_by_the_path_it_is_named_by() {
  let dir = tempfile::tempdir().unwrap();
  let root = std::fs::canonicalize(dir.path()).unwrap();
  let (kept, work) = (root.join("kept/lib"), root.join("work/services/main"));

  checkout(&kept, "testbed = 0\n");
  checkout(&work, "testbed = 0\n\n[test]\nsibling_trees = [\"../../base/lib\"]\n");
  std::fs::create_dir_all(root.join("work/base")).unwrap();
  std::os::unix::fs::symlink(&kept, root.join("work/base/lib")).unwrap();

  for repo in [&kept, &work] {
    git(repo, &["remote", "add", "origin", "https://github.com/one/open.git"]);
  }

  let placed: Vec<(std::path::PathBuf, String)> =
    trees(&work, &root).unwrap().into_iter().map(|tree| (tree.top, tree.at)).collect();

  assert_eq!(placed, [(work, "services/main".to_owned()), (kept, "base/lib".to_owned())]);
}
