//! A turn's wait and run (docs/testbed.md, 「The result」): kept by repository and command however short it was.

use std::path::Path;

use bmo_testbed_core::turn::{Env, Lane, SEAT_FREE_VARIABLE, TurnAsk, take_turn};
use bmo_testbed_core::turn_runs::TurnRuns;

fn checkout(dir: &Path, name: &str) -> String {
  let root = dir.join(name);

  std::fs::create_dir_all(&root).unwrap();
  std::fs::write(root.join("testbed.toml"), "testbed = 0\nname = \"sample\"\n").unwrap();
  root.to_string_lossy().into_owned()
}

#[test]
fn a_turn_too_short_to_be_measured_is_kept_and_another_checkout_of_its_repository_reads_it() {
  let dir = tempfile::tempdir().unwrap();
  let env = Env::from([
    ("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned()),
    (SEAT_FREE_VARIABLE.to_owned(), "0".to_owned()),
  ]);

  let turn = take_turn(&TurnAsk {
    command: "a check".to_owned(),
    lane: Lane::Wide,
    say: &|_| {},
    path: Some(dir.path().join("testbed.lock")),
    env: env.clone(),
    checkout: checkout(dir.path(), "one"),
    poll: None,
    notice_seconds: None,
  });

  assert!(turn.had());
  drop(turn);

  let runs = TurnRuns::of(&env, &checkout(dir.path(), "two"), "a check").unwrap().runs();

  assert_eq!(runs.len(), 1);
  assert!(runs[0].ran_seconds < 3.0, "{runs:?}");
  assert!(!runs[0].short);
}
