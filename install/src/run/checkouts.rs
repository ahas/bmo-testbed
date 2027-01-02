//! The stages up to the programs: the preset resolved, the checkouts, their declarations and programs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::install::INSTALL;

use super::putting::{Put, Tried};
use super::{
  ARTIFACT_MARK, Deferred, Install, Outcome, State, Unit, artifact_of, listed, manifest_beside, mark,
  quoted, said_or_code, stands, write_whole,
};
use crate::declaration::{InstallDeclaration, Need, Read};
use crate::line::Status;
use crate::machine::Machine;
use crate::presets::{FILE as PRESETS_FILE, PresetsFile, Refused, Resolved};
use crate::template::{Source, Values};

// One program or check the declarations ask for, with the declaration that says what of it, and the repositories
// that cannot do without it.
struct Asked<'a> {
  unit: &'a Unit,
  need: &'a Need,
  required: Vec<String>,
}

impl Install<'_> {
  // The preset resolved with what was added, or the refusal.
  pub(super) fn resolved(presets: &PresetsFile, state: &State) -> Result<Resolved, Refused> {
    let mut resolved = presets.resolve(&state.preset, &state.with)?;

    for added in &state.added {
      if !resolved.units.contains(added) {
        resolved.units.push(added.clone());
      }

      resolved.clone.retain(|repository| repository != added);

      if let Some(entry) = presets.repository(added) {
        resolved.features.extend(entry.features.iter().cloned());
      }
    }

    presets.leave(&mut resolved, &state.left)?;

    Ok(resolved)
  }

  // Whether the artifact unpacked in a repository's folder is the one the channel names now, by its archive's
  // digest, with the channel's manifest where it reads; a run continued after the channel moved takes the new one.
  fn channel_holds(&self, channel: &str, name: &str, path: &Path) -> (bool, Option<Vec<u8>>) {
    let held = std::fs::read_to_string(path.join(ARTIFACT_MARK))
      .ok()
      .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
      .and_then(|mark| mark["sha256"].as_str().map(str::to_owned));
    let manifest = self.machine.channel_file(channel, &format!("{name}.json")).ok();
    let named = manifest
      .as_deref()
      .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
      .and_then(|manifest| manifest["sha256"].as_str().map(str::to_owned));

    (held == named, manifest)
  }

  // The channel's manifest written again beside the archive the folder was unpacked from, which a deployment reads:
  // the channel may name the same archive with another manifest.
  pub(super) fn keep_manifest(&self, path: &Path, manifest: &[u8]) -> Result<(), String> {
    let Some((archive, _)) = artifact_of(path) else { return Ok(()) };
    let text = std::str::from_utf8(manifest).map_err(|why| why.to_string())?;

    write_whole(&manifest_beside(&archive), text, 0o644)
  }

  // One repository's artifact taken from the channel: its manifest, `<name>.json`, then the archive it names, both
  // kept under the data root's `install/artifacts/`, the archive unpacked into the repository's folder with the
  // mark naming it.
  pub(crate) fn unpacked(&self, channel: &str, name: &str, path: &Path) -> Result<(), String> {
    let manifest_bytes = self.machine.channel_file(channel, &format!("{name}.json"))?;
    let manifest: serde_json::Value =
      serde_json::from_slice(&manifest_bytes).map_err(|why| why.to_string())?;
    let file = manifest["file"]
      .as_str()
      .ok_or_else(|| format!("{name}.json names no file"))?
      .to_owned();
    let commit = manifest["commit"].as_str().unwrap_or_default().to_owned();
    let kept = self.ask.data_root.join("install/artifacts");
    let archive = kept.join(&file);
    let beside = manifest_beside(&archive);

    std::fs::create_dir_all(&kept).map_err(|why| why.to_string())?;
    std::fs::write(&beside, &manifest_bytes).map_err(|why| why.to_string())?;

    // An archive kept from before is taken again only where its digest is the manifest's: the same name packed
    // again holds other bytes.
    let digest = manifest["sha256"].as_str().unwrap_or_default();
    let kept_whole = std::fs::read(&archive).is_ok_and(|bytes| {
      digest.is_empty() || format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes)) == digest
    });

    if !kept_whole {
      let bytes = self.machine.channel_file(channel, &file)?;

      std::fs::write(&archive, bytes).map_err(|why| why.to_string())?;
    }

    let ran = self.machine.unpack(&archive, path);

    if !ran.ok() {
      return Err(said_or_code(&ran));
    }

    let mark_text = serde_json::json!({
      "archive": archive,
      "commit": commit,
      "version": manifest["version"],
      "sha256": manifest["sha256"],
    });

    std::fs::write(path.join(ARTIFACT_MARK), mark_text.to_string()).map_err(|why| why.to_string())
  }

  pub(super) fn checkout_of(index: &Path, presets: &PresetsFile, name: &str) -> PathBuf {
    presets
      .repository(name)
      .map_or_else(|| index.join(name), |entry| index.join(&entry.folder))
  }

  // `asked` is the repository `--add` names, which is never left for later.
  pub(super) fn install(
    &mut self,
    index: &Path,
    presets: &PresetsFile,
    mut state: State,
    asked: Option<&str>,
  ) -> Outcome {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;
    self.held.clone_from(&state.held);
    let mut resolved = match Self::resolved(presets, &state) {
      Ok(resolved) => resolved,
      Err(why) => return Self::refusal(why, &index.join(PRESETS_FILE)),
    };
    // What the preset itself brings, the only repositories that may be left for later.
    let brought = match presets.resolve(&state.preset, &state.with) {
      Ok(preset) => preset.units,
      Err(why) => return Self::refusal(why, &index.join(PRESETS_FILE)),
    };

    // 1. The preset.
    for choice in &resolved.open {
      let units = choice.units.join(", ");

      self.line(
        "preset",
        Status::NeedsInput,
        mark(&said.choice_open, &[("what", &choice.what), ("units", &units)]),
        mark(&next.choose, &[("preset", &state.preset), ("units", &units)]),
      );
    }

    if !resolved.open.is_empty() {
      return self.finish(index, None, &[]);
    }

    self.line(
      "preset",
      Status::Ok,
      mark(
        &said.preset,
        &[
          ("preset", &resolved.preset),
          ("units", &resolved.units.join(", ")),
          ("clone", &listed(&resolved.clone)),
        ],
      ),
      "",
    );

    if !self.keep_state(&state) {
      return self.finish(index, None, &[]);
    }

    let standing = self.checkouts(index, presets, &resolved, &state.left);

    self.register(index, presets, &standing);

    if self.stops() {
      return self.finish(index, None, &[]);
    }

    let mut units = self.declarations(index, presets, &resolved.units, &standing);
    let later: BTreeSet<String> = units
      .iter()
      .filter(|unit| {
        unit.declaration.later
          && !unit.deployed(&self.ask)
          && brought.contains(&unit.name)
          && asked != Some(unit.name.as_str())
      })
      .map(|unit| unit.name.clone())
      .collect();

    for name in &state.left {
      self.still_left(index, presets, name);
    }

    let leaving = self.programs(index, &units, &later);

    if !leaving.is_empty() {
      units.retain(|unit| !leaving.contains(&unit.name));
      state.left.extend(leaving);

      if let Err(why) = presets.leave(&mut resolved, &state.left) {
        return Self::refusal(why, &index.join(PRESETS_FILE));
      }

      if !self.keep_state(&state) {
        return self.finish(index, None, &units);
      }
    }

    // Read once the repositories left for later are gone, so nothing waits for what they would have made.
    let values = self.values(index, presets, &units);

    // What the machine's CPU is able of, said before anything is built: a program built for a feature the CPU
    // lacks ends on an illegal instruction, and the line tells that from a fault of the code.
    self.cpu(&units);

    // The repositories each unit builds against, asked in the same stage: an install that means to build a
    // repository finds out here, not an hour into its first release. One that takes every release as an artifact
    // builds nothing, so it has nothing to read.
    if !self.stops() && self.ask.artifacts.is_none() {
      for unit in &units {
        if unit.deploy_tree(&self.ask).is_none() || unit.deployed(&self.ask) {
          continue;
        }

        self.builds_against(unit);
      }
    }

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    // 5. The places and the ports.
    self.places(&units);

    let mut values = values;
    let chosen = self.ports(&units);

    for (name, number) in &chosen {
      values.named.insert(format!("port.{name}"), Source::Text(number.to_string()));
    }

    self.inputs(&values, &units, &later);

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    self.tokens(&values, &units);

    self.databases(&units);

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    let (deferred, owners) = self.settings(&values, &units);

    // 10. The console features.
    self.features(presets, &resolved);

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    // 11. Each repository's first release and its after-steps.
    let released = self.first_releases(index, &values, &units, &owners, deferred);

    if !released {
      return self.finish(index, Some(&values), &units);
    }

    // 12. The verifications.
    self.verify(&units);
    self.finish(index, Some(&values), &units)
  }

  // Every repository's first release and its after-steps, in rounds, and the files that waited on them; false
  // where one is left, which ends the run.
  fn first_releases(
    &mut self,
    index: &Path,
    values: &Values,
    units: &[Unit],
    owners: &BTreeMap<PathBuf, usize>,
    mut deferred: Vec<Deferred>,
  ) -> bool {
    let owing: Vec<&Unit> = units.iter().collect();
    let rerun = INSTALL.next.mend_and_rerun.clone();
    let released = self.put_in_rounds(units.len(), &owing, &rerun, &mut |run, at| {
      deferred = run.settle(values, units, owners, std::mem::take(&mut deferred));

      let unit = &units[at];
      let ran = run.after_ran;
      let ((put, done), failed) = run.keeping_back(|run| {
        let put = run.deploy(unit);

        (put, put != Put::Failed && run.after(values, index, unit))
      });

      Tried {
        done,
        went: put == Put::Went,
        finished: done && run.after_ran > ran,
        failed,
      }
    });

    if released || self.ask.dry_run {
      let deferred = self.settle(values, units, owners, deferred);

      self.say_still_deferred(values, units, &deferred);
    }

    released || self.ask.dry_run
  }

  // The files that never found what they wait for, said.
  pub(super) fn say_still_deferred(&mut self, values: &Values, units: &[Unit], deferred: &[Deferred]) {
    if self.ask.dry_run {
      return;
    }

    for left in deferred {
      let (unit, file) = match left {
        Deferred::Settings { unit, at } => (unit, &units[*unit].declaration.settings[*at].file),
        Deferred::Line { unit, at } => (unit, &units[*unit].declaration.line[*at].file),
      };
      let shown = values.path(file).display().to_string();

      self.line(
        format!("settings:{shown}"),
        Status::Failed,
        mark(&INSTALL.detail.settings_waiting, &[("file", &shown), ("waiting", &units[*unit].name)]),
        &INSTALL.next.mend_and_rerun,
      );
    }
  }

  // The install's state written, but in a dry run; false where it could not be.
  fn keep_state(&mut self, state: &State) -> bool {
    if self.ask.dry_run {
      return true;
    }

    let text = serde_json::to_string_pretty(state).unwrap_or_default();

    match write_whole(&self.state_path(), &text, 0o600) {
      Ok(()) => true,
      Err(why) => {
        self.line("preset", Status::Failed, why, &INSTALL.next.mend_and_rerun);
        false
      }
    }
  }

  // 2. The checkouts, those of the repositories left for later among them, whose folders others name.
  pub(super) fn checkouts(
    &mut self,
    index: &Path,
    presets: &PresetsFile,
    resolved: &Resolved,
    left: &[String],
  ) -> BTreeSet<String> {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    let mut standing: BTreeSet<String> = BTreeSet::new();

    for name in resolved.clone.iter().chain(&resolved.units).chain(left) {
      let Some(entry) = presets.repository(name) else { continue };
      let path = index.join(&entry.folder);
      let shown = path.display().to_string();
      let step = format!("clone:{name}");
      let values = [("name", name.as_str()), ("url", entry.url.as_str()), ("path", shown.as_str())];

      // A unit is taken from the channel's artifact; a repository the preset only checks out, a base library or a
      // content set the channel packs no artifact of, is cloned from its address.
      let channel = self
        .ask
        .artifacts
        .clone()
        .filter(|_| resolved.units.contains(name) || left.contains(name));

      if let Some(channel) = channel {
        let values = [("name", name.as_str()), ("url", channel.as_str()), ("path", shown.as_str())];

        let (holds, manifest) =
          if stands(&path) { self.channel_holds(&channel, name, &path) } else { (false, None) };

        if holds {
          let kept = manifest
            .filter(|_| !self.ask.dry_run)
            .map_or(Ok(()), |manifest| self.keep_manifest(&path, &manifest));

          match kept {
            Ok(()) => {
              standing.insert(name.clone());
              self.line(step, Status::Ok, mark(&said.clone_stands, &values), "");
            }
            Err(why) => self.line(
              step,
              Status::Failed,
              mark(&said.clone_failed, &[("name", name), ("url", &channel), ("said", &quoted(&why))]),
              &next.mend_and_rerun,
            ),
          }
        } else if self.ask.dry_run {
          self.line(step, Status::Planned, mark(&said.clone_planned, &values), "");
        } else {
          match self.unpacked(&channel, name, &path) {
            Ok(()) => {
              standing.insert(name.clone());
              self.line(step, Status::Ok, mark(&said.clone_made, &values), "");
            }
            Err(why) => self.line(
              step,
              Status::Failed,
              mark(&said.clone_failed, &[("name", name), ("url", &channel), ("said", &quoted(&why))]),
              &next.mend_and_rerun,
            ),
          }
        }
      } else if path.join(".git").exists() {
        if !self.ask.dry_run {
          let _ = self.machine.fetch(&path);
        }

        standing.insert(name.clone());
        self.line(step, Status::Ok, mark(&said.clone_stands, &values), "");
      } else if self.ask.dry_run {
        self.line(step, Status::Planned, mark(&said.clone_planned, &values), "");
      } else {
        let cloned = self.machine.clone_repository(&entry.url, &path);

        if cloned.ok() {
          standing.insert(name.clone());
          self.line(step, Status::Ok, mark(&said.clone_made, &values), "");
        } else {
          let said_by = said_or_code(&cloned);

          self.line(
            step,
            Status::Failed,
            mark(&said.clone_failed, &[("name", name), ("url", &entry.url), ("said", &said_by)]),
            &next.mend_and_rerun,
          );
        }
      }
    }

    standing
  }

  // 3. The declarations.
  pub(super) fn declarations(
    &mut self,
    index: &Path,
    presets: &PresetsFile,
    names: &[String],
    standing: &BTreeSet<String>,
  ) -> Vec<Unit> {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    let mut units: Vec<Unit> = Vec::new();

    for name in names {
      let checkout = Self::checkout_of(index, presets, name);
      let step = format!("declaration:{name}");

      if !standing.contains(name) {
        // A dry run's repository not cloned yet has nothing to read until it is.
        continue;
      }

      let declaration = match InstallDeclaration::read(&checkout) {
        Read::Declared(declaration) => *declaration,
        Read::Missing => {
          let file = checkout.join(crate::declaration::FILE).display().to_string();

          self.line(
            step,
            Status::Failed,
            mark(&said.declaration_missing, &[("name", name)]),
            mark(&next.read_declaration, &[("file", &file)]),
          );
          continue;
        }
        Read::Unread(why) => {
          self.line(
            step,
            Status::Failed,
            mark(&said.declaration_unread, &[("name", name), ("why", &why)]),
            &next.mend_and_rerun,
          );
          continue;
        }
      };
      let testbed = if checkout.join("testbed.toml").exists() {
        match Repository::read(&checkout) {
          Ok(repository) => Some(repository.declaration),
          Err(why) => {
            self.line(
              step,
              Status::Failed,
              mark(&said.testbed_unread, &[("name", name), ("why", &why.0)]),
              &next.mend_and_rerun,
            );
            continue;
          }
        }
      } else {
        None
      };

      self.line(
        step,
        Status::Ok,
        mark(
          &said.declaration,
          &[
            ("name", name),
            ("settings", &declaration.settings.len().to_string()),
            ("lines", &declaration.line.len().to_string()),
            ("inputs", &declaration.input.len().to_string()),
            ("after", &declaration.after.len().to_string()),
          ],
        ),
        "",
      );
      units.push(Unit {
        name: name.clone(),
        checkout,
        declaration,
        testbed,
      });
    }

    units
  }

  // 4. The programs, each asked once. A repository of `later` whose required program stays missing is left for
  // later, and named in the answer.
  pub(super) fn programs(&mut self, index: &Path, units: &[Unit], later: &BTreeSet<String>) -> Vec<String> {
    let mut asked: Vec<Asked> = Vec::new();

    for unit in units {
      for need in &unit.declaration.needs {
        // A program only a build from source needs is no need of an install from artifacts.
        if need.build && self.ask.artifacts.is_some() {
          continue;
        }

        let key = (&need.program, &need.check);
        let at = asked.iter().position(|one| (&one.need.program, &one.need.check) == key);
        let at = at.unwrap_or_else(|| {
          asked.push(Asked {
            unit,
            need,
            required: Vec::new(),
          });
          asked.len() - 1
        });
        let one = &mut asked[at];

        if !need.optional {
          // What a required declaration says of it stands over an optional one's.
          if one.need.optional {
            one.unit = unit;
            one.need = need;
          }

          one.required.push(unit.name.clone());
        }
      }
    }

    let mut left: Vec<(String, String, String)> = Vec::new();

    for one in &asked {
      self.program(index, one, later, &mut left);
    }

    let mut names = Vec::new();

    for (name, missing, mend) in left {
      if !names.contains(&name) {
        self.left_line(&name, Some((&missing, &mend)));
        names.push(name);
      }
    }

    names
  }

  // One need's line: asked, got or built where it is missing, and where it stays missing rested, its repositories
  // left for later, or failed.
  fn program(
    &mut self,
    index: &Path,
    one: &Asked<'_>,
    later: &BTreeSet<String>,
    left: &mut Vec<(String, String, String)>,
  ) {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;
    let Asked {
      unit,
      need,
      required,
    } = one;
    let name = need.name();
    let env = self.environment(Some(index), unit, &[]);
    let stands = |machine: &dyn Machine| match (&need.program, &need.check) {
      (Some(program), _) => machine.has_program(program, &env),
      (None, Some(check)) => machine.shell(check, &unit.checkout, &env).ok(),
      (None, None) => true,
    };
    let step = format!("needs:{name}");

    if stands(self.machine) {
      self.line(step, Status::Ok, mark(&said.need_stands, &[("program", &name)]), "");
      return;
    }

    // What getting or building it came to, where either was tried and did not bring it.
    let mut failure = None;

    if let Some(get) = &need.get {
      let shown = [("program", name.as_str()), ("command", get.as_str())];

      if self.ask.dry_run {
        self.line(step, Status::Planned, mark(&said.need_get_planned, &shown), "");
        return;
      }

      let ran = self.machine.shell(get, &unit.checkout, &env);

      if ran.ok() && stands(self.machine) {
        self.line(step, Status::Ok, mark(&said.need_got, &shown), "");
        return;
      }

      let why = if ran.ok() { quoted(&need.what) } else { self.said_of(unit, &step, &ran) };

      failure = Some(mark(&said.need_get_failed, &[shown[0], shown[1], ("said", &why)]));
    } else if let Some(source) = &need.source {
      let shown = [
        ("program", name.as_str()),
        ("repository", source.repository.as_str()),
        ("rev", source.rev.as_str()),
      ];

      if self.ask.dry_run {
        self.line(step, Status::Planned, mark(&said.need_build_planned, &shown), "");
        return;
      }

      let built = self.build_source(source, &env);

      if built.ok() && stands(self.machine) {
        self.line(step, Status::Ok, mark(&said.need_built, &shown), "");
        return;
      }

      let why = if built.ok() { quoted(&need.what) } else { self.said_of(unit, &step, &built) };

      failure = Some(mark(&said.need_build_failed, &[shown[0], shown[1], shown[2], ("said", &why)]));
    }

    let missing = [("program", name.as_str()), ("what", need.what.as_str())];
    let mend = need
      .mend
      .clone()
      .unwrap_or_else(|| if failure.is_some() { next.mend_and_rerun.clone() } else { need.what.clone() });

    if required.is_empty() {
      let detail = failure.unwrap_or_else(|| mark(&said.need_resting, &missing));

      self.line(step, Status::Ok, detail, mend);
    } else if required.iter().all(|unit| later.contains(unit)) {
      let detail = failure.unwrap_or_else(|| mark(&said.need_missing, &missing));

      self.line(step, Status::Ok, detail, "");
      left.extend(required.iter().map(|unit| (unit.clone(), name.clone(), mend.clone())));
    } else {
      let detail = failure.unwrap_or_else(|| mark(&said.need_missing, &missing));

      self.line(step, Status::Failed, detail, mend);
    }
  }

  // A repository left in an earlier run, said again with the program it still lacks: its needs asked, nothing got
  // or built.
  fn still_left(&mut self, index: &Path, presets: &PresetsFile, name: &str) {
    let checkout = Self::checkout_of(index, presets, name);
    let Read::Declared(declaration) = InstallDeclaration::read(&checkout) else {
      self.left_line(name, None);
      return;
    };
    let unit = Unit {
      name: name.to_owned(),
      checkout,
      declaration: *declaration,
      testbed: None,
    };
    let env = self.environment(Some(index), &unit, &[]);
    let lacking = unit.declaration.needs.iter().find(|need| {
      let asked = !need.optional
        && need.get.is_none()
        && need.source.is_none()
        && !(need.build && self.ask.artifacts.is_some());

      asked
        && !match (&need.program, &need.check) {
          (Some(program), _) => self.machine.has_program(program, &env),
          (None, Some(check)) => self.machine.shell(check, &unit.checkout, &env).ok(),
          (None, None) => true,
        }
    });

    match lacking {
      Some(need) => {
        let mend = need.mend.as_deref().unwrap_or(&need.what);

        self.left_line(name, Some((&need.name(), mend)));
      }
      None => self.left_line(name, None),
    }
  }

  // The line of a repository left for later, with the program it waits for where one is why.
  pub(super) fn left_line(&mut self, name: &str, missing: Option<(&str, &str)>) {
    let add = mark(&INSTALL.next.add, &[("name", name)]);
    let (detail, next) = match missing {
      Some((program, mend)) => (
        mark(&INSTALL.detail.left_missing, &[("name", name), ("program", program)]),
        format!("{mend}; then {add}"),
      ),
      None => (mark(&INSTALL.detail.left, &[("name", name)]), add),
    };
    let status = if self.ask.dry_run { Status::Planned } else { Status::Ok };

    self.line(format!("later:{name}"), status, detail, next);
  }
}
