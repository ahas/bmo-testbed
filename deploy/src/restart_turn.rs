//! The machine's restart turn (docs/deploy.md, 「The restart turn」): one deployment at a time holds it from its
//! steps before the flip to the end of its steps after the health, so no deployment restarts a service while
//! another one calls it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::queue::{HeldLock, LockWait, Rank, now_ms, take_lock};

use crate::hold::{HoldTeller, HoldWatch};
use crate::line::{DeployTicket, standing};

/// The restart turn's lock under the testbed data root's `locks/`.
pub const RESTART_TURN_LOCK: &str = "deploy-restart.lock";

/// The restart turn: its lock, how long a deployment waits before it goes on without it, how often it says whom
/// it waits behind, and how often it looks.
#[derive(Debug, Clone)]
pub struct RestartTurn {
  pub lock: PathBuf,
  pub bound: Duration,
  pub say_every: Duration,
  /// How often a waiting deployment looks; none is the lanes' pace. A test sets it short.
  pub poll: Option<Duration>,
}

impl RestartTurn {
  /// The machine's restart turn under a testbed data root, at the policy's bound and the line's pace.
  pub fn under(data_root: &Path) -> Self {
    let numbers = &DEPLOY.numbers;

    Self {
      lock: data_root.join("locks").join(RESTART_TURN_LOCK),
      bound: Duration::from_secs(numbers.restart_bound_minutes.saturating_mul(60)),
      say_every: Duration::from_secs(numbers.line_say_seconds),
      poll: None,
    }
  }

  /// The turn, stood for under the ticket given, an urgent one ahead of every other waiting and a follow-up's
  /// behind every other: held until it is dropped, or none where the bound passed first, said on a line naming the holder.
  pub fn take(&self, ticket: &DeployTicket, urgent: bool, say: &dyn Fn(&str)) -> Option<HeldLock> {
    let said = &DEPLOY.run;
    let began = now_ms();
    let bound_at = began.saturating_add(millis(self.bound));

    if let Some(dir) = self.lock.parent() {
      let _ = std::fs::create_dir_all(dir);
    }

    let mut wait_on = |ahead: Option<&str>| -> Option<i64> {
      let now = now_ms();
      let holding = standing(&self.lock)
        .holder()
        .map(DeployTicket::named)
        .or_else(|| ahead.map(|ahead| DeployTicket::read(ahead).named()))
        .unwrap_or_else(|| said.line_nobody.clone());

      if now >= bound_at {
        let minutes = (self.bound.as_secs() / 60).to_string();

        say(&fill_marks(&said.restart_bound, &[("minutes", &minutes), ("holder", &holding)]));

        return None;
      }

      say(&fill_marks(
        &said.restart_waiting,
        &[("seconds", &((now - began) / 1000).to_string()), ("holder", &holding)],
      ));

      Some(now.saturating_add(millis(self.say_every)).min(bound_at))
    };
    let held = take_lock(
      &self.lock,
      0.0,
      LockWait {
        holder: ticket.written(),
        wait_on: Some(&mut wait_on),
        rank: if urgent { Rank::Front } else { Rank::Ordinary },
        stood: ticket.stands_as_of(),
        poll: self.poll,
        ..LockWait::default()
      },
    )?;

    held.mark_seated();

    let waited = (now_ms() - began) / 1000;

    if waited > 0 {
      say(&fill_marks(&said.restart_taken, &[("seconds", &waited.to_string())]));
    }

    Some(held)
  }
}

/// One deployment's hold on the restart turn, given up as it is dropped.
pub struct Restarting<'a> {
  // None where the deployment takes no turn, or stands for one no more.
  wanted: Option<&'a RestartTurn>,
  held: Option<HeldLock>,
}

impl<'a> Restarting<'a> {
  pub fn new(wanted: Option<&'a RestartTurn>) -> Self {
    Self { wanted, held: None }
  }

  /// Waits until no hold keeps the deployment and takes the restart turn, holding the turn over no wait on a
  /// hold. A turn whose bound passed is stood for no more.
  pub async fn wait(
    &mut self,
    holds: &mut HoldWatch<'_>,
    teller: &dyn HoldTeller,
    ticket: &dyn Fn() -> DeployTicket,
  ) {
    loop {
      if self.held.is_none() {
        holds.wait(teller).await;

        let Some(wanted) = self.wanted else { return };

        self.held = wanted.take(&ticket(), holds.urgent(), &|line| teller.say(line));

        if self.held.is_none() {
          self.wanted = None;
          continue;
        }
      }

      if holds.clear(teller).await {
        return;
      }

      self.held = None;
    }
  }
}

fn millis(duration: Duration) -> i64 {
  i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}
