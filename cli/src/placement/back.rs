//! A second run of a failed step goes back to the machine its first ran on, into the bench as that run left it
//! (docs/boundary.md, 「Placement」). Where that machine cannot take it, it goes by the order without it.

use std::sync::atomic::AtomicU64;
use std::time::Instant;

use bmo_testbed_core::placement::{EndedThere, PlaceAsk, PlacedRun, Placement as _};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{NOT_RUN_EXIT_CODE, Race, Side, StaysKind};
use bmo_testbed_suite::crates::missing_programs;

use super::mover::{Moved, Sending, checkout_of, record_sent};
use super::{Laying, MachinePlacement, Ordered, PlacedMachines, Raced, standing};

impl PlacedMachines {
  // The run asked to go back on `back`, a placed machine's name or the orders' word for this one.
  pub(super) fn back_on(
    &self,
    back: &str,
    ask: &PlaceAsk<'_>,
    here: &mut dyn FnMut(&Race),
  ) -> Option<EndedThere> {
    if back == LANES.placed.here {
      here(&self.kept_race(StaysKind::NoPlace));
      return None;
    }

    let named = self.order.iter().find_map(|ordered| match ordered {
      Ordered::Placed(at) if self.machines[*at].settings.label() == back => Some(*at),
      _ => None,
    });
    let Some(at) = named else { return self.by_order(ask, here) };

    match self.back_to(at, ask) {
      Some(ended) => Some(ended),
      None => {
        let others = self.without(at);

        // Where it was the order's one place, the run goes by the whole order again.
        if self.leaves_here_out() && others.order.is_empty() {
          self.by_order(ask, here)
        } else {
          others.by_order(ask, here)
        }
      }
    }
  }

  // The run as any other goes: waiting here and there at once where the order names both, else placed before it
  // stands.
  pub(super) fn by_order(&self, ask: &PlaceAsk<'_>, here: &mut dyn FnMut(&Race)) -> Option<EndedThere> {
    let leaves = self.leaves_here_out();

    if !leaves && !missing_programs(ask.programs).is_empty() {
      return self.sent_off(ask, here);
    }

    if self.moves() {
      return match self.moving(ask, here, None) {
        Moved::There(ended, _) => Some(ended),
        Moved::Here => None,
        Moved::Nowhere => Some(EndedThere::untimed(NOT_RUN_EXIT_CODE)),
      };
    }

    let ended = self.place(ask).map(EndedThere::untimed);

    if ended.is_none() {
      here(&Race::default());
    }

    ended
  }

  // The run sent to the machine at `at` alone, waiting in its line however full or loaded it stands: how it
  // ended there, none where the machine cannot take it, its bench is others' at another state, it never started
  // or its connection broke.
  fn back_to(&self, at: usize, ask: &PlaceAsk<'_>) -> Option<EndedThere> {
    let machine = &self.machines[at];

    if !machine.ready_for(ask) || !machine.disk_room() {
      return None;
    }

    let bench = |machine: &MachinePlacement, _: usize, _: &Race| {
      machine
        .bench_to_move_to(ask, Laying::AsLeft)
        .map(|bench| (bench, machine.far_words(ask)))
    };
    let never = Stop::default();
    let sending = Sending {
      made: &bench,
      setup: true,
      stop: &never,
      out: None,
      answered: None,
    };
    let race = Race::default();
    let started = Instant::now();
    let placed = PlacedRun::stand(ask, &checkout_of(&ask.cwd), machine.settings.label());
    // No line of this machine speaks for a run waiting there alone, and a silent step is ended as hung.
    let went = standing(machine.settings.label(), &AtomicU64::new(0), &|| race.side().is_none(), || {
      machine.sent(at, &sending, &race, &placed).unwrap_or(Raced::Stayed)
    });

    if went == Raced::Stayed || race.side() != Some(Side::There(at)) {
      return None;
    }

    let settled = race.settled_at()?;
    let waited_seconds = settled.duration_since(started).as_secs_f64();
    let ran_seconds = settled.elapsed().as_secs_f64();

    record_sent(ask, machine.settings.label(), waited_seconds, ran_seconds);

    match went {
      Raced::Ended(code) => Some(EndedThere {
        code,
        waited_seconds,
        ran_seconds,
      }),
      Raced::Stayed | Raced::Broken => None,
    }
  }

  // These machines with the one at `at` left out of the order.
  fn without(&self, at: usize) -> Self {
    let left =
      |order: &[Ordered]| order.iter().copied().filter(|ordered| *ordered != Ordered::Placed(at)).collect();

    Self {
      machines: self.machines.iter().map(|machine| machine.letting_go(machine.let_go.clone())).collect(),
      order: left(&self.order),
      combined_order: left(&self.combined_order),
      balance: self.balance,
      last_resort: self.last_resort,
      runners: self.runners.clone(),
    }
  }
}
