//! The word that ends a set of runs early (docs/checks.md, 「The change check over several checkouts」).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::policy::lanes::LANES;

/// A signal its clones share: once any of them raises it, every watched command and every wait for a turn
/// that was handed one of them ends.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
  pub fn raise(&self) {
    self.0.store(true, Ordering::Relaxed);
  }

  pub fn raised(&self) -> bool {
    self.0.load(Ordering::Relaxed)
  }

  /// How often a wait looks whether it was raised.
  pub fn look_every() -> Duration {
    Duration::from_millis(LANES.numbers.stop_look_milliseconds)
  }
}
