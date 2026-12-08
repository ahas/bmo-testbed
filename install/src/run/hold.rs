//! `install --hold` and `install --unhold` (docs/install.md, 「Holding a repository」): a repository of the install
//! held, so the install and the upgrade leave its live release as it stands, or let go again.

use std::path::Path;

use bmo_testbed_core::policy::install::INSTALL;

use super::{Install, Outcome, write_whole};
use crate::line::Status;
use crate::presets::{FILE as PRESETS_FILE, PresetsFile};

impl Install<'_> {
  pub(super) fn hold(
    &mut self,
    index: &Path,
    presets: &PresetsFile,
    repository: &str,
    held: bool,
  ) -> Outcome {
    let said = &INSTALL.detail;
    let Some(mut state) = self.read_state() else {
      return Self::refused(&super::mark(
        &INSTALL.refusal.no_install,
        &[("dir", &self.ask.data_root.display().to_string())],
      ));
    };
    let resolved = match Self::resolved(presets, &state) {
      Ok(resolved) => resolved,
      Err(why) => return Self::refusal(why, &index.join(PRESETS_FILE)),
    };

    // Only a repository the install deploys has a live release to hold; a library it only checks out has none.
    if !resolved.units.iter().any(|name| name == repository) {
      return Self::refused(&super::mark(&INSTALL.refusal.not_installed, &[("name", repository)]));
    }

    let step = format!("hold:{repository}");
    let name = [("name", repository)];
    let detail = super::mark(if held { &said.hold_done } else { &said.hold_released }, &name);

    if state.held.iter().any(|name| name == repository) == held {
      self.line(step, Status::Ok, detail, "");
      return Outcome::Done;
    }

    if self.ask.dry_run {
      self.line(step, Status::Planned, detail, "");
      return Outcome::Done;
    }

    if held {
      state.held.push(repository.to_owned());
    } else {
      state.held.retain(|name| name != repository);
    }

    let text = serde_json::to_string_pretty(&state).unwrap_or_default();

    if let Err(why) = write_whole(&self.state_path(), &text, 0o600) {
      return Self::refused(&super::mark(
        &INSTALL.refusal.set_failed,
        &[("file", &self.state_path().display().to_string()), ("said", &why)],
      ));
    }

    self.line(step, Status::Ok, detail, "");
    Outcome::Done
  }
}
