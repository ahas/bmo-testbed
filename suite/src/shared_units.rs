//! One store of registry units a machine, the profile directories of the build root itself (docs/deploy.md,
//! 「The Cargo build directory」): before Cargo runs, the units a checkout's lock can use are laid into its
//! build directory, and once a build has passed, its registry units are given to the store. A unit's libraries
//! and build script programs are one file both sides link, with no write permission; the rest is copied.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{File, Permissions};
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::queue::try_flock;
use bmo_testbed_core::turn::{Env, process_env};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::cargo::{CargoInvocation, WRAPPER_VARIABLE};
use crate::compile_cache::{GATE_DIR_NAME, wrapper_path};
use crate::prune::{
  CHECKOUTS_DIR_NAME, UnitFingerprint, entries_of, fingerprint_value, is_dir, name_of, profile_dirs,
  read_fingerprint, read_quietly, remove_path, unit_entries,
};
use crate::superseded::{CARGO_BUILD_LOCK_NAME, HeldBuildLock, UNIT_DIRS};

/// The file in a checkout's build directory naming the packages it was last laid for.
pub const LAID_NAME: &str = "shared-laid.json";

/// The file in a checkout's build directory naming when the store was last given its units.
pub const GIVEN_NAME: &str = "shared-given.json";
// Raised where giving changes what it gives back, so every checkout gives whole once under the new rule.
const GIVING_RULE: u32 = 2;

/// The file in a unit's fingerprint directory naming its version and the versions it was built from.
pub const VERSION_NAME: &str = "shared-unit.json";

const FINGERPRINT_DIR: &str = ".fingerprint";
// The file Cargo writes as a unit's compile or build script run starts.
const INVOKED_NAME: &str = "invoked.timestamp";
// A name no unit hash is in, so no prune or build takes a fingerprint being copied for a unit.
const MAKING_NAME: &str = "shared-unit-making";
const TARGET_VARIABLE: &str = "CARGO_BUILD_TARGET";
const LOCK_POLL: Duration = Duration::from_millis(100);

/// One build's two sides: the tree whose lock names the packages, the build directory it compiles in, the store
/// it shares with, and the profile directories the command builds in, from either of the two.
#[derive(Clone, Debug)]
pub struct Sharing {
  pub tree: PathBuf,
  pub build_dir: PathBuf,
  pub store: PathBuf,
  pub cargo_home: PathBuf,
  pub profiles: Vec<PathBuf>,
}

/// The profile directories, under a build directory, of the Cargo command `args`: the host's, and each target's
/// it names or `CARGO_BUILD_TARGET` does.
pub fn built_profiles(args: &[String], env_target: Option<&str>) -> Vec<PathBuf> {
  let split = args.iter().position(|arg| arg == "--").unwrap_or(args.len());
  let words = &args[..split];
  let values = |flag: &'static str| {
    words.iter().enumerate().filter_map(move |(at, word)| {
      if word == flag {
        words.get(at + 1).map(String::as_str)
      } else {
        word.strip_prefix(flag)?.strip_prefix('=')
      }
    })
  };
  let release = words.iter().any(|word| word == "--release" || word == "-r")
    || words.first().is_some_and(|first| first == "bench");
  let profile = match values("--profile").next_back() {
    Some("dev" | "test") => "debug",
    Some("bench") => "release",
    Some(named) => named,
    None if release => "release",
    None => "debug",
  };

  std::iter::once(PathBuf::from(profile))
    .chain(values("--target").chain(env_target).map(|target| Path::new(target).join(profile)))
    .collect::<BTreeSet<_>>()
    .into_iter()
    .collect()
}

// A profile directory's place in `Sharing::profiles`, and a unit's hash.
type Key = (usize, String);

struct Unit {
  package: Option<String>,
  fingerprint: Option<PathBuf>,
  // Every path of the unit but its fingerprint directory.
  paths: Vec<PathBuf>,
  read: UnitFingerprint,
}

struct Units {
  by_key: BTreeMap<Key, Unit>,
  by_value: HashMap<String, Key>,
}

impl Units {
  fn read(base: &Path, profiles: &[PathBuf]) -> Self {
    let mut by_key: BTreeMap<Key, Unit> = BTreeMap::new();

    for (at, profile) in profiles.iter().enumerate() {
      for entry in unit_entries(&base.join(profile)) {
        // A unit folder of the other layout stands in a package's folder; such a unit is not shared.
        let in_unit_dir = entry
          .path
          .parent()
          .and_then(Path::file_name)
          .is_some_and(|parent| UNIT_DIRS.iter().any(|dir| parent == *dir));

        if entry.handed || !in_unit_dir {
          continue;
        }

        let unit = by_key.entry((at, entry.hash)).or_insert_with(|| Unit {
          package: None,
          fingerprint: None,
          paths: Vec::new(),
          read: UnitFingerprint::default(),
        });

        match entry.fingerprint {
          Some(dir) => {
            unit.read = read_fingerprint(&dir);
            unit.package = entry.package;
            unit.fingerprint = Some(dir);
          }
          None => unit.paths.push(entry.path),
        }
      }
    }

    let by_value = by_key
      .iter()
      .flat_map(|(key, unit)| unit.read.values.iter().map(move |value| (value.clone(), key.clone())))
      .collect();

    Self { by_key, by_value }
  }

  // The units a unit was built from; none where one of them is not among these.
  fn dependencies(&self, unit: &Unit) -> Option<Vec<Key>> {
    unit.read.dependencies.iter().map(|value| self.by_value.get(value).cloned()).collect()
  }

  // The units Cargo finished whose every dependency stands here, finished itself and not compiled since.
  fn whole(&self) -> HashSet<Key> {
    let mut whole = HashSet::new();

    for key in self.ordered() {
      let unit = &self.by_key[&key];
      let finished = unit.fingerprint.as_deref().is_some_and(|dir| is_complete(dir, read_as_use));
      let on_whole = self.dependencies(unit).is_some_and(|dependencies| {
        dependencies
          .iter()
          .all(|dependency| whole.contains(dependency) && !started_after(&self.by_key[dependency], unit))
      });

      if finished && on_whole {
        whole.insert(key);
      }
    }

    whole
  }

  // Every unit, each after those it was built from.
  fn ordered(&self) -> Vec<Key> {
    fn visit(units: &Units, key: &Key, seen: &mut HashSet<Key>, ordered: &mut Vec<Key>) {
      if !seen.insert(key.clone()) {
        return;
      }

      for value in &units.by_key[key].read.dependencies {
        if let Some(dependency) = units.by_value.get(value) {
          visit(units, dependency, seen, ordered);
        }
      }

      ordered.push(key.clone());
    }

    let mut seen = HashSet::new();
    let mut ordered = Vec::new();

    for key in self.by_key.keys() {
      visit(self, key, &mut seen, &mut ordered);
    }

    ordered
  }
}

// How a unit's small files are read: as a build's use of them, which the prune judges by their access time, or
// quietly.
type Read = fn(&Path) -> std::io::Result<String>;

fn read_as_use(path: &Path) -> std::io::Result<String> {
  std::fs::read_to_string(path)
}

// Whether Cargo finished the unit: each JSON of its fingerprint has the hash written beside it.
fn is_complete(fingerprint: &Path, read: Read) -> bool {
  let hashes: Vec<bool> = entries_of(fingerprint)
    .iter()
    .filter_map(|entry| {
      let name = name_of(entry);
      let stem = name.strip_suffix(".json").filter(|_| name != VERSION_NAME)?;
      let hash = read(&fingerprint.join(stem)).unwrap_or_default();

      Some(fingerprint_value(hash.trim()).is_some())
    })
    .collect();

  !hashes.is_empty() && hashes.iter().all(|written| *written)
}

// Whether the dependency's last compile started after the unit's: the unit is older than what it would be said
// to be built from, which Cargo compiles again.
fn started_after(dependency: &Unit, unit: &Unit) -> bool {
  let started = |unit: &Unit| {
    std::fs::metadata(unit.fingerprint.as_ref()?.join(INVOKED_NAME))
      .and_then(|held| held.modified())
      .ok()
  };

  started(dependency)
    .zip(started(unit))
    .is_some_and(|(dependency, unit)| dependency > unit)
}

// A unit's version: its own number and, by hash, those of the units it was built from.
#[derive(Debug, PartialEq, Eq)]
struct Version {
  id: String,
  with: BTreeMap<String, String>,
}

fn read_version(unit: &Unit) -> Option<Version> {
  version_in(unit.fingerprint.as_ref()?, read_as_use)
}

fn version_in(fingerprint: &Path, read: Read) -> Option<Version> {
  parse_version(&read(&fingerprint.join(VERSION_NAME)).ok()?)
}

// Whether the unit of `version` can be laid beside the units `laid`: finished, and every unit it was built from
// among them in the version it names.
fn layable(units: &Units, unit: &Unit, version: &Version, laid: &HashMap<Key, String>, read: Read) -> bool {
  unit.fingerprint.as_deref().is_some_and(|fingerprint| is_complete(fingerprint, read))
    && units.dependencies(unit).is_some_and(|dependencies| {
      dependencies
        .iter()
        .all(|key| laid.get(key).is_some_and(|id| version.with.get(&key.1) == Some(id)))
    })
}

/// How many units the store at `store` holds a laying could use and how many it holds: each profile directory
/// read as a laying reads it, a target's beside the host's, and nothing read counted as a use.
pub fn usable_units(store: &Path) -> (usize, usize) {
  let (mut usable, mut held) = (0, 0);

  for dir in profile_dirs(store) {
    let Ok(profile) = dir.strip_prefix(store) else { continue };
    let host = profile.file_name().map(PathBuf::from).filter(|host| host != profile);
    let profiles: Vec<PathBuf> = host.into_iter().chain([profile.to_path_buf()]).collect();
    let units = Units::read(store, &profiles);
    let mut laid = HashMap::new();

    for key in units.ordered() {
      let unit = &units.by_key[&key];

      let Some(fingerprint) = unit.fingerprint.as_deref() else { continue };

      let counted = usize::from(key.0 + 1 == profiles.len());

      held += counted;

      if let Some(version) = version_in(fingerprint, read_quietly)
        .filter(|version| layable(&units, unit, version, &laid, read_quietly))
      {
        usable += counted;
        laid.insert(key, version.id);
      }
    }
  }

  (usable, held)
}

// The hashes of the units the version in a fingerprint directory says its unit was built from.
pub(crate) fn built_from_hashes(fingerprint: &Path) -> Vec<String> {
  version_in(fingerprint, read_quietly)
    .map(|version| version.with.into_keys().collect())
    .unwrap_or_default()
}

fn parse_version(text: &str) -> Option<Version> {
  let value: Value = serde_json::from_str(text).ok()?;

  Some(Version {
    id: value["id"].as_str()?.to_owned(),
    with: value["with"]
      .as_object()?
      .iter()
      .filter_map(|(hash, id)| Some((hash.clone(), id.as_str()?.to_owned())))
      .collect(),
  })
}

fn new_id(fingerprint: &Path) -> String {
  let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
  let mut hash = Sha256::new();

  hash.update(format!("{}\n{}\n{}", now.as_nanos(), std::process::id(), fingerprint.display()));
  format!("{:x}", hash.finalize())[..16].to_owned()
}

// Whether a file of the unit directory `dir` is one both sides link: a library in `deps/`, or the program in a
// build script's directory. What a build script wrote is copied, since its next run writes it in place.
fn is_linked(dir: &str, name: &str) -> bool {
  let extension = Path::new(name).extension().and_then(|extension| extension.to_str());

  match dir {
    "deps" => matches!(extension, Some("rlib" | "rmeta" | "so")),
    "build" => {
      extension.is_none() && (name.starts_with("build-script-") || name.starts_with("build_script_"))
    }
    _ => false,
  }
}

// The files of a unit's path that both sides link.
fn linked_files(path: &Path) -> Vec<PathBuf> {
  let in_deps = path.parent().and_then(Path::file_name).is_some_and(|parent| parent == "deps");

  if in_deps {
    return Some(path.to_path_buf())
      .filter(|path| is_linked("deps", &file_name(path)))
      .into_iter()
      .collect();
  }

  entries_of(path)
    .iter()
    .filter(|entry| !is_dir(entry) && is_linked("build", &name_of(entry)))
    .map(|entry| entry.path())
    .collect()
}

fn file_name(path: &Path) -> String {
  path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

// Whether the unit at `from_base` is the one at `to_base` still: every linked file the same file, and a build
// script's output written at the same moment.
fn same_files(unit: &Unit, from_base: &Path, to_base: &Path) -> bool {
  unit.paths.iter().all(|path| {
    let Ok(relative) = path.strip_prefix(from_base) else { return false };
    let linked = linked_files(path).into_iter().all(|file| {
      let inode = |path: &Path| std::fs::metadata(path).map(|held| (held.dev(), held.ino())).ok();

      file
        .strip_prefix(from_base)
        .is_ok_and(|relative| inode(&file) == inode(&to_base.join(relative)))
    });
    let written =
      |path: &Path| std::fs::metadata(path.join("output")).and_then(|held| held.modified()).ok();

    linked && written(path).is_none_or(|at| written(&to_base.join(relative)) == Some(at))
  })
}

fn set_modified(path: &Path, at: SystemTime) -> std::io::Result<()> {
  File::open(path)?.set_modified(at)
}

// The tree at `from` placed at `to`, `dir` naming the unit directory it stands in and `linked` whether a file
// directly here may be linked. Modification times are kept, being what Cargo judges freshness by.
fn place(from: &Path, to: &Path, dir: &str, linked: bool) -> std::io::Result<()> {
  let held = std::fs::symlink_metadata(from)?;

  remove_path(to);

  if let Some(parent) = to.parent() {
    std::fs::create_dir_all(parent)?;
  }

  if held.is_symlink() {
    return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
  }

  if held.is_dir() {
    std::fs::create_dir(to)?;

    for entry in std::fs::read_dir(from)? {
      let entry = entry?;
      let inside = entry.file_type()?.is_dir();

      // Only the files directly in a build script's directory are its programs, not those under `out/`.
      place(&entry.path(), &to.join(entry.file_name()), dir, linked && !inside)?;
    }

    return set_modified(to, held.modified()?);
  }

  if linked && is_linked(dir, &file_name(from)) {
    std::fs::hard_link(from, to)?;

    return std::fs::set_permissions(to, Permissions::from_mode(held.permissions().mode() & !0o222));
  }

  std::fs::copy(from, to)?;
  set_modified(to, held.modified()?)
}

// The unit's files removed, its fingerprint first, so that no build takes what is left for a finished unit.
fn remove_unit(unit: &Unit) {
  for path in unit.fingerprint.iter().chain(&unit.paths) {
    remove_path(path);
  }
}

// The unit under `from_base` placed under `to_base`, its fingerprint last and whole by a rename.
fn copy_unit(unit: &Unit, from_base: &Path, to_base: &Path) -> std::io::Result<()> {
  let under = |path: &Path| {
    path
      .strip_prefix(from_base)
      .map(|relative| to_base.join(relative))
      .map_err(std::io::Error::other)
  };

  for path in &unit.paths {
    let dir = path.parent().map(file_name).unwrap_or_default();

    place(path, &under(path)?, &dir, true)?;
  }

  let Some(fingerprint) = &unit.fingerprint else { return Ok(()) };
  let to = under(fingerprint)?;
  let making = to.with_file_name(MAKING_NAME);

  place(fingerprint, &making, FINGERPRINT_DIR, false)?;
  remove_path(&to);
  std::fs::rename(making, to)
}

// Whether Cargo wrote into the unit's fingerprint since its version was.
fn built_after_version(fingerprint: &Path) -> bool {
  let written = |path: &Path| std::fs::metadata(path).and_then(|held| held.modified()).ok();
  let Some(numbered) = written(&fingerprint.join(VERSION_NAME)) else { return true };

  entries_of(fingerprint)
    .iter()
    .any(|entry| written(&entry.path()).is_none_or(|at| at > numbered))
}

// By unit hash, the units whose version names it as built from, read without counting as their use.
fn dependents_of(units: &Units) -> HashMap<String, Vec<Key>> {
  let mut dependents: HashMap<String, Vec<Key>> = HashMap::new();

  for (key, unit) in &units.by_key {
    for hash in unit.fingerprint.as_deref().map(built_from_hashes).unwrap_or_default() {
      dependents.entry(hash).or_default().push(key.clone());
    }
  }

  dependents
}

// The unit removed from the store where it stands and, standing or not, every unit built from it there.
fn evict(units: &mut Units, dependents: &HashMap<String, Vec<Key>>, key: &Key) {
  if let Some(unit) = units.by_key.remove(key) {
    remove_unit(&unit);
  }

  for dependent in dependents.get(&key.1).into_iter().flatten() {
    if units.by_key.contains_key(dependent) {
      evict(units, dependents, dependent);
    }
  }
}

// The packages the lock takes from a registry or a git source and no path package shares the name of, each with
// its version and source; none where the tree holds no lock that reads.
fn sourced_packages(tree: &Path) -> Option<BTreeMap<String, BTreeSet<String>>> {
  let lock: toml::Table = std::fs::read_to_string(tree.join("Cargo.lock")).ok()?.parse().ok()?;
  let mut sourced: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  let mut pathed = HashSet::new();

  for package in lock.get("package")?.as_array()? {
    let text = |field: &str| package.get(field).and_then(|value| value.as_str());
    let Some(name) = text("name") else { continue };

    match text("source") {
      Some(source) => {
        let version = text("version").unwrap_or_default();

        sourced.entry(name.to_owned()).or_default().insert(format!("{version} {source}"));
      }
      None => {
        pathed.insert(name.to_owned());
      }
    }
  }

  sourced.retain(|name, _| !pathed.contains(name));
  Some(sourced)
}

fn lock_now(path: &Path) -> Option<HeldBuildLock> {
  std::fs::create_dir_all(path).ok()?;
  try_flock(&path.join(CARGO_BUILD_LOCK_NAME)).map(HeldBuildLock)
}

fn lock_within(path: &Path, wait: Duration) -> Option<HeldBuildLock> {
  let deadline = Instant::now() + wait;

  loop {
    if let Some(lock) = lock_now(path) {
      return Some(lock);
    }

    if Instant::now() >= deadline {
      return None;
    }

    std::thread::sleep(LOCK_POLL);
  }
}

impl Sharing {
  /// The sharing of the Cargo command `args` as `invocation` runs it in `tree`; none where its compiler calls
  /// do not go through the gate's wrapper, which alone unlinks a shared file before it is compiled again.
  pub fn of(invocation: &CargoInvocation, tree: &Path, args: &[String]) -> Option<Self> {
    let build_dir = PathBuf::from(invocation.named("CARGO_BUILD_BUILD_DIR")?);
    let checkouts = build_dir.parent()?;
    let store = checkouts.parent().filter(|_| file_name(checkouts) == CHECKOUTS_DIR_NAME)?.to_path_buf();
    let wrapper = wrapper_path(&store.join(GATE_DIR_NAME));

    if Path::new(invocation.named(WRAPPER_VARIABLE)?) != wrapper {
      return None;
    }

    let env: Env = process_env();
    let target = invocation
      .named(TARGET_VARIABLE)
      .or_else(|| env.get(TARGET_VARIABLE).map(String::as_str));

    Some(Self {
      tree: tree.to_path_buf(),
      build_dir,
      store,
      cargo_home: PathBuf::from(invocation.named("CARGO_HOME")?),
      profiles: built_profiles(args, target),
    })
  }

  // Cargo's lock of each profile directory of the checkout, then of the store; none where one is not had, the
  // checkout's asked once, since a build in it holds it for as long as it compiles.
  fn locks(&self) -> Option<Vec<HeldBuildLock>> {
    let wait = Duration::from_secs(PRUNE.shared_lock_wait_seconds);
    let mut held = Vec::new();

    for profile in &self.profiles {
      held.push(lock_now(&self.build_dir.join(profile))?);
    }

    for profile in &self.profiles {
      held.push(lock_within(&self.store.join(profile), wait)?);
    }

    Some(held)
  }

  // Whether the unit is a registry's or a git source's: the root its compile read stands in the Cargo home. A
  // build script's run compiled nothing and is judged by the script it ran, a unit of the same package.
  fn is_sourced(&self, units: &Units, unit: &Unit) -> bool {
    let homes = [self.cargo_home.join("registry/src"), self.cargo_home.join("git/checkouts")];
    let roots: Vec<bool> = unit
      .paths
      .iter()
      .flat_map(|path| {
        if path.is_dir() {
          entries_of(path).iter().map(|entry| entry.path()).collect()
        } else {
          vec![path.clone()]
        }
      })
      .filter(|path| path.extension().is_some_and(|extension| extension == "d"))
      .map(|path| {
        let mut rule = String::new();
        let read = File::open(path).and_then(|file| BufReader::new(file).read_line(&mut rule));

        read.is_ok()
          && rule.split_once(": ").is_some_and(|(_, sources)| {
            homes.iter().any(|home| Path::new(sources.trim()).starts_with(home))
          })
      })
      .collect();

    if !roots.is_empty() {
      return roots.iter().all(|sourced| *sourced);
    }

    units.dependencies(unit).is_some_and(|dependencies| {
      dependencies.iter().any(|key| {
        let dependency = &units.by_key[key];

        dependency.package == unit.package && self.is_sourced(units, dependency)
      })
    })
  }

  // The record the build directory's file `name` holds, empty where none reads.
  fn record(&self, name: &str) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(self.build_dir.join(name))
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default()
  }

  fn write_record(&self, name: &str, record: serde_json::Map<String, Value>, say: &mut dyn FnMut(&str)) {
    let written = std::fs::write(self.build_dir.join(name), format!("{}\n", Value::Object(record)));

    if let Err(why) = written {
      say(&fill_shown(&SUITE.cargo.not_shared, &[("why", &why)]));
    }
  }

  fn record_key(&self) -> String {
    let shape: Vec<String> = self.profiles.iter().map(|one| one.to_string_lossy().into_owned()).collect();

    format!("{}|{}", self.tree.display(), shape.join("|"))
  }

  // Whether a file Cargo writes as it builds a sourced unit is as new as `since`.
  fn built_since(&self, sourced: &BTreeMap<String, BTreeSet<String>>, since: SystemTime) -> bool {
    self.profiles.iter().any(|profile| {
      unit_entries(&self.build_dir.join(profile))
        .into_iter()
        .filter(|unit| unit.package.as_ref().is_some_and(|package| sourced.contains_key(package)))
        .filter_map(|unit| unit.fingerprint)
        .flat_map(|fingerprint| entries_of(&fingerprint))
        .filter(|file| name_of(file) != VERSION_NAME)
        .any(|file| file.metadata().and_then(|held| held.modified()).is_ok_and(|at| at >= since))
    })
  }

  /// The store's units the tree's lock can use laid into the build directory, where the lock's sourced packages
  /// or the profile directories differ from the last laying, but for those the directory holds whole. A unit of
  /// the build directory built from one laid anew is left for Cargo to compile again. What it could not do it says through `say`; it fails no build.
  pub fn lay(&self, say: &mut dyn FnMut(&str)) {
    let Some(sourced) = sourced_packages(&self.tree) else { return };
    let mut hash = Sha256::new();

    hash.update(format!("{sourced:?}"));

    let digest = format!("{:x}", hash.finalize());
    let key = self.record_key();
    let mut record = self.record(LAID_NAME);
    let standing = self.profiles.iter().all(|one| self.build_dir.join(one).join(FINGERPRINT_DIR).is_dir());

    if standing && record.get(&key).and_then(Value::as_str) == Some(digest.as_str()) {
      return;
    }

    let Some(_locks) = self.locks() else { return };
    let theirs = Units::read(&self.store, &self.profiles);
    let ours = Units::read(&self.build_dir, &self.profiles);
    let kept = ours.whole();
    let mut ids: HashMap<Key, String> = HashMap::new();
    let mut fresh: HashSet<Key> = HashSet::new();

    for unit_key in theirs.ordered() {
      let unit = &theirs.by_key[&unit_key];

      // Read of every unit, whatever this lock takes: a laying counts as the store's use.
      let Some(version) = read_version(unit) else { continue };
      let in_step = unit.package.as_ref().is_some_and(|package| sourced.contains_key(package))
        && layable(&theirs, unit, &version, &ids, read_as_use);

      if !in_step {
        continue;
      }

      let held = ours.by_key.get(&unit_key);
      let stands = held.is_some_and(|held| {
        read_version(held).is_some_and(|held| held.id == version.id)
          && same_files(unit, &self.store, &self.build_dir)
      });

      if !stands {
        // Left out of `ids`, so nothing built on the store's version is laid on the directory's own.
        if kept.contains(&unit_key) {
          continue;
        }

        if let Some(held) = held {
          remove_unit(held);
        }

        fresh.insert(unit_key.clone());

        if let Err(why) = copy_unit(unit, &self.store, &self.build_dir) {
          say(&fill_shown(&SUITE.cargo.not_shared, &[("why", &why)]));
          continue;
        }
      }

      ids.insert(unit_key, version.id);
    }

    self.forget_dependents(&sourced, &ours, &theirs, &ids, fresh);
    record.insert(key, json!(digest));
    self.write_record(LAID_NAME, record, say);
  }

  // Cargo compares modification times, so a unit built from one that was replaced by an older file would look
  // fresh to it: such a unit goes, a registry's whole, since its build script's next run writes in place, and a
  // checkout's own by its fingerprint alone.
  fn forget_dependents(
    &self,
    sourced: &BTreeMap<String, BTreeSet<String>>,
    ours: &Units,
    theirs: &Units,
    laid: &HashMap<Key, String>,
    fresh: HashSet<Key>,
  ) {
    let mut stale = fresh;
    let mut forgotten: Vec<&Key> = Vec::new();

    loop {
      let found: Vec<&Key> = ours
        .by_key
        .iter()
        .filter(|(key, _)| !laid.contains_key(*key) && !stale.contains(*key))
        .filter(|(_, unit)| {
          unit.read.dependencies.iter().any(|value| {
            [ours, theirs]
              .iter()
              .any(|units| units.by_value.get(value).is_some_and(|key| stale.contains(key)))
          })
        })
        .map(|(key, _)| key)
        .collect();

      if found.is_empty() {
        break;
      }

      stale.extend(found.iter().map(|key| (*key).clone()));
      forgotten.extend(found);
    }

    for key in forgotten {
      let unit = &ours.by_key[key];

      if unit.package.as_ref().is_some_and(|package| sourced.contains_key(package)) {
        remove_unit(unit);
      } else if let Some(fingerprint) = &unit.fingerprint {
        remove_path(fingerprint);
      }
    }
  }

  /// The build directory's finished registry units given to the store, each only where every unit it was built
  /// from stands there in the same version. A unit the store lost goes back under the version the build
  /// directory holds, where that still names those and Cargo has not built the unit since. A unit the build
  /// directory got from the store and Cargo then built again, and a store unit built from other versions than
  /// stand there, give way to the build directory's and take the units built from them out. What it could not
  /// do it says through `say`; it fails no build. Where no sourced unit was built since the last whole giving
  /// under this rule, it takes no lock and reads no unit.
  pub fn give(&self, say: &mut dyn FnMut(&str)) {
    let Some(sourced) = sourced_packages(&self.tree) else { return };
    let began = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let key = format!("{GIVING_RULE}|{}", self.record_key());
    let mut record = self.record(GIVEN_NAME);
    let given_at = record.get(&key).and_then(Value::as_u64).map(Duration::from_nanos);

    if given_at.is_some_and(|at| !self.built_since(&sourced, SystemTime::UNIX_EPOCH + at)) {
      return;
    }

    let mut whole = true;
    let Some(_locks) = self.locks() else { return };
    let ours = Units::read(&self.build_dir, &self.profiles);
    let mut theirs = Units::read(&self.store, &self.profiles);
    let dependents = dependents_of(&theirs);
    let mut ids: HashMap<Key, String> = HashMap::new();

    for key in ours.ordered() {
      let unit = &ours.by_key[&key];
      let Some(fingerprint) = unit.fingerprint.as_deref() else { continue };
      let Some(dependencies) = ours.dependencies(unit) else { continue };

      if !unit.package.as_ref().is_some_and(|package| sourced.contains_key(package))
        || !dependencies.iter().all(|dependency| ids.contains_key(dependency))
        || dependencies.iter().any(|dependency| started_after(&ours.by_key[dependency], unit))
        || !is_complete(fingerprint, read_as_use)
        || !self.is_sourced(&ours, unit)
      {
        continue;
      }

      let with: BTreeMap<String, String> =
        dependencies.iter().map(|key| (key.1.clone(), ids[key].clone())).collect();
      let held = read_version(unit);
      let stored = theirs.by_key.get(&key).and_then(read_version);
      let lost = stored.is_none();

      // A store unit built from other versions than stand there can be laid to nobody, so it is not kept.
      if let Some(stored) = stored.filter(|stored| stored.with == with) {
        if held.as_ref().is_none_or(|held| held.id != stored.id) {
          continue;
        }

        if same_files(unit, &self.build_dir, &self.store) {
          ids.insert(key, stored.id);
          continue;
        }
      }

      // Under its old version the units the store still holds, built from it, can be laid again.
      let back = held.filter(|held| lost && held.with == with && !built_after_version(fingerprint));
      let given = match back {
        Some(held) => copy_unit(unit, &self.build_dir, &self.store).map(|()| held.id),
        None => {
          evict(&mut theirs, &dependents, &key);

          let id = new_id(fingerprint);
          let version = format!("{}\n", json!({ "id": id, "with": with }));

          std::fs::write(fingerprint.join(VERSION_NAME), version)
            .and_then(|()| copy_unit(unit, &self.build_dir, &self.store))
            .map(|()| id)
        }
      };

      match given {
        Ok(id) => {
          ids.insert(key, id);
        }
        Err(why) => {
          whole = false;
          say(&fill_shown(&SUITE.cargo.not_shared, &[("why", &why)]));
        }
      }
    }

    if whole {
      record.insert(key, json!(u64::try_from(began.as_nanos()).unwrap_or_default()));
      self.write_record(GIVEN_NAME, record, say);
    }
  }
}
