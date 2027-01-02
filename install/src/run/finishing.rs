//! The end of a run: the steps after a deployment, the verification and the status.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::install::INSTALL;

use super::{Install, Outcome, PORTS_FILE, Unit, input_variable, mark, quoted, stands};
use crate::declaration::InstallDeclaration;
use crate::line::{Line, Status};
use crate::machine::Ran;
use crate::presets::{FILE as PRESETS_FILE, PresetsFile};
use crate::template::{Source, Values};

impl Install<'_> {
  // The environment a need's check, a source's build, an after-step, a restart or a verification is run with.
  pub(super) fn environment(
    &self,
    index: Option<&Path>,
    _unit: &Unit,
    inputs: &[(String, PathBuf)],
  ) -> Vec<(String, String)> {
    // The PostgreSQL the install made its databases on, so a step's own psql reaches that server and never another
    // one the machine also runs.
    let mut env = vec![
      ("BMO_DATA_DIR".to_owned(), self.ask.data_root.display().to_string()),
      ("BMO_INSTALL_PREFIX".to_owned(), self.ask.prefix.display().to_string()),
      ("PGHOST".to_owned(), self.ask.services.postgres_host.clone()),
      ("PGPORT".to_owned(), self.ask.services.postgres_port.clone()),
    ];

    // A fresh machine's shell may not hold the folder the account's own programs are linked into yet.
    if let Ok(path) = crate::machine::local_first(&self.ask.home) {
      env.push(("PATH".to_owned(), path.to_string_lossy().into_owned()));
    }

    // The account's name, which a database client takes for its role, where the install's own environment lacks
    // it, as a container's command does.
    if !self.ask.user.is_empty() {
      env.push(("USER".to_owned(), self.ask.user.clone()));
      env.push(("LOGNAME".to_owned(), self.ask.user.clone()));
    }

    if let Some(index) = index {
      env.push(("BMO_INSTALL_INDEX".to_owned(), index.display().to_string()));
    }

    for (name, path) in inputs {
      env.push((input_variable(name), path.display().to_string()));
    }

    env
  }

  // What a failed command said, or, where it said nothing, its exit code, the step and where its journal is read.
  pub(super) fn said_of(&self, unit: &Unit, step: &str, ran: &Ran) -> String {
    if !ran.said.trim().is_empty() {
      return quoted(&ran.said);
    }

    let units = unit.testbed.as_ref().and_then(|testbed| testbed.deploy.units.as_ref());
    let named = units
      .filter(|units| !units.is_empty())
      .map_or_else(|| format!("'{}*'", unit.name), |units| units.join(" -u "));
    let journal = mark(&INSTALL.next.journal, &[("unit", &named)]);

    mark(
      &INSTALL.detail.silent,
      &[("code", &ran.code.to_string()), ("step", step), ("journal", &journal)],
    )
  }

  // The repository's after-steps; false where one failed and the run stops.
  pub(super) fn after(&mut self, values: &Values, index: &Path, unit: &Unit) -> bool {
    let said = &INSTALL.detail;

    for after in &unit.declaration.after {
      let step = format!("after:{}:{}", unit.name, after.id);
      let id = [("id", after.id.as_str())];
      let inputs: Vec<(String, PathBuf)> = after
        .inputs
        .iter()
        .map(|name| {
          let path = match values.named.get(&format!("input.{name}")) {
            Some(Source::File { path, .. }) => path.clone(),
            _ => PathBuf::new(),
          };

          (name.clone(), path)
        })
        .collect();
      let env = self.environment(Some(index), unit, &inputs);

      // A dry run asks no step's check either, since a check reaches the services it would set up.
      if self.ask.dry_run {
        self.line(step, Status::Planned, mark(&said.after_planned, &id), "");
        continue;
      }

      if let Some(done) = &after.done
        && self.machine.shell(done, &unit.checkout, &env).ok()
      {
        self.line(step, Status::Ok, mark(&said.after_done, &id), "");
        continue;
      }

      let ran: Ran = self.machine.shell(&after.run, &unit.checkout, &env);

      if ran.ok() {
        self.after_ran += 1;
        self.line(step, Status::Ok, mark(&said.after_ran, &id), "");
      } else {
        let why = self.said_of(unit, &step, &ran);

        self.line(
          step,
          Status::Failed,
          mark(
            &said.after_failed,
            &[("id", &after.id), ("code", &ran.code.to_string()), ("said", &why)],
          ),
          &INSTALL.next.mend_and_rerun,
        );
        return false;
      }
    }

    true
  }

  pub(super) fn verify(&mut self, units: &[Unit]) {
    let said = &INSTALL.detail;

    for unit in units {
      let step = format!("verify:{}", unit.name);
      let name = [("name", unit.name.as_str())];

      if let Some(tree) = unit.deploy_tree(&self.ask) {
        let health = unit.testbed.as_ref().and_then(|testbed| testbed.deploy.health.clone());

        match health {
          _ if self.ask.dry_run => {}
          None => self.line(step.clone(), Status::Ok, mark(&said.health_none, &name), ""),
          Some(health) => {
            let dir = if tree.exists() { tree.clone() } else { unit.checkout.clone() };
            let ran = self.machine.shell(&health, &dir, &self.environment(None, unit, &[]));

            if ran.ok() {
              self.line(step.clone(), Status::Ok, mark(&said.health_ok, &name), "");
            } else {
              let why = self.said_of(unit, &step, &ran);

              self.line(
                step.clone(),
                Status::Failed,
                mark(&said.health_failed, &[("name", &unit.name), ("said", &why)]),
                &INSTALL.next.mend_and_rerun,
              );
            }
          }
        }
      }

      for verify in &unit.declaration.verify {
        let step = format!("verify:{}:{}", unit.name, verify.id);

        if self.ask.dry_run {
          self.line(
            step,
            Status::Planned,
            mark(&said.verify_planned, &[("id", &verify.id), ("what", &verify.what)]),
            "",
          );
          continue;
        }

        let ran = self.machine.shell(&verify.run, &unit.checkout, &self.environment(None, unit, &[]));

        if ran.ok() {
          self.line(
            step,
            Status::Ok,
            mark(&said.verify_ok, &[("id", &verify.id), ("what", &verify.what)]),
            "",
          );
        } else {
          let why = self.said_of(unit, &step, &ran);
          let shown = [("id", verify.id.as_str()), ("what", verify.what.as_str()), ("said", why.as_str())];

          if verify.optional {
            let turn_on = verify.mend.as_ref().unwrap_or(&verify.what);

            self.line(step, Status::Ok, mark(&said.verify_resting, &shown), turn_on);
          } else {
            self.line(
              step,
              Status::Failed,
              mark(&said.verify_failed, &shown),
              &INSTALL.next.mend_and_rerun,
            );
          }
        }
      }
    }
  }

  // The last line, and the run's outcome.
  pub(super) fn finish(&mut self, _index: &Path, values: Option<&Values>, units: &[Unit]) -> Outcome {
    let said = &INSTALL.detail;
    let count = units.len().to_string();
    let address = values.and_then(|values| {
      units
        .iter()
        .find_map(|unit| unit.declaration.report.as_ref())
        .and_then(|report| values.fill(report).ok())
    });

    if let Some(step) = self.failed.clone() {
      (self.say)(&Line::new(
        "done",
        Status::Failed,
        mark(&said.done_failed, &[("step", &step)]),
        &INSTALL.next.mend_and_rerun,
      ));
    } else if self.waiting > 0 {
      let waiting = self.waiting.to_string();

      (self.say)(&Line::new(
        "done",
        Status::NeedsInput,
        mark(&said.done_waiting, &[("count", &waiting)]),
        "",
      ));
    } else if self.ask.dry_run {
      (self.say)(&Line::new("done", Status::Planned, mark(&said.done_planned, &[("count", &count)]), ""));
    } else {
      let next =
        address.map_or_else(String::new, |address| mark(&INSTALL.next.open, &[("address", &address)]));

      (self.say)(&Line::new("done", Status::Ok, mark(&said.done, &[("count", &count)]), next));
    }

    self.outcome()
  }

  pub(super) fn status(&mut self, index: &Path, presets: &PresetsFile) -> Outcome {
    let said = &INSTALL.detail;
    let Some(state) = self.read_state() else {
      return Self::refused(&mark(
        &INSTALL.refusal.no_install,
        &[("dir", &self.ask.data_root.display().to_string())],
      ));
    };
    let resolved = match Self::resolved(presets, &state) {
      Ok(resolved) => resolved,
      Err(why) => return Self::refusal(why, &index.join(PRESETS_FILE)),
    };

    for name in &resolved.units {
      let checkout = Self::checkout_of(index, presets, name);
      let cloned = stands(&checkout);
      let testbed = cloned
        .then(|| Repository::read(&checkout).ok())
        .flatten()
        .map(|repository| repository.declaration);
      let unit = Unit {
        name: name.clone(),
        checkout,
        declaration: InstallDeclaration::default(),
        testbed,
      };
      let deployed = unit.deployed(&self.ask);
      let commit = unit
        .deploy_root(&self.ask)
        .and_then(|root| std::fs::read_to_string(root.join("deployed.json")).ok())
        .and_then(|text| {
          serde_json::from_str::<serde_json::Value>(&text)
            .ok()?
            .get("commit")?
            .as_str()
            .map(str::to_owned)
        });
      let shown_deployed = match (&commit, deployed) {
        (Some(commit), true) => format!("{} {commit}", said.status_deployed),
        _ => said.status_undeployed.clone(),
      };
      let mut detail = mark(
        &said.status,
        &[
          ("name", name),
          ("checkout", if cloned { &said.status_cloned } else { &said.status_absent }),
          ("deployed", &shown_deployed),
        ],
      );

      if state.held.contains(name) {
        detail.push_str(&said.status_held);
      }
      // A live release that has not passed its health, or owes a step after it, is not whole.
      let owed = deployed.then(|| unit.owed(&self.ask)).flatten();

      match &owed {
        Some(owed) if owed.healthy => {
          detail.push_str(&mark(&said.status_owed, &[("steps", &owed.steps.join(", "))]));
        }
        Some(_) => detail.push_str(&said.status_unproven),
        None => {}
      }

      let status = if owed.is_none() && cloned && (deployed || unit.deploy_tree(&self.ask).is_none()) {
        Status::Ok
      } else {
        Status::Failed
      };

      self.line(format!("status:{name}"), status, detail, "");
    }

    // The ports the install chose, each on a line of its own, so a screen reads every service's port from here.
    let ports: BTreeMap<String, u16> = std::fs::read_to_string(self.ask.data_root.join(PORTS_FILE))
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default();

    for (name, number) in &ports {
      let number = number.to_string();

      self.line(
        format!("port:{name}"),
        Status::Ok,
        mark(&said.port_kept, &[("name", name), ("number", &number)]),
        "",
      );
    }

    let rerun = mark(&INSTALL.next.rerun, &[("preset", &state.preset)]);

    if self.failed.is_some() {
      (self.say)(&Line::new(
        "done",
        Status::Failed,
        mark(&said.done_failed, &[("step", self.failed.as_deref().unwrap_or_default())]),
        rerun,
      ));
    } else {
      (self.say)(&Line::new(
        "done",
        Status::Ok,
        mark(&said.done, &[("count", &resolved.units.len().to_string())]),
        "",
      ));
    }

    self.outcome()
  }
}
