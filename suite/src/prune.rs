//! What no build stands on any more in the shared Cargo build directory, and its removal (docs/deploy.md,
//! 「The Cargo build directory」). A unit is everything Cargo names by one hash: its fingerprint, its outputs and
//! its build script's directory. A unit of a checkout's own crates goes once no live checkout's record names it
//! and it was built more than the grace ago; any other once none of its files has been read or changed for the
//! span. A unit that stays keeps every unit it was built from, and a unit a live checkout's target directory
//! holds a hard link to stays. The caller takes the build locks with [`take_prune_locks`], which waits for none, and
//! holds them while it plans and removes; nothing goes from a profile directory whose lock a build holds.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{DirEntry, Metadata};
use std::io::Read as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_core::declaration::root_of;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::queue::try_flock;
use bmo_testbed_core::release_target::is_release_target;
use serde_json::Value;

use crate::compile_cache::GATE_DIR_NAME;
use crate::crates::{
  CHECKOUT_RECORD_NAME, checkout_target_name, close_built_at, deployment_built_at, is_deployment_checkout,
  put_in_place, resolved,
};
use crate::own_binary::BINARY;
use crate::shared_files::{Walked, is_shared};
use crate::shared_units::VERSION_NAME;
use crate::superseded::{
  BUILT_UNITS_NAME, CARGO_BUILD_LOCK_NAME, HeldBuildLock, UNIT_DIRS, read_record, recorded_units, unit_hash,
};

/// The folder of the build directory holding each checkout's own build directory.
pub(crate) const CHECKOUTS_DIR_NAME: &str = "checkouts";

/// The folder of a checkout's build directory holding the build directory of each project built apart from it.
pub const PROJECTS_DIR_NAME: &str = "projects";

pub const HOUR_MS: i64 = 60 * 60 * 1000;

pub const DAY_MS: i64 = 24 * HOUR_MS;

pub const MINUTE_MS: i64 = 60 * 1000;

/// The mark at the build root whose modification time says when its last prune ended (docs/deploy.md, 「The
/// Cargo build directory」).
pub const PRUNED_MARK_NAME: &str = ".prune-ended";

/// The mark at the build root whose modification time says when the last trim of its filesystem began.
pub const TRIMMED_MARK_NAME: &str = ".trim-began";

/// The file at the build root a trim holds locked while it runs, so no second one starts.
pub const TRIM_LOCK_NAME: &str = ".trim-lock";

/// The mark at the build root whose modification time says when `cargo-target-over-ceiling` last went out for it,
/// standing only while the directory stays over its ceiling.
pub const OVER_SENT_MARK_NAME: &str = ".over-ceiling-sent";

/// The mark at the build root whose modification time says when `placed-disk-low` last went out from it, standing
/// only while a disk of the placed machine stays below its floor.
pub const PLACED_LOW_SENT_MARK_NAME: &str = ".placed-disk-low-sent";

/// The mark at the build root whose modification time says when `build-disk-low` last went out for it, standing
/// until the disk holding it has recovered above its floor by the policy's margin.
pub const BUILD_LOW_SENT_MARK_NAME: &str = ".build-disk-low-sent";

/// The mark at the build root whose modification time says when the last sweep of the placed machines began.
pub const PLACED_SWEPT_MARK_NAME: &str = ".placed-swept";

/// The file at the build root holding, in whole bytes, the free disk a machine placing runs on this one asks of it
/// (docs/deploy.md, 「The Cargo build directory」).
pub const PLACED_FLOOR_NAME: &str = ".placed-disk-floor";

/// The placement floor laid at the build root `root`; none where no file stands there or it does not read.
pub fn placed_floor(root: &Path) -> Option<u64> {
  std::fs::read_to_string(root.join(PLACED_FLOOR_NAME)).ok()?.trim().parse().ok()
}

/// When the mark at `path` was last written, in milliseconds since the epoch; none where it stands nowhere.
pub fn marked_at(path: &Path) -> Option<i64> {
  let modified = std::fs::metadata(path).ok()?.modified().ok()?;

  Some(
    modified
      .duration_since(std::time::UNIX_EPOCH)
      .map_or(0, |since| since.as_millis() as i64),
  )
}

/// The mark at `path` written afresh, so its modification time says now.
pub fn mark(path: &Path) {
  put_in_place(path, |made| std::fs::write(made, ""));
}

/// One unit a prune removes: its hash and every path in the build directory that carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrunedUnit {
  pub hash: String,
  pub paths: Vec<PathBuf>,
}

/// What a prune removes from the build directory.
#[derive(Clone, Debug, Default)]
pub struct PrunePlan {
  pub units: Vec<PrunedUnit>,
  /// A crate's incremental sessions and their locks, which carry no unit hash, or the crate's whole incremental
  /// directory where every one of them goes.
  pub incremental: Vec<PathBuf>,
  /// A file a build handed back into a profile directory of the build directory itself.
  pub loose: Vec<PathBuf>,
  /// The build directory of a checkout, or of a project built apart from one, that no longer exists.
  pub checkouts: Vec<PathBuf>,
  /// Everything else a clear of the whole directory removes; a prune by age leaves it empty.
  pub cleared: Vec<PathBuf>,
  /// The whole `target/` directory of a live checkout or of a project built apart from it, which every build
  /// belongs to the shared directory rather than: a build typed outside the Cargo verb left it, and no build
  /// reads it any more. Never the shared directory itself, never one a Cargo process or a testbed run is working
  /// in, and never a deployment's build tree's, which carries the release build's mark.
  pub stray_targets: Vec<PathBuf>,
  /// About how much disk removing them frees: the allocated size of each file none of whose links stays.
  pub bytes: u64,
}

impl PrunePlan {
  /// Every path the plan removes.
  pub fn paths(&self) -> Vec<&Path> {
    self
      .checkouts
      .iter()
      .chain(self.units.iter().flat_map(|unit| unit.paths.iter()))
      .chain(&self.incremental)
      .chain(&self.loose)
      .chain(&self.cleared)
      .chain(&self.stray_targets)
      .map(PathBuf::as_path)
      .collect()
  }

  /// The plan carried out; a path already gone or one that cannot be removed is passed over, and so is a stray
  /// `target/` that is no stray any more: the reading between the plan and its removal can take minutes, in
  /// which a deployment may mark it or a build begin in it.
  pub fn apply(&self) {
    for path in self.paths() {
      if self.stray_targets.iter().any(|stray| stray == path) && !still_stray(path) {
        continue;
      }

      remove_path(path);
    }
  }

  // The plan with the disk removing its paths frees counted.
  fn measured(mut self) -> Self {
    let mut walked = Walked::default();

    for path in self.paths() {
      walked.add(path);
    }

    self.bytes = walked.freed();
    self
  }
}

/// The file or directory at `path` removed, a directory with everything under it; one already gone or that
/// cannot be removed is passed over.
pub(crate) fn remove_path(path: &Path) {
  let removed = match std::fs::symlink_metadata(path) {
    Ok(held) if held.is_dir() => std::fs::remove_dir_all(path),
    Ok(_) => std::fs::remove_file(path),
    Err(_) => Ok(()),
  };

  drop(removed);
}

pub(crate) fn entries_of(dir: &Path) -> Vec<DirEntry> {
  std::fs::read_dir(dir).map(|read| read.flatten().collect()).unwrap_or_default()
}

pub(crate) fn is_dir(entry: &DirEntry) -> bool {
  entry.file_type().is_ok_and(|kind| kind.is_dir())
}

pub(crate) fn name_of(entry: &DirEntry) -> String {
  entry.file_name().to_string_lossy().into_owned()
}

// Every path at and under `path`, with what lstat says of it; a link is never followed.
pub(crate) fn walk(path: &Path, visit: &mut dyn FnMut(&Path, &Metadata)) {
  walk_where(path, &|_| true, visit);
}

/// Every path at and under `path` that `keep` lets in, with what lstat says of it, nothing under a path it
/// leaves out; a link is never followed.
pub(crate) fn walk_where(
  path: &Path,
  keep: &dyn Fn(&Path) -> bool,
  visit: &mut dyn FnMut(&Path, &Metadata),
) {
  if !keep(path) {
    return;
  }

  let Ok(held) = std::fs::symlink_metadata(path) else { return };

  visit(path, &held);

  if held.is_dir() {
    for entry in entries_of(path) {
      walk_where(&entry.path(), keep, visit);
    }
  }
}

fn modified_ms(held: &Metadata) -> i64 {
  held.mtime() * 1000 + held.mtime_nsec() / 1_000_000
}

fn accessed_ms(held: &Metadata) -> i64 {
  held.atime() * 1000 + held.atime_nsec() / 1_000_000
}

/// When one file was last read or changed, in milliseconds since the epoch, a directory by its change time
/// alone, since the listing a prune reads it by moves its access time. This is the one reading of "read" the
/// prune knows: the span of its rules and the order its ceiling is enforced in are both judged by it.
pub(crate) fn used_at(held: &Metadata) -> i64 {
  if held.is_dir() { modified_ms(held) } else { modified_ms(held).max(accessed_ms(held)) }
}

/// When anything at or under `path` was last read or changed, by [`used_at`].
pub fn last_use(path: &Path) -> i64 {
  let mut newest = i64::MIN;

  walk(path, &mut |_, held| newest = newest.max(used_at(held)));

  newest
}

// The same of a checkout's unit: a shared file's times move as any other checkout reads it.
fn last_own_use(path: &Path) -> i64 {
  let mut newest = i64::MIN;

  walk(path, &mut |_, held| {
    if !is_shared(held) {
      newest = newest.max(used_at(held));
    }
  });

  newest
}

/// When anything at or under `path` was last changed, by modification time alone.
pub fn last_change(path: &Path) -> i64 {
  let mut newest = i64::MIN;

  walk(path, &mut |_, held| newest = newest.max(modified_ms(held)));

  newest
}

// A file read without moving its access time, so a prune never makes what it read look used; a plain read
// where the kernel refuses that, as it does for a file of another owner.
pub(crate) fn read_quietly(path: &Path) -> std::io::Result<String> {
  let quiet = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOATIME).open(path);
  let mut file = match quiet {
    Err(why) if why.raw_os_error() == Some(libc::EPERM) => std::fs::File::open(path)?,
    opened => opened?,
  };
  let mut text = String::new();

  file.read_to_string(&mut text)?;

  Ok(text)
}

/// What one fingerprint directory says: the fingerprint values its unit stands under, and those of the units
/// it was built from, each as the decimal the unit's JSON names it by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnitFingerprint {
  pub values: Vec<String>,
  pub dependencies: Vec<String>,
  /// Whether something it records did not read, so it may stand under or on more than is named here.
  pub unread: bool,
}

// A fingerprint value as Cargo writes it into a unit's hash file: the 64-bit number's bytes, least significant
// first, in hex.
pub(crate) fn fingerprint_value(hex: &str) -> Option<String> {
  if hex.len() != 16 || !hex.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
    return None;
  }

  let number = u64::from_str_radix(hex, 16).ok()?;

  Some(u64::from_le_bytes(number.to_be_bytes()).to_string())
}

/// A unit's fingerprint directory read: beside each kind of output Cargo keeps a hash file and its JSON, whose
/// `deps` name every unit it was built from by that unit's fingerprint value, fourth.
pub fn read_fingerprint(dir: &Path) -> UnitFingerprint {
  let mut read = UnitFingerprint {
    unread: std::fs::read_dir(dir).is_err(),
    ..UnitFingerprint::default()
  };

  for entry in entries_of(dir) {
    let name = name_of(&entry);
    let Some(stem) = name.strip_suffix(".json") else { continue };

    if name == VERSION_NAME || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
      continue;
    }

    // A file Cargo is not writing any more but left half made.
    let value = read_quietly(&dir.join(stem)).ok().and_then(|hash| fingerprint_value(hash.trim()));
    let recorded = read_quietly(&entry.path())
      .ok()
      .and_then(|text| serde_json::from_str::<Value>(&text).ok());

    read.unread |= value.is_none() || recorded.is_none();
    let Some(recorded) = recorded else { continue };

    read.values.extend(value);

    for dependency in recorded["deps"].as_array().into_iter().flatten() {
      match &dependency[3] {
        Value::Number(value) => read.dependencies.push(value.to_string()),
        Value::String(value) => read.dependencies.push(value.clone()),
        _ => {}
      }
    }
  }

  read
}

// The checkout path a checkout's target directory records, if it can be read.
fn recorded_checkout(dir: &Path) -> Option<String> {
  read_quietly(&dir.join(CHECKOUT_RECORD_NAME)).ok()
}

// Whether a recorded path names a checkout that exists and whose target directory is the one named `dir_name`.
fn records_live(recorded: &str, dir_name: &str) -> bool {
  Path::new(recorded).exists() && checkout_target_name(Path::new(recorded)) == dir_name
}

// Whether a checkout's target directory belongs to a checkout that no longer exists: its recorded path is gone
// or names another directory, or, with no record, nothing in it moved within the span.
fn checkout_gone(dir: &Path, cutoff: i64) -> bool {
  let name = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();

  match recorded_checkout(dir) {
    Some(recorded) => !records_live(&recorded, &name),
    None => last_use(dir) < cutoff,
  }
}

/// A live checkout's own `target/` where it stands apart from the shared build directory at `shared`, or none:
/// every build belongs to the shared directory, so a checkout's own `target/` is a stray a build typed outside
/// the Cargo verb left. Never the shared directory itself, nor one containing or contained by it, nor one a
/// Cargo process or a testbed run is working in, nor a deployment's build tree's, the release build's own target directory.
fn stray_target(checkout_root: &Path, shared: &Path) -> Option<PathBuf> {
  let target = checkout_root.join("target");
  let resolved_target = resolved(&target);

  if !target.is_dir() {
    return None;
  }

  if resolved_target == *shared
    || shared.starts_with(&resolved_target)
    || resolved_target.starts_with(shared)
  {
    return None;
  }

  still_stray(&target).then_some(target)
}

// Whether the `target/` at `target`, a checkout's or a project's inside one, is still a stray as it stands now:
// neither it nor its checkout's carries a release build's mark, and no Cargo process and no testbed run is
// working in that checkout.
fn still_stray(target: &Path) -> bool {
  target.parent().is_some_and(|folder| {
    let checkout = root_of(folder).unwrap_or_else(|| folder.to_path_buf());

    !is_release_target(target)
      && !is_release_target(&checkout.join("target"))
      && !build_or_run_in(&checkout)
  })
}

/// A process as `/proc` shows it to this account: the name of the program it was started as, its working
/// directory and its executable, each where it reads.
pub(crate) struct Process {
  pub program: String,
  pub cwd: Option<PathBuf>,
  pub exe: Option<PathBuf>,
}

/// Every process `/proc` shows but this one.
pub(crate) fn processes() -> Vec<Process> {
  let own = std::process::id().to_string();
  let Ok(procs) = std::fs::read_dir("/proc") else {
    return Vec::new();
  };

  procs
    .flatten()
    .filter_map(|entry| {
      let name = entry.file_name();
      let pid = name
        .to_str()
        .filter(|pid| pid.bytes().all(|byte| byte.is_ascii_digit()) && *pid != own)?;
      let base = Path::new("/proc").join(pid);
      let first = std::fs::read(base.join("cmdline")).unwrap_or_default();
      let program = first.split(|byte| *byte == 0).next().unwrap_or_default();

      Some(Process {
        program: Path::new(&*String::from_utf8_lossy(program))
          .file_name()
          .map(|program| program.to_string_lossy().into_owned())
          .unwrap_or_default(),
        cwd: std::fs::read_link(base.join("cwd")).ok(),
        exe: std::fs::read_link(base.join("exe")).ok(),
      })
    })
    .collect()
}

/// Whether a Cargo process or a testbed run is working in the checkout at `root`, so its `target/` is left
/// alone: a process of the program `cargo` or `bmo-testbed` whose working directory is at or under the
/// checkout, as `/proc` says of it.
fn build_or_run_in(root: &Path) -> bool {
  let root = resolved(root);

  processes().iter().any(|process| {
    (process.program == "cargo" || process.program == BINARY)
      && process.cwd.as_ref().is_some_and(|cwd| cwd.starts_with(&root))
  })
}

// The build directories of the projects built apart from the checkout whose build directory is `checkout`.
fn project_dirs(checkout: &Path) -> Vec<PathBuf> {
  entries_of(&checkout.join(PROJECTS_DIR_NAME))
    .iter()
    .filter(|entry| is_dir(entry))
    .map(DirEntry::path)
    .collect()
}

/// The `target/` directories of the live checkouts and projects recorded under `root`, each a stray the prune
/// removes where it stands apart from the shared directory, no build is working in it and no deployment marked
/// it as its release build's own.
fn stray_targets(root: &Path) -> Vec<PathBuf> {
  let shared = resolved(root);
  let mut strays: Vec<PathBuf> = entries_of(&root.join(CHECKOUTS_DIR_NAME))
    .iter()
    .flat_map(|entry| std::iter::once(entry.path()).chain(project_dirs(&entry.path())))
    .filter_map(|dir| {
      let recorded = recorded_checkout(&dir)?;

      records_live(&recorded, &dir.file_name()?.to_string_lossy())
        .then(|| stray_target(Path::new(&recorded), &shared))
        .flatten()
    })
    .collect();

  strays.sort();
  strays
}

/// The profile directories of the build directory, outside `checkouts/`: each one holding fingerprints, or, where
/// Cargo keeps a unit whole under `build/`, that folder beside Cargo's build lock. They stand in the build
/// directory itself or, for a build of a named target, in that target's folder there; those of a checkout's
/// projects stand so in each project's own directory.
pub fn profile_dirs(root: &Path) -> Vec<PathBuf> {
  let mut dirs: Vec<PathBuf> = entries_of(root)
    .iter()
    .filter(|entry| {
      is_dir(entry) && ![CHECKOUTS_DIR_NAME, GATE_DIR_NAME].contains(&name_of(entry).as_str())
    })
    .flat_map(|entry| {
      let path = entry.path();

      if name_of(entry) == PROJECTS_DIR_NAME {
        return project_dirs(root).iter().flat_map(|project| profile_dirs(project)).collect();
      }

      if is_profile_dir(&path) {
        return vec![path];
      }

      entries_of(&path)
        .iter()
        .filter(|inside| is_dir(inside) && is_profile_dir(&inside.path()))
        .map(DirEntry::path)
        .collect()
    })
    .collect();

  dirs.sort();
  dirs
}

fn is_profile_dir(dir: &Path) -> bool {
  dir.join(".fingerprint").exists()
    || (dir.join("build").exists() && dir.join(CARGO_BUILD_LOCK_NAME).exists())
}

/// One unit folder of the layout that keeps a unit whole: `build/<package>/<hash>`.
pub(crate) struct UnitFolder {
  pub package: String,
  pub hash: String,
  pub path: PathBuf,
}

pub(crate) fn unit_folders(profile: &Path) -> Vec<UnitFolder> {
  let mut found = Vec::new();

  for package in entries_of(&profile.join("build")) {
    let name = name_of(&package);

    // A name carrying a hash is a unit's own folder in the other layout.
    if unit_hash(&name).is_some() {
      continue;
    }

    for unit in entries_of(&package.path()) {
      let hash = name_of(&unit);

      if is_dir(&unit) && is_hash(&hash) {
        found.push(UnitFolder {
          package: name.clone(),
          hash,
          path: unit.path(),
        });
      }
    }
  }

  found
}

/// Whether a name is a unit's sixteen hex digits and nothing else.
pub(crate) fn is_hash(name: &str) -> bool {
  name.len() == 16 && name.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// One path of a profile directory Cargo names by a unit hash.
pub(crate) struct UnitEntry {
  pub hash: String,
  pub path: PathBuf,
  /// Whether it stands in the profile directory itself, handed back there by a build.
  pub handed: bool,
  pub package: Option<String>,
  pub fingerprint: Option<PathBuf>,
}

/// Every path in the profile directory Cargo names by a unit hash: those of its unit directories, its unit
/// folders, and the files a build handed back into the profile directory itself under one.
pub(crate) fn unit_entries(profile: &Path) -> Vec<UnitEntry> {
  let mut found = Vec::new();

  for dir in UNIT_DIRS {
    for entry in entries_of(&profile.join(dir)) {
      let name = name_of(&entry);
      let Some(hash) = unit_hash(&name) else { continue };
      let records = dir == ".fingerprint" && is_dir(&entry);

      found.push(UnitEntry {
        hash: hash.to_owned(),
        path: entry.path(),
        handed: false,
        package: records.then(|| name[..name.len() - hash.len() - 1].to_owned()),
        fingerprint: records.then(|| entry.path()),
      });
    }
  }

  for folder in unit_folders(profile) {
    let fingerprint = folder.path.join("fingerprint");

    found.push(UnitEntry {
      hash: folder.hash,
      handed: false,
      package: Some(folder.package),
      fingerprint: fingerprint.is_dir().then_some(fingerprint),
      path: folder.path,
    });
  }

  for entry in entries_of(profile) {
    let name = name_of(&entry);

    if !is_dir(&entry)
      && !name.starts_with('.')
      && let Some(hash) = unit_hash(&name)
    {
      found.push(UnitEntry {
        hash: hash.to_owned(),
        path: entry.path(),
        handed: true,
        package: None,
        fingerprint: None,
      });
    }
  }

  found
}

// A file a build handed back into a profile directory under no unit hash.
fn is_loose(entry: &DirEntry) -> bool {
  let name = name_of(entry);

  !is_dir(entry) && !name.starts_with('.') && unit_hash(&name).is_none()
}

struct UnitFiles {
  paths: Vec<PathBuf>,
  used: i64,
  built: i64,
  // Held by a hard link in a live checkout's target directory.
  live: bool,
}

/// What a prune judges every profile directory by, apart from its spans.
struct Standing {
  // The inodes a live checkout's target directories hold.
  live_inodes: HashSet<u64>,
  // The units live checkouts' records name, as `<profile>:<hash>`.
  recorded: HashSet<String>,
  // When a unit whose files are at the paths was last used.
  used: fn(&Path) -> i64,
}

/// The times a profile directory's output must be older than to go, its spans counted back from one moment.
#[derive(Clone, Copy)]
struct Cutoffs {
  // When a unit or a loose file must have been last read.
  unread: i64,
  // When incremental state must have been last changed.
  incremental: i64,
  // When a unit of a checkout's own crates no record names must have been built.
  own: i64,
}

impl Cutoffs {
  fn back_from(at: i64, older_than_ms: i64, incremental_older_than_ms: i64) -> Self {
    Self {
      unread: at - older_than_ms,
      incremental: at - incremental_older_than_ms,
      own: at - PRUNE.own_grace_hours * HOUR_MS,
    }
  }
}

// `base` is the build directory the profile stands in, which the records name its profile from.
fn plan_profile(base: &Path, profile: &Path, cutoffs: Cutoffs, standing: &Standing, plan: &mut PrunePlan) {
  let Cutoffs {
    unread: cutoff,
    incremental: incremental_cutoff,
    own: own_cutoff,
  } = cutoffs;
  let mut units: BTreeMap<String, UnitFiles> = BTreeMap::new();
  let mut fingerprints: HashMap<String, UnitFingerprint> = HashMap::new();
  let mut packages: HashMap<String, String> = HashMap::new();
  let mut add = |hash: &str, path: PathBuf| {
    let unit = units.entry(hash.to_owned()).or_insert(UnitFiles {
      paths: Vec::new(),
      used: i64::MIN,
      built: i64::MIN,
      live: false,
    });
    walk(&path, &mut |_, held| {
      unit.live |= held.is_file() && standing.live_inodes.contains(&held.ino());
    });
    unit.used = unit.used.max((standing.used)(&path));
    unit.built = unit.built.max(last_change(&path));
    unit.paths.push(path);
  };

  for found in unit_entries(profile) {
    add(&found.hash, found.path);

    if let Some(dir) = found.fingerprint {
      fingerprints.insert(found.hash.clone(), read_fingerprint(&dir));
    }

    if let Some(package) = found.package {
      packages.insert(found.hash, package);
    }
  }

  for entry in entries_of(profile) {
    if is_loose(&entry) && last_use(&entry.path()) < cutoff {
      plan.loose.push(entry.path());
    }
  }

  // A build reads a crate's incremental state again only while the crate keeps its hash and its session is the
  // latest: a session and its lock go once nothing in them changed for the incremental span, judged by
  // modification time alone, since a session is written once and only read after; a crate whose every session
  // goes goes whole, as the directory of a hash a moved lock left behind does.
  for krate in entries_of(&profile.join("incremental")) {
    if !is_dir(&krate) {
      continue;
    }

    let sessions: Vec<PathBuf> = entries_of(&krate.path()).iter().map(DirEntry::path).collect();
    let stale: Vec<PathBuf> =
      sessions.iter().filter(|path| last_change(path) < incremental_cutoff).cloned().collect();

    if stale.len() == sessions.len() {
      plan.incremental.push(krate.path());
    } else {
      plan.incremental.extend(stale);
    }
  }

  // A checkout's own crates are the packages the records' units belong to. Their units stay while a record
  // names them or for the grace after they were built, however lately they were read; any other unit while it
  // was used within the span.
  let profile_name = profile.strip_prefix(base).unwrap_or(profile).to_string_lossy();
  let named = |hash: &str| standing.recorded.contains(&format!("{profile_name}:{hash}"));
  let own: HashSet<&String> =
    packages.iter().filter(|(hash, _)| named(hash)).map(|(_, package)| package).collect();
  let stays = |hash: &str, unit: &UnitFiles| {
    if unit.live {
      return true;
    }

    if packages.get(hash).is_some_and(|package| own.contains(package)) {
      named(hash) || unit.built >= own_cutoff
    } else {
      unit.used >= cutoff
    }
  };

  // What stays, with every unit those were built from, followed through the fingerprint values their
  // fingerprints name.
  let by_value: HashMap<&str, &str> = fingerprints
    .iter()
    .flat_map(|(hash, fingerprint)| {
      fingerprint.values.iter().map(move |value| (value.as_str(), hash.as_str()))
    })
    .collect();
  let mut kept: HashSet<&str> = HashSet::new();
  let mut pending: Vec<&str> = units
    .iter()
    .filter(|(hash, unit)| stays(hash, unit))
    .map(|(hash, _)| hash.as_str())
    .collect();

  while let Some(hash) = pending.pop() {
    if !kept.insert(hash) {
      continue;
    }

    for value in fingerprints
      .get(hash)
      .map(|fingerprint| fingerprint.dependencies.as_slice())
      .unwrap_or_default()
    {
      if let Some(dependency) = by_value.get(value.as_str())
        && !kept.contains(dependency)
      {
        pending.push(dependency);
      }
    }
  }

  let gone: Vec<PrunedUnit> = units
    .iter()
    .filter(|(hash, _)| !kept.contains(hash.as_str()))
    .map(|(hash, unit)| {
      let mut paths = unit.paths.clone();

      paths.sort();

      PrunedUnit {
        hash: hash.clone(),
        paths,
      }
    })
    .collect();

  plan.units.extend(gone);
}

/// What a prune of the build directory at `root` removes, leaving alone what was read or changed within
/// `older_than_ms` of `now`, and incremental state changed within `incremental_older_than_ms`; a deployment's
/// checkout counted back from its last deployment's build instead, a close bench's from its last close's, and nothing of the directories the running
/// deployments' checkouts and build trees `deploying` build in. Nothing goes from a profile directory outside
/// `held`, nor whole from a checkout's directory holding one; none plans as though the prune held every lock.
pub fn plan_prune(
  root: &Path,
  older_than_ms: i64,
  now: i64,
  incremental_older_than_ms: i64,
  deploying: &[PathBuf],
  held: Option<&HashSet<PathBuf>>,
) -> PrunePlan {
  let cutoff = now - older_than_ms;
  let mut plan = PrunePlan::default();
  let mut live_inodes = HashSet::new();
  let mut recorded = HashSet::new();
  let mut live_checkouts = Vec::new();
  let mut hold_links = |dir: &Path| {
    walk(dir, &mut |_, held| {
      if held.is_file() {
        live_inodes.insert(held.ino());
      }
    });
  };

  for entry in entries_of(&root.join(CHECKOUTS_DIR_NAME)) {
    if !is_dir(&entry) {
      continue;
    }

    let dir = entry.path();

    if checkout_gone(&dir, cutoff) {
      if holds_every_profile(held, &dir) {
        plan.checkouts.push(dir);
      }
    } else {
      hold_links(&dir);
      live_checkouts.push(dir.clone());

      // A record of an earlier form names its units with no places; they are as much what it stands on.
      let read = read_record(&dir.join(BUILT_UNITS_NAME));

      recorded.extend(recorded_units(&read.record));
      recorded.extend(read.stale);
    }
  }

  let standing = Standing {
    live_inodes,
    recorded,
    used: last_use,
  };
  let cutoffs = |at: i64| Cutoffs::back_from(at, older_than_ms, incremental_older_than_ms);

  for profile in profile_dirs(root).iter().filter(|profile| holds(held, profile)) {
    plan_profile(root, profile, cutoffs(now), &standing, &mut plan);
  }

  // A live checkout builds in its own directory, so its files' standing there keeps none of them: what stays is
  // what its record names and what a build read within the spans, as at the build root. A deployment's checkout
  // is read only when its repository deploys, so its spans count back from its last deployment's build, which
  // keeps what that build stood on however long ago it ran; a running deployment's directory loses nothing.
  let within = Standing {
    live_inodes: HashSet::new(),
    recorded: standing.recorded.clone(),
    used: last_own_use,
  };
  let deploying = checkout_dirs(root, deploying);

  for checkout in live_checkouts.iter().filter(|checkout| !deploying.contains(*checkout)) {
    let deployed = deployment_built_at(checkout).filter(|_| is_deployment_checkout(checkout, now));
    let counted_from = deployed.max(close_built_at(checkout, now)).map_or(now, |at| at.min(now));

    // A removed project's directory goes whole, as a removed checkout's does, and nothing apart from it.
    let gone: Vec<PathBuf> = project_dirs(checkout)
      .into_iter()
      .filter(|project| checkout_gone(project, counted_from - older_than_ms))
      .collect();

    for profile in profile_dirs(checkout)
      .iter()
      .filter(|profile| holds(held, profile) && !gone.iter().any(|project| profile.starts_with(project)))
    {
      plan_profile(checkout, profile, cutoffs(counted_from), &within, &mut plan);
    }

    plan
      .checkouts
      .extend(gone.into_iter().filter(|project| holds_every_profile(held, project)));
  }

  // Every build belongs to the shared directory, so the own `target/` of a live checkout or of a project is a
  // stray the prune takes away whole, unless a build is working in it or it is a deployment's release build's own.
  plan.stray_targets.extend(stray_targets(root));
  plan.measured()
}

/// The directories under the build root at `root` that the checkouts at `checkouts` build in.
pub(crate) fn checkout_dirs(root: &Path, checkouts: &[PathBuf]) -> HashSet<PathBuf> {
  checkouts
    .iter()
    .map(|checkout| root.join(CHECKOUTS_DIR_NAME).join(checkout_target_name(checkout)))
    .collect()
}

// Whether the prune may remove from the profile directory: none for `held` stands for every lock.
fn holds(held: Option<&HashSet<PathBuf>>, profile: &Path) -> bool {
  held.is_none_or(|held| held.contains(profile))
}

// Whether the prune may remove the checkout's directory whole.
fn holds_every_profile(held: Option<&HashSet<PathBuf>>, checkout: &Path) -> bool {
  profile_dirs(checkout).iter().all(|profile| holds(held, profile))
}

/// The lock files Cargo keeps in a profile directory and their queues, which a clear and the ceiling's
/// enforcement leave standing so a build waiting on one meets the same file once the prune lets it go.
pub(crate) fn is_cargo_lock(name: &str) -> bool {
  name.strip_prefix(".cargo-").is_some_and(|rest| rest.contains("lock"))
}

/// Everything in the build directory at `root` but the locks of its profile directories and the compile cache's
/// gate: every compiled unit, every checkout's target directory and whatever else stands there. Every checkout builds afresh after it, so
/// it is run only when asked. What stands outside `held` stays, as in [`plan_prune`].
pub fn plan_clear(root: &Path, held: Option<&HashSet<PathBuf>>) -> PrunePlan {
  let mut plan = PrunePlan::default();

  // Read before the checkouts' target directories, whose records name them, are planned away.
  plan.stray_targets.extend(stray_targets(root));

  let profiles: HashSet<PathBuf> = profile_dirs(root).into_iter().collect();

  for entry in entries_of(root) {
    let path = entry.path();

    if name_of(&entry) == CHECKOUTS_DIR_NAME {
      let checkouts = entries_of(&path).into_iter().map(|checkout| checkout.path());

      plan.checkouts.extend(checkouts.filter(|checkout| holds_every_profile(held, checkout)));
    } else if profiles.contains(&path) {
      clear_profile(&path, held, &mut plan);
    } else if profiles.iter().any(|profile| profile.starts_with(&path)) {
      // A target's folder stays, its profile directories cleared as any other.
      for inside in entries_of(&path).iter().map(DirEntry::path) {
        if profiles.contains(&inside) {
          clear_profile(&inside, held, &mut plan);
        } else {
          plan.cleared.push(inside);
        }
      }
    } else if ![GATE_DIR_NAME, TRIM_LOCK_NAME].contains(&name_of(&entry).as_str()) {
      plan.cleared.push(path);
    }
  }

  plan.measured()
}

// Everything in the profile directory but Cargo's lock files, where the prune holds its lock.
fn clear_profile(profile: &Path, held: Option<&HashSet<PathBuf>>, plan: &mut PrunePlan) {
  if !holds(held, profile) {
    return;
  }

  plan.cleared.extend(
    entries_of(profile)
      .iter()
      .filter(|inside| !is_cargo_lock(&name_of(inside)))
      .map(DirEntry::path),
  );
}

/// Whether the disk the build directory stands on keeps access times, which the whole prune is judged by.
pub fn keeps_access_times(root: &Path) -> bool {
  let asked = Command::new("findmnt")
    .args(["--noheadings", "--output", "OPTIONS", "--target"])
    .arg(root)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output();

  match asked {
    Ok(asked) if asked.status.success() => !String::from_utf8_lossy(&asked.stdout)
      .trim()
      .split(',')
      .any(|option| option == "noatime"),
    _ => true,
  }
}

/// About how much disk everything under `root` holds: each file's allocated size, counted once however many
/// links it has.
pub fn directory_bytes(root: &Path) -> u64 {
  let mut counted = HashSet::new();
  let mut bytes = 0;

  walk(root, &mut |_, held| {
    if held.is_file() && counted.insert(held.ino()) {
      bytes += held.blocks() * 512;
    }
  });

  bytes
}

/// Cargo's build locks as one prune holds them, let go when this is dropped.
pub struct PruneLocks {
  /// The profile directories whose lock the prune holds.
  pub held: HashSet<PathBuf>,
  /// The profile directories to be left as they stand, a build holding their lock.
  pub left: Vec<PathBuf>,
  _locks: Vec<HeldBuildLock>,
}

/// Cargo's build lock in each profile directory of the build directory at `root`, each asked for once: a prune
/// waiting on one while it holds others would stall every build that needs those.
pub fn take_prune_locks(root: &Path) -> PruneLocks {
  let mut taken = PruneLocks {
    held: HashSet::new(),
    left: Vec::new(),
    _locks: Vec::new(),
  };
  // Each checkout builds in a directory of its own, so its profile directories carry locks of their own.
  let checkouts = entries_of(&root.join(CHECKOUTS_DIR_NAME))
    .into_iter()
    .filter(is_dir)
    .map(|entry| entry.path());
  let profiles = profile_dirs(root).into_iter().chain(checkouts.flat_map(|dir| profile_dirs(&dir)));

  for profile in profiles {
    match try_flock(&profile.join(CARGO_BUILD_LOCK_NAME)) {
      Some(lock) => {
        taken._locks.push(HeldBuildLock(lock));
        taken.held.insert(profile);
      }
      None => taken.left.push(profile),
    }
  }

  taken
}

/// What the disk a path stands on has free for this account, in bytes; nought where it cannot be read.
pub fn disk_free_bytes(path: &Path) -> u64 {
  let Ok(named) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else {
    return 0;
  };
  // SAFETY: an all-zero `statvfs` is a valid value of the plain C struct the call writes into.
  let mut read: libc::statvfs = unsafe { std::mem::zeroed() };

  // SAFETY: the path is a NUL-terminated string that lives through the call, and the struct is ours.
  if unsafe { libc::statvfs(named.as_ptr(), &raw mut read) } != 0 {
    return 0;
  }

  read.f_bavail.saturating_mul(read.f_frsize)
}
