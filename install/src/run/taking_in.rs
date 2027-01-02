//! The repositories an upgrade takes in that never went live (docs/install.md, 「Upgrading: `upgrade`」): those with
//! every required program and value, prepared as an install prepares them and given their after-steps. Which of
//! them has not passed its after-steps is kept, so a run that stopped is taken up again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;

use super::upgrade::Moving;
use super::{Deferred, Install, Unit, write_whole};
use crate::declaration::{InstallDeclaration, Read};
use crate::presets::PresetsFile;
use crate::template::{Source, Values, resolve};

/// The repositories taken in whose after-steps have not passed, under the data root.
const AFTER_OWED: &str = "install/after-owed.json";

/// What the preparation made, by which each taken repository is finished.
pub(super) struct Intake {
  /// The taken ones first, then the live ones whose files they may add to, then every other declared one.
  units: Vec<Unit>,
  /// How many of `units` are taken or live, whose files are written.
  written: usize,
  values: Values,
  owners: BTreeMap<PathBuf, usize>,
  deferred: Vec<Deferred>,
  taken: BTreeSet<String>,
}

impl Install<'_> {
  fn after_owed(&self) -> BTreeSet<String> {
    std::fs::read_to_string(self.ask.data_root.join(AFTER_OWED))
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default()
  }

  fn keep_after_owed(&mut self, names: &BTreeSet<String>) {
    let path = self.ask.data_root.join(AFTER_OWED);
    let text = serde_json::to_string(names).unwrap_or_default();

    if let Err(why) = write_whole(&path, &text, 0o600) {
      self.line("after-owed", crate::line::Status::Failed, why, "");
    }
  }

  // Whether the machine has all a repository never live asks for, found without a line of its own.
  fn ready(&self, index: &Path, unit: &Unit) -> bool {
    let env = self.environment(Some(index), unit, &[]);
    let from_source = self.ask.artifacts.is_none();
    let programs = unit
      .declaration
      .needs
      .iter()
      .filter(|need| !need.optional && (from_source || !need.build));
    let held = self.machine.cpu_features();
    let cpu = unit.declaration.cpu.iter().filter(|need| from_source || !need.build);

    programs.into_iter().all(|need| match (&need.program, &need.check) {
      (Some(program), _) => self.machine.has_program(program, &env),
      (None, Some(check)) => self.machine.shell(check, &unit.checkout, &env).ok(),
      (None, None) => true,
    }) && (held.is_empty() || cpu.into_iter().all(|need| held.contains(&need.feature)))
      && unit.declaration.input.iter().all(|input| {
        let path = resolve(&input.file, &self.ask.data_root, &self.ask.home);

        match crate::template::read_value(&path) {
          Some(value) => !input.refuses(&value),
          None => input.default.is_some() || input.optional,
        }
      })
  }

  // Whether an after-step with a `done` of its own fails it, as one an install stopped at does.
  fn after_unfinished(&self, index: &Path, unit: &Unit) -> bool {
    !self.ask.dry_run
      && unit.declaration.after.iter().any(|after| {
        let Some(done) = &after.done else { return false };
        let inputs: Vec<(String, PathBuf)> = after
          .inputs
          .iter()
          .map(|name| {
            let file = unit.declaration.input.iter().find(|input| input.name == *name);
            let path = file.map(|input| resolve(&input.file, &self.ask.data_root, &self.ask.home));

            (name.clone(), path.unwrap_or_default())
          })
          .collect();

        !self
          .machine
          .shell(done, &unit.checkout, &self.environment(Some(index), unit, &inputs))
          .ok()
      })
  }

  // The repositories never live that are ready, and the live ones whose after-steps have not passed.
  pub(super) fn ready_to_take_in(
    &mut self,
    index: &Path,
    presets: &PresetsFile,
    names: &[String],
  ) -> BTreeSet<String> {
    let owed = self.after_owed();

    names
      .iter()
      .filter(|name| {
        let checkout = Self::checkout_of(index, presets, name);
        let mut unit = Unit {
          name: (*name).clone(),
          testbed: Repository::read(&checkout).ok().map(|repository| repository.declaration),
          checkout,
          declaration: InstallDeclaration::default(),
        };

        if unit.deploy_tree(&self.ask).is_none() || self.held.contains(*name) {
          return false;
        }

        let live = unit.deployed(&self.ask);

        if live && owed.contains(*name) {
          return true;
        }

        let Read::Declared(declaration) = InstallDeclaration::read(&unit.checkout) else {
          return false;
        };

        unit.declaration = *declaration;
        (!live || self.after_unfinished(index, &unit)) && self.ready(index, &unit)
      })
      .cloned()
      .collect()
  }

  // The install's stages up to the first release, for the repositories taken in; none where there is none to
  // take, in a dry run, or where a stage failed, which its lines say.
  pub(super) fn prepare_intake(&mut self, moving: &Moving<'_>, taken: &BTreeSet<String>) -> Option<Intake> {
    if taken.is_empty() || self.ask.dry_run {
      return None;
    }

    let failures = self.failures;
    let standing: BTreeSet<String> = moving.resolved.units.iter().cloned().collect();
    let (new, old): (Vec<String>, Vec<String>) =
      moving.resolved.units.iter().cloned().partition(|name| taken.contains(name));
    let (live, rest): (Vec<String>, Vec<String>) = old.into_iter().partition(|name| {
      let checkout = Self::checkout_of(moving.index, moving.presets, name);
      let unit = Unit {
        name: name.clone(),
        testbed: Repository::read(&checkout).ok().map(|repository| repository.declaration),
        checkout,
        declaration: InstallDeclaration::default(),
      };

      !self.held.contains(name) && unit.deployed(&self.ask)
    });
    let mut units = self.declarations(moving.index, moving.presets, &new, &standing);
    let count = units.len();

    self.programs(moving.index, &units, &BTreeSet::new());
    units.extend(self.declarations(moving.index, moving.presets, &live, &standing));

    let written = units.len();

    units.extend(self.declarations(moving.index, moving.presets, &rest, &standing));

    let mut values = self.values(moving.index, moving.presets, &units);

    self.register(moving.index, moving.presets, &standing);
    self.places(&units[..count]);

    for (name, number) in self.ports(&units[..count]) {
      values.named.insert(format!("port.{name}"), Source::Text(number.to_string()));
    }

    self.tokens(&values, &units[..count]);
    self.databases(&units[..count]);

    if self.failures != failures {
      return None;
    }

    let mut owed = self.after_owed();

    owed.extend(taken.iter().cloned());
    self.keep_after_owed(&owed);

    let (deferred, owners) = self.settings(&values, &units[..written]);

    self.features(moving.presets, moving.resolved);

    (self.failures == failures).then(|| Intake {
      units,
      written,
      values,
      owners,
      deferred,
      taken: taken.clone(),
    })
  }
}

impl Intake {
  // The files that waited, written where they now can be.
  pub(super) fn settle(&mut self, run: &mut Install<'_>) {
    let deferred = std::mem::take(&mut self.deferred);

    self.deferred = run.settle(&self.values, &self.units[..self.written], &self.owners, deferred);
  }

  // A taken repository's after-steps; true for any other, which has had them from its install.
  pub(super) fn after(&self, run: &mut Install<'_>, index: &Path, name: &str) -> bool {
    let unit = self.units.iter().find(|unit| unit.name == name && self.taken.contains(name));

    unit.is_none_or(|unit| {
      let passed = run.after(&self.values, index, unit);

      if passed {
        let mut owed = run.after_owed();

        owed.remove(name);
        run.keep_after_owed(&owed);
      }

      passed
    })
  }

  // The files still waiting at the end.
  pub(super) fn finish(&mut self, run: &mut Install<'_>) {
    self.settle(run);
    run.say_still_deferred(&self.values, &self.units[..self.written], &self.deferred);
  }
}
