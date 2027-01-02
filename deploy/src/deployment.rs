//! The deploy run a repository's declaration drives (docs/deploy.md, 「What the deploy run does, in order」):
//! the checks before anything changes, the gate, the backup, the release prepared and built beside the live
//! one, the steps before the flip, the record and the flip, the units relinked and restarted, the `bot`
//! service watched coming up and rolled back where it does not, the steps after the health, the prune and
//! the backup upload started, every fact a person should hear sent to the event hook.
//!
//! What the run reaches outside its own trees goes through two hands of its own: the gate, the suite's static
//! check and run, which the binary answers so this crate stands on no other crate of the testbed; and the
//! commands it runs, the service manager's among them, so a test drives a whole deployment with stand-ins.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

mod follow;
mod gate;
mod machine;
mod slow_check;
mod stages;

use bmo_testbed_client::{DeploymentRollback, DeploymentUrgent};
use bmo_testbed_core::cargo_lock::align_path_packages;
use bmo_testbed_core::declaration::{Declaration, DeployStep, Repository, same_name};
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::left_state::{self, Ended};
use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::deploy_steps::DeployStep as OwnStep;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::install::FILE as INSTALL_FILE;
use bmo_testbed_core::policy::versions::VERSIONS;
use bmo_testbed_core::queue::HeldLock;
use bmo_testbed_core::release_target::mark_release_target;
use bmo_testbed_core::slow_library::slow_libraries;
use bmo_testbed_core::turn::{Env, Lane, StaysKind, harness_pid};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, home_of};
use bmo_testbed_core::version::{deployed_version, platform_day};
use bmo_testbed_record::Record;
use serde_json::{Value, json};

use self::stages::{Early, Judged};
use crate::adopt::prune_retired;
use crate::again::failed_gate;
use crate::artifact_deploy::machine_glibc;
use crate::boot::{
  HealthEnd, HealthWatch, StayUp, boot_report, boot_scene, stands_up, stay_report, unit_gave_up,
  unit_status, wait_for_health,
};
use crate::console::PinnedLayer;
use crate::expansion::{
  BuildTree, LaidTree, PinnedHeads, Reach, TreeStore, bring_submodules, build_target, clear_mirror_folder,
  committed_trees, expansion_folder, expansion_tree, lay_outside_trees, lay_sibling_trees, link_releases,
  put_build_tree,
};
use crate::going_back::{held_from, release_stands, standing_releases, unreadable_migrations};
use crate::hold::{HoldPace, urgent_of};
use crate::line::{DeployLine, DeployTicket, FirstMark, RootTurn, waiting_tickets};
use crate::others::OthersPace;
use crate::progress::{
  DeployRun, DeployStart, Outcome, Part, Stage, begin_deploy, deploy_progress_at, deploy_progress_path,
};
use crate::release::{
  LiveProcess, above_c_library, differing_binaries, link_of, live_release, pinned_detail, place_binaries,
  primary_checkout, prune, put_link, release_dir, release_holding, stands_built,
};
use crate::remove::git_tree_above;
use crate::restart_turn::RestartTurn;
use crate::rollback::{
  BootFailure, DeployTree, FailedDeploy, Rollback, deploy_failure_notice, failure_line, journal_command,
  roll_back, rolled_back_detail,
};
use crate::run::{Ran, shell_words, words};
use crate::settings::{SettingsAsk, SettingsHand, SettingsSaid, declaration_of};
use crate::sources::{Built, sources_read, write_built};
use crate::tree::{
  CommitStanding, DEPLOY_LOG, DEPLOY_RECORD, DeployRecord, commit_standing, mark_built_from,
  read_deploy_record, root_held_by_other, short, shown_names, tree_fault, unit_dir_under, unit_link_plan,
  unit_links,
};
use crate::unit::first_chars;
pub use follow::{FollowCommit, follow};
pub use gate::{
  Ahead, AheadAsk, BuildAsk, BuildFallback, BuiltAhead, BuiltThere, DEPENDENTS_STEP, Gate, GateAsk,
  GateFault, GateFooting, GateOutcome, GateStep, HereWork, LaidUnits, PROGRAMS_STEP, Passed, SuitePassed,
  gate_ground, gate_left_out_before, gate_passed, none_earlier, passed_before, passed_suite,
  suite_left_out,
};
pub use machine::{DeployHands, Machine, StepAsk, StepRan, release_build, unit_files, workspace_binaries};
use machine::{Services, listed, now_ms, under_data};

/// The variable naming another backup directory over the declaration's.
pub const BACKUP_DIR_VARIABLE: &str = "BMO_BACKUP_DIR";
/// The variable naming another `bot` service, for a rehearsal.
pub const BOT_UNIT_VARIABLE: &str = "BMO_UNIT";
/// The backup directory under the deploy root where the declaration names none.
pub const BACKUP_DIR: &str = "backups";

/// Where a deployment lays its commit down, each place the declaration's unless the environment names
/// another (docs/boundary.md, 「The environment」); the deploy tree is the declaration's alone, since every
/// process a release starts carries `BMO_DEPLOY_DIR` naming its own release.
#[derive(Debug, Clone)]
pub struct DeployPlaces {
  /// The checkout the commit is taken from.
  pub source: PathBuf,
  /// The directory holding the deploy tree's link, its releases and its build tree.
  pub deploy_root: PathBuf,
  pub deploy_dir: PathBuf,
  pub data_root: PathBuf,
  pub backup_dir: Option<PathBuf>,
  pub unit_dir: PathBuf,
  /// The deployment record, under the deploy root.
  pub record: PathBuf,
  /// The deployment log, beside the record.
  pub log: PathBuf,
  pub progress: PathBuf,
  /// The `bot` service the environment names over the commit's mark.
  pub bot_unit: Option<String>,
}

impl DeployPlaces {
  /// The places of a repository's declaration, the environment's over them; why it deploys nothing where its
  /// declaration names no deploy root.
  pub fn of(repo: &Repository, env: &Env) -> Result<Self, String> {
    let said = &DEPLOY.run;
    let deploy = &repo.declaration.deploy;
    let named = |name: &str| env.get(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let (Some(root), Some(data)) = (&deploy.root, &deploy.data_root) else {
      return Err(said.no_deploy.clone());
    };
    let deploy_root = repo.path(root, env)?;
    let deploy_dir = deploy_root.join(&deploy.link);
    let data_root = repo.path(data, env)?;
    // The unit directory stands under the home only where `XDG_CONFIG_HOME` names no configuration directory.
    let unit_dir = match env.get("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
      Some(config) => unit_dir_under(Path::new(config)),
      None => unit_dir_under(&home_of(env)?.join(".config")),
    };
    let backup_dir = match named(BACKUP_DIR_VARIABLE) {
      Some(dir) => Some(dir),
      None => match deploy.backup.as_ref().map(|backup| &backup.dir) {
        Some(Some(dir)) => Some(repo.path(dir, env)?),
        Some(None) => Some(deploy_root.join(BACKUP_DIR)),
        None => None,
      },
    };

    Ok(Self {
      source: repo.root.clone(),
      deploy_dir: link_of(&deploy_dir),
      backup_dir,
      unit_dir,
      record: deploy_root.join(DEPLOY_RECORD),
      log: deploy_root.join(DEPLOY_LOG),
      progress: named(crate::progress::DEPLOY_PROGRESS_VARIABLE)
        .unwrap_or_else(|| deploy_progress_path(&deploy_root)),
      bot_unit: env.get(BOT_UNIT_VARIABLE).filter(|unit| !unit.is_empty()).cloned(),
      data_root,
      deploy_root,
    })
  }
}

/// A connection to a build or gate machine that a run was lost to, which no commit answers for.
#[derive(Debug, Default)]
pub struct LostConnection {
  pub happened: AtomicBool,
  /// An earlier follow-up of the same sources already told its loss.
  pub told: AtomicBool,
}

/// What the caller asked of the run.
#[derive(Debug, Clone, Default)]
pub struct DeployAsk {
  pub lost: Arc<LostConnection>,
  /// The commit to put live; none is the checkout's `HEAD`.
  pub commit: Option<String>,
  /// Why the deploy is made, written into the record and the event; none takes the commit's subject.
  pub message: Option<String>,
  pub dry_run: bool,
  /// The gate left out, where the caller already ran it.
  pub no_check: bool,
  /// A command run between the `bot` service's stop and its start.
  pub before_start: Option<String>,
  /// Put the commit live all the same where it is on neither the main branch nor a release branch and no
  /// release tag lets it, or on no branch of the remote at all, which the run says as a warning (docs/deploy.md, 「What it refuses」).
  pub local_commit: bool,
  /// The deployment's own unit, which its progress record names.
  pub unit: Option<String>,
  /// What the backup upload's unit is started with after `systemd-run`'s own words and the working directory
  /// the run names, the repository's primary checkout: its options, then the binary's `backups` verb.
  pub upload: Option<Vec<String>>,
  /// The testbed's data root whose record the deployment is written into; none writes into none.
  pub record: Option<PathBuf>,
  /// How the release of the console layer is read from the shared versions of the repository a declaration
  /// names, which the console probe reads a manifest by and holds its layer to (docs/deploy.md, 「The
  /// console probe」); none reads none, as though the declaration named no shared versions.
  pub layer_pin: Option<fn(&str, &Env) -> PinnedLayer>,
  /// The deployment line the run stands in from its gate to the end of its build (docs/deploy.md, 「The
  /// deployment line」); none stands in none.
  pub line: Option<DeployLine>,
  /// The machine's restart turn the run holds from its steps before the flip to the end of its steps after the
  /// health (docs/deploy.md, 「The restart turn」); none takes none.
  pub restart: Option<RestartTurn>,
  /// The times and counts a failed step is judged by (docs/deploy.md, 「A step that fails while another service
  /// restarts」); none is the policy's. A test sets them short.
  pub others_pace: Option<OthersPace>,
  /// The mark putting the deployment first in the line, who made it and why (docs/deploy.md, 「The deployment
  /// line」); none stands it first come.
  pub first: Option<FirstMark>,
  /// The mark making the deployment urgent, who made it and why: it waits on no hold, and neither does a
  /// deployment ahead of it for its deploy root's turn; none waits where a hold stands.
  pub urgent: Option<FirstMark>,
  /// The checkouts of the machine's registry, whose live releases declare the holds (docs/deploy.md, 「A
  /// deployment that waits on a hold」); none asks no hold.
  pub checkouts: Vec<PathBuf>,
  /// How often a held deployment asks again and how long one ask may take; none is the policy's. A test sets
  /// it short.
  pub hold_pace: Option<HoldPace>,
  /// How often a deployment waiting for its deploy root's turn looks (docs/deploy.md, 「The deployment
  /// line」); none is the lanes' pace. A test sets it short.
  pub root_poll: Option<Duration>,
  /// The pause between two looks at what the gate builds ahead of the release; the policy's where none.
  pub build_ahead_poll: Option<Duration>,
  /// The pauses between the tries of the gate's work on another machine whose connection broke under it
  /// (docs/deploy.md, 「A connection that breaks under the placed machine」), one try more than pauses; none
  /// tries once.
  pub retry: Vec<Duration>,
  /// Who asked to go back to the commit's standing release and why, where the run is `deploy rollback`'s
  /// (docs/deploy.md, 「Going back: `deploy rollback`」); none is a deployment.
  pub rollback: Option<DeploymentRollback>,
  /// The GNU C library version of the machine the release runs on, which a binary built on the placed machine
  /// may ask for no more than (docs/deploy.md, 「Where a deployment runs」); none reads this machine's.
  pub c_library: Option<String>,
  /// The hook a check that ran long is told to, the machine's own and naming the repository; none tells none.
  pub slow_hook: Option<Hook>,
  /// How the settings files the commit declares are judged and written; none leaves them to the caller, as an
  /// install's or an upgrade's deployment does.
  pub settings: Option<SettingsHand>,
  /// The run follows the repository's sources (docs/deploy.md, 「Following a source」): it tells nobody it went
  /// live and gives way to a deployment somebody asked for.
  pub follow: bool,
  /// How a follow commit is put onto the main branch; none makes none.
  pub follow_commit: Option<FollowCommit>,
}

/// A moment, epoch milliseconds, as an ISO 8601 time in UTC.
pub fn iso(at_ms: i64) -> String {
  chrono::DateTime::from_timestamp_millis(at_ms)
    .unwrap_or_default()
    .format("%Y-%m-%dT%H:%M:%S%.3fZ")
    .to_string()
}

// One run under way: what it was handed, and what it has learned.
struct Laying<'a> {
  /// The checkout's root with the declaration the run goes by: the checkout's until the commit is picked,
  /// the commit's own from then on.
  repo: Repository,
  /// The places the run lays its commit down in, the checkout's declaration's until the commit is picked and
  /// the commit's own from then on, which stand where the checkout's do.
  places: DeployPlaces,
  ask: &'a DeployAsk,
  hands: &'a dyn DeployHands,
  hook: &'a Hook,
  progress: Option<DeployRun>,
  commit: String,
  subject: String,
  /// The deployed version: the release the commit's tag names, else the day's nightly; empty until the commit
  /// is picked.
  version: String,
  previous: Option<DeployRecord>,
  restarted_at: std::cell::Cell<i64>,
  /// Whether the run is rolling back, whose wait for the service is no stage of its own.
  rolling_back: std::cell::Cell<bool>,
  // The step after the health that failed the deployment, where one did.
  step_failed: std::cell::RefCell<Option<String>>,
  // The units a failed step or probe was waiting for when the limit passed, where one was.
  waited_for: std::cell::RefCell<Option<String>>,
  /// Who made the run urgent, where it was asked so or marked while it waited.
  urgent: std::cell::RefCell<Option<DeploymentUrgent>>,
  /// The testbed's environment the run was handed, which the holds' places are read by.
  env: &'a Env,
  warnings: std::cell::RefCell<Vec<String>>,
  /// The install declaration the commit carries.
  installs: Option<String>,
  /// Whether this run wrote a settings file or made a token, which every unit bound to a binary then reads anew.
  wrote: std::cell::Cell<bool>,
}

impl<'a> Laying<'a> {
  fn new(
    repo: &Repository,
    places: &DeployPlaces,
    ask: &'a DeployAsk,
    env: &'a Env,
    hands: &'a dyn DeployHands,
    hook: &'a Hook,
  ) -> Self {
    Self {
      repo: repo.clone(),
      places: places.clone(),
      ask,
      hands,
      hook,
      progress: None,
      commit: String::new(),
      subject: String::new(),
      version: String::new(),
      previous: None,
      restarted_at: std::cell::Cell::new(0),
      rolling_back: std::cell::Cell::new(false),
      step_failed: std::cell::RefCell::new(None),
      waited_for: std::cell::RefCell::new(None),
      urgent: std::cell::RefCell::new(ask.urgent.as_ref().map(urgent_of)),
      env,
      warnings: std::cell::RefCell::new(Vec::new()),
      installs: None,
      wrote: Default::default(),
    }
  }

  fn say(&self, line: &str) {
    self.hands.say(line);

    if let Some(progress) = &self.progress {
      progress.said(line);
    }
  }

  fn warn(&self, line: String) {
    self.say(&fill_marks(&DEPLOY.run.warning, &[("warning", &line)]));
    self.warnings.borrow_mut().push(line);
  }

  fn git(&self, args: &[&str], cwd: &Path) -> Ran {
    let line: Vec<String> = std::iter::once("git").chain(args.iter().copied()).map(str::to_owned).collect();

    self.hands.run(&line, cwd)
  }

  fn systemctl(&self, args: &[&str]) -> Ran {
    if let (Some(&verb @ ("stop" | "restart")), Some(progress)) = (args.first(), &self.progress) {
      let said = &DEPLOY.restarts;
      let deployment = progress.deployment_id().map(|id| id.to_string()).unwrap_or_default();
      let reason = fill_marks(
        if self.rolling_back.get() { &said.rolling_back } else { &said.putting },
        &[
          ("deployment", &deployment),
          ("verb", verb),
          ("commit", &short(&self.commit)),
          ("repository", &self.repo.name()),
        ],
      );

      for unit in args[1..].iter().filter(|word| !word.starts_with('-')) {
        progress.restarting(unit, &reason);
      }
    }

    let line: Vec<String> = ["systemctl", "--user"]
      .into_iter()
      .chain(args.iter().copied())
      .map(str::to_owned)
      .collect();

    self.hands.run(&line, &self.places.source)
  }

  fn stage(&self, stage: Stage) {
    if let Some(progress) = &self.progress {
      progress.stage(stage);
    }
  }

  fn step_done(&self, name: &str, part: Option<Part>, code: i64, waited: f64, ran: f64) {
    if let Some(progress) = &self.progress {
      progress.step(name, part, code, waited, ran);
    }
  }

  // Work on the gate's machine asked again while the connection to that machine breaks under it, the ask's
  // pauses between the tries (docs/deploy.md, 「A connection that breaks under the placed machine」): its last
  // answer, with how many tries it took.
  fn tried<T>(
    &self,
    work: &str,
    mut ask: impl FnMut() -> T,
    broke: impl Fn(&T) -> Option<String>,
  ) -> (T, usize) {
    let pauses = &self.ask.retry;
    let tries = (pauses.len() + 1).to_string();
    let mut taken = 1;

    loop {
      let answer = ask();
      let (Some(said), Some(pause)) = (broke(&answer), pauses.get(taken - 1)) else {
        return (answer, taken);
      };

      self.say(&fill_marks(
        &DEPLOY.run.retrying,
        &[
          ("said", &said),
          ("work", work),
          ("seconds", &pause.as_secs().to_string()),
          ("next", &(taken + 1).to_string()),
          ("tries", &tries),
        ],
      ));
      std::thread::sleep(*pause);
      taken += 1;
    }
  }

  // A step run through the hands and written into the progress record as it begins and ends.
  fn step(&self, ask: &StepAsk) -> StepRan {
    if let Some(progress) = &self.progress {
      progress.began(&ask.id, None);
    }

    // Every step of the run is handed the deployed version, which the build compiles or bundles in
    // (docs/deploy.md, 「The deployed version」).
    let mut handed = ask.clone();

    if !self.version.is_empty() {
      handed.env.push((VERSIONS.variable.clone(), self.version.clone()));
    }

    let ran = self.hands.step(&handed);

    self.step_done(&ask.id, None, ran.code, ran.waited_seconds, ran.ran_seconds);
    ran
  }

  // A refusal: nothing was changed, and the caller hears why with the code of a refusal.
  fn refused(&self, line: String) -> u8 {
    self.say(&fill_marks(&DEPLOY.run.refused, &[("why", &line)]));

    if let Some(progress) = &self.progress {
      progress.refuse(&line);
    }

    REFUSED_EXIT_CODE
  }

  // The deployment ended before anything went live: said, written as its ending, then sent as
  // `deploy-failed`, so no hook stands between the deployment and its end.
  fn failed(&self, stage: Stage, line: String, outcome: Outcome) -> u8 {
    self.say(&line);

    if let Some(progress) = &self.progress {
      progress.end(outcome, Some(&line));
    }

    let lost = &self.ask.lost;

    if lost.happened.load(Ordering::Relaxed) && lost.told.load(Ordering::Relaxed) {
      return 1;
    }

    self.hook.send(&Event {
      name: "deploy-failed",
      commit: Some(self.commit.clone()),
      summary: line.clone(),
      detail: json!({
        "commit": self.commit,
        "stage": serde_json::to_value(stage).unwrap_or(Value::Null),
        "reason": line,
        "rolled_back": false,
        "journal": "",
      }),
    });

    1
  }

  // The release of every deployment of the deploy root still under way (docs/deploy.md, 「The releases」): the
  // progress record's run and the testbed's record's deployments of the repository, each unended with its
  // process alive; why not where the testbed's record cannot be read.
  fn releases_under_way(&self) -> Result<Vec<PathBuf>, String> {
    let recorded = match self.ask.record.as_deref() {
      Some(root) => Record::open(root)?.deployments_under_way(&self.repo.name())?,
      None => Vec::new(),
    };
    let progress = deploy_progress_at(&self.places.progress);
    let commits = progress
      .as_ref()
      .and_then(|standing| standing.under_way())
      .into_iter()
      .chain(recorded.iter().filter_map(|deployment| deployment.commit.as_deref()));

    Ok(commits.map(|commit| release_dir(&self.places.deploy_dir, commit)).collect())
  }

  // Every release but the ones kept, the ones of the deployments still under way and the ones a live process
  // stands in taken away, none where the deployments under way cannot be read; then the retired trees nothing
  // stands in.
  fn prune_releases(&self, mut keep: Vec<PathBuf>) {
    let processes = self.hands.live_processes();

    match self.releases_under_way() {
      Ok(under_way) => {
        keep.extend(under_way);
        self.prune_release_trees(keep, processes.as_deref());
      }
      Err(why) => self.warn(fill_marks(&DEPLOY.release.unread_under_way, &[("why", &why)])),
    }

    self.prune_retired_trees(processes.as_deref());
  }

  // Every release but the ones kept and the ones a live process stands in taken away; more releases left
  // standing than the policy allows is sent as `releases-pinned`.
  fn prune_release_trees(&self, mut keep: Vec<PathBuf>, processes: Option<&[LiveProcess]>) {
    let said = &DEPLOY.run;
    let places = &self.places;

    // The release the run itself runs from is never taken away under it.
    keep.extend(std::env::current_exe().ok().and_then(|exe| release_holding(&places.deploy_dir, &exe)));

    let git = |args: &[&str], cwd: &Path| self.git(args, cwd);
    let pruned = prune(&places.deploy_dir, &keep, processes, &places.source, &places.data_root, &git);

    if !pruned.removed.is_empty() {
      self.say(&fill_marks(&said.pruned, &[("names", &pruned.removed.join(", "))]));
    }

    for (release, holders) in &pruned.pinned {
      let pids: Vec<String> = holders.iter().map(|process| process.pid.to_string()).collect();

      self.say(&fill_marks(&said.kept_pinned, &[("release", release), ("pids", &pids.join(", "))]));
    }

    for warning in &pruned.warnings {
      self.warn(warning.clone());
    }

    if let Some(detail) = pinned_detail(&pruned) {
      self.hook.send(&Event {
        name: "releases-pinned",
        commit: None,
        summary: fill_marks(&said.pinned_summary, &[("count", &pruned.standing.to_string())]),
        detail,
      });
    }
  }

  // The retired trees nothing stands in taken away, none where the live processes cannot be read.
  fn prune_retired_trees(&self, processes: Option<&[LiveProcess]>) {
    let said = &DEPLOY.run;
    let places = &self.places;
    let git = |args: &[&str], cwd: &Path| self.git(args, cwd);
    let in_use = |tree: &Path| {
      processes.is_none_or(|processes| processes.iter().any(|process| process.stands_in(tree)))
    };
    let retired = prune_retired(&places.deploy_dir, &places.source, &places.data_root, &git, &in_use);

    if !retired.removed.is_empty() {
      self.say(&fill_marks(&said.retired_trees, &[("names", &retired.removed.join(", "))]));
    }

    for warning in &retired.warnings {
      self.warn(warning.clone());
    }
  }

  // The setup steps given run in order in the tree given, so a fresh tree holds what its check reads.
  fn set_up_test_tree(&self, steps: &[String], tree: &Path) -> Result<(), String> {
    for setup in steps {
      let ran = self.hands.run(&shell_words(setup), tree);

      if !ran.ok {
        return Err(fill_marks(
          &DEPLOY.run.setup_failed,
          &[
            ("command", setup),
            ("release", &tree.to_string_lossy()),
            ("said", &first_chars(&ran.out, DEPLOY.numbers.quoted_chars)),
          ],
        ));
      }
    }

    Ok(())
  }

  // What the hand answers of the commit's settings files, against the live release read now; nothing where the
  // run goes back, has no hand or the commit declares nothing to install.
  fn settings(&self, name: &str, deploy_dir: &Path, write: bool) -> Result<SettingsSaid, String> {
    let (Some(hand), Some(declared), None) = (self.ask.settings, &self.installs, &self.ask.rollback) else {
      return Ok(SettingsSaid::default());
    };
    let live = declaration_of(deploy_dir)?;

    hand(&SettingsAsk {
      name,
      declared,
      live: live.as_deref(),
      deploy_dir,
      checkouts: &self.ask.checkouts,
      env: self.env,
      write,
    })
  }

  // The install declaration a commit carries, read from the commit among its tracked files.
  fn install_declaration_at(&self, commit: &str, tracked: &[String]) -> Result<Option<String>, String> {
    if !tracked.iter().any(|path| path == INSTALL_FILE) {
      return Ok(None);
    }

    let named = format!("{commit}:{INSTALL_FILE}");
    let shown = self.git(&["show", &named], &self.places.source);

    if shown.ok {
      Ok(Some(shown.out))
    } else {
      Err(fill_marks(&DEPLOY.run.settings_unread, &[("file", &named), ("why", &shown.out)]))
    }
  }

  // Each warning once, though the files are judged again before they are written.
  fn warn_once(&self, lines: Vec<String>) {
    for line in lines {
      if !self.warnings.borrow().contains(&line) {
        self.warn(line);
      }
    }
  }

  // The checkout's root with the declaration a commit carries, read from the commit among its tracked files:
  // every default where it carries none, the refusal where it does not read.
  fn declared_at(&self, commit: &str, tracked: &[String]) -> Result<Repository, String> {
    let file = &DECLARATION.file;
    let declaration = if tracked.iter().any(|path| path == file) {
      let named = format!("{commit}:{file}");
      let shown = self.git(&["show", &named], &self.places.source);

      if !shown.ok {
        return Err(fill_marks(
          &DECLARATION.refusal.unreadable,
          &[("file", &named), ("table", &DECLARATION.refusal.top_level), ("error", &shown.out)],
        ));
      }

      Declaration::parse(&named, &shown.out).map_err(|refusal| refusal.0)?
    } else {
      Declaration::default()
    };

    Ok(Repository {
      root: self.repo.root.clone(),
      declaration,
    })
  }

  // Why going back to the run's commit is refused against what the record read last says is live (docs/deploy.md,
  // 「Going back: `deploy rollback`」): nothing live, the commit live already, its release gone, or a store
  // migration the release being left carries that the older release cannot read.
  fn going_back_refusal(&self, release: &Path) -> Option<String> {
    let words = &DEPLOY.going_back;
    let shown = short(&self.commit);
    let Some(live) = self
      .previous
      .as_ref()
      .map(|previous| previous.commit.clone())
      .filter(|live| !live.is_empty())
    else {
      return Some(words.nothing_live.clone());
    };

    if live == self.commit {
      return Some(fill_marks(&words.already_live, &[("commit", &shown)]));
    }

    let deploy_dir = &self.places.deploy_dir;

    if !release_stands(release) {
      let standing = standing_releases(deploy_dir, live_release(deploy_dir).as_deref());
      let standing = if standing.is_empty() { words.none_standing.clone() } else { standing.join(", ") };

      return Some(fill_marks(&words.no_release, &[("commit", &shown), ("standing", &standing)]));
    }

    let source = &self.places.source;
    let leaving_files = listed(self.git(&["ls-tree", "-r", "-z", "--name-only", &live], source));
    let leaving = match self.declared_at(&live, &leaving_files) {
      Ok(leaving) => leaving.declaration,
      Err(why) => return Some(why),
    };
    let changed =
      listed(self.git(&["diff", "-z", "--name-only", "--diff-filter=d", &self.commit, &live], source));
    let files = unreadable_migrations(&changed, leaving.test.database.as_ref());

    (!files.is_empty()).then(|| {
      fill_marks(
        &words.migrations,
        &[("live", &short(&live)), ("commit", &shown), ("files", &files.join(", "))],
      )
    })
  }

  // The start of the range the gate judges: what was live, none where the repository's own files are the same
  // since, as a deployment that follows its sources has them, whose suite then runs whole.
  fn gate_since(&self, live: &str, commit: &str) -> Option<String> {
    let args = ["diff", "--name-only", "--no-renames", live, commit];
    let ran = self.git(&args, &self.places.source);
    let own = !ran.ok || ran.out.lines().any(|file| file != "Cargo.lock");

    own.then(|| live.to_owned())
  }

  // Whether `later` carries `earlier`, as the repository's primary checkout reads it.
  fn carries(&self, later: &str, earlier: &str) -> bool {
    self.git(&["merge-base", "--is-ancestor", earlier, later], &self.places.source).ok
  }

  // A release laid for its build: its submodules brought to their pins, then the declared env links. The test
  // setup stays out, so a release holds what its build steps put there for the run and nothing a test reads.
  fn set_up(&self, release: &Path) -> Result<(), String> {
    let run = |line: &[String], cwd: &Path| self.hands.run(line, cwd);

    bring_submodules(release, &self.places.data_root, &run)?;
    self.lay_committed_trees(release, Reach::Named)?;

    for link in &self.repo.declaration.deploy.env_links {
      let at = release.join(&link.link);

      if let Some(parent) = at.parent() {
        std::fs::create_dir_all(parent).map_err(|why| why.to_string())?;
      }

      put_link(&at, &under_data(&self.places.data_root, &link.target)).map_err(|why| why.to_string())?;
    }

    Ok(())
  }

  // The trees the workspace names outside the repository, as far as `reach` follows them, laid beside `tree`
  // as links into their committed trees, each repository put at its main head in the committed trees' folder
  // (docs/deploy.md, 「The releases」).
  fn lay_committed_trees(&self, tree: &Path, reach: Reach) -> Result<Vec<LaidTree>, String> {
    let run = |line: &[String], cwd: &Path| self.hands.run(line, cwd);
    let store = committed_trees(&self.places.deploy_dir);

    lay_outside_trees(
      tree,
      &self.places.source,
      reach,
      &TreeStore {
        store: &store,
        data_root: &self.places.data_root,
        heads: &PinnedHeads::new(),
      },
      &run,
    )
  }

  // The trees the tests read by a path no manifest names, laid beside `tree` as the trees a manifest names
  // are, which the gate reads and no build does.
  fn lay_committed_siblings(&self, tree: &Path) -> Result<Vec<LaidTree>, String> {
    let run = |line: &[String], cwd: &Path| self.hands.run(line, cwd);
    let store = committed_trees(&self.places.deploy_dir);

    lay_sibling_trees(
      tree,
      &self.places.source,
      &self.repo.declaration.test.sibling_trees,
      &TreeStore {
        store: &store,
        data_root: &self.places.data_root,
        heads: &PinnedHeads::new(),
      },
      &run,
    )
  }

  // The build tree put at the commit with its outside trees laid at their committed heads and the releases
  // folder's link beside it, which the gate on this machine and the release build read: its path, and the heads
  // laid beside it.
  fn put_commit_tree(&self, fresh: bool) -> Result<(PathBuf, Vec<LaidTree>), String> {
    let places = &self.places;
    let tree = expansion_tree(&places.deploy_dir, &places.source);
    let run = |line: &[String], cwd: &Path| self.hands.run(line, cwd);

    clear_mirror_folder(&expansion_folder(&places.deploy_dir), &places.data_root, &run)?;
    put_build_tree(
      &BuildTree {
        source: &places.source,
        tree: tree.clone(),
        head: &self.commit,
        data_root: &places.data_root,
        fresh,
      },
      &run,
    )?;
    let heads = self.lay_committed_trees(&tree, Reach::Chained)?;

    link_releases(&places.deploy_dir, &tree, &places.data_root)?;

    Ok((tree, heads))
  }

  // The release built in the build tree at the commit: the Cargo release build where the commit has a Cargo
  // workspace, the declared build steps, the binaries placed, and `bin/built-from` written last. The
  // binaries whose bytes differ from the live release's; the line saying what failed where a step did.
  fn build(&self, gate: &dyn Gate, release: &Path, live: Option<&Path>) -> Result<Vec<String>, String> {
    let stays = (gate.build_fallback() != BuildFallback::Here).then_some(StaysKind::DeployStep);
    let said = &DEPLOY.run;
    let places = &self.places;
    let build = &self.repo.declaration.build;
    let (tree, trees) = self.put_commit_tree(false)?;
    let compiled = self.compile(gate, &tree, trees, None)?;
    let Compiled {
      binaries,
      built,
      machine,
      trees,
    } = compiled;

    for one in &build.steps {
      let ask = StepAsk {
        id: one.id.clone(),
        command: shell_words(&one.command),
        cwd: one.dir.as_ref().map_or_else(|| tree.clone(), |dir| tree.join(dir)),
        lane: one.lane,
        env: Vec::new(),
        build: true,
        stays,
      };
      let ran = self.step(&ask);

      if ran.code != 0 {
        return Err(step_failed_line(&ask.id, &ran));
      }
    }

    let bin = release.join("bin");
    let changed = place_binaries(&binaries, &built, live.map(|live| live.join("bin")).as_deref(), &bin)
      .map_err(|why| fill_marks(&said.place_failed, &[("why", &why.to_string())]))?;
    let read =
      sources_read(&places.source, &committed_trees(&places.deploy_dir), &trees, &built, &binaries);

    write_built(
      release,
      &Built {
        machine,
        sources: read,
      },
    )
    .map_err(|why| fill_marks(&said.place_failed, &[("why", &why.to_string())]))?;
    mark_built_from(&bin, Some(&self.commit))
      .map_err(|why| fill_marks(&said.place_failed, &[("why", &why.to_string())]))?;
    self.say(&fill_marks(
      &said.placed,
      &[("count", &binaries.len().to_string()), ("changed", &changed.join(", "))],
    ));

    Ok(changed)
  }

  // The Cargo release build of the commit laid in `tree`, on the machine preferred where one is: the binaries,
  // the folder they stand in, the machine that built them and the trees it built against. Where the commit has
  // no Cargo workspace nothing is compiled.
  fn compile(
    &self,
    gate: &dyn Gate,
    tree: &Path,
    trees: Vec<LaidTree>,
    prefer: Option<&Option<String>>,
  ) -> Result<Compiled, String> {
    let stays = (gate.build_fallback() != BuildFallback::Here).then_some(StaysKind::DeployStep);
    let said = &DEPLOY.run;
    let places = &self.places;
    let build = &self.repo.declaration.build;
    let profile = &build.cargo_profile;
    let target = build_target(&places.deploy_dir, &places.source);
    let cargo = tree.join("Cargo.toml").exists();

    // Marked before anything is built into it, so the prune never reads it as a stray `target/` from here until
    // the binaries are placed, while no Cargo process works in the tree (docs/deploy.md, 「The releases」).
    mark_release_target(&target).map_err(|why| {
      fill_marks(
        &said.target_unmarked,
        &[("target", &target.to_string_lossy()), ("why", &why.to_string())],
      )
    })?;

    let binaries = match (&build.binaries, cargo) {
      (Some(declared), _) => declared.clone(),
      (None, true) => cargo_binaries(tree)?,
      (None, false) => Vec::new(),
    };
    // Cargo writes the `dev` profile under `debug`, every other under its own name.
    let built = target.join(if profile == "dev" { "debug" } else { profile.as_str() });
    let mut compiled = Compiled {
      binaries,
      built,
      machine: None,
      trees,
    };

    if cargo {
      // A preferred machine is the only one asked; where this machine built last, none is.
      let machines = gate.machines();
      let skipped: Vec<String> = match prefer {
        Some(Some(preferred)) if machines.contains(preferred) => {
          machines.into_iter().filter(|machine| machine != preferred).collect()
        }
        _ => Vec::new(),
      };
      let asked = BuildAsk {
        root: &self.repo.root,
        commit: &self.commit,
        tree,
        profile,
        binaries: &compiled.binaries,
        built: &compiled.built,
        skipped: &skipped,
        version: &self.version,
        warn: &|line| self.warn(line),
      };
      let elsewhere = match prefer {
        Some(None) if gate.build_fallback() == BuildFallback::Here => None,
        _ => self.built_elsewhere(gate, asked)?,
      };
      let here = elsewhere.is_none();

      if let Some(there) = elsewhere {
        compiled.machine = Some(there.machine);
        compiled.trees = there.trees;
      }

      if here {
        self.build_here(profile, tree, &target, &compiled.built, stays.map(|_| StaysKind::NoPlace))?;
      }
    }

    Ok(compiled)
  }

  // The Cargo release build on this machine, each library it was slow to compile warned of; `stays` is what its
  // turn says where the placement order leaves this machine out.
  fn build_here(
    &self,
    profile: &str,
    tree: &Path,
    target: &Path,
    built: &Path,
    stays: Option<StaysKind>,
  ) -> Result<(), String> {
    let ask = StepAsk {
      id: OwnStep::CargoRelease.name().to_owned(),
      command: release_build(profile, target),
      cwd: tree.to_path_buf(),
      lane: Some(Lane::Wide),
      env: Vec::new(),
      build: true,
      stays,
    };
    let cargo = || crate::run::command(&ask.command[..1], None);
    let alignment = align_path_packages(tree, &ask.command[1..], &cargo);

    if let Some(said) = alignment.said() {
      self.say(&said);
    }

    let since = SystemTime::now();
    let build_dir = self.env.get("CARGO_BUILD_BUILD_DIR").map_or(target, Path::new);
    let profiles: Vec<PathBuf> = built
      .strip_prefix(target)
      .ok()
      .map(|profile| build_dir.join(profile))
      .into_iter()
      .collect();
    let ran = left_state::guarded(&profiles, &mut |line| self.warn(line.to_owned()), &mut |_, _| {
      let ran = self.step(&ask);
      let ended = match ran.code {
        0 => Ended::Passed,
        left_state::CARGO_FAILED_CODE => Ended::Failed,
        _ => Ended::Stopped,
      };

      (ran, ended)
    });

    alignment.put_back();

    if ran.code != 0 {
      return Err(step_failed_line(&ask.id, &ran));
    }

    for line in slow_libraries(built, since) {
      self.warn(line);
    }

    Ok(())
  }

  // The release build `ask` names asked of the gate's machines: what built it there, none where it is still to
  // be built here.
  fn built_elsewhere(&self, gate: &dyn Gate, ask: BuildAsk<'_>) -> Result<Option<BuiltThere>, String> {
    let said = &DEPLOY.run;
    let step = OwnStep::CargoRelease.name();
    // A machine whose last build of this repository asked for a newer C library than this machine's, which this
    // machine still has, is asked for none; with every one of them so, the build runs here from the start.
    let has = self.ask.c_library.clone().unwrap_or_else(machine_glibc);
    let machines = gate.machines();
    let fallback = gate.build_fallback();

    loop {
      let marked = built_here(&self.places.deploy_root, &has, &machines);
      let skipped: Vec<String> = marked.keys().chain(ask.skipped).cloned().collect();

      if !machines.is_empty() && machines.iter().all(|machine| marked.contains_key(machine)) {
        return self.every_machine_above(fallback, &has, marked).map(|()| None);
      }

      let ask = BuildAsk {
        skipped: &skipped,
        ..ask
      };
      let (elsewhere, tries) = self.tried(
        step,
        || gate.build(&ask),
        |built| match built {
          Some(Err(GateFault::Broken(said))) => Some(said.clone()),
          _ => None,
        },
      );

      return match elsewhere {
        Some(Ok(there)) => {
          let above =
            self.built_above_c_library(&machines, &there.machine, ask.binaries, ask.built, fallback);

          if above && fallback != BuildFallback::Here {
            continue;
          }

          Ok((!above).then_some(there))
        }
        Some(Err(GateFault::Failed {
          code: Some(code),
          said: why,
        })) => Err(fill_marks(
          &said.build_failed,
          &[("step", step), ("code", &code.to_string()), ("said", &why)],
        )),
        Some(Err(GateFault::Failed {
          code: None,
          said: why,
        })) => Err(fill_marks(&said.build_unfinished, &[("step", step), ("said", &why)])),
        Some(Err(GateFault::Broken(broke))) if fallback == BuildFallback::NextThenHere => {
          self.say(&fill_marks(&said.build_comes_here, &[("said", &broke), ("tries", &tries.to_string())]));
          Ok(None)
        }
        Some(Err(GateFault::Broken(broke))) => {
          self.ask.lost.happened.store(true, Ordering::Relaxed);

          let mut lost =
            fill_marks(&said.connection_lost, &[("said", &broke), ("tries", &tries.to_string())]);

          // Where this machine builds none, the ones asked for none are named beside those out of reach.
          if fallback == BuildFallback::NextOnly && !marked.is_empty() {
            let (machines, binaries) = named_above(&marked);

            lost = fill_marks(
              &said.built_above_beside,
              &[("said", &lost), ("machines", &machines), ("binaries", &binaries)],
            );
          }

          Err(fill_marks(&said.build_unfinished, &[("step", step), ("said", &lost)]))
        }
        None => Ok(None),
      };
    }
  }

  // Every machine's last build asked for a newer C library than this machine has: the line saying the build runs
  // here, or why the deployment fails where it may not.
  fn every_machine_above(
    &self,
    fallback: BuildFallback,
    has: &str,
    marked: BTreeMap<String, Vec<String>>,
  ) -> Result<(), String> {
    let (machines, binaries) = named_above(&marked);

    if fallback == BuildFallback::NextOnly {
      let record = self.places.deploy_root.join(BUILT_HERE_FILE);

      return Err(fill_marks(
        &DEPLOY.run.built_above_everywhere,
        &[
          ("machines", &machines),
          ("binaries", &binaries),
          ("has", has),
          ("record", &record.to_string_lossy()),
        ],
      ));
    }

    self.say(&fill_marks(&DEPLOY.run.built_here_again, &[("binaries", &binaries), ("has", has)]));
    Ok(())
  }

  // Whether binaries a placed machine built ask the C library for more than the machine the release runs on
  // has, said on a line, kept against that machine and taken out of `built` so the build here makes them afresh
  // rather than reading them as already built (docs/deploy.md, 「Where a deployment runs」).
  fn built_above_c_library(
    &self,
    machines: &[String],
    machine: &str,
    binaries: &[String],
    built: &Path,
    fallback: BuildFallback,
  ) -> bool {
    let has = self.ask.c_library.clone().unwrap_or_else(machine_glibc);
    let above = above_c_library(binaries, built, &has);

    let root = &self.places.deploy_root;
    let mut marked = built_here(root, &has, machines);

    if above.is_empty() {
      marked.remove(machine);
      write_built_here(root, &has, marked);

      return false;
    }

    let named = above
      .iter()
      .map(|(binary, needed)| format!("{binary} (glibc {needed})"))
      .collect::<Vec<_>>();

    let line = match fallback {
      BuildFallback::Here => &DEPLOY.run.built_above_c_library,
      _ => &DEPLOY.run.built_above_moves_on,
    };

    self.say(&fill_marks(
      line,
      &[("machine", machine), ("binaries", &named.join(", ")), ("has", &has)],
    ));
    marked.insert(machine.to_owned(), named);
    write_built_here(root, &has, marked);

    for (binary, _) in &above {
      let _ = std::fs::remove_file(built.join(binary));
    }

    true
  }

  // A declared step of a phase run from the release, with its time; what it came to.
  fn declared_step(&self, step: &DeployStep, release: &Path) -> StepRan {
    self.step(&StepAsk {
      id: step.id.clone(),
      command: shell_words(&step.command),
      cwd: release.to_path_buf(),
      lane: None,
      env: Vec::new(),
      build: false,
      stays: None,
    })
  }

  // Whether the `bot` service came up: the declared health answered before the unit gave up starting and
  // before the declared bound passed, where one is declared, and the unit is read running; why not where it
  // did not, said with what was read of it.
  async fn came_up(&self, bot: &str) -> Option<BootFailure> {
    let said = &DEPLOY.run;
    let deploy = &self.repo.declaration.deploy;
    let run = |line: &[String]| self.hands.run(line, &self.places.source);
    let status = || unit_status(&run, bot);

    if let Some(health) = &deploy.health {
      let mut watch = HealthWatch::new(health, &self.places.deploy_dir, deploy.health_wait_seconds);
      let first = status();

      self.say(&fill_marks(&said.waiting, &[("health", health)]));
      watch.gave_up = Some(Box::new(move || unit_gave_up(first.as_ref(), status().as_ref())));

      let wait = wait_for_health(&watch).await;
      let failure = match wait.end {
        HealthEnd::Answered => None,
        HealthEnd::GaveUp => Some(BootFailure::NotAnswering),
        HealthEnd::RanOut => Some(BootFailure::RanOut),
      };

      if let Some(failure) = failure {
        for line in boot_report(&boot_scene(&run, bot, self.restarted_at.get(), wait)) {
          self.say(&line);
        }

        return Some(failure);
      }
    }

    self.say(&fill_marks(&said.watching, &[("unit", bot)]));

    if !self.rolling_back.get() {
      self.stage(Stage::StayUp);
    }

    if let StayUp::Fell { why, status } = stands_up(&status) {
      for line in stay_report(&run, bot, self.restarted_at.get(), &why, status) {
        self.say(&line);
      }

      return Some(BootFailure::DiedAfterStart);
    }

    None
  }

  // The service did not come up: the deploy tree rolled back onto the release that was live before where
  // that can be done, the facts sent to the hook, and the deployment failed whatever the rollback came to.
  async fn boot_failed(
    &self,
    failure: BootFailure,
    bot: &str,
    written: &DeployRecord,
    release: &Path,
    bound: &[(String, String)],
  ) -> u8 {
    let places = &self.places;
    let failed = FailedDeploy {
      commit: self.commit.clone(),
      failure,
      previous: self.previous.clone(),
      written: written.clone(),
      before_start: self.ask.before_start.is_some(),
      unit: bot.to_owned(),
      step: self.step_failed.borrow().clone(),
      waited_for: self.waited_for.borrow().clone(),
    };
    let said = |line: &str| self.say(line);
    let git = |args: &[&str], cwd: &Path| self.git(args, cwd);
    let mut tree = DeployTree {
      deploy_dir: places.deploy_dir.clone(),
      record_path: places.record.clone(),
      log_path: places.log.clone(),
      unit_dir: places.unit_dir.clone(),
      git: &git,
      say: &said,
    };
    let back = self.previous.as_ref().map(|previous| release_dir(&places.deploy_dir, &previous.commit));
    let services = Services {
      run: self,
      bot: bot.to_owned(),
      differing: back.map(|back| differing_binaries(release, &back)).unwrap_or_default(),
      bound: bound.to_vec(),
    };

    self.stage(Stage::Rollback);
    self.rolling_back.set(true);

    let outcome = roll_back(&failed, &mut tree, &services).await;
    let notice = deploy_failure_notice(&failed, &outcome);

    self.say(&notice);

    let rolled_back = matches!(outcome, Rollback::RolledBack { .. });
    let rolled_back_event = rolled_back_detail(&failed, &outcome);

    if let Some(progress) = &self.progress {
      if rolled_back_event.is_some() {
        progress.rolled_back();
      }

      progress.end(
        if rolled_back { Outcome::RolledBack } else { Outcome::Failed },
        Some(&failure_line(&failed)),
      );
    }

    // The facts go to the hook once the deployment's ending is written, so no hook stands between the
    // deployment and its end.
    if let Some(detail) = rolled_back_event {
      self.hook.send(&Event {
        name: "deploy-rolled-back",
        commit: Some(self.commit.clone()),
        summary: detail["reason"].as_str().unwrap_or_default().to_owned(),
        detail,
      });
    }

    let stage = match failure {
      BootFailure::DiedAfterStart => Stage::StayUp,
      BootFailure::StepFailed | BootFailure::ConsoleRefused => Stage::After,
      _ => Stage::Restart,
    };

    self.hook.send(&Event {
      name: "deploy-failed",
      commit: Some(self.commit.clone()),
      summary: failure_line(&failed),
      detail: json!({
        "commit": self.commit,
        "stage": serde_json::to_value(stage).unwrap_or(Value::Null),
        "reason": notice,
        "rolled_back": rolled_back,
        "journal": journal_command(&failed),
      }),
    });

    1
  }
}

// What a Cargo release build came to.
struct Compiled {
  binaries: Vec<String>,
  built: PathBuf,
  machine: Option<String>,
  trees: Vec<LaidTree>,
}

// The release of the console layer the shared versions a declaration names pin, read as the caller reads them,
// which the console probe reads a manifest by and holds its layer to (docs/deploy.md, 「The console probe」).
fn pinned_layer(repo: &Repository, ask: &DeployAsk, env: &Env) -> PinnedLayer {
  match (&repo.declaration.check.shared_versions, ask.layer_pin) {
    (Some(shared), Some(read)) => read(&shared.repository, env),
    _ => PinnedLayer::Unnamed,
  }
}

// The checks before anything changes, each a refusal where it fails: no harness's shell, and the data root and
// the backup directory where they may stand.
fn place_refusal(places: &DeployPlaces, env: &Env) -> Option<String> {
  let said = &DEPLOY.run;
  let data = &places.data_root;
  let shown = |path: &Path| path.to_string_lossy().into_owned();

  if harness_pid(env).is_some() {
    return Some(said.harness.clone());
  }

  if !data.is_absolute() {
    return Some(fill_marks(&said.data_relative, &[("data", &shown(data))]));
  }

  if let Some(tree) = git_tree_above(data) {
    return Some(fill_marks(&said.data_in_tree, &[("data", &shown(data)), ("tree", &shown(&tree))]));
  }

  if !data.exists() {
    return Some(fill_marks(&said.data_missing, &[("data", &shown(data))]));
  }

  if let Some(backups) = &places.backup_dir {
    if !backups.is_absolute() || backups.starts_with(data) {
      return Some(fill_marks(
        &said.backup_in_data,
        &[("backup", &shown(backups)), ("data", &shown(data))],
      ));
    }

    if let Some(tree) = git_tree_above(backups) {
      return Some(fill_marks(
        &said.backup_in_tree,
        &[("backup", &shown(backups)), ("tree", &shown(&tree))],
      ));
    }
  }

  None
}

// The places the declaration a commit carries gives its deployment, where the deployment can run by it in the
// places the checkout's declaration gave: a refusal where it names the repository otherwise than the checkout's
// — one repository whichever of its two names, with and without a leading `bmo-`, either side carries — stands
// the deployment elsewhere, deploys nothing, puts its backup directory where it may not stand, or links an env
// file that is missing.
fn declared_places(
  checkout: &Repository,
  declared: &Repository,
  places: &DeployPlaces,
  env: &Env,
  commit: &str,
  stands: &[PathBuf],
) -> Result<DeployPlaces, String> {
  let said = &DEPLOY.run;
  let shown = |path: &Path| path.to_string_lossy().into_owned();
  let at_commit = DeployPlaces::of(declared, env)
    .map_err(|_| fill_marks(&said.commit_no_deploy, &[("commit", &short(commit))]))?;
  let elsewhere = !same_name(&declared.name(), &checkout.name())
    || at_commit.deploy_root != places.deploy_root
    || at_commit.deploy_dir != places.deploy_dir
    || at_commit.data_root != places.data_root;

  if elsewhere {
    return Err(fill_marks(
      &said.commit_elsewhere,
      &[("commit", &short(commit)), ("source", &shown(&places.source))],
    ));
  }

  if let Some(refusal) = place_refusal(&at_commit, env) {
    return Err(refusal);
  }

  // One deploy root is one repository's: another repository whose declaration names the same root would put its tree
  // over the live one.
  if let Some(holder) = root_held_by_other(&at_commit.record, &declared.name()) {
    return Err(fill_marks(
      &said.root_held,
      &[
        ("root", &shown(&at_commit.deploy_root)),
        ("holder", &holder),
        ("name", &declared.name()),
      ],
    ));
  }

  let missing = declared.declaration.deploy.env_links.iter().find_map(|link| {
    let target = under_data(&at_commit.data_root, &link.target);

    (!target.exists() && !stands.contains(&target)).then(|| {
      fill_marks(
        &said.env_missing,
        &[("target", &shown(&target)), ("link", &link.link.to_string_lossy())],
      )
    })
  });

  missing.map_or(Ok(at_commit), Err)
}

/// The major of a version: its leading whole number, or none where it does not begin with one.
pub fn version_major(version: &str) -> Option<u64> {
  let version = version.trim().strip_prefix('v').unwrap_or(version.trim());
  let major = version.split('.').next()?;

  (!major.is_empty() && major.bytes().all(|byte| byte.is_ascii_digit()))
    .then(|| major.parse().ok())
    .flatten()
}

/// Whether a version is a major change from the one before it: both name a major and the majors differ. A
/// version absent on either side, as a first deployment has none before it, is not known to be major.
pub fn major_change(version: &str, before: &str) -> bool {
  matches!(
    (version_major(version), version_major(before)),
    (Some(now), Some(before)) if now != before
  )
}

/// The deploy run over a repository's declaration, in the places handed it; the code it ends with: 0 where
/// the commit went live, or would on a dry run, 1 where it failed or was rolled back, 2 where it was refused
/// with nothing changed.
pub async fn deploy(
  repo: &Repository,
  places: &DeployPlaces,
  ask: &DeployAsk,
  env: &Env,
  gate: &dyn Gate,
  hands: &dyn DeployHands,
  hook: &Hook,
) -> u8 {
  let code = laid(repo, places, ask, env, gate, hands, hook, Turns::default()).await;

  ended(places, ask);
  code
}

// The binaries `cargo build` makes of the workspace laid in `tree`.
fn cargo_binaries(tree: &Path) -> Result<Vec<String>, String> {
  let said = &DEPLOY.run;
  // What Cargo says of the workspace is its standard output alone, its warnings standing apart.
  let read = crate::run::command(
    &words(["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"]),
    Some(tree),
  )
  .output()
  .map_err(|why| fill_marks(&said.metadata_failed, &[("why", &why.to_string())]))?;

  if !read.status.success() {
    let why = first_chars(String::from_utf8_lossy(&read.stderr).trim(), DEPLOY.numbers.quoted_chars);

    return Err(fill_marks(&said.metadata_failed, &[("why", &why)]));
  }

  workspace_binaries(&String::from_utf8_lossy(&read.stdout))
    .map_err(|why| fill_marks(&said.metadata_failed, &[("why", &why)]))
}

// The marks left for the run's unit while it stood, taken away as it ends.
fn ended(places: &DeployPlaces, ask: &DeployAsk) {
  if let Some(unit) = ask.unit.as_deref() {
    crate::line::later_taken(&RootTurn::under(&places.deploy_root).lock, unit);

    if let Some(line) = &ask.line {
      let _guard = crate::line::cancel_guard(&line.lock);

      crate::line::cancel_taken(&line.lock, unit);
      crate::line::passed_taken(&line.lock, unit);
      crate::line::urgent_taken(&line.lock, unit);
    }
  }
}

// The commit a deployment waiting for the deploy root's turn asks for that carries the one in hand, the furthest
// on where several do (docs/deploy.md, 「The deployment line」). The remote is read again first, since a commit
// asked for after this deployment began may not be in the checkout yet. A waiting deployment a cancel has marked
// is passed over; the choice is made under the cancel lock, and every waiting deployment whose commit the one taken
// carries is marked as passed, carried by this one, so no cancel reaches a commit this deployment will lay down.
fn later_asked(run: &Laying<'_>, main: &str, lock: &Path, commit: &str) -> Option<String> {
  let source = &run.places.source;
  // Each commit asked for, with the unit of the waiting deployment asking for it where one does.
  // A rollback waiting goes back to its own release, which no later deployment carries.
  let mut asked: Vec<(String, Option<String>)> = waiting_tickets(lock, &run.repo.name())
    .into_iter()
    .filter(|ticket| !ticket.rollback)
    .filter_map(|ticket| Some((ticket.commit?, ticket.unit)))
    .collect();

  // A later commit a call left for this very deployment rather than standing a deployment of its own.
  if let Some(later) = run.ask.unit.as_deref().and_then(|unit| crate::line::later_left(lock, unit)) {
    asked.push((later, None));
  }

  if asked.is_empty() {
    return None;
  }

  let _ = run.git(&["fetch", "--quiet", "origin"], source);
  let carries =
    |later: &str, earlier: &str| run.git(&["merge-base", "--is-ancestor", earlier, later], source).ok;
  // A commit whose newest ended deployment failed in its gate would fail there again.
  let failed = |later: &str| {
    run
      .ask
      .record
      .as_deref()
      .is_some_and(|data_root| failed_gate(data_root, &run.repo.name(), later, 0).is_some())
  };
  let resolved: Vec<(String, Option<String>)> = asked
    .into_iter()
    .filter_map(|(named, unit)| {
      let resolved = run.git(&["rev-parse", "--verify", "--quiet", &format!("{named}^{{commit}}")], source);

      resolved.ok.then(|| (resolved.out.trim().to_owned(), unit))
    })
    .filter(|(later, _)| {
      later != commit
        && carries(later, commit)
        && !failed(later)
        && commit_standing(&|args| run.git(args, source), main, later) == CommitStanding::Deployable
    })
    .collect();
  let line = run.ask.line.as_ref().map(|line| line.lock.clone());
  let _guard = line.as_deref().and_then(crate::line::cancel_guard);
  let cancelled = |unit: &Option<String>| {
    line
      .as_deref()
      .zip(unit.as_deref())
      .is_some_and(|(line, unit)| crate::line::cancel_left(line, unit).is_some())
  };
  let open: Vec<&(String, Option<String>)> = resolved.iter().filter(|(_, unit)| !cancelled(unit)).collect();
  let taken = open.iter().fold(None, |furthest: Option<&String>, (later, _)| match furthest {
    Some(furthest) if !carries(later, furthest) => Some(furthest),
    _ => Some(later),
  })?;

  if let Some(line) = &line {
    let by = run.ask.unit.as_deref().unwrap_or_default();

    for (later, unit) in &open {
      if let Some(unit) = unit
        && (later == taken || carries(taken, later))
      {
        crate::line::mark_passed(line, unit, by);
      }
    }
  }

  Some(taken.clone())
}

// The turns a run that took a later commit carries into its run on that commit: its deploy root's turn, and the
// deployment line's where it took the commit once its line turn came.
#[derive(Default)]
struct Turns {
  root: Option<HeldLock>,
  line: Option<crate::line::LineHeld>,
}

// The deploy run itself, under the turns handed in: a run that took the commit of a deployment waiting behind it
// starts over on that commit, holding the turns it already has.
#[allow(clippy::too_many_arguments)]
async fn laid(
  repo: &Repository,
  places: &DeployPlaces,
  ask: &DeployAsk,
  env: &Env,
  gate: &dyn Gate,
  hands: &dyn DeployHands,
  hook: &Hook,
  turns: Turns,
) -> u8 {
  let Turns {
    root: turn,
    line: held_line,
  } = turns;
  let said = &DEPLOY.run;
  let original = places.clone();
  let mut run = Laying::new(repo, places, ask, env, hands, hook);

  // 1. Where it stands.
  if let Some(refusal) = place_refusal(places, env) {
    return run.refused(refusal);
  }

  // 2. The commit, on the remote.
  let source = &places.source;
  let fetched = run.git(&["fetch", "--quiet", "origin"], source);

  if !fetched.ok {
    return run.refused(fill_marks(
      &said.fetch_failed,
      &[("said", &first_chars(&fetched.out, DEPLOY.numbers.quoted_chars))],
    ));
  }

  let named = ask.commit.as_deref().unwrap_or("HEAD");
  let resolved = run.git(&["rev-parse", "--verify", "--quiet", &format!("{named}^{{commit}}")], source);

  if !resolved.ok {
    return run.refused(fill_marks(&said.no_commit, &[("commit", named)]));
  }

  run.commit = resolved.out.trim().to_owned();

  let dirty: Vec<String> = if ask.commit.is_none() {
    run
      .git(&["status", "--porcelain", "--untracked-files=no"], source)
      .out
      .lines()
      // The status letters may lose their leading space to the runner's trim, so no column is counted.
      .filter_map(|line| line.trim_start().split_once(' '))
      .map(|(_, name)| name.trim_start().to_owned())
      .collect()
  } else {
    Vec::new()
  };
  // Main is the checkout's declaration's: a commit naming its own branch as main would allow itself.
  let main = &repo.declaration.check.main;
  let main_branch = format!("origin/{main}");
  let standing = commit_standing(&|args| run.git(args, source), main, &run.commit);
  let lifted = ask.local_commit || ask.rollback.is_some();

  if let Some(fault) = tree_fault(&dirty, &run.commit, &standing, lifted, &main_branch) {
    return run.refused(fault);
  }

  // Where the caller's word lifted the refusal, the fact it stands for is said rather than dropped
  // (docs/deploy.md, 「What it refuses」). A rollback's commit went live once already, so it says nothing.
  if ask.rollback.is_none() {
    let commit = short(&run.commit);

    match &standing {
      CommitStanding::Deployable => {}
      CommitStanding::Unmerged(branches) => {
        let (named, rest) = shown_names(branches);

        run.warn(fill_marks(
          &said.unmerged_commit,
          &[("commit", &commit), ("branch", &main_branch), ("named", &named), ("rest", &rest)],
        ));
      }
      CommitStanding::Unpushed => run.warn(fill_marks(&said.local_commit, &[("commit", &commit)])),
    }
  }

  run.subject = run.git(&["log", "-1", "--format=%s", &run.commit], source).out.trim().to_owned();
  // The deployed version (docs/deploy.md, 「The deployed version」), read off the tags alone: the release the
  // commit's tag names, else the day's nightly after the newest release the commit reaches.
  let tags =
    |args: &[&str]| -> Vec<String> { run.git(args, source).out.lines().map(str::to_owned).collect() };
  let at = tags(&["tag", "--points-at", &run.commit]);
  let reached = tags(&["tag", "--merged", &run.commit]);

  run.version = deployed_version(&at, &reached, platform_day(hands.now_ms()));
  run.previous = read_deploy_record(&places.record);

  let commit = run.commit.clone();
  let shown = short(&commit);

  // A rollback's dry run is the judgement of its refusals in the caller's own process, which says nothing more.
  match &ask.rollback {
    Some(_) if ask.dry_run => {}
    Some(asked) => {
      let live = run
        .previous
        .as_ref()
        .map_or_else(|| said.nothing_live.clone(), |previous| short(&previous.commit));

      run.say(&fill_marks(
        &DEPLOY.going_back.going_back,
        &[
          ("commit", &shown),
          ("subject", &run.subject),
          ("live", &live),
          ("by", &asked.by),
          ("why", &asked.why),
        ],
      ));
    }
    None => {
      run.say(&fill_marks(&said.deploying, &[("commit", &shown), ("subject", &run.subject)]));

      if run.previous.as_ref().is_some_and(|previous| previous.commit == commit) {
        run.say(&fill_marks(&said.again, &[("commit", &shown)]));
      }
    }
  }

  // The unit links, judged against the commit while a refusal still changes nothing.
  let release = release_dir(&places.deploy_dir, &commit);
  let tracked = listed(run.git(&["ls-tree", "-r", "-z", "--name-only", &commit], source));

  // The commit's own declaration, which everything the run does with the commit goes by from here on, the gate
  // among it: the checkout's working tree may stand at an older commit, whose steps the commit no longer holds.
  let declared = match run.declared_at(&commit, &tracked) {
    Ok(declared) => declared,
    Err(why) => return run.refused(why),
  };

  // The settings files judged while a refusal still changes nothing, ahead of the env links that may name one.
  run.installs = match run.install_declaration_at(&commit, &tracked) {
    Ok(installs) => installs,
    Err(why) => return run.refused(why),
  };
  let judged = match run.settings(&declared.name(), &places.deploy_dir, false) {
    Ok(judged) => judged,
    Err(why) => return run.refused(why),
  };

  if !judged.refused.is_empty() {
    return run.refused(judged.refused.join("; "));
  }

  run.warn_once(judged.warnings);

  match declared_places(repo, &declared, places, env, &commit, &judged.stands) {
    Ok(at_commit) => run.places = at_commit,
    Err(why) => return run.refused(why),
  }

  run.repo = declared;

  // The checkout the deployment was asked from may go while it waits or runs, as a job's does once its work is
  // merged: from here on the repository is read through its primary checkout (docs/deploy.md, 「The releases」).
  let primary = primary_checkout(&run.places.source, &|args, cwd| run.git(args, cwd));

  if primary != run.places.source {
    run.say(&fill_marks(&said.primary, &[("checkout", &primary.to_string_lossy())]));
  }

  run.places.source = primary;

  let checkout = repo;
  let repo = &run.repo;
  let places = &run.places;
  let source = &places.source;
  let links = unit_links(&places.unit_dir);
  let (relinks, faults) = unit_link_plan(&links, &places.deploy_dir, &tracked, &|path| {
    !tracked.iter().any(|one| one == path) && release.join(path).exists()
  });

  if !faults.is_empty() {
    return run.refused(fill_marks(
      &said.unit_faults,
      &[("faults", &faults.join("; ")), ("dir", &places.unit_dir.to_string_lossy())],
    ));
  }

  if ask.rollback.is_some()
    && let Some(refusal) = run.going_back_refusal(&release)
  {
    return run.refused(refusal);
  }

  if ask.dry_run {
    let live = run
      .previous
      .as_ref()
      .map_or_else(|| said.nothing_live.clone(), |previous| short(&previous.commit));

    if ask.rollback.is_none() {
      run.say(&fill_marks(&said.dry, &[("commit", &shown), ("live", &live)]));
    }

    return 0;
  }

  // The deploy root's turn and then the deployment line, once nothing is left to refuse, both taken before the
  // progress record is begun so two deployments of one repository never write one record at once; then what
  // the deployment before it put live, read again (docs/deploy.md, 「The deployment line」). A run carrying on
  // the one whose unit it stands in takes no turn of its own: that run holds it. Where that run's process has
  // gone its lock went with it and nothing is carried, so this run takes the turn and begins its own record.
  let ticket = DeployTicket {
    first: ask.first.clone(),
    before_start: ask.before_start.is_some(),
    no_check: ask.no_check,
    rollback: ask.rollback.is_some(),
    follow: ask.follow,
    root: Some(places.deploy_root.to_string_lossy().into_owned()),
    ..DeployTicket::asked(&repo.name(), &commit, ask.unit.as_deref())
  };
  let carried =
    deploy_progress_at(&places.progress).is_some_and(|standing| standing.carried_in(ask.unit.as_deref()));
  let root = RootTurn {
    poll: ask.root_poll,
    ..RootTurn::under(&places.deploy_root)
  };
  let taken_now = turn.is_none() && !carried;

  // The deploy root's turn enrolled beside the line, so the line's service order reads who waits for it.
  if taken_now && let Some(line) = &ask.line {
    line.enrol(&root.lock);

    // Every deployment ahead of an urgent one for this turn waits on no hold either, or it would stand behind it.
    if let Some(mark) = &ask.urgent
      && let Err(why) = crate::line::mark_urgent_ahead(&line.lock, &root.lock, ask.unit.as_deref(), mark)
    {
      run.warn(fill_marks(
        &DEPLOY.hold.urgent_unwritten,
        &[("unit", ask.unit.as_deref().unwrap_or_default()), ("why", &why)],
      ));
    }
  }

  if let Some(urgent) = run.urgent.borrow().as_ref() {
    run.say(&fill_marks(&DEPLOY.hold.urgent, &[("by", &urgent.by), ("why", &urgent.why)]));
  }

  // What this deployment would lay down went live while it waited, by another deployment of the deploy root, and
  // nothing later was left for it: it ends there rather than at its turn (docs/deploy.md, 「The deployment line」).
  // The commit live, which is this deployment's own or carries it.
  let live_already = || -> Option<String> {
    let left_later = ask.unit.as_deref().and_then(|unit| crate::line::later_left(&root.lock, unit));

    if ask.rollback.is_some() || left_later.is_some() {
      return None;
    }

    let live = read_deploy_record(&places.record)?.commit;
    let contains = live == commit
      || !live.is_empty() && run.git(&["merge-base", "--is-ancestor", &commit, &live], source).ok;

    contains.then_some(live)
  };
  // A cancel left for this deployment's unit while it waits (docs/deploy.md, 「The deployment line」).
  let cancelled = || {
    let line = ask.line.as_ref()?;

    crate::line::cancel_left(&line.lock, ask.unit.as_deref()?)
  };
  let cancelled_end = |run: &Laying<'_>, mark: crate::line::CancelMark| -> u8 {
    run.refused(fill_marks(&said.cancelled, &[("by", &mark.by), ("why", &mark.why)]))
  };
  // The hold a rollback left on what this deployment would lay down (docs/deploy.md, 「The deployment line」): the
  // line refusing it, where the record says the commit, or one carrying it, is the one a rollback took the
  // repository back from.
  let held = |run: &Laying<'_>, previous: Option<&DeployRecord>| -> Option<String> {
    if ask.rollback.is_some() {
      return None;
    }

    let previous = previous?;
    let from = held_from(previous, &commit, &|later, earlier| run.carries(later, earlier))?;

    Some(fill_marks(
      &DEPLOY.going_back.held,
      &[("commit", &shown), ("live", &short(&previous.commit)), ("from", &short(from))],
    ))
  };
  let held_now = |run: &Laying<'_>| held(run, read_deploy_record(&places.record).as_ref());
  let gone = || cancelled().is_some() || live_already().is_some() || held_now(&run).is_some();
  let ended_live = |run: &Laying<'_>| -> u8 {
    if let Some(mark) = cancelled() {
      return cancelled_end(run, mark);
    }

    if let Some(refusal) = held_now(run) {
      return run.refused(refusal);
    }

    if let Some(live) = live_already() {
      run.say(&fill_marks(&said.unchanged, &[("commit", &shown), ("live", &short(&live))]));
    }

    0
  };

  let root_turn = match turn {
    Some(held) => Some(held),
    None if carried => None,
    None => match root.take_unless(&ticket, &|line| run.say(line), &gone) {
      crate::line::Waited::Held(held) => Some(held),
      crate::line::Waited::Gone => return ended_live(&run),
      crate::line::Waited::None => None,
    },
  };

  // A deployment waiting behind this one asks for a commit that carries it: that commit is put live in its
  // place, read afresh under the turn already held. A gate left out stands on a pass of this commit alone.
  if taken_now
    && !ask.no_check
    && let Some(later) = later_asked(&run, &checkout.declaration.check.main, &root.lock, &commit)
  {
    run.say(&fill_marks(&said.joined, &[("commit", &shown), ("later", &short(&later))]));

    let joined = DeployAsk {
      commit: Some(later),
      ..ask.clone()
    };

    let turns = Turns {
      root: root_turn,
      line: None,
    };

    return Box::pin(laid(checkout, &original, &joined, env, gate, hands, hook, turns)).await;
  }

  let line_taken_now = held_line.is_none() && ask.line.is_some();
  // The gate run ahead of its turn while the line is waited for, under the root's turn, which keeps what is
  // live as it stands.
  let since =
    read_deploy_record(&places.record).and_then(|previous| run.gate_since(&previous.commit, &commit));
  let ahead =
    (line_taken_now && !carried && !ask.no_check && ask.rollback.is_none() && repo.declaration.deploy.gate)
      .then(|| {
        gate.ahead(&AheadAsk {
          root: source,
          commit: &commit,
          since: since.as_deref(),
          suite: ask
            .record
            .as_deref()
            .and_then(|data| passed_suite(data, &repo.name(), &commit))
            .is_none(),
          declaration: &repo.declaration,
        })
      })
      .flatten();
  // Whether that gate failed before the seat came, which leaves the line.
  let left = std::cell::Cell::new(false);
  let gone_or_failed = || {
    let gone = gone();

    left.set(!gone && ahead.as_ref().is_some_and(|ahead| ahead.failed()));
    gone || left.get()
  };
  let line = match held_line {
    Some(held) => Some(held),
    None => match ask
      .line
      .as_ref()
      .map(|line| line.take_unless(&ticket, &|line| run.say(line), &gone_or_failed))
    {
      Some(crate::line::Waited::Held(held)) => Some(held),
      Some(crate::line::Waited::Gone) if left.get() => None,
      Some(crate::line::Waited::Gone) => {
        drop(root_turn);
        return ended_live(&run);
      }
      _ => None,
    },
  };

  if let (Some(ahead), Some(_)) = (&ahead, &line) {
    ahead.seat_came();
  }

  let early = ahead.map(|ahead| Early {
    ahead,
    since,
    left: left.get(),
  });

  // The line's turn may come long after the root's: a deployment asked meanwhile for a commit that carries this
  // one is put live in its place the same way, holding both turns, so the repository is built once for all.
  if line_taken_now
    && !carried
    && !ask.no_check
    && let Some(later) = later_asked(&run, &checkout.declaration.check.main, &root.lock, &commit)
  {
    run.say(&fill_marks(&said.joined, &[("commit", &shown), ("later", &short(&later))]));

    let joined = DeployAsk {
      commit: Some(later),
      ..ask.clone()
    };
    let turns = Turns {
      root: root_turn,
      line,
    };

    drop(early);

    return Box::pin(laid(checkout, &original, &joined, env, gate, hands, hook, turns)).await;
  }

  let _root_turn = root_turn;

  // The seat says where the gate's work goes: to its machine first, or here on this machine's own.
  gate.start_at(line.as_ref().map_or(0, |held| held.seat));

  let split;
  let gate: &dyn Gate = match (line.as_ref().is_some_and(|held| held.here), gate.here()) {
    (true, Some(work)) => {
      run.say(&said.line_here);
      split = HereWork { work, rest: gate };
      &split
    }
    _ => gate,
  };

  // The last look for a cancel, as the turns came and before the gate, under the cancel lock: a cancel read ends the
  // deployment with nothing written; otherwise it is marked as passed, so a cancel asked from here on is refused
  // rather than said done and never read.
  let last_look = ask.line.as_ref().zip(ask.unit.as_deref()).map(|(held, unit)| {
    let _guard = crate::line::cancel_guard(&held.lock);

    match crate::line::cancel_left(&held.lock, unit) {
      Some(mark) => Err(mark),
      None => {
        crate::line::mark_passed(&held.lock, unit, unit);
        Ok(())
      }
    }
  });

  if let Some(Err(mark)) = last_look {
    drop(line);

    return cancelled_end(&run, mark);
  }

  // A gate of this very commit that failed while this deployment waited would fail again: it ends here, before
  // its gate, with nothing written, since that failure was told already.
  if !ask.no_check
    && let Some(failed) = ask.record.as_deref().and_then(|data_root| {
      failed_gate(data_root, &repo.name(), &commit, ticket.asked_at.unwrap_or_default())
    })
  {
    drop(line);

    return run.refused(fill_marks(
      &said.failed_waiting,
      &[
        ("commit", &shown),
        ("unit", failed.unit_name.as_deref().unwrap_or_default()),
        ("reason", failed.reason.as_deref().unwrap_or_default()),
      ],
    ));
  }

  run.previous = read_deploy_record(&places.record);

  // What was judged before the turn, judged again against what is live now: a rollback's refusals, and the hold a
  // rollback left on a deployment.
  let refusal = match &ask.rollback {
    Some(_) => run.going_back_refusal(&release),
    None => held(&run, run.previous.as_ref()),
  };

  if let Some(refusal) = refusal {
    drop(line);

    return run.refused(refusal);
  }

  // A rollback lays down an ancestor of what is live, which is its whole purpose.
  let rolling = ask.rollback.is_some();
  // The commit live where it already contains this deployment's: the commit itself, which is what this deployment
  // would lay down, or one carrying it, where laying it down would take back what came after it, which only the
  // rollback verb does. Either way the deployment ends there with nothing laid down.
  let contained_in = run.previous.as_ref().map(|previous| previous.commit.clone()).filter(|live| {
    !rolling
      && !live.is_empty()
      && (*live == commit || run.git(&["merge-base", "--is-ancestor", &commit, live], source).ok)
  });

  // A rollback to a whole release flips onto it as it stands (docs/deploy.md, 「The releases」).
  let whole = rolling && stands_built(&release, &commit, &|args, cwd| run.git(args, cwd));

  // The deploy root holds the run's own record, log and progress file; the first deployment makes it
  // before the run begins writing there.
  let _ = std::fs::create_dir_all(&places.deploy_root);

  run.progress = Some(begin_deploy(
    &places.progress,
    &DeployStart {
      unit: ask.unit.clone(),
      pid: i64::from(std::process::id()),
      commit: Some(commit.clone()),
      plan: Stage::PLANNED
        .into_iter()
        .filter(|stage| {
          !rolling || !(*stage == Stage::Check || whole && matches!(stage, Stage::Tree | Stage::Build))
        })
        .collect(),
      now: hands.now_ms(),
      repository: Some(repo.name()),
      record: ask.record.clone(),
      rollback: ask.rollback.clone(),
      urgent: run.urgent.borrow().clone(),
    },
    now_ms,
  ));

  if let Some(live) = &contained_in {
    let line = fill_marks(&said.unchanged, &[("commit", &shown), ("live", &short(live))]);

    run.say(&line);

    if let Some(progress) = &run.progress {
      progress.end_unchanged(live, &line);
    }

    drop(line);
    return 0;
  }

  let judged = Judged {
    release: &release,
    links: &links,
    relinks: &relinks,
    whole,
    carried,
    early,
  };

  match run.lay_down(gate, line, &judged, env).await {
    Ok(()) => 0,
    Err(code) => code,
  }
}

// The machines kept as asking for a newer C library, and the binaries that did, each said once.
fn named_above(marked: &BTreeMap<String, Vec<String>>) -> (String, String) {
  let machines = marked.keys().cloned().collect::<Vec<_>>().join(", ");
  let binaries: BTreeSet<&str> = marked.values().flatten().map(String::as_str).collect();

  (machines, binaries.into_iter().collect::<Vec<_>>().join(", "))
}

// Where a deploy root keeps the machines whose last release build of its repository asked for a newer C library
// than this machine's, with this machine's library then and the binaries that asked (docs/deploy.md, 「Where a
// deployment runs」).
const BUILT_HERE_FILE: &str = "deploy-built-here.json";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuiltHere {
  c_library: String,
  // What a record naming no machine holds, which was written of the first of them.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  binaries: Vec<String>,
  #[serde(default)]
  machines: BTreeMap<String, Vec<String>>,
}

// The line saying which build step failed, with its exit code and what it said.
fn step_failed_line(id: &str, ran: &StepRan) -> String {
  fill_marks(
    &DEPLOY.run.build_failed,
    &[("step", id), ("code", &ran.code.to_string()), ("said", &ran.said)],
  )
}

// The marked machines with the binaries that asked, as kept under `has`, the library this machine still has; none
// where the deploy root keeps nothing, or kept it under another.
fn built_here(deploy_root: &Path, has: &str, machines: &[String]) -> BTreeMap<String, Vec<String>> {
  let kept: Option<BuiltHere> = std::fs::read_to_string(deploy_root.join(BUILT_HERE_FILE))
    .ok()
    .and_then(|text| serde_json::from_str(&text).ok());
  let Some(kept) = kept.filter(|kept| kept.c_library == has) else {
    return BTreeMap::new();
  };
  let mut marked = kept.machines;

  if let Some(first) = machines.first()
    && !kept.binaries.is_empty()
  {
    marked.entry(first.clone()).or_insert(kept.binaries);
  }

  marked
}

// The marks kept, or the file taken away where none is left; a write that fails costs only the next build's trip.
fn write_built_here(deploy_root: &Path, has: &str, marked: BTreeMap<String, Vec<String>>) {
  let file = deploy_root.join(BUILT_HERE_FILE);

  if marked.is_empty() {
    let _ = std::fs::remove_file(file);
    return;
  }

  let kept = BuiltHere {
    c_library: has.to_owned(),
    binaries: Vec::new(),
    machines: marked,
  };

  if let Ok(text) = serde_json::to_string(&kept) {
    let _ = std::fs::write(file, text);
  }
}
