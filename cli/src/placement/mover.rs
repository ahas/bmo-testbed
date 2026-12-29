//! A run that waits on this machine and on the placed machine at once (docs/testbed.md, 「A run on another
//! machine」): where the order names both, it is sent there first where that is where it would go, and else
//! stands in this machine's line while a thread beside it looks there, moving once a seat and memory are free.
//! Whichever side has a seat for it first runs it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use bmo_testbed_core::memory_gate::PeakRecord;
use bmo_testbed_core::placement::{
  EndedThere, PlaceAsk, PlacedRun, lane_closed, lane_takes, read_placed, takes_short_run,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::{HeldLock, LockWait, now_ms, take_lock};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  Env, Race, Side, TurnEntry, leading_number, lock_path, read_queue, record_turn_times, seat_free_bytes,
  short_lock_path,
};

use super::bench::{git, kept_outside_copy, place_in_checkout};
use super::{BenchFor, MachinePlacement, MachineSettings, Ordered, Raced, ReadyBench, standing};

/// The variable naming the pace of a run looking at the placed machine, in milliseconds, over the lanes
/// policy's: how long it waits before it looks and between two looks, a quarter of the head start a run sent
/// there first is given and a twelfth of the rest after a try that failed. A test sets it short.
pub const MOVE_PACE_VARIABLE: &str = "BMO_TESTBED_MOVE_PACE_MS";

/// What takes the standard output of a run sent there, a line at a time.
pub type Sink<'a> = dyn Fn(&[u8]) + Sync + 'a;

/// Makes the bench ready and the words run in it; none where the run cannot go, which it says itself.
pub type Made<'a> = dyn Fn(&Race) -> Option<(ReadyBench, Vec<String>)> + Sync + 'a;

/// What a run waiting on both machines sends there.
pub struct Sending<'a> {
  /// Asked as a seat there is seen.
  pub made: &'a Made<'a>,
  /// Whether the bench's setup runs before the words.
  pub setup: bool,
  pub stop: &'a Stop,
  /// What takes the standard output there; none where it is this process's.
  pub out: Option<&'a Sink<'a>>,
}

struct Pace {
  after: Duration,
  every: Duration,
  rest: Duration,
  head_start: Duration,
}

impl Pace {
  fn of(env: &Env) -> Self {
    let named = env
      .get(MOVE_PACE_VARIABLE)
      .and_then(|given| leading_number(given))
      .and_then(|ms| u64::try_from(ms).ok())
      .filter(|ms| *ms > 0)
      .map(Duration::from_millis);
    let numbers = &LANES.mover;
    let seconds = Duration::from_secs;

    match named {
      Some(pace) => Self {
        after: pace,
        every: pace,
        rest: pace * 12,
        head_start: pace * 4,
      },
      None => Self {
        after: seconds(numbers.after_seconds),
        every: seconds(numbers.every_seconds),
        rest: seconds(numbers.rest_seconds),
        head_start: seconds(numbers.head_start_seconds),
      },
    }
  }
}

impl MachinePlacement {
  /// Whether the order names this machine and the placed one both, the case a run waits on the two at once in.
  pub(crate) fn waits_on_both(&self) -> bool {
    MachineSettings::names_both(self.settings.order())
  }

  /// The run waited for on both machines, the checkout it was started in sent there where `sending` names
  /// nothing else: `here` stands it in this machine's line, under the race it is handed,
  /// on the calling thread. How it ended there, or none where `here` ran it. A run that went there has its
  /// wait, up to when it was settled for there, and its run written for whoever times it.
  pub fn moving(
    &self,
    ask: &PlaceAsk<'_>,
    here: &mut dyn FnMut(&Race),
    sending: Option<&Sending<'_>>,
  ) -> Option<EndedThere> {
    if sending.is_none() && kept_outside_copy(ask) {
      here(&Race::default());
      return None;
    }

    let checkout = |_: &Race| self.bench_to_move_to(ask).map(|bench| (bench, self.far_words(ask)));
    let never = Stop::default();
    let of_checkout = Sending {
      made: &checkout,
      setup: true,
      stop: &never,
      out: None,
    };
    let sending = sending.unwrap_or(&of_checkout);
    let started = Instant::now();
    let race = Race::default();
    let pace = Pace::of(ask.env);
    // A short run a short command's seat here takes now is not sent off before it stands.
    let send_first = !takes_short_run(ask);
    let (stand, stood) = mpsc::channel::<()>();
    let went = std::thread::scope(|scope| {
      let mover = scope.spawn(|| self.follow(ask, sending, &race, &pace, send_first, stand));

      // Over once the mover drops its end, or once the run sent first has had its head start.
      let _ = stood.recv_timeout(pace.head_start);

      if race.side() != Some(Side::There) {
        here(&race);
      }

      // Settled whatever `here` did, so the mover ends.
      race.claim(Side::Here);
      mover.join().unwrap_or(Raced::Stayed)
    });

    if race.side() == Some(Side::Here) {
      return None;
    }

    let times = race.settled_at().filter(|_| went != Raced::Stayed).map(|settled| {
      let waited = settled.duration_since(started).as_secs_f64();
      let ran = settled.elapsed().as_secs_f64();
      let name = ask.turn.map_or_else(|| ask.command.join(" "), str::to_owned);

      record_turn_times(ask.env, &name, ask.lane, waited, ran);
      (waited, ran)
    });

    match (went, times) {
      (Raced::Ended(code), Some((waited_seconds, ran_seconds))) => Some(EndedThere {
        code,
        waited_seconds,
        ran_seconds,
      }),
      // The connection broke under it there, so it starts again from its beginning here.
      _ => {
        here(&Race::default());
        None
      }
    }
  }

  // The thread beside the line here: `stand` is dropped once this side is to stand in it.
  fn follow(
    &self,
    ask: &PlaceAsk<'_>,
    sending: &Sending<'_>,
    race: &Race,
    pace: &Pace,
    send_first: bool,
    stand: Sender<()>,
  ) -> Raced {
    let mut next = Instant::now();

    if send_first && self.goes_first(ask) {
      let placed = PlacedRun::stand(ask, &checkout_of(&ask.cwd), self.settings.label());
      let went = self.sent(sending, race, &placed);

      if went != Raced::Stayed {
        return went;
      }

      next += pace.rest;
    }

    drop(stand);

    while race.side().is_none() {
      let waiting = self.waiting_here(ask).filter(|entry| waited(entry) >= pace.after);

      if let Some(entry) = waiting.filter(|_| Instant::now() >= next) {
        match self.looked(ask, race, &entry, pace) {
          Some(Ok(placed)) => match self.sent(sending, race, &placed) {
            Raced::Stayed => next = Instant::now() + pace.rest,
            went => return went,
          },
          Some(Err(())) => next = Instant::now() + pace.rest,
          None => next = Instant::now() + pace.every,
        }
      }

      std::thread::sleep(Stop::look_every().min(pace.every));
    }

    Raced::Stayed
  }

  // Whether the run is sent there before it stands here: where the way it chooses a machine names that one, and
  // that one takes it now, its lines said as for any run placed there.
  fn goes_first(&self, ask: &PlaceAsk<'_>) -> bool {
    let Ok(order) = self.settings.order() else { return false };
    let there = if self.settings.even() {
      self.least_full(&order, ask.env, ask.lane) == Some(Ordered::Placed)
    } else {
      order.first() == Some(&Ordered::Placed) || !lane_takes(lane_closed(ask.env, ask.lane), false)
    };

    if !there || !self.ready_for(ask) || !self.takes_run(ask.lane, false) {
      return false;
    }

    let expected = ask
      .turn
      .and_then(|turn| PeakRecord::of(ask.env, &ask.cwd.to_string_lossy(), turn))
      .and_then(|peaks| peaks.expected_bytes());
    let needed = expected.unwrap_or(0).max(seat_free_bytes(ask.env));

    self
      .far_fill(ask.lane)
      .is_some_and(|fill| fill.memory.is_none_or(|bytes| bytes >= needed))
  }

  // This process's own ticket where it stands waiting in a line of the lane here, under the run's turn where it
  // names one: another turn of this process may stand in the line too.
  fn waiting_here(&self, ask: &PlaceAsk<'_>) -> Option<TurnEntry> {
    let me = i64::from(std::process::id());

    [lock_path(ask.env, ask.lane), short_lock_path(ask.env)]
      .iter()
      .flat_map(|lock| read_queue(lock).waiting)
      .find(|entry| entry.pid == me && ask.turn.is_none_or(|turn| entry.command == turn))
  }

  // One look there for the waiter `entry`, one waiter of this machine at a time in the order they asked: the
  // run standing placed where it may go, none where it may not now, and the error where a try failed.
  fn looked<'a>(
    &self,
    ask: &PlaceAsk<'a>,
    race: &Race,
    entry: &TurnEntry,
    pace: &Pace,
  ) -> Option<Result<PlacedRun<'a>, ()>> {
    let _turn = self.look_lock(race, entry)?;
    let Ok(seen) = self.seen_there(ask.lane, pace.every) else { return Some(Err(())) };
    // A run sent there that had not started as the answer was given holds a seat the answer does not count.
    let pending = read_placed(&lock_path(ask.env, ask.lane))
      .iter()
      .filter(|placed| placed.machine == self.settings.label())
      .filter(|placed| placed.entry.since.is_none_or(|since| since > seen.asked_at))
      .count();
    let needed = entry.expected_bytes.unwrap_or(0).max(seat_free_bytes(ask.env));
    let promised = needed.saturating_mul(pending as u64);
    let room = seen.taken + pending < seen.seats
      && seen.memory.is_none_or(|bytes| bytes.saturating_sub(promised) >= needed);

    if !room || !seen.disk_room || race.side().is_some() {
      return None;
    }

    if !self.ready_for(ask) {
      return Some(Err(()));
    }

    Some(Ok(PlacedRun::stand(ask, &checkout_of(&ask.cwd), self.settings.label())))
  }

  fn look_lock(&self, race: &Race, entry: &TurnEntry) -> Option<HeldLock> {
    let locks = self.data_root.join("locks");
    let poll = Stop::look_every();
    let mut wait_on = |_: Option<&str>| race.side().is_none().then(|| now_ms() + poll.as_millis() as i64);

    std::fs::create_dir_all(&locks).ok()?;
    take_lock(
      &locks.join(format!("placed-mover-{}.lock", self.settings.label())),
      0.0,
      LockWait {
        holder: serde_json::to_string(entry).ok()?,
        wait_on: Some(&mut wait_on),
        stood: Some(entry.asked),
        poll: Some(poll),
        ..LockWait::default()
      },
    )
  }

  // The run sent to its bench there, to start once its seat there is had; its placed entry goes as it returns.
  fn sent(&self, sending: &Sending<'_>, race: &Race, placed: &PlacedRun<'_>) -> Raced {
    let Some((bench, words)) = (sending.made)(race) else { return Raced::Stayed };

    if race.side().is_some() {
      return Raced::Stayed;
    }

    let heard = Arc::new(AtomicU64::new(0));
    let went = standing(self.settings.label(), &heard, &|| race.side() == Some(Side::There), || {
      self.run_racing(&bench, &words, sending, Some(placed), &heard, race)
    });

    if matches!(went, Raced::Stayed) && race.side().is_none() {
      eprintln!("{}", fill_marks(&LANES.placed.stayed, &[("machine", self.settings.label())]));
    }

    went
  }

  // The checkout's bench there brought to where it stands; none where it cannot be or others run in it at
  // another state, said on a line.
  fn bench_to_move_to(&self, ask: &PlaceAsk<'_>) -> Option<ReadyBench> {
    let checkout = checkout_of(&ask.cwd);
    let commit = git(&checkout, &["rev-parse", "HEAD"]);
    let machine = self.settings.label();

    match self.made_ready(&checkout, &commit, BenchFor::Run, &[], &[], true) {
      Ok(Some(bench)) => Some(ReadyBench {
        within: place_in_checkout(&ask.cwd),
        ..bench
      }),
      Ok(None) => {
        eprintln!("{}", fill_marks(&LANES.placed.bench_busy, &[("machine", machine)]));
        None
      }
      Err(said) => {
        eprintln!("{}", fill_marks(&LANES.placed.stayed_unready, &[("machine", machine), ("said", &said)]));
        None
      }
    }
  }
}

fn checkout_of(cwd: &Path) -> PathBuf {
  let found = git(cwd, &["rev-parse", "--show-toplevel"]);

  if found.is_empty() { cwd.to_path_buf() } else { PathBuf::from(found) }
}

fn waited(entry: &TurnEntry) -> Duration {
  Duration::from_millis(u64::try_from(now_ms() - entry.came.unwrap_or(entry.asked)).unwrap_or(0))
}
