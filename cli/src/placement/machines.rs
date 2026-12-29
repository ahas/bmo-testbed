//! The placed machines together, the one member of the placement type that walks the settings' orders
//! (docs/boundary.md, 「Placement」). What one machine does is its `MachinePlacement`'s.

use std::path::Path;

use bmo_testbed_core::events::Hook;
use bmo_testbed_core::machine_hook::machine_hook;
use bmo_testbed_core::placement::{
  EndedThere, Fill, PlaceAsk, Placement, SetAsk, lane_closed, lane_taken, lane_takes, machine_loaded,
  takes_short_run,
};
use bmo_testbed_core::turn::{Env, Lane, Race, process_env};
use bmo_testbed_core::verb::home_of;

use super::bench::kept_outside_copy;
use super::connection::connect_pauses;
use super::{MachinePlacement, Ordered, PlacementSettings, running_deploy_tree};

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
      })
      .collect();

    Ok(Self {
      machines,
      order,
      combined_order,
      even,
    })
  }

  /// The machine of `order` whose lane stands least full, each read as its share of its own seats and the first
  /// of the order taken where two stand alike. A placed machine that is loaded, or does not answer, is passed
  /// over; this machine, loaded, only for a placed machine with a seat free, since a run waiting in another
  /// machine's line starts no sooner than one waiting here. None where every machine is passed over, and then
  /// the run runs here (docs/boundary.md, 「Placement」).
  pub fn least_full(&self, order: &[Ordered], env: &Env, lane: Lane) -> Option<Ordered> {
    let read: Vec<(Fill, Ordered)> = order
      .iter()
      .filter_map(|ordered| {
        let fill = match ordered {
          Ordered::Here => lane_taken(env, lane),
          Ordered::Placed(at) => self.machines[*at].far_fill(lane)?,
        };

        Some((fill, *ordered))
      })
      .collect();
    let free_there = read.iter().any(|(fill, ordered)| *ordered != Ordered::Here && fill.free());
    let here_passed = free_there && machine_loaded(env).is_some();

    read
      .into_iter()
      .filter(|(_, ordered)| !(here_passed && *ordered == Ordered::Here))
      .reduce(|least, next| if next.0.less_than(&least.0) { next } else { least })
      .map(|(_, ordered)| ordered)
  }

  // The work sent down `order` as `send` sends it to one machine, told whether that one stands last in it; the
  // code it ended with there, or none where it stays here.
  fn walked(
    &self,
    order: &[Ordered],
    env: &Env,
    lane: Lane,
    send: impl Fn(&MachinePlacement, bool) -> Option<u8>,
  ) -> Option<u8> {
    if self.even {
      return match self.least_full(order, env, lane) {
        Some(Ordered::Placed(at)) => send(&self.machines[at], true),
        Some(Ordered::Here) | None => None,
      };
    }

    for (at, ordered) in order.iter().enumerate() {
      let stands_last = at + 1 == order.len();

      match ordered {
        Ordered::Here => {
          if lane_takes(lane_closed(env, lane), stands_last) {
            return None;
          }
        }
        Ordered::Placed(machine) => {
          if let Some(code) = send(&self.machines[*machine], stands_last) {
            return Some(code);
          }
        }
      }
    }

    None
  }

  /// The placed machine a run waiting on both waits on; none where the order does not have it wait on both.
  pub(crate) fn first_waited(&self) -> Option<usize> {
    let first = self.order.iter().find_map(|ordered| match ordered {
      Ordered::Placed(at) => Some(*at),
      Ordered::Here => None,
    });

    first.filter(|_| self.moves())
  }

  // Whether a run waiting on both is sent to the machine at `at` before it stands here: where the way it
  // chooses a machine names that one.
  pub(crate) fn chooses_first(&self, at: usize, ask: &PlaceAsk<'_>) -> bool {
    let there = Ordered::Placed(at);

    if self.even {
      self.least_full(&self.order, ask.env, ask.lane) == Some(there)
    } else {
      self.order.first() == Some(&there) || !lane_takes(lane_closed(ask.env, ask.lane), false)
    }
  }
}

fn hook(data_root: &Path) -> Hook {
  machine_hook(data_root, &process_env())
}

impl Placement for PlacedMachines {
  fn moves(&self) -> bool {
    PlacementSettings::names_both(&self.order)
  }

  fn moves_set(&self) -> bool {
    PlacementSettings::names_both(&self.combined_order) && self.moves()
  }

  // A run waiting on both waits on the first placed machine of its order alone.
  fn place_moving(&self, ask: &PlaceAsk<'_>, here: &mut dyn FnMut(&Race)) -> Option<EndedThere> {
    if let Some(at) = self.first_waited() {
      return self.machines[at].moving(ask, here, None, &|| self.chooses_first(at, ask));
    }

    let ended = self.place(ask).map(EndedThere::untimed);

    if ended.is_none() {
      here(&Race::default());
    }

    ended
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

    let here_too = self.order.contains(&Ordered::Here);

    // A bench others run in at another state is not gone to while the run has another place to go.
    self.walked(&self.order, ask.env, ask.lane, |machine, last| {
      machine.placed(ask, last, here_too || !last)
    })
  }

  /// The set walks `combined_order` as a run walks `order`: by default the placed machines alone, so the set
  /// waits in the last one's line, which only a machine loaded past its share turns away.
  fn place_set(&self, ask: &SetAsk<'_>) -> Option<u8> {
    // Checked here, where each heavy step waits on both on its own.
    if self.moves_set() {
      return None;
    }

    self.walked(&self.combined_order, ask.run.env, ask.run.lane, |machine, last| {
      machine.placed_set(ask, last)
    })
  }
}
