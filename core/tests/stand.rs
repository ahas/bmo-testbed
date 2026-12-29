//! What the core crate's tests share.

use std::process::Child;
use std::time::{Duration, Instant};

use bmo_testbed_core::process::end_tree;
use bmo_testbed_core::silence::Silence;

/// How long a wait on a condition goes before its test fails, saying what it waited for.
pub const PATIENCE: Duration = Duration::from_secs(240);

/// Waits for `condition`, failing on what it waited for once `PATIENCE` has passed.
pub fn until(what: &str, mut condition: impl FnMut() -> bool) {
  let began = Instant::now();

  while !condition() {
    assert!(began.elapsed() < PATIENCE, "waited in vain for {what}");
    std::thread::sleep(Duration::from_millis(5));
  }
}

/// Runs `attempt` with a limit until it answers true. It answers false where its own record shows the machine
/// broke the `premise` it rests on, and is then handed twice the limit.
pub fn retried(first: Duration, premise: &str, mut attempt: impl FnMut(Duration) -> bool) {
  let mut limit = first;

  while !attempt(limit) {
    limit *= 2;
    assert!(limit <= PATIENCE, "never held: {premise}");
  }
}

/// A process a test started, ended with everything under it however the test ends.
pub struct TakenDown(pub Child);

impl Drop for TakenDown {
  fn drop(&mut self) {
    if matches!(self.0.try_wait(), Ok(None)) {
      end_tree(i64::from(self.0.id()));
      let _ = self.0.wait();
    }
  }
}

/// Words as owned strings.
pub fn words(given: &[&str]) -> Vec<String> {
  given.iter().map(|word| (*word).to_owned()).collect()
}

/// A silence limit short enough for a test to run it out.
pub fn short() -> Silence {
  Silence {
    limit: Duration::from_millis(400),
    grace: Duration::from_millis(300),
    look: Duration::from_millis(50),
  }
}

/// The number of a process that has ended, as a harness that has gone.
pub fn gone_harness() -> String {
  let mut ended = std::process::Command::new("true").spawn().unwrap();
  let pid = ended.id();

  ended.wait().unwrap();
  pid.to_string()
}
