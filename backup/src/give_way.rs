//! When the drill stands still (docs/backup.md, 「The restore drill」): while a live talk or a full
//! computer asks it to, each within a time of its own, so that a drill always ends.

use std::path::Path;
use std::time::Duration;

use bmo_testbed_core::memory::CGROUP_ROOT;
use bmo_testbed_core::memory_gate::{some_avg10, subgroups, unheld_pressure};
use bmo_testbed_core::policy::lanes::LANES;

use crate::policy::BACKUP;

/// Why the drill stands still.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
  Talk,
  Full,
}

/// What one look found: whether the hold command says to wait, and the two pressures, none where unread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Readings {
  pub talk: bool,
  pub memory_pressure: Option<f64>,
  pub io_pressure: Option<f64>,
}

impl Readings {
  /// The readings of this machine for a drill in the group at `own`, beside what its hold command said.
  pub fn of_machine(own: &str, talk: bool) -> Self {
    Self {
      talk,
      memory_pressure: unheld_pressure(Path::new("/proc/pressure/memory"), Path::new(CGROUP_ROOT)),
      io_pressure: outside_io_pressure(Path::new(CGROUP_ROOT), own),
    }
  }

  fn full(&self) -> bool {
    self
      .memory_pressure
      .is_some_and(|percent| percent >= LANES.memory_gate.thrashing_percent as f64)
      || self.io_pressure.is_some_and(|percent| percent >= BACKUP.numbers.full_io_percent as f64)
  }
}

/// The largest disk pressure of the groups under `root` standing beside the drill's top slice and the groups
/// above it. That slice is the first below the service manager holding the group at `own`, or the first of
/// all where none does; what runs inside it, the drill and the builds, counts for nothing.
pub fn outside_io_pressure(root: &Path, own: &str) -> Option<f64> {
  let parts: Vec<&str> = own.split('/').filter(|part| !part.is_empty()).collect();
  let above = &parts[..parts.len().saturating_sub(1)];
  let top = above.iter().rposition(|part| part.ends_with(".service")).map_or(0, |at| at + 1);
  let mut group = root.to_path_buf();
  let mut most: Option<f64> = None;

  for part in parts.iter().take(top + 1) {
    let beside = subgroups(&group)
      .filter(|one| one.file_name().is_none_or(|name| name != *part))
      .filter_map(|one| some_avg10(&one.join("io.pressure")));

    most = beside.chain(most).reduce(f64::max);
    group.push(part);
  }

  most
}

#[derive(Clone, Copy, Debug)]
struct Held {
  reason: Reason,
  looked: Duration,
  quiet_since: Option<Duration>,
}

/// The judgement over one run's looks: what is left of each reason's time, and why the drill stands still.
#[derive(Debug)]
pub struct GiveWay {
  talk_left: Duration,
  full_left: Duration,
  held: Option<Held>,
}

impl GiveWay {
  /// A run that may stand still `talk` for talks and `full` for a full computer.
  pub fn new(talk: Duration, full: Duration) -> Self {
    Self {
      talk_left: talk,
      full_left: full,
      held: None,
    }
  }

  fn left(&mut self, reason: Reason) -> &mut Duration {
    match reason {
      Reason::Talk => &mut self.talk_left,
      Reason::Full => &mut self.full_left,
    }
  }

  /// Why the drill stands still from `now`, a time since any fixed moment; none where it runs. Once held, it
  /// goes on only after the policy's quiet, or at once where the reason's time is used up.
  pub fn look(&mut self, now: Duration, readings: &Readings) -> Option<Reason> {
    if let Some(held) = self.held {
      let left = self.left(held.reason);

      *left = left.saturating_sub(now.saturating_sub(held.looked));
    }

    let pressing = [(Reason::Talk, readings.talk), (Reason::Full, readings.full())]
      .into_iter()
      .find_map(|(reason, asks)| (asks && !self.left(reason).is_zero()).then_some(reason));
    let quiet = Duration::from_secs(BACKUP.numbers.give_way_quiet_seconds);

    self.held = match (pressing, self.held) {
      (Some(reason), _) => Some(Held {
        reason,
        looked: now,
        quiet_since: None,
      }),
      (None, Some(held)) if !self.left(held.reason).is_zero() => {
        let since = held.quiet_since.unwrap_or(now);

        (now.saturating_sub(since) < quiet).then_some(Held {
          looked: now,
          quiet_since: Some(since),
          ..held
        })
      }
      _ => None,
    };
    self.held.map(|held| held.reason)
  }
}
