//! The stages that fill the install in: inputs, tokens, databases, settings, ports and values.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_core::turn::process_env;
use bmo_testbed_suite::dependents::read_registry;

use super::{
  Deferred, Install, PORTS_FILE, Unit, Wrote, canonical, free_port, fresh_value, holds_key, mark, mode_of,
  quoted, said_or_code, write_whole,
};
use crate::line::{Line, Status};
use crate::presets::PresetsFile;
use crate::template::{Absent, Source, Unfilled, Values, resolve};

impl Install<'_> {
  // 6. The inputs.
  pub(super) fn inputs(&mut self, values: &Values, units: &[Unit], later: &BTreeSet<String>) {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    for unit in units {
      for input in &unit.declaration.input {
        let path = values.path(&input.file);
        let step = format!("input:{}", input.name);
        // A file holding nothing but white space gives nothing, as the template reads it.
        let given = crate::template::read_value(&path);
        // A live repository's values are not judged anew.
        let refused =
          given.as_deref().is_some_and(|value| input.refuses(value)) && !unit.deployed(&self.ask);

        let set = mark(&next.set, &[("name", &input.name)]);
        let leave = later.contains(&unit.name).then(|| unit.name.clone());

        if refused {
          let detail = mark(&said.input_refused, &[("what", &input.what), ("rule", input.rule())]);

          self.tell(Line::new(step, Status::NeedsInput, detail, set).or_later(leave));
        } else if given.is_some() {
          self.line(step, Status::Ok, mark(&said.input_given, &[("name", &input.name)]), "");
        } else if input.default.is_some() {
          self.line(step, Status::Ok, mark(&said.input_default, &[("name", &input.name)]), "");
        } else if input.optional {
          self.line(step, Status::Ok, mark(&said.input_optional, &[("name", &input.name)]), "");
        } else {
          let detail = mark(&said.input_needed, &[("what", &input.what)]);

          self.tell(Line::new(step, Status::NeedsInput, detail, set).or_later(leave));
        }
      }
    }
  }

  // 7. The tokens.
  pub(super) fn tokens(&mut self, values: &Values, units: &[Unit]) {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    for unit in units {
      for token in &unit.declaration.token {
        let path = values.path(&token.file);
        let file = path.display().to_string();
        let step = format!("token:{}", token.name);
        let shown = [("name", token.name.as_str()), ("file", file.as_str())];

        if path.exists() {
          self.line(step, Status::Ok, mark(&said.token_stands, &shown), "");
        } else if self.ask.dry_run {
          self.line(step, Status::Planned, mark(&said.token_planned, &shown), "");
        } else {
          let made = fresh_value(self.machine, token)
            .and_then(|text| write_whole(&path, &format!("{text}\n"), 0o600));

          match made {
            Ok(()) => self.line(step, Status::Ok, mark(&said.token_made, &shown), ""),
            Err(why) => self.line(
              step,
              Status::Failed,
              mark(&said.token_failed, &[("name", &token.name), ("file", &file), ("said", &why)]),
              &next.mend_and_rerun,
            ),
          }
        }
      }
    }
  }

  // 8. The databases.
  pub(super) fn databases(&mut self, units: &[Unit]) {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    let mut made: BTreeSet<String> = BTreeSet::new();

    for unit in units {
      for database in &unit.declaration.database {
        if !made.insert(database.name.clone()) {
          continue;
        }

        let step = format!("database:{}", database.name);
        let name = [("name", database.name.as_str())];

        match self.machine.database_exists(&database.name) {
          Ok(true) => self.line(step, Status::Ok, mark(&said.database_stands, &name), ""),
          Ok(false) if self.ask.dry_run => {
            self.line(step, Status::Planned, mark(&said.database_planned, &name), "")
          }
          Ok(false) => {
            let created = self.machine.create_database(&database.name);

            if created.ok() {
              self.line(step, Status::Ok, mark(&said.database_made, &name), "");
            } else {
              let why = said_or_code(&created);

              self.line(
                step,
                Status::Failed,
                mark(&said.database_failed, &[("name", &database.name), ("said", &why)]),
                &next.mend_and_rerun,
              );
            }
          }
          Err(why) => {
            let why = quoted(&why);

            self.line(
              step,
              Status::Failed,
              mark(&said.database_failed, &[("name", &database.name), ("said", &why)]),
              &next.mend_and_rerun,
            );
          }
        }
      }
    }
  }

  // 9. The settings and the lines.
  pub(super) fn settings(
    &mut self,
    values: &Values,
    units: &[Unit],
  ) -> (Vec<Deferred>, BTreeMap<PathBuf, usize>) {
    let mut deferred: Vec<Deferred> = Vec::new();
    let mut owners: BTreeMap<PathBuf, usize> = BTreeMap::new();

    for (at_unit, unit) in units.iter().enumerate() {
      for settings in &unit.declaration.settings {
        owners.insert(values.path(&settings.file), at_unit);
      }
    }

    let mut changed: BTreeMap<usize, PathBuf> = BTreeMap::new();

    for (at_unit, unit) in units.iter().enumerate() {
      for at in 0..unit.declaration.settings.len() {
        match self.write_settings(values, unit, at) {
          Wrote::Waiting => deferred.push(Deferred::Settings { unit: at_unit, at }),
          Wrote::Now => {
            changed.insert(at_unit, values.path(&unit.declaration.settings[at].file));
          }
          Wrote::Settled => {}
        }
      }
    }

    for (at_unit, unit) in units.iter().enumerate() {
      for at in 0..unit.declaration.line.len() {
        match self.write_line(values, unit, at) {
          Wrote::Waiting => deferred.push(Deferred::Line { unit: at_unit, at }),
          Wrote::Now => {
            let file = values.path(&unit.declaration.line[at].file);

            changed.insert(owners.get(&file).copied().unwrap_or(at_unit), file);
          }
          Wrote::Settled => {}
        }
      }
    }

    // A repository live already whose settings were written now is restarted onto them.
    for (owner, file) in changed {
      if units[owner].deployed(&self.ask) {
        self.restart(&units[owner], &file);
      }
    }

    (deferred, owners)
  }

  // Every checkout the install holds named in the machine's registry of checkouts (docs/suite.md, 「The dependents
  // of a major change」), which the set's later deployments read: the hosted deploy tool finds a repository's
  // checkout there, and a deployment's gate the repository holding the shared versions.
  pub(super) fn register(&mut self, index: &Path, presets: &PresetsFile, standing: &BTreeSet<String>) {
    let said = &INSTALL.detail;
    let env = process_env();
    let registry = self.ask.checkouts.clone();
    let file = registry.display().to_string();
    let step = "checkouts".to_owned();
    let failed = |run: &mut Self, why: String| {
      run.line(
        step.clone(),
        Status::Failed,
        mark(&said.checkouts_failed, &[("file", &file), ("said", &why)]),
        &INSTALL.next.mend_and_rerun,
      );
    };
    let listed: Vec<PathBuf> = match read_registry(&registry, &env) {
      Ok(listed) => listed.iter().map(|path| canonical(path)).collect(),
      Err(fault) => return failed(self, fault.why),
    };
    let missing: Vec<PathBuf> = standing
      .iter()
      .filter_map(|name| presets.repository(name))
      .map(|entry| canonical(&index.join(&entry.folder)))
      .filter(|path| !listed.contains(path))
      .collect();
    let count = missing.len().to_string();
    let values = [("file", file.as_str()), ("count", count.as_str())];

    if missing.is_empty() {
      self.line(step, Status::Ok, mark(&said.checkouts_stand, &values), "");
      return;
    }

    if self.ask.dry_run {
      self.line(step, Status::Planned, mark(&said.checkouts_planned, &values), "");
      return;
    }

    // Laid onto the registry as it reads, every line of it kept.
    let text = std::fs::read_to_string(&registry).unwrap_or_default();
    let mut document: toml_edit::DocumentMut = match text.parse() {
      Ok(document) => document,
      Err(error) => return failed(self, error.to_string()),
    };
    let tables = document
      .entry("checkout")
      .or_insert_with(|| toml_edit::Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
    let Some(tables) = tables.as_array_of_tables_mut() else {
      return failed(self, "its `checkout` is not a list of tables".to_owned());
    };

    for path in &missing {
      let mut table = toml_edit::Table::new();

      table.insert("path", toml_edit::value(path.display().to_string()));
      tables.push(table);
    }

    let text = document.to_string();
    let written = registry
      .parent()
      .map_or(Ok(()), std::fs::create_dir_all)
      .and_then(|()| std::fs::write(&registry, text));

    match written {
      Ok(()) => self.line(step, Status::Ok, mark(&said.checkouts_made, &values), ""),
      Err(error) => failed(self, error.to_string()),
    }
  }

  // Every repository's deploy root and data root under the install prefix, so a packager that names one finds the
  // whole install there; one that stands elsewhere is said, never moved.
  pub(super) fn places(&mut self, units: &[Unit]) {
    let said = &INSTALL.detail;
    let prefix = self.ask.prefix.display().to_string();

    for unit in units {
      let Some(deploy) = unit.testbed.as_ref().map(|testbed| &testbed.deploy) else {
        continue;
      };
      let named = [deploy.root.as_ref(), deploy.data_root.as_ref()];

      for place in named.into_iter().flatten() {
        let path = resolve(&place.to_string_lossy(), &unit.checkout, &self.ask.home);

        if !path.starts_with(&self.ask.prefix) && !path.starts_with(&self.ask.data_root) {
          let shown = path.display().to_string();

          self.line(
            format!("place:{}", unit.name),
            Status::Failed,
            mark(&said.place_outside, &[("name", &unit.name), ("place", &shown), ("prefix", &prefix)]),
            &INSTALL.next.mend_and_rerun,
          );
        }
      }
    }
  }

  // Each declared port, or where it is taken and its repository is not live, the next free one; the choices kept
  // under the data root, so every run and every packager reads the same numbers.
  pub(super) fn ports(&mut self, units: &[Unit]) -> BTreeMap<String, u16> {
    let said = &INSTALL.detail;
    let path = self.ask.data_root.join(PORTS_FILE);
    let mut recorded: BTreeMap<String, u16> = std::fs::read_to_string(&path)
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default();
    let mut taken: BTreeMap<u16, String> =
      recorded.iter().map(|(name, number)| (*number, name.clone())).collect();
    let mut changed = false;

    for unit in units {
      for port in &unit.declaration.port {
        let step = format!("port:{}", port.name);

        if let Some(number) = recorded.get(&port.name) {
          let number = number.to_string();

          self.line(
            step,
            Status::Ok,
            mark(&said.port_kept, &[("name", &port.name), ("number", &number)]),
            "",
          );
          continue;
        }

        let live = unit.deployed(&self.ask);
        let found = free_port(port.number, |number| {
          !taken.contains_key(&number) && (live || self.machine.port_free(number))
        });

        let Some(number) = found else {
          let number = port.number.to_string();

          self.line(
            step,
            Status::Failed,
            mark(&said.port_taken, &[("name", &port.name), ("number", &number)]),
            &INSTALL.next.mend_and_rerun,
          );
          continue;
        };
        let shown = number.to_string();
        let detail = if number == port.number {
          mark(&said.port_free, &[("name", &port.name), ("number", &shown)])
        } else {
          mark(
            &said.port_moved,
            &[("name", &port.name), ("number", &shown), ("declared", &port.number.to_string())],
          )
        };

        taken.insert(number, port.name.clone());
        recorded.insert(port.name.clone(), number);
        changed = true;
        self.line(step, if self.ask.dry_run { Status::Planned } else { Status::Ok }, detail, "");
      }
    }

    if changed && !self.ask.dry_run {
      let text = serde_json::to_string_pretty(&recorded).unwrap_or_default();

      if let Err(why) = write_whole(&path, &text, 0o644) {
        let shown = path.display().to_string();

        self.line(
          "ports",
          Status::Failed,
          mark(&said.settings_failed, &[("file", &shown), ("said", &why)]),
          &INSTALL.next.mend_and_rerun,
        );
      }
    }

    recorded
  }

  // The values every template of the install reaches; a name declared twice is a failed step.
  pub(super) fn values(&mut self, index: &Path, presets: &PresetsFile, units: &[Unit]) -> Values {
    let mut values = Values {
      data_root: self.ask.data_root.clone(),
      home: self.ask.home.clone(),
      prefix: self.ask.prefix.clone(),
      ..Values::default()
    };
    let mut declared_by: BTreeMap<String, String> = BTreeMap::new();
    let planned =
      |name: &str, dry: bool| if dry { Absent::Planned(name.to_owned()) } else { Absent::Missing };

    for (name, text) in [
      ("data_root", self.ask.data_root.display().to_string()),
      ("home", self.ask.home.display().to_string()),
      ("index", index.display().to_string()),
      ("user", self.ask.user.clone()),
      ("prefix", self.ask.prefix.display().to_string()),
      ("postgres.host", self.ask.services.postgres_host.clone()),
      ("postgres.port", self.ask.services.postgres_port.clone()),
      ("valkey.url", self.ask.services.valkey.clone()),
    ] {
      values.named.insert(name.to_owned(), Source::Text(text));
    }

    for entry in &presets.repository {
      values.named.insert(
        format!("checkout.{}", entry.name),
        Source::Text(index.join(&entry.folder).display().to_string()),
      );
    }

    for unit in units {
      let declared = &unit.declaration;
      let mut add = |name: String, source: Source, this: &mut Self| {
        if let Some(first) = declared_by.get(&name) {
          let first = first.clone();

          this.line(
            format!("declaration:{}", unit.name),
            Status::Failed,
            mark(
              &INSTALL.detail.name_twice,
              &[("name", &name), ("first", &first), ("second", &unit.name)],
            ),
            &INSTALL.next.mend_and_rerun,
          );
          return;
        }

        declared_by.insert(name.clone(), unit.name.clone());
        values.named.insert(name, source);
      };

      for token in &declared.token {
        let path = resolve(&token.file, &self.ask.data_root, &self.ask.home);

        add(
          format!("token.{}", token.name),
          Source::File {
            path,
            absent: planned(&token.name, self.ask.dry_run),
          },
          self,
        );
      }

      for port in &declared.port {
        add(format!("port.{}", port.name), Source::Text(port.number.to_string()), self);
      }

      for input in &declared.input {
        let path = resolve(&input.file, &self.ask.data_root, &self.ask.home);
        let absent = match (&input.default, input.optional) {
          (Some(default), _) => Absent::Text(default.clone()),
          (None, true) => Absent::Text(String::new()),
          (None, false) => planned(&input.name, self.ask.dry_run),
        };

        add(format!("input.{}", input.name), Source::File { path, absent }, self);
      }

      for value in &declared.value {
        add(format!("value.{}", value.name), Source::Template(value.value.clone()), self);
      }
    }

    values
  }

  // A settings file written where it does not stand.
  pub(super) fn write_settings(&mut self, values: &Values, unit: &Unit, at: usize) -> Wrote {
    let said = &INSTALL.detail;
    let settings = &unit.declaration.settings[at];
    let path = values.path(&settings.file);
    let shown = path.display().to_string();
    let step = format!("settings:{shown}");

    if path.exists() {
      self.line(step, Status::Ok, mark(&said.settings_stands, &[("file", &shown)]), "");
      return Wrote::Settled;
    }

    match values.fill(&settings.text) {
      Ok(_) if self.ask.dry_run => {
        self.line(step, Status::Planned, mark(&said.settings_planned, &[("file", &shown)]), "")
      }
      Ok(text) => match write_whole(&path, &text, mode_of(settings.mode.as_deref())) {
        Ok(()) => {
          self.line(step, Status::Ok, mark(&said.settings_written, &[("file", &shown)]), "");
          return Wrote::Now;
        }
        Err(why) => self.line(
          step,
          Status::Failed,
          mark(&said.settings_failed, &[("file", &shown), ("said", &why)]),
          &INSTALL.next.mend_and_rerun,
        ),
      },
      Err(Unfilled::Waiting(waiting)) => {
        self.line(
          step,
          Status::Planned,
          mark(&said.settings_waiting, &[("file", &shown), ("waiting", &waiting)]),
          "",
        );
        return Wrote::Waiting;
      }
      Err(Unfilled::Unknown(name)) => self.line(
        step,
        Status::Failed,
        mark(&said.settings_unknown, &[("file", &shown), ("name", &name)]),
        &INSTALL.next.mend_and_rerun,
      ),
      Err(Unfilled::Open) => self.line(
        step,
        Status::Failed,
        mark(&said.settings_unknown, &[("file", &shown), ("name", "{{")]),
        &INSTALL.next.mend_and_rerun,
      ),
    }

    Wrote::Settled
  }

  // A line added to its file where the file holds no line of its key. It waits for its file, which its owner's
  // settings write, or for a file a service makes.
  pub(super) fn write_line(&mut self, values: &Values, unit: &Unit, at: usize) -> Wrote {
    let said = &INSTALL.detail;
    let line = &unit.declaration.line[at];
    let path = values.path(&line.file);
    let shown = path.display().to_string();
    let step = format!("line:{shown}:{}", line.key);
    let named = [("key", line.key.as_str()), ("file", shown.as_str())];

    if holds_key(&path, &line.key) {
      self.line(step, Status::Ok, mark(&said.line_stands, &named), "");
      return Wrote::Settled;
    }

    let filled = values.fill(&line.value);

    if self.ask.dry_run {
      return match filled {
        Err(Unfilled::Unknown(name)) => {
          self.line(
            step,
            Status::Failed,
            mark(&said.settings_unknown, &[("file", &shown), ("name", &name)]),
            &INSTALL.next.mend_and_rerun,
          );
          Wrote::Settled
        }
        _ => {
          self.line(step, Status::Planned, mark(&said.line_planned, &named), "");
          Wrote::Settled
        }
      };
    }

    if !path.exists() {
      self.line(
        step,
        Status::Planned,
        mark(&said.line_waiting, &[("key", &line.key), ("file", &shown), ("waiting", &shown)]),
        "",
      );
      return Wrote::Waiting;
    }

    match filled {
      Ok(value) => {
        let appended = std::fs::read_to_string(&path).map_err(|why| why.to_string()).and_then(|before| {
          let joiner = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
          let mode =
            std::fs::metadata(&path).map(|meta| meta.permissions().mode() & 0o777).unwrap_or(0o600);

          write_whole(&path, &format!("{before}{joiner}{}={value}\n", line.key), mode)
        });

        match appended {
          Ok(()) => {
            self.line(step, Status::Ok, mark(&said.line_added, &named), "");
            Wrote::Now
          }
          Err(why) => {
            self.line(
              step,
              Status::Failed,
              mark(&said.settings_failed, &[("file", &shown), ("said", &why)]),
              &INSTALL.next.mend_and_rerun,
            );
            Wrote::Settled
          }
        }
      }
      Err(Unfilled::Waiting(waiting)) => {
        self.line(
          step,
          Status::Planned,
          mark(&said.line_waiting, &[("key", &line.key), ("file", &shown), ("waiting", &waiting)]),
          "",
        );
        Wrote::Waiting
      }
      Err(Unfilled::Unknown(name)) => {
        self.line(
          step,
          Status::Failed,
          mark(&said.settings_unknown, &[("file", &shown), ("name", &name)]),
          &INSTALL.next.mend_and_rerun,
        );
        Wrote::Settled
      }
      Err(Unfilled::Open) => {
        self.line(
          step,
          Status::Failed,
          mark(&said.settings_unknown, &[("file", &shown), ("name", "{{")]),
          &INSTALL.next.mend_and_rerun,
        );
        Wrote::Settled
      }
    }
  }
}
