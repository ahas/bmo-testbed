//! The shared Cargo build directory's ceiling and its enforcement (docs/deploy.md, 「The Cargo build
//! directory」). The ceiling is one size the environment sets, never more than the filesystem holding the
//! directory leaves it with the policy's room free. Once the prune's rules have run, the enforcement removes
//! rebuildable output by nine rules in order, each taking its own by least recent read, until a directory that
//! stood over its ceiling is the policy's slack below it: the shared units and the working checkouts' first, then
//! those of the working checkouts that passed a check lately, then the close benches', the deployments' checkouts'
//! last and only to the ceiling itself, never from a profile directory whose build lock a build holds, never what
//! was built or read since it was chosen, never a lock file, and never what a running deployment builds in or a
//! running program was built in. Where the machine sets the deployments' checkouts a ceiling of their own, the
//! last two rules also run on until those holding more than it are the slack below it. A rule of units leaves a
//! unit sharing a file with a build directory outside it, and the shared units' rule runs again after each kind of
//! checkout's two, taking what their emptying let go. That rule also leaves a unit one staying is built from, and
//! reads a unit as lately as whatever is built from it. What it may remove is read before the prune removes
//! anything, holding no lock, so a dry run orders it as the run does, and each removal is made through
//! [`crate::taking`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use bmo_testbed_core::close_line::close_line_checkouts;
use bmo_testbed_core::declaration::root_of;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::turn::{Env, Lane, leading_number, read_lane};

use crate::crates::{close_built_at, is_deployment_checkout};
use crate::prune::{
  UnitFingerprint, checkout_dirs, entries_of, is_cargo_lock, is_dir, name_of, processes, profile_dirs,
  read_fingerprint, unit_entries, used_at, walk_where,
};
use crate::shared_files::is_shared;
use crate::shared_units::built_from_hashes;
use crate::taking::{Gathered, Left, ReadBy, Reading, Removal, Taker};

/// The variable naming the ceiling, in gigabytes of a thousand million bytes.
pub const CEILING_VARIABLE: &str = "BMO_CARGO_TARGET_CEILING_GB";

/// The variable naming the deployments' checkouts' own ceiling, in gigabytes of a thousand million bytes.
pub const DEPLOYMENT_CEILING_VARIABLE: &str = "BMO_CARGO_TARGET_DEPLOYMENT_CEILING_GB";

const GIGABYTE: u64 = 1_000_000_000;

/// The size the ceiling is set to: the gigabytes `BMO_CARGO_TARGET_CEILING_GB` names, or the policy's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CeilingSetting {
  pub bytes: u64,
  /// Whether the environment named it.
  pub named: bool,
  /// The deployments' checkouts' own ceiling, in bytes; none, the default, leaves them to the directory's.
  pub deployments: Option<u64>,
}

impl CeilingSetting {
  /// The setting `env` names: a positive whole number of gigabytes, anything else meaning the policy's; and the
  /// deployments' own the same way, the policy's none leaving them to the directory's.
  pub fn of(env: &Env) -> Self {
    let gigabytes = |variable: &str| {
      env
        .get(variable)
        .and_then(|given| leading_number(given))
        .filter(|given| *given > 0)
        .map(|given| (given as u64).saturating_mul(GIGABYTE))
    };
    let deployments = gigabytes(DEPLOYMENT_CEILING_VARIABLE).or_else(|| {
      (PRUNE.deployment_ceiling_gigabytes > 0)
        .then(|| PRUNE.deployment_ceiling_gigabytes.saturating_mul(GIGABYTE))
    });

    match gigabytes(CEILING_VARIABLE) {
      Some(bytes) => Self {
        bytes,
        named: true,
        deployments,
      },
      None => Self {
        bytes: PRUNE.ceiling_gigabytes.saturating_mul(GIGABYTE),
        named: false,
        deployments,
      },
    }
  }
}

/// The build directory's ceiling and how it came to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ceiling {
  pub bytes: u64,
  pub setting: CeilingSetting,
  /// What the filesystem holding the directory leaves it with the room still free.
  pub fits: u64,
  /// The free space the ceiling always leaves: the policy's, or more where a placement floor asks for it.
  pub room: u64,
  /// How far below a ceiling it stands over the enforcement empties the directory, in percent of that ceiling.
  pub slack_percent: u64,
}

impl Ceiling {
  /// The ceiling of a directory holding `held` on a filesystem where this account may write `free` more: the
  /// setting, never more than what leaves the room free there, the room the policy's or, where this machine is
  /// placed on under a `floor` in bytes, that floor and the policy's margin, the larger.
  pub fn of(setting: CeilingSetting, held: u64, free: u64, floor: Option<u64>) -> Self {
    let room = Self::room_over(floor);
    let fits = held.saturating_add(free).saturating_sub(room);

    Self {
      bytes: setting.bytes.min(fits),
      setting,
      fits,
      room,
      slack_percent: PRUNE.ceiling_slack_percent,
    }
  }

  /// The free space a ceiling always leaves on a machine placed on under `floor`, if it is.
  pub fn room_over(floor: Option<u64>) -> u64 {
    let margin = PRUNE.placed_disk_margin_gigabytes.saturating_mul(GIGABYTE);
    let policy = PRUNE.ceiling_room_gigabytes.saturating_mul(GIGABYTE);

    floor.map_or(policy, |floor| policy.max(floor.saturating_add(margin)))
  }

  // What the enforcement empties a holding of `held` to under the ceiling `limit`: the slack below it where
  // the holding stands over it.
  fn emptied_to(&self, held: u64, limit: u64) -> u64 {
    if held <= limit {
      return limit;
    }

    let slack = u128::from(limit) * u128::from(self.slack_percent.min(100)) / 100;

    limit - slack as u64
  }
}

/// What keeps output from the enforcement whatever its turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HeldBy {
  /// A build holds the build lock of the profile directory it stands in.
  BuildLock,
  /// A running deployment builds in the checkout's directory.
  Deployment,
  /// A program built in the directory is running.
  Program,
  /// A command run in the checkout holds a seat of the machine's turn or waits for one.
  Turn,
  /// A close of the checkout stands in its repository's close line.
  CloseLine,
}

impl HeldBy {
  /// How the event's payload names it (docs/boundary.md, 「Events」).
  pub fn code(self) -> &'static str {
    match self {
      Self::BuildLock => "build-lock",
      Self::Deployment => "deployment",
      Self::Program => "program",
      Self::Turn => "turn",
      Self::CloseLine => "close-line",
    }
  }

  /// How the prune's lines name it.
  pub fn words(self) -> &'static str {
    let said = &VERBS.prune;

    match self {
      Self::BuildLock => &said.by_build_lock,
      Self::Deployment => &said.by_deployment,
      Self::Program => &said.by_program,
      Self::Turn => &said.by_turn,
      Self::CloseLine => &said.by_close_line,
    }
  }
}

/// A directory whose output the enforcement left because something holds it, with about how much disk that
/// output holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
  pub path: PathBuf,
  pub by: HeldBy,
  pub bytes: u64,
}

/// What keeps output from the enforcement whatever its turn.
#[derive(Clone, Debug, Default)]
pub struct Keepers {
  /// The directories under the build root's `checkouts/` that a running deployment builds in.
  pub deploying: HashSet<PathBuf>,
  /// The executables of the running processes.
  pub running: Vec<PathBuf>,
  /// The directories under the build root's `checkouts/` of the checkouts whose command holds a seat of the
  /// machine's turn or waits for one: a suite's test binaries stand there from its build until its last crate
  /// has run, and a close's check waits its turn over the build it will run on.
  pub turns: HashSet<PathBuf>,
  /// The directories under the build root's `checkouts/` of the checkouts standing in a close line.
  pub closing: HashSet<PathBuf>,
}

impl Keepers {
  /// What keeps output in the build directory at `root`: the directories of the checkouts and build trees
  /// `deploying` names;
  /// every program running; the checkouts of every command holding or waiting for the machine's turn as `env`
  /// finds its lanes; and the checkouts standing in a close line under `data_root`.
  pub fn read(root: &Path, env: &Env, data_root: &Path, deploying: &[PathBuf]) -> Self {
    let turns = Lane::ALL.iter().flat_map(|lane| {
      let queue = read_lane(env, *lane);

      queue.holders.into_iter().chain(queue.waiting).map(|entry| entry.checkout)
    });

    Self {
      deploying: checkout_dirs(root, deploying),
      running: processes().into_iter().filter_map(|process| process.exe).collect(),
      turns: build_dirs_of(root, turns),
      closing: build_dirs_of(root, close_line_checkouts(data_root)),
    }
  }

  /// What keeps the directory under the build root's `checkouts/` apart from its build locks.
  pub(crate) fn holder_of(&self, dir: &Path) -> Option<HeldBy> {
    if self.deploying.contains(dir) {
      return Some(HeldBy::Deployment);
    }

    if self.turns.contains(dir) {
      return Some(HeldBy::Turn);
    }

    if self.closing.contains(dir) {
      return Some(HeldBy::CloseLine);
    }

    self.running.iter().any(|exe| exe.starts_with(dir)).then_some(HeldBy::Program)
  }
}

// The directories under the build root that the checkouts these paths stand in build in.
fn build_dirs_of(root: &Path, paths: impl IntoIterator<Item = String>) -> HashSet<PathBuf> {
  let checkouts: Vec<PathBuf> = paths
    .into_iter()
    .filter(|path| !path.is_empty())
    .filter_map(|path| root_of(Path::new(&path)))
    .collect();

  checkout_dirs(root, &checkouts)
}

/// One removal the enforcement may make.
struct Candidate {
  removal: Removal,
  /// When anything in it was last read or changed, by the files [`ReadBy`] counts, or where its rule keeps what
  /// is built from, when anything built from it last was.
  read: i64,
  /// A unit's fingerprint directory.
  fingerprint: Option<PathBuf>,
  /// What its fingerprint names, where its rule keeps what is built from.
  unit: UnitFingerprint,
  /// How long the longest chain of units built on it is, so those go first among removals read alike.
  rank: usize,
  paths: Vec<PathBuf>,
  /// The directory a running deployment or program keeps it by.
  dir: PathBuf,
}

/// What the candidates of one reading share: what is gone, whose times count and what they are read for.
struct Gone(HashSet<PathBuf>, Reading);

impl Candidate {
  // The removal of `paths`, read with whatever `gone` holds left out.
  fn of(paths: Vec<PathBuf>, profiles: Vec<PathBuf>, dir: &Path, gone: &Gone, read_by: ReadBy) -> Self {
    let mut read = i64::MIN;
    let mut gathered = Gathered::default();

    for path in &paths {
      walk_where(path, &|path| !gone.holds(path), &mut |path, held| {
        if read_by == ReadBy::EveryFile || !is_shared(held) {
          read = read.max(used_at(held));
        }

        gathered.note(path, held, read_by, gone.1);
      });
    }

    Self {
      removal: Removal::of(paths.clone(), profiles, dir, gathered),
      read,
      fingerprint: None,
      unit: UnitFingerprint::default(),
      rank: 0,
      paths,
      dir: dir.to_path_buf(),
    }
  }
}

impl Gone {
  fn holds(&self, path: &Path) -> bool {
    path.ancestors().any(|at| self.0.contains(at))
  }
}

/// How many of the removals still standing are built from the unit of each fingerprint value.
#[derive(Default)]
struct BuiltOn(HashMap<String, usize>);

impl BuiltOn {
  // The values a removal's unit is built from, each once and none of its own.
  fn values(candidate: &Candidate) -> HashSet<&String> {
    let unit = &candidate.unit;

    unit.dependencies.iter().filter(|value| !unit.values.contains(value)).collect()
  }

  fn of<'a>(candidates: impl IntoIterator<Item = &'a Candidate>) -> Self {
    let mut built_on = Self::default();

    for value in candidates.into_iter().flat_map(Self::values) {
      *built_on.0.entry(value.clone()).or_default() += 1;
    }

    built_on
  }

  // Whether a removal's unit stays for this rule: one still standing is built from it, or it did not read.
  fn holds(&self, candidate: &Candidate) -> bool {
    let unit = &candidate.unit;

    unit.unread || unit.values.iter().any(|value| self.0.get(value).is_some_and(|count| *count > 0))
  }

  fn take(&mut self, candidate: &Candidate) {
    for value in Self::values(candidate) {
      if let Some(count) = self.0.get_mut(value) {
        *count = count.saturating_sub(1);
      }
    }
  }
}

// A unit that did not read whole is built from what its version in the store names as well.
fn stand_unread_on_their_versions(units: &mut [Candidate]) {
  let mut values: HashMap<String, Vec<String>> = HashMap::new();

  for unit in units.iter() {
    if let Some(name) = unit.fingerprint.as_deref().and_then(Path::file_name)
      && let Some((_, hash)) = name.to_string_lossy().rsplit_once('-')
    {
      values.entry(hash.to_owned()).or_default().extend(unit.unit.values.iter().cloned());
    }
  }

  for unit in units.iter_mut().filter(|unit| unit.unit.unread) {
    let Some(dir) = &unit.fingerprint else { continue };
    let named = built_from_hashes(dir).into_iter().filter_map(|hash| values.get(&hash));

    unit.unit.dependencies.extend(named.flatten().cloned());
  }
}

// Each unit's fingerprint read, and each unit dated as lately as whatever is built from it and ranked after it.
fn read_as_built_from(units: &mut [Candidate]) {
  fn visit(at: usize, built_from: &[Vec<usize>], seen: &mut [bool], ordered: &mut Vec<usize>) {
    if std::mem::replace(&mut seen[at], true) {
      return;
    }

    for dependency in &built_from[at] {
      visit(*dependency, built_from, seen, ordered);
    }

    ordered.push(at);
  }

  for unit in units.iter_mut() {
    if let Some(dir) = &unit.fingerprint {
      unit.unit = read_fingerprint(dir);
    }
  }

  stand_unread_on_their_versions(units);

  let mut by_value: HashMap<String, Vec<usize>> = HashMap::new();

  for (at, unit) in units.iter().enumerate() {
    for value in &unit.unit.values {
      by_value.entry(value.clone()).or_default().push(at);
    }
  }

  let built_from: Vec<Vec<usize>> = units
    .iter()
    .enumerate()
    .map(|(at, unit)| {
      BuiltOn::values(unit)
        .into_iter()
        .filter_map(|value| by_value.get(value))
        .flatten()
        .copied()
        .filter(|dependency| *dependency != at)
        .collect()
    })
    .collect();
  let mut seen = vec![false; units.len()];
  let mut ordered = Vec::new();

  for at in 0..units.len() {
    visit(at, &built_from, &mut seen, &mut ordered);
  }

  for at in ordered.into_iter().rev() {
    let (read, rank) = (units[at].read, units[at].rank + 1);

    for &dependency in &built_from[at] {
      units[dependency].read = units[dependency].read.max(read);
      units[dependency].rank = units[dependency].rank.max(rank);
    }
  }
}

/// One rule of the enforcement: the output it may remove, in no order, and how its line names it.
trait Rule {
  /// How the prune's line names what it removes.
  fn words(&self) -> &'static str;

  /// What it may remove from the build directory at `root`, leaving out whatever `gone` holds.
  fn candidates(&self, root: &Path, gone: &Gone) -> Vec<Candidate>;

  /// Whether it leaves a removal sharing a file with what stays, which would free little of what it holds.
  fn leaves_linked(&self) -> bool {
    false
  }

  /// The name its line gives one removal, where it names them.
  fn named(&self, _candidate: &Candidate) -> Option<String> {
    None
  }
}

// Every unit in the profile directory that `gone` has not taken, `dir` keeping it.
fn units_of(profile: &Path, dir: &Path, gone: &Gone, read_by: ReadBy) -> Vec<Candidate> {
  let mut units: BTreeMap<String, (Vec<PathBuf>, Option<PathBuf>)> = BTreeMap::new();

  for found in unit_entries(profile) {
    if !gone.holds(&found.path) {
      let (paths, fingerprint) = units.entry(found.hash).or_default();

      paths.push(found.path);
      *fingerprint = fingerprint.take().or(found.fingerprint);
    }
  }

  units
    .into_values()
    .map(|(paths, fingerprint)| {
      let mut unit = Candidate::of(paths, vec![profile.to_path_buf()], dir, gone, read_by);

      unit.fingerprint = fingerprint;
      unit
    })
    .collect()
}

// The directories under `checkouts/` that `gone` has not taken: the live checkouts' own.
fn live_checkouts(root: &Path, gone: &Gone) -> Vec<PathBuf> {
  entries_of(&root.join("checkouts"))
    .iter()
    .filter(|entry| is_dir(entry) && !gone.holds(&entry.path()))
    .map(|entry| entry.path())
    .collect()
}

/// A unit in a profile directory standing at the build root itself.
struct SharedUnits;

impl Rule for SharedUnits {
  fn words(&self) -> &'static str {
    &VERBS.prune.shared_units
  }

  fn candidates(&self, root: &Path, gone: &Gone) -> Vec<Candidate> {
    let mut units: Vec<Candidate> = profile_dirs(root)
      .iter()
      .flat_map(|profile| units_of(profile, profile, gone, ReadBy::EveryFile))
      .collect();

    read_as_built_from(&mut units);
    units
  }

  fn leaves_linked(&self) -> bool {
    true
  }
}

/// What a live checkout's directory is to the enforcement, in the order it takes from them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
  Working,
  /// A working checkout that passed a check lately, so it may be waiting to land.
  Passed,
  /// A close bench, whose build the next close of its repository goes on from.
  Close,
  Deployment,
}

// How the live checkouts' directories are told apart at `now`, `passed` the directories of those that passed a
// check lately.
pub(crate) struct Kinds {
  pub now: i64,
  pub passed: HashSet<PathBuf>,
}

impl Kinds {
  pub(crate) fn of(&self, dir: &Path) -> Kind {
    if is_deployment_checkout(dir, self.now) {
      Kind::Deployment
    } else if close_built_at(dir, self.now).is_some() {
      Kind::Close
    } else if self.passed.contains(dir) {
      Kind::Passed
    } else {
      Kind::Working
    }
  }

  // The live checkouts' directories of one kind.
  fn checkouts(&self, root: &Path, gone: &Gone, kind: Kind) -> Vec<PathBuf> {
    live_checkouts(root, gone).into_iter().filter(|dir| self.of(dir) == kind).collect()
  }
}

/// A unit in a profile directory of a live checkout's directory, its dependencies as much as its own crates, of
/// the checkouts of one kind.
struct CheckoutUnits<'a> {
  kind: Kind,
  kinds: &'a Kinds,
}

impl Rule for CheckoutUnits<'_> {
  fn words(&self) -> &'static str {
    match self.kind {
      Kind::Working => &VERBS.prune.checkout_units,
      Kind::Passed => &VERBS.prune.passed_units,
      Kind::Close => &VERBS.prune.close_units,
      Kind::Deployment => &VERBS.prune.deployment_units,
    }
  }

  fn candidates(&self, root: &Path, gone: &Gone) -> Vec<Candidate> {
    self
      .kinds
      .checkouts(root, gone, self.kind)
      .iter()
      .flat_map(|checkout| {
        profile_dirs(checkout)
          .into_iter()
          .flat_map(|profile| units_of(&profile, checkout, gone, ReadBy::OwnFiles))
      })
      .collect()
  }

  fn leaves_linked(&self) -> bool {
    true
  }
}

/// Whatever else a live checkout's profile directories hold but Cargo's lock files, a checkout at a time, of the
/// checkouts of one kind.
struct CheckoutDirectories<'a> {
  kind: Kind,
  kinds: &'a Kinds,
}

impl Rule for CheckoutDirectories<'_> {
  fn words(&self) -> &'static str {
    match self.kind {
      Kind::Working => &VERBS.prune.checkout_dirs,
      Kind::Passed => &VERBS.prune.passed_dirs,
      Kind::Close => &VERBS.prune.close_dirs,
      Kind::Deployment => &VERBS.prune.deployment_dirs,
    }
  }

  fn candidates(&self, root: &Path, gone: &Gone) -> Vec<Candidate> {
    self
      .kinds
      .checkouts(root, gone, self.kind)
      .into_iter()
      .filter_map(|checkout| {
        let profiles = profile_dirs(&checkout);
        let paths: Vec<PathBuf> = profiles
          .iter()
          .flat_map(|profile| entries_of(profile))
          .filter(|entry| !is_cargo_lock(&name_of(entry)) && !gone.holds(&entry.path()))
          .map(|entry| entry.path())
          .collect();

        (!paths.is_empty()).then(|| {
          let mut emptying = Candidate::of(paths, profiles, &checkout, gone, ReadBy::OwnFiles);

          emptying.removal = emptying.removal.emptying_its_checkout();
          emptying
        })
      })
      .collect()
  }

  fn named(&self, candidate: &Candidate) -> Option<String> {
    candidate.dir.file_name().map(|name| name.to_string_lossy().into_owned())
  }
}

/// What one rule of the enforcement removed, or would.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enforced {
  pub words: &'static str,
  pub count: usize,
  pub bytes: u64,
  /// The removals it names, where it names them.
  pub names: Vec<String>,
}

/// What the enforcement of the ceiling came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enforcement {
  pub ceiling: Ceiling,
  /// What the directory held before it.
  pub before: u64,
  /// What it empties the directory to: the ceiling, or the slack below it.
  pub target: u64,
  /// What the directory holds after it, as the disk each removal frees counts it.
  pub after: u64,
  /// Each rule that ran, in its order; none where the directory stood under its ceiling.
  pub rules: Vec<Enforced>,
  /// What holds the rest, where it stays over; none otherwise.
  pub holders: Vec<Holder>,
}

impl Enforcement {
  /// Whether the directory stays over its ceiling.
  pub fn over(&self) -> bool {
    self.after > self.ceiling.bytes
  }
}

// One rule's removals in its order of least recent read, each with the name its line gives it, and whether it takes
// from the deployments' checkouts, which their own ceiling may hold as well as the directory's.
struct RulePlan {
  words: &'static str,
  candidates: Vec<(Candidate, Option<String>)>,
  deployments: bool,
  leaves_linked: bool,
  built_on: BuiltOn,
}

impl RulePlan {
  fn read(rule: &dyn Rule, deployments: bool, root: &Path, gone: &Gone) -> Self {
    let mut candidates = rule.candidates(root, gone);

    candidates.sort_by(|one, other| {
      (one.read, one.rank)
        .cmp(&(other.read, other.rank))
        .then_with(|| one.paths.cmp(&other.paths))
    });

    Self {
      words: rule.words(),
      built_on: BuiltOn::of(&candidates),
      candidates: candidates
        .into_iter()
        .map(|candidate| {
          let name = rule.named(&candidate);

          (candidate, name)
        })
        .collect(),
      deployments,
      leaves_linked: rule.leaves_linked(),
    }
  }
}

/// What the enforcement of the ceiling may remove from a build directory, read before anything is removed, so
/// neither the prune's rules nor the enforcement's own removals make what is left look read.
pub struct CeilingPlan {
  ceiling: Ceiling,
  held: u64,
  /// The shared units' rule, where the directory stands over its ceiling.
  shared: Option<RulePlan>,
  /// The units' and directories' rules of each kind of checkout, in the order the enforcement takes them.
  kinds: Vec<[RulePlan; 2]>,
  /// What the deployments' checkouts hold, where the machine sets them a ceiling of their own.
  deployments_held: u64,
}

impl CeilingPlan {
  /// Whether the directory holds more than its ceiling, or its deployments' checkouts more than the ceiling the
  /// machine sets them, so the enforcement has something to remove.
  pub fn is_over(&self) -> bool {
    self.held > self.ceiling.bytes
      || self.ceiling.setting.deployments.is_some_and(|limit| self.deployments_held > limit)
  }

  /// What the enforcement may remove from the build directory at `root`, which holds `held` before the prune's
  /// rules remove any of the paths `gone` names, its deployments' checkouts judged at `now` and `passed` the
  /// checkouts that passed a check lately: each rule's removals in its order of least recent read, the working
  /// checkouts' rules read only where `held` is over `ceiling` and the deployments' checkouts' also where they
  /// hold more than the ceiling the machine sets them.
  pub fn of(
    root: &Path,
    gone: &[&Path],
    ceiling: Ceiling,
    held: u64,
    now: i64,
    passed: &[PathBuf],
    reading: Reading,
  ) -> Self {
    let gone = Gone(gone.iter().map(|path| path.to_path_buf()).collect(), reading);
    let kinds = Kinds {
      now,
      passed: checkout_dirs(root, passed),
    };
    let over = held > ceiling.bytes;
    let deployments_held = ceiling.setting.deployments.map_or(0, |_| {
      kinds
        .checkouts(root, &gone, Kind::Deployment)
        .iter()
        .map(|dir| {
          let seen = Candidate::of(profile_dirs(dir), Vec::new(), dir, &gone, ReadBy::OwnFiles);

          seen.removal.files().iter().map(|file| file.bytes).sum::<u64>()
        })
        .sum()
    });
    let deployments_over = ceiling.setting.deployments.is_some_and(|limit| deployments_held > limit);
    let of_kind = |kind| {
      let deployments = kind == Kind::Deployment;
      let units = CheckoutUnits {
        kind,
        kinds: &kinds,
      };
      let directories = CheckoutDirectories {
        kind,
        kinds: &kinds,
      };

      [
        RulePlan::read(&units, deployments, root, &gone),
        RulePlan::read(&directories, deployments, root, &gone),
      ]
    };
    let shared = over.then(|| RulePlan::read(&SharedUnits, false, root, &gone));
    let mut taken = Vec::new();

    if over {
      taken.extend([Kind::Working, Kind::Passed, Kind::Close]);
    }

    // The deployments' checkouts come last, for the directory's ceiling as much as for their own.
    if over || deployments_over {
      taken.push(Kind::Deployment);
    }

    Self {
      ceiling,
      held,
      shared,
      kinds: taken.into_iter().map(of_kind).collect(),
      deployments_held,
    }
  }

  /// The ceiling enforced: where the directory held more than its ceiling before the prune's rules, emptied to
  /// the slack below it, the deployments' checkouts' rules only to the ceiling itself, and their own ceiling,
  /// where they held more than it, to the slack below that. Each rule's removals are made in its order, the next
  /// rule beginning only where the one before leaves more to empty, passing over a removal that frees nothing,
  /// that by a rule of units shares a file with what stays, or that by the shared units' rule a unit staying is
  /// built from; the shared units' rule run again after each kind of checkout's two, the deployments' checkouts'
  /// two rules last. Each removal is made through `taker`, after whatever it has removed already; one it leaves
  /// stays, and the next is taken.
  pub fn enforce(self, taker: &mut Taker<'_>) -> Enforcement {
    let ceiling = self.ceiling;
    let before = self.held.saturating_sub(taker.freed());
    let mut enforcing = Enforcing {
      taker,
      ceiling,
      target: ceiling.emptied_to(self.held, ceiling.bytes),
      deployments_target: (ceiling.setting.deployments)
        .map(|limit| ceiling.emptied_to(self.deployments_held, limit)),
      after: before,
      deployments_after: self.deployments_held,
      holders: BTreeMap::new(),
    };
    let mut shared = self.shared;
    let mut enforced: Vec<Enforced> = shared.iter_mut().filter_map(|rule| enforcing.run(rule)).collect();

    for kind in self.kinds {
      for mut rule in kind {
        enforced.extend(enforcing.run(&mut rule));
      }

      // The shared units' line stands first and counts every run of its rule.
      if let Some(again) = shared.as_mut().and_then(|rule| enforcing.run(rule))
        && let Some(first) = enforced.first_mut()
      {
        first.count += again.count;
        first.bytes += again.bytes;
      }
    }

    let holders = if enforcing.after > ceiling.bytes {
      enforcing
        .holders
        .into_iter()
        .map(|((path, by), files)| Holder {
          path,
          by,
          bytes: files.values().sum(),
        })
        .collect()
    } else {
      Vec::new()
    };

    Enforcement {
      ceiling,
      before,
      target: enforcing.target,
      after: enforcing.after,
      rules: enforced,
      holders,
    }
  }
}

// The enforcement under way: what is left of the two holdings, and what holds output back.
struct Enforcing<'a, 'take> {
  taker: &'a mut Taker<'take>,
  ceiling: Ceiling,
  /// What every rule but the deployments' checkouts' two empties the directory to.
  target: u64,
  /// What the deployments' checkouts are emptied to, where the machine sets them a ceiling of their own.
  deployments_target: Option<u64>,
  after: u64,
  deployments_after: u64,
  holders: BTreeMap<(PathBuf, HeldBy), HashMap<(u64, u64), u64>>,
}

impl Enforcing<'_, '_> {
  // A rule stops once the directory is down to its target, one of the deployments' checkouts' once the directory
  // is under its ceiling and they are down to their own target.
  fn is_under(&self, deployments: bool) -> bool {
    if !deployments {
      return self.after <= self.target;
    }

    self.after <= self.ceiling.bytes
      && self.deployments_target.is_none_or(|target| self.deployments_after <= target)
  }

  // What a run of the rule removed, none where it had no need to run; a removal made leaves the rule.
  fn run(&mut self, rule: &mut RulePlan) -> Option<Enforced> {
    if self.is_under(rule.deployments) {
      return None;
    }

    let mut done = Enforced {
      words: rule.words,
      count: 0,
      bytes: 0,
      names: Vec::new(),
    };
    let RulePlan {
      candidates,
      deployments,
      leaves_linked,
      built_on,
      ..
    } = rule;
    let (deployments, leaves_linked) = (*deployments, *leaves_linked);

    candidates.retain(|(candidate, name)| {
      if self.is_under(deployments) {
        return true;
      }

      let links = self.taker.links();
      let files = candidate.removal.files();

      if links.frees(files) == 0
        || built_on.holds(candidate)
        || (leaves_linked && links.linked_elsewhere(files))
      {
        return true;
      }

      let was = self.taker.freed();
      let taken = self.taker.take(&candidate.removal);
      let freed = self.taker.freed() - was;

      self.after = self.after.saturating_sub(freed);

      if deployments {
        self.deployments_after = self.deployments_after.saturating_sub(freed);
      }

      match taken {
        Ok(_) => {
          built_on.take(candidate);
          done.count += 1;
          done.bytes += freed;
          done.names.extend(name.clone());
          false
        }
        Err(Left::Held(path, by)) => {
          let held = self.holders.entry((path, by)).or_default();

          held.extend(candidate.removal.files().iter().map(|file| (file.inode, file.bytes)));
          true
        }
        Err(Left::Gone) => {
          built_on.take(candidate);
          false
        }
        // What is built from it stays held, as it does itself.
        Err(Left::Used | Left::Unmoved(..)) => false,
      }
    });

    Some(done)
  }
}
