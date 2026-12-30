//! The placed machines together, the one member of the placement type that walks the settings' orders
//! (docs/boundary.md, 「Placement」). What one machine does is its `MachinePlacement`'s.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Instant;

use bmo_testbed_core::events::Hook;
use bmo_testbed_core::machine_hook::machine_hook;
use bmo_testbed_core::placement::{
  EndedThere, Fill, PlaceAsk, Placement, SetAsk, lane_closed, lane_taken, lane_takes, machine_loaded,
  takes_short_run,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::turn::{BACK_ON_VARIABLE, Env, Lane, Race, process_env};
use bmo_testbed_core::verb::home_of;
use bmo_testbed_suite::built;
use bmo_testbed_suite::crates::checkout_target_dir;

use super::bench::kept_outside_copy;
use super::choice::{Choice, Missed, Reason, Standing, holder, missed, worth_going};
use super::connection::{ask_within, beat, connect_pauses, grace};
use super::mover::{Pace, record_sent};
use super::runners::RunnerPlacement;
use super::survey::{Answers, Wanted, survey, surveyed_lacking};
use super::{
  Answered, Laying, LetGo, MachinePlacement, MachineState, Ordered, PlacementSettings, running_deploy_tree,
};

/// Every placed machine the settings name, with the orders they are walked in.
pub struct PlacedMachines {
  /// The machines, in the order the settings write them; an `Ordered::Placed` counts into them.
  pub machines: Vec<MachinePlacement>,
  /// The order a run walks.
  pub order: Vec<Ordered>,
  /// The order a change check over several checkouts walks.
  pub combined_order: Vec<Ordered>,
  /// Whether a run goes to the least full machine of its order rather than the first that takes it.
  pub even: bool,
  /// GitHub Actions' runners, where the settings have them.
  pub runners: Option<RunnerPlacement>,
}

/// What one run's choosing holds from one choice to the next.
pub(super) struct Choosing {
  // Whether there was more than one place to choose between, so that each choice is said.
  several: bool,
  // The machines already said to be passed.
  told: BTreeSet<usize>,
  // The places holding the run's build that were chosen and did not take it.
  pub(super) refused: Vec<Ordered>,
}

impl Choosing {
  pub(super) fn among(order: &[Ordered]) -> Self {
    Self {
      several: PlacementSettings::machines_of(order).len() > 1,
      told: BTreeSet::new(),
      refused: Vec::new(),
    }
  }
}

// Whether the machine that gave this answer holds the run's build.
pub(super) fn holds_build(answer: Option<&Answered>) -> bool {
  matches!(answer, Some(Answered::Free(fill) | Answered::Full(fill)) if worth_going(fill).is_some())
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

// Whether no answer still to come changes the place holding the build: every one is in, or an empty holder
// stands before every machine still to answer.
fn holder_settled(order: &[Ordered], here: Option<Standing>, answers: &Answers) -> bool {
  let heard = |ordered: &Ordered| match ordered {
    Ordered::Placed(at) => answers.contains_key(at),
    Ordered::Here | Ordered::Runners => true,
  };

  order.iter().all(heard)
    || holder(&standings(order, here, answers)).is_some_and(|(standing, _)| {
      standing.fill.is_some_and(|fill| fill.taken == 0)
        && order.iter().take_while(|ordered| **ordered != standing.place).all(heard)
    })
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
    let even = settings.even();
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
      even,
      runners,
    })
  }

  /// The machine of `order` whose lane stands least full, each read as its share of its own seats and the first
  /// of the order taken where two stand alike, every placed one asked at once. A placed machine that is loaded is
  /// passed over, as one that had not answered when the choice was made, and one not reached where another placed
  /// machine answers its fill; with none that does it reads as a full lane, so it is still tried. This machine, loaded, is passed over only for a placed machine with a seat free, since a run waiting
  /// in another machine's line starts no sooner than one waiting here. None where every machine is passed over,
  /// and then the run runs here (docs/boundary.md, 「Placement」).
  pub fn least_full(&self, order: &[Ordered], env: &Env, lane: Lane) -> Option<Ordered> {
    self.weighed(order, env, lane, None, &[]).0.map(|choice| choice.place)
  }

  // This machine as it stands for a run that wants the `wanted` build.
  fn standing_here(&self, env: &Env, lane: Lane, wanted: Option<&Wanted<'_>>) -> Standing {
    let mut fill = lane_taken(env, lane);

    fill.built_seconds = wanted
      .and_then(|wanted| built::seconds(&checkout_target_dir(&wanted.checkout), wanted.build, now_ms()));

    Standing {
      place: Ordered::Here,
      fill: Some(fill),
      loaded: machine_loaded(env).is_some(),
    }
  }

  // The choice `least_full` makes, a free holder of the `wanted` build going before it, with what the placed
  // machines answered.
  pub(super) fn weighed(
    &self,
    order: &[Ordered],
    env: &Env,
    lane: Lane,
    wanted: Option<&Wanted<'_>>,
    refused: &[Ordered],
  ) -> (Option<Choice>, Answers) {
    let standing = order.contains(&Ordered::Here).then(|| self.standing_here(env, lane, wanted));
    let here = standing.and_then(|standing| standing.fill.map(|fill| (fill, standing.loaded)));
    let hurried = wanted.is_some() && here.is_some_and(|(fill, loaded)| fill.free() && !loaded);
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
    let answers = survey(&self.asked(order), lane, wanted, hurried, |answers| match wanted {
      Some(_) => holder_settled(order, standing, answers),
      None => unbeaten(answers),
    });
    let places = standings(order, standing, &answers);
    let choice = |place, why| Choice {
      place,
      why,
      missed: missed(&places, place, refused),
    };

    if let Some((holder, seconds)) = holder(&places) {
      let chosen = choice(holder.place, Reason::Built(seconds));

      return (Some(chosen), answers);
    }

    let none_filled = answers.values().all(|answer| fill_of(answer).is_none());
    let weight = |answer: &Answered| match answer {
      Answered::Unreached(_) if none_filled => Some(Fill {
        taken: 1,
        seats: 1,
        memory: None,
        built_seconds: None,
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

    let least = read
      .into_iter()
      .filter(|(_, ordered)| !(here_passed && *ordered == Ordered::Here))
      .reduce(|least, next| if next.0.less_than(&least.0) { next } else { least })
      .map(|(_, ordered)| choice(ordered, Reason::LeastFull));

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

  // The work sent down `order` as `send` sends it to one machine, told whether that one takes it though every
  // seat is held, and whether another place that answers is left to go to; the code it ended with there, or none
  // where it stays here. A machine that does not take it is left out, with those found loaded or not reached, and
  // the choice made again.
  fn walked(
    &self,
    order: &[Ordered],
    ask: &PlaceAsk<'_>,
    send: impl Fn(&MachinePlacement, bool, bool) -> Option<u8>,
  ) -> Option<u8> {
    let here_too = order.contains(&Ordered::Here);
    let wanted = Wanted::of(ask);
    let mut left = PlacementSettings::machines_of(order);
    let mut choosing = Choosing::among(order);

    loop {
      let (choice, answers) = if self.even {
        match self.weighed(&left, ask.env, ask.lane, wanted.as_ref(), &choosing.refused) {
          (Some(choice), answers) => (choice, answers),
          (None, _) => return None,
        }
      } else {
        // Nothing past this machine is gone to while it takes the run, unless a place past it may hold the
        // run's build.
        let reach = match left.iter().position(|ordered| *ordered == Ordered::Here) {
          Some(here) if wanted.is_none() && lane_closed(ask.env, ask.lane).is_none() => &left[..=here],
          _ => &left[..],
        };

        if wanted.is_none() && self.asked(reach).len() <= 1 {
          return self.in_turn(reach, ask, &choosing, here_too, &send);
        }

        self.chosen(reach, ask, wanted.as_ref(), &mut choosing)?
      };

      self.say(&choosing, &choice);

      let Ordered::Placed(at) = choice.place else { return None };
      // A holder was free as it was asked: one filled since passes the run on.
      let last = match choice.why {
        Reason::Built(_) => false,
        Reason::Waits => true,
        Reason::LeastFull | Reason::Order => self.even,
      };

      left.retain(|ordered| match ordered {
        Ordered::Here => true,
        Ordered::Runners => false,
        Ordered::Placed(other) => {
          *other != at && !matches!(answers.get(other), Some(Answered::Loaded(_) | Answered::Unreached(_)))
        }
      });

      let another = here_too
        || self
          .asked(&left)
          .iter()
          .any(|(other, _)| matches!(answers.get(other), Some(Answered::Free(_) | Answered::Full(_))));

      // With no other place that answers, it waits in this one's line though its seat went since it was asked.
      if let Some(code) = send(&self.machines[at], last || !another, another) {
        return Some(code);
      }

      if holds_build(answers.get(&at)) {
        choosing.refused.push(choice.place);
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
    let machine = name(choice.place);
    let (line, seconds) = match choice.why {
      Reason::Built(seconds) => (&words.chosen_built, seconds),
      Reason::LeastFull => (&words.chosen_least, 0),
      Reason::Order => (&words.chosen_order, 0),
      Reason::Waits => (&words.chosen_waits, 0),
    };
    let mut said = fill_marks(line, &[("machine", machine), ("seconds", &seconds.to_string())]);

    for (place, missed) in &choice.missed {
      let why = match missed {
        Missed::Full => &words.missed_full,
        Missed::Loaded => &words.missed_loaded,
        Missed::Refused => &words.missed_refused,
      };

      said.push_str(&fill_marks(&words.missed_holder, &[("machine", name(*place)), ("why", why)]));
    }

    eprintln!("{said}");
  }

  // Each place of `order` tried in turn, none asked before it is gone to: with one placed machine there is
  // nothing to choose between.
  fn in_turn(
    &self,
    order: &[Ordered],
    ask: &PlaceAsk<'_>,
    choosing: &Choosing,
    here_too: bool,
    send: &impl Fn(&MachinePlacement, bool, bool) -> Option<u8>,
  ) -> Option<u8> {
    for (at, ordered) in order.iter().enumerate() {
      let stands_last = at + 1 == order.len();

      let by_order = |why| Choice {
        place: *ordered,
        why,
        missed: Vec::new(),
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

          if let Some(code) = send(&self.machines[*machine], stands_last, here_too || !stands_last) {
            return Some(code);
          }
        }
      }
    }

    None
  }

  // The place of `order` a run goes to, asked of its placed machines at once: a free holder of the `wanted`
  // build, else the first that takes it now, else the last that is not loaded, in whose line it waits; none where
  // there is none. Each machine passed over is said once, however often the choice is made.
  pub(super) fn chosen(
    &self,
    order: &[Ordered],
    ask: &PlaceAsk<'_>,
    wanted: Option<&Wanted<'_>>,
    choosing: &mut Choosing,
  ) -> Option<(Choice, Answers)> {
    let closed = lane_closed(ask.env, ask.lane);
    let here_free = closed.is_none();
    let here_waits = lane_takes(closed, true);
    let here = order.contains(&Ordered::Here).then(|| self.standing_here(ask.env, ask.lane, wanted));
    let hurried = wanted.is_some() && here.is_some() && here_free;
    let first_free = |answers: &Answers| {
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
    };
    let answers = survey(&self.asked(order), ask.lane, wanted, hurried, |answers| match wanted {
      Some(_) => holder_settled(order, here, answers),
      None => first_free(answers),
    });
    let places = standings(order, here, &answers);
    let choice = |place, why| Choice {
      place,
      why,
      missed: missed(&places, place, &choosing.refused),
    };

    if let Some((holder, seconds)) = holder(&places) {
      let chosen = choice(holder.place, Reason::Built(seconds));

      return Some((chosen, answers));
    }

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
    let chosen = goes.map(|goes| choice(order[goes], why));
    // Those before a free one were passed for it; with none free, every other one is.
    let passed = order.iter().enumerate().filter(|(place, _)| match free {
      Some(free) => *place < free,
      None => Some(*place) != goes,
    });

    for (_, ordered) in passed {
      // A hurried choice does not wait to hear every machine, so one not heard is not said to be unreached.
      if let Ordered::Placed(at) = ordered
        && (!hurried || answers.contains_key(at))
        && choosing.told.insert(*at)
      {
        self.machines[*at].passed(ask, answers.get(at));
      }
    }

    chosen.map(|chosen| (chosen, answers))
  }
}

impl PlacedMachines {
  // A run of a program this machine lacks never stands in its line: it goes to a placed machine that has every
  // one, and to `here`, which says what is missing, where none takes it.
  pub(super) fn sent_off(&self, ask: &PlaceAsk<'_>, here: &mut dyn FnMut(&Race)) -> Option<EndedThere> {
    let code = (!kept_outside_copy(ask)).then(|| self.providing(ask)).flatten();

    if code.is_none() {
      here(&Race::default());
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
        let send = |machine: &MachinePlacement, last, another| machine.placed_timed(ask, last, another);

        if let Some(code) = self.walked(&left, ask, send) {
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
  fn placed_timed(&self, ask: &PlaceAsk<'_>, last: bool, another: bool) -> Option<u8> {
    let started = Instant::now();
    let laying = if another { Laying::Aside } else { Laying::Over };

    self
      .placed(ask, last, laying)
      .inspect(|_| record_sent(ask, self.settings.label(), 0.0, started.elapsed().as_secs_f64()))
  }
}

fn hook(data_root: &Path) -> Hook {
  machine_hook(data_root, &process_env())
}

impl Placement for PlacedMachines {
  fn moves(&self) -> bool {
    PlacementSettings::names_both(&self.order)
  }

  fn rewrites_paths(&self) -> bool {
    true
  }

  fn sends_to_runners(&self) -> bool {
    self.runners.is_some() && self.order.contains(&Ordered::Runners)
  }

  fn say_stays(&self, line: &str) {
    if self.order.iter().any(|at| matches!(at, Ordered::Placed(_))) {
      eprintln!("{line}");
    }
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
    if kept_outside_copy(ask) || takes_short_run(ask) {
      return None;
    }

    self.walked(&self.order, ask, |machine, last, another| machine.placed_timed(ask, last, another))
  }

  /// The set walks `combined_order` as a run walks `order`: by default the placed machines alone, so the set
  /// waits in the last one's line, which only a machine loaded past its share turns away.
  fn place_set(&self, ask: &SetAsk<'_>) -> Option<u8> {
    // Checked here, where each heavy step waits on both on its own.
    if self.moves_set() {
      return None;
    }

    self.walked(&self.combined_order, &ask.run, |machine, last, _| machine.placed_set(ask, last))
  }
}
