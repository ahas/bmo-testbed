//! The tie to a run held elsewhere: its standard input, at whose end the `placed` verb there ends everything
//! below it, written with the line saying this side still waits and the one telling a run held for this side's
//! say to go (docs/boundary.md, 「`placed`」).

use std::io::{self, Write as _};
use std::process::{Child, ChildStdin, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::end_tree;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Race, Side};

/// What takes the standard output of a run there in place of this process's, a line at a time.
pub(super) type Lines<'a> = dyn Fn(&[u8]) + Sync + 'a;

// Each line kept back, with whether it came on standard output.
type KeptBack = Vec<(bool, Vec<u8>)>;

/// A run waiting there while this side waits too: what it says is kept back until the run is settled for
/// there, and passed on then, in order.
pub(super) struct Moving<'a> {
  race: &'a Race,
  // The machine's own side of the race.
  side: Side,
  came: AtomicBool,
  went: AtomicBool,
  told: AtomicBool,
  // None once the lines are passed on.
  kept_back: Mutex<Option<KeptBack>>,
  // What takes the standard output in place of this process's.
  out: Option<&'a Lines<'a>>,
  // How long a tie of a run that never went is given to end on its own.
  grace: Duration,
}

impl<'a> Moving<'a> {
  /// `opening` is the line saying the run is there, the first passed on.
  pub(super) fn new(
    (race, at): (&'a Race, usize),
    opening: String,
    out: Option<&'a Lines<'a>>,
    grace: Duration,
  ) -> Self {
    Self {
      race,
      side: Side::There(at),
      came: AtomicBool::new(false),
      went: AtomicBool::new(false),
      told: AtomicBool::new(false),
      kept_back: Mutex::new(Some(vec![(false, format!("{opening}\n").into_bytes())])),
      out,
      grace,
    }
  }

  /// The run's turn there came.
  pub(super) fn turn_came(&self) {
    self.came.store(true, Ordering::SeqCst);
  }

  /// Whether nothing more is to start there: the run settled, for whichever side.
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

  /// Whether the standard output goes to a taker of its own.
  pub(super) fn takes_output(&self) -> bool {
    self.out.is_some()
  }

  /// A line of standard output for that taker: kept back as any line, else handed to it under the same lock, so
  /// no line passes one kept before it.
  pub(super) fn output(&self, line: &[u8]) {
    let mut kept_back = self.kept_back.lock().unwrap_or_else(PoisonError::into_inner);

    match (kept_back.as_mut(), self.out) {
      (Some(lines), _) => lines.push((true, line.to_vec())),
      (None, Some(out)) => out(line),
      (None, None) => {}
    }
  }

  fn pass_on(&self) {
    let mut kept_back = self.kept_back.lock().unwrap_or_else(PoisonError::into_inner);

    for (out, line) in kept_back.take().into_iter().flatten() {
      // A stream that refuses has nobody reading it.
      let _ = match self.out {
        Some(taker) if out => {
          taker(&line);
          Ok(())
        }
        _ if out => io::stdout().write_all(&line).and_then(|()| io::stdout().flush()),
        _ => io::stderr().write_all(&line),
      };
    }
  }

  // Settles the run for there once its turn there came, and tells it to go; false where this side has it.
  fn moved(&self, tie: &Mutex<Option<ChildStdin>>, going: &dyn Fn()) -> bool {
    if self.went() {
      return true;
    }

    if self.race.side().is_some() {
      return false;
    }

    if !self.came.load(Ordering::SeqCst) {
      return true;
    }

    if !self.race.claim(self.side) {
      return false;
    }

    self.went.store(true, Ordering::SeqCst);
    going();
    self.pass_on();

    let told = tie
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_mut()
      .is_some_and(|tie| writeln!(tie, "{}", LANES.placed.go).is_ok());

    self.told.store(told, Ordering::SeqCst);
    told
  }
}

/// Says on the tie that this side still waits, at once and every `every` after, until `over` loses its sender; on a
/// thread of its own, so nothing its waiter is held by silences it.
pub(super) fn say_waiting(tie: &Mutex<Option<ChildStdin>>, every: Duration, over: &Receiver<()>) {
  loop {
    // A tie that refuses has nobody at its other end, which the child's own end says.
    let _ = tie
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_mut()
      .map(|tie| writeln!(tie, "{}", LANES.placed.alive));

    if over.recv_timeout(every) != Err(RecvTimeoutError::Timeout) {
      break;
    }
  }
}

/// The child's end, waited for with its standard input held until it ends or `stop` is raised.
pub(super) fn waited(child: &mut Child, held: (&Stop, Duration)) -> io::Result<ExitStatus> {
  waited_moving(child, held, None, &|| {})
}

/// The child's end as `waited` waits for it, for a run `moving` there: told to go once its turn there came,
/// `going` called then, and let go once this side has the run.
pub(super) fn waited_moving(
  child: &mut Child,
  (stop, every): (&Stop, Duration),
  moving: Option<&Moving<'_>>,
  going: &dyn Fn(),
) -> io::Result<ExitStatus> {
  let tie = Mutex::new(child.stdin.take());
  let ended = std::thread::scope(|scope| {
    let (waited, over) = mpsc::channel::<()>();
    let tie = &tie;

    scope.spawn(move || say_waiting(tie, every, &over));

    let mut look = || -> io::Result<Option<ExitStatus>> {
      while !stop.raised() {
        if let Some(status) = child.try_wait()? {
          return Ok(Some(status));
        }

        if moving.is_some_and(|moving| !moving.moved(tie, going)) {
          break;
        }

        std::thread::sleep(Stop::look_every());
      }

      Ok(None)
    };
    let ended = look();

    drop(waited);
    ended
  })?;

  if let Some(status) = ended {
    return Ok(status);
  }

  drop(tie);

  // A run that never went was never told to go, so a tie that hangs is ended rather than waited for.
  if let Some(moving) = moving.filter(|moving| !moving.went()) {
    let until = Instant::now() + moving.grace;

    while child.try_wait()?.is_none() {
      if Instant::now() >= until {
        end_tree(i64::from(child.id()));
        break;
      }

      std::thread::sleep(Stop::look_every());
    }
  }

  child.wait()
}
