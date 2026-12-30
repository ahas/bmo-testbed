//! A connection to the placed machine refused or dropped, tried again (docs/boundary.md, 「The placed
//! machine」): the options every `ssh` there carries, the codes that say the connection broke, and the pauses
//! between tries.

use std::io::{self, Write as _};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::end_tree;
use bmo_testbed_core::stop::Stop;

/// The variable naming the pause between tries in milliseconds, over each of the lanes policy's; a test sets it
/// short.
pub const PAUSE_VARIABLE: &str = "BMO_TESTBED_PLACED_PAUSE_MS";

/// The variable naming, in milliseconds, how long a question of a placed machine is given, over the lanes
/// policy's; a test sets it long.
pub const ASK_VARIABLE: &str = "BMO_TESTBED_PLACED_ASK_MS";
/// The variable naming, in milliseconds, how long the machines still to answer are waited for once one takes a
/// run, over the lanes policy's.
pub const GRACE_VARIABLE: &str = "BMO_TESTBED_PLACED_GRACE_MS";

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

/// How often a run waited for there is told this side still waits: the lanes policy's `alive_seconds`.
pub fn beat() -> Duration {
  Duration::from_secs(LANES.numbers.alive_seconds)
}

/// The pauses between the tries of a command there: the lanes policy's, each the milliseconds
/// `BMO_TESTBED_PLACED_PAUSE_MS` names where it names a number.
pub fn connect_pauses() -> Vec<Duration> {
  let set = named(PAUSE_VARIABLE);

  LANES
    .connection
    .pauses_seconds
    .iter()
    .map(|seconds| set.unwrap_or_else(|| Duration::from_secs(*seconds)))
    .collect()
}

// The time `variable` names in milliseconds, none where it names no number.
fn named(variable: &str) -> Option<Duration> {
  std::env::var(variable)
    .ok()
    .and_then(|given| given.parse().ok())
    .map(Duration::from_millis)
}

/// The time a question of the machine is given.
pub fn ask_within() -> Duration {
  named(ASK_VARIABLE).unwrap_or_else(|| Duration::from_secs(LANES.connection.ask_seconds))
}

/// How long the machines still to answer are waited for once one takes a run.
pub fn grace() -> Duration {
  named(GRACE_VARIABLE).unwrap_or_else(|| Duration::from_millis(LANES.connection.survey_grace_milliseconds))
}

/// Whether a command ended with one of the codes saying its connection broke; one that did not start or ended
/// on a signal did not.
pub fn broke_on(output: &io::Result<Output>, broke: &[i32]) -> bool {
  output
    .as_ref()
    .is_ok_and(|done| done.status.code().is_some_and(|code| broke.contains(&code)))
}

/// Whether whoever asked no longer waits for a call to the machine; the default never lets one go.
#[derive(Clone, Default)]
pub struct LetGo(Option<Arc<dyn Fn() -> bool + Send + Sync>>);

impl LetGo {
  /// Let go once `raised` answers true.
  pub fn when(raised: impl Fn() -> bool + Send + Sync + 'static) -> Self {
    Self(Some(Arc::new(raised)))
  }

  /// Let go where either this or `other` is.
  pub fn or(&self, other: Self) -> Self {
    let one = self.clone();

    Self::when(move || one.raised() || other.raised())
  }

  pub fn raised(&self) -> bool {
    self.0.as_ref().is_some_and(|raised| raised())
  }
}

fn gone() -> io::Error {
  io::Error::new(io::ErrorKind::Interrupted, LANES.placed.let_go.clone())
}

/// `command` run to its end with `input`, where one is given, on its standard input, and its output read back;
/// none is started once `let_go` is raised, and one running is ended with all below it.
pub fn output(command: &mut Command, input: Option<&[u8]>, let_go: &LetGo) -> io::Result<Output> {
  if let_go.raised() {
    return Err(gone());
  }

  let stdin = if input.is_some() { Stdio::piped() } else { Stdio::null() };
  let child = command.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;

  held(child, input, let_go)
}

/// A child's end and the output still piped from it, `input` written to it where one is given; a standard input
/// the caller keeps stays open until it lets go of it. A command that failed is answered as it ended, since a
/// refused connection also breaks the pipe it was being written through.
pub(super) fn held(mut child: Child, input: Option<&[u8]>, let_go: &LetGo) -> io::Result<Output> {
  let pid = i64::from(child.id());
  let pipe = input.and_then(|bytes| child.stdin.take().map(|pipe| (pipe, bytes)));

  std::thread::scope(|scope| {
    // Written beside the wait, so a command that reads nothing cannot keep the caller from letting it go.
    let writing = pipe.map(|(mut pipe, bytes)| scope.spawn(move || pipe.write_all(bytes)));
    let (send, ended) = mpsc::channel();

    scope.spawn(move || send.send(child.wait_with_output()));

    let done = loop {
      match ended.recv_timeout(Stop::look_every()) {
        Ok(done) => break done?,
        Err(RecvTimeoutError::Timeout) if let_go.raised() => {
          end_tree(pid);
          return Err(gone());
        }
        Err(RecvTimeoutError::Timeout) => {}
        Err(RecvTimeoutError::Disconnected) => return Err(gone()),
      }
    };

    if done.status.success()
      && let Some(writing) = writing
    {
      writing.join().unwrap_or_else(|_| Err(gone()))?;
    }

    Ok(done)
  })
}

// The pause between two tries, cut short once `let_go` is raised.
fn paused(pause: Duration, let_go: &LetGo) {
  let until = Instant::now() + pause;

  while !let_go.raised() {
    let left = until.saturating_duration_since(Instant::now());

    if left.is_zero() {
      return;
    }

    std::thread::sleep(left.min(Stop::look_every()));
  }
}

/// `run`, run again after the next pause for as long as `broke` says of what it came to, a pause is left, it is
/// not let go and, where `within` is given, the pause ends inside it; what the last try came to.
pub fn again<T>(
  pauses: &[Duration],
  within: Option<Duration>,
  let_go: &LetGo,
  mut run: impl FnMut() -> T,
  broke: impl Fn(&T) -> bool,
) -> T {
  let began = Instant::now();
  let mut pauses = pauses.iter();

  loop {
    let done = run();
    let next = (broke(&done) && !let_go.raised())
      .then(|| pauses.next())
      .flatten()
      .filter(|pause| within.is_none_or(|within| began.elapsed() + **pause <= within));

    match next {
      Some(pause) => paused(*pause, let_go),
      None => return done,
    }
  }
}

/// A command there, tried again where it ends with a code of `broke`; any other end is the machine's answer.
pub fn tried(
  pauses: &[Duration],
  within: Option<Duration>,
  broke: &[i32],
  let_go: &LetGo,
  run: impl FnMut() -> io::Result<Output>,
) -> io::Result<Output> {
  again(pauses, within, let_go, run, |done| broke_on(done, broke))
}
