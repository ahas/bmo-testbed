//! A connection to the placed machine refused or dropped, tried again (docs/boundary.md, 「The placed
//! machine」): the options every `ssh` there carries, the codes that say the connection broke, and the pauses
//! between tries.

use std::io;
use std::process::Output;
use std::time::{Duration, Instant};

use bmo_testbed_core::policy::lanes::LANES;

/// The variable naming the pause between tries in milliseconds, over each of the lanes policy's; a test sets it
/// short.
pub const PAUSE_VARIABLE: &str = "BMO_TESTBED_PLACED_PAUSE_MS";

/// The code `ssh` ends with of its own where the connection was refused or broke.
pub const SSH_BROKE: &[i32] = &[255];
/// The codes `rsync` ends with where its connection did: `ssh`'s own, and the protocol stream cut.
pub const RSYNC_BROKE: &[i32] = &[255, 12];
/// The code `git push` ends with where it could not read from the remote.
pub const PUSH_BROKE: &[i32] = &[128];

/// The words of an `ssh` to the placed machine, its program first: the settings' own, then the options asking
/// the connection to answer and bounding its coming up, which the settings' own options stand over.
pub fn connecting(ssh: &[String]) -> Vec<String> {
  let numbers = &LANES.numbers;
  let mut words = if ssh.is_empty() { vec!["ssh".to_owned()] } else { ssh.to_vec() };

  for option in [
    format!("ServerAliveInterval={}", numbers.alive_seconds),
    format!("ServerAliveCountMax={}", numbers.alive_misses),
    format!("ConnectTimeout={}", LANES.connection.connect_seconds),
  ] {
    words.extend(["-o".to_owned(), option]);
  }

  words
}

/// The pauses between the tries of a command there: the lanes policy's, each the milliseconds
/// `BMO_TESTBED_PLACED_PAUSE_MS` names where it names a number.
pub fn connect_pauses() -> Vec<Duration> {
  let set = std::env::var(PAUSE_VARIABLE)
    .ok()
    .and_then(|given| given.parse().ok())
    .map(Duration::from_millis);

  LANES
    .connection
    .pauses_seconds
    .iter()
    .map(|seconds| set.unwrap_or_else(|| Duration::from_secs(*seconds)))
    .collect()
}

/// The time the whole question of whether the machine answers is given.
pub fn ask_within() -> Duration {
  Duration::from_secs(LANES.connection.ask_seconds)
}

/// Whether a command ended with one of the codes saying its connection broke; one that did not start or ended
/// on a signal did not.
pub fn broke_on(output: &io::Result<Output>, broke: &[i32]) -> bool {
  output
    .as_ref()
    .is_ok_and(|done| done.status.code().is_some_and(|code| broke.contains(&code)))
}

/// `run`, run again after the next pause for as long as `broke` says of what it came to, a pause is left and,
/// where `within` is given, the pause ends inside it; what the last try came to.
pub fn again<T>(
  pauses: &[Duration],
  within: Option<Duration>,
  mut run: impl FnMut() -> T,
  broke: impl Fn(&T) -> bool,
) -> T {
  let began = Instant::now();
  let mut pauses = pauses.iter();

  loop {
    let done = run();
    let next = broke(&done)
      .then(|| pauses.next())
      .flatten()
      .filter(|pause| within.is_none_or(|within| began.elapsed() + **pause <= within));

    match next {
      Some(pause) => std::thread::sleep(*pause),
      None => return done,
    }
  }
}

/// A command there, tried again where it ends with a code of `broke`; any other end is the machine's answer.
pub fn tried(
  pauses: &[Duration],
  within: Option<Duration>,
  broke: &[i32],
  run: impl FnMut() -> io::Result<Output>,
) -> io::Result<Output> {
  again(pauses, within, run, |done| broke_on(done, broke))
}
