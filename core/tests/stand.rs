//! What the core crate's tests share.

use std::time::Duration;

use bmo_testbed_core::silence::Silence;

/// How long a wait on a condition goes before its test fails, saying what it waited for.
pub const PATIENCE: Duration = Duration::from_secs(240);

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
