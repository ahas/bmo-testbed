//! The tie to a run held elsewhere: its standard input, at whose end the `placed` verb there ends everything
//! below it, never written but for the line telling a run held for this side's say to go (docs/boundary.md,
//! 「`placed`」).

use std::io::{self, Write as _};
use std::process::{Child, ChildStdin, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Race, Side};

// Each line kept back, with whether it came on standard output.
type KeptBack = Vec<(bool, Vec<u8>)>;

/// A run waiting there while this side waits too: what it says is kept back until the run is settled for
/// there, and passed on then, in order.
pub(super) struct Moving<'a> {
  race: &'a Race,
  came: AtomicBool,
  went: AtomicBool,
  told: AtomicBool,
  // None once the lines are passed on.
  kept_back: Mutex<Option<KeptBack>>,
}

impl<'a> Moving<'a> {
  /// `opening` is the line saying the run is there, the first passed on.
  pub(super) fn new(race: &'a Race, opening: String) -> Self {
    Self {
      race,
      came: AtomicBool::new(false),
      went: AtomicBool::new(false),
      told: AtomicBool::new(false),
      kept_back: Mutex::new(Some(vec![(false, format!("{opening}\n").into_bytes())])),
    }
  }

  /// The run's turn there came.
  pub(super) fn turn_came(&self) {
    self.came.store(true, Ordering::SeqCst);
  }

  /// Whether nothing more is to start there: the run settled for this side, or for either.
  pub(super) fn settled(&self) -> bool {
    self.race.side().is_some()
  }

  /// Whether the run was settled for there.
  pub(super) fn went(&self) -> bool {
    self.went.load(Ordering::SeqCst)
  }

  /// Whether the run there was told to go, without which its command never started.
  pub(super) fn told(&self) -> bool {
    self.told.load(Ordering::SeqCst)
  }

  /// Keeps a line back while the run is not settled for there; whether it did.
  pub(super) fn keeps(&self, out: bool, line: &[u8]) -> bool {
    let mut kept_back = self.kept_back.lock().unwrap_or_else(PoisonError::into_inner);

    kept_back.as_mut().map(|lines| lines.push((out, line.to_vec()))).is_some()
  }

  fn pass_on(&self) {
    let mut kept_back = self.kept_back.lock().unwrap_or_else(PoisonError::into_inner);

    for (out, line) in kept_back.take().into_iter().flatten() {
      // A stream that refuses has nobody reading it.
      let _ = if out {
        io::stdout().write_all(&line).and_then(|()| io::stdout().flush())
      } else {
        io::stderr().write_all(&line)
      };
    }
  }

  // Settles the run for there once its turn there came, and tells it to go; false where this side has it.
  fn moved(&self, tie: &mut Option<ChildStdin>, going: &dyn Fn()) -> bool {
    if self.race.side() == Some(Side::Here) {
      return false;
    }

    if self.went() || !self.came.load(Ordering::SeqCst) {
      return true;
    }

    if !self.race.claim(Side::There) {
      return false;
    }

    self.went.store(true, Ordering::SeqCst);
    going();
    self.pass_on();

    let told = tie.as_mut().is_some_and(|tie| writeln!(tie, "{}", LANES.placed.go).is_ok());

    self.told.store(told, Ordering::SeqCst);
    told
  }
}

/// The child's end, waited for with its standard input held until it ends or `stop` is raised.
pub(super) fn waited(child: &mut Child, stop: &Stop) -> io::Result<ExitStatus> {
  waited_moving(child, stop, None, &|| {})
}

/// The child's end as `waited` waits for it, for a run `moving` there: told to go once its turn there came,
/// `going` called then, and let go once this side has the run.
pub(super) fn waited_moving(
  child: &mut Child,
  stop: &Stop,
  moving: Option<&Moving<'_>>,
  going: &dyn Fn(),
) -> io::Result<ExitStatus> {
  let mut tie = child.stdin.take();

  while !stop.raised() {
    if let Some(status) = child.try_wait()? {
      return Ok(status);
    }

    if moving.is_some_and(|moving| !moving.moved(&mut tie, going)) {
      break;
    }

    std::thread::sleep(Stop::look_every());
  }

  drop(tie);
  child.wait()
}
