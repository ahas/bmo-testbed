//! The machine's processes, and whether a number still stands for the process an entry was written for
//! (docs/testbed.md, 「A holder that dies lets go」): the machine's mark ties a number to one process, an
//! entry that carries no mark is read by the moment it was stood, and a process that ended and stands only
//! because nothing has collected it has ended.

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::{
  ProcessLoss, boot_mark, own_process_mark, process_alive, process_loss, process_mark, process_named,
  process_state,
};
use bmo_testbed_core::queue::now_ms;

const HOUR_MS: i64 = 60 * 60 * 1000;
const GONE_PID: i64 = u32::MAX as i64;

// How far before an entry's own moment a process has to have begun to be the process it stands on.
fn slack_ms() -> i64 {
  i64::try_from(LANES.numbers.process_start_slack_seconds)
    .unwrap_or(i64::MAX)
    .saturating_mul(1000)
}

// A bounded wait on a condition.
fn until(what: &str, condition: impl Fn() -> bool) {
  let began = Instant::now();

  while !condition() {
    assert!(began.elapsed() < Duration::from_secs(20), "{what} never came");
    std::thread::sleep(Duration::from_millis(10));
  }
}

// Whether the kernel holds a record of the process saying it has ended and waits to be collected. The test
// reads the kernel's own line for it, so it never asks the function it is judging.
fn left_uncollected(pid: i64) -> bool {
  let Ok(line) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
    return false;
  };
  let after_name = &line[line.rfind(')').unwrap() + 1..];

  after_name.split_whitespace().next() == Some("Z")
}

// A child standing until it is killed: the test ends it and leaves it uncollected, so the machine holds
// its record for the test to read, and collects it once it has read what it was for.
fn standing_child() -> Child {
  Command::new("sleep")
    .arg("30")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap()
}

// "a process number is the entry's process only while the entry's own process stands behind it"
#[test]
fn a_standing_process_carries_one_mark_and_a_free_number_carries_none() {
  let me = i64::from(std::process::id());
  let mark = process_mark(me).expect("this process stands");

  assert!(process_alive(me));
  assert_eq!(own_process_mark().as_deref(), Some(mark.as_str()));
  assert!(mark.starts_with(boot_mark()));

  assert!(!process_alive(GONE_PID));
  assert_eq!(process_mark(GONE_PID), None);
  assert!(!process_named(GONE_PID, Some(&mark), 0));
  assert!(!process_named(GONE_PID, None, now_ms()));
  assert!(!process_named(0, None, now_ms()));
}

// "an entry that carries no mark is read by the number's own start"
#[test]
fn a_number_taken_up_by_a_later_process_is_not_the_entry_s_process() {
  let me = i64::from(std::process::id());
  let mine = own_process_mark().expect("this process names itself");
  let asked = now_ms();

  // This process began before the entry was stood, so it is the process the entry stands on, whether the
  // entry names its mark or only its moment.
  assert!(process_named(me, Some(mine.as_str()), asked));
  assert!(process_named(me, None, asked));
  assert!(process_named(me, None, asked + HOUR_MS));

  // A process that began since the entry was stood is another process, whatever the number it holds.
  assert!(!process_named(me, Some("another boot of the machine 1"), asked));
  assert!(!process_named(me, None, asked - slack_ms() - HOUR_MS));
}

// "a process that has ended and stands only because nothing has collected it" is gone
#[test]
fn a_process_ended_and_left_uncollected_is_not_standing() {
  let mut child = standing_child();
  let pid = i64::from(child.id());
  let mark = process_mark(pid).expect("the child stands as it is spawned");

  child.kill().unwrap();
  until("the child to end and stand uncollected", || left_uncollected(pid));

  // The number is still the child's and still carries its mark; the process behind it has ended.
  assert_eq!(process_mark(pid), None);
  assert!(!process_alive(pid));
  assert!(!process_named(pid, Some(mark.as_str()), now_ms()));

  // Collected here, so the test leaves nothing standing once it has read what it was for.
  child.wait().unwrap();
}

// "where the machine saw its process go it is killed; where the machine has restarted since the entry was
// written it is lost, since nothing says how it ended"
#[test]
fn a_process_the_machine_lost_to_a_restart_is_lost_and_one_it_saw_go_is_killed() {
  let this_boot = "bbbb-2222 4200";

  // A mark naming another boot: the machine began again while the entry stood.
  assert_eq!(process_loss(Some("aaaa-1111 100"), 10, this_boot, Some(0)), ProcessLoss::Lost);
  // A mark naming this boot, and its process gone: the machine saw it go.
  assert_eq!(process_loss(Some(this_boot), 10, this_boot, Some(0)), ProcessLoss::Killed);
  // An entry written before a mark stood, placed before and after this boot began.
  assert_eq!(process_loss(None, 5, this_boot, Some(10)), ProcessLoss::Lost);
  assert_eq!(process_loss(None, 50, this_boot, Some(10)), ProcessLoss::Killed);
  // A machine that names no boot, and one that does not say when its boot began, never claim a restart.
  assert_eq!(process_loss(Some("aaaa-1111 100"), 10, "", Some(0)), ProcessLoss::Killed);
  assert_eq!(process_loss(None, 5, this_boot, None), ProcessLoss::Killed);
}

// "the kernel's letter for a process": a living process answers with a state letter and none with
// nothing at all, which is what a wait that ran out names for the process it could not wait out.
#[test]
fn the_kernel_s_letter_is_read_for_a_living_process_and_nothing_for_a_number_that_stands_nowhere() {
  assert!(
    process_state(i64::from(std::process::id())).is_some_and(|letter| !letter.is_whitespace()),
    "this process's own letter was not read"
  );
  assert_eq!(process_state(GONE_PID), None);
  assert_eq!(process_state(0), None);
}
