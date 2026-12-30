//! A turn's wait and run (docs/testbed.md, 「The result」): kept by repository and command however short it was.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::turn::{Env, Lane, SEAT_FREE_VARIABLE, TurnAsk, take_turn};
use bmo_testbed_core::turn_runs::{TurnRun, TurnRuns};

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

  let asked_at = Instant::now();
  let turn = take_turn(&TurnAsk {
    command: "a check".to_owned(),
    invocation: None,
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
  assert!(runs[0].ran_seconds <= asked_at.elapsed().as_secs_f64(), "{runs:?}");
  assert!(!runs[0].short);
}

#[test]
fn the_same_command_keeps_its_runs_apart_by_folder_and_checkouts_share_each_folder_s() {
  let dir = tempfile::tempdir().unwrap();
  let env = Env::from([("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned())]);
  let folder = |name: &str, under: &str| {
    let root = checkout(dir.path(), name);

    assert!(Command::new("git").args(["init", "-q", &root]).status().unwrap().success());
    std::fs::create_dir_all(Path::new(&root).join(under)).unwrap();
    Path::new(&root).join(under).to_string_lossy().into_owned()
  };
  let kept = |folder: &str| TurnRuns::of(&env, folder, "a check").unwrap().runs().len();

  TurnRuns::of(&env, &folder("one", "web"), "a check").unwrap().keep(TurnRun {
    waited_seconds: 0.0,
    ran_seconds: 1.0,
    short: false,
    ended: 0,
    ..TurnRun::default()
  });

  assert_eq!(kept(&folder("two", "web")), 1);
  assert_eq!(kept(&folder("two", "tool")), 0);
  assert_eq!(kept(&folder("two", "")), 0);
}

#[test]
fn another_machines_turns_and_builds_from_nothing_crowd_out_none_of_this_machines() {
  let dir = tempfile::tempdir().unwrap();
  let checkout = dir.path().join("web");

  std::fs::create_dir_all(&checkout).unwrap();

  let env = Env::from([("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned())]);
  let runs = TurnRuns::of(&env, &checkout.to_string_lossy(), "a check").unwrap();
  let kept = |machine: Option<&str>, cold: bool| TurnRun {
    machine: machine.map(str::to_owned),
    cold: Some(cold),
    ..TurnRun::default()
  };

  runs.keep(kept(None, false));

  for _ in 0..LANES.memory_gate.kept_peaks * 2 {
    runs.keep(kept(Some("other"), false));
    runs.keep(kept(None, true));
  }

  assert!(runs.every_run().contains(&kept(None, false)));
  assert_eq!(runs.every_run().len(), LANES.memory_gate.kept_peaks * 2 + 1);
  assert!(runs.runs().iter().all(|run| run.machine.is_none()));
}
