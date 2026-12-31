//! A command's memory peak (docs/testbed.md, 「Memory」): kept by repository and command, read back as what
//! its next run takes, and measured while it holds its seat; and the gate's verdict on one more command.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bmo_testbed_core::memory::proc_number;
use bmo_testbed_core::memory_gate::{
  PeakRecord, Readings, Running, Seated, TestSpan, TestsTook, Verdict, judge, running, short_gives_way,
  short_still_to_take, still_to_take, unheld_pressure, with_resident,
};
use bmo_testbed_core::memory_held::{Holder, Stall, holders};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::own_process_mark;
use bmo_testbed_core::queue::{QueueTicket, now_ms, queue_tickets};
use bmo_testbed_core::short_run::Invocation;
use bmo_testbed_core::turn::{
  Env, Lane, OVERRUN_VARIABLE, SEAT_FREE_VARIABLE, SEATS_VARIABLE, TestbedTurn, TurnAsk, TurnEntry,
  over_lock_path, read_queue, take_turn,
};
use bmo_testbed_core::turn_runs::{TurnRun, TurnRuns};

use crate::stand::{TakenDown, until};

fn env_in(data: &Path) -> Env {
  Env::from([
    ("BMO_DATA_DIR".to_owned(), data.to_string_lossy().into_owned()),
    (SEATS_VARIABLE.to_owned(), "1".to_owned()),
  ])
}

fn checkout(dir: &Path, name: &str) -> String {
  let root = dir.join(name);

  std::fs::create_dir_all(&root).unwrap();
  std::fs::write(root.join("testbed.toml"), "testbed = 0\nname = \"sample\"\n").unwrap();
  root.to_string_lossy().into_owned()
}

#[test]
fn another_checkout_of_a_repository_reads_the_same_expectation_and_the_oldest_peak_gives_way() {
  let dir = tempfile::tempdir().unwrap();
  let env = env_in(dir.path());
  let record = PeakRecord::of(&env, &checkout(dir.path(), "one"), "a check").unwrap();
  let other = PeakRecord::of(&env, &checkout(dir.path(), "two"), "a check").unwrap();
  let kept = LANES.memory_gate.kept_peaks;

  record.keep(900);

  for _ in 1..kept {
    record.keep(100);
  }

  assert_eq!(other.expected_bytes(), Some(900));

  other.keep(100);

  assert_eq!(record.expected_bytes(), Some(100));
}

#[test]
fn a_record_that_does_not_read_is_no_record() {
  let dir = tempfile::tempdir().unwrap();
  let record = PeakRecord::of(&env_in(dir.path()), &checkout(dir.path(), "one"), "a check").unwrap();

  record.keep(100);

  for file in std::fs::read_dir(dir.path().join("testbed/memory-peaks")).unwrap() {
    std::fs::write(file.unwrap().path(), "not a record").unwrap();
  }

  assert_eq!(record.expected_bytes(), None);
}

const HELD_BYTES: u64 = 64 << 20;
const HOLD: &str = "BMO_TESTBED_MEMORY_TEST_HOLD";

// The stand-in a run of this binary plays where a test asks for it: it holds its memory until it is killed.
#[test]
fn memory_holder_stand_in() {
  if std::env::var_os(HOLD).is_none() {
    return;
  }

  let held = vec![1u8; HELD_BYTES as usize];

  std::thread::sleep(Duration::from_secs(600));
  drop(std::hint::black_box(held));
}

// Held by each test whose stand-ins write memory, so they never run beside each other.
fn writing_memory() -> MutexGuard<'static, ()> {
  static WRITING: Mutex<()> = Mutex::new(());

  WRITING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn holding_memory() -> TakenDown {
  let child = Command::new(std::env::current_exe().unwrap())
    .args(["--exact", "memory_gate::memory_holder_stand_in", "--test-threads", "1"])
    .env(HOLD, "1")
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
  let status = format!("/proc/{}/status", child.id());
  let child = TakenDown(child);

  until("the stand-in's memory", || {
    proc_number(Path::new(&status), "RssAnon").unwrap_or(0) * 1024 >= HELD_BYTES
  });

  child
}

fn turn(lock: &Path, env: Env, checkout: &str) -> TestbedTurn {
  take_turn(&TurnAsk {
    command: "a check".to_owned(),
    invocation: None,
    lane: Lane::Wide,
    say: &|_| {},
    path: Some(lock.to_path_buf()),
    env,
    checkout: checkout.to_owned(),
    poll: Some(Duration::from_millis(5)),
    notice_seconds: Some(0.05),
  })
}

#[test]
fn a_seat_let_go_keeps_its_command_s_peak_and_the_next_ticket_carries_it() {
  let _writing = writing_memory();
  let dir = tempfile::tempdir().unwrap();
  let lock = dir.path().join("testbed.lock");
  let checkout = checkout(dir.path(), "one");
  let first = turn(&lock, env_in(dir.path()), &checkout);
  let mut child = holding_memory();

  drop(first);
  child.0.kill().unwrap();
  child.0.wait().unwrap();

  let second = turn(&lock, env_in(dir.path()), &checkout);
  let expected = read_queue(&lock).holder().and_then(|holder| holder.expected_bytes);

  assert!(expected.is_some_and(|bytes| bytes >= HELD_BYTES), "{expected:?}");
  drop(second);
}

const GB: u64 = 1 << 30;

#[test]
fn a_seat_let_go_keeps_the_peak_seen_since_its_tests_started() {
  let _writing = writing_memory();
  let dir = tempfile::tempdir().unwrap();
  let env = env_in(dir.path());
  let checkout = checkout(dir.path(), "one");
  let first = turn(&dir.path().join("testbed.lock"), env.clone(), &checkout);
  let mut child = holding_memory();

  drop(first);
  child.0.kill().unwrap();
  child.0.wait().unwrap();

  let kept = PeakRecord::of_tests(&env, &checkout, "a check").unwrap().expected_bytes();

  assert!(kept.is_some_and(|bytes| bytes >= HELD_BYTES), "{kept:?}");
}

#[test]
fn a_test_time_leaves_out_what_ran_before_the_tests_and_stands_for_tests_no_look_saw() {
  let taken = Instant::now();
  let at = |seconds| taken + Duration::from_secs(seconds);
  let mut built = TestSpan::from(taken);

  built.look(at(3), false, 9 * GB);
  built.look(at(6), false, 9 * GB);
  built.look(at(9), true, GB);
  built.look(at(12), false, 2 * GB);

  assert_eq!(
    built.took(at(13)),
    TestsTook {
      seconds: 7.0,
      bytes: Some(2 * GB),
    }
  );
  assert_eq!(
    TestSpan::from(taken).took(at(2)),
    TestsTook {
      seconds: 2.0,
      bytes: None,
    }
  );
}

// The seated ticket of the one seat at `lock`, and what it expects its command to take.
fn seated(lock: &Path) -> (QueueTicket, Option<u64>) {
  let ticket = queue_tickets(lock).into_iter().find(|ticket| ticket.seated).unwrap();
  let entry: TurnEntry = serde_json::from_str(&ticket.holder).unwrap();

  (ticket, entry.expected_bytes)
}

// A command expected to take 8 GB whose tests start while it holds its seat, having taken `tests` once they had
// started before: what its ticket expects after the look that saw them.
fn expected_once_tests_run(tests: Option<u64>) -> Option<u64> {
  let _writing = writing_memory();
  let dir = tempfile::tempdir().unwrap();
  let env = env_in(dir.path());
  let lock = dir.path().join("testbed.lock");
  let checkout = checkout(dir.path(), "one");

  PeakRecord::of(&env, &checkout, "a check").unwrap().keep(8 * GB);

  if let Some(bytes) = tests {
    PeakRecord::of_tests(&env, &checkout, "a check").unwrap().keep(bytes);
  }

  let first = turn(&lock, env, &checkout);

  assert_eq!(seated(&lock).1, Some(8 * GB));

  let mut child = holding_memory();
  // A peak told means a look has seen the child and settled the ticket.
  until("a look", || first.peak_bytes().is_some());

  let (_, expected) = seated(&lock);

  child.0.kill().unwrap();
  child.0.wait().unwrap();
  drop(first);
  expected
}

#[test]
fn tests_starting_lower_the_seated_ticket_to_what_they_took_before() {
  assert_eq!(expected_once_tests_run(Some(GB)), Some(GB));
}

#[test]
fn tests_never_measured_leave_the_expectation() {
  assert_eq!(expected_once_tests_run(None), Some(8 * GB));
}

// Readings every rule of which lets the command start.
fn calm() -> Readings {
  Readings {
    floor: 4 * GB,
    front: false,
    own_build: false,
    yields: false,
    held: true,
    pressure: Some(0.0),
    available: Some(20 * GB),
    remaining: 8 * GB,
    expected: None,
    short_remaining: None,
  }
}

#[test]
fn a_measured_short_command_starts_where_it_and_the_floor_fit_beside_the_other_short_ones() {
  let tenths = |count: u64| count * GB / 10;
  let short = Readings {
    available: Some(tenths(149)),
    remaining: tenths(126),
    expected: Some(tenths(6)),
    short_remaining: Some(0),
    ..calm()
  };

  assert_eq!(judge(&short), Verdict::Start);
  assert!(matches!(
    judge(&Readings {
      available: Some(tenths(45)),
      ..short
    }),
    Verdict::Short { .. }
  ));

  for unchanged in [
    Readings {
      expected: None,
      ..short
    },
    Readings {
      short_remaining: None,
      ..short
    },
  ] {
    assert!(matches!(judge(&unchanged), Verdict::Short { .. }), "{unchanged:?}");
  }
}

#[test]
fn an_own_build_needs_only_what_its_runs_took() {
  let tight = Readings {
    available: Some(10 * GB),
    expected: Some(GB),
    ..calm()
  };
  let own = Readings {
    own_build: true,
    ..tight
  };

  assert_eq!(judge(&own), Verdict::Start);
  assert!(matches!(judge(&tight), Verdict::Short { needed, .. } if needed == 4 * GB));
  assert!(matches!(
    judge(&Readings {
      expected: Some(3 * GB),
      ..own
    }),
    Verdict::Short { .. }
  ));
  assert!(matches!(
    judge(&Readings {
      expected: None,
      ..own
    }),
    Verdict::Short { needed, .. } if needed == 4 * GB
  ));
  assert!(matches!(
    judge(&Readings {
      pressure: Some(LANES.memory_gate.thrashing_percent as f64),
      ..own
    }),
    Verdict::Thrashing { .. }
  ));
}

#[test]
fn two_short_commands_never_count_the_same_memory() {
  let seat = |expected, short| Seated { expected, short };
  let second = |processes: &[(Vec<Seated>, u64)]| {
    judge(&Readings {
      available: Some(15 * GB / 2),
      remaining: 12 * GB,
      expected: Some(2 * GB),
      short_remaining: Some(short_still_to_take(processes, 4 * GB)),
      ..calm()
    })
  };
  let large = (vec![seat(Some(12 * GB), false)], 0);

  assert_eq!(second(std::slice::from_ref(&large)), Verdict::Start);
  assert!(matches!(second(&[large, (vec![seat(Some(2 * GB), true)], 0)]), Verdict::Short { .. }));
  // What a short command already holds is off what it still takes, unless its tree holds other seats too.
  assert_eq!(short_still_to_take(&[(vec![seat(Some(2 * GB), true)], GB)], 4 * GB), GB);
  assert_eq!(
    short_still_to_take(&[(vec![seat(Some(2 * GB), true), seat(Some(8 * GB), false)], GB)], 4 * GB),
    2 * GB
  );
}

#[test]
fn the_gate_keeps_its_rules_in_order() {
  let thrashing = LANES.memory_gate.thrashing_percent as f64;
  let strained = Readings {
    yields: true,
    pressure: Some(thrashing),
    available: Some(0),
    ..calm()
  };

  assert_eq!(judge(&calm()), Verdict::Start);
  assert_eq!(
    judge(&Readings {
      floor: 0,
      ..strained
    }),
    Verdict::Start
  );
  assert_eq!(
    judge(&Readings {
      front: true,
      ..strained
    }),
    Verdict::Start
  );
  assert_eq!(
    judge(&Readings {
      held: false,
      ..strained
    }),
    Verdict::Yield
  );
  assert_eq!(
    judge(&Readings {
      yields: false,
      held: false,
      ..strained
    }),
    Verdict::Start
  );
  assert_eq!(
    judge(&Readings {
      yields: false,
      ..strained
    }),
    Verdict::Thrashing { percent: thrashing }
  );
  assert_eq!(
    judge(&Readings {
      expected: Some(13 * GB),
      ..calm()
    }),
    Verdict::Short {
      available: 20 * GB,
      remaining: 8 * GB,
      needed: 13 * GB,
    }
  );
  assert_eq!(
    judge(&Readings {
      expected: Some(12 * GB),
      ..calm()
    }),
    Verdict::Start
  );
  assert!(matches!(
    judge(&Readings {
      remaining: 17 * GB,
      ..calm()
    }),
    Verdict::Short { needed, .. } if needed == 4 * GB
  ));
  assert_eq!(
    judge(&Readings {
      pressure: None,
      available: None,
      ..calm()
    }),
    Verdict::Start
  );
}

#[test]
fn a_build_swapped_out_still_has_that_memory_to_take() {
  let mib = 1u64 << 20;

  assert_eq!(still_to_take(&[Some(8_200 * mib)], 900 * mib, 4 * GB), 7_300 * mib);
  assert_eq!(still_to_take(&[Some(GB), None], 2 * GB, 4 * GB), 3 * GB);
  assert_eq!(still_to_take(&[Some(GB)], 2 * GB, 4 * GB), 0);
}

#[test]
fn without_short_commands_their_memory_is_given_back_and_nothing_of_theirs_is_left_to_take() {
  let seat = |expected, short| Seated { expected, short };
  let processes = [
    (vec![seat(None, true)], 3 * GB),
    (vec![seat(Some(8 * GB), false), seat(Some(GB), true)], 2 * GB),
  ];

  assert_eq!(
    running(&processes, 4 * GB, false),
    Running {
      held: true,
      remaining: 8 * GB,
      given_back: 0,
    }
  );
  assert_eq!(
    running(&processes, 4 * GB, true),
    Running {
      held: true,
      remaining: 6 * GB,
      given_back: 3 * GB,
    }
  );
}

// "A short command looks at the foremost such ticket alone, and gives way only where that one would start by
// these rules were no short command running"
#[test]
fn a_short_command_gives_way_only_to_a_waiter_that_would_start_without_the_short_ones() {
  let seat = |expected, short| Seated { expected, short };
  let processes = [(vec![seat(Some(8 * GB), false)], 0), (vec![seat(None, true)], 3 * GB)];

  assert!(!short_gives_way(false, Some(16 * GB), &calm(), &processes));
  assert!(short_gives_way(false, Some(13 * GB), &calm(), &processes));
}

// Lines of the machine's own at a lock in `dir`, whose memory gate asks for one gigabyte.
struct Lines {
  lock: PathBuf,
  env: Env,
  checkout: String,
}

impl Lines {
  fn in_dir(dir: &Path) -> Self {
    let lock = dir.join("testbed.lock");
    let mut env = env_in(dir);

    env.insert(SEATS_VARIABLE.to_owned(), "2".to_owned());
    env.insert(SEAT_FREE_VARIABLE.to_owned(), "1".to_owned());
    env.insert("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned());

    let checkout = checkout(dir, "one");

    TurnRuns::of(&env, &checkout, "quick").unwrap().keep(TurnRun {
      waited_seconds: 0.0,
      ran_seconds: 1.0,
      short: false,
      ended: now_ms(),
      ..TurnRun::default()
    });

    Self {
      lock,
      env,
      checkout,
    }
  }

  fn take(&self, command: &'static str) -> JoinHandle<TestbedTurn> {
    let (env, checkout) = (self.env.clone(), self.checkout.clone());

    std::thread::spawn(move || {
      take_turn(&TurnAsk {
        command: command.to_owned(),
        invocation: None,
        lane: Lane::Wide,
        say: &|_| {},
        path: None,
        env,
        checkout,
        poll: Some(Duration::from_millis(5)),
        notice_seconds: Some(0.05),
      })
    })
  }

  // The build of the checkout's own binary, its one kept peak a byte.
  fn take_own_build(&self) -> JoinHandle<TestbedTurn> {
    let (env, checkout) = (self.env.clone(), self.checkout.clone());

    PeakRecord::of(&env, &checkout, "own").unwrap().keep(1);

    std::thread::spawn(move || {
      take_turn(&TurnAsk {
        command: "own".to_owned(),
        invocation: Some(Invocation {
          words: vec!["cargo".to_owned(), "build".to_owned()],
          dir: PathBuf::from(&checkout),
          own_build: true,
          stands_built: None,
        }),
        lane: Lane::Wide,
        say: &|_| {},
        path: None,
        env,
        checkout,
        poll: Some(Duration::from_millis(5)),
        notice_seconds: Some(0.05),
      })
    })
  }

  // A waiter of the wide lane who asked a second ago and whose command no machine has the memory for.
  fn stand_large_waiter(&self) -> PathBuf {
    self.stand_waiter(1 << 62)
  }

  // A waiter of the wide lane who asked a second ago, its command expected to take `bytes`.
  fn stand_waiter(&self, bytes: u64) -> PathBuf {
    let me = i64::from(std::process::id());
    let asked = now_ms() - 1000;
    let entry = TurnEntry {
      pid: me,
      asked,
      process_start: own_process_mark(),
      expected_bytes: Some(bytes),
      why: None,
      ..TurnEntry::default()
    };
    let queue = PathBuf::from(format!("{}.queue", self.lock.display()));
    let ticket = queue.join(format!("{asked:015}-000001-{me}"));

    std::fs::create_dir_all(&queue).unwrap();
    std::fs::write(&ticket, serde_json::to_string(&entry).unwrap()).unwrap();
    ticket
  }
}

#[track_caller]
fn had_soon(turn: JoinHandle<TestbedTurn>) -> TestbedTurn {
  until("the turn", || turn.is_finished());

  turn.join().unwrap()
}

#[test]
fn a_short_command_does_not_give_way_to_a_wide_waiter_the_moved_ones_keep_out() {
  let dir = tempfile::tempdir().unwrap();
  let lines = Lines::in_dir(dir.path());
  let mut overrunning = Lines {
    lock: lines.lock.clone(),
    env: lines.env.clone(),
    checkout: lines.checkout.clone(),
  };

  overrunning.env.insert(OVERRUN_VARIABLE.to_owned(), "0".to_owned());

  let wide = had_soon(lines.take("wide"));
  let moved = had_soon(overrunning.take("quick"));
  until("the move", || !read_queue(&over_lock_path(&lines.env)).holders.is_empty());

  let waiter = lines.take("other");

  std::thread::sleep(Duration::from_millis(200));
  assert!(!waiter.is_finished(), "one wide command and one moved come to the two seats");
  assert!(had_soon(lines.take("quick")).had());

  drop((wide, moved));
  assert!(had_soon(waiter).had());
}

#[test]
fn a_short_command_gives_way_to_a_large_waiter_that_only_the_short_ones_keep_out() {
  let dir = tempfile::tempdir().unwrap();
  let lines = Lines::in_dir(dir.path());
  let first = had_soon(lines.take("quick"));
  let ticket = lines.stand_large_waiter();
  let next = lines.take("quick");

  std::thread::sleep(Duration::from_millis(200));
  assert!(!next.is_finished(), "the waiter would start were no short command running");

  // With no seat held either, the next starts without a reading of this machine's memory.
  drop(first);
  std::fs::remove_file(ticket).unwrap();

  assert!(had_soon(next).had());
}

#[test]
fn an_own_build_starts_on_less_than_the_floor_and_gives_way_only_to_a_waiter_that_could_start() {
  let dir = tempfile::tempdir().unwrap();
  let mut lines = Lines::in_dir(dir.path());
  // Measured, so it is not taken to use the floor.
  PeakRecord::of(&lines.env, &lines.checkout, "wide").unwrap().keep(1);

  let wide = had_soon(lines.take("wide"));
  let large = lines.stand_large_waiter();

  // Past a large waiter that memory keeps in place.
  drop(had_soon(lines.take_own_build()));
  std::fs::remove_file(large).unwrap();

  let able = lines.stand_waiter(1);
  let build = lines.take_own_build();

  std::thread::sleep(Duration::from_millis(200));
  assert!(!build.is_finished(), "the waiter ahead could start");
  std::fs::remove_file(able).unwrap();
  drop(had_soon(build));

  // A floor no machine has.
  lines.env.insert(SEAT_FREE_VARIABLE.to_owned(), (1u64 << 30).to_string());

  let other = lines.take("other");

  drop(had_soon(lines.take_own_build()));
  assert!(!other.is_finished(), "every other command needs the floor");
  drop(wide);
  assert!(had_soon(other).had());
}

fn group(root: &Path, name: &str, files: &[(&str, &str)]) {
  let dir = root.join(name);

  std::fs::create_dir_all(&dir).unwrap();

  for (file, text) in files {
    std::fs::write(dir.join(file), text).unwrap();
  }
}

#[test]
fn the_pressure_of_a_held_group_is_left_out() {
  let dir = tempfile::tempdir().unwrap();
  let (root, machine) = (dir.path().join("cgroup"), dir.path().join("pressure"));
  let stalled = "some avg10=60.00 avg60=1.00 avg300=0.00 total=1\n";
  let calm = "some avg10=2.00 avg60=1.00 avg300=0.00 total=1\n";

  std::fs::write(&machine, stalled).unwrap();
  group(&root, "slice", &[("memory.high", "max\n"), ("memory.pressure", stalled)]);
  group(&root, "slice/large", &[("memory.high", "max\n"), ("memory.pressure", stalled)]);
  group(&root, "other", &[("memory.pressure", calm)]);

  assert_eq!(unheld_pressure(&machine, &root), Some(60.0));

  std::fs::write(root.join("slice/large/memory.high"), "1048576\n").unwrap();
  group(&root, "slice/small", &[("memory.pressure", calm)]);

  assert_eq!(unheld_pressure(&machine, &root), Some(2.0));
}

#[test]
fn a_stall_is_told_once_after_its_span_and_again_only_as_a_new_one() {
  let dir = tempfile::tempdir().unwrap();
  let stall = Stall::of(dir.path());
  let gate = &LANES.memory_gate;
  let step = gate.held_gap_seconds as i64 * 1000;
  let span = gate.held_tell_seconds as i64 * 1000;
  let began = now_ms();
  let told = |from: i64| -> Vec<Option<i64>> {
    (0..=span / step).map(|look| stall.looked(from + look * step)).collect()
  };
  let once = |from: i64| {
    let mut answers = vec![None; (span / step) as usize];

    answers.push(Some(from));
    answers
  };

  assert_eq!(told(began), once(began));
  assert_eq!(stall.looked(began + span + 1), None);

  let again = began + span + 1 + step + 1;

  assert_eq!(told(again), once(again));
}

#[test]
fn the_groups_holding_the_most_are_named_with_their_largest_program() {
  let dir = tempfile::tempdir().unwrap();
  let (root, proc) = (dir.path().join("cgroup"), dir.path().join("proc"));
  let counted = |name: &str, anon: u64, file: u64, swap: u64| {
    let stat = format!("anon {anon}\nfile {file}\nshmem 1\n");

    group(
      &root,
      name,
      &[
        ("memory.current", "0\n"),
        ("memory.stat", &stat),
        ("memory.swap.current", &format!("{swap}\n")),
      ],
    );
  };

  counted("system.slice", 9000, 0, 0);
  counted("system.slice/cache.service", 10, 9000, 0);
  counted("system.slice/session.service", 500, 0, 200);
  counted("system.slice/small.scope", 50, 0, 0);
  group(&root, "system.slice/session.service/run", &[("cgroup.procs", "11\n12\n")]);
  group(&proc, "11", &[("status", "RssAnon:\t10 kB\n"), ("comm", "shell\n")]);
  group(&proc, "12", &[("status", "RssAnon:\t900 kB\n"), ("comm", "browser\n")]);

  let found = holders(&root, &proc, 2);

  assert_eq!(
    found,
    [
      Holder {
        unit: "session.service".to_owned(),
        memory_bytes: 501,
        swap_bytes: 200,
        program: "browser".to_owned(),
        pid: 12,
        group: root.join("system.slice/session.service"),
        ..Holder::default()
      },
      Holder {
        unit: "small.scope".to_owned(),
        memory_bytes: 51,
        group: root.join("system.slice/small.scope"),
        ..Holder::default()
      },
    ]
  );
}

const APART: &str = "BMO_TESTBED_MEMORY_TEST_APART";
const APART_BYTES: u64 = 256 << 20;

// Three seats at the lock in `dir`.
fn apart_env(dir: &Path) -> Env {
  let mut env = env_in(dir);

  env.insert(SEATS_VARIABLE.to_owned(), "3".to_owned());
  env
}

fn apart_stand_in(name: &str, dir: &Path) -> TakenDown {
  let child = Command::new(std::env::current_exe().unwrap())
    .args(["--exact", name, "--test-threads", "1"])
    .env(APART, dir)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();

  TakenDown(child)
}

// A file a stand-in writes whole, so it says all of it once it stands.
fn written(file: &Path) -> String {
  until("a stand-in's word", || file.exists());
  std::fs::read_to_string(file).unwrap()
}

fn write_whole(file: &Path, text: &str) {
  let part = file.with_extension("part");

  std::fs::write(&part, text).unwrap();
  std::fs::rename(part, file).unwrap();
}

// Waits until the pipe its starter holds ends.
fn until_let_go() {
  std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
}

// A seat of its own, taken under another holder's, with memory held under it.
#[test]
fn inner_seat_stand_in() {
  let Some(dir) = std::env::var_os(APART).map(PathBuf::from) else { return };
  let mut env = apart_env(&dir);

  env.insert(SEAT_FREE_VARIABLE.to_owned(), "0".to_owned());

  let seat = turn(&dir.join("testbed.lock"), env, &checkout(&dir, "one"));
  let held = vec![1u8; APART_BYTES as usize];

  write_whole(&dir.join("inner-ready"), &std::process::id().to_string());
  until_let_go();
  drop((std::hint::black_box(held), seat));
}

// A seat with a small command under it and another holder beside that, telling the peak it was seen to hold.
#[test]
fn outer_seat_stand_in() {
  let Some(dir) = std::env::var_os(APART).map(PathBuf::from) else { return };
  let seat = turn(&dir.join("testbed.lock"), apart_env(&dir), &checkout(&dir, "one"));
  let mut inner = apart_stand_in("memory_gate::inner_seat_stand_in", &dir);

  written(&dir.join("inner-ready"));

  let mut small = holding_memory();

  until("a look at the held memory", || seat.peak_bytes().is_some_and(|peak| peak >= HELD_BYTES));

  write_whole(&dir.join("peak"), &seat.peak_bytes().unwrap().to_string());
  until_let_go();
  small.0.kill().unwrap();
  small.0.wait().unwrap();
  drop(inner.0.stdin.take());
  inner.0.wait().unwrap();
}

#[test]
fn a_holder_under_another_s_seat_is_counted_once() {
  let _writing = writing_memory();
  let dir = tempfile::tempdir().unwrap();
  let mut outer = apart_stand_in("memory_gate::outer_seat_stand_in", dir.path());
  let peak: u64 = written(&dir.path().join("peak")).parse().unwrap();

  assert!(peak < APART_BYTES, "the outer seat's peak holds the inner one's memory: {peak}");

  let inner: i64 = written(&dir.path().join("inner-ready")).parse().unwrap();
  let seated = BTreeMap::from([(i64::from(outer.0.id()), Vec::new()), (inner, Vec::new())]);
  // In the order of the process numbers, which may have wrapped.
  let inner_at = usize::from(inner > i64::from(outer.0.id()));
  let resident: Vec<u64> = with_resident(seated).into_iter().map(|(_, bytes)| bytes).collect();

  assert!(resident[inner_at] >= APART_BYTES, "{resident:?}");
  assert!(
    resident[1 - inner_at] < APART_BYTES,
    "the inner holder's memory is counted twice: {resident:?}"
  );

  drop(outer.0.stdin.take());
  outer.0.wait().unwrap();
}
