//! `upgrade` (docs/install.md, 「Upgrading: `upgrade`」): every checkout of the install moved forward to one target,
//! the newest release tag or the head of its main branch, then every installed repository deployed at its checkout's
//! target, in rounds that start in the install's order.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_core::version::release_of_tag;

use super::filling::Filling;
use super::putting::{Put, Tried};
use super::{Install, InstallDeclaration, Unit, mark};
use crate::line::{Line, Status};
use crate::machine::Ran;
use crate::presets::{FILE as PRESETS_FILE, PresetsFile, Resolved};

use super::Outcome;

/// What the upgrade puts live by.
pub(super) struct Moving<'a> {
  pub index: &'a Path,
  pub presets: &'a PresetsFile,
  pub resolved: &'a Resolved,
  pub targets: &'a BTreeMap<String, String>,
  pub rerun: &'a str,
  pub nightly: bool,
}

/// What one checkout moves to: the commit, and the words that name it on a line.
struct Target {
  commit: String,
  named: String,
}

impl Unit {
  // The main branch its testbed declaration names, `main` where it has none.
  fn main(&self) -> String {
    self
      .testbed
      .as_ref()
      .map_or_else(|| "main".to_owned(), |testbed| testbed.check.main.clone())
  }
}

impl Install<'_> {
  pub(super) fn upgrade(&mut self, index: &Path, presets: &PresetsFile, nightly: bool) -> Outcome {
    let said = &INSTALL.upgrade;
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
    self.held.clone_from(&state.held);
    let rerun = mark(&said.rerun, &[("flag", if nightly { said.rerun_nightly.as_str() } else { "" })]);

    self.line(
      "target",
      Status::Ok,
      if nightly { &said.target_nightly } else { &said.target_release },
      "",
    );

    // 1. Every checkout of the install, cloned and installed alike, moved to its target.
    let mut targets: BTreeMap<String, String> = BTreeMap::new();
    let before = self.declared_now(index, presets, &resolved.units);

    for name in resolved.clone.iter().chain(&resolved.units) {
      let unit = resolved.units.contains(name);

      // A held repository's checkout and live release stay as they are: the person's own build stands in its place.
      if unit && state.held.contains(name) {
        self.line(format!("checkout:{name}"), Status::Ok, mark(&said.held, &[("name", name)]), "");
        continue;
      }

      if let Some(target) = self.move_checkout(index, presets, name, unit, nightly, &rerun) {
        targets.insert(name.clone(), target);
      }
    }

    if let Some(step) = self.failed.clone() {
      (self.say)(&Line::new(
        "done",
        Status::Failed,
        format!("{}; {}", mark(&said.done_failed, &[("step", &step)]), said.checkouts_stopped),
        rerun,
      ));
      return self.outcome();
    }

    // Those never live that have all they require fill their files with the rest and are put live among them.
    let taken = self.ready_to_take_in(index, presets, &resolved.units);
    // 2. Every settings file the targets declare and this machine lacks, before anything is deployed.
    let filled =
      self
        .gathered(index, presets, &resolved.units, &taken, before, &rerun)
        .and_then(|mut filling| {
          let found = self.fill(index, &mut filling, &rerun);

          if found || self.ask.dry_run { Ok(filling) } else { Err(()) }
        });
    let Ok(mut filling) = filled else {
      let step = self.failed.clone().unwrap_or_default();

      (self.say)(&Line::new("done", Status::Failed, mark(&said.done_failed, &[("step", &step)]), rerun));
      return self.outcome();
    };
    // A repository at its target already is not deployed again, so it is restarted onto its files now.
    let at_target: Vec<String> = resolved
      .units
      .iter()
      .filter(|name| {
        let unit = Unit {
          name: (*name).clone(),
          checkout: Self::checkout_of(index, presets, name),
          declaration: InstallDeclaration::default(),
          testbed: Repository::read(&Self::checkout_of(index, presets, name))
            .ok()
            .map(|one| one.declaration),
        };

        targets.get(*name).is_some_and(|target| unit.stands_at(&self.ask, target))
      })
      .cloned()
      .collect();

    let standing = |name: &str| at_target.iter().any(|one| one == name);

    self.restart_due(&mut filling, standing, |_| false);

    // 3. Every installed repository put live at its checkout's target, in the install's order.
    let moving = Moving {
      index,
      presets,
      resolved: &resolved,
      targets: &targets,
      rerun: &rerun,
      nightly,
    };
    let count = self.put_targets(&moving, &mut filling, &at_target, taken);

    // A rerun finds these files standing, so what was written is taken up now even where the run stopped short.
    self.restart_due(&mut filling, |_| true, |_| false);
    self.still_waiting(&filling);

    let count = count.to_string();

    if let Some(step) = self.failed.clone() {
      (self.say)(&Line::new("done", Status::Failed, mark(&said.done_failed, &[("step", &step)]), rerun));
    } else if self.ask.dry_run {
      (self.say)(&Line::new("done", Status::Planned, mark(&said.done_planned, &[("count", &count)]), ""));
    } else {
      (self.say)(&Line::new("done", Status::Ok, mark(&said.done, &[("count", &count)]), ""));
    }

    self.outcome()
  }

  // One checkout fetched and moved forward to its target; the target's commit, or none where the line failed.
  fn move_checkout(
    &mut self,
    index: &Path,
    presets: &PresetsFile,
    name: &str,
    unit: bool,
    nightly: bool,
    rerun: &str,
  ) -> Option<String> {
    let said = &INSTALL.upgrade;
    let checkout = Self::checkout_of(index, presets, name);
    let step = format!("checkout:{name}");
    let path = checkout.display().to_string();

    // From a channel, a unit's target is the commit the channel's manifest names, unpacked in place of the one
    // held; a repository the install only checks out, which the channel packs no artifact of, moves by git.
    if let Some(channel) = self.ask.artifacts.clone().filter(|_| unit) {
      return self.move_artifact(&channel, name, &checkout, &step, rerun);
    }

    if !checkout.join(".git").exists() {
      self.line(
        step,
        Status::Failed,
        mark(&said.checkout_absent, &[("name", name), ("path", &path)]),
        rerun,
      );
      return None;
    }

    if !self.ask.dry_run {
      let fetched = self.machine.fetch(&checkout);

      if !fetched.ok() {
        let target = if nightly { "origin" } else { "its tags" };

        self.line(
          step,
          Status::Failed,
          mark(
            &said.checkout_failed,
            &[("name", name), ("target", target), ("said", fetched.said.trim())],
          ),
          rerun,
        );
        return None;
      }
    }

    if self.machine.has_changes(&checkout) {
      self.line(
        step,
        Status::Failed,
        mark(&said.checkout_dirty, &[("name", name), ("path", &path)]),
        rerun,
      );
      return None;
    }

    let unit = Unit {
      name: name.to_owned(),
      testbed: Repository::read(&checkout).ok().map(|repository| repository.declaration),
      checkout: checkout.clone(),
      declaration: InstallDeclaration::default(),
    };
    let main = unit.main();
    let branch = self.machine.branch(&checkout);
    let target = if nightly {
      if let Some(branch) = branch.as_deref().filter(|branch| *branch != main) {
        self.line(
          step,
          Status::Failed,
          mark(&said.checkout_branch, &[("name", name), ("branch", branch), ("main", &main)]),
          rerun,
        );
        return None;
      }

      let Some(commit) = self.machine.main_head(&checkout, &main) else {
        self.line(
          step,
          Status::Failed,
          mark(
            &said.checkout_failed,
            &[("name", name), ("target", &format!("origin/{main}")), ("said", "it does not resolve")],
          ),
          rerun,
        );
        return None;
      };

      Target {
        commit,
        named: mark(&said.nightly, &[("main", &main)]),
      }
    } else {
      let newest = self
        .machine
        .tags(&checkout)
        .into_iter()
        .filter_map(|tag| release_of_tag(&tag).map(|version| (version, tag)))
        .max();
      let Some((_, tag)) = newest else {
        self.line(step, Status::Failed, mark(&said.checkout_no_release, &[("name", name)]), rerun);
        return None;
      };
      let Some(commit) = self.machine.commit_of(&checkout, &tag) else {
        self.line(
          step,
          Status::Failed,
          mark(
            &said.checkout_failed,
            &[("name", name), ("target", &tag), ("said", "it does not resolve")],
          ),
          rerun,
        );
        return None;
      };

      Target {
        commit,
        named: mark(&said.release, &[("tag", &tag)]),
      }
    };
    let current = self.machine.commit_of(&checkout, "HEAD").unwrap_or_default();
    let at = [("name", name), ("target", target.named.as_str()), ("commit", target.commit.as_str())];

    // Already there, on the branch the target asks for where it asks for one.
    if current == target.commit && (!nightly || branch.is_some()) {
      self.line(step, Status::Ok, mark(&said.checkout_stands, &at), "");
      return Some(target.commit);
    }

    if self.ask.dry_run {
      let from = if current.is_empty() { "nothing" } else { current.as_str() };

      self.line(
        step,
        Status::Planned,
        mark(
          &said.checkout_planned,
          &[("name", name), ("from", from), ("target", &target.named), ("commit", &target.commit)],
        ),
        "",
      );
      return Some(target.commit);
    }

    let moved = if nightly {
      let onto = if branch.is_none() {
        self.machine.check_out(&checkout, &main)
      } else {
        Ran {
          code: 0,
          said: String::new(),
        }
      };

      if onto.ok() {
        let forward = self.machine.fast_forward(&checkout, &main);

        if !forward.ok() {
          self.line(
            step,
            Status::Failed,
            mark(
              &said.checkout_diverged,
              &[("name", name), ("main", &main), ("said", forward.said.trim())],
            ),
            rerun,
          );
          return None;
        }
      }

      onto
    } else {
      self.machine.check_out(&checkout, &target.commit)
    };

    if !moved.ok() || self.machine.commit_of(&checkout, "HEAD").as_deref() != Some(target.commit.as_str()) {
      self.line(
        step,
        Status::Failed,
        mark(
          &said.checkout_failed,
          &[("name", name), ("target", &target.named), ("said", moved.said.trim())],
        ),
        rerun,
      );
      return None;
    }

    self.line(step, Status::Ok, mark(&said.checkout_moved, &at), "");
    Some(target.commit)
  }

  // One repository's artifact moved to the channel's: the commit its manifest names, the archive fetched and
  // unpacked in place of the one held where the commit differs.
  fn move_artifact(
    &mut self,
    channel: &str,
    name: &str,
    folder: &Path,
    step: &str,
    rerun: &str,
  ) -> Option<String> {
    let said = &INSTALL.upgrade;
    let manifest = self.machine.channel_file(channel, &format!("{name}.json")).and_then(|bytes| {
      let read = serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|why| why.to_string())?;

      Ok((bytes, read))
    });
    let (manifest_bytes, manifest) = match manifest {
      Ok(manifest) => manifest,
      Err(why) => {
        self.line(
          step,
          Status::Failed,
          mark(&said.checkout_failed, &[("name", name), ("target", channel), ("said", &why)]),
          rerun,
        );
        return None;
      }
    };
    let commit = manifest["commit"].as_str().unwrap_or_default().to_owned();
    let version = manifest["version"].as_str().unwrap_or_default().to_owned();
    let held = super::artifact_of(folder).map(|(_, commit)| commit).unwrap_or_default();
    let at = [("name", name), ("target", version.as_str()), ("commit", commit.as_str())];
    // The same commit packed again, a runtime or a build step changed, is told apart by the archive's digest.
    let held_digest = std::fs::read_to_string(folder.join(super::ARTIFACT_MARK))
      .ok()
      .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
      .and_then(|mark| mark["sha256"].as_str().map(str::to_owned))
      .unwrap_or_default();

    if held == commit && held_digest == manifest["sha256"].as_str().unwrap_or_default() {
      if !self.ask.dry_run
        && let Err(why) = self.keep_manifest(folder, &manifest_bytes)
      {
        self.line(
          step,
          Status::Failed,
          mark(&said.checkout_failed, &[("name", name), ("target", &version), ("said", &why)]),
          rerun,
        );
        return None;
      }

      self.line(step, Status::Ok, mark(&said.checkout_stands, &at), "");
      return Some(commit);
    }

    if self.ask.dry_run {
      let from = if held.is_empty() { "nothing" } else { held.as_str() };

      self.line(
        step,
        Status::Planned,
        mark(
          &said.checkout_planned,
          &[("name", name), ("from", from), ("target", &version), ("commit", &commit)],
        ),
        "",
      );
      return Some(commit);
    }

    match self.unpacked(channel, name, folder) {
      Ok(()) => {
        self.line(step, Status::Ok, mark(&said.checkout_moved, &at), "");
        Some(commit)
      }
      Err(why) => {
        self.line(
          step,
          Status::Failed,
          mark(&said.checkout_failed, &[("name", name), ("target", &version), ("said", &why)]),
          rerun,
        );
        None
      }
    }
  }

  // The repositories this machine deploys, in the install's order, each with its target. A declaration this
  // testbed cannot read, one a newer testbed wrote, ends the list there rather than passing as one that deploys
  // nothing.
  fn put_list(&mut self, moving: &Moving<'_>) -> Vec<(Unit, String)> {
    let mut units = Vec::new();

    for name in &moving.resolved.units {
      let checkout = Self::checkout_of(moving.index, moving.presets, name);
      let testbed = if checkout.join("testbed.toml").exists() {
        match Repository::read(&checkout) {
          Ok(repository) => Some(repository.declaration),
          Err(why) => {
            self.line(
              format!("deploy:{name}"),
              Status::Failed,
              mark(&INSTALL.detail.testbed_unread, &[("name", name), ("why", &why.0)]),
              moving.rerun,
            );
            break;
          }
        }
      } else {
        None
      };
      let Some(commit) = moving.targets.get(name) else { continue };
      let unit = Unit {
        name: name.clone(),
        testbed,
        checkout,
        declaration: InstallDeclaration::default(),
      };

      units.push((unit, commit.clone()));
    }

    units
  }

  // Every repository put live in rounds, those never live and ready for it taken in among them; how many.
  fn put_targets(
    &mut self,
    moving: &Moving<'_>,
    filling: &mut Filling,
    at_target: &[String],
    mut taken: BTreeSet<String>,
  ) -> usize {
    let standing = |name: &str| at_target.iter().any(|one| one == name);
    let message = mark(
      &INSTALL.upgrade.message,
      &[(
        "target",
        if moving.nightly {
          &INSTALL.upgrade.message_nightly
        } else {
          &INSTALL.upgrade.message_release
        },
      )],
    );
    let list = self.put_list(moving);
    let mut intake = self.prepare_intake(moving, &taken);

    // A preparation that failed deploys none of them.
    if intake.is_none() && !self.ask.dry_run {
      taken.clear();
    }

    let owing: Vec<&Unit> = list.iter().map(|(unit, _)| unit).collect();
    let mut passed: Vec<String> = Vec::new();

    self.put_in_rounds(list.len(), &owing, moving.rerun, &mut |run, at| {
      let (unit, commit) = &list[at];
      let first = taken.contains(&unit.name);

      if let Some(intake) = &mut intake {
        intake.settle(run);
      }

      let ran = run.after_ran;
      let ((put, done), failed) = run.keeping_back(|run| {
        let put = run.redeploy(unit, commit, &message, moving.rerun, first);
        let done = put != Put::Failed
          && intake.as_ref().is_none_or(|intake| intake.after(run, moving.index, &unit.name));

        (put, done)
      });

      if put != Put::Failed {
        passed.push(unit.name.clone());
        run.fill_waiting(moving.index, filling, moving.rerun);
        run.restart_due(filling, |name| passed.iter().any(|one| one == name), |name| !standing(name));
      }

      Tried {
        done,
        went: put == Put::Went,
        finished: done && run.after_ran > ran,
        failed,
      }
    });

    if let Some(intake) = &mut intake {
      intake.finish(self);
    }

    list.len()
  }

  // One installed repository put live at the commit; `first` for one never live that is taken in now.
  fn redeploy(&mut self, unit: &Unit, commit: &str, message: &str, rerun: &str, first: bool) -> Put {
    let said = &INSTALL.upgrade;
    let step = format!("deploy:{}", unit.name);
    let at = [("name", unit.name.as_str()), ("commit", commit)];

    if unit.deploy_tree(&self.ask).is_none() {
      self.line(step, Status::Ok, mark(&INSTALL.detail.deploy_none, &[("name", &unit.name)]), "");
      return Put::Stood;
    }

    // A repository added but never live, one lacking a value or a program, is the install's to finish.
    if !unit.deployed(&self.ask) && !first {
      self.line(step, Status::Ok, mark(&said.not_live_yet, &[("name", &unit.name)]), "");
      return Put::Stood;
    }

    if unit.stands_at(&self.ask, commit) {
      self.line(step, Status::Ok, mark(&said.deploy_live, &at), "");
      return Put::Stood;
    }

    if self.ask.dry_run {
      self.line(step, Status::Planned, mark(&said.deploy_planned, &at), "");
      return Put::Went;
    }

    if let Err(why) = self.make_data_root(unit) {
      let detail = mark(&said.deploy_failed, &[("name", &unit.name), ("commit", commit), ("said", &why)]);

      self.line(step, Status::Failed, detail, rerun);
      return Put::Failed;
    }

    let (ran, deployment) = match super::artifact_of(&unit.checkout) {
      Some((archive, _)) => (self.machine.deploy_artifact(&archive, message), None),
      None => self.machine.deploy(&unit.checkout, commit, message),
    };

    if ran.ok() && unit.stands_at(&self.ask, commit) {
      self.line(step, Status::Ok, mark(&said.deploy_done, &at), "");
      return Put::Went;
    }

    let why = self.deploy_said(unit, commit, &ran, unit.live_commit(&self.ask));
    let next =
      deployment.map_or_else(|| rerun.to_owned(), |unit| mark(&INSTALL.next.journal, &[("unit", &unit)]));

    self.line(
      step,
      Status::Failed,
      mark(&said.deploy_failed, &[("name", &unit.name), ("commit", commit), ("said", &why)]),
      next,
    );
    Put::Failed
  }
}
