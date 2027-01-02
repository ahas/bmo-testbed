//! The stages of a deployment from the release layout on, one method each, run in their order under the turns
//! the run holds (docs/deploy.md, 「What the deploy run does, in order」).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_client::{DeploymentHold, DeploymentUrgent};
use bmo_testbed_core::declaration::Phase;
use bmo_testbed_core::events::Event;
use bmo_testbed_core::owed::OWED_FILE;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::deploy_steps::DeployStep as OwnStep;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::turn::Env;
use bmo_testbed_core::verb::data_root_of;
use bmo_testbed_record::{GatePass, Record, say_unwritten};
use serde_json::json;

use super::slow_check::{CheckTime, tell_slow_check};
use super::{
  Ahead, BuildFallback, BuiltAhead, Gate, GateAsk, GateFooting, GateOutcome, LaidUnits, Laying, StepAsk,
  SuitePassed, gate_ground, gate_left_out_before, gate_passed, iso, listed, major_change, none_earlier,
  passed_suite, pinned_layer, suite_left_out, unit_files,
};
use crate::adopt::{Adopting, adopt};
use crate::backup::{BackupPlan, BackupTaken, take_backup};
use crate::console::probe;
use crate::expansion::expansion_tree;
use crate::going_back::held_after;
use crate::hold::{HoldTeller, HoldWatch};
use crate::line::{DeployTicket, FirstMark, LineHeld, urgent_left};
use crate::others::{Failed, Judging, Others};
use crate::progress::{Outcome, Part, Stage};
use crate::release::{Preparing, flip, live_release, logged_before, prepare, release_dir};
use crate::remove::remove_tree;
use crate::restart_turn::Restarting;
use crate::rollback::{BootFailure, with_waited};
use crate::run::shell_words;
use crate::tree::{
  DeployRecord, UnitLink, UnitMark, UnitRelink, backup_name, backup_stamp, base_name, binary_restarts,
  bot_unit, link_units, marked_units, outside_relinks, placed_units, relink_units, retired_units,
  set_aside_plain_units, short, timer_service, unit_links, units_to_link, write_deploy_record,
};
use crate::unit::{BACKUP_SLICE, first_chars, move_to_cgroup, own_cgroup, upload_unit_name};

/// What was judged of the commit before the stages run.
pub(super) struct Judged<'a> {
  pub(super) release: &'a Path,
  pub(super) links: &'a [UnitLink],
  pub(super) relinks: &'a [UnitRelink],
  /// Whether a rollback takes the release as it stands.
  pub(super) whole: bool,
  /// Whether the run carries on the one whose unit it stands in, which holds the turns already.
  pub(super) carried: bool,
  pub(super) early: Option<Early>,
}

/// The gate started ahead of the deployment's turn, over the range from `since`.
pub(super) struct Early {
  pub(super) ahead: Box<dyn Ahead>,
  pub(super) since: Option<String>,
  /// It failed before the seat came, so the run holds none and ends on that failure.
  pub(super) left: bool,
}

// The commit's units as their marks name them, once linked.
struct Linked {
  files: Vec<String>,
  restarted: Vec<String>,
  bound: Vec<String>,
  timers: Vec<String>,
  retired: Vec<String>,
  linked_now: Vec<String>,
}

// The `bot` service, where the commit marks one, and the units bound to a binary with their files.
struct Service {
  bot: Option<String>,
  bound: Vec<(String, String)>,
}

impl Laying<'_> {
  // The line is given up once the release is built, so the next deployment's gate may begin while this one
  // restarts.
  pub(super) async fn lay_down(
    &self,
    gate: &dyn Gate,
    line: Option<LineHeld>,
    judged: &Judged<'_>,
    env: &Env,
  ) -> Result<(), u8> {
    let &Judged {
      release,
      links,
      relinks,
      whole,
      carried,
      ref early,
    } = judged;

    self.adopt_stage()?;

    let live = live_release(&self.places.deploy_dir);
    // A gate's suite runs in this process, and its fence moves the process into a scope of its own; where it
    // stood before the gate is captured, so it is put back there once the gate answers and everything it says
    // afterwards, a failed stage's line with it, is read from the deployment unit's journal.
    let unit_cgroup = self.ask.unit.is_some().then(own_cgroup).flatten();
    let flaky = self.gate_stage(gate, early.as_ref(), unit_cgroup.as_deref())?;

    self.dependents_stage(gate, unit_cgroup.as_deref())?;
    self.settings_stage()?;

    let backup = self.backup_stage()?;
    let changed = self.release_stage(gate, release, live.as_deref(), whole)?;

    drop(line);
    self.wait_built_ahead(gate).await;

    // The holds are waited on past the line, so other repositories' deployments go by meanwhile, and asked again
    // once the steps before the flip have run.
    let repository = self.repo.name();
    let mut holds = HoldWatch::new(
      &repository,
      &self.ask.checkouts,
      self.env,
      self.ask.hold_pace,
      self.urgent.borrow().is_some(),
    );

    // A run carried inside its own root's running deployment would wait on its parent.
    let mut restarting = Restarting::new(self.ask.restart.as_ref().filter(|_| !carried));
    let ticket = || DeployTicket {
      follow: self.ask.follow,
      ..DeployTicket::asked(&self.repo.name(), &self.commit, self.ask.unit.as_deref())
    };

    restarting.wait(&mut holds, self, &ticket).await;
    self.before_flip_stage(release)?;
    restarting.wait(&mut holds, self, &ticket).await;

    let record = self.record_stage(&backup)?;

    self.flip_stage(release, links, relinks)?;

    let linked = self.link_stage()?;
    let service = self.restart_stage(&linked, &changed, release, &record).await?;

    self.retire_stage(&linked.retired);
    self.after_stage(&service, release, &record, env).await?;
    drop(restarting);
    self.prune_stage(release, live);
    self.placed_stage(gate, &linked.files, release);
    self.finish_stage(&backup, &flaky);
    Ok(())
  }

  // The gate of this machine where the last try still broke and the placement order, which leaves this machine
  // out, has it as the last resort; said on a line.
  fn gate_here<'gate>(
    &self,
    gate: &'gate dyn Gate,
    passed: &GateOutcome,
    tries: usize,
  ) -> Option<&'gate dyn Gate> {
    let here =
      (passed.broken && gate.build_fallback() == BuildFallback::NextThenHere).then(|| gate.here())??;
    let values = [("said", &*passed.reason), ("tries", &tries.to_string())];

    self.say(&fill_marks(&DEPLOY.run.gate_comes_here, &values));
    Some(here)
  }

  // The settings files the commit declares and the machine lacks, written ahead of the backup, which holds them.
  fn settings_stage(&self) -> Result<(), u8> {
    let failed = |why: String| self.failed(Stage::Check, why, Outcome::Failed);
    let said = self.settings(&self.repo.name(), &self.places.deploy_dir, true).map_err(failed)?;

    if !said.refused.is_empty() {
      return Err(failed(said.refused.join("; ")));
    }

    self.warn_once(said.warnings);

    for file in &said.written {
      let file = file.display().to_string();

      self.say(&fill_marks(&DEPLOY.run.settings_written, &[("file", &file)]));
    }

    self.wrote.set(!said.written.is_empty());
    Ok(())
  }

  // The deploy tree still a directory, taken into the release layout first.
  fn adopt_stage(&self) -> Result<(), u8> {
    let said = &DEPLOY.run;
    let places = &self.places;
    let source = &self.places.source;

    let git = |args: &[&str], cwd: &Path| self.git(args, cwd);
    let stamp = crate::run::stamp_for_name(self.hands.now_ms());
    let preparing = |at: &str| {
      prepare(
        &Preparing {
          source,
          deploy_dir: &places.deploy_dir,
          commit: at,
          data_root: &places.data_root,
        },
        &git,
        // An adopted release runs no build step, so the test setup lays what it runs on.
        &|release| {
          self.set_up(release)?;
          self.set_up_test_tree(&self.repo.declaration.test.setup, release)
        },
        &|line| self.say(line),
      )
      .map(|prepared| prepared.release)
    };
    let adopted = adopt(
      &Adopting {
        source,
        deploy_dir: &places.deploy_dir,
        data_root: &places.data_root,
        stamp: &stamp,
      },
      &git,
      &preparing,
      &|line| self.say(line),
    );

    match adopted {
      Ok(Some(adopted)) => self.say(&fill_marks(
        &said.adopted,
        &[
          ("dir", &places.deploy_dir.to_string_lossy()),
          ("release", &adopted.release.to_string_lossy()),
          ("retired", &adopted.retired.to_string_lossy()),
        ],
      )),
      Ok(None) => {}
      Err(why) => {
        return Err(self.failed(
          Stage::Check,
          fill_marks(&said.adopt_failed, &[("why", &why)]),
          Outcome::Failed,
        ));
      }
    }

    Ok(())
  }

  // 3. The gate, which a rollback leaves out: its release went live once already.
  // What the gate run ahead of the turn came to, where it stands for the gate this run would ask: a failure
  // that already left the line as it is, anything else over the same heads and a range no shorter.
  fn taken_ahead(&self, early: &Early, heads: &[String], since: Option<&str>) -> Option<GateOutcome> {
    let outcome = early.ahead.outcome().filter(|outcome| !outcome.broken)?;
    let sorted = |heads: &[String]| {
      let mut heads = heads.to_vec();

      heads.sort();
      heads.dedup();
      heads
    };
    let covers = early.since.as_deref() == since
      || early
        .since
        .as_deref()
        .zip(since)
        .is_some_and(|(earlier, later)| self.carries(later, earlier));
    let same = outcome.footing.as_ref().is_some_and(|footing| sorted(&footing.heads) == sorted(heads));

    (early.left || same && covers).then_some(outcome)
  }

  // Whether this run judges its commit, which is when the gate may build ahead of the release.
  fn judges(&self) -> bool {
    self.ask.rollback.is_none() && !self.ask.no_check && self.repo.declaration.deploy.gate
  }

  // What the gate builds ahead waited for, so the release goes live with it standing. An urgent run looks once,
  // which starts what a sibling moved since the gate asks for, and goes on.
  async fn wait_built_ahead(&self, gate: &dyn Gate) {
    if !self.judges() {
      return;
    }

    let said = &DEPLOY.run;
    let numbers = &DEPLOY.numbers;
    let tree = expansion_tree(&self.places.deploy_dir, &self.places.source);
    let poll = self
      .ask
      .build_ahead_poll
      .unwrap_or(Duration::from_secs(numbers.build_ahead_poll_seconds));
    let began = self.hands.now_ms();
    let mut waiting = false;

    loop {
      match gate.build_ahead(&tree, &self.commit) {
        None | Some(BuiltAhead::Ready) => return,
        Some(BuiltAhead::Failed(why)) => {
          return self.warn(fill_marks(&said.build_ahead_failed, &[("why", &why)]));
        }
        Some(BuiltAhead::Going) => {}
      }

      // The mark is left for the hold's watch to take, which records it and says it.
      if self.urgent.borrow().is_some() || self.urgent_mark().is_some() {
        return;
      }

      let waited = u64::try_from(self.hands.now_ms().saturating_sub(began)).unwrap_or_default() / 1000;

      if waited >= numbers.build_ahead_wait_seconds {
        let seconds = numbers.build_ahead_wait_seconds.to_string();

        return self.warn(fill_marks(&said.build_ahead_late, &[("seconds", &seconds)]));
      }

      if !waiting {
        self.say(&said.build_ahead_waiting);
        waiting = true;
      }

      tokio::time::sleep(poll).await;
    }
  }

  fn gate_stage(
    &self,
    gate: &dyn Gate,
    early: Option<&Early>,
    unit_cgroup: Option<&str>,
  ) -> Result<Vec<(String, String)>, u8> {
    let said = &DEPLOY.run;
    let ask = self.ask;
    let repo = &self.repo;
    let source = &self.places.source;
    let commit = self.commit.clone();
    let shown = short(&self.commit);
    let rolling = self.ask.rollback.is_some();

    if !rolling {
      self.stage(Stage::Check);
    }

    let mut flaky = Vec::new();

    if rolling {
    } else if ask.no_check || !repo.declaration.deploy.gate {
      self.say(&said.gate_left_out);
    } else {
      let began = self.hands.now_ms();
      // The gate on this machine reads the commit's committed trees, never the checkout's working tree: the
      // build tree put at the commit with its outside and sibling trees laid at their committed heads, set up by
      // the steps the commit declares so a fresh tree holds the packages its check needs (docs/deploy.md, 「What
      // the deploy run does, in order」).
      let tree = self.put_commit_tree(true).and_then(|(tree, mut laid)| {
        laid.extend(self.lay_committed_siblings(&tree)?);
        let heads: Vec<String> = laid.into_iter().map(|tree| tree.commit).collect();

        // Begun beside the gate; what it answers is read before the flip.
        gate.build_ahead(&tree, &commit);
        self.set_up_test_tree(&repo.declaration.test.setup, &tree).map(|()| (tree, heads))
      });
      let (tree, heads) = match tree {
        Ok(tree) => tree,
        Err(why) => {
          return Err(self.failed(
            Stage::Check,
            fill_marks(&said.gate_failed, &[("commit", &shown), ("reason", &why)]),
            Outcome::Stopped,
          ));
        }
      };

      let since = self.previous.as_ref().and_then(|previous| self.gate_since(&previous.commit, &commit));
      // A passed run of the whole suite on the commit, in this machine's own record, leaves the gate's suite
      // out; the gate asks its own machine's record where it stands elsewhere.
      let passed_here = ask
        .record
        .as_deref()
        .and_then(|data_root| passed_suite(data_root, &repo.name(), &commit));

      if let Some(found) = &passed_here {
        self.say(&suite_left_out(&SuitePassed {
          run: found.clone(),
          machine: None,
        }));
      }

      // An earlier pass on the footing the gate finds leaves it out whole; this machine's record holds it, wherever
      // the gate ran.
      let ground_of = |footing: &GateFooting| gate_ground(&repo.name(), &commit, since.as_deref(), footing);
      let earlier = |footing: &GateFooting| {
        ask
          .record
          .as_deref()
          .and_then(|data_root| gate_passed(data_root, &ground_of(footing), self.hands.now_ms()))
      };

      let timed = RefCell::new(CheckTime::default());
      let mut early = early;
      // The gate is asked again while the connection to its machine breaks under it, every try's steps written.
      let mut asked = |gate: &dyn Gate| {
        let ran_ahead = early.take().and_then(|early| self.taken_ahead(early, &heads, since.as_deref()));
        let passed = ran_ahead.unwrap_or_else(|| {
          gate.pass(&GateAsk {
            root: source,
            tree: &tree,
            commit: &commit,
            since: since.as_deref(),
            suite: passed_here.is_none(),
            heads: &heads,
            declaration: &repo.declaration,
            earlier: &earlier,
          })
        });

        if let Some(cgroup) = unit_cgroup {
          let _ = move_to_cgroup(cgroup);
        }

        for step in &passed.steps {
          self.step_done(&step.name, None, step.code, step.waited_seconds, step.ran_seconds);
        }

        let mut timed = timed.borrow_mut();

        timed.stepped_seconds +=
          passed.steps.iter().map(|step| step.waited_seconds + step.ran_seconds).sum::<f64>();
        timed.parts.extend(passed.parts.iter().cloned());

        passed
      };
      let (mut passed, tries) =
        self.tried(&said.gate_work, || asked(gate), |passed| passed.broken.then(|| passed.reason.clone()));

      if let Some(here) = self.gate_here(gate, &passed, tries) {
        passed = asked(here);
      }

      let mut timed = timed.into_inner();

      timed.whole_seconds = (self.hands.now_ms() - began) as f64 / 1000.0;

      if let Some(found) = &passed.suite_passed {
        self.say(&suite_left_out(found));
      }

      if let Some(earlier) = &passed.earlier {
        self.say(&gate_left_out_before(earlier));
      } else if let (true, Some(footing), Some(data_root)) = (passed.passed, &passed.footing, &ask.record) {
        let pass = GatePass {
          ground: ground_of(footing),
          machine: footing.machine.clone(),
          at: self.hands.now_ms(),
        };

        if let Err(why) = Record::open(data_root).and_then(|mut record| record.write_gate_pass(&pass)) {
          say_unwritten(&why);
        }
      }

      if !passed.passed {
        if passed.broken {
          ask.lost.happened.store(true, std::sync::atomic::Ordering::Relaxed);
        }

        let reason = if passed.broken {
          fill_marks(&said.connection_lost, &[("said", &passed.reason), ("tries", &tries.to_string())])
        } else {
          passed.reason
        };

        let code = self.failed(
          Stage::Check,
          fill_marks(&said.gate_failed, &[("commit", &shown), ("reason", &reason)]),
          Outcome::Stopped,
        );

        tell_slow_check(ask.slow_hook.as_ref(), &commit, &timed);
        return Err(code);
      }

      tell_slow_check(ask.slow_hook.as_ref(), &commit, &timed);

      for (test, unit) in &passed.flaky {
        self.say(&fill_marks(&said.flaky, &[("test", test), ("unit", unit)]));
      }

      flaky = passed.flaky;
    }

    Ok(flaky)
  }

  // The repositories that build on this one, at a major change.
  fn dependents_stage(&self, gate: &dyn Gate, unit_cgroup: Option<&str>) -> Result<(), u8> {
    let said = &DEPLOY.run;
    let repo = &self.repo;
    let places = &self.places;
    let source = &self.places.source;
    let commit = self.commit.clone();
    let shown = short(&self.commit);
    let rolling = self.ask.rollback.is_some();

    // A major change runs the suites of the repositories that build on this one, before anything changes.
    let previous_version =
      self.previous.as_ref().map(|previous| previous.version.clone()).unwrap_or_default();

    if !rolling && major_change(&self.version, &previous_version) {
      self.say(&fill_marks(&said.major, &[("version", &self.version), ("previous", &previous_version)]));

      let passed = gate.dependents(&GateAsk {
        root: source,
        tree: &expansion_tree(&places.deploy_dir, &places.source),
        commit: &commit,
        since: self.previous.as_ref().map(|previous| previous.commit.as_str()),
        suite: true,
        heads: &[],
        declaration: &repo.declaration,
        earlier: &none_earlier,
      });

      if let Some(cgroup) = unit_cgroup {
        let _ = move_to_cgroup(cgroup);
      }

      for step in &passed.steps {
        self.step_done(&step.name, None, step.code, step.waited_seconds, step.ran_seconds);
      }

      if !passed.passed {
        return Err(self.failed(
          Stage::Check,
          fill_marks(&said.gate_failed, &[("commit", &shown), ("reason", &passed.reason)]),
          Outcome::Stopped,
        ));
      }
    }

    Ok(())
  }

  // 4. The backup, before anything changes.
  fn backup_stage(&self) -> Result<String, u8> {
    let said = &DEPLOY.run;
    let repo = &self.repo;
    let places = &self.places;
    let source = &self.places.source;

    self.stage(Stage::Backup);

    let backup = match (&places.backup_dir, &repo.declaration.deploy.backup) {
      (Some(backups), Some(declared)) => {
        let taken: Vec<String> = std::fs::read_dir(backups)
          .map(|entries| {
            entries
              .flatten()
              .map(|entry| entry.file_name().to_string_lossy().into_owned())
              .collect()
          })
          .unwrap_or_default();
        let name = declared.name.clone().unwrap_or_else(|| repo.name());
        let Some(file) = backup_name(&name, &backup_stamp(chrono::Local::now()), &taken) else {
          return Err(self.failed(Stage::Backup, said.backup_unnamed.clone(), Outcome::Failed));
        };
        let plan = BackupPlan {
          data_root: &places.data_root,
          backup_dir: backups,
          name: &file,
          snapshot: declared.snapshot.as_deref(),
          verify: declared.verify.as_deref(),
          exclude: &declared.exclude,
          cwd: source,
        };
        let remove = |path: &Path| {
          if let Err(why) = remove_tree(path, &places.data_root) {
            self.warn(why);
          }
        };
        let timed = |part: Part, seconds: f64, done: bool| {
          let step = match part {
            Part::Snapshot => OwnStep::BackupSnapshot,
            Part::Pack => OwnStep::BackupPack,
            Part::Check => OwnStep::BackupCheck,
          };

          self.step_done(step.name(), Some(part), i64::from(!done), 0.0, seconds);
        };

        match take_backup(&plan, &remove, &timed) {
          BackupTaken::Taken {
            path,
            bytes,
            warnings,
            ..
          } => {
            if !warnings.is_empty() {
              self.say(&warnings);
            }

            self.say(&fill_marks(
              &said.backup_taken,
              &[("path", &path.to_string_lossy()), ("bytes", &bytes.to_string())],
            ));
            file
          }
          BackupTaken::Failed { failure, left, .. } => {
            return Err(self.failed(
              Stage::Backup,
              fill_marks(&said.backup_failed, &[("failure", &failure), ("left", left.said())]),
              Outcome::Failed,
            ));
          }
        }
      }
      _ => {
        self.say(&said.backup_none);
        String::new()
      }
    };

    Ok(backup)
  }

  // 5. The release, the releases pruned first; a rollback prunes none, and takes a whole release as it stands.
  fn release_stage(
    &self,
    gate: &dyn Gate,
    release: &Path,
    live: Option<&Path>,
    whole: bool,
  ) -> Result<Vec<String>, u8> {
    let said = &DEPLOY.run;
    let places = &self.places;
    let source = &self.places.source;
    let commit = self.commit.clone();
    let shown = short(&self.commit);
    let rolling = self.ask.rollback.is_some();

    let log_path = places.log.clone();
    let git = |args: &[&str], cwd: &Path| self.git(args, cwd);

    let before = self.previous.as_ref().and_then(|previous| {
      std::fs::read_to_string(&log_path)
        .ok()
        .and_then(|log| logged_before(&log, &previous.commit))
    });

    let changed = if whole {
      self.say(&fill_marks(
        &DEPLOY.going_back.whole,
        &[("commit", &shown), ("release", &release.to_string_lossy())],
      ));
      Vec::new()
    } else {
      self.stage(Stage::Tree);

      if rolling {
        self.say(&fill_marks(
          &DEPLOY.going_back.rebuilt,
          &[("commit", &shown), ("release", &release.to_string_lossy())],
        ));
      } else {
        self.prune_releases(
          [
            Some(release.to_path_buf()),
            live.map(Path::to_path_buf),
            before.map(|commit| release_dir(&places.deploy_dir, &commit)),
          ]
          .into_iter()
          .flatten()
          .collect(),
        );
      }

      if let Err(why) = prepare(
        &Preparing {
          source,
          deploy_dir: &places.deploy_dir,
          commit: &commit,
          data_root: &places.data_root,
        },
        &git,
        &|release| self.set_up(release),
        &|line| self.say(line),
      ) {
        return Err(self.failed(
          Stage::Tree,
          fill_marks(&said.prepare_failed, &[("commit", &shown), ("why", &why)]),
          Outcome::Failed,
        ));
      }

      self.say(&fill_marks(&said.prepared, &[("release", &release.to_string_lossy())]));

      // 6. The build.
      self.stage(Stage::Build);

      match self.build(gate, release, live) {
        Ok(changed) => changed,
        Err(why) => return Err(self.failed(Stage::Build, why, Outcome::Failed)),
      }
    };

    Ok(changed)
  }

  // 7. The steps before the flip.
  fn before_flip_stage(&self, release: &Path) -> Result<(), u8> {
    let said = &DEPLOY.run;
    let repo = &self.repo;

    self.stage(Stage::Before);

    for step in repo.declaration.deploy.steps.iter().filter(|step| step.phase == Phase::BeforeFlip) {
      let ran = self.declared_step(step, release);

      if ran.code != 0 {
        return Err(self.failed(
          Stage::Before,
          fill_marks(
            &said.before_failed,
            &[("step", &step.id), ("code", &ran.code.to_string()), ("said", &ran.said)],
          ),
          Outcome::Failed,
        ));
      }
    }

    Ok(())
  }

  // 8. The record, written just before the flip.
  fn record_stage(&self, backup: &str) -> Result<DeployRecord, u8> {
    let said = &DEPLOY.run;
    let ask = self.ask;
    let places = &self.places;
    let commit = self.commit.clone();

    let record_path = places.record.clone();
    let log_path = places.log.clone();

    let message = self.ask.message.clone().unwrap_or_else(|| self.subject.clone());
    let record = DeployRecord {
      repository: self.repo.name(),
      commit: commit.clone(),
      subject: self.subject.clone(),
      message,
      version: self.version.clone(),
      at: iso(self.hands.now_ms()),
      backup: backup.to_owned(),
      // A rollback holds what it left from being laid again; the first deployment that goes live after it lifts the
      // hold by writing none.
      rolled_back_from: match (&ask.rollback, &self.previous) {
        (Some(_), Some(previous)) => {
          held_after(previous, &commit, &|later, earlier| self.carries(later, earlier))
        }
        _ => String::new(),
      },
      owed: Vec::new(),
    };
    if let Err(why) = write_deploy_record(&record_path, &record) {
      return Err(self.failed(
        Stage::Restart,
        fill_marks(&said.unrecorded, &[("why", &why.to_string())]),
        Outcome::Failed,
      ));
    }

    let logged = match &ask.rollback {
      Some(asked) => fill_marks(
        &DEPLOY.going_back.logged,
        &[
          (
            "from",
            &short(self.previous.as_ref().map(|previous| previous.commit.as_str()).unwrap_or_default()),
          ),
          ("by", &asked.by),
          ("why", &asked.why),
        ],
      ),
      None => record.subject.clone(),
    };
    let line = format!("{} {} {} {}\n", record.at, record.commit, record.backup, logged);
    let _ = std::fs::OpenOptions::new()
      .create(true)
      .append(true)
      .open(&log_path)
      .and_then(|mut log| std::io::Write::write_all(&mut log, line.as_bytes()));

    self.say(&fill_marks(&said.recorded, &[("path", &record_path.to_string_lossy())]));

    Ok(record)
  }

  // The record as it stood before this run wrote it, for a flip that does not happen.
  fn put_record_back(&self) {
    let record_path = &self.places.record;

    match &self.previous {
      Some(previous) => {
        let _ = write_deploy_record(record_path, previous);
      }
      None => {
        let _ = std::fs::remove_file(record_path);
      }
    }
  }

  // 9. The flip, every link into the deploy tree first confirmed to resolve in the release.
  fn flip_stage(&self, release: &Path, links: &[UnitLink], relinks: &[UnitRelink]) -> Result<(), u8> {
    let said = &DEPLOY.run;
    let places = &self.places;

    let relinked: Vec<&str> = relinks.iter().map(|one| one.name.as_str()).collect();
    let unresolved: Vec<String> = links
      .iter()
      .filter(|link| !relinked.contains(&link.name.as_str()))
      .filter_map(|link| {
        let path = link.target.strip_prefix(&places.deploy_dir).ok()?;

        (!path.as_os_str().is_empty() && !release.join(path).exists()).then(|| link.name.clone())
      })
      .collect();

    if !unresolved.is_empty() {
      self.put_record_back();
      return Err(self.failed(
        Stage::Restart,
        fill_marks(&said.unresolved, &[("links", &unresolved.join(", "))]),
        Outcome::Failed,
      ));
    }

    if let Err(why) = flip(&places.deploy_dir, release) {
      self.put_record_back();
      return Err(self.failed(
        Stage::Restart,
        fill_marks(
          &said.flip_failed,
          &[("release", &release.to_string_lossy()), ("why", &why.to_string())],
        ),
        Outcome::Failed,
      ));
    }

    // What an artifact's release owed is not this one's.
    let _ = std::fs::remove_file(places.deploy_root.join(OWED_FILE));
    self.say(&fill_marks(&said.flipped, &[("release", &release.to_string_lossy())]));

    let dangling = relink_units(&places.unit_dir, &places.deploy_dir, relinks).unwrap_or_default();

    for one in relinks {
      self.say(&fill_marks(&said.relinked, &[("name", &one.name), ("to", &one.to.to_string_lossy())]));
    }

    if !dangling.is_empty() {
      return Err(self.failed(
        Stage::Restart,
        fill_marks(&said.dangling, &[("names", &dangling.join(", "))]),
        Outcome::Failed,
      ));
    }

    Ok(())
  }

  // 10. The units linked, and the service manager reloaded.
  fn link_stage(&self) -> Result<Linked, u8> {
    let said = &DEPLOY.run;
    let repo = &self.repo;
    let places = &self.places;
    let deploy_dir = &self.places.deploy_dir;

    let read = |path: &str| self.read_live(path);

    self.stage(Stage::Restart);

    let files = unit_files(
      &listed(self.git(&["ls-files", "-z"], deploy_dir)),
      repo.declaration.deploy.units.as_deref(),
    );
    let marked = |suffix: &str, mark: UnitMark| marked_units(&files, &read, suffix, mark);
    let bots = marked(".service", UnitMark::Bot);
    let restarted = marked(".service", UnitMark::Restart);
    let bound = marked(".service", UnitMark::Binary);
    let timers = marked(".timer", UnitMark::Timer);
    // A slice is linked alone too: the units placed in it start it.
    let linked_only: Vec<String> = [".service", ".slice"]
      .into_iter()
      .flat_map(|suffix| marked(suffix, UnitMark::Link))
      .collect();
    let declared: Vec<String> = restarted
      .iter()
      .chain(&bound)
      .chain(&timers)
      .cloned()
      .chain(timers.iter().map(|timer| timer_service(timer)))
      .chain(linked_only.iter().cloned())
      .chain(bots.iter().cloned())
      .collect();

    for name in set_aside_plain_units(&places.unit_dir, &declared) {
      self.say(&fill_marks(&said.set_aside, &[("name", &name)]));
    }

    let installed: Vec<String> = std::fs::read_dir(&places.unit_dir)
      .map(|entries| {
        entries
          .flatten()
          .map(|entry| entry.file_name().to_string_lossy().into_owned())
          .collect()
      })
      .unwrap_or_default();
    let retired = retired_units(&files, &read, &installed);
    let installs = units_to_link(&declared, deploy_dir, &installed);

    if let Err(why) = link_units(&places.unit_dir, &installs) {
      return Err(self.failed(
        Stage::Restart,
        fill_marks(&said.link_failed, &[("why", &why.to_string())]),
        Outcome::Failed,
      ));
    }

    for one in &installs {
      self.say(&fill_marks(&said.linked, &[("name", &one.name), ("to", &one.to.to_string_lossy())]));
    }

    let repointed = outside_relinks(&unit_links(&places.unit_dir), &declared, deploy_dir);
    let _ = relink_units(&places.unit_dir, deploy_dir, &repointed);

    for one in &repointed {
      self.say(&fill_marks(&said.relinked, &[("name", &one.name), ("to", &one.to.to_string_lossy())]));
    }

    let linked_now: Vec<String> = installs
      .iter()
      .map(|one| one.name.clone())
      .chain(repointed.iter().map(|one| one.name.clone()))
      .collect();

    self.systemctl(&["daemon-reload"]);

    Ok(Linked {
      files,
      restarted,
      bound,
      timers,
      retired,
      linked_now,
    })
  }

  // A file of the live release, empty where it does not read.
  fn read_live(&self, path: &str) -> String {
    std::fs::read_to_string(self.places.deploy_dir.join(path)).unwrap_or_default()
  }

  // The timers started and the units restarted, the `bot` service last and watched coming up.
  async fn restart_stage(
    &self,
    linked: &Linked,
    changed: &[String],
    release: &Path,
    record: &DeployRecord,
  ) -> Result<Service, u8> {
    let said = &DEPLOY.run;
    let ask = self.ask;
    let places = &self.places;
    let rolling = self.ask.rollback.is_some();
    let deploy_dir = &self.places.deploy_dir;

    let read = |path: &str| self.read_live(path);
    let Linked {
      files,
      restarted,
      bound,
      timers,
      linked_now,
      ..
    } = linked;

    for timer in timers.iter().map(|path| base_name(path)) {
      if !self.systemctl(&["enable", "--now", &timer]).ok {
        self.warn(fill_marks(&said.timer_failed, &[("timer", &timer)]));
      }
    }

    for unit in restarted.iter().map(|path| base_name(path)) {
      self.systemctl(&["enable", &unit]);

      if self.systemctl(&["restart", &unit]).ok {
        self.say(&fill_marks(&said.restarted, &[("unit", &unit)]));
      } else {
        self.warn(fill_marks(&said.restart_failed, &[("unit", &unit)]));
      }
    }

    let bound_units: Vec<(String, String)> =
      bound.iter().map(|path| (base_name(path), read(path))).collect();
    // A rollback moves every unit of the repository together, so none keeps running from the release left, and
    // a file written now is read by any of them.
    let due = if rolling || self.wrote.get() {
      bound_units.iter().map(|(unit, _)| unit.clone()).collect()
    } else {
      binary_restarts(&bound_units, changed, linked_now)
    };

    for (unit, _) in &bound_units {
      self.systemctl(&["enable", unit]);

      if !due.contains(unit) {
        self.say(&fill_marks(&said.left_running, &[("unit", unit)]));
      } else if self.systemctl(&["restart", unit]).ok {
        self.say(&fill_marks(&said.restarted, &[("unit", unit)]));
      } else {
        self.warn(fill_marks(&said.restart_failed, &[("unit", unit)]));
      }
    }

    let bot = places.bot_unit.clone().or_else(|| bot_unit(files, &read));

    match &bot {
      None => {
        self.say(&said.no_bot);

        if let Some(progress) = &self.progress {
          progress.passes_over(&[Stage::StayUp]);
        }
      }
      Some(bot) => {
        if let Some(command) = &ask.before_start {
          if !self.systemctl(&["stop", bot]).ok {
            return Err(self.failed(
              Stage::Restart,
              fill_marks(&said.stop_failed, &[("unit", bot)]),
              Outcome::Failed,
            ));
          }

          self.say(&fill_marks(&said.before_start, &[("command", command)]));

          let ran = self.step(&StepAsk {
            id: said.before_start_step.clone(),
            command: shell_words(command),
            cwd: deploy_dir.clone(),
            lane: None,
            env: Vec::new(),
            build: false,
            stays: None,
          });

          if ran.code != 0 {
            return Err(self.failed(
              Stage::Restart,
              fill_marks(&said.before_start_failed, &[("said", &ran.said), ("unit", bot)]),
              Outcome::Failed,
            ));
          }
        }

        self.systemctl(&["enable", bot]);
        self.systemctl(&["reset-failed", bot]);
        self.restarted_at.set(self.hands.now_ms());

        let verb = if ask.before_start.is_some() { "start" } else { "restart" };

        if !self.systemctl(&[verb, bot]).ok {
          return Err(
            self.boot_failed(BootFailure::RestartRefused, bot, record, release, &bound_units).await,
          );
        }

        if let Some(failure) = self.came_up(bot).await {
          return Err(self.boot_failed(failure, bot, record, release, &bound_units).await);
        }

        self.say(&fill_marks(&said.stayed, &[("unit", bot)]));
      }
    }

    Ok(Service {
      bot,
      bound: bound_units,
    })
  }

  // The units the commit marks as going, once the service has stayed up.
  fn retire_stage(&self, retired: &[String]) {
    let said = &DEPLOY.run;
    let places = &self.places;

    for unit in retired {
      self.systemctl(&["stop", unit]);
      self.systemctl(&["disable", unit]);

      let at = places.unit_dir.join(unit);
      let is_link = std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_symlink());

      if !is_link {
        self.say(&fill_marks(&said.retired_plain, &[("unit", unit)]));
      } else if let Err(why) = std::fs::remove_file(&at) {
        self.warn(fill_marks(&said.unretired, &[("unit", unit), ("why", &why.to_string())]));
      } else {
        self.say(&fill_marks(&said.retired, &[("unit", unit)]));
      }
    }

    if !retired.is_empty() {
      self.systemctl(&["daemon-reload"]);
    }
  }

  // 11. The console face probed, then the steps after the health: either failing by its own fault fails the
  // deployment, which rolls back where a service stands to restart (docs/deploy.md, 「The console probe」,
  // 「A step that fails while another service restarts」, 「Rollback」).
  async fn after_stage(
    &self,
    service: &Service,
    release: &Path,
    record: &DeployRecord,
    env: &Env,
  ) -> Result<(), u8> {
    let said = &DEPLOY.run;
    let ask = self.ask;
    let repo = &self.repo;

    let Service {
      bot,
      bound: bound_units,
    } = service;

    self.stage(Stage::After);

    let run = |line: &[String]| self.hands.run(line, &self.places.source);
    let now_ms = || self.hands.now_ms();
    let say = |line: &str| self.say(line);
    let judging = Judging {
      run: &run,
      now_ms: &now_ms,
      say: &say,
    };
    let mut others = Others::new(
      &self.places.deploy_dir,
      &ask.checkouts,
      self.env,
      &self.places.unit_dir,
      ask.others_pace,
    );

    if let Some(console) = &repo.declaration.deploy.console {
      let pinned = pinned_layer(repo, ask, env);
      let fit = match data_root_of(env) {
        Ok(root) => root.join(&DEPLOY.console.fit_file),
        Err(why) => return Err(self.failed(Stage::After, why, Outcome::Failed)),
      };

      let probed = others
        .retried(&judging, &DEPLOY.run.probe_named, async || {
          probe(&console.reach, release, &fit, &pinned, self.hands.console(), &say).await
        })
        .await;

      if let Err(Failed {
        why: refusal,
        waited_for,
      }) = probed
      {
        let line = refusal.said();

        self.waited_for.replace(waited_for.clone());

        return Err(match bot {
          Some(bot) => {
            self.say(&line);
            self.step_failed.replace(Some(refusal.point.clone()));
            self.boot_failed(BootFailure::ConsoleRefused, bot, record, release, bound_units).await
          }
          None => self.failed(Stage::After, with_waited(line, waited_for.as_deref()), Outcome::Failed),
        });
      }
    }

    for step in repo.declaration.deploy.steps.iter().filter(|step| step.phase == Phase::AfterHealth) {
      let named = fill_marks(&said.step_named, &[("step", &step.id)]);
      let tried = others
        .retried(&judging, &named, async || {
          let ran = self.declared_step(step, release);

          if ran.code == 0 { Ok(()) } else { Err(ran) }
        })
        .await;

      if let Err(Failed {
        why: ran,
        waited_for,
      }) = tried
      {
        let line = fill_marks(
          &said.after_failed,
          &[("step", &step.id), ("code", &ran.code.to_string()), ("said", &ran.said)],
        );

        self.waited_for.replace(waited_for.clone());

        return Err(match bot {
          Some(bot) => {
            self.say(&line);
            self.step_failed.replace(Some(step.id.clone()));
            self.boot_failed(BootFailure::StepFailed, bot, record, release, bound_units).await
          }
          None => self.failed(Stage::After, with_waited(line, waited_for.as_deref()), Outcome::Failed),
        });
      }
    }

    Ok(())
  }

  // 12. The releases pruned again, the one rolled back to kept; a rollback prunes none, so the releases it may go
  // back to next still stand.
  fn prune_stage(&self, release: &Path, live: Option<PathBuf>) {
    let rolling = self.ask.rollback.is_some();
    let deploy_dir = &self.places.deploy_dir;

    if !rolling {
      self.prune_releases(
        [
          Some(release.to_path_buf()),
          live,
          self.previous.as_ref().map(|previous| release_dir(deploy_dir, &previous.commit)),
        ]
        .into_iter()
        .flatten()
        .collect(),
      );
    }
  }

  // The units the release marks for the placed machines, laid on each; what fails on one is a warning.
  fn placed_stage(&self, gate: &dyn Gate, files: &[String], release: &Path) {
    let said = &DEPLOY.run;
    let commit = self.commit.clone();
    let shown = short(&self.commit);

    let read = |path: &str| self.read_live(path);

    let placed = placed_units(files, &read);

    if !placed.laid.is_empty() {
      let units: Vec<(String, String)> =
        placed.laid.iter().map(|path| (base_name(path), read(path))).collect();
      let names = units.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");

      for (machine, laid) in gate.lay_units(&LaidUnits {
        units: &units,
        timers: &placed.timers,
      }) {
        match laid {
          Ok(()) => {
            self.say(&fill_marks(&said.placed_laid, &[("names", &names), ("machine", &machine)]));
          }
          Err(why) => self.warn(fill_marks(
            &said.placed_unlaid,
            &[("names", &names), ("machine", &machine), ("said", &why)],
          )),
        }
      }
    }

    // The testbed each placed machine runs brought to this release, where it carries one; what fails there is a
    // warning, since the release here stays live whatever that machine answers.
    for (machine, brought) in gate.bring_testbed(release, &commit) {
      match brought {
        Ok(files) => self.say(&fill_marks(
          &said.testbed_brought,
          &[("machine", &machine), ("files", &files.join(", ")), ("commit", &shown)],
        )),
        Err(why) => self.warn(fill_marks(
          &said.testbed_unbrought,
          &[("machine", &machine), ("commit", &shown), ("said", &why)],
        )),
      }
    }
  }

  // 13. The backup upload, in a unit of its own, not waited on; then the run's ending, said, written and sent
  // as `deployed`.
  fn finish_stage(&self, backup: &str, flaky: &[(String, String)]) {
    let said = &DEPLOY.run;
    let ask = self.ask;
    let repo = &self.repo;
    let source = &self.places.source;
    let commit = self.commit.clone();
    let shown = short(&self.commit);
    let rolling = self.ask.rollback.is_some();

    let remote = repo.declaration.deploy.backup.as_ref().and_then(|backup| backup.remote.as_ref());

    if let (Some(_), Some(upload)) = (remote, &ask.upload) {
      let unit = upload_unit_name(self.hands.now_ms(), std::process::id());
      let line: Vec<String> = ["systemd-run", "--user", "--quiet", "--collect"]
        .into_iter()
        .map(str::to_owned)
        .chain([
          format!("--unit={unit}"),
          format!("--slice={BACKUP_SLICE}"),
          format!("--working-directory={}", source.display()),
        ])
        .chain(upload.iter().cloned())
        .collect();
      let started = self.hands.run(&line, source);

      if started.ok {
        self.say(&fill_marks(&said.upload_started, &[("unit", &unit)]));
      } else {
        self.warn(fill_marks(
          &said.upload_failed,
          &[("said", &first_chars(&started.out, DEPLOY.numbers.quoted_chars))],
        ));
      }
    }

    let warnings = self.warnings.borrow().clone();

    let left = self.previous.as_ref().map(|previous| short(&previous.commit)).unwrap_or_default();

    self.say(&match &ask.rollback {
      Some(asked) => {
        fill_marks(&DEPLOY.going_back.live, &[("commit", &shown), ("from", &left), ("by", &asked.by)])
      }
      None if backup.is_empty() => fill_marks(&said.live_alone, &[("commit", &shown)]),
      None => fill_marks(&said.live, &[("commit", &shown), ("backup", backup)]),
    });
    // The deployment's ending is written before the hook hears of it, so no hook stands between the
    // deployment and its end.
    if let Some(progress) = &self.progress {
      progress.end(Outcome::Live, None);
    }

    // A follow-up stands in the history alone: nobody asked for it, so nobody is told it went live.
    if ask.follow {
      return;
    }

    self.hook.send(&Event {
      name: "deployed",
      commit: Some(commit.clone()),
      summary: fill_marks(
        if rolling { &DEPLOY.going_back.summary } else { &said.deployed_summary },
        &[("commit", &shown), ("repository", &repo.name())],
      ),
      detail: json!({
        "commit": commit,
        "message": self.ask.message.clone().unwrap_or_else(|| self.subject.clone()),
        "previous": self.previous.as_ref().map(|previous| previous.commit.clone()),
        "flaky": flaky.iter().map(|(test, unit)| json!({ "test": test, "unit": unit })).collect::<Vec<_>>(),
        "warnings": warnings,
        "rollback": ask.rollback.as_ref().map(|asked| json!({ "by": asked.by, "why": asked.why })),
        "urgent": self.urgent.borrow().as_ref().map(|asked| json!({ "by": asked.by, "why": asked.why })),
      }),
    });
  }
}

impl HoldTeller for Laying<'_> {
  fn say(&self, line: &str) {
    Laying::say(self, line);
  }

  fn warn(&self, line: String) {
    Laying::warn(self, line);
  }

  fn held(&self, holds: &[DeploymentHold]) {
    if let Some(progress) = &self.progress {
      progress.held(holds);
    }
  }

  fn urgent_mark(&self) -> Option<FirstMark> {
    let line = self.ask.line.as_ref()?;

    urgent_left(&line.lock, self.ask.unit.as_deref()?)
  }

  fn made_urgent(&self, urgent: &DeploymentUrgent) {
    self.urgent.replace(Some(urgent.clone()));

    if let Some(progress) = &self.progress {
      progress.urgent(urgent);
    }
  }

  fn now_ms(&self) -> i64 {
    self.hands.now_ms()
  }

  fn unit(&self) -> Option<&str> {
    self.ask.unit.as_deref()
  }
}
