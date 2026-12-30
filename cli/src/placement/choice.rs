//! The place a run goes to for the build it holds, and why a choice between places fell as it did
//! (docs/boundary.md, 「Placement」).

use bmo_testbed_core::placement::Fill;
use bmo_testbed_core::policy::lanes::LANES;

use super::Ordered;

/// A place of the order as it stood when the choice was made.
#[derive(Clone, Copy, Debug)]
pub struct Standing {
  pub place: Ordered,
  /// How full its lane stands; none where it did not say.
  pub fill: Option<Fill>,
  pub loaded: bool,
}

/// The seconds the run's build from nothing takes on a lane so filled, where it holds one worth going to it for.
pub fn worth_going(fill: &Fill) -> Option<u64> {
  fill.built_seconds.filter(|seconds| *seconds >= LANES.built.worth_seconds)
}

impl Standing {
  fn held(&self) -> Option<u64> {
    self.fill.as_ref().and_then(worth_going)
  }
}

/// Reason a place was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
  /// It holds the run's build, which takes these seconds from nothing.
  Built(u64),
  LeastFull,
  Order,
  /// No place takes the run now, so it waits in this one's line.
  Waits,
}

/// Reason a place holding the run's build was not chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missed {
  Full,
  Loaded,
  /// It was chosen before and did not take the run.
  Refused,
}

/// The place a run goes to, why, and the places holding its build that it passed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
  pub place: Ordered,
  pub why: Reason,
  pub missed: Vec<(Ordered, Missed)>,
}

impl Choice {
  /// The choice of a run that stands in this machine's line and looks on where no place takes it now: a placed
  /// machine whose line it would have waited in for the build it `holds` is then one it passes, being full.
  pub fn waiting_here(mut self, holds: bool) -> Self {
    if self.why != Reason::Waits {
      return self;
    }

    if holds && self.place != Ordered::Here {
      self.missed.push((self.place, Missed::Full));
    }

    Self {
      place: Ordered::Here,
      ..self
    }
  }
}

/// Of the places in their order, the least full one that holds the run's build, is not loaded and has a seat
/// free, the earlier where two stand alike, with the seconds the build takes from nothing; none where no place
/// does, and the run is then placed as one with no build to go to.
pub fn holder(places: &[Standing]) -> Option<(Standing, u64)> {
  places
    .iter()
    .filter(|standing| !standing.loaded)
    .filter_map(|standing| {
      let fill = standing.fill.filter(Fill::free)?;

      Some((fill, *standing, standing.held()?))
    })
    .reduce(|least, next| if next.0.less_than(&least.0) { next } else { least })
    .map(|(_, standing, seconds)| (standing, seconds))
}

/// The places holding the run's build that a run going to `chosen` passes: those that `refused` it before, and
/// those of `places` loaded or with no seat free.
pub fn missed(places: &[Standing], chosen: Ordered, refused: &[Ordered]) -> Vec<(Ordered, Missed)> {
  let passed = places.iter().filter(|standing| standing.place != chosen && standing.held().is_some());

  refused
    .iter()
    .map(|place| (*place, Missed::Refused))
    .chain(passed.filter_map(|standing| {
      if standing.loaded {
        Some((standing.place, Missed::Loaded))
      } else {
        standing.fill.filter(|fill| !fill.free()).map(|_| (standing.place, Missed::Full))
      }
    }))
    .collect()
}
