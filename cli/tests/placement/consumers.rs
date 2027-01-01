//! The consumer check waiting on both machines: it builds on the one with a seat first, answers as it does here,
//! and is built here wherever what comes back is no result of the consumers'.

use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::queue::queue_tickets;
use bmo_testbed_core::turn::{NOT_RUN_EXIT_CODE, SEATS_VARIABLE};
use bmo_testbed_core::turn_runs::TurnRuns;

use super::order::holding;
use super::*;
use crate::consumers::{WIDER, changed, checked, machine, with_step_and_build_script};
use crate::stand::with_toolchain;

// A pace whose head start outlasts the sending of the trees, for a check the order sends there first: under a
// shorter one this machine's free seat takes it meanwhile.

const PASSING: &str = "pub struct Point {\n    pub x: u32,\n}\n\npub fn added() {}\n";

struct Apart {
  _keep: tempfile::TempDir,
  dir: PathBuf,
  base: String,
}

impl Apart {
  fn new() -> Self {
    let keep = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(keep.path()).unwrap();
    let base = machine(&dir);

    Self {
      _keep: keep,
      dir,
      base,
    }
  }

  // The placed machine named, with lanes and a data root of its own, `first` run on each line sent to it.
  fn placed(&self, order: [&str; 2], far_seats: usize, first: &str) {
    let ssh = self.dir.join("ssh");
    let far = self.dir.join("far-data");

    install(
      &SSH.replace(
        "exec sh -c",
        &format!(
          "unset BMO_TESTBED_PLACED; export BMO_DATA_DIR={far} XDG_RUNTIME_DIR={far} \
           BMO_TESTBED_LOCK={far}/testbed.lock BMO_TESTBED_SEATS={far_seats} \
           BMO_CARGO_TARGET_DIR={target}\n{first}\nexec sh -c",
          far = far.display(),
          target = self.dir.join("target-there").display(),
        ),
      ),
      &ssh,
    );
    settle(&self.dir.join("data"), &ssh, "stand");

    let file = self.dir.join("data/env/placement.toml");
    let text = std::fs::read_to_string(&file).unwrap();

    std::fs::write(
      &file,
      format!(
        "{text}consumer_bench = \"{}\"\norder = [\"{}\", \"{}\"]\n",
        self.dir.join("consumer-bench").display(),
        order[0],
        order[1]
      ),
    )
    .unwrap();
  }

  fn check(&self) -> std::process::Command {
    let word = format!(".@{}", self.base);
    let mut command =
      testbed(&self.dir.join("shared"), &self.dir.join("data"), &["check", "--checkout", &word]);

    command
      .env("BMO_CARGO_TARGET_DIR", self.dir.join("target"))
      .env(SEATS_VARIABLE, "1")
      .env(MOVE_PACE_VARIABLE, "50");
    command
  }

  fn sent_first(&self, far_seats: usize, first: &str) -> std::process::Command {
    self.placed(["machine-2", &LANES.placed.here], far_seats, first);

    let mut command = self.check();

    command.env(MOVE_PACE_VARIABLE, PATIENCE.as_millis().to_string());
    command
  }

  // The check held in this machine's full lane until it has built on the other, and how long it was seen to
  // wait for a seat there.
  fn moved(&self) -> (Ran, Duration) {
    let here_lock = self.dir.join("data/testbed.lock");
    let here = holding(&here_lock, Lane::Wide);
    let far = holding(&self.dir.join("far-data/testbed.lock"), Lane::Wide);
    let run = self
      .check()
      .stdout(std::process::Stdio::piped())
      .stderr(std::process::Stdio::piped())
      .spawn()
      .map(Running)
      .unwrap();

    until(
      "the consumer check in line here",
      || {
        queue_tickets(&here_lock)
          .iter()
          .any(|ticket| ticket.holder.contains(&DEPENDENTS.consumers.holder))
      },
      PATIENCE,
    );

    let stood = Instant::now();
    let asked = || std::fs::read(self.dir.join("data/testbed/placed-state/machine-2-wide.json")).ok();

    for _ in 0..2 {
      let before = asked();

      until("a look at the placed machine", || asked() != before, PATIENCE);
    }

    let waited = stood.elapsed();

    drop(far);
    // The check's log is brought here once it ended there; the set's own steps may then have this lane.
    until(
      "the consumer check ended there",
      || {
        std::fs::read_dir(self.dir.join("data/testbed/placed/machine-2")).is_ok_and(|logs| {
          logs
            .flatten()
            .any(|log| log.file_name().to_string_lossy().starts_with("check-consumers"))
        })
      },
      PATIENCE,
    );
    drop(here);

    (finished(run), waited)
  }

  fn turn_runs(&self) -> TurnRuns {
    let recorded = self.dir.join("data/testbed/consumers");

    TurnRuns::of(
      &data_env(&self.dir.join("data")),
      &recorded.to_string_lossy(),
      &DEPENDENTS.consumers.holder,
    )
    .unwrap()
  }
}

fn failed_line(done: &Ran) -> &str {
  done.out.lines().find(|line| line.starts_with("check FAILED: app: ")).expect(&done.out)
}

#[test]
fn a_consumer_check_waiting_here_fails_on_the_placed_machine_as_it_does_here() {
  let apart = Apart::new();

  changed(&apart.dir, "used/src/lib.rs", WIDER);

  let here = checked(&apart.dir, &apart.base);

  // Its kept runs would show the check to be short, and a short one stays where it is.
  std::fs::remove_dir_all(apart.dir.join("data/testbed/turn-runs")).unwrap();
  apart.placed([&LANES.placed.here, "machine-2"], 1, "");

  let (there, _) = apart.moved();

  assert_eq!(there.code, 1, "{}\n{}", there.out, there.err);
  assert_eq!(failed_line(&there), failed_line(&here));
  assert!(there.out.contains("placed/machine-2/check-consumers"), "{}", there.out);
}

#[test]
fn what_passed_on_the_placed_machine_is_kept_here_with_the_turn_it_waited_for() {
  let apart = Apart::new();

  changed(&apart.dir, "used/src/lib.rs", PASSING);

  let first = checked(&apart.dir, &apart.base);

  assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);

  // `front` alone changes, so `app` stays passed and only `front` is left to build.
  std::fs::write(apart.dir.join("front/src/lib.rs"), "pub use app::origin;\npub fn more() {}\n").unwrap();
  git(&apart.dir.join("front"), &["commit", "-q", "-am", "more"]);
  std::fs::remove_dir_all(apart.dir.join("data/testbed/turn-runs")).unwrap();
  apart.placed([&LANES.placed.here, "machine-2"], 1, "");

  let before = apart.turn_runs().every_run().len();
  let (there, waited) = apart.moved();

  assert_eq!(there.code, 0, "{}\n{}", there.out, there.err);
  assert_eq!(there.out.matches("consumers: ok app, already checked").count(), 1, "{}", there.out);
  assert!(there.out.contains("consumers: ok front\n"), "{}", there.out);

  let runs = apart.turn_runs().every_run();

  assert_eq!(runs.len(), before + 1, "{runs:?}");

  let run = runs.last().unwrap();

  assert_eq!(run.machine.as_deref(), Some("machine-2"), "{runs:?}");
  assert_eq!(Path::new(&run.checkout), apart.dir.join("data/testbed/consumers"), "{runs:?}");
  assert!(run.waited_seconds >= waited.as_secs_f64(), "{runs:?}");

  std::fs::remove_file(apart.dir.join("data/env/placement.toml")).unwrap();

  let again = checked(&apart.dir, &apart.base);

  assert_eq!(again.code, 0, "{}\n{}", again.out, again.err);
  for name in ["app", "front"] {
    assert!(again.out.contains(&format!("consumers: ok {name}, already checked")), "{}", again.out);
  }
}

#[test]
fn a_failing_step_ends_the_consumer_build_on_the_placed_machine() {
  let apart = Apart::new();
  let started = apart.dir.join("started");
  let finished = apart.dir.join("finished");

  with_step_and_build_script(
    &apart.dir,
    &format!(
      "n=0; while [ ! -s {} ] && [ $n -lt 2400 ]; do sleep 0.1; n=$((n+1)); done; exit 3",
      started.display()
    ),
    &format!(
      "fn main() {{\n    let said = format!(\"{{}} {{}}\", std::process::id(), std::env::current_dir().unwrap().display());\n    std::fs::write({started:?}, said).unwrap();\n    std::thread::sleep(std::time::Duration::from_secs(240));\n    std::fs::write({finished:?}, \"\").unwrap();\n}}\n"
    ),
  );
  changed(&apart.dir, "used/src/lib.rs", PASSING);
  // Seats there for the set's own steps and the consumers' build at once.
  let mut command = apart.sent_first(8, "");
  let done = ran(command.env(SEATS_VARIABLE, "4"));

  assert!(!finished.exists(), "the consumer's build ran to its end: {}\n{}", done.out, done.err);
  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(done.out.contains("own-step"), "{}", done.out);
  assert!(!done.out.contains("check FAILED: app"), "{}", done.out);

  let said = std::fs::read_to_string(&started).unwrap();
  let (build, within) = said.split_once(' ').unwrap();

  assert!(Path::new(within).starts_with(apart.dir.join("far-data")), "{within}\n{}", done.err);
  until("the build there ended", || !process_alive(build.parse().unwrap()), PATIENCE);
}

#[test]
fn a_consumer_check_the_placed_machine_cannot_answer_is_built_here() {
  // An unreachable machine, then one whose testbed does not know the words.
  for first in ["exit 255", "case \"$*\" in *--build*) exit 2 ;; esac"] {
    let apart = Apart::new();

    changed(&apart.dir, "used/src/lib.rs", PASSING);
    let done = ran(&mut apart.sent_first(4, first));

    assert_eq!(done.code, 0, "{first}\n{}\n{}", done.out, done.err);
    assert!(done.out.contains("consumers: ok front"), "{first}\n{}", done.out);
  }
}

#[test]
fn a_waiting_consumer_check_whose_result_does_not_come_back_is_not_built_here() {
  let apart = Apart::new();

  changed(&apart.dir, "used/src/lib.rs", PASSING);
  let dropping =
    "case \"$*\" in *--build*) sh -c \"$*\" | grep --line-buffered -v '\"ended\"'; exit 1 ;; esac";

  apart.placed(["machine-2", &LANES.placed.here], 4, dropping);

  let file = apart.dir.join("data/env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();
  let left_out = text.replace(
    &format!("order = [\"machine-2\", \"{}\"]", LANES.placed.here),
    "order = [\"machine-2\"]\nlast_resort = \"wait\"",
  );

  assert_ne!(left_out, text);
  std::fs::write(&file, left_out).unwrap();

  let done = ran(with_toolchain(apart.check().env("HOME", &apart.dir)));

  assert_eq!(done.code, i32::from(NOT_RUN_EXIT_CODE), "{}\n{}", done.out, done.err);
}

#[test]
fn an_answer_from_the_placed_machine_with_no_end_is_built_here_again() {
  let apart = Apart::new();

  changed(&apart.dir, "used/src/lib.rs", WIDER);
  let dropping =
    "case \"$*\" in *--build*) sh -c \"$*\" | grep --line-buffered -v '\"ended\"'; exit 1 ;; esac";
  let done = ran(&mut apart.sent_first(4, dropping));

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(done.err.contains("running on machine-2"), "{}", done.err);
  assert_eq!(done.out.matches("check FAILED: app: ").count(), 1, "{}", done.out);
  assert!(!done.out.contains("placed/machine-2/check-consumers"), "{}", done.out);

  let runs = apart.turn_runs().every_run();

  assert!(matches!(&runs[..], [run] if run.machine.is_none()), "{runs:?}");
}

impl Apart {
  // A second machine listed after the first, with lanes, a data root and a consumer bench of its own.
  fn placed_twice(&self, order: [&str; 3], first: &str) {
    self.placed([order[0], order[1]], 1, first);

    let file = self.dir.join("data/env/placement.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let ssh = self.dir.join("ssh-3");
    let far = self.dir.join("far-data-3");

    install(
      &SSH.replace(
        "exec sh -c",
        &format!(
          "unset BMO_TESTBED_PLACED; export BMO_DATA_DIR={far} XDG_RUNTIME_DIR={far} \
           BMO_TESTBED_LOCK={far}/testbed.lock BMO_TESTBED_SEATS=1 BMO_CARGO_TARGET_DIR={target}\n\
           exec sh -c",
          far = far.display(),
          target = self.dir.join("target-third").display(),
        ),
      ),
      &ssh,
    );

    let named = order.map(|name| format!("\"{name}\"")).join(", ");
    let (top, _) = text.split_once("order = ").unwrap();

    std::fs::write(
      &file,
      format!(
        "{top}order = [{named}]\n[[machines]]\nmachine = \"machine-3\"\ndestination = \"stand\"\n\
         bench = \"{}\"\nssh = [\"{}\"]\ntestbed = \"{}\"\nconsumer_bench = \"{}\"\ndisk_free_gigabytes = 0.0\n",
        self.dir.join("bench-3").display(),
        ssh.display(),
        env!("CARGO_BIN_EXE_bmo-testbed"),
        self.dir.join("consumer-bench-3").display(),
      ),
    )
    .unwrap();
  }

  fn built_on(&self, machine: &str) -> bool {
    std::fs::read_dir(self.dir.join("data/testbed/placed").join(machine)).is_ok_and(|logs| {
      logs
        .flatten()
        .any(|log| log.file_name().to_string_lossy().starts_with("check-consumers"))
    })
  }
}

#[test]
fn a_consumer_check_is_built_on_whichever_of_two_placed_machines_frees_first() {
  let apart = Apart::new();

  changed(&apart.dir, "used/src/lib.rs", PASSING);
  apart.placed_twice([&LANES.placed.here, "machine-2", "machine-3"], "");

  let here_lock = apart.dir.join("data/testbed.lock");
  let here = holding(&here_lock, Lane::Wide);
  let second = holding(&apart.dir.join("far-data/testbed.lock"), Lane::Wide);
  let third = holding(&apart.dir.join("far-data-3/testbed.lock"), Lane::Wide);
  let run = apart
    .check()
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .spawn()
    .map(Running)
    .unwrap();

  until(
    "the consumer check in line here",
    || {
      queue_tickets(&here_lock)
        .iter()
        .any(|ticket| ticket.holder.contains(&DEPENDENTS.consumers.holder))
    },
    PATIENCE,
  );
  drop(third);
  until("the check ended on the third", || apart.built_on("machine-3"), PATIENCE);
  drop(here);

  let done = finished(run);

  drop(second);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(done.out.matches("consumers: ok front\n").count(), 1, "{}", done.out);
  assert!(!apart.built_on("machine-2"), "{}", done.err);
}

#[test]
fn a_consumer_check_whose_machine_breaks_under_it_ends_once_on_the_other() {
  let apart = Apart::new();

  changed(&apart.dir, "used/src/lib.rs", PASSING);

  let breaks = format!(
    "case \"$*\" in *--build*) echo \"{}\" >&2; {}; exit 255 ;; esac",
    LANES.placed.turn_came,
    reading_to_go()
  );

  apart.placed_twice(["machine-2", &LANES.placed.here, "machine-3"], &breaks);

  let here = holding(&apart.dir.join("data/testbed.lock"), Lane::Wide);
  let run = apart
    .check()
    .env(MOVE_PACE_VARIABLE, PATIENCE.as_millis().to_string())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .spawn()
    .map(Running)
    .unwrap();

  until("the check ended on the third", || apart.built_on("machine-3"), PATIENCE);
  drop(here);

  let done = finished(run);
  let broke = fill_marks(&LANES.placed.broke_passed_on, &[("machine", "machine-2")]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(done.err.contains(&broke), "{}", done.err);
  assert_eq!(done.out.matches("consumers: ok front\n").count(), 1, "{}", done.out);
}
