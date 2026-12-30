//! A run that waits on this machine and on the placed machines at once (docs/testbed.md, 「A run on another
//! machine」): where the order names this machine and others, it is sent first to one of them where that is
//! where it would go, and else stands in this machine's line while a thread beside it looks at each of the
//! others, moving once a seat and memory are free there. Whichever has a seat for it first runs it, once.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use bmo_testbed_core::memory_gate::PeakRecord;
use bmo_testbed_core::placement::{
  EndedThere, Fill, PlaceAsk, PlacedRun, lane_closed, lane_takes, read_placed, takes_short_run,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::{HeldLock, LockWait, now_ms, take_lock};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  AwayWait, Env, PlaceReason, Race, Side, TurnEntry, leading_number, lock_path, read_queue,
  record_turn_times, seat_free_bytes, short_lock_path,
};

use super::bench::{git, kept_outside_copy, place_in_checkout};
use super::board::Board;
use super::choice::{Choice, Reason};
use super::machines::Choosing;
use super::named_paths;
use super::{
  Answered, Balance, BenchFor, Laying, LetGo, MachinePlacement, Ordered, PlacedMachines, PlacementSettings,
  Raced, ReadyBench, standing,
};

/// The variable naming the pace of a run looking at the placed machine, in milliseconds, over the lanes
/// policy's: how long it waits before it looks and between two looks, a quarter of the head start a run sent
/// there first is given and a twelfth of the rest after a try that failed. A test sets it short.
pub const MOVE_PACE_VARIABLE: &str = "BMO_TESTBED_MOVE_PACE_MS";

/// What takes the standard output of a run sent to the machine at a place in the settings, a line at a time.
pub type Sink<'a> = dyn Fn(usize, &[u8]) + Sync + 'a;

/// Makes the bench ready on a machine, at its place in the settings, and the words run in it; none where the run
/// cannot go, which it says itself.
pub type Made<'a> =
  dyn Fn(&MachinePlacement, usize, &Race) -> Option<(ReadyBench, Vec<String>)> + Sync + 'a;

/// What a run waiting here and on the placed machines sends there.
pub struct Sending<'a> {
  /// Asked as a seat there is seen.
  pub made: &'a Made<'a>,
  /// Whether the bench's setup runs before the words.
  pub setup: bool,
  pub stop: &'a Stop,
  /// What takes the standard output there; none where it is this process's.
  pub out: Option<&'a Sink<'a>>,
}

pub(super) struct Pace {
  after: Duration,
  pub(super) every: Duration,
  pub(super) rest: Duration,
  head_start: Duration,
}

impl Pace {
  pub(super) fn of(env: &Env) -> Self {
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

impl PlacedMachines {
  /// The run waited for here and on every placed machine of the order, the checkout it was started in sent
  /// there where `sending` names nothing else: `here` stands it in this machine's line, under the race it is
  /// handed, on the calling thread. How it ended there and on which machine, or none where `here` ran it. A
  /// machine whose connection breaks under the run is left out and the run raced again from its beginning. A
  /// run that went has its wait, up to when it was settled for its machine, and its run written for whoever
  /// times it.
  pub(crate) fn moving(
    &self,
    ask: &PlaceAsk<'_>,
    here: &mut dyn FnMut(&Race),
    sending: Option<&Sending<'_>>,
  ) -> Option<(EndedThere, usize)> {
    if sending.is_none() && kept_outside_copy(ask) {
      here(&Race::default());
      return None;
    }

    let checkout = |machine: &MachinePlacement, _: usize, _: &Race| {
      machine
        .bench_to_move_to(ask, Laying::Aside)
        .map(|bench| (bench, machine.far_words(ask)))
    };
    let never = Stop::default();
    let of_checkout = Sending {
      made: &checkout,
      setup: true,
      stop: &never,
      out: None,
    };
    // A caller sending words of its own reads the machine the race went to, so the runners take only the
    // checkout sent as it is.
    let runners = self.runners.as_ref().filter(|_| sending.is_none() && !takes_short_run(ask));
    let sending = sending.unwrap_or(&of_checkout);
    let started = Instant::now();
    let pace = Pace::of(ask.env);
    let mut order = self.order.clone();
    let line = self.leaves_here_out().then(|| {
      let command = ask.turn.map_or_else(|| ask.command.join(" "), str::to_owned);

      AwayWait::stand(ask.env, ask.lane, &ask.cwd.to_string_lossy(), &command, now_ms())
    });

    while order.iter().any(|ordered| *ordered != Ordered::Here) {
      let race = Race::default();
      let labels = self.machines.iter().map(|machine| machine.settings.label().to_owned()).collect();
      let expected = self.expected(ask).map(|expected| (expected, labels));
      let board = Board::new(&self.order, self.balance, expected, line.as_ref());
      let (stand, stood) = mpsc::channel::<()>();
      let went = std::thread::scope(|scope| {
        let mover = scope.spawn(|| self.raced(ask, sending, &order, &race, &pace, &board, stand));
        let runners = runners.filter(|_| order.contains(&Ordered::Runners)).map(|runners| {
          let (at, race, board) = (self.machines.len(), &race, &board);

          scope.spawn(move || {
            let waits = |after| waiting_here(ask).filter(|entry| waited(entry) >= after);

            runners.follow(at, ask, race, &waits, &|why| board.note(&LANES.placed.runners, why))
          })
        });

        // Over once the mover drops its end, or once the run sent first has had its head start.
        let _ = stood.recv_timeout(pace.head_start);

        if !matches!(race.side(), Some(Side::There(_))) {
          here(&race);
        }

        // Settled whatever `here` did, so the mover ends.
        race.claim(Side::Here);
        let went = mover.join().unwrap_or(Raced::Stayed);
        let there = runners.and_then(|thread| thread.join().ok()).unwrap_or(Raced::Stayed);

        if there == Raced::Stayed { went } else { there }
      });
      let Some(Side::There(at)) = race.side() else { return None };
      let settled = race.settled_at().filter(|_| went != Raced::Stayed);

      // A run lost with its connection leaves its own wait and run too.
      if let Some(settled) = settled {
        let waited_seconds = settled.duration_since(started).as_secs_f64();
        let ran_seconds = settled.elapsed().as_secs_f64();
        // The runners stand past the machines.
        let went_to = self.machines.get(at).map_or(LANES.placed.runners.as_str(), |to| to.settings.label());

        record_sent(ask, went_to, waited_seconds, ran_seconds);

        if let Raced::Ended(code) = went {
          let ended = EndedThere {
            code,
            waited_seconds,
            ran_seconds,
          };

          return Some((ended, at));
        }
      }

      let lost = if at == self.machines.len() { Ordered::Runners } else { Ordered::Placed(at) };

      order.retain(|ordered| *ordered != lost);
    }

    here(&Race::default());
    None
  }

  // The machines as one race sends to them: every call to one is let go once the run is settled elsewhere.
  fn racing(&self, race: &Race) -> Self {
    let machines = self
      .machines
      .iter()
      .enumerate()
      .map(|(at, machine)| {
        let race = race.clone();

        machine.letting_go(LetGo::when(move || race.side().is_some_and(|side| side != Side::There(at))))
      })
      .collect();

    Self {
      machines,
      order: self.order.clone(),
      combined_order: self.combined_order.clone(),
      balance: self.balance,
      last_resort: self.last_resort,
      runners: None,
    }
  }

  // The threads beside the line here, one a machine of `order` and one for the run sent first: `stand` is
  // dropped once this side is to stand in it.
  #[allow(clippy::too_many_arguments)]
  fn raced(
    &self,
    ask: &PlaceAsk<'_>,
    sending: &Sending<'_>,
    order: &[Ordered],
    race: &Race,
    pace: &Pace,
    board: &Board<'_>,
    stand: Sender<()>,
  ) -> Raced {
    let racing = self.racing(race);

    std::thread::scope(|scope| {
      let racing = &racing;
      // A short run a short command's seat here takes now is not sent off before it stands.
      let first = (!takes_short_run(ask))
        .then(|| scope.spawn(move || racing.send_first(order, ask, sending, race, pace, board, stand)));
      let followers: Vec<_> = order
        .iter()
        .filter_map(|ordered| match ordered {
          Ordered::Placed(at) => Some(*at),
          Ordered::Here | Ordered::Runners => None,
        })
        .map(|at| scope.spawn(move || racing.follow(at, ask, sending, race, pace, board)))
        .collect();

      first
        .into_iter()
        .chain(followers)
        .filter_map(|thread| thread.join().ok())
        .find(|went| *went != Raced::Stayed)
        .unwrap_or(Raced::Stayed)
    })
  }

  // The thread of the machine at `at`, looking there while this side waits in its line.
  fn follow(
    &self,
    at: usize,
    ask: &PlaceAsk<'_>,
    sending: &Sending<'_>,
    race: &Race,
    pace: &Pace,
    board: &Board<'_>,
  ) -> Raced {
    let machine = &self.machines[at];
    let after = machine.settings.after_seconds.map_or(pace.after, Duration::from_secs);
    let mut next = Instant::now();
    // Asked once, before the first look.
    let mut unasked = ask.programs;

    while race.side().is_none() {
      let waiting = waiting_here(ask).filter(|entry| waited(entry) >= after);

      if let Some(entry) =
        waiting.filter(|_| Instant::now() >= next && !board.holds_back(at, pace.head_start))
      {
        match machine.lacking(unasked) {
          Ok(lacking) if !lacking.is_empty() => {
            machine.say_lacking(&lacking);
            board.note(machine.settings.label(), PlaceReason::Lacking { programs: lacking });
            return Raced::Stayed;
          }
          Ok(_) => unasked = &[],
          // One not answering is looked at as ever, which tells of it; `ready_for` asks again before a send.
          Err(_) => {}
        }

        let pause = match self.looked(at, ask, race, &entry, pace, board) {
          Some(Ok(placed)) => {
            self.say(&Choosing::among(&self.order), &board.choice(at));

            match machine.sent(at, sending, race, &placed) {
              Raced::Stayed => {
                board.left(at);
                pace.rest
              }
              went => return went,
            }
          }
          Some(Err(())) => pace.rest,
          None => pace.every,
        };

        board.looked(at);
        next = Instant::now() + pause;
      }

      std::thread::sleep(Stop::look_every().min(pace.every));
    }

    Raced::Stayed
  }

  // The run sent to a machine of `order` before it stands here: the one the way it chooses a machine names, and
  // that takes it now, its lines said as for any run placed there. One that does not is left out and the choice
  // made again. A machine with a wait of its own is never sent to first.
  #[allow(clippy::too_many_arguments)]
  fn send_first(
    &self,
    order: &[Ordered],
    ask: &PlaceAsk<'_>,
    sending: &Sending<'_>,
    race: &Race,
    pace: &Pace,
    board: &Board<'_>,
    stand: Sender<()>,
  ) -> Raced {
    let mut left: Vec<Ordered> = order
      .iter()
      .copied()
      .filter(|ordered| match ordered {
        Ordered::Placed(at) => self.machines[*at].settings.after_seconds.is_none(),
        Ordered::Here => true,
        Ordered::Runners => false,
      })
      .collect();
    let mut choosing = Choosing::among(&left);

    while race.side().is_none() {
      let Some(at) = self.named_first(&left, ask, &mut choosing, board) else {
        break;
      };
      let machine = &self.machines[at];

      // Its own thread is there already where this side stood before the choice was made.
      if !board.goes(at) {
        break;
      }

      if !machine.takes_now(ask) {
        board.left(at);
        left.retain(|ordered| *ordered != Ordered::Placed(at));
        continue;
      }

      let placed = PlacedRun::stand(ask, &checkout_of(&ask.cwd), machine.settings.label())
        .building(board.holds_build(at));
      let went = machine.sent(at, sending, race, &placed);

      if went == Raced::Stayed {
        board.rests(at, Instant::now() + pace.rest);
        drop(stand);
      }

      return went;
    }

    Raced::Stayed
  }

  // The placed machine of `order` the way a run chooses one names; none where that is this machine or none.
  fn named_first(
    &self,
    order: &[Ordered],
    ask: &PlaceAsk<'_>,
    choosing: &mut Choosing,
    board: &Board<'_>,
  ) -> Option<usize> {
    let order = &PlacementSettings::machines_of(order)[..];
    let placed = |order: &[Ordered]| order.iter().filter(|ordered| **ordered != Ordered::Here).count();
    let here_free = lane_takes(lane_closed(ask.env, ask.lane), false);
    let by_order = |place| Choice {
      place,
      why: Reason::Order,
    };
    let only = order.iter().find_map(|ordered| match ordered {
      Ordered::Placed(at) => Some(*at),
      Ordered::Here | Ordered::Runners => None,
    })?;

    let choice = if self.balance == Balance::Order {
      let reach = match order.iter().position(|ordered| *ordered == Ordered::Here) {
        Some(here) if here_free => &order[..=here],
        _ => order,
      };

      // With one machine to go to, nothing is asked before it is gone to.
      match placed(reach) {
        0 => by_order(Ordered::Here),
        1 => {
          let goes = Some(only).filter(|only| order.first() == Some(&Ordered::Placed(*only)) || !here_free);

          by_order(goes.map_or(Ordered::Here, Ordered::Placed))
        }
        _ => self.chosen(reach, ask, choosing)?.0,
      }
    } else {
      let wanted = self.wanted(ask);
      let (choice, answers) = self.weighed(order, ask.env, ask.lane, wanted.as_ref(), board.expected());

      if wanted.is_some() {
        board.learns(&answers);
      }

      choice?
    }
    .waiting_here();

    self.say(choosing, &choice);

    match choice.place {
      Ordered::Placed(at) => Some(at),
      Ordered::Here | Ordered::Runners => None,
    }
  }
}

// The wait and run of a run sent to the place named `went_to`, written for whoever times it.
pub(super) fn record_sent(ask: &PlaceAsk<'_>, went_to: &str, waited_seconds: f64, ran_seconds: f64) {
  let name = ask.turn.map_or_else(|| ask.command.join(" "), str::to_owned);

  record_turn_times(ask.env, &name, ask.lane, waited_seconds, ran_seconds, Some(went_to));
}

impl MachinePlacement {
  // Whether the machine takes the run now: answering, on the live release, a seat free and the memory the run
  // needs.
  fn takes_now(&self, ask: &PlaceAsk<'_>) -> bool {
    if !self.ready_for(ask) || !self.takes_run(ask.lane, false) {
      return false;
    }

    let expected = ask
      .turn
      .and_then(|turn| PeakRecord::of(ask.env, &ask.cwd.to_string_lossy(), turn))
      .and_then(|peaks| peaks.expected_bytes());
    let needed = expected.unwrap_or(0).max(seat_free_bytes(ask.env));

    match self.answered(ask.lane, None) {
      Answered::Free(fill) | Answered::Full(fill) => fill.memory.is_none_or(|bytes| bytes >= needed),
      Answered::Unreached(_) => true,
      Answered::Loaded(_) => false,
    }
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
  pub(super) fn sent(
    &self,
    at: usize,
    sending: &Sending<'_>,
    race: &Race,
    placed: &PlacedRun<'_>,
  ) -> Raced {
    let Some((bench, words)) = (sending.made)(self, at, race) else { return Raced::Stayed };

    if race.side().is_some() {
      return Raced::Stayed;
    }

    let heard = Arc::new(AtomicU64::new(0));
    let there = || race.side() == Some(Side::There(at));
    let went = standing(self.settings.label(), &heard, &there, || {
      self.run_racing(&bench, &words, sending, Some(placed), &heard, (race, at))
    });

    if let Raced::Ended(code) = went {
      placed.ran(code);
    }

    if matches!(went, Raced::Stayed) && race.side().is_none() {
      eprintln!("{}", fill_marks(&LANES.placed.stayed, &[("machine", self.settings.label())]));
    }

    went
  }

  // The checkout's bench there brought to where it stands; none where it cannot be or others run in it at
  // another state, said on a line unless the run was settled elsewhere meanwhile.
  pub(super) fn bench_to_move_to(&self, ask: &PlaceAsk<'_>, laying: Laying) -> Option<ReadyBench> {
    let checkout = checkout_of(&ask.cwd);
    let commit = git(&checkout, &["rev-parse", "HEAD"]);
    let machine = self.settings.label();

    match self.made_ready(&checkout, &commit, BenchFor::Run, &[], &[], laying) {
      Ok(Some(bench)) => Some(ReadyBench {
        within: place_in_checkout(&ask.cwd),
        from: named_paths::spellings(ask.command, &checkout),
        ..bench
      }),
      _ if self.let_go.raised() => None,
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

impl PlacedMachines {
  // One look at the machine at `at` for the waiter `entry`, one waiter of this machine at a time in the order
  // they asked: the run standing placed where it may go, none where it may not now, and the error where a try
  // failed.
  fn looked<'a>(
    &self,
    at: usize,
    ask: &PlaceAsk<'a>,
    race: &Race,
    entry: &TurnEntry,
    pace: &Pace,
    board: &Board<'_>,
  ) -> Option<Result<PlacedRun<'a>, ()>> {
    let machine = &self.machines[at];
    let _turn = machine.look_lock(race, entry)?;

    board.asking(at);

    let Ok(seen) = machine.seen_there(ask.lane, pace.every) else {
      if race.side().is_none() {
        board.note(machine.settings.label(), PlaceReason::Unreached);
      }

      return Some(Err(()));
    };
    // A run sent there that had not started as the answer was given holds a seat the answer does not count.
    let pending = read_placed(&lock_path(ask.env, ask.lane))
      .iter()
      .filter(|placed| placed.machine == machine.settings.label())
      .filter(|placed| placed.entry.since.is_none_or(|since| since > seen.asked_at))
      .count();
    let needed = entry.expected_bytes.unwrap_or(0).max(seat_free_bytes(ask.env));
    let promised = needed.saturating_mul(pending as u64);
    let room = seen.taken + pending < seen.seats
      && seen.memory.is_none_or(|bytes| bytes.saturating_sub(promised) >= needed);

    let refused = if !seen.disk_room {
      Some(PlaceReason::DiskLow)
    } else if seen.loaded {
      Some(PlaceReason::Loaded)
    } else {
      (!room).then_some(PlaceReason::Full)
    };

    if let Some(why) = refused {
      board.note(machine.settings.label(), why);
      return None;
    }

    if race.side().is_some() {
      return None;
    }

    let fill = Fill {
      taken: seen.taken + pending,
      seats: seen.seats,
      memory: seen.memory,
      holds: false,
    };

    if !board.claims(at, fill, (pace.head_start, machine.grace), race) {
      return None;
    }

    if !machine.ready_for(ask) {
      board.left(at);
      return Some(Err(()));
    }

    let placed = PlacedRun::stand(ask, &checkout_of(&ask.cwd), machine.settings.label());

    Some(Ok(placed.building(board.holds_build(at))))
  }
}

// This process's own ticket where it stands waiting in a line of the lane here, under the run's turn where it
// names one: another turn of this process may stand in the line too.
fn waiting_here(ask: &PlaceAsk<'_>) -> Option<TurnEntry> {
  let me = i64::from(std::process::id());

  [lock_path(ask.env, ask.lane), short_lock_path(ask.env)]
    .iter()
    .flat_map(|lock| read_queue(lock).waiting)
    .find(|entry| entry.pid == me && ask.turn.is_none_or(|turn| entry.command == turn))
}

pub(super) fn checkout_of(cwd: &Path) -> PathBuf {
  let found = git(cwd, &["rev-parse", "--show-toplevel"]);

  if found.is_empty() { cwd.to_path_buf() } else { PathBuf::from(found) }
}

fn waited(entry: &TurnEntry) -> Duration {
  Duration::from_millis(u64::try_from(now_ms() - entry.came.unwrap_or(entry.asked)).unwrap_or(0))
}
