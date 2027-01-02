//! The absent settings files of every repository an upgrade moves, filled before the first deployment and again
//! after each while one waits (docs/install.md, 「Upgrading: `upgrade`」).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::install::INSTALL;

use super::{Install, Unit, mark};
use crate::declaration::{InstallDeclaration, Read};
use crate::line::Status;
use crate::missing::{Coming, Judged, Reach, Site, Verdict, judge, lay};
use crate::presets::PresetsFile;
use crate::template::Values;

/// The declarations an upgrade fills by, read once before the first deployment.
#[derive(Default)]
pub(super) struct Filling {
  units: Vec<Unit>,
  /// The units whose files are filled, by their place in `units`, each with the declaration it moves from.
  coming: Vec<(usize, Option<InstallDeclaration>)>,
  /// Those of the repositories the upgrade does not move.
  others: Vec<InstallDeclaration>,
  /// The units whose files were written and that are not restarted onto them yet, by name.
  due: BTreeMap<String, PathBuf>,
  waiting: Vec<Judged>,
}

impl Filling {
  fn coming(&self) -> (Vec<Coming<'_>>, Vec<&InstallDeclaration>) {
    let coming = self
      .coming
      .iter()
      .map(|(at, live)| Coming {
        declared: &self.units[*at].declaration,
        live: live.as_ref(),
      })
      .collect();

    (coming, self.others.iter().collect())
  }

  // The unit declaring the settings file or token file at a path.
  fn owner(&self, values: &Values, path: &Path) -> Option<&Unit> {
    self.coming.iter().map(|(at, _)| &self.units[*at]).find(|unit| {
      let declared = &unit.declaration;

      declared.settings.iter().any(|settings| values.path(&settings.file) == path)
        || declared.token.iter().any(|token| values.path(&token.file) == path)
    })
  }
}

impl Install<'_> {
  // The declarations each checkout holds before it moves.
  pub(super) fn declared_now(
    &self,
    index: &Path,
    presets: &PresetsFile,
    names: &[String],
  ) -> BTreeMap<String, InstallDeclaration> {
    names
      .iter()
      .filter_map(|name| match InstallDeclaration::read(&Self::checkout_of(index, presets, name)) {
        Read::Declared(declaration) => Some((name.clone(), *declaration)),
        _ => None,
      })
      .collect()
  }

  // A declaration that does not read is a failed step: a file judged without it could be written wrong.
  fn declaration_at(
    &mut self,
    name: &str,
    folder: &Path,
    rerun: &str,
  ) -> Result<Option<InstallDeclaration>, ()> {
    match InstallDeclaration::read(folder) {
      Read::Declared(declaration) => Ok(Some(*declaration)),
      Read::Missing => Ok(None),
      Read::Unread(why) => {
        self.line(
          format!("declaration:{name}"),
          Status::Failed,
          mark(&INSTALL.detail.declaration_unread, &[("name", name), ("why", &why)]),
          rerun,
        );
        Err(())
      }
    }
  }

  // Every installed repository's declaration at its target: the live, moving and taken-in ones filled, a held one
  // and one left not live only read, since their files are the person's and the install's. One that deploys nothing is filled
  // against what it declared before it moved.
  pub(super) fn gathered(
    &mut self,
    index: &Path,
    presets: &PresetsFile,
    names: &[String],
    taken: &BTreeSet<String>,
    mut before: BTreeMap<String, InstallDeclaration>,
    rerun: &str,
  ) -> Result<Filling, ()> {
    let mut filling = Filling::default();

    for name in names {
      let checkout = Self::checkout_of(index, presets, name);
      let testbed = Repository::read(&checkout).ok().map(|repository| repository.declaration);
      let mut unit = Unit {
        name: name.clone(),
        checkout: checkout.clone(),
        declaration: InstallDeclaration::default(),
        testbed,
      };
      let tree = unit.deploy_tree(&self.ask);
      let live = match &tree {
        Some(tree) if unit.deployed(&self.ask) => self.declaration_at(name, tree, rerun)?,
        _ => None,
      };

      if self.held.contains(name) {
        match live {
          Some(live) => filling.others.push(live),
          None => filling.others.extend(self.declaration_at(name, &checkout, rerun)?),
        }
        continue;
      }

      let Some(declared) = self.declaration_at(name, &checkout, rerun)? else {
        continue;
      };

      if tree.is_some() && !unit.deployed(&self.ask) && !taken.contains(name) {
        filling.others.push(declared);
        continue;
      }

      unit.declaration = declared;

      let live = if tree.is_some() { live } else { before.remove(name) };

      filling.coming.push((filling.units.len(), live));
      filling.units.push(unit);
    }

    Ok(filling)
  }

  // The absent files written, or in a dry run planned, each said; false where one names a value found nowhere.
  pub(super) fn fill(&mut self, index: &Path, filling: &mut Filling, rerun: &str) -> bool {
    let machine = self.machine;
    let site = Site {
      data_root: self.ask.data_root.clone(),
      home: self.ask.home.clone(),
      user: self.ask.user.clone(),
      prefix: self.ask.prefix.clone(),
      services: self.ask.services.clone(),
      index: Some(index.to_path_buf()),
      checkouts: self.ask.checkouts.clone(),
      machine,
    };
    let (coming, others) = filling.coming();
    let done = if self.ask.dry_run {
      judge(&site, &coming, &others, Reach::All)
        .map(|judged| (judged.files, Vec::new(), judged.tokens, BTreeMap::new()))
    } else {
      lay(&site, &coming, &others, Reach::All)
        .map(|laid| (laid.judged, laid.written, laid.tokens, laid.ports))
    };
    let (judged, written, tokens, ports) = match done {
      Ok(done) => done,
      Err(why) => {
        self.line("settings", Status::Failed, why, rerun);
        return false;
      }
    };
    let said = &INSTALL.detail;
    let values = Values {
      data_root: self.ask.data_root.clone(),
      home: self.ask.home.clone(),
      prefix: self.ask.prefix.clone(),
      ..Values::default()
    };
    let (file_status, token_line) = if self.ask.dry_run {
      (Status::Planned, &said.token_planned)
    } else {
      (Status::Ok, &said.token_made)
    };

    for (name, number) in ports {
      let number = number.to_string();

      self.line(
        format!("port:{name}"),
        Status::Ok,
        mark(&said.port_free, &[("name", &name), ("number", &number)]),
        "",
      );
    }

    for path in &tokens {
      let file = path.display().to_string();
      let name = filling
        .owner(&values, path)
        .and_then(|unit| unit.declaration.token.iter().find(|token| values.path(&token.file) == *path))
        .map_or_else(|| file.clone(), |token| token.name.clone());

      self.line(
        format!("token:{name}"),
        file_status,
        mark(token_line, &[("name", &name), ("file", &file)]),
        "",
      );
    }

    let dry_run = self.ask.dry_run;
    let planned = judged.iter().filter(|one| dry_run && one.verdict == Verdict::Fill).map(|one| &one.file);

    for path in written.iter().chain(planned) {
      let file = path.display().to_string();
      let line = if dry_run { &said.settings_planned } else { &said.settings_written };

      self.line(format!("settings:{file}"), file_status, mark(line, &[("file", &file)]), "");
    }

    let due: BTreeSet<(String, PathBuf)> = written
      .iter()
      .chain(&tokens)
      .filter(|_| !self.ask.dry_run)
      .filter_map(|path| filling.owner(&values, path).map(|unit| (unit.name.clone(), path.clone())))
      .collect();

    filling.due.extend(due);
    filling.waiting = judged
      .iter()
      .filter(|one| matches!(one.verdict, Verdict::Waiting(_)))
      .cloned()
      .collect();

    let mut found = true;

    for one in judged.iter().filter(|one| matches!(one.verdict, Verdict::Unknown(_))) {
      let step = format!("settings:{}", one.file.display());

      self.line(step, Status::Failed, one.said().unwrap_or_default(), rerun);
      found = false;
    }

    found
  }

  // The files still waiting filled again, since a deployment may have made what they name.
  pub(super) fn fill_waiting(&mut self, index: &Path, filling: &mut Filling, rerun: &str) {
    if !filling.waiting.is_empty() && !self.ask.dry_run {
      self.fill(index, filling, rerun);
    }
  }

  // Each live repository among those chosen whose files were written, restarted onto them. A deployment restarts
  // only what its own binaries changed, so a redeployed one is restarted too where it declares how.
  pub(super) fn restart_due(
    &mut self,
    filling: &mut Filling,
    chosen: impl Fn(&str) -> bool,
    redeployed: impl Fn(&str) -> bool,
  ) {
    let names: Vec<String> = filling.due.keys().filter(|name| chosen(name)).cloned().collect();

    for name in names {
      let Some(file) = filling.due.remove(&name) else { continue };
      let Some(unit) = filling.units.iter().find(|unit| unit.name == name) else {
        continue;
      };

      if unit.deployed(&self.ask) && (unit.declaration.restart.is_some() || !redeployed(&name)) {
        self.restart(unit, &file);
      }
    }
  }

  // What still waits once every deployment is made, said.
  pub(super) fn still_waiting(&mut self, filling: &Filling) {
    for one in &filling.waiting {
      let step = format!("settings:{}", one.file.display());

      self.line(step, Status::Planned, one.said().unwrap_or_default(), "");
    }
  }
}
