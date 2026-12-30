//! The place a run is expected to end on first, over places as they stood when asked.

use bmo_testbed_cli::placement::{Choice, Reason, Standing, soonest};
use bmo_testbed_core::placement::Fill;

use super::*;

fn place(at: usize, taken: usize, holds: bool) -> Standing {
  Standing {
    place: Ordered::Placed(at),
    fill: Some(Fill {
      taken,
      seats: 3,
      memory: None,
      holds,
    }),
    loaded: false,
  }
}

// Each place's seconds by its number, a build taking a hundred more where it is not held.
fn chosen(places: &[Standing], seconds: &[f64]) -> Option<Ordered> {
  soonest(places, |at, holds| match at {
    Ordered::Placed(at) => seconds[at] + if holds { 0.0 } else { 100.0 },
    Ordered::Here | Ordered::Runners => unreachable!("no such place stands here"),
  })
  .map(|choice| choice.place)
}

#[test]
fn a_full_loaded_or_silent_place_is_passed_by_for_the_next_soonest() {
  let loaded = Standing {
    loaded: true,
    ..place(1, 0, true)
  };
  let silent = Standing {
    fill: None,
    ..place(2, 0, true)
  };
  let places = [place(0, 3, true), loaded, silent, place(3, 2, false), place(4, 0, false)];

  assert_eq!(chosen(&places, &[1.0, 1.0, 1.0, 5.0, 9.0]), Some(Ordered::Placed(3)));
  assert_eq!(chosen(&places[..3], &[1.0, 1.0, 1.0]), None);
}

#[test]
fn places_expected_alike_go_to_the_least_full_and_the_earlier() {
  let places = [place(0, 2, false), place(1, 1, false), place(2, 1, false)];

  assert_eq!(chosen(&places, &[5.0, 5.0, 5.0]), Some(Ordered::Placed(1)));
}

#[test]
fn the_choice_names_what_is_expected_there_and_at_the_next_best() {
  let choice = soonest(&[place(0, 0, true), place(1, 0, true)], |at, _| match at {
    Ordered::Placed(0) => 9.0,
    _ => 4.0,
  });

  assert_eq!(
    choice,
    Some(Choice {
      place: Ordered::Placed(1),
      why: Reason::Soonest {
        seconds: 4.0,
        next: Some((Ordered::Placed(0), 9.0)),
      },
    })
  );
}

#[test]
fn a_waiting_run_with_nowhere_to_go_stands_here() {
  let waits = Choice {
    place: Ordered::Placed(1),
    why: Reason::Waits,
  };

  assert_eq!(waits.waiting_here().place, Ordered::Here);
}
