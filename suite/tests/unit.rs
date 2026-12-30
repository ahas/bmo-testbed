//! One unit in a process of its own (docs/suite.md, 「How long a unit and a test may run」): what a unit left
//! holding its output is found, and nothing the run started itself is taken for it; a unit that falls silent is
//! ended, and so is one whose test runs past the per-test limit.

use crate::stand::{PATIENCE, longest_silence, nanos, retried};
use std::io::{BufRead, BufReader};
use std::os::fd::AsRawFd;
use std::process::Command;
use std::time::Duration;

use bmo_testbed_core::languages::Cargo;
use bmo_testbed_core::missing::missing_lines;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::silence::{HUNG_EXIT_CODE, Silence};
use bmo_testbed_suite::unit::{PerTest, UnitCommand, holders_of, run_unit};

// A unit that calls a command nobody has ends its output on the line naming it and the machine.
#[test]
fn a_unit_s_missing_command_is_named_at_the_end_of_its_output() {
  let dir = tempfile::tempdir().unwrap();
  let line = ["sh", "-c", "no-such-mailer"].map(str::to_owned).to_vec();
  let env = vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())];
  let ran = run_unit(&UnitCommand::of(line, dir.path().to_path_buf(), env, None));
  let named = missing_lines(&ran.output);

  assert_eq!(ran.code, 127, "{}", ran.output);
  assert!(named.len() == 1 && named[0].contains("no-such-mailer"), "{}", ran.output);
  assert!(ran.output.ends_with(&format!("{}\n", named[0])), "{}", ran.output);
}

// "a process the run started itself is never taken for such a holder": of a process this one started and
// one a unit left behind, both holding the pipe, only the one left behind is named.
#[test]
fn names_what_a_unit_left_holding_its_output_and_never_a_process_the_run_started() {
  let (reader, writer) = std::io::pipe().expect("a pipe opens");
  let pipe =
    std::fs::read_link(format!("/proc/self/fd/{}", reader.as_raw_fd())).expect("the pipe is named");
  let mut own = Command::new("sleep")
    .arg("600")
    .stdout(writer.try_clone().expect("the pipe's end is shared"))
    .spawn()
    .expect("a process of the run's own starts");
  let mut unit = Command::new("sh")
    .args(["-c", "sleep 600 & echo $!"])
    .stdout(writer)
    .spawn()
    .expect("a unit starts");
  let mut said = String::new();

  BufReader::new(&reader).read_line(&mut said).expect("the unit names what it left");
  let _ = unit.wait();
  let left: i32 = said.trim().parse().expect("a process id");
  let holders = holders_of(&pipe);

  // SAFETY: a signal to the process this test's own unit left behind.
  unsafe { libc::kill(left, libc::SIGKILL) };
  let _ = own.kill();
  let _ = own.wait();

  assert_eq!(holders, [left]);
}

// A unit of a shell line, its silence a fraction of a second, so a test of it ends in seconds.
fn short_unit(line: &str) -> UnitCommand {
  let mut unit = UnitCommand::of(
    vec!["sh".to_owned(), "-c".to_owned(), line.to_owned()],
    std::env::temp_dir(),
    std::env::vars().collect(),
    None,
  );

  unit.silence = Silence {
    limit: Duration::from_millis(400),
    grace: Duration::from_millis(300),
    look: Duration::from_millis(50),
  };
  unit
}

// "a unit that writes nothing for the silence limit is ended as hung": it fails with the hung code, the line
// naming it in its output after what it said. It says its word once its sleep stands, so a unit ended before
// the word never fell silent and is run again under a longer limit.
#[test]
fn a_unit_that_writes_nothing_for_the_limit_is_ended_as_hung() {
  let line = "sleep 600 & until grep -qz '^sleep$' /proc/$!/cmdline; do :; done; echo once; wait";

  retried(short_unit(line).silence.limit, "the unit's word inside the silence limit", |limit| {
    let mut unit = short_unit(line);

    unit.silence.limit = limit;

    let ran = run_unit(&unit);

    if !ran.output.starts_with("once\n") {
      return false;
    }

    let hung = fill_marks(
      &LANES.silence.hung,
      &[
        ("command", &format!("sh -c {line}")),
        ("output", &LANES.silence.piped),
        ("seconds", &limit.as_secs_f64().to_string()),
        ("standing", &fill_marks(&LANES.silence.standing, &[("processes", "sleep 600")])),
      ],
    );

    assert_eq!((ran.code, ran.signal), (i32::from(HUNG_EXIT_CODE), None));
    assert_eq!(ran.output, format!("once\n{hung}\n"));
    true
  });
}

// "a unit is never cut for its length as a whole": a unit that keeps writing past the limit runs to its end. It
// is run again under a longer limit only where its own stamps show it went a limit without writing.
#[test]
fn a_unit_that_keeps_writing_past_the_limit_runs_to_its_end() {
  retried(short_unit("").silence.limit, "a beat inside every silence limit", |limit| {
    let dir = tempfile::tempdir().unwrap();
    let stamps = dir.path().join("stamps");
    let beats = limit.as_millis() * 3 / 100;
    let mut unit = short_unit(&format!(
      "i=0; while [ $i -lt {beats} ]; do date +%s%N >> {}; echo $i >&2; sleep 0.1; i=$((i+1)); done",
      stamps.display()
    ));

    unit.silence.limit = limit;

    let began = nanos();
    let ran = run_unit(&unit);

    if ran.code == i32::from(HUNG_EXIT_CODE) && longest_silence(began, &stamps, nanos()) >= limit {
      return false;
    }

    assert_eq!(ran.code, 0, "{}", ran.output);
    assert!(ran.seconds > limit.as_secs_f64());
    true
  });
}

// A unit of a shell line read as a crate's tests are, its per-test limit a minute, which the harness's own line
// for a test running over a minute meets at once.
fn crate_unit(line: &str) -> UnitCommand {
  let mut unit = short_unit(line);

  unit.silence.limit = PATIENCE;
  unit.per_test = Some(PerTest {
    language: &Cargo,
    limit: Duration::from_secs(60),
  });
  unit
}

// "once a test so named has run for the limit without its result, it ends the unit's process group": the unit
// fails with the hung code, its output closing on the line naming the test and the limit, long before its
// silence limit.
#[test]
fn a_crate_s_test_named_as_running_past_the_limit_ends_its_unit() {
  let ran = run_unit(&crate_unit("echo 'test a::waits has been running for over 60 seconds'; sleep 600"));
  let overran = fill_marks(&SUITE.file.test_overran, &[("test", "a::waits"), ("seconds", "60")]);

  assert_eq!((ran.code, ran.signal), (i32::from(HUNG_EXIT_CODE), None));
  assert_eq!(ran.output, format!("test a::waits has been running for over 60 seconds\n{overran}\n"));
}

// "without its result": a test named as running long whose result follows ends nothing, and the unit runs on.
// Both lines come in one write and the limit stands a little past the minute the first names, so the result is
// heard before the limit is met however the machine is loaded; the pause after it outlasts that margin, so a
// result left unheard would still end the unit.
#[test]
fn a_test_named_as_running_long_whose_result_follows_ends_nothing() {
  let mut unit = crate_unit(
    "printf 'test a::slow has been running for over 60 seconds\\ntest a::slow ... ok\\n'; sleep 6; echo done",
  );

  if let Some(per_test) = unit.per_test.as_mut() {
    per_test.limit = Duration::from_millis(65_000);
  }

  let ran = run_unit(&unit);

  assert_eq!(ran.code, 0, "{}", ran.output);
  assert!(ran.output.ends_with("done\n"), "{}", ran.output);
}
