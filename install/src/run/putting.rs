//! The repositories put live in rounds, by the install and the upgrade alike (docs/install.md, 「Putting the
//! repositories live」): one that fails is passed over and tried again once something else has moved, so what one
//! waits for of another needs no order written down.

use std::collections::BTreeMap;

use bmo_testbed_core::policy::install::INSTALL;

use super::{Install, Unit, artifact_of, mark};
use crate::line::{Line, Status};

/// What one deployment came to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Put {
  /// Nothing was deployed: it stands already, or deploys nothing here.
  Stood,
  /// It went live now, or in a dry run would.
  Went,
  Failed,
}

/// What one try of a repository came to.
pub(super) struct Tried {
  /// Nothing more is to be done with it.
  pub done: bool,
  /// Whether it went live in this try.
  pub went: bool,
  /// Whether this try finished after-steps that had something left to run.
  pub finished: bool,
  /// Its failed lines, said only where no later try mends them.
  pub failed: Vec<Line>,
}

#[derive(Default)]
struct Trying {
  done: bool,
  // What of it has been counted as a move: going live and finishing its after-steps, each once.
  went: bool,
  finished: bool,
  // How far the run had moved when it was last tried.
  tried: Option<usize>,
  failed: Vec<Line>,
}

// What has moved in a run, and what each owing repository last said.
#[derive(Default)]
struct Moved {
  progress: usize,
  owed: BTreeMap<String, (usize, String)>,
}

impl Install<'_> {
  // A try whose failed lines are kept back and handed to the caller.
  pub(super) fn keeping_back<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> (T, Vec<Line>) {
    self.kept_back = Some(Vec::new());

    let came = run(self);

    (came, self.kept_back.take().unwrap_or_default())
  }

  // `count` repositories tried in their order, round after round, each again only once another went live or an
  // owed step was done since its last try; true where every one is done and no step is owed. What is left is said
  // once, with its last reason. A dry run makes one pass.
  pub(super) fn put_in_rounds(
    &mut self,
    count: usize,
    owing: &[&Unit],
    rerun: &str,
    attempt: &mut dyn FnMut(&mut Self, usize) -> Tried,
  ) -> bool {
    if self.ask.dry_run {
      let mut done = true;

      for at in 0..count {
        let tried = attempt(self, at);

        done &= tried.done;

        for line in tried.failed {
          self.tell(line);
        }
      }

      return done;
    }

    let mut moved = Moved::default();
    let mut every: Vec<Trying> = (0..count).map(|_| Trying::default()).collect();

    self.pay_owed(owing, &mut moved);

    loop {
      let mut any = false;

      for (at, one) in every.iter_mut().enumerate() {
        if one.done || one.tried == Some(moved.progress) {
          continue;
        }

        any = true;

        let tried = attempt(self, at);
        let moves = usize::from(tried.went && !one.went) + usize::from(tried.finished && !one.finished);

        one.done = tried.done;
        one.failed = tried.failed;
        one.went |= tried.went;
        one.finished |= tried.finished;
        moved.progress += moves;
        one.tried = Some(moved.progress);

        if moves > 0 {
          self.pay_owed(owing, &mut moved);
        }
      }

      if !any {
        break;
      }
    }

    let mut whole = every.iter().all(|one| one.done);

    for line in every.into_iter().flat_map(|one| one.failed) {
      self.tell(line);
    }

    for unit in owing {
      let steps = self.steps_owed(unit);

      if steps.is_empty() {
        continue;
      }

      let why = moved.owed.remove(&unit.name).map_or_else(String::new, |(_, why)| why);

      self.line(
        format!("owed:{}", unit.name),
        Status::Failed,
        mark(
          &INSTALL.detail.owed_left,
          &[("name", &unit.name), ("steps", &steps.join(", ")), ("said", &why)],
        ),
        rerun,
      );
      whole = false;
    }

    whole
  }

  // The steps a proven live release still owes; none for a repository the install holds.
  fn steps_owed(&self, unit: &Unit) -> Vec<String> {
    if self.held.contains(&unit.name) {
      return Vec::new();
    }

    unit
      .owed(&self.ask)
      .filter(|owed| owed.healthy)
      .map_or_else(Vec::new, |owed| owed.steps)
  }

  // Every repository's owed steps run again, and once more while that does one.
  fn pay_owed(&mut self, owing: &[&Unit], moved: &mut Moved) {
    let mut any = true;

    while any {
      any = false;

      for unit in owing {
        let before = self.steps_owed(unit);
        let tried = moved.owed.get(&unit.name).map(|(at, _)| *at);

        if before.is_empty() || tried == Some(moved.progress) {
          continue;
        }

        let Some((archive, _)) = artifact_of(&unit.checkout) else { continue };
        let ran = self.machine.deploy_owed(&archive);
        let after = self.steps_owed(unit);
        let paid: Vec<&str> =
          before.iter().filter(|step| !after.contains(step)).map(String::as_str).collect();

        if !paid.is_empty() {
          let detail = [("name", unit.name.as_str()), ("steps", &paid.join(", "))];

          self.line(
            format!("owed:{}", unit.name),
            Status::Ok,
            mark(&INSTALL.detail.owed_paid, &detail),
            "",
          );
          moved.progress += 1;
          any = true;
        }

        let why = if ran.ok() { String::new() } else { self.said_of(unit, "deploy --owed", &ran) };

        moved.owed.insert(unit.name.clone(), (moved.progress, why));
      }
    }
  }
}
