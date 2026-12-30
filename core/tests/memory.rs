//! A heavy command run again where the kernel killed it for want of memory (docs/testbed.md, 「Memory」):
//! each test runs the command on a machine of its own, the runs it ends with, the standing and the
//! memory each reading gives handed in, and its clock moved only by the sleeps asked of it. What the kernel
//! itself counts is read in scopes of the service manager's.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use bmo_testbed_core::fence::user_bus_refusal;
use bmo_testbed_core::memory::{
  HeavyHands, Kill, MemoryFence, MemoryLimits, OwnGroup, RunEnd, Standing, fence_reached, judge_kill,
  machine_fences, machine_oom_kills, proc_number, read_fence, run_in_turn,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::user_bus;
use bmo_testbed_core::silence::HUNG_EXIT_CODE;
use bmo_testbed_core::turn::{NOT_RUN_EXIT_CODE, Seats, TestbedTurn};

// A machine in a test: the runs it ends with, the standing each reading gives, and what it said.
struct Bench {
  turn: Option<TestbedTurn>,
  ends: VecDeque<RunEnd>,
  readings: RefCell<VecDeque<Standing>>,
  available: RefCell<VecDeque<Option<u64>>>,
  clock: Cell<f64>,
  ran: usize,
  said: Vec<String>,
  recorded: Option<(f64, f64)>,
}

impl Bench {
  fn new(ends: &[RunEnd], readings: &[Standing]) -> Self {
    Self {
      turn: Some(TestbedTurn::Inside {
        seats: Seats { held: 1, of: 1 },
      }),
      ends: ends.iter().copied().collect(),
      readings: RefCell::new(readings.iter().cloned().collect()),
      available: RefCell::new(VecDeque::new()),
      clock: Cell::new(0.0),
      ran: 0,
      said: Vec::new(),
      recorded: None,
    }
  }
}

impl HeavyHands for Bench {
  fn what(&self) -> String {
    "cargo test".to_owned()
  }

  fn take_turn(&mut self) -> TestbedTurn {
    self.turn.take().expect("one turn")
  }

  fn run(&mut self, _: &TestbedTurn) -> RunEnd {
    self.ran += 1;
    self.clock.set(self.clock.get() + 2.0);
    self.ends.pop_front().expect("a run's end")
  }

  fn standing(&self) -> Standing {
    self.readings.borrow_mut().pop_front().unwrap_or_default()
  }

  fn available_bytes(&self) -> Option<u64> {
    self.available.borrow_mut().pop_front().unwrap_or(Some(8 << 30))
  }

  fn sleep(&mut self, how_long: Duration) {
    self.clock.set(self.clock.get() + how_long.as_secs_f64());
  }

  fn now(&self) -> f64 {
    self.clock.get()
  }

  fn say(&mut self, line: &str) {
    self.said.push(line.to_owned());
  }

  fn record(&mut self, waited: f64, ran: f64) {
    self.recorded = Some((waited, ran));
  }
}

const PASSED: RunEnd = RunEnd {
  code: Some(0),
  signal: None,
};
const FAILED: RunEnd = RunEnd {
  code: Some(101),
  signal: None,
};
const KILLED: RunEnd = RunEnd {
  code: None,
  signal: Some(9),
};

const SHARED: &str = "/user.slice/job";
const DEDICATED: &str = "/user.slice/bmo-check-1-0.scope";

fn fence(cgroup: &str, reached: u64) -> MemoryFence {
  MemoryFence {
    cgroup: cgroup.to_owned(),
    ceiling_bytes: 16 << 30,
    ceiling_reached: reached,
  }
}

// A command standing in `cgroup`, its group's kill count and the machine's as given.
fn standing(cgroup: &str, own: Option<u64>, machine: Option<u64>) -> Standing {
  Standing {
    ceilings: Vec::new(),
    groups: vec![OwnGroup {
      cgroup: cgroup.to_owned(),
      kills: own,
      holds: true,
    }],
    machine_kills: machine,
  }
}

// A reading with `own` kills counted in the command's own scope, and as many on the machine.
fn own(kills: u64) -> Standing {
  standing(DEDICATED, Some(kills), Some(kills))
}

// The same in a group the command shares with others.
fn shared(kills: u64) -> Standing {
  standing(SHARED, Some(kills), Some(kills))
}

// A line as the memory turn says it, its mark ahead of it.
fn marked(line: &str) -> String {
  format!("{} {line}", LANES.memory.mark)
}

#[test]
fn a_passed_run_runs_once_and_ends_on_its_times() {
  let mut bench = Bench::new(&[PASSED], &[own(3), own(3)]);
  let mut passed = 0;
  let code = run_in_turn(&mut bench, &MemoryLimits::default(), &mut || passed += 1);

  assert_eq!((code, bench.ran, passed), (0, 1, 1));
  assert_eq!(bench.recorded, Some((0.0, 2.0)));
  assert!(bench.said.last().unwrap().starts_with(&marked("cargo test waited 0s")));
}

#[test]
fn a_failure_with_no_kill_is_the_codes_and_runs_nothing_after_it() {
  let mut bench = Bench::new(&[FAILED], &[own(3), own(3)]);
  let mut passed = 0;

  assert_eq!(run_in_turn(&mut bench, &MemoryLimits::default(), &mut || passed += 1), 101);
  assert_eq!((bench.ran, passed), (1, 0));
}

#[test]
fn a_kill_for_want_of_memory_runs_again_once_memory_frees() {
  let mut bench = Bench::new(&[KILLED, PASSED], &[own(3), own(4), own(4)]);

  bench.available = RefCell::new([Some(1 << 30), Some(7 << 30)].into());

  assert_eq!(run_in_turn(&mut bench, &MemoryLimits::default(), &mut || ()), 0);
  assert_eq!(bench.ran, 2);
  assert!(
    bench
      .said
      .iter()
      .any(|line| line.contains("failed (killed by signal 9)") && line.contains("run 1 of 4"))
  );
  assert!(
    bench
      .said
      .iter()
      .any(|line| line.contains("7.0 GB available; running cargo test again"))
  );
}

// The command's standing in `cgroup` with a ceiling of `above` or of its own, reached `reached` times.
fn ceilinged(cgroup: &str, above: &str, kills: u64, reached: u64) -> Standing {
  Standing {
    ceilings: vec![fence(above, reached)],
    ..standing(cgroup, Some(kills), Some(kills))
  }
}

#[test]
fn a_kill_at_a_fences_ceiling_is_not_run_again() {
  let readings = [ceilinged(SHARED, "/user.slice", 3, 1), ceilinged(SHARED, "/user.slice", 4, 2)];
  let mut bench = Bench::new(&[KILLED], &readings);

  assert_eq!(run_in_turn(&mut bench, &MemoryLimits::default(), &mut || ()), 1);
  assert_eq!(bench.ran, 1);
  assert!(
    bench
      .said
      .iter()
      .any(|line| line.contains("16.0 GB memory ceiling") && line.contains("/user.slice"))
  );
}

// "a failed run during which a ceiling was reached is not run again, whether or not a kill was counted"
#[test]
fn a_fences_ceiling_reached_with_no_kill_counted_is_not_run_again() {
  let readings = [ceilinged(SHARED, SHARED, 3, 1), ceilinged(SHARED, SHARED, 3, 2)];
  let mut bench = Bench::new(&[KILLED, PASSED], &readings);

  assert_eq!(run_in_turn(&mut bench, &MemoryLimits::default(), &mut || ()), 1);
  assert_eq!(bench.ran, 1);
  assert!(bench.said.iter().any(|line| line.contains(SHARED)), "{:?}", bench.said);
}

#[test]
fn a_ceiling_above_that_others_reached_is_not_the_runs() {
  let readings = [ceilinged(SHARED, "/user.slice", 3, 1), ceilinged(SHARED, "/user.slice", 3, 2)];
  let mut bench = Bench::new(&[FAILED], &readings);

  assert_eq!(run_in_turn(&mut bench, &MemoryLimits::default(), &mut || ()), 101);
  assert_eq!(bench.ran, 1);
  assert!(!bench.said.iter().any(|line| line.contains("memory ceiling")), "{:?}", bench.said);
}

#[test]
fn a_kill_counted_on_the_machine_alone_leaves_the_failure_the_codes() {
  let readings = [standing(DEDICATED, Some(0), Some(3)), standing(DEDICATED, Some(0), Some(4))];
  let mut bench = Bench::new(&[FAILED], &readings);

  assert_eq!(run_in_turn(&mut bench, &MemoryLimits::default(), &mut || ()), 101);
  assert_eq!(bench.ran, 1);
}

// "a run a signal ended and nothing took for a memory kill says so on a line naming the signal and the exit
// code it ends on, 1"
#[test]
fn a_run_a_signal_ended_with_no_kill_counted_says_the_signal_and_ends_on_one() {
  let mut bench = Bench::new(&[KILLED], &[own(3), own(3)]);
  let killed = fill_marks(
    &LANES.memory.killed,
    &[
      ("what", "cargo test"),
      ("end", &fill_marks(&LANES.memory.signal, &[("signal", "9")])),
      ("code", "1"),
    ],
  );

  assert_eq!(run_in_turn(&mut bench, &MemoryLimits::default(), &mut || ()), 1);
  assert_eq!(bench.ran, 1);
  assert!(bench.said.contains(&marked(&killed)), "{:?}", bench.said);
}

// The lines of a command whose two runs both failed on the readings.
fn spent(readings: &[Standing]) -> Vec<String> {
  let limits = MemoryLimits {
    runs: 2,
    ..MemoryLimits::default()
  };
  let mut bench = Bench::new(&[FAILED, FAILED], readings);

  assert_eq!(run_in_turn(&mut bench, &limits, &mut || ()), 1);
  assert_eq!(bench.ran, 2);

  bench.said
}

fn says(said: &[String], run: &str, whose: &str) -> bool {
  said.iter().any(|line| line.contains(run) && line.contains(whose))
}

#[test]
fn kills_of_the_command_s_own_run_it_again_until_the_runs_are_spent() {
  let said = spent(&[own(1), own(2), own(2), own(3)]);

  assert!(says(&said, "run 1 of 2", &LANES.memory.whose_own), "{said:?}");
  assert!(says(&said, "on all 2 runs", &LANES.memory.whose_own), "{said:?}");
}

#[test]
fn a_kill_in_a_shared_group_runs_again_saying_whose_it_was_is_not_known() {
  let said = spent(&[shared(1), shared(2), own(2), own(3)]);

  assert!(says(&said, "run 1 of 2", &LANES.memory.whose_unknown), "{said:?}");
  assert!(says(&said, "on all 2 runs", &LANES.memory.whose_unknown), "{said:?}");
}

#[test]
fn a_command_given_one_run_says_so_where_a_kill_ends_it() {
  let limits = MemoryLimits {
    runs: 1,
    ..MemoryLimits::default()
  };
  let mut bench = Bench::new(&[FAILED], &[own(1), own(2)]);

  assert_eq!(run_in_turn(&mut bench, &limits, &mut || ()), 1);
  assert!(says(&bench.said, "it runs only once", &LANES.memory.whose_own), "{:?}", bench.said);
}

#[test]
fn a_killed_run_waits_for_memory_however_long_it_takes_saying_so_now_and_again() {
  let limits = MemoryLimits {
    notice: Duration::from_secs(10),
    ..MemoryLimits::default()
  };
  let mut bench = Bench::new(&[KILLED, PASSED], &[own(1), own(2), own(2)]);

  bench.available = RefCell::new(std::iter::repeat_n(Some(1 << 30), 40).collect());

  assert_eq!(run_in_turn(&mut bench, &limits, &mut || ()), 0);
  assert_eq!(bench.ran, 2);
  assert!(
    bench
      .said
      .iter()
      .filter(|line| line.contains("waits for more before it runs again"))
      .count()
      > 1
  );
}

#[test]
fn a_turn_not_had_runs_nothing_and_ends_on_the_testbeds_code() {
  let mut bench = Bench::new(&[], &[]);

  bench.turn = Some(TestbedTurn::Queued {
    waited_seconds: 180.0,
    ahead: 2,
    holders: Vec::new(),
  });

  assert_eq!(run_in_turn(&mut bench, &MemoryLimits::default(), &mut || ()), NOT_RUN_EXIT_CODE);
  assert_eq!(bench.ran, 0);
  assert!(bench.said[0].starts_with(&marked("cargo test not run: the machine's turn was not had")));
}

#[test]
fn a_turn_given_up_to_the_other_side_runs_nothing_here_and_says_nothing() {
  let mut bench = Bench::new(&[], &[]);

  bench.turn = Some(TestbedTurn::Moved {
    waited_seconds: 30.0,
  });
  run_in_turn(&mut bench, &MemoryLimits::default(), &mut || ());

  assert_eq!(bench.ran, 0);
  assert!(bench.said.is_empty());
}

#[test]
fn an_unread_kill_count_takes_nothing_for_a_kill() {
  let unread = standing(DEDICATED, None, None);

  assert_eq!(judge_kill(KILLED, &unread, &unread), Kill::None);
  assert_eq!(judge_kill(PASSED, &own(3), &own(4)), Kill::None);
  assert_eq!(judge_kill(FAILED, &own(3), &own(4)), Kill::Own);
}

#[test]
fn a_group_s_own_count_not_read_leaves_a_kill_on_the_machine_of_unknown_owner() {
  let before = standing(DEDICATED, None, Some(3));

  assert_eq!(judge_kill(FAILED, &before, &own(4)), Kill::Unknown);
  assert_eq!(judge_kill(FAILED, &before, &own(3)), Kill::None);
}

// "a command ended as hung is not run again, since it would hang again"
#[test]
fn a_run_ended_as_hung_is_never_taken_for_a_kill() {
  let hung = RunEnd {
    code: Some(i32::from(HUNG_EXIT_CODE)),
    signal: None,
  };

  assert_eq!(judge_kill(hung, &own(3), &own(4)), Kill::None);
}

// A command that misses its fence during a run stands beside its starter from then on, counted from before.
#[test]
fn a_group_the_command_came_to_stand_in_during_the_run_is_counted() {
  let at = |holds: bool, kills: u64| {
    let mut reading = standing(DEDICATED, Some(0), Some(kills));

    reading.groups.push(OwnGroup {
      cgroup: SHARED.to_owned(),
      kills: Some(kills),
      holds,
    });
    reading
  };

  assert_eq!(judge_kill(FAILED, &at(false, 1), &at(true, 2)), Kill::Unknown);
  assert_eq!(judge_kill(FAILED, &at(false, 1), &at(false, 2)), Kill::None);
}

#[test]
fn reads_a_group_s_own_kill_count_where_it_has_one() {
  let root = tempfile::tempdir().unwrap();
  let dir = root.path().join("work.slice/bmo-run-7.scope");

  std::fs::create_dir_all(&dir).unwrap();
  std::fs::write(dir.join("memory.events.local"), "oom 2\noom_kill 5\n").unwrap();

  assert_eq!(OwnGroup::read(root.path(), "/work.slice/bmo-run-7.scope", true).kills, Some(5));
  assert_eq!(OwnGroup::read(root.path(), "/gone.scope", true).kills, None);
}

#[test]
fn reads_a_kernel_listing_by_its_name() {
  let dir = tempfile::tempdir().unwrap();
  let file = dir.path().join("meminfo");

  std::fs::write(&file, "MemTotal:       32000 kB\nMemAvailable:    2048 kB\n").unwrap();

  assert_eq!(proc_number(&file, "MemAvailable"), Some(2048));
  assert_eq!(proc_number(&file, "SwapTotal"), None);
}

// "a group with a ceiling, and its own count of reaching it"
#[test]
fn reads_a_group_as_a_fence_only_where_it_has_a_ceiling() {
  let root = tempfile::tempdir().unwrap();
  let lay = |group: &str, ceiling: &str| {
    let dir = root.path().join(group);

    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("memory.max"), ceiling).unwrap();
    std::fs::write(dir.join("memory.events.local"), "low 0\nhigh 0\nmax 9\noom 2\noom_kill 5\n").unwrap();
  };

  lay("work.slice/step.scope", "1073741824\n");
  lay("open.slice", "max\n");

  assert_eq!(
    read_fence(root.path(), "/work.slice/step.scope"),
    Some(MemoryFence {
      cgroup: "/work.slice/step.scope".to_owned(),
      ceiling_bytes: 1 << 30,
      ceiling_reached: 2,
    })
  );
  assert_eq!(read_fence(root.path(), "/open.slice"), None);
  assert_eq!(read_fence(root.path(), "/gone.scope"), None);
}

const SCOPED: &str = "BMO_TESTBED_MEMORY_TEST_SCOPED";
const OVERRUNNING: &str = "BMO_TESTBED_MEMORY_TEST_OVERRUNNING";
const SCOPE_BYTES: u64 = 64 << 20;

// Writes past its scope's ceiling, offered to the kernel ahead of whoever waits on it.
#[test]
fn overrunning_stand_in() {
  if std::env::var_os(OVERRUNNING).is_none() {
    return;
  }

  std::fs::write("/proc/self/oom_score_adj", "1000").unwrap();
  std::hint::black_box(vec![1u8; 384 << 20]);
}

// Stands in a scope with the overrunning child and only waits on it: a process asking for memory while the
// killed one's is still being given back may be killed too.
#[test]
fn scoped_waiter_stand_in() {
  let Some(told) = std::env::var_os(SCOPED) else { return };
  let before = machine_fences();
  let ended = Command::new(std::env::current_exe().unwrap())
    .args(["--exact", "memory::overrunning_stand_in", "--test-threads", "1"])
    .env(OVERRUNNING, "1")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .status()
    .unwrap();
  let after = machine_fences();
  let own = std::fs::read_to_string("/proc/self/cgroup").unwrap();
  let reached = fence_reached(&before, &after).expect("a ceiling reached");

  assert_eq!(ended.signal(), Some(9));
  assert_eq!(reached.cgroup, own.trim().trim_start_matches("0::"));
  assert_eq!(reached.ceiling_bytes, SCOPE_BYTES);
  std::fs::write(told, "judged").unwrap();
}

// This test binary's `test` run with `name` set, in a scope of its own with a ceiling of `SCOPE_BYTES`.
fn in_a_small_scope(test: &str, name: &str, value: impl AsRef<std::ffi::OsStr>) -> Output {
  Command::new("systemd-run")
    .args([
      "--user",
      "--scope",
      "--quiet",
      "--collect",
      "-p",
      "MemorySwapMax=0",
      "-p",
      "OOMPolicy=continue",
    ])
    .arg("-p")
    .arg(format!("MemoryMax={SCOPE_BYTES}"))
    .arg("--")
    .arg(std::env::current_exe().unwrap())
    .args(["--exact", test, "--test-threads", "1"])
    .env_clear()
    .envs(user_bus())
    .env(name, value)
    .stdin(Stdio::null())
    .output()
    .unwrap()
}

// "the local `oom` event, which only that group's ceiling raises"
#[test]
fn a_child_killed_at_a_scope_s_ceiling_is_read_as_that_fence_reached() {
  if user_bus_refusal(&user_bus()).is_some() {
    return;
  }

  let dir = tempfile::tempdir().unwrap();
  let told = dir.path().join("told");
  let done = in_a_small_scope("memory::scoped_waiter_stand_in", SCOPED, &told);
  let said = String::from_utf8_lossy(&done.stdout);

  assert!(done.status.success(), "{said}{}", String::from_utf8_lossy(&done.stderr));
  assert!(Path::new(&told).is_file(), "{said}");
}

const BESIDE: &str = "BMO_TESTBED_MEMORY_TEST_BESIDE";

// The machine's own readings for a command whose run fails while the kernel kills in a scope beside it.
struct Beside {
  bench: Bench,
}

impl HeavyHands for Beside {
  fn what(&self) -> String {
    self.bench.what()
  }

  fn take_turn(&mut self) -> TestbedTurn {
    self.bench.take_turn()
  }

  fn run(&mut self, turn: &TestbedTurn) -> RunEnd {
    let before = machine_oom_kills();
    let done = in_a_small_scope("memory::overrunning_stand_in", OVERRUNNING, "1");

    assert!(!done.status.success());
    assert!(machine_oom_kills() > before, "no kill was counted on the machine");

    self.bench.run(turn)
  }

  fn standing(&self) -> Standing {
    Standing::read(None)
  }

  fn available_bytes(&self) -> Option<u64> {
    self.bench.available_bytes()
  }

  fn sleep(&mut self, how_long: Duration) {
    self.bench.sleep(how_long);
  }

  fn now(&self) -> f64 {
    self.bench.now()
  }

  fn say(&mut self, line: &str) {
    self.bench.say(line);
  }

  fn record(&mut self, waited: f64, ran: f64) {
    self.bench.record(waited, ran);
  }
}

// Stands in a scope of its own, so no other test's child shares its group.
#[test]
fn beside_stand_in() {
  let Some(told) = std::env::var_os(BESIDE) else { return };
  let mut hands = Beside {
    bench: Bench::new(&[FAILED], &[]),
  };

  assert_eq!(run_in_turn(&mut hands, &MemoryLimits::default(), &mut || ()), 101);
  assert_eq!(hands.bench.ran, 1);
  std::fs::write(told, "judged").unwrap();
}

#[test]
fn a_run_failed_while_a_scope_beside_it_ran_out_of_memory_ends_after_that_run() {
  if user_bus_refusal(&user_bus()).is_some() {
    return;
  }

  let dir = tempfile::tempdir().unwrap();
  let told = dir.path().join("told");
  // Its own ceiling is far above what it takes, so only its child's scope runs out.
  let done = Command::new("systemd-run")
    .args(["--user", "--scope", "--quiet", "--collect", "-p", "MemoryAccounting=yes", "--"])
    .arg(std::env::current_exe().unwrap())
    .args(["--exact", "memory::beside_stand_in", "--test-threads", "1"])
    .env_clear()
    .envs(user_bus())
    .env(BESIDE, &told)
    .stdin(Stdio::null())
    .output()
    .unwrap();
  let said = String::from_utf8_lossy(&done.stdout);

  assert!(done.status.success(), "{said}{}", String::from_utf8_lossy(&done.stderr));
  assert!(Path::new(&told).is_file(), "{said}");
}
