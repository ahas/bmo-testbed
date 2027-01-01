//! The static check (docs/checks.md, 「The static check」): which steps a change owes, how they run, a
//! command's waits read back, and where a selected run begins.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::policy::deploy_steps::DeployStep;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::static_check::STATIC_CHECK;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::silence::{HUNG_EXIT_CODE, Silence};
use bmo_testbed_core::turn::{Lane, NOT_RUN_EXIT_CODE, TURN_TIMES_VARIABLE, times_words};
use bmo_testbed_core::witness::{LongSeen, Progress, marker_line};
use bmo_testbed_suite::cargo::cargo_invocation;
use bmo_testbed_suite::crates::{BenchTarget, CrateDeclaration};
use bmo_testbed_suite::static_check::{
  CheckStep, LeftOut, OwnPackages, StepDone, TimedRun, cargo_format, cargo_lint, check_steps,
  deploying_steps, quick_check, run_static_check, run_timed, spawn_step, step_words,
};

use crate::stand::{git, write};

// A declaration enabling a quick check and declaring two steps: one every change owes, and one only a
// change under the web front end or the server it stands on reaches.
const DECLARED: &str = r#"
testbed = 0

[check]
quick = ["layout"]

[[check.step]]
id = "types"
command = "tsc --noEmit"

[[check.step]]
id = "web-types"
command = "bun run typecheck"
dir = "web"
lane = "narrow"
when = ["web/**", "server/**"]
retry_out_of_memory = true
"#;

// A committed repository with a declaration of its own.
struct Space {
  dir: tempfile::TempDir,
}

impl Space {
  fn new() -> Self {
    Self::with(&[
      ("testbed.toml", DECLARED),
      ("packages/util/numbers.ts", "export const one = 1;\n"),
      ("server/conversation.ts", "export const round = 1;\n"),
      ("web/app.ts", "export default {};\n"),
    ])
  }

  fn with(files: &[(&str, &str)]) -> Self {
    let dir = tempfile::tempdir().unwrap();

    for (path, text) in files {
      write(dir.path(), path, text);
    }

    git(dir.path(), &["init", "-q", "-b", "main"]);
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-qm", "start"]);

    Self { dir }
  }

  fn root(&self) -> &Path {
    self.dir.path()
  }

  fn repo(&self) -> Repository {
    Repository::read(self.root()).unwrap()
  }

  fn head(&self) -> String {
    git(self.root(), &["rev-parse", "HEAD"])
  }

  fn commit(&self, path: &str, text: &str) -> String {
    write(self.root(), path, text);
    git(self.root(), &["add", "-A"]);
    git(self.root(), &["commit", "-qm", &format!("change {path}")]);
    self.head()
  }
}

// The steps owed, by id: those left out for want of a change reaching them are not.
fn ids(steps: &[CheckStep]) -> Vec<&str> {
  owed(steps).into_iter().map(|step| step.id.as_str()).collect()
}

fn owed(steps: &[CheckStep]) -> Vec<&CheckStep> {
  steps
    .iter()
    .filter(|step| matches!(step.left_out, None | Some(LeftOut::Covered(_))))
    .collect()
}

mod which_steps_a_change_owes {
  use super::*;

  // "the quick checks first, then the declared steps the change reaches, in their order"
  #[test]
  fn the_quick_checks_first_then_the_declared_steps_the_change_reaches_in_their_order() {
    let space = Space::new();
    let start = space.head();

    space.commit("docs/notes.md", "notes\n");
    assert_eq!(ids(&check_steps(&space.repo(), Some(&start))), [DeployStep::Quick.name(), "types"]);

    space.commit("server/conversation.ts", "export const round = 2;\n");
    assert_eq!(
      ids(&check_steps(&space.repo(), Some(&start))),
      [DeployStep::Quick.name(), "types", "web-types"]
    );
  }

  // "a declared step runs its command through sh in the directory, the lane and with the retry it declares"
  #[test]
  fn a_declared_step_runs_its_command_through_sh_in_the_directory_the_lane_and_with_the_retry_it_declares()
  {
    let space = Space::new();
    let steps = check_steps(&space.repo(), None);
    let web = steps.iter().find(|step| step.id == "web-types").unwrap();
    let types = steps.iter().find(|step| step.id == "types").unwrap();

    assert_eq!(web.command, ["sh", "-c", "bun run typecheck"]);
    assert_eq!(web.dir, PathBuf::from("web"));
    assert_eq!(web.lane, Some(Lane::Narrow));
    assert!(web.retry_out_of_memory);
    assert_eq!(types.dir, PathBuf::from("."));
    assert_eq!(types.lane, None);
    assert!(!types.retry_out_of_memory);
    assert_eq!(steps[0], quick_check());
  }

  // "the Cargo workspace's formatting and lints where the change marks a crate, after the declared steps"
  #[test]
  fn the_cargo_workspace_s_formatting_and_lints_where_the_change_marks_a_crate() {
    let space = Space::new();

    space.commit("Cargo.toml", "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n");
    space.commit(
      "crates/alpha/Cargo.toml",
      "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );

    let start = space.commit("crates/alpha/src/lib.rs", "pub fn one() -> u8 { 1 }\n");

    space.commit("docs/notes.md", "notes\n");
    assert_eq!(ids(&check_steps(&space.repo(), Some(&start))), [DeployStep::Quick.name(), "types"]);

    space.commit("crates/alpha/src/lib.rs", "pub fn one() -> u8 { 2 }\n");

    let steps = check_steps(&space.repo(), Some(&start));

    assert_eq!(ids(&steps), [DeployStep::Quick.name(), "types", "cargo format", "cargo lint"]);
    let own = OwnPackages::of(&space.repo().root);

    assert_eq!(owed(&steps)[2..], [&cargo_format(&own, None), &cargo_lint(&own)]);
  }

  // "`format_toolchain`: the Rust toolchain, as rustup names it, the Cargo workspace's formatting runs on"
  #[test]
  fn the_workspace_s_formatting_runs_on_the_toolchain_the_declaration_names_for_it() {
    let space = Space::with(&[
      ("testbed.toml", "testbed = 0\n\n[check]\nformat_toolchain = \"nightly\"\n"),
      ("Cargo.toml", "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n"),
      (
        "crates/alpha/Cargo.toml",
        "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
      ),
      ("crates/alpha/src/lib.rs", "pub fn one() -> u8 { 1 }\n"),
    ]);
    let steps = check_steps(&space.repo(), None);
    let own = OwnPackages::of(&space.repo().root);
    let format = cargo_format(&own, Some("nightly"));

    assert_eq!(format.command[1..], ["cargo", "+nightly", "fmt", "--check"]);
    assert_eq!(steps, [format, cargo_lint(&own)]);
  }

  // "a run with no range and one that cannot be read owe every step"
  #[test]
  fn a_run_with_no_range_and_one_that_cannot_be_read_owe_every_step() {
    let space = Space::new();
    let whole = [DeployStep::Quick.name(), "types", "web-types"];

    assert_eq!(ids(&check_steps(&space.repo(), None)), whole);
    assert_eq!(ids(&check_steps(&space.repo(), Some("no-such-commit"))), whole);
  }

  // "a repository enabling no quick check and declaring no step owes nothing"
  #[test]
  fn a_repository_enabling_no_quick_check_and_declaring_no_step_owes_nothing() {
    let space = Space::with(&[("server/conversation.ts", "export const round = 1;\n")]);
    let bare = Repository {
      root: space.root().to_path_buf(),
      declaration: Declaration::default(),
    };

    assert!(check_steps(&bare, None).is_empty());
  }
}

mod a_step_naming_programs {
  use super::*;

  // No machine has a program of this name.
  const ABSENT: &str = "sample-absent-program";

  fn step(space: &Space, id: &str, programs: &str, command: &str) -> CheckStep {
    write(
      space.root(),
      "testbed.toml",
      &format!(
        "testbed = 0\n\n[[check.step]]\nid = \"{id}\"\ncommand = \"{command}\"\nprograms = [\"{programs}\"]\n"
      ),
    );
    check_steps(&space.repo(), None).remove(0)
  }

  #[test]
  fn one_missing_is_not_run_naming_it_and_one_present_fails_as_ever() {
    let space = Space::with(&[("notes.md", "a note\n")]);
    let absent = step(&space, "native", ABSENT, "touch started");
    let done = spawn_step(space.root(), &absent);

    assert_eq!(done.code, i32::from(NOT_RUN_EXIT_CODE));
    assert!(done.output.contains(ABSENT), "{}", done.output);
    assert!(absent.unprovided(&done));
    assert!(!space.root().join("started").exists());

    let present = step(&space, "native", "sh", "false");
    let done = spawn_step(space.root(), &present);

    assert_eq!(done.code, 1);
    assert!(!present.unprovided(&done));
  }

  #[test]
  fn the_check_names_the_program_alone_and_a_failure_beside_it_comes_first() {
    let space = Space::with(&[("notes.md", "a note\n")]);
    let absent = step(&space, "native", ABSENT, "true");
    let failing = step(&space, "types", "sh", "false");
    let answer = |steps: &[CheckStep]| {
      run_static_check(space.root(), steps, &mut |_| {}, &spawn_step, &mut |_| {}).unwrap()
    };
    let alone = answer(std::slice::from_ref(&absent));

    assert!(alone.unprovided);
    assert_eq!(alone.step, "native");
    assert!(alone.line.contains(ABSENT), "{}", alone.line);

    let mixed = answer(&[absent, failing]);

    assert!(!mixed.unprovided);
    assert_eq!(mixed.step, "types");
  }

  #[test]
  fn an_input_not_handed_is_not_run_and_a_failure_beside_it_comes_first() {
    let space = Space::with(&[("said", "testbed: input not read on there: no checkout declares base\n")]);
    let unread = step(&space, "quick", "sh", "cat said; exit 75");
    let failing = step(&space, "types", "sh", "false");
    let answer = |steps: &[CheckStep]| {
      run_static_check(space.root(), steps, &mut |_| {}, &spawn_step, &mut |_| {}).unwrap()
    };
    let alone = answer(std::slice::from_ref(&unread));

    assert!(alone.unprovided);
    assert!(alone.line.contains("declares base"), "{}", alone.line);
    assert!(!answer(&[unread, failing]).unprovided);
  }
}

mod running_the_check {
  use super::*;

  #[test]
  fn a_step_no_change_reaches_is_not_run_and_says_why_in_one_line() {
    let space = Space::new();
    let start = space.head();

    space.commit("packages/util/numbers.ts", "export const one = 2;\n");

    let steps = check_steps(&space.repo(), Some(&start));
    let ran = RefCell::new(Vec::new());
    let mut written = String::new();
    let failed = run_static_check(
      space.root(),
      &steps,
      &mut |text| written.push_str(text),
      &|_, step| {
        ran.borrow_mut().push(step.id.clone());
        done(0, String::new())
      },
      &mut |_| {},
    );
    let said = fill_marks(&STATIC_CHECK.left_unreached, &[("name", "web-types")]);

    assert_eq!(failed, None);
    assert_eq!(*ran.borrow(), [DeployStep::Quick.name(), "types"]);
    assert!(written.lines().any(|line| line == said), "{written}");
  }

  // A deployment's gate leaves out a step its build runs next, and no other.
  #[test]
  fn a_step_the_deployment_s_build_runs_next_is_left_out_of_its_gate() {
    let declared = "testbed = 0\n\n[[check.step]]\nid = \"bundle\"\ndir = \"web\"\ncommand = \"true\"\n";
    let left = |build: &str| {
      let space = Space::with(&[
        ("testbed.toml", &format!("{declared}\n[[build.step]]\n{build}\ncommand = \"true\"\n")),
        ("web/app.ts", ""),
      ]);
      let gate = deploying_steps(&space.repo(), None);

      assert_eq!(check_steps(&space.repo(), None)[0].left_out, None);
      gate[0].left_out
    };

    assert_eq!(left("id = \"bundle\"\ndir = \"web\""), Some(LeftOut::Built));
    assert_eq!(left("id = \"other\"\ndir = \"web\""), None);
    assert_eq!(left("id = \"bundle\""), None);
  }

  fn done(code: i32, output: String) -> TimedRun {
    TimedRun {
      code,
      signal: None,
      output,
      waited_seconds: 0.0,
      ran_seconds: 0.0,
      stopped: false,
      machine: None,
    }
  }

  fn steps() -> Vec<CheckStep> {
    check_steps(&Space::new().repo(), None)
  }

  // "runs the steps in order, writes each one's output, and passes where all did"
  #[test]
  fn runs_the_steps_in_order_writes_each_one_s_output_and_passes_where_all_did() {
    let steps = steps();
    let mut written: Vec<String> = Vec::new();
    let mut told: Vec<StepDone> = Vec::new();
    let ran: RefCell<Vec<(PathBuf, PathBuf)>> = RefCell::new(Vec::new());
    let result = run_static_check(
      Path::new("/checkout"),
      &steps[1..],
      &mut |text| written.push(text.to_owned()),
      &|root, step| {
        ran.borrow_mut().push((root.to_path_buf(), step.dir.clone()));
        done(0, step.command.join(" "))
      },
      &mut |one| told.push(one.clone()),
    );

    assert_eq!(result, None);
    assert_eq!(
      ran.into_inner(),
      [
        (PathBuf::from("/checkout"), PathBuf::from(".")),
        (PathBuf::from("/checkout"), PathBuf::from("web"))
      ]
    );
    assert_eq!(told[0].id, "types");
    assert_eq!(
      written[0],
      format!(
        "{}\n{}\n",
        fill_marks(
          &STATIC_CHECK.ended,
          &[
            ("step", &step_words(&steps[1])),
            ("end", "exit 0"),
            ("times", &times_words(told[0].waited_seconds, told[0].ran_seconds)),
          ],
        ),
        steps[1].command.join(" ")
      )
    );
  }

  // "every step runs to its end, and the first that failed is named in one line"
  #[test]
  fn every_step_runs_to_its_end_and_the_first_that_failed_is_named_in_one_line() {
    let steps = steps();
    let ran: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let result = run_static_check(
      Path::new("/checkout"),
      &steps,
      &mut |_| {},
      &|_, step| {
        ran.borrow_mut().push(step.id.clone());
        done(if step.id == "types" { 0 } else { 2 }, "error: a sample failure".to_owned())
      },
      &mut |_| {},
    );

    assert_eq!(
      result.map(|fell| fell.line),
      Some(fill_marks(&STATIC_CHECK.failed, &[("step", &step_words(&steps[0])), ("end", "exit 2")]))
    );
    assert_eq!(ran.into_inner(), ids(&steps));
  }

  // "a step whose turn never came is not run rather than failed, and a failure elsewhere outranks it"
  #[test]
  fn a_step_whose_turn_never_came_is_not_run_rather_than_failed_and_a_failure_elsewhere_outranks_it() {
    let steps = steps();
    let not_run = i32::from(NOT_RUN_EXIT_CODE);
    let mut told: Vec<(String, i32)> = Vec::new();
    let result = run_static_check(
      Path::new("/checkout"),
      &steps[2..],
      &mut |_| {},
      &|_, _| done(not_run, String::new()),
      &mut |one| told.push((one.id.clone(), one.code)),
    );

    assert_eq!(
      result.map(|fell| fell.line),
      Some(fill_marks(
        &STATIC_CHECK.not_had,
        &[("mark", &STATIC_CHECK.not_run), ("step", &step_words(&steps[2]))]
      ))
    );
    assert_eq!(told, [("web-types".to_owned(), not_run)]);

    let result = run_static_check(
      Path::new("/checkout"),
      &steps[1..],
      &mut |_| {},
      &|_, step| done(if step.id == "types" { not_run } else { 1 }, String::new()),
      &mut |_| {},
    );

    assert_eq!(
      result.map(|fell| fell.line),
      Some(fill_marks(&STATIC_CHECK.failed, &[("step", &step_words(&steps[2])), ("end", "exit 1")]))
    );
  }

  // "a step a signal ended says the signal": its line and the check's failing line name the signal in place of
  // an exit code, and it counts as exit code 1 for a caller
  #[test]
  fn a_step_a_signal_ended_says_the_signal_in_place_of_an_exit_code() {
    let command = vec!["sh".to_owned(), "-c".to_owned(), "echo begun; kill -9 $$".to_owned()];
    let run = run_timed(&command, &std::env::temp_dir(), &[], None);

    assert_eq!((run.code, run.signal, run.output.as_str()), (1, Some(9), "begun\n"));

    let steps = steps();
    let killed = fill_marks(&LANES.memory.signal, &[("signal", "9")]);
    let mut written: Vec<String> = Vec::new();
    let mut told: Vec<i32> = Vec::new();
    let result = run_static_check(
      Path::new("/checkout"),
      &steps[1..2],
      &mut |text| written.push(text.to_owned()),
      &|_, _| run.clone(),
      &mut |one| told.push(one.code),
    );

    assert!(written[0].contains(&format!("{}, {killed}, ", step_words(&steps[1]))), "{}", written[0]);
    assert!(!written[0].contains("exit 1"), "{}", written[0]);
    assert_eq!(
      result.map(|fell| fell.line),
      Some(fill_marks(&STATIC_CHECK.failed, &[("step", &step_words(&steps[1])), ("end", &killed)]))
    );
    assert_eq!(told, [1]);
  }
}

mod a_run_with_its_waits_read_back {
  use super::*;
  use crate::stand::{PATIENCE, longest_silence, nanos, retried};

  // "takes its wait from what the heavy commands under it wrote, and the rest of its time as its run"
  #[test]
  fn takes_its_wait_from_what_the_heavy_commands_under_it_wrote_and_the_rest_of_its_time_as_its_run() {
    let times = serde_json::json!({
      "command": "build",
      "lane": "narrow",
      "waitedSeconds": 0.25,
      "ranSeconds": 1,
      "at": 1,
    });
    let script = format!("printf '%s\\n' \"$1\" >> \"${TURN_TIMES_VARIABLE}\"; echo built");
    let command = vec!["sh".to_owned(), "-c".to_owned(), script, "sh".to_owned(), times.to_string()];
    let run = run_timed(&command, &std::env::temp_dir(), &[], None);

    assert_eq!(run.code, 0);
    assert_eq!(run.output, "built\n");
    assert!(run.waited_seconds > 0.0 && run.waited_seconds <= 0.25);
    assert!(run.ran_seconds >= 0.0);
  }

  // "A step ends when its command ends"
  #[test]
  fn a_step_ends_with_its_command_whatever_it_left_running_and_keeps_both_its_streams() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left");
    let script = format!("sleep 600 & echo $! > {}; echo said; echo failed >&2; exit 3", left.display());
    let command = vec!["sh".to_owned(), "-c".to_owned(), script];
    let began = std::time::Instant::now();
    let run = run_timed(&command, &std::env::temp_dir(), &[], None);
    let took = began.elapsed();
    let pid: i32 = std::fs::read_to_string(&left).unwrap().trim().parse().unwrap();

    // SAFETY: a signal to the process this test's own step left behind.
    unsafe { libc::kill(pid, libc::SIGKILL) };

    // Far under the ten minutes what it left running sleeps.
    assert!(took < PATIENCE, "the step waited on what it left running");
    assert_eq!(run.code, 3);
    assert_eq!(run.output, "said\nfailed\n");
  }

  // A silence of a fraction of a second, so a test of it ends in seconds.
  fn short() -> Silence {
    Silence {
      limit: Duration::from_millis(400),
      grace: Duration::from_millis(300),
      look: Duration::from_millis(50),
    }
  }

  // "a step holding a lane's turn that writes nothing to its output files for the silence limit is ended as
  // hung and fails with exit code 124"
  #[test]
  fn a_watched_step_that_writes_nothing_for_the_limit_is_ended_as_hung() {
    // The shell gives way to the sleep, so no shell outlives it to say how it was ended. A step ended before it
    // said its word never fell silent, and is run again under a longer limit.
    let command = vec!["sh".to_owned(), "-c".to_owned(), "echo once; exec sleep 600".to_owned()];

    retried(short().limit, "the step's word inside the silence limit", |limit| {
      let run = run_timed(&command, &std::env::temp_dir(), &[], Some(Silence { limit, ..short() }));

      if !run.output.starts_with("once\n") {
        return false;
      }

      assert_eq!(run.code, i32::from(HUNG_EXIT_CODE));
      assert!(
        run.output.starts_with("once\ntestbed: sh -c echo once; exec sleep 600 "),
        "{}",
        run.output
      );
      true
    });
  }

  // "every step runs to its end": a watched step that keeps writing past the limit is not ended. It is run again
  // under a longer limit only where its own stamps show it went a limit without writing.
  #[test]
  fn a_watched_step_that_keeps_writing_past_the_limit_runs_to_its_end() {
    retried(short().limit, "a beat inside every silence limit", |limit| {
      let dir = tempfile::tempdir().unwrap();
      let stamps = dir.path().join("stamps");
      let beats = limit.as_millis() * 3 / 100;
      let script = format!(
        "i=0; while [ $i -lt {beats} ]; do date +%s%N >> {}; echo $i >&2; sleep 0.1; i=$((i+1)); done",
        stamps.display()
      );
      let command = vec!["sh".to_owned(), "-c".to_owned(), script];
      let began = nanos();
      let run = run_timed(&command, &std::env::temp_dir(), &[], Some(Silence { limit, ..short() }));

      if run.code == i32::from(HUNG_EXIT_CODE) && longest_silence(began, &stamps, nanos()) >= limit {
        return false;
      }

      assert_eq!(run.code, 0, "{}", run.output);
      assert!(run.ran_seconds > limit.as_secs_f64());
      true
    });
  }
}

mod the_gate_judges_the_repository_alone {
  use super::*;

  const FORMATTED: &str = "pub fn one() -> u8 {\n    1\n}\n";
  const UNFORMATTED: &str = "pub fn   one( ) -> u8 { 1 }\n";

  fn package(name: &str, dependencies: &str) -> String {
    format!(
      "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{dependencies}"
    )
  }

  // Two repositories side by side: a sibling whose workspace holds a client and a host, and the deployed one,
  // whose crate names the sibling's client by a path, the way a workspace reaches a sibling repository.
  struct Siblings {
    dir: tempfile::TempDir,
  }

  impl Siblings {
    fn new() -> Self {
      let dir = tempfile::tempdir().unwrap();
      let sibling = dir.path().join("sibling");
      let deployed = dir.path().join("deployed");

      write(
        &sibling,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"client\", \"host\"]\n",
      );
      write(&sibling, "client/Cargo.toml", &package("sibling-client", ""));
      write(&sibling, "client/src/lib.rs", FORMATTED);
      write(&sibling, "host/Cargo.toml", &package("sibling-host", ""));
      write(&sibling, "host/src/lib.rs", FORMATTED);
      write(&deployed, "testbed.toml", "testbed = 0\n");
      write(&deployed, "Cargo.toml", "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n");
      write(
        &deployed,
        "crates/app/Cargo.toml",
        &package("app", "sibling-client = { path = \"../../../sibling/client\" }\n"),
      );
      write(&deployed, "crates/app/src/lib.rs", FORMATTED);

      for root in [&sibling, &deployed] {
        git(root, &["init", "-q", "-b", "main"]);
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "start"]);
      }

      Self { dir }
    }

    fn sibling(&self) -> PathBuf {
      self.dir.path().join("sibling")
    }

    fn deployed(&self) -> PathBuf {
      self.dir.path().join("deployed")
    }

    // The deployed repository's formatting step run as the Cargo verb runs it: whether it passed.
    fn formatting_passes(&self) -> bool {
      let repo = Repository::read(&self.deployed()).unwrap();
      let steps = check_steps(&repo, None);
      let step = steps.iter().find(|step| step.id == DeployStep::CargoFormat.name()).unwrap();
      let invocation = cargo_invocation(&self.deployed(), &step.command[2..]);
      let done = invocation.command(&self.deployed()).output().unwrap();

      done.status.success()
    }
  }

  // "a sibling's unformatted uncommitted file does not fail the deployed repository's formatting"
  #[test]
  fn a_sibling_s_unformatted_uncommitted_file_does_not_fail_the_deployed_repository_s_formatting() {
    let siblings = Siblings::new();

    write(&siblings.sibling(), "host/src/lib.rs", UNFORMATTED);
    write(&siblings.sibling(), "client/src/lib.rs", UNFORMATTED);

    assert!(siblings.formatting_passes());
  }

  // "the deployed repository's own unformatted file still fails its formatting"
  #[test]
  fn the_deployed_repository_s_own_unformatted_file_still_fails_its_formatting() {
    let siblings = Siblings::new();

    write(&siblings.deployed(), "crates/app/src/lib.rs", UNFORMATTED);

    assert!(!siblings.formatting_passes());
  }

  fn member(name: &str, dir: &str) -> CrateDeclaration {
    CrateDeclaration {
      name: name.to_owned(),
      dir: dir.to_owned(),
      library: true,
      ..CrateDeclaration::default()
    }
  }

  fn with_bench(name: &str, requires_features: bool) -> CrateDeclaration {
    CrateDeclaration {
      benches: vec![BenchTarget {
        name: name.to_owned(),
        requires_features,
      }],
      ..member(name, name)
    }
  }

  fn lint_words(own: &OwnPackages) -> String {
    cargo_lint(own).command[1..].join(" ")
  }

  // "a workspace inside its root is judged whole, and one reaching outside names its own members"
  #[test]
  fn a_workspace_inside_its_root_is_judged_whole_and_one_reaching_outside_names_its_own_members() {
    let inside = OwnPackages::among(&[member("app", "crates/app"), member("root", "")]);

    assert_eq!(
      lint_words(&inside),
      "cargo clippy --workspace --lib --bins --tests --examples --locked -- -D warnings"
    );

    let reaching = [
      member("app", "crates/app"),
      member("other", "/elsewhere/other"),
      member("tool", "tools/tool"),
    ];
    let own = OwnPackages::among(&reaching);

    assert_eq!(
      cargo_format(&own, None).command[1..],
      ["cargo", "fmt", "--check", "-p", "app", "-p", "tool"]
    );
    assert_eq!(
      lint_words(&own),
      "cargo clippy -p app -p tool --lib --bins --tests --examples --locked -- -D warnings"
    );
    // The lint step runs in no lane of its own, so it is watched for silence itself; the formatting is not.
    assert!(cargo_lint(&own).watched && !cargo_format(&own, None).watched);
    assert_eq!(cargo_format(&inside, None).command[1..], ["cargo", "fmt", "--check"]);
    assert!(!OwnPackages::among(&[member("other", "/elsewhere/other")]).any());
  }

  #[test]
  fn the_lints_name_each_bench_and_no_library_where_the_repository_s_own_packages_have_none() {
    let tool = CrateDeclaration {
      library: false,
      ..with_bench("speed", false)
    };
    let own = OwnPackages::among(&[tool, member("other", "/elsewhere/other")]);

    assert_eq!(
      lint_words(&own),
      "cargo clippy -p speed --bins --tests --examples --bench speed --locked -- -D warnings"
    );
  }

  #[test]
  fn the_lints_keep_all_targets_where_a_bench_requires_features_or_the_workspace_cannot_be_read() {
    let whole = "cargo clippy --workspace --all-targets --locked -- -D warnings";
    let unreadable = tempfile::tempdir().unwrap();

    std::fs::write(unreadable.path().join("Cargo.toml"), "[workspace\n").unwrap();

    assert_eq!(lint_words(&OwnPackages::among(&[with_bench("speed", true)])), whole);
    assert_eq!(lint_words(&OwnPackages::of(unreadable.path())), whole);
  }
}

mod declared_steps_the_workspace_check_covers {
  use super::*;

  use bmo_testbed_core::declaration::CheckStep as Declared;
  use bmo_testbed_suite::static_check::covered_by;

  // A Cargo workspace of one crate, declaring Cargo steps the workspace check covers and one it does not.
  const CARGO_DECLARED: &str = r#"
testbed = 0

[[check.step]]
id = "rust-format"
command = "cargo fmt --all --check"

[[check.step]]
id = "rust-lint"
command = "bmo-testbed cargo clippy --workspace --all-targets -- -D warnings"

[[check.step]]
id = "rust-types"
command = "cargo check --workspace --all-targets"

[[check.step]]
id = "rust-features"
command = "cargo clippy --workspace --all-targets --features x -- -D warnings"
"#;

  fn cargo_space() -> (Space, String) {
    let space = Space::with(&[
      ("testbed.toml", CARGO_DECLARED),
      ("Cargo.toml", "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n"),
      (
        "crates/alpha/Cargo.toml",
        "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
      ),
      ("crates/alpha/src/lib.rs", "pub fn one() -> u8 { 1 }\n"),
      ("notes/readme.txt", "notes\n"),
    ]);
    let start = space.head();

    (space, start)
  }

  fn covering(steps: &[CheckStep]) -> Vec<(&str, Option<DeployStep>)> {
    let covered = |step: &CheckStep| match step.left_out {
      Some(LeftOut::Covered(by)) => Some(by),
      _ => None,
    };

    owed(steps).into_iter().map(|step| (step.id.as_str(), covered(step))).collect()
  }

  fn declared(command: &str) -> Declared {
    Declared {
      id: "declared".to_owned(),
      command: command.to_owned(),
      dir: None,
      lane: None,
      when: None,
      retry_out_of_memory: false,
      reads_only: false,
      programs: Vec::new(),
    }
  }

  // "a declared step with only covered words is left out where a crate is marked, one with another runs"
  #[test]
  fn a_declared_step_with_only_covered_words_is_left_out_and_one_with_another_runs() {
    let (space, start) = cargo_space();

    space.commit("crates/alpha/src/lib.rs", "pub fn one() -> u8 { 2 }\n");

    let steps = check_steps(&space.repo(), Some(&start));

    assert_eq!(
      covering(&steps),
      [
        ("rust-format", Some(DeployStep::CargoFormat)),
        ("rust-lint", Some(DeployStep::CargoLint)),
        ("rust-types", Some(DeployStep::CargoLint)),
        ("rust-features", None),
        (DeployStep::CargoFormat.name(), None),
        (DeployStep::CargoLint.name(), None),
      ]
    );
  }

  // "with no crate marked, every declared step runs as before"
  #[test]
  fn with_no_crate_marked_every_declared_step_runs_as_before() {
    let (space, start) = cargo_space();

    space.commit("docs/readme.md", "more notes\n");

    let steps = check_steps(&space.repo(), Some(&start));

    assert_eq!(
      covering(&steps),
      [
        ("rust-format", None),
        ("rust-lint", None),
        ("rust-types", None),
        ("rust-features", None)
      ]
    );
  }

  // A repository declaring no workspace package checks the whole workspace over a path nothing says the reach
  // of.
  #[test]
  fn a_path_nothing_says_the_reach_of_owes_the_workspace_check() {
    let (space, start) = cargo_space();

    space.commit("settings.ini", "changed\n");

    let steps = check_steps(&space.repo(), Some(&start));

    assert!(ids(&steps).contains(&DeployStep::CargoLint.name()));
  }

  // "a Cargo command repeating the workspace check is read by its words"
  #[test]
  fn a_cargo_command_repeating_the_workspace_check_is_read_by_its_words() {
    let format = Some(DeployStep::CargoFormat);
    let lint = Some(DeployStep::CargoLint);

    for (command, covered) in [
      ("cargo fmt --check", format),
      ("cargo fmt --all --check", format),
      ("cargo fmt --all -- --check", format),
      ("bmo-testbed cargo fmt -q --check", format),
      ("cargo clippy --workspace --all-targets -- -D warnings", lint),
      ("cargo clippy --all --all-targets --locked -- -Dwarnings", lint),
      ("cargo clippy --workspace --offline", lint),
      ("cargo check", lint),
      ("bmo-testbed cargo check --workspace --all-targets --locked --quiet", lint),
      ("cargo fmt --all", None),
      ("cargo fmt -- --check --edition 2024", None),
      ("cargo fmt --check -p alpha", None),
      ("cargo clippy --workspace --features x -- -D warnings", None),
      ("cargo clippy --workspace -- -D warnings -D clippy::pedantic", None),
      ("cargo clippy --workspace -- -W warnings", None),
      ("cargo check --manifest-path other/Cargo.toml", None),
      ("cargo check --target wasm32-unknown-unknown", None),
      ("cargo +nightly check", None),
      ("cargo test --workspace", None),
      ("cargo build", None),
      ("RUSTFLAGS=-Dwarnings cargo check", None),
      ("cargo check && cargo test", None),
      ("cargo check; cargo test", None),
      ("other-tool cargo check", None),
      ("cargo 'check", None),
    ] {
      assert_eq!(covered_by(&declared(command)), covered, "{command}");
    }
  }

  // "a Cargo step declaring a directory other than the root runs as declared"
  #[test]
  fn a_cargo_step_declaring_a_directory_other_than_the_root_runs_as_declared() {
    let at = |dir: &str| Declared {
      dir: Some(PathBuf::from(dir)),
      ..declared("cargo fmt --all --check")
    };

    assert_eq!(covered_by(&at(".")), Some(DeployStep::CargoFormat));
    assert_eq!(covered_by(&at("./")), Some(DeployStep::CargoFormat));
    assert_eq!(covered_by(&at("crates/alpha")), None);
  }

  // "a step left out is not run, says so in one line, and counts as passed with no wait and no run"
  #[test]
  fn a_step_left_out_is_not_run_says_so_in_one_line_and_counts_as_passed_with_no_wait_and_no_run() {
    let (space, _) = cargo_space();
    let steps = check_steps(&space.repo(), None);
    let mut written: Vec<String> = Vec::new();
    let mut told: Vec<StepDone> = Vec::new();
    let ran: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let result = run_static_check(
      space.root(),
      &steps,
      &mut |text| written.push(text.to_owned()),
      &|_, step| {
        ran.borrow_mut().push(step.id.clone());
        TimedRun {
          code: 0,
          signal: None,
          output: String::new(),
          waited_seconds: 1.0,
          ran_seconds: 1.0,
          stopped: false,
          machine: None,
        }
      },
      &mut |one| told.push(one.clone()),
    );

    assert_eq!(result, None);
    assert_eq!(
      ran.into_inner(),
      ["rust-features", DeployStep::CargoFormat.name(), DeployStep::CargoLint.name()]
    );
    assert_eq!(
      told[0],
      StepDone {
        id: "rust-format".to_owned(),
        code: 0,
        waited_seconds: 0.0,
        ran_seconds: 0.0,
        long_tests: Vec::new(),
      }
    );
    assert_eq!(told.len(), steps.len());
    assert_eq!(
      written[0],
      format!(
        "{}\n",
        fill_marks(
          &STATIC_CHECK.left_out,
          &[("step", &step_words(&steps[0])), ("by", DeployStep::CargoFormat.name())]
        )
      )
    );
    assert_eq!(
      written[2],
      format!(
        "{}\n",
        fill_marks(
          &STATIC_CHECK.left_out,
          &[("step", &step_words(&steps[2])), ("by", DeployStep::CargoLint.name())]
        )
      )
    );
  }
}

mod hearing_long_tests {
  use super::*;

  // A long test is heard while its command still runs, one told on a testbed's own line too, and that line is
  // no part of the command's output: the command ends only once both were heard.
  #[test]
  fn a_long_test_is_heard_before_its_command_ends() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("heard");
    let names = Arc::new(Mutex::new(Vec::<String>::new()));
    let (seen, mark) = (Arc::clone(&names), file.clone());
    let heard = Progress::new(move |_, long_tests| {
      *seen.lock().unwrap() = long_tests.iter().map(|test| test.name.clone()).collect();

      if long_tests.len() == 2 {
        std::fs::write(&mark, "").unwrap();
      }
    });
    let below = marker_line(
      None,
      &[],
      &[LongSeen {
        name: "below".to_owned(),
        seconds: 61,
        since: None,
      }],
    );
    let script = "echo 'test own has been running for over 60 seconds'; printf '%s\\n' \"$BELOW\" >&2; \
                  for i in $(seq 500); do [ -e heard ] && exit 0; sleep 0.02; done; exit 1";
    let step = CheckStep {
      id: "slow".to_owned(),
      dir: PathBuf::from("."),
      command: vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()],
      env: vec![("BELOW".to_owned(), below)],
      lane: None,
      heavy: true,
      retry_out_of_memory: false,
      watched: false,
      left_out: None,
      programs: Vec::new(),
      heard: Some(heard),
    };
    let done = spawn_step(dir.path(), &step);

    assert_eq!(done.code, 0, "{}", done.output);
    assert!(done.output.contains("test own has been running") && !done.output.contains("below"));

    let mut heard_of = names.lock().unwrap().clone();

    heard_of.sort();
    assert_eq!(heard_of, ["below", "own"]);
  }

  // A step run elsewhere says a test's time as it ends and hands its output over whole afterwards, where the
  // line saying the test still runs must not take that time back.
  #[test]
  fn an_ended_test_keeps_its_time_when_its_running_line_comes_late() {
    let dir = tempfile::tempdir().unwrap();
    let heard = Progress::new(|_, _| {});
    let told = |seconds: i64, since: Option<i64>| {
      let test = LongSeen {
        name: "far".to_owned(),
        seconds,
        since,
      };

      marker_line(None, &[], &[test])
    };
    let script = "printf '%s\\n' \"$RUNNING\" \"$ENDED\"; \
                  echo 'test far has been running for over 60 seconds'; echo 'test far ... ok'";
    let step = CheckStep {
      id: "slow".to_owned(),
      dir: PathBuf::from("."),
      command: vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()],
      env: vec![
        ("RUNNING".to_owned(), told(60, Some(now_ms() - 60_000))),
        ("ENDED".to_owned(), told(240, None)),
      ],
      lane: None,
      heavy: true,
      retry_out_of_memory: false,
      watched: false,
      left_out: None,
      programs: Vec::new(),
      heard: Some(Arc::clone(&heard)),
    };
    let done = spawn_step(dir.path(), &step);

    assert_eq!(done.code, 0, "{}", done.output);
    assert_eq!(
      heard.long_tests(),
      [LongSeen {
        name: "far".to_owned(),
        seconds: 240,
        since: None,
      }]
    );
  }
}
