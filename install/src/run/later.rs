//! `install --later` (docs/install.md, 「A repository left for later」): a repository of the preset left out of the
//! install until `install --add` names it.

use std::path::Path;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::install::INSTALL;

use super::{Install, Outcome, Unit, mark, write_whole};
use crate::declaration::{InstallDeclaration, Read};
use crate::presets::{FILE as PRESETS_FILE, PresetsFile};

impl Install<'_> {
  pub(super) fn later(&mut self, index: &Path, presets: &PresetsFile, repository: &str) -> Outcome {
    let refusal = &INSTALL.refusal;
    let name = [("name", repository)];
    let Some(mut state) = self.read_state() else {
      return Self::refused(&mark(
        &refusal.no_install,
        &[("dir", &self.ask.data_root.display().to_string())],
      ));
    };
    let brought = match presets.resolve(&state.preset, &state.with) {
      Ok(preset) => preset.units,
      Err(why) => return Self::refusal(why, &index.join(PRESETS_FILE)),
    };

    if !brought.iter().any(|unit| unit == repository) {
      return Self::refused(&mark(&refusal.not_brought, &name));
    }

    let checkout = Self::checkout_of(index, presets, repository);
    let Read::Declared(declaration) = InstallDeclaration::read(&checkout) else {
      return Self::refused(&mark(&refusal.not_later, &name));
    };
    let unit = Unit {
      name: repository.to_owned(),
      testbed: Repository::read(&checkout).ok().map(|repository| repository.declaration),
      checkout,
      declaration: *declaration,
    };

    if !unit.declaration.later {
      return Self::refused(&mark(&refusal.not_later, &name));
    }

    if unit.deployed(&self.ask) {
      return Self::refused(&mark(&refusal.later_deployed, &name));
    }

    if !state.left.iter().any(|left| left == repository) {
      state.left.push(repository.to_owned());
    }

    state.added.retain(|added| added != repository);

    if !self.ask.dry_run {
      let text = serde_json::to_string_pretty(&state).unwrap_or_default();

      if let Err(why) = write_whole(&self.state_path(), &text, 0o600) {
        return Self::refused(&mark(
          &refusal.set_failed,
          &[("file", &self.state_path().display().to_string()), ("said", &why)],
        ));
      }
    }

    self.left_line(repository, None);
    Outcome::Done
  }
}
