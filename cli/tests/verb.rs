//! The binary's `run` and `status` verbs (docs/boundary.md, 「The verbs」), and its words: what only the
//! running binary shows, its output and its exit.

use std::path::Path;
use std::process::Stdio;

use bmo_testbed_core::call_runs::{CALL_VARIABLE, CallState, runs_of};
use bmo_testbed_core::placement::{LOADED_EXIT_CODE, LOADED_VARIABLE};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::{LockWait, take_lock};
use bmo_testbed_core::run::begun_log;
use bmo_testbed_core::turn::{
  Env, Lane, NOT_RUN_EXIT_CODE, SEAT_FREE_VARIABLE, SEATS_VARIABLE, TurnAsk, lane_width, machine_threads,
  process_env, take_turn,
};
use bmo_testbed_suite::test_server::{own_test_postgres, test_server_up};

use crate::stand::{
  NO_SERVER, PATIENCE, Ran, Running, checkout, ended, gone_harness, ran, testbed, until, without_server,
};

fn run_in(dir: &Path, args: &[&str]) -> Ran {
  ran(&mut testbed(dir, dir, args))
}

// The status with nobody holding either lane or the deployment line, the wide lane's waiting lines after it.
fn lanes(waiting: &[String]) -> Vec<String> {
  let said = &LANES.status;
  let env = process_env();
  let nobody = fill_marks(&said.holding, &[("who", &said.nobody)]);

  Lane::ALL
    .iter()
    .enumerate()
    .flat_map(|(at, lane)| {
      let width = lane_width(*lane, &env, machine_threads()).to_string();

      [fill_marks(&said.lane, &[("lane", lane.words()), ("width", &width)]), nobody.clone()]
        .into_iter()
        .chain(if at == 0 { waiting.to_vec() } else { Vec::new() })
    })
    .chain([said.deploy_line.clone(), nobody.clone()])
    .collect()
}

fn lines(text: &str) -> Vec<String> {
  text.lines().map(str::to_owned).collect()
}

// "runs the command after -- and ends on its result line, with the command's own code"
#[test]
fn the_command_after_the_dashes_runs_and_ends_on_its_result_line_with_its_own_code() {
  let dir = tempfile::tempdir().unwrap();
  let passed = run_in(dir.path(), &["run", "--", "sh", "-c", "echo ' 2 pass'"]);
  let failed = run_in(dir.path(), &["run", "--", "sh", "-c", "echo broke; exit 4"]);
  let run = &LANES.run;
  let opening = fill_marks(run.line.split("{seconds}").next().unwrap(), &[("verdict", &run.ok)]);
  let counts = fill_marks(&run.counts, &[("pass", "2"), ("fail", "0"), ("skip", "0")]);

  assert_eq!(passed.code, 0, "{}", passed.err);
  assert_eq!(passed.out.lines().count(), 1);
  assert!(passed.out.starts_with(&opening) && passed.out.contains(&counts), "{}", passed.out);
  assert_eq!(failed.code, 4);
  assert!(
    failed
      .out
      .contains(&format!("{}\n{}\n", run.failures, fill_marks(&run.failure, &[("line", "broke")]))),
    "{}",
    failed.out
  );
}

// "a run whose output is a file says its log there as the command starts"
#[test]
fn a_run_into_a_file_names_its_log_there_while_the_command_runs() {
  let dir = tempfile::tempdir().unwrap();
  let out = dir.path().join("out");
  let gate = "for turn in $(seq 12000); do [ -e gate ] && break; sleep 0.02; done";
  let file = std::fs::File::create(&out).unwrap();
  let mut command = testbed(dir.path(), dir.path(), &["run", "--", "sh", "-c", gate]);
  let run = command.stdout(file.try_clone().unwrap()).stderr(file).spawn().unwrap();
  let named = || {
    let text = std::fs::read_to_string(&out).unwrap();

    text.lines().filter_map(begun_log).collect::<Vec<_>>()
  };

  until("the run names its log", || !named().is_empty(), PATIENCE);
  assert!(named()[0].is_file(), "{:?}", named());
  std::fs::write(dir.path().join("gate"), "").unwrap();
  assert_eq!(ended(run).code, 0);
  assert_eq!(named().len(), 1);

  let json = dir.path().join("json");
  let mut command = testbed(dir.path(), dir.path(), &["run", "--json", "--", "true"]);
  let run = command.stdout(std::fs::File::create(&json).unwrap()).spawn().unwrap();

  assert_eq!(ended(run).code, 0);
  serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&json).unwrap()).unwrap();
}

// "says who holds the turn, and runs nothing where its harness goes away before the turn comes"
#[test]
fn the_status_says_who_holds_the_turn_and_nothing_runs_where_the_turn_does_not_come() {
  let dir = tempfile::tempdir().unwrap();

  assert_eq!(lines(&run_in(dir.path(), &["status"]).out), lanes(&[]));

  let holder = take_lock(
    &dir.path().join("testbed.lock"),
    5.0,
    LockWait {
      holder: r#"{"place":"place-3","checkout":"/repo","command":"the close","asked":0,"pid":0}"#
        .to_owned(),
      ..LockWait::default()
    },
  )
  .expect("a free lock is had");
  let queued = ran(
    testbed(dir.path(), dir.path(), &["run", "--", "sh", "-c", "exit 0"]).env("CLAUDE_PID", gone_harness()),
  );

  let not_run = fill_marks(&LANES.run.not_run, &[("turn", &LANES.settled.queued)]);

  assert_eq!(queued.code, i32::from(NOT_RUN_EXIT_CODE));
  assert!(queued.out.starts_with(not_run.split("{seconds}").next().unwrap()), "{}", queued.out);

  let who = ["place-3", "/repo", "the close"].join(&LANES.entry.joiner);
  let waiting = fill_marks(&LANES.status.waiting, &[("at", "1"), ("who", &who)]);

  assert_eq!(lines(&run_in(dir.path(), &["status"]).out), lanes(&[waiting]));

  drop(holder);
}

// "a waiter short of memory shows what it needs and what is free"
#[test]
fn the_status_says_why_a_waiter_waits_with_the_memory_it_needs_and_has_free() {
  let dir = tempfile::tempdir().unwrap();
  let gigabyte = 1_u64 << 30;
  let words = format!(
    r#"{{"checkout":"/repo","command":"the close","asked":0,"pid":0,"why":{{"reason":"memory","needed":{},"available":{},"remaining":{gigabyte}}}}}"#,
    8 * gigabyte,
    3 * gigabyte,
  );
  let holder = take_lock(
    &dir.path().join("testbed.lock"),
    5.0,
    LockWait {
      holder: words,
      ..LockWait::default()
    },
  )
  .expect("a free lock is had");
  let why = fill_marks(
    &LANES.status.why_memory,
    &[("needed", "8.0"), ("available", "3.0"), ("remaining", "1.0")],
  );
  let who = ["/repo", "the close"].join(&LANES.entry.joiner) + &why;
  let waiting = fill_marks(&LANES.status.waiting, &[("at", "1"), ("who", &who)]);
  let said = run_in(dir.path(), &["status"]).out;
  let json = run_in(dir.path(), &["status", "--json"]).out;

  assert_eq!(lines(&said), lanes(&[waiting]));
  let answer: serde_json::Value = serde_json::from_str(&json).unwrap();
  let why = &answer["queues"]["items"][0]["waiting"][0]["waitingFor"];

  assert_eq!(
    (why["reason"].as_str(), why["neededBytes"].as_u64()),
    (Some("memory"), Some(8 * gigabyte))
  );

  drop(holder);
}

// "a holding it: line for each seat held, naming its holder", and in JSON `holders`, one for each seat held,
// with `holder` the first of them
#[test]
fn the_status_names_the_holder_of_each_seat_held() {
  let dir = tempfile::tempdir().unwrap();
  let seat = |command: &str| {
    take_turn(&TurnAsk {
      command: command.to_owned(),
      invocation: None,
      lane: Lane::Wide,
      say: &|_| {},
      path: Some(dir.path().join("testbed.lock")),
      env: Env::from([
        (SEATS_VARIABLE.to_owned(), "2".to_owned()),
        (SEAT_FREE_VARIABLE.to_owned(), "0".to_owned()),
        ("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned()),
      ]),
      checkout: "/repo".to_owned(),
      poll: None,
      notice_seconds: None,
    })
  };
  let (first, second) = (seat("a check"), seat("a build"));

  assert!(first.had() && second.had());

  let out = run_in(dir.path(), &["status"]).out;
  let holding = |command: &str| {
    let who = ["/repo", command].join(&LANES.entry.joiner);

    fill_marks(&LANES.status.holding, &[("who", &who)])
  };
  let wide: Vec<&str> = out.lines().skip(1).take(2).collect();

  assert!(wide[0].starts_with(&holding("a check")), "{out}");
  assert!(wide[1].starts_with(&holding("a build")), "{out}");

  let json: serde_json::Value =
    serde_json::from_str(&run_in(dir.path(), &["status", "--json"]).out).expect("the status reads as JSON");
  let lane = &json["queues"]["items"][0];
  let commands: Vec<&str> = lane["holders"]
    .as_array()
    .unwrap()
    .iter()
    .map(|one| one["command"].as_str().unwrap())
    .collect();

  assert_eq!(commands, ["a check", "a build"]);
  assert_eq!(lane["holder"], lane["holders"][0]);
}

// "prints nothing and exits 0 where this machine takes a run of its wide lane now: a seat free, nobody waiting
// for one, and the machine not loaded; else it prints one line saying why, ending with 1 where every seat is
// held or waited for and 3 where the machine is loaded"
#[test]
fn the_status_says_by_its_code_whether_the_machine_takes_a_wide_run_and_why_not() {
  let dir = tempfile::tempdir().unwrap();
  let asked = |seats: &str, share: &str| {
    let mut command = testbed(dir.path(), dir.path(), &["status", "--free"]);

    ran(
      command
        .env(SEATS_VARIABLE, seats)
        .env(SEAT_FREE_VARIABLE, "0")
        .env(LOADED_VARIABLE, share),
    )
  };
  let free = |seats: &str| asked(seats, "1000000");
  let idle = free("2");
  let loaded = asked("2", "0");
  let loaded_head = LANES.placed.loaded.split("{load}").next().unwrap();

  assert_eq!(loaded.code, i32::from(LOADED_EXIT_CODE), "{}", loaded.err);
  assert!(loaded.out.starts_with(loaded_head) && loaded.out.lines().count() == 1, "{}", loaded.out);

  assert_eq!((idle.code, idle.out.as_str()), (0, ""), "{}", idle.err);

  let held = take_turn(&TurnAsk {
    command: "a check".to_owned(),
    invocation: None,
    lane: Lane::Wide,
    say: &|_| {},
    path: Some(dir.path().join("testbed.lock")),
    env: Env::from([
      (SEATS_VARIABLE.to_owned(), "2".to_owned()),
      (SEAT_FREE_VARIABLE.to_owned(), "0".to_owned()),
      ("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned()),
    ]),
    checkout: "/repo".to_owned(),
    poll: None,
    notice_seconds: None,
  });

  assert!(held.had());
  assert_eq!(free("2").code, 0, "one of two seats is still free");

  let full = free("1");

  assert_eq!(
    (full.code, full.out.trim_end()),
    (1, LANES.placed.seats_taken.as_str()),
    "the one seat is held"
  );
}

// "prints the close line of the repository it is run in, and none outside one"
#[test]
fn the_status_prints_the_close_line_of_the_repository_it_is_run_in() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let inside = ran(&mut testbed(&repo, dir.path(), &["status"]));
  let json: serde_json::Value =
    serde_json::from_str(&ran(&mut testbed(&repo, dir.path(), &["status", "--json"])).out)
      .expect("the status reads as JSON");
  let outside: serde_json::Value =
    serde_json::from_str(&run_in(dir.path(), &["status", "--json"]).out).expect("the status reads as JSON");

  assert!(inside.out.contains(&LANES.status.close_line), "{}", inside.out);
  assert_eq!(json["closeLine"], serde_json::json!({ "holder": null, "checking": [], "waiting": [] }));
  assert_eq!(json["queues"]["items"][0]["name"], "wide");
  assert_eq!(json["queues"]["items"][1]["name"], "narrow");
  assert!(json["queues"]["items"][0]["waiting"].is_array());
  assert!(outside["closeLine"].is_null());
}

// "words that do not read name the one thing wrong and end with 2; asking for the usage ends with 0"
#[test]
fn words_that_do_not_read_are_refused_and_the_usage_is_printed_on_asking() {
  let dir = tempfile::tempdir().unwrap();

  for words in [
    &["run"][..],
    &["run", "sh", "-c", "true"],
    &["run", "--fast", "--", "true"],
    &["run", "--guard"],
    &["walk"],
    &[],
  ] {
    let refused = run_in(dir.path(), words);

    assert_eq!(refused.code, 2, "{words:?}: {}", refused.err);
    assert!(refused.out.is_empty() || words.is_empty(), "{words:?}: {}", refused.out);
  }

  let unknown = run_in(dir.path(), &["run", "--adapter", "cobol", "--", "true"]);

  assert_eq!(unknown.code, 2);
  assert!(unknown.err.contains(&fill_marks(
    &LANES.verb.no_language,
    &[("name", "cobol"), ("names", "browser, bun, cargo, node, plain")]
  )));

  for words in [&["--help"][..], &["-h"], &["run", "--help"], &["status", "-h"], &["suite", "--help"]] {
    let usage = run_in(dir.path(), words);

    assert_eq!(usage.code, 0, "{words:?}: {}", usage.err);
    assert!(usage.out.starts_with("usage: bmo-testbed"), "{words:?}: {}", usage.out);
  }
}

// "`HOME` ... read only by the acts that keep a place under it"; "the binary refuses to start where neither
// `BMO_DATA_DIR` nor `HOME` names a data root": a run and the status, reading the data root alone, need no home.
#[test]
fn a_verb_reading_the_data_root_alone_runs_without_a_home_and_none_runs_without_a_data_root() {
  let dir = tempfile::tempdir().unwrap();
  let status = ran(
    testbed(dir.path(), dir.path(), &["status"])
      .env_remove("HOME")
      .env_remove("XDG_CONFIG_HOME"),
  );
  let run = ran(
    testbed(dir.path(), dir.path(), &["run", "--", "sh", "-c", "echo ' 1 pass'"])
      .env_remove("HOME")
      .env_remove("XDG_CONFIG_HOME"),
  );

  assert_eq!(status.code, 0, "{}", status.err);
  assert_eq!(run.code, 0, "{}", run.err);

  let refused = ran(
    testbed(dir.path(), dir.path(), &["status"])
      .env_remove("HOME")
      .env_remove("BMO_DATA_DIR"),
  );

  assert_eq!(refused.code, i32::from(bmo_testbed_core::verb::REFUSED_EXIT_CODE));
  assert!(refused.err.contains("BMO_DATA_DIR") && refused.err.contains("HOME"), "{}", refused.err);
  assert!(refused.out.is_empty(), "{}", refused.out);
}

// "`run` hands the command it starts the address of the suite's own server, and keeps the caller's own"
#[test]
fn a_run_hands_its_command_the_test_server_unless_the_caller_names_one() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n[test.database]\n");
  // Stood up here: the command's own environment reaches no service manager.
  test_server_up().unwrap();

  let handed = |named: Option<&str>| {
    let words = ["run", "--", "sh", "-c", "printf %s \"$BMO_TEST_POSTGRES\" > handed"];
    let mut command = testbed(&repo, dir.path(), &words);

    match named {
      Some(address) => command.env("BMO_TEST_POSTGRES", address),
      None => command.env_remove("BMO_TEST_POSTGRES"),
    };

    let run = ran(&mut command);

    assert_eq!(run.code, 0, "{}", run.err);
    std::fs::read_to_string(repo.join("handed")).unwrap()
  };
  let named = "postgres:///bmo_test?host=/nowhere";

  assert_eq!(handed(None), own_test_postgres());
  assert_eq!(handed(Some(named)), named);
}

#[test]
fn a_step_and_a_cargo_test_whose_server_does_not_stand_start_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n[test.database]\n");
  std::fs::create_dir_all(repo.join("src")).unwrap();
  std::fs::write(
    repo.join("Cargo.toml"),
    "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
  )
  .unwrap();
  std::fs::write(repo.join("src/lib.rs"), "").unwrap();

  for words in [
    &["step", "--name", "one", "--dir", ".", "--database", "--", "sh", "-c", "echo > ran"][..],
    &["cargo", "test"],
  ] {
    let mut command = testbed(&repo, dir.path(), words);
    let done = ran(without_server(&mut command, dir.path()));

    assert_eq!(done.code, i32::from(NOT_RUN_EXIT_CODE), "{words:?}: {}", done.err);
    assert!(done.err.contains(NO_SERVER), "{words:?}: {}", done.err);
    assert!(!done.err.contains("Compiling"), "{}", done.err);
  }

  assert!(!repo.join("ran").exists());
}

// A step run for a caller that keeps its long tests tells each on a line of its own as it is heard of.
#[test]
fn a_step_asked_to_tell_its_long_tests_says_them_on_standard_error() {
  let dir = tempfile::tempdir().unwrap();
  let line = "echo 'test a::slow has been running for over 60 seconds'; sleep 0.5";
  let done = crate::stand::ran(&mut crate::stand::testbed(
    dir.path(),
    dir.path(),
    &[
      "step",
      "--name",
      "t",
      "--dir",
      ".",
      "--env=BMO_TESTBED_TELL_RUNS=1",
      "--",
      "sh",
      "-c",
      line,
    ],
  ));
  let told = done.err.lines().find_map(bmo_testbed_core::witness::marker_of).expect("a told line");

  assert_eq!(done.code, 0, "{}", done.err);
  assert_eq!(told.long_tests[0].name, "a::slow");
}

// A run killed while it waits its turn never started; one killed after its command began did.
#[test]
fn a_call_s_run_killed_in_line_reads_never_started_and_one_killed_running_reads_started() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path();
  let under = |id: &str, line: &str| {
    let mut command = testbed(data, data, &["run", "--", "sh", "-c", line]);

    Running(
      command
        .env(CALL_VARIABLE, id)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap(),
    )
  };
  let states = |id: &str| runs_of(data, id).iter().map(|run| run.state).collect::<Vec<_>>();
  let holder = take_lock(
    &data.join("testbed.lock"),
    5.0,
    LockWait {
      holder: r#"{"place":"place-3","checkout":"/repo","command":"the close","asked":0,"pid":0}"#
        .to_owned(),
      ..LockWait::default()
    },
  )
  .expect("a free lock is had");
  let mut waiting = under("waiting", "exit 0");

  until("the run stands in line", || states("waiting") == [CallState::Waiting], PATIENCE);
  waiting.kill().unwrap();
  waiting.wait().unwrap();
  assert_eq!(states("waiting"), [CallState::NeverStarted]);
  drop(holder);

  // The command outlives the killed testbed, and ends on the gate or with the test's folder.
  let line = "touch began; until [ -e gate ] || [ ! -e began ]; do sleep 0.02; done";
  let mut running = under("running", line);

  until("the command began", || data.join("began").exists(), PATIENCE);
  running.kill().unwrap();
  running.wait().unwrap();
  std::fs::write(data.join("gate"), "").unwrap();
  assert_eq!(states("running"), [CallState::Started]);
}
