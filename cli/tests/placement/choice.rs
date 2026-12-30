//! The place a run goes to for the build it holds, over places as they stood when asked.

use bmo_testbed_cli::placement::{Choice, Missed, Reason, Standing, holder, missed};
use bmo_testbed_core::placement::Fill;
use bmo_testbed_core::policy::lanes::LANES;

use super::*;

fn place(at: usize, taken: usize, built_seconds: Option<u64>) -> Standing {
  Standing {
    place: Ordered::Placed(at),
    fill: Some(Fill {
      taken,
      seats: 3,
      memory: None,
      built_seconds,
    }),
    loaded: false,
  }
}

fn chosen(places: &[Standing]) -> Option<Ordered> {
  holder(places).map(|(standing, _)| standing.place)
}

#[test]
fn a_holder_with_a_seat_free_goes_before_emptier_places_among_one_two_or_five() {
  let holds = Some(600);

  assert_eq!(holder(&[place(0, 2, holds)]).map(|(_, seconds)| seconds), Some(600));
  assert_eq!(chosen(&[place(0, 0, None), place(1, 2, holds)]), Some(Ordered::Placed(1)));

  let five = [
    place(0, 0, None),
    place(1, 2, holds),
    place(2, 1, holds),
    place(3, 1, holds),
    place(4, 0, None),
  ];

  assert_eq!(
    chosen(&five),
    Some(Ordered::Placed(2)),
    "the least full holder, the earlier of two alike"
  );
}

#[test]
fn a_holder_that_is_full_loaded_silent_or_quick_to_build_is_not_gone_to() {
  let holds = Some(600);
  let loaded = Standing {
    loaded: true,
    ..place(1, 0, holds)
  };
  let silent = Standing {
    fill: None,
    ..place(2, 0, None)
  };
  let quick = place(3, 0, Some(LANES.built.worth_seconds - 1));

  assert_eq!(chosen(&[place(0, 3, holds), loaded, silent, quick]), None);
  assert_eq!(chosen(&[place(0, 0, None), place(1, 1, None)]), None);
}

#[test]
fn the_holders_a_run_passes_are_named_with_why() {
  let loaded = Standing {
    loaded: true,
    ..place(1, 0, Some(600))
  };
  let places = [place(0, 3, Some(600)), loaded, place(2, 0, None)];

  assert_eq!(
    missed(&places, Ordered::Placed(2), &[Ordered::Placed(3)]),
    [
      (Ordered::Placed(3), Missed::Refused),
      (Ordered::Placed(0), Missed::Full),
      (Ordered::Placed(1), Missed::Loaded),
    ]
  );
}

#[test]
fn a_run_that_waits_here_passes_the_full_holder_it_would_have_waited_for() {
  let waits = |place| Choice {
    place,
    why: Reason::Waits,
    missed: Vec::new(),
  };
  let stands = waits(Ordered::Placed(1)).waiting_here(true);

  assert_eq!((stands.place, stands.missed), (Ordered::Here, vec![(Ordered::Placed(1), Missed::Full)]));
  assert_eq!(waits(Ordered::Here).waiting_here(false), waits(Ordered::Here));
}
