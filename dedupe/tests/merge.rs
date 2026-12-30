//! The merge of one pair, with programs that write, replace or delete while it runs.

use crate::stand::PATIENCE;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::Path;
use std::time::Instant;

use bmo_testbed_dedupe::merge::{Merged, Step, Watch, merge};
use bmo_testbed_dedupe::read::Pace;

use crate::stand::{Ground, body, ino, mode, names, replace, side};

fn run(ground: &Ground, keeper: &Path, loser: &Path, watch: &mut Watch<'_>) -> Merged {
  let lost = side(loser);
  let names = [loser.to_owned()];

  merge(side(keeper), lost.id, &names, &ground.index, &mut Pace::new(None), watch).unwrap()
}

fn pair(ground: &Ground) -> (std::path::PathBuf, std::path::PathBuf) {
  (ground.file("one/a", &body(1)), ground.file("two/b", &body(1)))
}

const MERGED: Merged = Merged {
  names: 1,
  freed: true,
};

#[test]
fn a_merged_pair_shares_a_file_with_no_write_bit_that_each_name_can_leave() {
  let ground = Ground::new();
  let (keeper, loser) = pair(&ground);

  assert_eq!(run(&ground, &keeper, &loser, &mut |_, _| {}), MERGED);
  assert_eq!(ino(&keeper), ino(&loser));
  assert_eq!(mode(&loser), 0o444);
  assert!(OpenOptions::new().write(true).open(&loser).is_err());

  replace(&loser, &body(2));
  assert_eq!(std::fs::read(&keeper).unwrap(), body(1));

  std::fs::remove_file(&loser).unwrap();
  assert_eq!(std::fs::read(&keeper).unwrap(), body(1));
  assert!(ground.temporaries().is_empty());
}

#[test]
fn files_of_one_size_and_other_bytes_are_not_merged() {
  let ground = Ground::new();
  let keeper = ground.file("a", &body(1));
  let loser = ground.file("b", &body(2));

  assert_eq!(run(&ground, &keeper, &loser, &mut |_, _| {}), Merged::default());
  assert_ne!(ino(&keeper), ino(&loser));
  assert_eq!(mode(&keeper), 0o664);
}

#[test]
fn a_file_open_for_writing_is_passed_over() {
  let ground = Ground::new();
  let (keeper, loser) = pair(&ground);
  let held = OpenOptions::new().write(true).open(&loser).unwrap();

  assert_eq!(run(&ground, &keeper, &loser, &mut |_, _| {}), Merged::default());

  drop(held);
  assert_ne!(ino(&keeper), ino(&loser));
}

#[test]
fn what_a_program_writes_during_a_merge_stays_in_its_own_file() {
  for at in [Step::Leased, Step::Linked, Step::Exchanged] {
    let ground = Ground::new();
    let (keeper, loser) = pair(&ground);
    let mut writer = None;
    let merged = run(&ground, &keeper, &loser, &mut |step, holds| {
      if step != at {
        return;
      }

      // After the exchange the name holds the keeper, which no open may write: the writer is then one
      // that had resolved the name before, standing on the loser through the temporary name.
      let path = match step {
        Step::Exchanged => ground.temporaries().remove(0),
        Step::Leased | Step::Linked => loser.clone(),
      };

      writer = Some(std::thread::spawn(move || {
        // Blocked until the merge gives the lease back.
        let mut file = OpenOptions::new().write(true).open(path).unwrap();

        file.write_all(b"written").unwrap();
      }));

      let deadline = Instant::now() + PATIENCE;

      while holds() {
        assert!(Instant::now() < deadline, "the writer never broke a lease");
        std::thread::yield_now();
      }
    });

    writer.unwrap().join().unwrap();

    assert_eq!(merged, Merged::default(), "{at:?}");
    assert_ne!(ino(&keeper), ino(&loser), "{at:?}");
    assert!(std::fs::read(&loser).unwrap().starts_with(b"written"), "{at:?}");
    assert_eq!(std::fs::read(&keeper).unwrap(), body(1), "{at:?}");
    assert_eq!(mode(&keeper), 0o664, "{at:?}");
    assert!(ground.temporaries().is_empty(), "{at:?}");
  }
}

#[test]
fn a_name_replaced_or_deleted_during_a_merge_is_neither_overwritten_nor_brought_back() {
  for at in [Step::Linked, Step::Exchanged] {
    for deleted in [false, true] {
      let ground = Ground::new();
      let (keeper, loser) = pair(&ground);
      let merged = run(&ground, &keeper, &loser, &mut |step, _| {
        if step == at {
          if deleted {
            std::fs::remove_file(&loser).unwrap();
          } else {
            replace(&loser, b"newer");
          }
        }
      });
      // Past the exchange the merge had already taken the old file off this name.
      let case = format!("{at:?} deleted={deleted}");

      assert_eq!(merged.names, usize::from(at == Step::Exchanged), "{case}");

      if deleted {
        assert!(!loser.exists(), "{case}");
      } else {
        assert_eq!(std::fs::read(&loser).unwrap(), b"newer", "{case}");
      }

      assert_eq!(std::fs::read(&keeper).unwrap(), body(1), "{case}");
      assert!(ground.temporaries().is_empty(), "{case}");
    }
  }
}

#[test]
fn what_a_run_cut_short_left_standing_is_taken_down_by_the_next() {
  for at in [Step::Linked, Step::Exchanged] {
    let ground = Ground::new();
    let (keeper, loser) = pair(&ground);
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      run(&ground, &keeper, &loser, &mut |step, _| assert_ne!(step, at, "cut here"))
    }));

    assert!(cut.is_err());
    assert_eq!(ground.temporaries().len(), 1);

    ground.run(&ground.plan(Vec::new(), &[]));

    assert!(ground.temporaries().is_empty(), "{at:?}");
    assert_eq!(std::fs::read(&loser).unwrap(), body(1), "{at:?}");
    assert_ne!(ino(&keeper), ino(&loser), "{at:?}");
    assert_eq!((names(&keeper), names(&loser)), (1, 1), "{at:?}");

    // Its sets hold nothing, so the mode comes back with the first run that sees the file.
    ground.run_at(&ground.everything(), std::time::SystemTime::now(), false);
    assert_eq!(mode(&keeper), 0o664, "{at:?}");
  }
}
