//! The placed machines together, the one member of the placement type that walks the settings' orders
//! (docs/boundary.md, 「Placement」). What one machine does is its `MachinePlacement`'s.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

use super::mover::given_up;
use bmo_testbed_core::events::Hook;
use bmo_testbed_core::expected::Expected;
use bmo_testbed_core::machine_hook::machine_hook;
use bmo_testbed_core::placement::{
  EndedThere, Fill, PlaceAsk, Placement, SetAsk, lane_closed, lane_taken, lane_takes, machine_loaded,
  takes_short_run,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::silence::speak_for_holder;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::NOT_RUN_EXIT_CODE;
use bmo_testbed_core::turn::{
  AwayWait, BACK_ON_VARIABLE, Env, Lane, PlaceReason, Race, StaysKind, process_env,
};
use bmo_testbed_core::turn_runs::TurnRuns;
use bmo_testbed_core::verb::home_of;
use bmo_testbed_suite::built;
use bmo_testbed_suite::crates::checkout_target_dir;

use super::bench::kept_outside_copy;
use super::choice::{Choice, Reason, Standing, soonest};
use super::connection::{ask_within, beat, connect_pauses, grace};
use super::mover::{Pace, record_sent};
use super::runners::RunnerPlacement;
use super::survey::{Answers, Wanted, survey, surveyed_lacking};
use super::{
  Answered, Balance, LastResort, Laying, LetGo, MachinePlacement, MachineState, Ordered, PlacementSettings,
  running_deploy_tree,
};

/// Every placed machine the settings name, with the orders they are walked in.
pub struct PlacedMachines {
  /// The machines, in the order the settings write them; an `Ordered::Placed` counts into them.
  pub machines: Vec<MachinePlacement>,
  /// The order a run walks.
  pub order: Vec<Ordered>,
  /// The order a change check over several checkouts walks.
  pub combined_order: Vec<Ordered>,
  /// How a run chooses among the machines of its order.
  pub balance: Balance,
  /// What a run does where no place off this machine takes it and `order` leaves this machine out.
  pub last_resort: LastResort,
  /// GitHub Actions' runners, where the settings have them.
  pub runners: Option<RunnerPlacement>,
}

/// What one run's choosing holds from one choice to the next.
pub(super) struct Choosing {
  // Whether there was more than one place to choose between, so that each choice is said.
  several: bool,
  // The machines already said to be passed.
  told: BTreeSet<usize>,
}

impl Choosing {
  pub(super) fn among(order: &[Ordered]) -> Self {
    Self {
      several: PlacementSettings::machines_of(order).len() > 1,
      told: BTreeSet::new(),
    }
  }
}

// Whether every machine that answered its lane has each seat taken, one of them at least answering so.
fn none_free(answers: &Answers) -> bool {
  answers.values().any(|answer| matches!(answer, Answered::Full(_)))
    && !answers.values().any(|answer| matches!(answer, Answered::Free(_)))
}

// The wait of a run for a seat on any machine: it stands in the line of those waiting off this machine, and is
// said as a turn's wait is.
#[derive(Default)]
struct Waiting {
  asked: Option<i64>,
  said: Option<Instant>,
  line: Option<AwayWait>,
  // Raised where the set waited for is let go.
  stop: Stop,
  // The last reason each machine took no run, kept while the run is out of the line.
  places: BTreeMap<usize, PlaceReason>,
}

impl Waiting {
  // Why each machine of `answers` without a seat for the run took none; a machine passed over now may not be
  // asked again before the wait.
  fn heard(&mut self, answers: &Answers) {
    for (at, answer) in answers {
      let why = match answer {
        Answered::Full(_) => PlaceReason::Full,
        Answered::Loaded(_) => PlaceReason::Loaded,
        Answered::Unreached(_) => PlaceReason::Unreached,
        Answered::Free(_) => continue,
      };

      self.places.insert(*at, why);
    }
  }

  // One pause of the wait, the run standing in the line with each machine's last reason.
  fn pause(&mut self, ask: &PlaceAsk<'_>, machines: &[MachinePlacement]) {
    let asked = *self.asked.get_or_insert_with(now_ms);
    let line = self.line.get_or_insert_with(|| {
      let command = ask.turn.map_or_else(|| ask.command.join(" "), str::to_owned);

      AwayWait::stand(ask.env, ask.lane, &ask.cwd.to_string_lossy(), &command, asked)
    });

    for (at, why) in &self.places {
      line.note(machines[*at].settings.label(), why.clone());
    }

    let due = Duration::from_secs(LANES.numbers.notice_seconds);

    if self.said.is_none_or(|said| said.elapsed() >= due) {
      let seconds = ((now_ms() - asked) / 1000).to_string();

      eprintln!("{}", fill_marks(&LANES.placed.waits_for_seat, &[("seconds", &seconds)]));
      self.said = Some(Instant::now());
    }

    speak_for_holder();
    std::thread::sleep(Pace::of(ask.env).every);
  }

  // Why the machine at `at` turned the run away as it was sent there.
  fn declined(&mut self, at: usize, why: PlaceReason) {
    self.places.insert(at, why);
  }

  // Whether the machine at `at` takes the run at no later time.
  fn never(&self, at: usize) -> bool {
    self.places.get(&at).is_some_and(|why| !LastResort::Wait.waits_for(why))
  }

  fn reasons(&self, machines: &[MachinePlacement]) -> String {
    let said: Vec<String> = self
      .places
      .iter()
      .map(|(at, why)| format!("{}: {}", machines[*at].settings.label(), why.words()))
      .collect();

    said.join("; ")
  }

  // Out of the line while the run is sent.
  fn leave(&mut self) {
    self.line = None;
  }
}

// The places of `order` as this machine and the answers have them.
fn standings(order: &[Ordered], here: Option<Standing>, answers: &Answers) -> Vec<Standing> {
  order
    .iter()
    .filter_map(|ordered| match ordered {
      Ordered::Here => here,
      Ordered::Placed(at) => {
        let answer = answers.get(at);
        let fill = match answer {
          Some(Answered::Free(fill) | Answered::Full(fill)) => Some(*fill),
          Some(Answered::Loaded(_) | Answered::Unreached(_)) | None => None,
        };

        Some(Standing {
          place: *ordered,
          fill,
          loaded: matches!(answer, Some(Answered::Loaded(_))),
        })
      }
      Ordered::Runners => None,
    })
    .collect()
}

impl PlacedMachines {
  /// The machines under a data root, their benches standing under the home `env` names and their events going
  /// to the machine's own hook: none where the settings name no machine or do not read, the reason said on a
  /// line; the line naming `HOME` where they name one and `env` names no home.
  pub fn named(data_root: &Path, env: &Env) -> Option<Result<Self, String>> {
    match PlacementSettings::read(data_root)? {
      Ok(settings) if settings.paused() => None,
      Ok(settings) => Some(Self::of(settings, data_root, env)),
      Err(why) => {
        eprintln!("{why}");
        None
      }
    }
  }

  fn of(settings: PlacementSettings, data_root: &Path, env: &Env) -> Result<Self, String> {
    let home = home_of(env)?;
    let order = settings.order()?;
    let combined_order = settings.combined_order()?;
    let balance = settings.balance();
    let last_resort = settings.last_resort();
    let runners = settings
      .runners
      .as_ref()
      .map(|runners| RunnerPlacement::of(runners, data_root, &home, hook(data_root)));
    let machines = settings
      .machines
      .into_iter()
      .map(|settings| MachinePlacement {
        settings,
        home: home.clone(),
        deploy_tree: running_deploy_tree(),
        data_root: data_root.to_path_buf(),
        hook: hook(data_root),
        pauses: connect_pauses(),
        ask_within: ask_within(),
        grace: grace(),
        beat: beat(),
        let_go: LetGo::default(),
      })
      .collect();

    Ok(Self {
      machines,
      order,
      combined_order,
      balance,
      last_resort,
      runners,
    })
  }

  /// What `status` lists as staying on this machine: nothing where the order leaves it in.
  pub fn stays_listed(&self) -> Vec<StaysKind> {
    // A set may land here by `combined_order`, and consumers are sent to no runner.
    let no_place = self.last_resort == LastResort::Local
      || self.combined_order.contains(&Ordered::Here)
      || !self.order.iter().any(|ordered| matches!(ordered, Ordered::Placed(_)));
    let listed = |kind: &StaysKind| *kind != StaysKind::NoPlace || no_place;

    if !self.leaves_here_out() {
      return Vec::new();
    }

    StaysKind::ALL.into_iter().filter(listed).collect()
  }

  /// Whether `order` leaves this machine out (docs/boundary.md, 「Placement」).
  pub fn leaves_here_out(&self) -> bool {
    PlacementSettings::leaves_here_out(&self.order, self.last_resort)
  }

  /// The machine of `order` whose lane stands least full, each read as its share of its own seats and the first
  /// of the order taken where two stand alike, every placed one asked at once. A placed machine that is loaded is
  /// passed over, as one that had not answered when the choice was made, and one not reached where another placed
  /// machine answers its fill; with none that does it reads as a full lane, so it is still tried. This machine, loaded, is passed over only for a placed machine with a seat free, since a run waiting
  /// in another machine's line starts no sooner than one waiting here. None where every machine is passed over,
  /// and then the run runs here (docs/boundary.md, 「Placement」).
  pub fn least_full(&self, order: &[Ordered], env: &Env, lane: Lane) -> Option<Ordered> {
    self.weighed(order, env, lane, None, None).0.map(|choice| choice.place)
  }

  // The build the machines are asked about, where the run is placed by how soon it ends and makes one.
  pub(super) fn wanted<'a>(&self, ask: &PlaceAsk<'a>) -> Option<Wanted<'a>> {
    (self.balance == Balance::Soonest).then(|| Wanted::of(ask)).flatten()
  }

  // What the run is expected to take on each machine, where it is placed by that and the kept turns say.
  pub(super) fn expected(&self, ask: &PlaceAsk<'_>) -> Option<Expected> {
    if self.balance != Balance::Soonest {
      return None;
    }

    let runs = TurnRuns::of(ask.env, &ask.cwd.to_string_lossy(), ask.turn?)?;

    Expected::of(&runs.every_command(), ask.build.is_some(), now_ms())
  }

  // The label the kept turns know a place by; none for this machine.
  pub(super) fn kept_as(&self, place: Ordered) -> Option<&str> {
    match place {
      Ordered::Placed(at) => Some(self.machines[at].settings.label()),
      Ordered::Here | Ordered::Runners => None,
    }
  }

  // This machine as it stands for a run that wants the `wanted` build.
  fn standing_here(&self, env: &Env, lane: Lane, wanted: Option<&Wanted<'_>>) -> Standing {
    let mut fill = lane_taken(env, lane);

    fill.holds = wanted
      .is_some_and(|wanted| built::stands(&checkout_target_dir(&wanted.checkout), wanted.build, now_ms()));

    Standing {
      place: Ordered::Here,
      fill: Some(fill),
      loaded: machine_loaded(env).is_some(),
    }
  }

  // The place with a seat free the run is `expected` to end on first, else the choice `least_full` makes, with
  // what the placed machines answered, asked too whether they hold the `wanted` build.
  pub(super) fn weighed(
    &self,
    order: &[Ordered],
    env: &Env,
    lane: Lane,
    wanted: Option<&Wanted<'_>>,
    expected: Option<&Expected>,
  ) -> (Option<Choice>, Answers) {
    let standing = order.contains(&Ordered::Here).then(|| self.standing_here(env, lane, wanted));
    let here = standing.and_then(|standing| standing.fill.map(|fill| (fill, standing.loaded)));
    let looks = wanted.is_some() || expected.is_some();
    let hurried = looks && here.is_some_and(|(fill, loaded)| fill.free() && !loaded);
    let fill_of = |answer: &Answered| match answer {
      Answered::Free(fill) | Answered::Full(fill) => Some(*fill),
      Answered::Loaded(_) | Answered::Unreached(_) => None,
    };
    // Settled once an empty lane stands before every machine still to answer, since none can be less full.
    let unbeaten = |answers: &Answers| {
      for ordered in order {
        match ordered {
          Ordered::Here => {
            if here.is_some_and(|(fill, loaded)| fill.taken == 0 && !loaded) {
              return true;
            }
          }
          Ordered::Placed(at) => match answers.get(at) {
            None => return false,
            Some(answer) => {
              if fill_of(answer).is_some_and(|fill| fill.taken == 0) {
                return true;
              }
            }
          },
          Ordered::Runners => {}
        }
      }

      true
    };
    let asked = self.asked(order);
    // Any machine still to answer may be the one the run ends on first.
    let answers = survey(&asked, lane, wanted, hurried, |answers| match expected {
      Some(_) => asked.iter().all(|(at, _)| answers.contains_key(at)),
      None => unbeaten(answers),
    });

    if let Some(expected) = expected {
      let places = standings(order, standing, &answers);
      let chosen = soonest(&places, |place, holds| expected.seconds(self.kept_as(place), holds));

      if chosen.is_some() {
        return (chosen, answers);
      }
    }

    let none_filled = answers.values().all(|answer| fill_of(answer).is_none());
    let weight = |answer: &Answered| match answer {
      Answered::Unreached(_) if none_filled => Some(Fill {
        taken: 1,
        seats: 1,
        memory: None,
        holds: false,
      }),
      answer => fill_of(answer),
    };
    let read: Vec<(Fill, Ordered)> = order
      .iter()
      .filter_map(|ordered| {
        let fill = match ordered {
          Ordered::Here => here?.0,
          Ordered::Placed(at) => weight(answers.get(at)?)?,
          Ordered::Runners => return None,
        };

        Some((fill, *ordered))
      })
      .collect();
    let free_there = read.iter().any(|(fill, ordered)| *ordered != Ordered::Here && fill.free());
    let here_passed = free_there && here.is_some_and(|(_, loaded)| loaded);

    // Placed by when it ends, a run no place takes now joins no other machine's line while it can stand here
    // and take whichever seat frees first.
    if self.balance == Balance::Soonest && here.is_some() && !read.iter().any(|(fill, _)| fill.free()) {
      let waits = Choice {
        place: Ordered::Here,
        why: Reason::Waits,
      };

      return (Some(waits), answers);
    }

    let least = read
      .into_iter()
      .filter(|(_, ordered)| !(here_passed && *ordered == Ordered::Here))
      .reduce(|least, next| if next.0.less_than(&least.0) { next } else { least })
      .map(|(_, place)| Choice {
        place,
        why: Reason::LeastFull,
      });

    (least, answers)
  }

  /// Every machine as `status` reads it, all asked at once, in the settings' order; one `order` leaves out said
  /// to take no run.
  pub fn states(&self) -> Vec<MachineState> {
    std::thread::scope(|scope| {
      let asked: Vec<_> =
        self.machines.iter().map(|machine| scope.spawn(move || machine.state())).collect();

      asked
        .into_iter()
        .enumerate()
        .map(|(at, asked)| {
          let mut state = asked.join().unwrap_or_else(|why| std::panic::resume_unwind(why));

          if !self.order.contains(&Ordered::Placed(at)) {
            state.leave_out();
          }

          state
        })
        .collect()
    })
  }

  // The placed machines `order` names, each with its place in the settings.
  fn asked(&self, order: &[Ordered]) -> Vec<(usize, &MachinePlacement)> {
    order
      .iter()
      .filter_map(|ordered| match ordered {
        Ordered::Placed(at) => Some((*at, &self.machines[*at])),
        Ordered::Here | Ordered::Runners => None,
      })
      .collect()
  }

  // A short run stays in a short command's seat here, but not where the order leaves this machine out.
  pub(super) fn stays_short(&self, ask: &PlaceAsk<'_>) -> bool {
    !self.leaves_here_out() && takes_short_run(ask)
  }

  // Whether a run no place takes waits, or ends not run, rather than running here.
  pub(crate) fn waits_off(&self) -> bool {
    self.leaves_here_out() && self.last_resort == LastResort::Wait
  }

  // The set walked over `combined_order`, and walked again where the run waits and its order names no line here:
  // it ends not run once no machine ever takes it.
  fn walked_set(&self, ask: &SetAsk<'_>) -> Option<u8> {
    let send = |machine: &MachinePlacement, last, _, _| machine.placed_set(ask, last);
    let mut waiting = Waiting {
      stop: ask.stop.clone(),
      ..Waiting::default()
    };

    loop {
      let ended = self.walked(&self.combined_order, &ask.run, send, &mut waiting);

      if ended.is_some() || !self.waits_off() || self.combined_order.contains(&Ordered::Here) {
        return ended;
      }

      let asked = self.asked(&self.combined_order);

      for (at, programs) in surveyed_lacking(&asked, ask.run.programs) {
        waiting.declined(at, PlaceReason::Lacking { programs });
      }

      if given_up(ask.run.env, ask.stop) || asked.iter().all(|(at, _)| waiting.never(*at)) {
        eprintln!(
          "{}",
          fill_marks(&LANES.placed.runs_nowhere, &[("places", &waiting.reasons(&self.machines))])
        );
        return Some(NOT_RUN_EXIT_CODE);
      }

      // The order is walked again once a failed try has rested.
      let again = Instant::now() + Pace::of(ask.run.env).rest;

      while Instant::now() < again && !given_up(ask.run.env, ask.stop) {
        waiting.pause(&ask.run, &self.machines);
      }
    }
  }

  // The work sent down `order` as `send` sends it to one machine, told whether that one takes it though every
  // seat is held, and whether another place that answers is left to go to; the code it ended with there, or none
  // where it stays here. A machine that does not take it is left out, with those found loaded or not reached, and
  // the choice made again. Where no line here stands to look from, a run or set placed by when it ends is
  // sent to no full machine's line: it asks again until a seat frees, a machine left out gone to again once it
  // has rested.
  fn walked(
    &self,
    order: &[Ordered],
    ask: &PlaceAsk<'_>,
    send: impl Fn(&MachinePlacement, bool, bool, Option<bool>) -> Result<u8, PlaceReason>,
    waiting: &mut Waiting,
  ) -> Option<u8> {
    let here_too = order.contains(&Ordered::Here);
    let wanted = self.wanted(ask);
    let expected = self.expected(ask);
    let mut left = PlacementSettings::machines_of(order);
    let mut choosing = Choosing::among(order);
    let waits_unsent = self.balance == Balance::Soonest && !here_too && left.len() > 1;
    // Since when a machine has been left out of a waiting run.
    let mut passed: Option<Instant> = None;

    loop {
      if self.waits_off() && given_up(ask.env, &waiting.stop) {
        return None;
      }

      if waits_unsent && passed.is_some_and(|since| since.elapsed() >= Pace::of(ask.env).rest) {
        left = PlacementSettings::machines_of(order);
        passed = None;
      }

      // With every machine left out, it waits on while one of them is only full.
      if waits_unsent && left.is_empty() {
        let every = PlacementSettings::machines_of(order);
        let (_, answers) = self.weighed(&every, ask.env, ask.lane, None, None);

        if !answers.values().any(|answer| matches!(answer, Answered::Full(_))) {
          return None;
        }

        waiting.heard(&answers);
        waiting.pause(ask, &self.machines);
        continue;
      }

      let (choice, answers) = if self.balance == Balance::Order {
        // Nothing past this machine is gone to while it takes the run.
        let reach = match left.iter().position(|ordered| *ordered == Ordered::Here) {
          Some(here) if lane_closed(ask.env, ask.lane).is_none() => &left[..=here],
          _ => &left[..],
        };

        if self.asked(reach).len() <= 1 {
          return self.in_turn(reach, ask, &choosing, here_too, &send, waiting);
        }

        self.chosen(reach, ask, &mut choosing)?
      } else {
        let (choice, answers) = self.weighed(&left, ask.env, ask.lane, wanted.as_ref(), expected.as_ref());

        waiting.heard(&answers);

        if waits_unsent && none_free(&answers) {
          waiting.pause(ask, &self.machines);
          continue;
        }

        (choice?, answers)
      };

      self.say(&choosing, &choice);

      let Ordered::Placed(at) = choice.place else { return None };
      // The place expected soonest was free as it was asked: one filled since passes the run on.
      // A run waiting unsent stands in no machine's line.
      let last = !waits_unsent
        && match choice.why {
          Reason::Soonest { .. } => false,
          Reason::Waits => true,
          Reason::LeastFull | Reason::Order => self.balance != Balance::Order,
        };

      left.retain(|ordered| match ordered {
        Ordered::Here => true,
        Ordered::Runners => false,
        Ordered::Placed(other) => {
          *other != at && !matches!(answers.get(other), Some(Answered::Loaded(_) | Answered::Unreached(_)))
        }
      });

      passed.get_or_insert_with(Instant::now);

      let another = here_too
        || waits_unsent
        || self
          .asked(&left)
          .iter()
          .any(|(other, _)| matches!(answers.get(other), Some(Answered::Free(_) | Answered::Full(_))));

      let holds = match answers.get(&at) {
        Some(Answered::Free(fill) | Answered::Full(fill)) if wanted.is_some() => Some(fill.holds),
        _ => None,
      };

      waiting.leave();

      // With no other place that answers, it waits in this one's line though its seat went since it was asked.
      match send(&self.machines[at], last || !another, another, holds) {
        Ok(code) => return Some(code),
        Err(why) => waiting.declined(at, why),
      }
    }
  }

  // The line saying why a run choosing between places goes where it does.
  pub(super) fn say(&self, choosing: &Choosing, choice: &Choice) {
    if !choosing.several {
      return;
    }

    let words = &LANES.placed;
    let name = |place: Ordered| match place {
      Ordered::Placed(at) => self.machines[at].settings.label(),
      Ordered::Here | Ordered::Runners => words.this_machine.as_str(),
    };
    let (line, seconds, other, other_seconds) = match choice.why {
      Reason::Soonest {
        seconds,
        next: Some((other, other_seconds)),
      } => (&words.chosen_soonest, seconds, name(other), other_seconds),
      Reason::Soonest {
        seconds,
        next: None,
      } => (&words.chosen_soonest_alone, seconds, "", 0.0),
      Reason::LeastFull => (&words.chosen_least, 0.0, "", 0.0),
      Reason::Order => (&words.chosen_order, 0.0, "", 0.0),
      Reason::Waits => (&words.chosen_waits, 0.0, "", 0.0),
    };
    let marks = [
      ("machine", name(choice.place)),
      ("seconds", &format!("{seconds:.0}")),
      ("other", other),
      ("other_seconds", &format!("{other_seconds:.0}")),
    ];

    eprintln!("{}", fill_marks(line, &marks));
  }

  // Each place of `order` tried in turn, none asked before it is gone to: with one placed machine there is
  // nothing to choose between.
  fn in_turn(
    &self,
    order: &[Ordered],
    ask: &PlaceAsk<'_>,
    choosing: &Choosing,
    here_too: bool,
    send: &impl Fn(&MachinePlacement, bool, bool, Option<bool>) -> Result<u8, PlaceReason>,
    waiting: &mut Waiting,
  ) -> Option<u8> {
    for (at, ordered) in order.iter().enumerate() {
      let stands_last = at + 1 == order.len();

      let by_order = |why| Choice {
        place: *ordered,
        why,
      };

      match ordered {
        Ordered::Here => {
          let closed = lane_closed(ask.env, ask.lane);
          // The last of the order takes a run into its line though no seat stands free.
          let why = if closed.is_some() { Reason::Waits } else { Reason::Order };

          if lane_takes(closed, stands_last) {
            self.say(choosing, &by_order(why));
            return None;
          }
        }
        Ordered::Runners => {}
        Ordered::Placed(machine) => {
          self.say(choosing, &by_order(Reason::Order));

          match send(&self.machines[*machine], stands_last, here_too || !stands_last, None) {
            Ok(code) => return Some(code),
            Err(why) => waiting.declined(*machine, why),
          }
        }
      }
    }

    None
  }

  // The place of `order` a run goes to, asked of its placed machines at once: the first that takes it now, else
  // the last that is not loaded, in whose line it waits; none where there is none. Each machine passed over is
  // said once, however often the choice is made.
  pub(super) fn chosen(
    &self,
    order: &[Ordered],
    ask: &PlaceAsk<'_>,
    choosing: &mut Choosing,
  ) -> Option<(Choice, Answers)> {
    let closed = lane_closed(ask.env, ask.lane);
    let here_free = closed.is_none();
    let here_waits = lane_takes(closed, true);
    let answers = survey(&self.asked(order), ask.lane, None, false, |answers| {
      for ordered in order {
        match ordered {
          Ordered::Here if here_free => return true,
          Ordered::Here | Ordered::Runners => {}
          Ordered::Placed(at) => match answers.get(at) {
            None => return false,
            Some(Answered::Free(_)) => return true,
            Some(_) => {}
          },
        }
      }

      true
    });
    let free = order.iter().position(|ordered| match ordered {
      Ordered::Here => here_free,
      Ordered::Placed(at) => matches!(answers.get(at), Some(Answered::Free(_))),
      Ordered::Runners => false,
    });
    let goes = free.or_else(|| {
      order.iter().rposition(|ordered| match ordered {
        Ordered::Here => here_waits,
        Ordered::Placed(at) => matches!(answers.get(at), Some(Answered::Full(_))),
        Ordered::Runners => false,
      })
    });
    let why = if free.is_some() { Reason::Order } else { Reason::Waits };
    // Those before a free one were passed for it; with none free, every other one is.
    let passed = order.iter().enumerate().filter(|(place, _)| match free {
      Some(free) => *place < free,
      None => Some(*place) != goes,
    });

    for (_, ordered) in passed {
      if let Ordered::Placed(at) = ordered
        && choosing.told.insert(*at)
      {
        self.machines[*at].passed(ask, answers.get(at));
      }
    }

    goes.map(|goes| {
      (
        Choice {
          place: order[goes],
          why,
        },
        answers,
      )
    })
  }
}

impl PlacedMachines {
  // A run of a program this machine lacks never stands in its line: it goes to a placed machine that has every
  // one, and to `here`, which says what is missing, where none takes it.
  pub(super) fn sent_off(&self, ask: &PlaceAsk<'_>, here: &mut dyn FnMut(&Race)) -> Option<EndedThere> {
    let outside = kept_outside_copy(ask);

    // One kept for its folder has said its own line.
    if !outside {
      self.says_unsent(&RUNNERS.words.lacks_here);
    }

    let code = (!outside).then(|| self.providing(ask)).flatten();

    if code.is_none() {
      here(&self.kept_race(StaysKind::NoPlace));
    }

    code.map(EndedThere::untimed)
  }

  // The run walked over the placed machines of the order that do not answer they lack a program, waited for
  // while those left are only loaded.
  fn providing(&self, ask: &PlaceAsk<'_>) -> Option<u8> {
    let lacking = surveyed_lacking(&self.asked(&self.order), ask.programs);

    for (at, programs) in &lacking {
      self.machines[*at].say_lacking(programs);
    }

    let mut left: Vec<Ordered> = self
      .order
      .iter()
      .copied()
      .filter(|ordered| matches!(ordered, Ordered::Placed(at) if !lacking.contains_key(at)))
      .collect();
    let rest = Pace::of(ask.env).rest;
    let mut told = false;

    while !left.is_empty() {
      let (mut loaded, takes) = self.loaded_among(&left, ask.lane, false);

      if takes || loaded.is_empty() {
        let send = |machine: &MachinePlacement, last, another, holds| {
          machine.placed_timed(ask, last, another, holds)
        };

        if let Some(code) = self.walked(&left, ask, send, &mut Waiting::default()) {
          return Some(code);
        }

        // Every answer is heard: one that takes the run may just have turned it away, beside a slower loaded one.
        let (since, _) = self.loaded_among(&left, ask.lane, true);

        loaded.extend(since.into_iter().filter(|one| !loaded.contains(one)).collect::<Vec<_>>());
      }

      left = loaded;

      if !left.is_empty() {
        if !told {
          let programs = ask.programs.join(", ");

          eprintln!("{}", fill_marks(&LANES.placed.lacking_waits, &[("programs", &programs)]));
          told = true;
        }

        std::thread::sleep(rest);
      }
    }

    None
  }

  // The machines of `order` that answer they are loaded, and whether any other answers its fill, which ends the
  // hearing unless `every` answer is asked for.
  fn loaded_among(&self, order: &[Ordered], lane: Lane, every: bool) -> (Vec<Ordered>, bool) {
    let takes = |answer: &Answered| matches!(answer, Answered::Free(_) | Answered::Full(_));
    let answers =
      survey(&self.asked(order), lane, None, false, |answers| !every && answers.values().any(takes));
    let loaded = order
      .iter()
      .copied()
      .filter(|ordered| {
        matches!(ordered, Ordered::Placed(at) if matches!(answers.get(at), Some(Answered::Loaded(_))))
      })
      .collect();

    (loaded, answers.values().any(takes))
  }
}

impl MachinePlacement {
  // The run placed here before it stands anywhere, its time and this machine written for whoever times it. A
  // bench others run in at another state is not gone to while the run has another place to go.
  fn placed_timed(
    &self,
    ask: &PlaceAsk<'_>,
    last: bool,
    another: bool,
    holds: Option<bool>,
  ) -> Result<u8, PlaceReason> {
    let started = Instant::now();
    let laying = if another { Laying::Aside } else { Laying::Over };

    self
      .placed(ask, last, laying, holds)
      .inspect(|_| record_sent(ask, self.settings.label(), 0.0, started.elapsed().as_secs_f64()))
  }
}

fn hook(data_root: &Path) -> Hook {
  machine_hook(data_root, &process_env())
}

impl Placement for PlacedMachines {
  fn moves(&self) -> bool {
    PlacementSettings::names_both(&self.order) || self.leaves_here_out()
  }

  fn sends_every_step(&self) -> bool {
    self.leaves_here_out()
  }

  fn rewrites_paths(&self) -> bool {
    true
  }

  fn sends_to_runners(&self) -> bool {
    self.runners.is_some() && self.order.contains(&Ordered::Runners)
  }

  fn leaves_here_out(&self) -> bool {
    PlacedMachines::leaves_here_out(self)
  }

  fn stays(&self, line: &str) -> Option<String> {
    (PlacedMachines::leaves_here_out(self)
      || PlacementSettings::around_runners(&self.order).is_some()
      || self.order.iter().any(|at| matches!(at, Ordered::Placed(_))))
    .then(|| line.to_owned())
  }

  fn moves_set(&self) -> bool {
    PlacementSettings::steps_move(&self.order, &self.combined_order)
  }

  /// A second run of a failed step goes back to where its first ran; every other run, and one that place does
  /// not take, goes by the order.
  fn place_moving(&self, ask: &PlaceAsk<'_>, here: &mut dyn FnMut(&Race)) -> Option<EndedThere> {
    match ask.env.get(BACK_ON_VARIABLE) {
      Some(back) => self.back_on(back, ask, here),
      None => self.by_order(ask, here),
    }
  }

  /// The run walks the order: it goes to the first machine that takes a run of its lane now, where a machine
  /// whose every seat is held or waited for takes one only from the last of the order, and a loaded machine
  /// takes none wherever it stands. A machine that does not take it passes the run on, and a run no machine
  /// took runs where it was started, in this machine's line. A short run a short command's seat here takes now
  /// stays, whatever the order says.
  fn place(&self, ask: &PlaceAsk<'_>) -> Option<u8> {
    if kept_outside_copy(ask) || self.stays_short(ask) {
      return None;
    }

    let send =
      |machine: &MachinePlacement, last, another, holds| machine.placed_timed(ask, last, another, holds);

    self.walked(&self.order, ask, send, &mut Waiting::default())
  }

  /// The set walks `combined_order` as a run walks `order`: by default the placed machines alone, so a set
  /// placed by when it ends waits for the first of two or more to free, and any other waits in the last one's
  /// line, which only a machine loaded past its share turns away.
  fn place_set(&self, ask: &SetAsk<'_>) -> Option<u8> {
    // Checked here, where each heavy step waits on both on its own.
    if self.moves_set() {
      return None;
    }

    self.walked_set(ask)
  }
}
