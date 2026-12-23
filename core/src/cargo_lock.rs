//! A Cargo lock's path packages brought to their manifests before a command that holds the lock
//! (docs/deploy.md, 「The Cargo build directory」). A package read from a path carries in the lock the version
//! its manifest names, and a sibling repository moves that version with commits of its own, so `--locked`
//! would refuse a lock nothing but a sibling's commit made stale. Cargo resolves the workspace offline,
//! fetching no package's source, and, where the machine's index cache cannot answer that and the command may
//! reach the network, resolves it again online; it writes the lock, and what it wrote is kept for the command only where the
//! path packages alone moved, and the lock is put back byte for byte otherwise, with why said on one line, so
//! every package from a registry or a git source stays held as it stood. Once the command ends the lock is
//! put back as it was found, so the checkout's tracked lock never changes under it.
//!
//! A consumer's lock is mended and kept instead (`mend_lock`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use semver::Version;
use toml::{Table, Value};

use crate::policy::dependents::DEPENDENTS;
use crate::policy::suite::SUITE;
use crate::policy::{fill_marks, fill_shown};

// The words that make a Cargo command hold its lock as it stands.
const HOLDING: [&str; 2] = ["--locked", "--frozen"];

// The words that keep a Cargo command off the network.
const NETLESS: [&str; 2] = ["--offline", "--frozen"];

/// One path package the lock gave another entry: its name, and its version before and after, none where
/// the package was not in the lock on that side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathMove {
  pub name: String,
  pub from: Option<String>,
  pub to: Option<String>,
}

/// A lock whose path packages were brought to their manifests: where it stands, what moved, and its bytes
/// as they were found and as they were written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aligned {
  pub lock: PathBuf,
  pub moves: Vec<PathMove>,
  found: Vec<u8>,
  written: Vec<u8>,
}

impl Aligned {
  /// The lock put back as it was found, once the command it was aligned for has ended. A lock something
  /// else has written since is left as that left it.
  pub fn put_back(&self) {
    if std::fs::read(&self.lock).is_ok_and(|now| now == self.written) {
      let _ = std::fs::write(&self.lock, &self.found);
    }
  }

  /// The one line that says which path packages moved.
  pub fn said(&self) -> String {
    let words = &SUITE.cargo;
    let version = |side: &Option<String>| side.clone().unwrap_or_else(|| words.path_absent.clone());
    let moves: Vec<String> = self
      .moves
      .iter()
      .map(|one| {
        fill_marks(
          &words.path_moved,
          &[("name", &one.name), ("from", &version(&one.from)), ("to", &version(&one.to))],
        )
      })
      .collect();

    fill_marks(
      &words.path_aligned,
      &[("lock", &self.lock.to_string_lossy()), ("moves", &moves.join(", "))],
    )
  }
}

/// A lock whose path packages were left as it holds them, and why: where it stands, or the folder the command
/// runs in where Cargo located no lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declined {
  pub lock: PathBuf,
  pub why: String,
}

impl Declined {
  /// The one line that says why the path packages were left as the lock holds them.
  pub fn said(&self) -> String {
    fill_marks(
      &SUITE.cargo.path_declined,
      &[("lock", &self.lock.to_string_lossy()), ("why", &self.why)],
    )
  }
}

/// What bringing a lock's path packages to their manifests came to before a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Alignment {
  /// The command does not hold its lock, names its manifest, or its lock already matches its manifests.
  Unneeded,
  /// The lock was rewritten for the command.
  Aligned(Aligned),
  /// The lock stands as it stood, for the reason held.
  Declined(Declined),
}

impl Alignment {
  /// The one line that says what the alignment came to: which path packages moved, or why none was moved;
  /// none where nothing needed it.
  pub fn said(&self) -> Option<String> {
    match self {
      Self::Unneeded => None,
      Self::Aligned(aligned) => Some(aligned.said()),
      Self::Declined(declined) => Some(declined.said()),
    }
  }

  /// A rewritten lock put back as it was found once the command has ended (`Aligned::put_back`); a lock
  /// nothing rewrote is left alone.
  pub fn put_back(&self) {
    if let Self::Aligned(aligned) = self {
      aligned.put_back();
    }
  }
}

/// Whether a Cargo command holds its lock as it stands, by the words before any `--`.
pub fn holds_lock(args: &[String]) -> bool {
  args
    .iter()
    .take_while(|word| *word != "--")
    .any(|word| HOLDING.contains(&word.as_str()))
}

/// The path packages that moved between two texts of one lock, where nothing else moved: every package from
/// a registry or a git source, and every table but the packages, stand alike in both. None where anything
/// else moved or either text does not read as a lock.
pub fn path_moves(before: &str, after: &str) -> Option<Vec<PathMove>> {
  let before: Table = before.parse().ok()?;
  let after: Table = after.parse().ok()?;
  let rest = |lock: &Table| {
    let mut rest = lock.clone();

    rest.remove("package");
    rest
  };

  if rest(&before) != rest(&after) {
    return None;
  }

  let (before_sourced, before_paths) = split_packages(&before)?;
  let (after_sourced, after_paths) = split_packages(&after)?;

  if before_sourced != after_sourced {
    return None;
  }

  let names: BTreeSet<&String> =
    before_paths.iter().chain(after_paths.iter()).map(|(name, _)| name).collect();
  let version = |package: Option<&Table>| {
    package.and_then(|package| package.get("version")?.as_str().map(str::to_owned))
  };

  Some(
    names
      .into_iter()
      .filter_map(|name| {
        let was = entry(&before_paths, name);
        let is = entry(&after_paths, name);

        (was != is).then(|| PathMove {
          name: name.clone(),
          from: version(was),
          to: version(is),
        })
      })
      .collect(),
  )
}

/// What moved between two texts of one lock as a build of the workspace takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockReach {
  /// Whether a package from a registry or a git source moved, or a path package resolved a dependency to
  /// another of its versions.
  pub moved: bool,
  /// The names of the later lock's packages that moved or depend on one that did.
  pub names: BTreeSet<String>,
}

// One package of a lock as another's dependency names it: by name, and by version where the name alone does
// not say which.
#[derive(Clone, Copy)]
struct Locked<'a> {
  name: &'a str,
  version: &'a str,
}

fn locked(package: &Table) -> Option<Locked<'_>> {
  Some(Locked {
    name: package.get("name")?.as_str()?,
    version: package.get("version")?.as_str()?,
  })
}

fn dependency_words(package: &Table) -> impl Iterator<Item = &str> {
  package
    .get("dependencies")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
}

// Whether a dependency word, `name`, `name version` or `name version (source)`, names the package.
fn names_package(word: &str, package: Locked<'_>) -> bool {
  let mut words = word.split(' ');

  words.next() == Some(package.name) && words.next().is_none_or(|version| version == package.version)
}

// Whether a path package's dependency on one name from a source is written otherwise than it was, both
// locks holding one: the package then builds against another version of it though no manifest of its moved.
fn resolves_elsewhere(was: &Table, is: &Table, sourced: &BTreeSet<&str>) -> bool {
  let written = |package: &'_ Table, name: &str| -> BTreeSet<String> {
    dependency_words(package)
      .filter(|word| word.split(' ').next() == Some(name))
      .map(str::to_owned)
      .collect()
  };

  sourced.iter().any(|name| {
    let (before, after) = (written(was, name), written(is, name));

    !before.is_empty() && !after.is_empty() && before != after
  })
}

/// What the lock `after` reaches of what moved since `before`, `moved_paths` naming the path packages whose own
/// files moved. The lines of a path package count for nothing but a dependency resolved to another version,
/// since its manifest says what else they hold. None where either text does not read as a lock, or anything
/// but the packages differs.
pub fn reached_packages(before: &str, after: &str, moved_paths: &BTreeSet<String>) -> Option<LockReach> {
  let before: Table = before.parse().ok()?;
  let after: Table = after.parse().ok()?;
  let rest = |lock: &Table| {
    let mut rest = lock.clone();

    rest.remove("package");
    rest
  };

  if rest(&before) != rest(&after) {
    return None;
  }

  let (before_sourced, before_paths) = split_packages(&before)?;
  let (after_sourced, after_paths) = split_packages(&after)?;
  let sourced_names: BTreeSet<&str> =
    after_sourced.iter().filter_map(|package| Some(locked(package)?.name)).collect();
  let mut seeds: Vec<Locked<'_>> = Vec::new();

  for package in &after_sourced {
    if !before_sourced.contains(package) {
      seeds.push(locked(package)?);
    }
  }

  for (name, package) in &after_paths {
    if entry(&before_paths, name).is_some_and(|was| resolves_elsewhere(was, package, &sourced_names)) {
      seeds.push(locked(package)?);
    }
  }

  let moved = !seeds.is_empty() || before_sourced != after_sourced;

  for (name, package) in &after_paths {
    if moved_paths.contains(name) {
      seeds.push(locked(package)?);
    }
  }

  let every: Vec<&Table> = after_sourced
    .iter()
    .copied()
    .chain(after_paths.iter().map(|(_, package)| *package))
    .collect();
  let mut names: BTreeSet<String> = seeds.iter().map(|one| one.name.to_owned()).collect();
  let mut reached: BTreeSet<usize> = BTreeSet::new();
  let mut next = seeds;

  while let Some(one) = next.pop() {
    for (at, package) in every.iter().enumerate() {
      if reached.contains(&at) || !dependency_words(package).any(|word| names_package(word, one)) {
        continue;
      }

      let package = locked(package)?;

      reached.insert(at);
      names.insert(package.name.to_owned());
      next.push(package);
    }
  }

  Some(LockReach { moved, names })
}

// The path package of that name among a lock's path packages.
fn entry<'a>(paths: &[(String, &'a Table)], name: &str) -> Option<&'a Table> {
  paths.iter().find(|(one, _)| one == name).map(|(_, at)| *at)
}

// A lock's packages, those from a source in the lock's order and those read from a path by name. None where
// the packages do not read as tables.
type Packages<'a> = (Vec<&'a Table>, Vec<(String, &'a Table)>);

fn split_packages(lock: &Table) -> Option<Packages<'_>> {
  let listed = match lock.get("package") {
    Some(packages) => packages.as_array()?.as_slice(),
    None => &[],
  };
  let mut sourced = Vec::new();
  let mut paths = Vec::new();

  for package in listed {
    let package = package.as_table()?;

    if package.contains_key("source") {
      sourced.push(package);
    } else {
      let name = package.get("name").and_then(Value::as_str)?;

      paths.push((name.to_owned(), package));
    }
  }

  Some((sourced, paths))
}

// The lock of the workspace `dir` stands in, as Cargo places it, or why Cargo placed none.
fn lock_of(dir: &Path, cargo: &dyn Fn() -> Command) -> Result<PathBuf, String> {
  let words = &SUITE.cargo;
  let located = cargo()
    .args(["locate-project", "--workspace", "--message-format", "plain", "--offline"])
    .current_dir(dir)
    .stdin(Stdio::null())
    .output()
    .map_err(|why| fill_shown(&words.path_unlocated, &[("said", &why)]))?;

  if !located.status.success() {
    return Err(fill_marks(&words.path_unlocated, &[("said", &cargo_said(&located.stderr))]));
  }

  let manifest = PathBuf::from(String::from_utf8_lossy(&located.stdout).trim());

  Ok(manifest.parent().unwrap_or(dir).join("Cargo.lock"))
}

// The line Cargo's own error output says its failure on: the first that opens as Cargo's error does, else the
// last one it wrote.
fn cargo_said(stderr: &[u8]) -> String {
  let stderr = String::from_utf8_lossy(stderr);
  let lines = || stderr.lines().map(str::trim).filter(|line| !line.is_empty());

  lines()
    .find(|line| line.starts_with("error"))
    .or_else(|| lines().next_back())
    .unwrap_or_default()
    .to_owned()
}

// How a resolution reaches the registry's index: from the machine's cache alone, or over the network as well.
#[derive(Clone, Copy)]
enum Road {
  Offline,
  Online,
}

impl Road {
  fn args(self) -> &'static [&'static str] {
    match self {
      Self::Offline => &["--offline"],
      Self::Online => &[],
    }
  }

  fn named(self) -> &'static str {
    let words = &SUITE.cargo;

    match self {
      Self::Offline => &words.path_offline,
      Self::Online => &words.path_online,
    }
  }
}

// The resolution that frees no package to move.
const WORKSPACE: [&str; 2] = ["update", "--workspace"];

// Cargo's resolution of the workspace `dir` against its lock, `update` its words, by `road`: the path
// packages are read from their manifests as every resolution reads them, the rest stays as the lock holds it,
// and no package's source is fetched; offline the registry's index comes from the machine's cache alone. None
// where it passed, why otherwise.
fn resolve(dir: &Path, cargo: &dyn Fn() -> Command, update: &[&str], road: Road) -> Option<String> {
  let words = &SUITE.cargo;
  let resolved = cargo()
    .args(update)
    .args(road.args())
    .current_dir(dir)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .output();

  match resolved {
    Err(why) => Some(fill_shown(&words.path_unstarted, &[("road", &road.named()), ("why", &why)])),
    Ok(resolved) if resolved.status.success() => None,
    Ok(resolved) => {
      let code = resolved.status.code().map_or_else(|| words.no_code.clone(), |code| code.to_string());

      Some(fill_marks(
        &words.path_unresolved,
        &[("road", road.named()), ("code", &code), ("said", &cargo_said(&resolved.stderr))],
      ))
    }
  }
}

// The resolution offline, and where the machine's cache could not answer it and the command `args` may reach
// the network, the resolution again online, the lock as found put back between the two. None where one passed,
// why otherwise: the offline failure alone, or both.
fn resolve_by_road(
  dir: &Path,
  args: &[String],
  lock: &Path,
  found: &[u8],
  cargo: &dyn Fn() -> Command,
  update: &[&str],
) -> Option<String> {
  let offline = resolve(dir, cargo, update, Road::Offline)?;
  let netless = args
    .iter()
    .take_while(|word| *word != "--")
    .any(|word| NETLESS.contains(&word.as_str()));

  if netless {
    return Some(offline);
  }

  if std::fs::read(lock).is_ok_and(|now| now != found) {
    let _ = std::fs::write(lock, found);
  }

  let online = resolve(dir, cargo, update, Road::Online)?;

  Some(fill_marks(&SUITE.cargo.path_retried, &[("offline", &offline), ("online", &online)]))
}

/// Before the Cargo command `args` in `dir`: where it holds its lock, the lock's path packages brought to the
/// versions their manifests name, offline, or online where the machine's cache cannot answer that and the
/// command may reach the network. `cargo` makes a Cargo command with the caller's program and
/// environment. Answers what moved where the lock was rewritten, for the caller to say and to put back once
/// the command has ended; nothing needed where the command does not hold its lock, names its manifest by
/// `--manifest-path`, or the lock already matches its manifests; and why it was declined where Cargo could not
/// locate the workspace, read its lock or resolve it by either road, or its resolution would move more than path
/// packages, the lock then standing exactly as it stood.
pub fn align_path_packages(dir: &Path, args: &[String], cargo: &dyn Fn() -> Command) -> Alignment {
  let named_manifest = args
    .iter()
    .take_while(|word| *word != "--")
    .any(|word| word == "--manifest-path" || word.starts_with("--manifest-path="));

  if !holds_lock(args) || named_manifest {
    return Alignment::Unneeded;
  }

  let words = &SUITE.cargo;
  let declined = |lock: &Path, why: String| {
    Alignment::Declined(Declined {
      lock: lock.to_path_buf(),
      why,
    })
  };
  let lock = match lock_of(dir, cargo) {
    Ok(lock) => lock,
    Err(why) => return declined(dir, why),
  };
  let before = match std::fs::read(&lock) {
    Ok(before) => before,
    Err(why) => return declined(&lock, fill_shown(&words.path_unread, &[("why", &why)])),
  };
  let unresolved = resolve_by_road(dir, args, &lock, &before, cargo, &WORKSPACE);
  let after = std::fs::read(&lock).unwrap_or_default();

  if unresolved.is_none() && after == before {
    return Alignment::Unneeded;
  }

  let moves = unresolved
    .is_none()
    .then(|| path_moves(&String::from_utf8_lossy(&before), &String::from_utf8_lossy(&after)))
    .flatten();

  match moves {
    Some(moves) => Alignment::Aligned(Aligned {
      lock,
      moves,
      found: before,
      written: after,
    }),
    None => {
      if after != before {
        let _ = std::fs::write(&lock, &before);
      }

      declined(&lock, unresolved.unwrap_or_else(|| words.path_beyond.clone()))
    }
  }
}

// The packages a lock holds from a registry or a git source: by name, each version with its source.
type Externals = BTreeMap<String, BTreeSet<(String, String)>>;

fn externals(lock: &str) -> Option<Externals> {
  let lock: Table = lock.parse().ok()?;
  let mut found = Externals::new();

  for package in split_packages(&lock)?.0 {
    let field = |key: &str| package.get(key)?.as_str().map(str::to_owned);

    found.entry(field("name")?).or_default().insert((field("version")?, field("source")?));
  }

  Some(found)
}

// The entries of `of` that `without` does not hold, each as its name, version and source.
fn beyond<'a>(of: &'a Externals, without: &Externals) -> Vec<(&'a str, &'a str, &'a str)> {
  of.iter()
    .flat_map(|(name, held)| {
      let other = without.get(name);

      held
        .iter()
        .filter(move |one| !other.is_some_and(|other| other.contains(one)))
        .map(move |(version, source)| (name.as_str(), version.as_str(), source.as_str()))
    })
    .collect()
}

/// The names of the packages from a registry or a git source that moved between two texts of one lock: one
/// that lost an entry and gained another. A package that only entered or only left has not moved. None where
/// either text does not read as a lock.
pub fn moved_externals(before: &str, after: &str) -> Option<Vec<String>> {
  let before = externals(before)?;
  let after = externals(after)?;
  let entered: BTreeSet<&str> = beyond(&after, &before).into_iter().map(|(name, ..)| name).collect();
  let left: BTreeSet<&str> = beyond(&before, &after).into_iter().map(|(name, ..)| name).collect();

  Some(entered.intersection(&left).map(|name| (*name).to_owned()).collect())
}

// Whether Cargo holds the two versions to one line: the same up to the first number that is not zero.
fn same_line(one: &str, other: &str) -> bool {
  let (Ok(one), Ok(other)) = (Version::parse(one), Version::parse(other)) else {
    return false;
  };
  let line = |version: &Version| match (version.major, version.minor) {
    (0, 0) => (0, 0, version.patch),
    (0, minor) => (0, minor, 0),
    (major, _) => (major, 0, 0),
  };

  line(&one) == line(&other)
}

// A package that entered the lock at a version no reference lock holds, and the version of its line one does.
struct Stray {
  name: String,
  version: String,
  wanted: Option<String>,
}

fn strays(before: &Externals, after: &Externals, references: &[Externals]) -> Vec<Stray> {
  beyond(after, before)
    .into_iter()
    .filter_map(|(name, version, source)| {
      let held: BTreeSet<&str> = references
        .iter()
        .filter_map(|reference| reference.get(name))
        .flatten()
        .filter(|(_, from)| from == source)
        .map(|(version, _)| version.as_str())
        .collect();

      (!held.contains(version)).then(|| Stray {
        name: name.to_owned(),
        version: version.to_owned(),
        wanted: held.into_iter().find(|held| same_line(held, version)).map(str::to_owned),
      })
    })
    .collect()
}

/// A lock brought to what its workspace builds against, and the packages that entered or left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mended {
  pub lock: PathBuf,
  pub packages: Vec<String>,
}

/// A lock left byte for byte as it was found, and why it cannot be mended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unmendable {
  pub lock: PathBuf,
  pub why: String,
}

/// What mending a lock came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mend {
  /// The lock already matches its manifests.
  Unneeded,
  /// The lock was rewritten, and stands rewritten.
  Mended(Mended),
  Unmendable(Unmendable),
}

impl Mend {
  /// The one line that says what the mending came to; none where nothing needed it.
  pub fn said(&self) -> Option<String> {
    let words = &DEPENDENTS.mend;
    let shown = |lock: &Path| lock.to_string_lossy().into_owned();

    match self {
      Self::Unneeded => None,
      Self::Mended(mended) if mended.packages.is_empty() => {
        Some(fill_marks(&words.mended_entries, &[("lock", &shown(&mended.lock))]))
      }
      Self::Mended(mended) => Some(fill_marks(
        &words.mended,
        &[("lock", &shown(&mended.lock)), ("packages", &mended.packages.join(", "))],
      )),
      Self::Unmendable(left) => {
        Some(fill_marks(&words.unmendable, &[("lock", &shown(&left.lock)), ("why", &left.why)]))
      }
    }
  }
}

// The lock at `lock`, found as `found`, resolved against its manifests and its new packages taken to the
// versions the reference locks hold; the packages that entered or left it, or why it cannot be.
fn mend(
  dir: &Path,
  lock: &Path,
  found: &[u8],
  cargo: &dyn Fn() -> Command,
  references: &[&str],
) -> Result<Vec<String>, String> {
  let words = &DEPENDENTS.mend;
  let unread = |why: &str| fill_marks(&words.unread, &[("why", why)]);
  let read = || std::fs::read_to_string(lock).map_err(|why| unread(&why.to_string()));
  let parsed = |text: &str| externals(text).ok_or_else(|| words.unparsed.clone());
  let references = references
    .iter()
    .map(|text| externals(text).ok_or_else(|| words.unparsed_reference.clone()))
    .collect::<Result<Vec<_>, _>>()?;
  let before_text = String::from_utf8_lossy(found);
  let before = parsed(&before_text)?;

  if let Some(why) = resolve_by_road(dir, &[], lock, found, cargo, &WORKSPACE) {
    return Err(why);
  }

  // Each pin can move the packages under it, so the strays are read again after every one that took.
  let mut seen = BTreeSet::new();

  loop {
    let held = read()?;
    let strays = strays(&before, &parsed(&held)?, &references);

    if strays.is_empty() {
      break;
    }

    let off = |stray: &Stray| {
      fill_marks(&words.off_reference, &[("name", &stray.name), ("version", &stray.version)])
    };

    if let Some(stray) = strays.iter().find(|stray| stray.wanted.is_none()) {
      return Err(off(stray));
    }

    if !seen.insert(held.clone()) {
      return Err(off(&strays[0]));
    }

    // One pin may have to wait for another, so a failed one passes the turn to the next.
    let mut failed = None;
    let pinned = strays.iter().any(|stray| {
      let spec = format!("{}@{}", stray.name, stray.version);
      let wanted = stray.wanted.as_deref().unwrap_or_default();
      let update = ["update", "-p", &spec, "--precise", wanted];

      failed = resolve_by_road(dir, &[], lock, held.as_bytes(), cargo, &update);

      if failed.is_some() {
        let _ = std::fs::write(lock, &held);
      }

      failed.is_none()
    });

    if !pinned {
      return Err(failed.unwrap_or_else(|| off(&strays[0])));
    }
  }

  let after_text = read()?;
  let moved = moved_externals(&before_text, &after_text).unwrap_or_default();

  if !moved.is_empty() {
    return Err(fill_marks(&words.moved, &[("names", &moved.join(", "))]));
  }

  let after = parsed(&after_text)?;
  let named = |line: &str, entries: Vec<(&str, &str, &str)>| {
    entries
      .into_iter()
      .map(|(name, version, _)| fill_marks(line, &[("name", name), ("version", version)]))
      .collect::<Vec<_>>()
  };
  let mut packages = named(&words.added, beyond(&after, &before));

  packages.extend(named(&words.removed, beyond(&before, &after)));
  Ok(packages)
}

/// The lock of the workspace `dir` stands in brought to its manifests and left so: path packages and
/// dependency entries follow, a package may enter or leave, and no locked package from a registry or a git
/// source moves to another version. One that enters takes a version the `references`, the texts of the changed
/// repositories' locks, hold. Offline, or online where the machine's cache cannot answer. Where it cannot be
/// done, the lock stands byte for byte as it was found.
pub fn mend_lock(dir: &Path, cargo: &dyn Fn() -> Command, references: &[&str]) -> Mend {
  let unmendable = |lock: &Path, why: String| {
    Mend::Unmendable(Unmendable {
      lock: lock.to_path_buf(),
      why,
    })
  };
  let lock = match lock_of(dir, cargo) {
    Ok(lock) => lock,
    Err(why) => return unmendable(dir, why),
  };
  let found = match std::fs::read(&lock) {
    Ok(found) => found,
    Err(why) => {
      return unmendable(&lock, fill_shown(&DEPENDENTS.mend.unread, &[("why", &why)]));
    }
  };

  match mend(dir, &lock, &found, cargo, references) {
    Ok(_) if std::fs::read(&lock).is_ok_and(|now| now == found) => Mend::Unneeded,
    Ok(packages) => Mend::Mended(Mended { lock, packages }),
    Err(why) => {
      let _ = std::fs::write(&lock, &found);
      unmendable(&lock, why)
    }
  }
}
