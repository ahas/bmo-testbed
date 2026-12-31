//! Each repository put live: what is settled before and after, and its deployment.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_suite::quick::dependencies::{Origin, checkout_outside_paths};

use super::{
  DEPLOY_PROGRESS, Deferred, FEATURES_FILE, Install, SOURCES_DIR, Unit, Wrote, artifact_of, canonical,
  listed, mark, quoted, write_whole,
};
use crate::declaration::NeedSource;
use crate::line::Status;
use crate::machine::Ran;
use crate::presets::{PresetsFile, Resolved};
use crate::template::{Unfilled, Values};

impl Install<'_> {
  // What was put off, written where it now can be; a repository live already whose file changed is restarted.
  // What still waits is handed back.
  pub(super) fn settle(
    &mut self,
    values: &Values,
    units: &[Unit],
    owners: &BTreeMap<PathBuf, usize>,
    deferred: Vec<Deferred>,
  ) -> Vec<Deferred> {
    if self.ask.dry_run {
      return deferred;
    }

    let mut left = Vec::new();
    let mut restart: BTreeMap<usize, PathBuf> = BTreeMap::new();

    for item in deferred {
      let (unit, file, written) = match &item {
        Deferred::Settings { unit, at } => {
          let file = values.path(&units[*unit].declaration.settings[*at].file);
          let stood = file.exists();

          (*unit, file, !stood && self.settle_settings(values, &units[*unit], *at) == Wrote::Now)
        }
        Deferred::Line { unit, at } => {
          let file = values.path(&units[*unit].declaration.line[*at].file);

          (*unit, file, self.settle_line(values, &units[*unit], *at) == Wrote::Now)
        }
      };

      if !written {
        // An item that settled without being written, a failure said on its own line, is not kept waiting.
        let still = match &item {
          Deferred::Settings { unit, at } => {
            matches!(values.fill(&units[*unit].declaration.settings[*at].text), Err(Unfilled::Waiting(_)))
          }
          Deferred::Line { unit, at } => {
            let line = &units[*unit].declaration.line[*at];

            !values.path(&line.file).exists()
              || matches!(values.fill(&line.value), Err(Unfilled::Waiting(_)))
          }
        };

        if still {
          left.push(item);
        }

        continue;
      }

      let owner = owners.get(&file).copied().unwrap_or(unit);

      if units[owner].deployed(&self.ask) {
        restart.insert(owner, file);
      }
    }

    for (owner, file) in restart {
      self.restart(&units[owner], &file);
    }

    left
  }

  // A deferred settings file written once what it waits for stands; false while it still waits.
  fn settle_settings(&mut self, values: &Values, unit: &Unit, at: usize) -> Wrote {
    let settings = &unit.declaration.settings[at];

    if matches!(values.fill(&settings.text), Err(Unfilled::Waiting(_))) {
      return Wrote::Waiting;
    }

    self.write_settings(values, unit, at)
  }

  fn settle_line(&mut self, values: &Values, unit: &Unit, at: usize) -> Wrote {
    let line = &unit.declaration.line[at];

    if !values.path(&line.file).exists() || matches!(values.fill(&line.value), Err(Unfilled::Waiting(_))) {
      return Wrote::Waiting;
    }

    self.write_line(values, unit, at)
  }

  pub(super) fn restart(&mut self, unit: &Unit, file: &Path) {
    let said = &INSTALL.detail;
    let shown = file.display().to_string();
    let step = format!("restart:{}", unit.name);
    let named = [("name", unit.name.as_str()), ("file", shown.as_str())];

    let Some(command) = &unit.declaration.restart else {
      self.line(step, Status::Failed, mark(&said.restart_none, &named), &INSTALL.next.mend_and_rerun);
      return;
    };
    let ran = self.machine.shell(command, &unit.checkout, &self.environment(None, unit, &[]));

    if ran.ok() {
      self.line(step, Status::Ok, mark(&said.restart_done, &named), "");
    } else {
      let why = self.said_of(unit, &step, &ran);

      self.line(
        step,
        Status::Failed,
        mark(&said.restart_failed, &[("name", &unit.name), ("file", &shown), ("said", &why)]),
        &INSTALL.next.mend_and_rerun,
      );
    }
  }

  pub(super) fn features(&mut self, presets: &PresetsFile, resolved: &Resolved) {
    let said = &INSTALL.detail;
    let path = self.ask.data_root.join(FEATURES_FILE);
    let shown = path.display().to_string();
    let every = presets.every_feature();
    let mut text =
      String::from("# The console's own features this install shows, written by the install verb.\n");
    let mut listed = Vec::new();

    for feature in &every {
      let on = resolved.features.contains(feature);

      text.push_str(&format!("{feature} = {on}\n"));
      listed.push(format!("{feature} {}", if on { "on" } else { "off" }));
    }

    let listed = listed.join(", ");
    let step = "console-features";

    if std::fs::read_to_string(&path).is_ok_and(|before| before == text) {
      self.line(step, Status::Ok, mark(&said.features_stands, &[("file", &shown)]), "");
    } else if self.ask.dry_run {
      self.line(
        step,
        Status::Planned,
        mark(&said.features_planned, &[("file", &shown), ("features", &listed)]),
        "",
      );
    } else {
      match write_whole(&path, &text, 0o644) {
        Ok(()) => self.line(
          step,
          Status::Ok,
          mark(&said.features_written, &[("file", &shown), ("features", &listed)]),
          "",
        ),
        Err(why) => self.line(
          step,
          Status::Failed,
          mark(&said.settings_failed, &[("file", &shown), ("said", &why)]),
          &INSTALL.next.mend_and_rerun,
        ),
      }
    }
  }

  // The repository's first release; false where the run stops here.
  /// What the machine's CPU is able of, and every feature a unit's declaration says it needs: asked before
  /// anything is built, since a program that assumed a feature this CPU lacks ends on an illegal instruction
  /// hours later. Where the machine names no features at all nothing is refused, as it told us nothing.
  pub(super) fn cpu(&mut self, units: &[Unit]) {
    let said = &INSTALL.detail;
    let held = self.machine.cpu_features();

    if held.is_empty() {
      self.line("machine:cpu", Status::Ok, said.cpu_unnamed.clone(), "");
      return;
    }

    let holds = |feature: &str| held.iter().any(|one| one == feature);
    let reported: Vec<String> =
      INSTALL.machine.reported_features.iter().filter(|named| holds(named)).cloned().collect();
    let line = if reported.is_empty() {
      mark(&said.cpu_holds_none, &[("features", &listed(&INSTALL.machine.reported_features))])
    } else {
      mark(&said.cpu_holds, &[("features", &listed(&reported))])
    };

    self.line("machine:cpu", Status::Ok, line, "");

    let mut asked = BTreeSet::new();

    for unit in units {
      for need in &unit.declaration.cpu {
        // A feature only a build from source needs is no need of an install from artifacts.
        if need.build && self.ask.artifacts.is_some() {
          continue;
        }

        if !asked.insert(need.feature.clone()) {
          continue;
        }

        let step = format!("cpu:{}", need.feature);

        if holds(&need.feature) {
          self.line(
            step,
            Status::Ok,
            mark(
              &said.cpu_needed_stands,
              &[("name", unit.name.as_str()), ("feature", need.feature.as_str())],
            ),
            "",
          );
          continue;
        }

        self.line(
          step,
          Status::Failed,
          mark(
            &said.cpu_needed_lacks,
            &[
              ("name", unit.name.as_str()),
              ("feature", need.feature.as_str()),
              ("what", need.what.as_str()),
            ],
          ),
          mark(&INSTALL.next.cpu_missing, &[("feature", need.feature.as_str())]),
        );
      }
    }
  }

  /// The repositories a unit's manifests name by a path leading outside its own checkout: the sibling checkouts
  /// its build reads, each asked once whether it stands. A preset's `clone` list is what puts them in place, so
  /// one the preset carries no repository the build reads leaves the run here rather than in its first release.
  pub(super) fn builds_against(&mut self, unit: &Unit) {
    let said = &INSTALL.detail;
    let step = format!("builds-against:{}", unit.name);
    let (mut asked, mut standing) = (BTreeSet::new(), 0);
    let mut missing = Vec::new();

    for one in checkout_outside_paths(&unit.checkout) {
      // A path naming the home directory leads where only the machine can say, so it is asked of no preset.
      let Origin::Outside(named) = &one.origin else {
        continue;
      };

      if named.starts_with('~') {
        continue;
      }

      let folder = one.manifest.rsplit_once('/').map_or(Path::new("."), |(folder, _)| Path::new(folder));
      let looks = if named.starts_with('/') {
        PathBuf::from(named)
      } else {
        canonical(&unit.checkout.join(folder).join(named))
      };

      if !asked.insert(looks.display().to_string()) {
        continue;
      }

      if looks.exists() {
        standing += 1;
        continue;
      }

      missing.push((one.manifest.clone(), named.clone(), looks));
    }

    if missing.is_empty() {
      let detail = if standing == 0 {
        mark(&said.builds_none, &[("name", &unit.name)])
      } else {
        mark(&said.builds_stands, &[("name", unit.name.as_str())])
      };

      self.line(step, Status::Ok, detail, "");
      return;
    }

    for (manifest, named, looks) in missing {
      let where_ = looks.display().to_string();

      self.line(
        step.clone(),
        Status::Failed,
        mark(
          &said.builds_missing,
          &[
            ("name", unit.name.as_str()),
            ("manifest", &manifest),
            ("path", &named),
            ("where", &where_),
          ],
        ),
        mark(&INSTALL.next.builds_against, &[("where", &where_)]),
      );
    }
  }

  /// What the deployment's own progress record says of its run of this commit: its outcome and the reason beside
  /// it, none where no record stands, where it names another commit, or where its run never ended.
  fn deployment_ended(&self, unit: &Unit, commit: &str) -> Option<String> {
    let root = unit.deploy_root(&self.ask)?;
    let text = std::fs::read_to_string(root.join(DEPLOY_PROGRESS)).ok()?;
    let record: serde_json::Value = serde_json::from_str(&text).ok()?;

    if record.get("commit").and_then(serde_json::Value::as_str) != Some(commit) {
      return None;
    }

    let ending = record.get("ending")?;
    let outcome = ending.get("outcome").and_then(serde_json::Value::as_str)?;
    let why = ending
      .get("why")
      .and_then(serde_json::Value::as_str)
      .filter(|said| !said.trim().is_empty());

    Some(match why {
      Some(why) => mark(&INSTALL.detail.deploy_ended, &[("outcome", outcome), ("said", &quoted(why))]),
      None => mark(&INSTALL.detail.deploy_ended_only, &[("outcome", outcome)]),
    })
  }

  /// Why a deployment did not go live: what the deploy command said where it failed, else what the deployment
  /// said of itself, else that the record names another commit or none.
  pub(super) fn deploy_said(
    &self,
    unit: &Unit,
    commit: &str,
    ran: &Ran,
    recorded: Option<String>,
  ) -> String {
    if !ran.ok() {
      return self.said_of(unit, &format!("deploy:{}", unit.name), ran);
    }

    if let Some(ended) = self.deployment_ended(unit, commit) {
      return ended;
    }

    recorded.map_or_else(
      || INSTALL.detail.deploy_no_record.clone(),
      |live| mark(&INSTALL.detail.deploy_other_record, &[("live", &live)]),
    )
  }

  pub(super) fn deploy(&mut self, unit: &Unit) -> bool {
    let said = &INSTALL.detail;
    let step = format!("deploy:{}", unit.name);
    let name = [("name", unit.name.as_str())];

    if unit.deploy_tree(&self.ask).is_none() {
      self.line(step, Status::Ok, mark(&said.deploy_none, &name), "");
      return true;
    }

    // A held repository's live release stands as it is, whatever the run would put live in its place.
    if self.held.contains(&unit.name) && unit.deployed(&self.ask) {
      let live = unit.live_commit(&self.ask).unwrap_or_default();

      self.line(
        step,
        Status::Ok,
        mark(&said.deploy_held, &[("name", &unit.name), ("commit", &live)]),
        "",
      );
      return true;
    }

    // An install from a channel puts the artifact it fetched live: a tree left by a release that did not come
    // up, or by an older artifact, is deployed over.
    let fetched = artifact_of(&unit.checkout).map(|(_, commit)| commit);
    if unit.deployed(&self.ask)
      && fetched.is_none_or(|commit| unit.live_commit(&self.ask).as_deref() == Some(commit.as_str()))
    {
      self.line(step, Status::Ok, mark(&said.deploy_live, &name), "");
      return true;
    }

    let main = unit
      .testbed
      .as_ref()
      .map_or_else(|| "main".to_owned(), |testbed| testbed.check.main.clone());

    if self.ask.dry_run {
      self.line(
        step,
        Status::Planned,
        mark(&said.deploy_planned, &[("name", &unit.name), ("main", &main)]),
        "",
      );
      return true;
    }

    // The deployment refuses a data root that does not stand; on a fresh machine nothing made it yet.
    if let Some(data_root) = unit.data_root(&self.ask)
      && let Err(error) = std::fs::create_dir_all(&data_root)
    {
      let why = format!("its data root {} could not be made: {error}", data_root.display());

      self.line(
        step,
        Status::Failed,
        mark(&said.deploy_failed, &[("name", &unit.name), ("said", &why)]),
        &INSTALL.next.mend_and_rerun,
      );
      return false;
    }

    let from_artifact = artifact_of(&unit.checkout);
    let Some(commit) = from_artifact
      .as_ref()
      .map(|(_, commit)| commit.clone())
      .or_else(|| self.machine.main_head(&unit.checkout, &main))
    else {
      let why = format!("origin/{main} does not resolve");

      self.line(
        step,
        Status::Failed,
        mark(&said.deploy_failed, &[("name", &unit.name), ("said", &why)]),
        &INSTALL.next.mend_and_rerun,
      );
      return false;
    };
    let message = format!("The first install of {}", unit.name);
    let (ran, deployment) = match &from_artifact {
      Some((archive, _)) => (self.machine.deploy_artifact(archive, &message), None),
      None => self.machine.deploy(&unit.checkout, &commit, &message),
    };
    let recorded = unit
      .deploy_root(&self.ask)
      .and_then(|root| std::fs::read_to_string(root.join("deployed.json")).ok())
      .and_then(|text| {
        serde_json::from_str::<serde_json::Value>(&text)
          .ok()?
          .get("commit")?
          .as_str()
          .map(str::to_owned)
      });
    let next = deployment.as_ref().map_or_else(
      || INSTALL.next.mend_and_rerun.clone(),
      |unit| mark(&INSTALL.next.journal, &[("unit", unit)]),
    );

    if ran.ok() && recorded.as_deref() == Some(commit.as_str()) && unit.deployed(&self.ask) {
      self.line(
        step,
        Status::Ok,
        mark(&said.deploy_done, &[("name", &unit.name), ("commit", &commit)]),
        "",
      );
      return true;
    }

    let why = self.deploy_said(unit, &commit, &ran, recorded);

    self.line(
      step,
      Status::Failed,
      mark(&said.deploy_failed, &[("name", &unit.name), ("said", &why)]),
      next,
    );
    false
  }

  /// A missing program's source cloned, or fetched where its clone stands, moved onto its revision and built; what
  /// the first step that did not succeed said.
  pub(super) fn build_source(&self, source: &NeedSource, env: &[(String, String)]) -> Ran {
    let clone = self.ask.data_root.join(SOURCES_DIR).join(&source.name);
    let reached = if clone.join(".git").exists() {
      self.machine.fetch(&clone)
    } else {
      self.machine.clone_repository(&source.repository, &clone)
    };

    if !reached.ok() {
      return reached;
    }

    let moved = self.machine.check_out(&clone, &source.rev);

    if !moved.ok() {
      return moved;
    }

    self.machine.shell(&source.build, &clone, env)
  }
}
