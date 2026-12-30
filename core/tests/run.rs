//! One command run in the machine's turn and read into the testbed's one result (docs/testbed.md, 「The
//! result」).

use std::path::{Path, PathBuf};

use bmo_testbed_core::file_runs::FileRecords;
use bmo_testbed_core::languages::{LANGUAGES, Language, PLAIN, Tally};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::{LockWait, take_lock};
use bmo_testbed_core::run::{RunAsk, TestbedResult, run_in_testbed};
use bmo_testbed_core::silence::{HUNG_EXIT_CODE, Silence};
use bmo_testbed_core::turn::{Env, Lane, NOT_RUN_EXIT_CODE, Race, TurnAsk, read_queue};
use bmo_testbed_core::witness::Unwitnessed;

use crate::stand::{gone_harness, retried, short};

fn quiet(_: &str) {}

fn ask<'a>(dir: &Path, command: &[&str], languages: &'a [&'static dyn Language]) -> RunAsk<'a> {
  let command: Vec<String> = command.iter().map(|word| (*word).to_owned()).collect();

  RunAsk {
    handed: &|_, _| Ok(Vec::new()),
    language: PLAIN,
    languages,
    log_dir: dir.join("logs"),
    cwd: dir.to_path_buf(),
    turn: TurnAsk {
      command: command.join(" "),
      invocation: None,
      lane: Lane::Wide,
      say: &quiet,
      path: Some(dir.join("testbed.lock")),
      env: Env::from([("BMO_DATA_DIR".to_owned(), dir.to_string_lossy().into_owned())]),
      checkout: dir.to_string_lossy().into_owned(),
      poll: None,
      notice_seconds: None,
    },
    command,
    witness: &Unwitnessed,
    silence: Silence::default(),
    begun: None,
  }
}

fn run(ask: &RunAsk<'_>) -> TestbedResult {
  run_in_testbed(ask, &Race::default()).expect("the command runs")
}

// The result line as the policy words it, the run's own seconds and log filled in.
fn line(result: &TestbedResult, verdict: &str, counts: &str) -> String {
  let log: PathBuf = result.log.clone().unwrap_or_default();

  fill_marks(
    &LANES.run.line,
    &[
      ("verdict", verdict),
      ("seconds", &result.seconds.round().to_string()),
      ("waited", &result.waited_seconds.round().to_string()),
      ("language", result.language),
      ("counts", counts),
      ("log", &log.to_string_lossy()),
    ],
  )
}

// "a run is handed its runners' per-test limit: the folder's declared one, else the policy's"
#[test]
fn a_run_is_handed_the_per_test_limit_of_its_folder() {
  let handed = |declaration: Option<&str>| {
    let dir = tempfile::tempdir().unwrap();

    if let Some(text) = declaration {
      std::fs::write(dir.path().join("testbed.toml"), text).unwrap();
    }

    let result = run(&ask(dir.path(), &["sh", "-c", "echo \"limit $BUN_OPTIONS\""], &LANGUAGES));
    let log = std::fs::read_to_string(result.log.unwrap()).unwrap();

    log.lines().find_map(|line| line.strip_prefix("limit ")).map(str::to_owned)
  };

  assert_eq!(handed(None).as_deref(), Some("--timeout=120000"));
  assert_eq!(
    handed(Some("testbed = 0\n\n[test]\ntest_timeout_seconds = 7\n")).as_deref(),
    Some("--timeout=7000")
  );
}

// "keeps the whole output in its log and ends on one line with the counts every language read"
#[test]
fn a_run_keeps_its_whole_output_in_its_log_and_ends_on_one_line_with_the_counts_every_language_read() {
  let dir = tempfile::tempdir().unwrap();
  let result = run(&ask(
    dir.path(),
    &["sh", "-c", "echo ' 3 pass'; echo ' 1 fail'; echo '(fail) adds'; exit 1"],
    &LANGUAGES,
  ));

  assert!(result.ran && !result.ok);
  assert_eq!((result.language, result.code), (PLAIN.name(), Some(1)));
  assert_eq!(
    result.tally,
    Some(Tally {
      pass: 3,
      fail: 1,
      skip: 0
    })
  );
  assert_eq!(result.failures, ["adds"]);
  assert!(std::fs::read_to_string(result.log.as_ref().unwrap()).unwrap().contains("(fail) adds"));

  let counts = fill_marks(&LANES.run.counts, &[("pass", "3"), ("fail", "1"), ("skip", "0")]);

  assert_eq!(result.line(), line(&result, &LANES.run.failed, &counts));
  assert_eq!(result.exit_code(), 1);
}

// "says a build's exit code where no language found counts, and the last lines where nothing named a failure"
#[test]
fn a_build_says_its_exit_code_and_the_last_lines_where_nothing_named_a_failure() {
  let dir = tempfile::tempdir().unwrap();
  let passed = run(&ask(dir.path(), &["sh", "-c", "echo built"], &LANGUAGES));
  let failed = run(&ask(dir.path(), &["sh", "-c", "echo first; echo broke; exit 3"], &LANGUAGES));

  assert_eq!(
    passed.line(),
    line(&passed, &LANES.run.ok, &fill_marks(&LANES.run.exit, &[("code", "0")]))
  );
  assert_eq!(passed.exit_code(), 0);
  assert_eq!(failed.failures, ["first", "broke"]);
  assert_eq!(failed.exit_code(), 3);
}

// "a command that keeps writing runs until it ends, however long that takes"
#[test]
fn a_command_runs_until_it_ends() {
  let dir = tempfile::tempdir().unwrap();
  let result = run(&ask(dir.path(), &["sh", "-c", "sleep 1 & wait"], &[]));

  assert!(result.ran && result.ok);
  assert!(result.seconds >= 1.0);
}

// "a command holding a lane's turn that writes nothing for the limit is ended as hung, and the turn passes on":
// the run fails with the hung code, the line naming it first under the result and last in its log.
#[test]
fn a_run_that_writes_nothing_for_the_limit_is_ended_as_hung_and_lets_the_turn_go() {
  retried(short().limit, "the command wrote before the limit", |limit| {
    let dir = tempfile::tempdir().unwrap();
    let mut asked = ask(dir.path(), &["sh", "-c", "echo once; sleep 600"], &LANGUAGES);

    asked.silence = Silence { limit, ..short() };

    let result = run(&asked);
    let log = std::fs::read_to_string(result.log.as_ref().unwrap()).unwrap();

    if log.lines().next() != Some("once") {
      return false;
    }

    let hung = &result.failures[0];

    assert!(result.ran && !result.ok);
    assert_eq!((result.code, result.exit_code()), (Some(i32::from(HUNG_EXIT_CODE)), HUNG_EXIT_CODE));
    assert!(hung.contains("sh -c echo once; sleep 600"), "{hung}");
    assert!(hung.contains(&*result.log.as_ref().unwrap().to_string_lossy()), "{hung}");
    assert_eq!(log.lines().last(), Some(hung.as_str()));
    assert_eq!(read_queue(&dir.path().join("testbed.lock")).holder(), None);
    true
  });
}

// "runs nothing where the harness it waits for goes away before the turn comes, and says so"
#[test]
fn nothing_runs_where_the_turn_does_not_come_and_it_says_so() {
  let dir = tempfile::tempdir().unwrap();
  let holder =
    take_lock(&dir.path().join("testbed.lock"), 5.0, LockWait::default()).expect("a free lock is had");
  let mut asked = ask(dir.path(), &["sh", "-c", "exit 0"], &[]);

  asked.turn.env.insert("CLAUDE_PID".to_owned(), gone_harness());
  asked.turn.notice_seconds = Some(0.05);

  let result = run(&asked);

  assert!(!result.ran);
  assert!(!dir.path().join("logs").exists());
  assert_eq!(result.line(), fill_marks(&LANES.run.not_run, &[("turn", &result.turn)]));
  // The seconds waited are whatever the machine took, so they are only read as a number.
  let (opening, rest) = LANES.settled.queued.split_once("{seconds}").unwrap();
  let waited = result.turn.strip_prefix(opening).expect("the line opens as the policy words it");
  let said = waited.trim_start_matches(|letter: char| letter.is_ascii_digit());

  assert!(said.len() < waited.len(), "{}", result.turn);
  assert!(said.starts_with(rest.split("{ahead}").next().unwrap()), "{}", result.turn);
  assert_eq!(result.exit_code(), NOT_RUN_EXIT_CODE);

  drop(holder);
}

// A stand-in `bun` in `dir`, which writes `report` where it is asked for one, says what ran and ends on 3.
fn fake_bun(dir: &Path, report: &str) -> String {
  use std::os::unix::fs::PermissionsExt as _;

  let bun = dir.join("bun");
  let write = if report.is_empty() {
    String::new()
  } else {
    format!(
      "for word; do case $word in --reporter-outfile=*) printf '%s' '{report}' > \"${{word#*=}}\";; esac; done\n"
    )
  };
  let script = format!("#!/bin/sh\n{write}echo ran\nexit 3\n");

  std::fs::write(&bun, script).unwrap();
  std::fs::set_permissions(&bun, std::fs::Permissions::from_mode(0o755)).unwrap();
  std::fs::write(dir.join("testbed.toml"), "testbed = 0\nname = \"sample\"\n").unwrap();
  std::fs::write(dir.join("a.test.ts"), "").unwrap();
  bun.to_string_lossy().into_owned()
}

#[test]
fn a_test_run_s_report_is_kept_by_file_and_a_run_that_writes_none_keeps_nothing() {
  let report = r#"<testsuites><testsuite file="a.test.ts" tests="1" failures="0" skipped="0" time="1.5"/></testsuites>"#;

  for (written, known) in [(report, Some(1.5)), ("", None)] {
    let dir = tempfile::tempdir().unwrap();
    let bun = fake_bun(dir.path(), written);
    let asked = ask(dir.path(), &[&bun, "test", "a.test.ts"], &LANGUAGES);
    let result = run(&asked);
    let records = FileRecords::of(&asked.turn.env, dir.path()).unwrap();

    assert_eq!(result.code, Some(3));
    assert_eq!(std::fs::read_to_string(result.log.as_ref().unwrap()).unwrap(), "ran\n");
    assert_eq!(records.known("a.test.ts").map(|file| file.seconds), known);
    assert_eq!(std::fs::read_dir(dir.path().join("testbed/reports")).unwrap().count(), 0);
  }
}

#[test]
fn a_test_command_whose_server_does_not_stand_is_not_started_while_any_other_runs() {
  let dir = tempfile::tempdir().unwrap();
  let down = |_: &Env, _: &Path| Err("no server here".to_owned());

  let mut tests = ask(dir.path(), &["cargo", "test"], &LANGUAGES);
  tests.handed = &down;

  let stopped = run(&tests);

  assert!(!stopped.ran && stopped.log.is_none());
  assert_eq!(stopped.exit_code(), NOT_RUN_EXIT_CODE);
  assert_eq!(stopped.line(), fill_marks(&LANES.run.server_down, &[("why", "no server here")]));

  let mut other = ask(dir.path(), &["sh", "-c", "true"], &LANGUAGES);
  other.handed = &down;

  let ran = run(&other);

  assert!(ran.ran && ran.ok);
}
