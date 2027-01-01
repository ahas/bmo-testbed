//! A run that waits on this machine and on the placed machines at once (docs/testbed.md, 「A run on another
//! machine」): where the order names this machine and others, it is sent first to one of them where that is
//! where it would go, and else stands in this machine's line while a thread beside it looks at each of the
//! others, moving once a seat and memory are free there. Whichever has a seat for it first runs it, once.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bmo_testbed_core::memory_gate::PeakRecord;
use bmo_testbed_core::placement::{
  EndedThere, Fill, PlaceAsk, PlacedRun, Placement as _, lane_closed, lane_takes, read_placed,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::process::process_alive;
use bmo_testbed_core::queue::{HeldLock, LockWait, now_ms, take_lock};
use bmo_testbed_core::silence::speak_for_holder;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  AwayWait, Env, PlaceReason, Race, Side, StaysKind, TurnEntry, away_lock_path, harness_pid,
  leading_number, lock_path, read_queue, record_turn_times, seat_free_bytes, short_lock_path,
};

use super::bench::{git, kept_outside_copy, place_in_checkout};
use super::board::Board;
use super::choice::{Choice, Reason};
use super::machines::Choosing;
use super::named_paths;
use super::runners::{Awaiting, RunnerPlacement, RunnersStep, Stance};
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
  dyn Fn(&MachinePlacement, usize, &Race) -> Result<(ReadyBench, Vec<String>), PlaceReason> + Sync + 'a;

/// What a run waiting here and on the placed machines sends there.
pub struct Sending<'a> {
  /// Asked as a seat there is seen.
  pub made: &'a Made<'a>,
  /// Whether the bench's setup runs before the words.
  pub setup: bool,
  pub stop: &'a Stop,
  /// What takes the standard output there; none where it is this process's.
  pub out: Option<&'a Sink<'a>>,
  /// Whether what came back from the machine at that place is a result the run is taken by, asked once it ends
  /// there; none where every end is one. A run whose end is none is not kept among the command's turns.
  pub answered: Option<&'a (dyn Fn(usize) -> bool + Sync)>,
}

// What one run waited for keeps from one race to the next.
struct Waited<'a> {
  ask: &'a PlaceAsk<'a>,
  sending: &'a Sending<'a>,
  runners: Option<&'a RunnerPlacement>,
  pace: Pace,
  asked: i64,
  // The run's line off this machine, where it stands in one.
  line: Mutex<Option<AwayWait>>,
  // Whether it was said why the run did not go to the runners.
  said: AtomicBool,
}

// What the places ahead of the runners came to.
enum Front {
  /// The run went to a machine there.
  Went(Raced),
  /// This machine takes it now.
  Here,
  /// None takes it now.
  Passed,
}

impl Waited<'_> {
  fn say_once(&self, runners: &RunnerPlacement, line: &str) {
    if !self.said.swap(true, Ordering::Relaxed) {
      (runners.say.0)(line);
    }
  }

  // Waits while the run is the runners' alone: until they pass it on, or what is waited for it after it was
  // sent is over.
  fn led(&self, runners: &RunnerPlacement, race: &Race, steps: &Receiver<RunnersStep>) {
    let pause = Stop::look_every().min(self.pace.every);
    let mut sent = None;
    let mut waiting_said = false;

    while race.side().is_none() && !given_up(self.ask.env, self.sending.stop) {
      let first = match steps.recv_timeout(pause) {
        Err(RecvTimeoutError::Disconnected) => return,
        step => step.ok(),
      };

      for step in first.into_iter().chain(steps.try_iter()) {
        match step {
          RunnersStep::Stands(at, jobs) => sent = Some((at, jobs)),
          RunnersStep::Passed(_) => return,
          RunnersStep::Trying | RunnersStep::Sent(_) => {}
        }
      }

      match sent.as_ref().map(|(at, jobs)| runners.awaiting(at.elapsed(), jobs)) {
        Some(Awaiting::Over(line)) => {
          self.say_once(runners, &line);
          return;
        }
        Some(Awaiting::On(Some(line))) if !waiting_said => {
          (runners.say.0)(&line);
          waiting_said = true;
        }
        _ => {}
      }

      speak_for_holder();
    }
  }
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

/// Where a run waited for on several places ended up.
pub(crate) enum Moved {
  /// It ended there, on the place of this index.
  There(EndedThere, usize),
  /// `here` ran it.
  Here,
  /// No place took it and this machine is not to.
  Nowhere,
}

impl PlacedMachines {
  /// The run waited for here and on every placed machine of the order, the checkout it was started in sent
  /// there where `sending` names nothing else: `here` stands it in this machine's line, under the race it is
  /// handed, on the calling thread. An order leaving this machine out waits on the others alone, `here` standing
  /// the run only as the last resort. A
  /// machine whose connection breaks under the run is left out and the run raced again from its beginning. A
  /// run that went has its wait, up to when it was settled for its machine, and its run written for whoever
  /// times it.
  pub(crate) fn moving(
    &self,
    ask: &PlaceAsk<'_>,
    here: &mut dyn FnMut(&Race),
    sending: Option<&Sending<'_>>,
  ) -> Moved {
    if sending.is_none() && kept_outside_copy(ask) {
      here(&self.kept_race(StaysKind::IgnoredFolder));
      return Moved::Here;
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
      answered: None,
    };
    // A caller sending words of its own reads the machine the race went to, so the runners take only the
    // checkout sent as it is.
    let runners = self.runners.as_ref().filter(|_| sending.is_none() && !self.stays_short(ask));

    if runners.is_none() {
      let words = &RUNNERS.words;

      self.says_unsent(if sending.is_some() { &words.own_words } else { &words.short_run });
    }

    let waited_for = Waited {
      ask,
      sending: sending.unwrap_or(&of_checkout),
      runners,
      pace: Pace::of(ask.env),
      asked: now_ms(),
      line: Mutex::new(None),
      said: AtomicBool::new(false),
    };
    let started = Instant::now();
    let mut order = self.order.clone();
    let away = self.leaves_here_out();

    while order.iter().any(|ordered| *ordered != Ordered::Here) {
      let race = Race::default();
      let labels = self.machines.iter().map(|machine| machine.settings.label().to_owned()).collect();
      let expected = self.expected(ask).map(|expected| (expected, labels));
      let board = Board::new(&self.order, self.balance, expected, away.then_some(&waited_for.line));
      let (went, given) = self.one_race(&waited_for, &order, &race, &board, here);

      if let Some(given) = given {
        if matches!(given, Moved::Here) {
          here(&self.kept_race(StaysKind::NoPlace));
        }

        return given;
      }

      let Some(Side::There(at)) = race.side() else { return Moved::Here };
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

          return Moved::There(ended, at);
        }
      }

      let lost = if at == self.machines.len() { Ordered::Runners } else { Ordered::Placed(at) };

      order.retain(|ordered| *ordered != lost);
    }

    if self.waits_off() {
      say_nowhere(&LANES.placed.cut_everywhere);
      return Moved::Nowhere;
    }

    here(&self.kept_race(StaysKind::NoPlace));
    Moved::Here
  }

  // Says why a run of an order the runners stand ahead in never goes to them.
  pub(super) fn says_unsent(&self, why: &str) {
    if let Some(runners) = &self.runners
      && PlacementSettings::around_runners(&self.order).is_some()
    {
      (runners.say.0)(&fill_marks(&RUNNERS.words.held, &[("why", why)]));
    }
  }

  // One race for the run over `order`. Where the runners stand ahead in it, the places before them are gone to
  // first and the runners then have the run alone, before the others are looked at.
  fn one_race(
    &self,
    run: &Waited<'_>,
    order: &[Ordered],
    race: &Race,
    board: &Board<'_>,
    here: &mut dyn FnMut(&Race),
  ) -> (Raced, Option<Moved>) {
    let ask = run.ask;
    let around = run.runners.and_then(|_| PlacementSettings::around_runners(order));
    let ahead = around.is_some();
    let mut here_first = false;

    if let Some((before, _)) = around {
      match self.gone_to_first(before, run, race, board) {
        Front::Went(went) => return (went, None),
        Front::Here => here_first = true,
        Front::Passed => {}
      }
    }

    let alone = ahead && !here_first;
    let (tell, steps) = mpsc::channel();
    let (stand, stood) = mpsc::channel::<()>();

    std::thread::scope(|scope| {
      let runners = run.runners.filter(|_| order.contains(&Ordered::Runners)).map(|runners| {
        let at = self.machines.len();
        let thread = scope.spawn(move || {
          let waits =
            |after| alone || waiting_here(ask).is_some_and(|entry| ahead || waited(&entry) >= after);
          let note = |why| board.note(at, &LANES.placed.runners, why);
          let told = |step: RunnersStep| {
            if ahead && let RunnersStep::Passed(why) = &step {
              run.say_once(runners, &runners.passed_line(why));
            }

            // Nobody listens once the runners no longer have the run alone.
            let _ = tell.send(step);
          };
          let stance = Stance {
            at,
            outlasts_rests: self.waits_off(),
            ahead,
          };

          runners.follow(stance, ask, race, &waits, &note, &told)
        });

        if alone {
          run.led(runners, race, &steps);
        }

        thread
      });
      // This machine taking it first, nothing is sent first past the runners.
      let stand = (!here_first).then_some(stand);
      let mover = scope.spawn(move || self.raced(ask, run.sending, order, race, &run.pace, board, stand));

      // Over once the mover drops its end, or once the run sent first has had its head start.
      let _ = stood.recv_timeout(run.pace.head_start);

      let given = if self.leaves_here_out() {
        let live = self.live(order, runners.is_some());
        let over = || mover.is_finished() && runners.as_ref().is_none_or(|thread| thread.is_finished());

        self.stand_away(ask, board, race, run.asked);
        let given = self.watched(ask, run.sending.stop, race, board, &live, &over, run.asked);

        // Left as soon as the run is settled, before its end is waited for.
        *run.line.lock().unwrap_or_else(PoisonError::into_inner) = None;
        given
      } else {
        if !matches!(race.side(), Some(Side::There(_))) {
          here(race);
        }

        None
      };

      // Settled whatever became of it, so the mover ends.
      race.claim(Side::Here);
      let went = mover.join().unwrap_or(Raced::Stayed);
      let there = runners.and_then(|thread| thread.join().ok()).unwrap_or(Raced::Stayed);

      (if there == Raced::Stayed { went } else { there }, given)
    })
  }

  // The places ahead of the runners: the run goes to one of them that takes it now, chosen as any is.
  fn gone_to_first(&self, before: &[Ordered], run: &Waited<'_>, race: &Race, board: &Board<'_>) -> Front {
    let ask = run.ask;
    let here_free = lane_takes(lane_closed(ask.env, ask.lane), false);
    let mut left: Vec<Ordered> = before
      .iter()
      .copied()
      .filter(|ordered| match ordered {
        Ordered::Placed(at) => self.machines[*at].settings.after_seconds.is_none(),
        Ordered::Here => here_free,
        Ordered::Runners => false,
      })
      .collect();
    let mut choosing = Choosing::among(&left);

    while let Some(at) = self.named_first(&left, ask, &mut choosing, board) {
      let machine = &self.machines[at];

      if machine.takes_now(ask) {
        let placed = PlacedRun::stand(ask, &checkout_of(&ask.cwd), machine.settings.label())
          .building(board.holds_build(at));

        match machine.sent(at, run.sending, race, &placed) {
          Ok(went) => return Front::Went(went),
          Err(why) => board.note(at, machine.settings.label(), why),
        }
      }

      left.retain(|ordered| *ordered != Ordered::Placed(at));
    }

    if left.contains(&Ordered::Here) { Front::Here } else { Front::Passed }
  }

  // The places of `order` a race waits on, by where each stands.
  fn live(&self, order: &[Ordered], runners: bool) -> Vec<usize> {
    order
      .iter()
      .filter_map(|ordered| match ordered {
        Ordered::Placed(at) => Some(*at),
        Ordered::Runners => runners.then_some(self.machines.len()),
        Ordered::Here => None,
      })
      .collect()
  }

  // The run stood in its line off this machine, once the one sent first has had its head start: the others are
  // looked at only for a run standing in a line.
  fn stand_away(&self, ask: &PlaceAsk<'_>, board: &Board<'_>, race: &Race, asked: i64) {
    if race.side().is_some() {
      return;
    }

    board.stand(|| {
      let command = ask.turn.map_or_else(|| ask.command.join(" "), str::to_owned);

      AwayWait::stand(ask.env, ask.lane, &ask.cwd.to_string_lossy(), &command, asked)
    });
  }

  // Waits, where this machine stands in no line, until the run is settled on a place: what becomes of it where
  // none takes it, its race then claimed so the threads end. It is given up too once `stop` is raised or the
  // harness it runs for is gone, and `over` says no thread looks any more.
  #[allow(clippy::too_many_arguments)]
  fn watched(
    &self,
    ask: &PlaceAsk<'_>,
    stop: &Stop,
    race: &Race,
    board: &Board<'_>,
    live: &[usize],
    over: &dyn Fn() -> bool,
    asked: i64,
  ) -> Option<Moved> {
    let pause = Stop::look_every().min(Pace::of(ask.env).every);
    let due = Duration::from_secs(LANES.numbers.notice_seconds);
    let mut said: Option<Instant> = None;

    while race.side().is_none() {
      let abandoned = given_up(ask.env, stop);

      if abandoned || over() || board.given_up(live, |why| self.last_resort.waits_for(why)) {
        if !race.claim(Side::Here) {
          return None;
        }

        if !abandoned && !self.waits_off() {
          return Some(Moved::Here);
        }

        say_nowhere(&board.reasons());
        return Some(Moved::Nowhere);
      }

      let places = board.reasons();

      if !places.is_empty() && said.is_none_or(|said| said.elapsed() >= due) {
        let seconds = ((now_ms() - asked) / 1000).to_string();
        let marks = [("places", places.as_str()), ("seconds", &seconds)];

        eprintln!("{}", fill_marks(&LANES.placed.waits_away, &marks));
        said = Some(Instant::now());
      }

      speak_for_holder();
      std::thread::sleep(pause);
    }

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

  // The threads beside the line here, one a machine of `order` and one for the run sent first, where `stand`
  // is given: it is dropped once this side is to stand in it.
  #[allow(clippy::too_many_arguments)]
  fn raced(
    &self,
    ask: &PlaceAsk<'_>,
    sending: &Sending<'_>,
    order: &[Ordered],
    race: &Race,
    pace: &Pace,
    board: &Board<'_>,
    stand: Option<Sender<()>>,
  ) -> Raced {
    let racing = self.racing(race);

    std::thread::scope(|scope| {
      let racing = &racing;
      // A short run a short command's seat here takes now is not sent off before it stands.
      let first = stand
        .filter(|_| !self.stays_short(ask))
        .map(|stand| scope.spawn(move || racing.send_first(order, ask, sending, race, pace, board, stand)));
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
            board.note(at, machine.settings.label(), PlaceReason::Lacking { programs: lacking });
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
              Err(why) => {
                board.left(at);
                board.note(at, machine.settings.label(), why);
                pace.rest
              }
              Ok(went) => return went,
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
      return machine.sent(at, sending, race, &placed).unwrap_or_else(|why| {
        board.note(at, machine.settings.label(), why);
        board.rests(at, Instant::now() + pace.rest);
        drop(stand);
        Raced::Stayed
      });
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

    // No machine's line is stood in from here by a run that waits off this one.
    if self.leaves_here_out() && matches!(choice.why, Reason::Waits) {
      return None;
    }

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

    let needed = peak_bytes(ask).unwrap_or(0).max(seat_free_bytes(ask.env));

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
  ) -> Result<Raced, PlaceReason> {
    let (bench, words) = (sending.made)(self, at, race)?;

    if race.side().is_some() {
      return Err(PlaceReason::Unreached);
    }

    let heard = Arc::new(AtomicU64::new(0));
    let there = || race.side() == Some(Side::There(at));
    let went = standing(self.settings.label(), &heard, &there, || {
      self.run_racing(&bench, &words, sending, Some(placed), &heard, (race, at))
    });

    if let Raced::Ended(code) = went
      && sending.answered.is_none_or(|answered| answered(at))
    {
      placed.ran(code);
    }

    if went != Raced::Stayed {
      return Ok(went);
    }

    if race.side().is_some() {
      return Err(PlaceReason::Unreached);
    }

    eprintln!("{}", fill_marks(&LANES.placed.stayed, &[("machine", self.settings.label())]));
    // The far side ended before its turn came: a try that failed, as one of a machine out of reach.
    Err(PlaceReason::Unreached)
  }

  // Why a run that did not go to a machine stayed: one that answers does not take this run for `why`.
  fn unsent(&self, why: &str) -> PlaceReason {
    if self.answers().is_ok() {
      PlaceReason::Unsendable {
        why: why.to_owned(),
      }
    } else {
      PlaceReason::Unreached
    }
  }

  // The checkout's bench there brought to where it stands; none where it cannot be or others run in it at
  // another state, said on a line unless the run was settled elsewhere meanwhile.
  pub(super) fn bench_to_move_to(
    &self,
    ask: &PlaceAsk<'_>,
    laying: Laying,
  ) -> Result<ReadyBench, PlaceReason> {
    let checkout = checkout_of(&ask.cwd);
    let commit = git(&checkout, &["rev-parse", "HEAD"]);
    let machine = self.settings.label();

    match self.made_ready(&checkout, &commit, BenchFor::Run, &[], &[], laying) {
      Ok(Some(bench)) => Ok(ReadyBench {
        within: place_in_checkout(&ask.cwd),
        from: named_paths::spellings(ask.command, &checkout),
        ..bench
      }),
      _ if self.let_go.raised() => Err(PlaceReason::Unreached),
      // Others' run in it ends, so it is room the run waits for.
      Ok(None) => {
        eprintln!("{}", fill_marks(&LANES.placed.bench_busy, &[("machine", machine)]));
        Err(PlaceReason::Full)
      }
      Err(said) => {
        eprintln!("{}", fill_marks(&LANES.placed.stayed_unready, &[("machine", machine), ("said", &said)]));
        Err(self.unsent(&said))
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
        board.note(at, machine.settings.label(), PlaceReason::Unreached);
      }

      return Some(Err(()));
    };
    // A run sent there that had not started as the answer was given holds a seat the answer does not count.
    let pending = read_placed(&lock_path(ask.env, ask.lane))
      .iter()
      .filter(|placed| placed.machine == machine.settings.label())
      .filter(|placed| placed.entry.since.is_none_or(|since| since > seen.asked_at))
      .count();
    // A run's line off this machine keeps no peak of its own.
    let expected = entry.expected_bytes.or_else(|| peak_bytes(ask));
    let needed = expected.unwrap_or(0).max(seat_free_bytes(ask.env));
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
      board.note(at, machine.settings.label(), why);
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
      board.note(at, machine.settings.label(), PlaceReason::Unreached);
      return Some(Err(()));
    }

    let placed = PlacedRun::stand(ask, &checkout_of(&ask.cwd), machine.settings.label());

    Some(Ok(placed.building(board.holds_build(at))))
  }
}

// Whether nobody is left to run a waiting run for.
pub(super) fn given_up(env: &Env, stop: &Stop) -> bool {
  stop.raised() || harness_pid(env).is_some_and(|pid| !process_alive(pid))
}

// The memory the run's kept turns show it to take.
fn peak_bytes(ask: &PlaceAsk<'_>) -> Option<u64> {
  PeakRecord::of(ask.env, &ask.cwd.to_string_lossy(), ask.turn?).and_then(|peaks| peaks.expected_bytes())
}

fn say_nowhere(places: &str) {
  eprintln!("{}", fill_marks(&LANES.placed.runs_nowhere, &[("places", places)]));
}

// This process's own ticket where it stands waiting in a line of the lane, here or off this machine, under the run's turn where it
// names one: another turn of this process may stand in the line too.
fn waiting_here(ask: &PlaceAsk<'_>) -> Option<TurnEntry> {
  let me = i64::from(std::process::id());

  [
    lock_path(ask.env, ask.lane),
    short_lock_path(ask.env),
    away_lock_path(ask.env, ask.lane),
  ]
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
