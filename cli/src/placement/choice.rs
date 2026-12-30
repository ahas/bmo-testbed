//! Where a run goes by how soon it is expected to end, and why a choice between places fell as it did
//! (docs/boundary.md, 「Placement」).

use bmo_testbed_core::placement::Fill;

use super::Ordered;

/// A place of the order as it stood when the choice was made.
#[derive(Clone, Copy, Debug)]
pub struct Standing {
  pub place: Ordered,
  /// How full its lane stands; none where it did not say.
  pub fill: Option<Fill>,
  pub loaded: bool,
}

/// Reason a place was chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reason {
  /// The run is expected to end there first, after these seconds; `next` the next best place and its own.
  Soonest {
    seconds: f64,
    next: Option<(Ordered, f64)>,
  },
  LeastFull,
  Order,
  /// No place takes the run now, so it waits in this one's line.
  Waits,
}

/// The place a run goes to and why.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice {
  pub place: Ordered,
  pub why: Reason,
}

impl Choice {
  /// The choice of a run that stands in this machine's line and looks on where no place takes it now.
  pub fn waiting_here(self) -> Self {
    if self.why != Reason::Waits {
      return self;
    }

    Self {
      place: Ordered::Here,
      ..self
    }
  }
}

/// Of the places in their order with a seat free and not loaded, the one the run is expected to end on first, as
/// `expected` tells of a place and whether it holds the run's build; among equals the least full, the earlier
/// where two stand alike. None where no place has a seat free.
pub fn soonest(places: &[Standing], expected: impl Fn(Ordered, bool) -> f64) -> Option<Choice> {
  let mut free: Vec<(f64, Fill, Ordered)> = places
    .iter()
    .filter(|standing| !standing.loaded)
    .filter_map(|standing| {
      let fill = standing.fill.filter(Fill::free)?;

      Some((expected(standing.place, fill.holds), fill, standing.place))
    })
    .collect();

  free.sort_by(|(one, one_fill, _), (other, other_fill, _)| {
    one
      .total_cmp(other)
      .then_with(|| (one_fill.taken * other_fill.seats).cmp(&(other_fill.taken * one_fill.seats)))
  });

  let (seconds, _, place) = *free.first()?;

  Some(Choice {
    place,
    why: Reason::Soonest {
      seconds,
      next: free.get(1).map(|(seconds, _, place)| (*place, *seconds)),
    },
  })
}
