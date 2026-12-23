//! A command's memory peak (docs/testbed.md, 「Memory」): kept by repository and command, read back as what
//! its next run takes, and measured while it holds its seat; and the gate's verdict on one more command.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use bmo_testbed_core::memory::proc_number;
use bmo_testbed_core::memory_gate::{PeakRecord, Readings, Verdict, judge, still_to_take};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::turn::{Env, Lane, SEATS_VARIABLE, TestbedTurn, TurnAsk, read_queue, take_turn};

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

  std::thread::sleep(Duration::from_secs(60));
  drop(std::hint::black_box(held));
}

fn holding_memory() -> Child {
  let child = Command::new(std::env::current_exe().unwrap())
    .args(["--exact", "memory_gate::memory_holder_stand_in", "--test-threads", "1"])
    .env(HOLD, "1")
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
  let status = format!("/proc/{}/status", child.id());
  let began = Instant::now();

  while proc_number(Path::new(&status), "RssAnon").unwrap_or(0) * 1024 < HELD_BYTES {
    assert!(began.elapsed() < Duration::from_secs(10), "waited too long for the stand-in's memory");
    std::thread::sleep(Duration::from_millis(5));
  }

  child
}

fn turn(lock: &Path, env: Env, checkout: &str) -> TestbedTurn {
  take_turn(&TurnAsk {
    command: "a check".to_owned(),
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
  let dir = tempfile::tempdir().unwrap();
  let lock = dir.path().join("testbed.lock");
  let checkout = checkout(dir.path(), "one");
  let first = turn(&lock, env_in(dir.path()), &checkout);
  let mut child = holding_memory();

  drop(first);
  child.kill().unwrap();
  child.wait().unwrap();

  let second = turn(&lock, env_in(dir.path()), &checkout);
  let expected = read_queue(&lock).holder().and_then(|holder| holder.expected_bytes);

  assert!(expected.is_some_and(|bytes| bytes >= HELD_BYTES), "{expected:?}");
  drop(second);
}

const GB: u64 = 1 << 30;

// Readings every rule of which lets the command start.
fn calm() -> Readings {
  Readings {
    floor: 4 * GB,
    front: false,
    yields: false,
    held: true,
    pressure: Some(0.0),
    available: Some(20 * GB),
    remaining: 8 * GB,
    expected: None,
  }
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
