//! A run while it lasts on the placed machine: standing in its lane here, running once the far side says its turn
//! came, that line read and not passed on, a run whose environment sets a variable its declaration names as this
//! machine's kept here, and the `placed` verb there passing its command's output on, telling its own holder while
//! it comes and ending it whole once it falls silent for the declared limit; and a caller keeping its place in the
//! line there.

use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Child, Stdio};
use std::thread::JoinHandle;
use std::time::Instant;

use bmo_testbed_cli::placement::{Raced, Sending};
use bmo_testbed_core::call_runs::{CALL_VARIABLE, CallState, runs_of, stand};
use bmo_testbed_core::queue::queue_tickets;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  Race, SEATS_VARIABLE, Side, TurnAsk, read_queue, take_turn, take_turn_moving,
};

use super::*;
use crate::stand::{in_own_step_fence, own_group};
use bmo_testbed_core::fence::user_bus_refusal;
use bmo_testbed_core::process::user_bus;

// "a caller at the front or standing next here stands the same on the placed machine"
#[test]
fn a_caller_keeps_its_place_in_the_line_on_the_placed_machine() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  // A stand-in that, as `ssh` does, hands the far side none of the caller's variables but those its line sets.
  let unhanded =
    SSH.replace("exec sh -c", "unset BMO_TESTBED_FRONT BMO_TESTBED_NEXT BMO_TESTBED_AHEAD; exec sh -c");

  install(&unhanded, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  let probe = r#"test "$BMO_TESTBED_FRONT" = 1 && exit 10; test "$BMO_TESTBED_NEXT" = 1 && exit 11; test "$BMO_TESTBED_AHEAD" = 1 && exit 13; exit 12"#;
  let args = ["run", "--adapter", "plain", "--", "sh", "-c", probe];
  let in_place = |variable: Option<&str>| {
    // A command known to be short stays on this machine, so each run is one never seen.
    let _ = std::fs::remove_dir_all(dir.join("testbed/turn-runs"));

    let mut command = testbed(&repo, &dir, &args);

    command.env("HOME", &dir).env_remove("BMO_TESTBED_PLACEMENT");

    if let Some(variable) = variable {
      command.env(variable, "1");
    }

    ran(&mut command)
  };

  let front = in_place(Some("BMO_TESTBED_FRONT"));
  let next = in_place(Some("BMO_TESTBED_NEXT"));
  let neither = in_place(None);

  assert_eq!(front.code, 10, "{}\n{}", front.out, front.err);
  assert_eq!(next.code, 11, "{}\n{}", next.out, next.err);
  assert_eq!(neither.code, 12, "{}\n{}", neither.out, neither.err);

  let told = ran(testbed(&repo, &dir, &["ahead", "--checkout", "."]).env("HOME", &dir));

  assert_eq!(told.code, 0, "{}\n{}", told.out, told.err);

  let listed = in_place(None);

  assert_eq!(listed.code, 13, "{}\n{}", listed.out, listed.err);
}

// "a run whose environment sets a variable its checkout's declaration names in `[runner] local_variables` is
// never placed, said on a line naming the variable"; "a run started in a checkout holding a file its declaration
// names in `[runner] local_files` is never placed, said on a line naming the file"
#[test]
fn a_run_holding_what_its_declaration_names_as_this_machines_stays_here() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(
    &repo,
    "testbed = 0\n\n[runner]\nlocal_variables = [\"CONSOLE_URL\"]\nlocal_files = [\".env.local\"]\n",
  );

  let run = || {
    let mut command = testbed(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 6"]);

    command.env("HOME", &dir);
    command
  };
  let kept_here = |here: Ran, named: &str| {
    assert_eq!(here.code, 6, "{}\n{}", here.out, here.err);
    assert!(here.err.contains(&fill_marks(&LANES.placed.kept, &[("named", named)])), "{}", here.err);
    assert!(!dir.join("bench").exists());
  };

  kept_here(ran(run().env("CONSOLE_URL", "http://127.0.0.1:1")), "CONSOLE_URL");

  std::fs::write(repo.join(".env.local"), "SERVICE_URL=http://127.0.0.1:1\n").unwrap();
  kept_here(ran(&mut run()), ".env.local");
}

// "while a run placed on the machine lasts it stands in its lane here, and the line saying its turn there came is
// not passed on"
#[test]
fn a_run_placed_on_the_machine_stands_in_its_lane_here_while_it_lasts() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let seen = dir.join("seen.json");
  // The run there reads what this machine names it by while it runs: the far side shares this lock here.
  let copy = format!("cat {}/testbed.lock.placed/* > {}", dir.display(), seen.display());

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", &copy]);
  let stood: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(&seen).expect("the run there ran")).unwrap();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(stood["machine"], "machine-2");
  assert_eq!(stood["checkout"], repo.to_string_lossy().as_ref());
  assert_eq!(stood["command"], format!("sh -c {copy}"));
  assert!(!done.err.contains(&LANES.placed.turn_came), "{}", done.err);
  assert!(done.err.lines().all(|line| begun_log(line).is_none()), "{}", done.err);

  let env =
    Env::from([("BMO_TESTBED_LOCK".to_owned(), dir.join("testbed.lock").to_string_lossy().into_owned())]);

  assert!(read_placed(&lock_path(&env, Lane::Wide)).is_empty(), "it goes as the run ends");
}

// Whether any process of the machine has the path in its arguments.
fn named_by_a_process(path: &str) -> bool {
  std::fs::read_dir("/proc").unwrap().filter_map(Result::ok).any(|entry| {
    std::fs::read(entry.path().join("cmdline"))
      .is_ok_and(|words| String::from_utf8_lossy(&words).contains(path))
  })
}

// "a run placed on the machine whose output is a file says there a log of this machine that fills while it
// runs": a wait on that file meets the ready line, the copy ends as the whole log, and what followed it goes.
#[test]
fn a_placed_run_into_a_file_fills_a_copy_of_its_log_here_while_it_runs() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let gate = dir.join("gate");
  let out = dir.join("out");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  let script = format!(
    "echo ready at the port; for turn in $(seq 4800); do [ -e {} ] && break; sleep 0.05; done; echo done",
    gate.display()
  );
  let file = std::fs::File::create(&out).unwrap();
  let mut run = testbed(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", &script])
    .env("HOME", &dir)
    .env_remove("BMO_TESTBED_PLACEMENT")
    .stdout(file.try_clone().unwrap())
    .stderr(file)
    .spawn()
    .unwrap();
  let named = || std::fs::read_to_string(&out).unwrap().lines().find_map(begun_log);

  until("the start line stands", || named().is_some(), PATIENCE);

  let copy = named().unwrap();
  let waited = on_machine(
    &repo,
    &dir,
    &[
      "wait",
      "log",
      &out.display().to_string(),
      "--for",
      "ready at",
      "--timeout",
      &PATIENCE.as_secs().to_string(),
    ],
  );
  let alive = run.try_wait().unwrap().is_none();

  std::fs::write(&gate, "").unwrap();

  let code = run.wait().unwrap().code();

  assert_eq!(waited.code, 0, "{}", waited.out);
  assert!(alive, "the run ended before the wait answered");
  assert!(copy.starts_with(dir.join("testbed/placed/machine-2")), "{}", copy.display());
  assert!(waited.out.contains(&copy.display().to_string()), "{}", waited.out);
  assert_eq!(code, Some(0));

  let far = dir.join("testbed").join(copy.file_name().unwrap()).display().to_string();

  assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&far).unwrap());
  assert!(!std::fs::read_to_string(&out).unwrap().contains(&far));
  until("nothing follows the log there", || !named_by_a_process(&far), PATIENCE);
}

// "the placed run is running here once the far side says its turn there came"
#[test]
fn the_placed_run_is_running_once_the_far_side_says_its_turn_came() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let placement = released(&dir, None, None);
  let env =
    Env::from([("BMO_TESTBED_LOCK".to_owned(), dir.join("testbed.lock").to_string_lossy().into_owned())]);
  let command = vec!["cargo".to_owned(), "test".to_owned()];
  let placed = PlacedRun::stand(
    &PlaceAsk {
      asked: Instant::now(),
      command: &command,
      adapter: None,
      lane: Lane::Wide,
      programs: &[],
      cwd: dir.clone(),
      env: &env,
      turn: None,
      invocation: None,
      begun: None,
      build: None,
    },
    &dir,
    "machine-2",
  );
  let bench = ReadyBench {
    hold: None,
    path: dir.to_string_lossy().into_owned(),
    checkouts: Vec::new(),
    heads: Vec::new(),
    within: String::new(),
    from: Vec::new(),
    stood: vec![],
    close: false,
  };
  // A stand-in `ssh` whose far side says its turn came and ends, whatever line it is handed.
  install(
    &format!("#!/bin/sh\necho \"{}\" >&2\nexit 4\n", LANES.placed.turn_came),
    &dir.join("ssh"),
  );

  let wide = lock_path(&env, Lane::Wide);

  assert_eq!(read_placed(&wide)[0].entry.since, None);
  assert_eq!(placement.run(&bench, &command, false, Some(&placed), &Default::default()), 4);
  assert!(read_placed(&wide)[0].entry.since.is_some());
}

// "a command that writes nothing for the bench's silence limit is ended whole and the verb exits 124 with the
// hung line": the declared limit of a second, the command's output passed on as it came, and what it left
// standing gone with it.
#[test]
fn the_placed_verb_ends_a_command_silent_for_the_declared_limit_whole() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let left = dir.join("left");
  let line = format!("echo once; echo said >&2; sleep 600 & echo $! > {}; wait", left.display());
  let mut limit = 1;
  // A command ended before it said its first word and named its sleep never got to fall silent, so it is run
  // again under twice the limit.
  let done = loop {
    checkout(&repo, &format!("testbed = 0\n\n[test]\nsilence_seconds = {limit}\n"));

    let done = ran(&mut testbed(&repo, &dir, &["placed", "--", "sh", "-c", &line]));

    if (done.out == "once\n" && left.exists()) || limit * 2 > PATIENCE.as_secs() {
      break done;
    }

    limit *= 2;
    std::fs::remove_dir_all(&repo).unwrap();
  };
  let hung = fill_marks(
    &LANES.silence.hung,
    &[
      ("command", &format!("sh -c {line}")),
      ("output", &LANES.silence.piped),
      ("seconds", &limit.to_string()),
      ("standing", &fill_marks(&LANES.silence.standing, &[("processes", "sleep 600")])),
    ],
  );
  let pid: i64 = std::fs::read_to_string(&left).unwrap().trim().parse().unwrap();

  assert_eq!(done.code, 124, "{}\n{}", done.out, done.err);
  assert_eq!(done.out, "once\n");
  assert_eq!(done.err, format!("said\n{hung}\n"));
  assert!(!process_alive(pid));
}

// "a run tied to its caller ends there once the caller is gone": the `placed` verb, tied, keeps running what it runs
// while its standard input stays open, and ends it, with every process below it, once that input ends.
#[test]
fn a_tied_placed_run_ends_what_it_runs_once_its_standard_input_ends() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let left = dir.join("left");
  let line = format!("sleep 600 & echo $! > {}.part && mv {0}.part {0}; wait", left.display());

  checkout(&repo, "testbed = 0\n");

  let mut child = testbed(&repo, &dir, &["placed", "--tied", "--", "sh", "-c", &line])
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .expect("the binary starts");
  let ended = |child: &mut std::process::Child, within: Duration| {
    let until = std::time::Instant::now() + within;

    loop {
      if let Some(status) = child.try_wait().unwrap() {
        return Some(status);
      }

      if std::time::Instant::now() >= until {
        return None;
      }

      std::thread::sleep(Duration::from_millis(50));
    }
  };
  until("the command under the run", || left.exists(), PATIENCE);

  let pid: i64 = std::fs::read_to_string(&left).map_or(0, |said| said.trim().parse().unwrap_or(0));
  let held_open = ended(&mut child, Duration::from_secs(1));

  drop(child.stdin.take());

  let after_input = ended(&mut child, PATIENCE);

  if after_input.is_none() {
    let _ = child.kill();
    let _ = child.wait();
  }

  let below_left = process_alive(pid);

  if below_left {
    let _ = std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status();
  }

  assert!(pid > 0, "the command started under the run");
  assert!(held_open.is_none(), "the run went on while its input stayed open");
  assert!(after_input.is_some_and(|status| !status.success()), "{after_input:?}");
  assert!(!below_left, "the process below the run was ended with it");
}

// A script that takes the TERM and goes on, under a `run` that does not: it is gone, and the seat free, by the
// time the tied run has ended.
#[test]
fn a_tied_placed_run_leaves_nothing_of_a_script_that_takes_the_term_and_goes_on() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let left = dir.join("left");
  let script = format!(
    "trap : TERM; echo $$ > {0}.part && mv {0}.part {0}; while :; do sleep 0.1; done",
    left.display()
  );
  let testbed_path = env!("CARGO_BIN_EXE_bmo-testbed");

  checkout(&repo, "testbed = 0\n");

  let args = [
    "placed",
    "--tied",
    "--",
    testbed_path,
    "run",
    "--adapter",
    "plain",
    "--",
    "sh",
    "-c",
    &script,
  ];
  let mut child = testbed(&repo, &dir, &args)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .expect("the binary starts");

  until("the script runs", || left.exists(), PATIENCE);

  let pid: i64 = std::fs::read_to_string(&left).unwrap().trim().parse().unwrap();

  drop(child.stdin.take());
  ended(&mut child);

  // Looked at once, as the run ends: waiting here would hide a script ended late.
  let script_left = process_alive(pid);
  let seats_held = read_queue(&wide_line(&dir)).holders.len();

  if script_left {
    // SAFETY: the script this test started, ended so that a failing run leaves nothing.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
  }

  assert!(!script_left, "the script outlived the run");
  assert_eq!(seats_held, 0);
}

#[test]
fn a_tied_placed_run_ends_once_its_caller_says_no_more_that_it_waits() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let left = dir.join("left");
  let line = format!("sleep 600 & echo $! > {0}.part && mv {0}.part {0}; wait", left.display());

  checkout(&repo, "testbed = 0\n");

  let mut child = testbed(&repo, &dir, &["placed", "--tied", "--", "sh", "-c", &line])
    .env(GAP_VARIABLE, "2000")
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .expect("the binary starts");

  until("the script runs", || left.exists(), PATIENCE);

  let pid: i64 = std::fs::read_to_string(&left).unwrap().trim().parse().unwrap();

  // Said for longer than the gap in all, each time well within it.
  let began = std::time::Instant::now();

  while began.elapsed() < Duration::from_secs(3) {
    writeln!(child.stdin.as_mut().unwrap(), "{}", LANES.placed.alive).unwrap();
    std::thread::sleep(Duration::from_millis(100));
  }

  assert!(child.try_wait().unwrap().is_none(), "a caller still heard keeps its run");

  // The input stays open and silent.
  let status = ended(&mut child);

  assert!(!status.success(), "{status:?}");
  assert!(!process_alive(pid), "the script outlived the run");
}

// A caller that never says it still waits is not timed, so one of an older release keeps its run.
#[test]
fn a_tied_placed_run_never_told_its_caller_waits_is_not_timed() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");

  checkout(&repo, "testbed = 0\n");

  let mut child = testbed(&repo, &dir, &["placed", "--tied", "--go", "--", "sh", "-c", "sleep 2; exit 7"])
    .env(GAP_VARIABLE, "200")
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .expect("the binary starts");

  writeln!(child.stdin.as_mut().unwrap(), "{}", LANES.placed.go).unwrap();

  assert_eq!(ended(&mut child).code(), Some(7));
}

// Output kept back is passed on by whoever waits on the run: a reader that stalls there must not silence the tie.
#[test]
fn a_run_whose_output_is_slow_to_take_is_still_heard_to_wait() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (mut placement, bench, _) = racing(&dir);
  let ssh = std::fs::read_to_string(dir.join("ssh")).unwrap();

  install(
    &ssh.replace("\nexec sh -c", "\nexport BMO_TESTBED_PLACED_GAP_MS=2000\nexec sh -c"),
    &dir.join("ssh"),
  );
  checkout(Path::new(&bench.path), "testbed = 0\n\n[test]\nsetup = [\"echo set up\"]\n");
  placement.beat = Duration::from_millis(200);

  let stalled = std::sync::atomic::AtomicBool::new(false);
  let slow = |_: usize, _: &[u8]| {
    if !stalled.swap(true, std::sync::atomic::Ordering::SeqCst) {
      std::thread::sleep(Duration::from_secs(5));
    }
  };
  let sending = Sending {
    made: &|_, _, _| Err(bmo_testbed_core::turn::PlaceReason::Unreached),
    setup: true,
    stop: &Stop::default(),
    out: Some(&slow),
    answered: None,
  };
  let race = Race::default();
  let raced =
    placement.run_racing(&bench, &taking_a_turn("exit 0"), &sending, None, &Default::default(), (&race, 0));

  assert!(stalled.into_inner(), "the output was taken as the run went");
  assert!(matches!(raced, Raced::Ended(0)), "{raced:?}");
}

#[test]
fn a_placed_run_s_tie_says_its_caller_waits() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let heard = dir.join("heard");

  std::fs::create_dir_all(dir.join("read")).unwrap();
  // The first line of the tie is taken before the far side starts; bounded, so a silent tie fails the test.
  let taking = format!(
    "case \"$*\" in *' placed --tied'*) timeout 240 head -n 1 >> {} ;; esac\nexec sh -c",
    heard.display()
  );

  install(&SSH.replace("exec sh -c", &taking), &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 0"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(std::fs::read_to_string(&heard).unwrap(), format!("{}\n", LANES.placed.alive));

  // A read of the bench is waited for on a tie of its own.
  let (placement, bench, _) = racing(&dir.join("read"));
  let read_heard = dir.join("read-heard");
  let taking = format!("#!/bin/sh\ntimeout 240 head -n 1 > {}\n", read_heard.display());

  install(&taking, &dir.join("read/ssh"));

  assert!(placement.read(&bench, &["true".to_owned()]).is_some());
  assert_eq!(std::fs::read_to_string(&read_heard).unwrap(), format!("{}\n", LANES.placed.alive));
}

// "a command that computes without a word is working", and "what the `placed` verb hears without a byte passing
// it says over the connection": a command writing nothing, whose process under it spins past the declared limit of
// a second until the line saying it still works has counted past that limit, ends on its own code.
#[test]
fn the_placed_verb_keeps_a_working_command_and_says_it_works_over_the_connection() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let done = dir.join("done");
  // The spinner gives up with the test's folder, so a failing test leaves none behind.
  let line = format!(
    "sh -c 'while [ ! -e {} ] && [ -d {} ]; do :; done' & wait",
    done.display(),
    dir.display()
  );
  let working = LANES.silence.working.split("{seconds}").next().unwrap();
  let working = fill_marks(working, &[("command", &format!("sh -c {line}"))]);

  checkout(&repo, "testbed = 0\n\n[test]\nsilence_seconds = 1\n");

  let run = testbed(&repo, &dir, &["placed", "--", "sh", "-c", &line])
    .env(STANDING_VARIABLE, "200")
    .spawn()
    .expect("the binary starts");
  let ended = heard_out(run, "the line saying it still works past the limit", |heard| {
    let seconds = heard.strip_prefix(&working).map(|rest| {
      rest
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse::<u64>()
        .unwrap()
    });

    if seconds.is_some_and(|seconds| seconds >= 2) {
      std::fs::write(&done, "").unwrap();
    }
  });

  assert_eq!(ended.code, 0, "{}\n{}", ended.out, ended.err);
  assert!(done.exists(), "it never said it works past the limit: {}", ended.err);
}

// "the setup steps and the command pass their output on through pipes it counts": while the command writes, the
// file the verb's own holder handed it in `BMO_TESTBED_HEARD` is touched.
#[test]
fn the_placed_verb_tells_its_own_holder_while_its_command_writes() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let heard = dir.join("heard");
  let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(3600);

  checkout(&repo, "testbed = 0\n");
  std::fs::File::create(&heard).unwrap().set_modified(long_ago).unwrap();

  let done = ran(
    testbed(&repo, &dir, &["placed", "--", "sh", "-c", "echo written"]).env("BMO_TESTBED_HEARD", &heard),
  );

  assert_eq!((done.code, done.out.as_str()), (0, "written\n"), "{}", done.err);
  assert!(std::fs::metadata(&heard).unwrap().modified().unwrap() > long_ago);
}

// "the `PATH` they are handed is that folder ahead of the one the verb was started with"
#[test]
fn the_placed_verb_s_setup_and_command_find_the_running_testbed_ahead_of_another() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let other = dir.join("other");
  let in_setup = dir.join("in-setup");
  let setup = format!("command -v bmo-testbed > {}", in_setup.display());

  std::fs::create_dir_all(&other).unwrap();
  install("#!/bin/sh\n", &other.join("bmo-testbed"));
  checkout(&repo, &format!("testbed = 0\n\n[test]\nsetup = [{setup:?}]\n"));

  let done = ran(
    testbed(&repo, &dir, &["placed", "--setup", "--", "sh", "-c", "command -v bmo-testbed"])
      .env("PATH", format!("{}:/usr/bin:/bin", other.display())),
  );
  let running = std::fs::canonicalize(env!("CARGO_BIN_EXE_bmo-testbed")).unwrap();
  let found = |said: &str| std::fs::canonicalize(said.trim()).unwrap();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(found(&std::fs::read_to_string(&in_setup).unwrap()), running);
  assert_eq!(found(done.out.lines().last().unwrap()), running);
}

// A command the machine there does not have is named with that machine, by the name this one knows it by.
#[test]
fn a_command_missing_on_the_placed_machine_is_named_with_the_machine() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "no-such-mailer"]);
  let named = missing_lines(&done.out.replace("\n  ", "\n"));

  assert_eq!(done.code, 127, "{}\n{}", done.out, done.err);
  assert!(
    named.iter().any(|line| line.contains("machine-2") && line.contains("no-such-mailer")),
    "{}\n{}",
    done.out,
    done.err
  );
}

// A setup step that calls a command nobody has ends the placed run as not run, naming it and the machine.
#[test]
fn a_placed_setup_s_missing_command_is_named_with_the_machine() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");

  checkout(&repo, "testbed = 0\n\n[test]\nsetup = [\"no-such-mailer\"]\n");

  let done = ran(testbed(&repo, &dir, &["placed", "--setup", "--", "true"]).env(MACHINE_VARIABLE, "far"));

  assert_eq!(done.code, i32::from(NOT_RUN_EXIT_CODE), "{}\n{}", done.out, done.err);
  assert!(
    done.err.lines().any(|line| {
      let named = missing_lines(line.trim_start());

      named.iter().any(|line| line.contains("far") && line.contains("no-such-mailer"))
    }),
    "{}",
    done.err
  );
}

// A `placed --tied --go` run of a command taking its own turn, which writes `marker` as it runs, started and
// read until it says its turn came; its standard error is read to the end by the thread answered.
fn held_for_go(dir: &Path, declaration: &str, flags: &[&str]) -> (Child, JoinHandle<String>, PathBuf) {
  let repo = dir.join("repo");
  let marker = dir.join("marker");
  let line = format!("echo ran >> {}", marker.display());
  let testbed_path = env!("CARGO_BIN_EXE_bmo-testbed");
  let mut args = vec!["placed", "--tied", "--go"];

  args.extend(flags);
  args.extend(["--", testbed_path, "run", "--adapter", "plain", "--", "sh", "-c", &line]);
  checkout(&repo, declaration);

  let mut child = testbed(&repo, dir, &args)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .spawn()
    .expect("the binary starts");
  let mut errors = BufReader::new(child.stderr.take().unwrap());
  let (came, turn_came) = std::sync::mpsc::channel();
  let said = std::thread::spawn(move || {
    let mut said = String::new();
    let mut line = String::new();

    while errors.read_line(&mut line).unwrap() > 0 {
      if line.trim_end() == LANES.placed.turn_came {
        let _ = came.send(());
      }

      said.push_str(&line);
      line.clear();
    }

    said
  });

  turn_came.recv_timeout(PATIENCE).expect("the turn there came");
  (child, said, marker)
}

fn ended(child: &mut Child) -> std::process::ExitStatus {
  let held = std::cell::RefCell::new(child);

  until("the placed run ends", || held.borrow_mut().try_wait().unwrap().is_some(), PATIENCE);
  held.into_inner().wait().unwrap()
}

fn wide_line(dir: &Path) -> PathBuf {
  let lock = dir.join("testbed.lock").to_string_lossy().into_owned();

  lock_path(&Env::from([("BMO_TESTBED_LOCK".to_owned(), lock)]), Lane::Wide)
}

// The setup takes a turn of its own, which is not the run's: the one turn said is the command's.
#[test]
fn a_placed_run_held_for_go_starts_its_command_only_once_told() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let setup = format!(
    "testbed = 0\n\n[test]\nsetup = [\"{} run --adapter plain -- true\"]\n",
    env!("CARGO_BIN_EXE_bmo-testbed")
  );
  let (mut child, said, marker) = held_for_go(&dir, &setup, &["--setup"]);

  assert_eq!(read_queue(&wide_line(&dir)).holders.len(), 1, "the seat is held");
  assert!(!marker.exists(), "nothing runs before go");

  writeln!(child.stdin.as_mut().unwrap(), "{}", LANES.placed.go).unwrap();

  let status = ended(&mut child);
  let said = said.join().unwrap();

  assert!(status.success(), "{said}");
  assert_eq!(std::fs::read_to_string(&marker).unwrap(), "ran\n");
  assert_eq!(said.matches(&LANES.placed.turn_came).count(), 1, "{said}");
}

#[test]
fn a_placed_run_whose_input_ends_before_go_never_runs_and_frees_its_seat() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (mut child, said, marker) = held_for_go(&dir, "testbed = 0\n", &[]);

  drop(child.stdin.take());

  let status = ended(&mut child);

  assert!(!status.success(), "{}", said.join().unwrap());
  assert!(!marker.exists());
  until("the seat is free", || read_queue(&wide_line(&dir)).holders.is_empty(), PATIENCE);
}

// The stand-in machine of a run sent to wait there too: its line, of one seat, and its records under `dir/far`.
fn racing(dir: &Path) -> (MachinePlacement, ReadyBench, PathBuf) {
  let far = dir.join("far-line");
  let repo = dir.join("repo");
  let mut placement = released(dir, None, None);

  std::fs::create_dir_all(&far).unwrap();
  install(
    &SSH.replace(
      "exec sh -c",
      &format!(
        "unset BMO_TESTBED_HELD BMO_TESTBED_PLACED BMO_TESTBED_SCOPE BMO_TESTBED_FRONT BMO_TESTBED_NEXT \
         BMO_TESTBED_AHEAD BMO_TESTBED_TIMES BMO_TESTBED_GO BMO_TESTBED_TIED BMO_TESTBED_PLACED_GAP_MS \
         CLAUDE_PID\n\
         export BMO_TESTBED_LOCK={0}/testbed.lock BMO_DATA_DIR={0} XDG_RUNTIME_DIR={0} BMO_TESTBED_SEATS=1 \
         BMO_TESTBED_SEAT_FREE_GB=0\nexec sh -c",
        far.display()
      ),
    ),
    &dir.join("ssh"),
  );
  placement.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();
  checkout(&repo, "testbed = 0\n");

  let bench = ReadyBench {
    hold: None,
    path: repo.to_string_lossy().into_owned(),
    checkouts: Vec::new(),
    heads: Vec::new(),
    within: String::new(),
    from: Vec::new(),
    stood: vec![],
    close: false,
  };

  (placement, bench, far.join("testbed.lock"))
}

fn taking_a_turn(line: &str) -> Vec<String> {
  [env!("CARGO_BIN_EXE_bmo-testbed"), "run", "--adapter", "plain", "--", "sh", "-c", line]
    .map(str::to_owned)
    .to_vec()
}

fn sent(placement: &MachinePlacement, bench: &ReadyBench, words: &[String], race: &Race) -> Raced {
  let sending = Sending {
    made: &|_, _, _| Err(bmo_testbed_core::turn::PlaceReason::Unreached),
    setup: true,
    stop: &Stop::default(),
    out: None,
    answered: None,
  };

  placement.run_racing(bench, words, &sending, None, &Default::default(), (race, 0))
}

#[test]
fn a_run_waiting_there_too_goes_once_its_seat_is_had_and_runs_there_once() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (placement, bench, _) = racing(&dir);
  let marker = dir.join("marker");
  let race = Race::default();
  let words = taking_a_turn(&format!("echo ran >> {}", marker.display()));

  assert_eq!(sent(&placement, &bench, &words, &race), Raced::Ended(0));
  assert_eq!(race.side(), Some(Side::There(0)));
  assert_eq!(std::fs::read_to_string(&marker).unwrap(), "ran\n");
}

#[test]
fn a_run_this_side_wins_first_is_let_go_there_without_running() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (placement, bench, far) = racing(&dir);
  let marker = dir.join("marker");
  let race = Race::default();
  let words = taking_a_turn(&format!("echo ran >> {}", marker.display()));
  // The one seat there held, so the run waits in the line there.
  let holder = take_turn(&TurnAsk {
    command: "a holder there".to_owned(),
    invocation: None,
    lane: Lane::Wide,
    say: &|_| {},
    path: Some(far.clone()),
    env: Env::from([
      (SEATS_VARIABLE.to_owned(), "1".to_owned()),
      ("BMO_DATA_DIR".to_owned(), far.parent().unwrap().to_string_lossy().into_owned()),
    ]),
    checkout: "/checkout".to_owned(),
    poll: None,
    notice_seconds: None,
  });

  std::thread::scope(|scope| {
    let run = scope.spawn(|| sent(&placement, &bench, &words, &race));

    until("the run waits there", || queue_tickets(&far).len() == 2, PATIENCE);
    assert!(race.claim(Side::Here));
    assert_eq!(run.join().unwrap(), Raced::Stayed);
  });
  until("its ticket there is gone", || read_queue(&far).waiting.is_empty(), PATIENCE);
  drop(holder);

  assert!(!marker.exists());
}

#[test]
fn a_run_that_ends_there_before_its_turn_is_still_run_here() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (placement, bench, _) = racing(&dir);
  let bench = ReadyBench {
    within: "nowhere".to_owned(),
    ..bench
  };
  let race = Race::default();

  assert_eq!(sent(&placement, &bench, &taking_a_turn("true"), &race), Raced::Stayed);
  assert_eq!(race.side(), None);

  let here = TurnAsk {
    command: "a check here".to_owned(),
    invocation: None,
    lane: Lane::Wide,
    say: &|_| {},
    path: Some(dir.join("testbed.lock")),
    env: Env::from([("BMO_DATA_DIR".to_owned(), dir.to_string_lossy().into_owned())]),
    checkout: "/checkout".to_owned(),
    poll: None,
    notice_seconds: None,
  };

  assert!(take_turn_moving(&here, &Stop::default(), &race).had());
  assert_eq!(race.side(), Some(Side::Here));
}

#[test]
fn a_connection_broken_after_go_hands_the_run_back() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (placement, bench, _) = racing(&dir);

  // 255 is `ssh`'s own code for a connection broken under a run.
  assert_eq!(sent(&placement, &bench, &taking_a_turn("exit 255"), &Race::default()), Raced::Broken);
}

#[test]
fn a_run_stopped_while_it_waits_on_a_tie_that_hangs_comes_back() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (placement, bench, _) = racing(&dir);

  let started = dir.join("started");

  install(&format!("#!/bin/sh\n: > '{}'\nsleep 600\n", started.display()), &dir.join("ssh"));
  // The tie that hangs is ended after the grace, the policy's here.
  let placement = MachinePlacement {
    grace: Duration::from_secs(1),
    ..placement
  };

  let stop = Stop::default();
  let sending = Sending {
    made: &|_, _, _| Err(bmo_testbed_core::turn::PlaceReason::Unreached),
    setup: true,
    stop: &stop,
    out: None,
    answered: None,
  };
  let race = Race::default();
  let began = std::time::Instant::now();
  let went = std::thread::scope(|scope| {
    scope.spawn(|| {
      until("the tie to hang", || started.exists(), PATIENCE);
      stop.raise();
    });
    placement.run_racing(&bench, &[], &sending, None, &Default::default(), (&race, 0))
  });

  assert_eq!(went, Raced::Stayed);
  assert!(began.elapsed() < PATIENCE, "{:?}", began.elapsed());
}

#[test]
fn a_placed_setup_step_runs_fenced_and_the_command_where_its_caller_stands() {
  if user_bus_refusal(&user_bus()).is_some() {
    return;
  }

  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let in_setup = dir.join("in-setup");
  let setup = format!("cat /proc/self/cgroup > {}", in_setup.display());

  checkout(&repo, &format!("testbed = 0\n\n[test]\nsetup = [{setup:?}]\n"));

  let done = ran(
    testbed(&repo, &dir, &["placed", "--setup", "--", "cat", "/proc/self/cgroup"])
      .envs(crate::consumers::bus()),
  );
  let recorded = std::fs::read_to_string(&in_setup).unwrap();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(in_own_step_fence(&recorded), "{recorded}");
  assert_eq!(done.out.lines().last().unwrap(), own_group().trim_end(), "{}", done.out);
}

#[test]
fn a_call_s_run_reads_started_once_it_is_told_to_go_there_and_not_while_it_waits() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (placement, bench, far) = racing(&dir);
  let marker = dir.join("marker");
  let words = taking_a_turn(&format!("echo ran >> {}", marker.display()));
  let env = |id: &str| {
    Env::from([
      ("BMO_DATA_DIR".to_owned(), dir.to_string_lossy().into_owned()),
      ("BMO_TESTBED_LOCK".to_owned(), dir.join("testbed.lock").to_string_lossy().into_owned()),
      (CALL_VARIABLE.to_owned(), id.to_owned()),
    ])
  };
  let state = |id: &str| runs_of(&dir, id).iter().map(|run| run.state).collect::<Vec<_>>();
  let sent_as = |id: &str, race: &Race| {
    let env = env(id);

    stand(&env, &words, &dir);

    let ask = PlaceAsk {
      asked: Instant::now(),
      command: &words,
      adapter: None,
      lane: Lane::Wide,
      programs: &[],
      cwd: dir.clone(),
      env: &env,
      turn: None,
      invocation: None,
      begun: None,
      build: None,
    };
    let placed = PlacedRun::stand(&ask, &dir, "far");
    let sending = Sending {
      made: &|_, _, _| Err(bmo_testbed_core::turn::PlaceReason::Unreached),
      setup: true,
      stop: &Stop::default(),
      out: None,
      answered: None,
    };

    placement.run_racing(&bench, &words, &sending, Some(&placed), &Default::default(), (race, 0))
  };
  // The one seat there held, so the run waits in the line there.
  let holder = take_turn(&TurnAsk {
    command: "a holder there".to_owned(),
    invocation: None,
    lane: Lane::Wide,
    say: &|_| {},
    path: Some(far.clone()),
    env: Env::from([
      (SEATS_VARIABLE.to_owned(), "1".to_owned()),
      ("BMO_DATA_DIR".to_owned(), far.parent().unwrap().to_string_lossy().into_owned()),
    ]),
    checkout: "/checkout".to_owned(),
    poll: None,
    notice_seconds: None,
  });
  let race = Race::default();

  std::thread::scope(|scope| {
    let waiting = scope.spawn(|| sent_as("waits", &race));

    // A failing assertion settles the run for here, so the scope's thread returns and ends the run there.
    let _let_go = LetGoHere(&race);
    let began = Instant::now();

    while queue_tickets(&far).len() < 2 {
      assert!(
        began.elapsed() < Duration::from_secs(60),
        "the run never stood in line there: {:?} {:?}",
        queue_tickets(&far),
        read_queue(&far)
      );
      std::thread::sleep(Duration::from_millis(20));
    }

    assert_eq!(state("waits"), [CallState::Waiting]);
    assert!(race.claim(Side::Here));
    assert_eq!(waiting.join().unwrap(), Raced::Stayed);
  });
  assert_eq!(state("waits"), [CallState::Waiting]);
  drop(holder);

  assert_eq!(sent_as("goes", &Race::default()), Raced::Ended(0));
  assert_eq!(state("goes"), [CallState::Started]);
}

struct LetGoHere<'a>(&'a Race);

impl Drop for LetGoHere<'_> {
  fn drop(&mut self) {
    self.0.claim(Side::Here);
  }
}
