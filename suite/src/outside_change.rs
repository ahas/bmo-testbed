//! What moved since a checkout's pass outside its own change, and which of its own crates that reaches
//! (docs/checks.md, 「The change check over several checkouts」): the files of the repositories its build reads by
//! a path, and the packages its root lock takes from a source.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_core::cargo_lock::reached_packages;
use bmo_testbed_core::declaration::{Repository, glob_matches};
use serde::{Deserialize, Serialize};
use toml::Table;

use crate::crates::workspace_crates;
use crate::selection::Layout;

const LOCK: &str = "Cargo.lock";
const MANIFEST: &str = "Cargo.toml";

// The folders of a crate whose files no other repository's build reads, and of a repository its documents.
const UNREAD_FOLDERS: [&str; 3] = ["tests", "benches", "examples"];
const DOCUMENTS: &str = "docs";

/// What moved since a pass outside the paths of the checkout itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Moved {
  #[default]
  Nothing,
  /// Something a build reads moved, and these crates of the checkout depend on it, none maybe.
  Reaching(Vec<String>),
  /// What moved cannot be told apart, so every crate of the checkout counts as reached.
  All,
}

/// One repository outside the checkout whose content differs from what the pass read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovedRepository {
  /// Its top folder.
  pub top: PathBuf,
  /// The folders of it the build reads, each a workspace or a package, from the top.
  pub folders: Vec<PathBuf>,
  /// The commit the pass read, and the one it stands on now.
  pub from: String,
  pub to: String,
  /// Whether either held changes its commit does not, which no difference of commits tells.
  pub open: bool,
}

// What moved in one repository: whether a build reads any of it, and the packages it belongs to.
#[derive(Default)]
struct Change {
  read: bool,
  packages: BTreeSet<String>,
}

fn git(at: &Path, args: &[&str]) -> Option<Vec<u8>> {
  let done = Command::new("git")
    .args(args)
    .current_dir(at)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()?;

  done.status.success().then_some(done.stdout)
}

fn git_paths(at: &Path, args: &[&str]) -> Option<Vec<PathBuf>> {
  let printed = String::from_utf8(git(at, args)?).ok()?;

  Some(printed.split('\0').filter(|path| !path.is_empty()).map(PathBuf::from).collect())
}

// The name of the package whose manifest stands in the folder, none for a folder holding no package; none at all
// where the manifest does not read.
fn package_in(folder: &Path) -> Option<Option<String>> {
  let manifest = folder.join(MANIFEST);

  if !manifest.is_file() {
    return Some(None);
  }

  let read: Table = std::fs::read_to_string(manifest).ok()?.parse().ok()?;

  Some(read.get("package").and_then(|package| package.get("name")?.as_str()).map(str::to_owned))
}

// Every package standing in the folders the build reads.
fn every_package(one: &MovedRepository) -> Option<BTreeSet<String>> {
  let manifests =
    git_paths(&one.top, &["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "."])?;
  let mut packages = BTreeSet::new();

  for path in manifests.iter().filter(|path| path.file_name().is_some_and(|name| name == MANIFEST)) {
    let folder = path.parent().unwrap_or(Path::new(""));

    if one.folders.iter().any(|read| folder.starts_with(read)) && one.top.join(path).is_file() {
      packages.extend(package_in(&one.top.join(folder))?);
    }
  }

  (!packages.is_empty()).then_some(packages)
}

// The change of one repository; none where it cannot be told. A path inside a crate of its own moves that crate
// alone; one in no crate, or in the package at the root of a folder read, moves every package read.
fn change_of(one: &MovedRepository) -> Option<Change> {
  if one.open {
    return Some(Change {
      read: true,
      packages: every_package(one)?,
    });
  }

  let paths = git_paths(&one.top, &["diff", "--name-only", "--no-renames", "-z", &one.from, &one.to])?;
  let mut change = Change::default();
  let mut whole = false;

  for path in paths {
    let documents = one.folders.iter().map(PathBuf::as_path).chain([Path::new("")]);

    if path.file_name().is_some_and(|name| name == LOCK)
      || documents.into_iter().any(|folder| path.starts_with(folder.join(DOCUMENTS)))
    {
      continue;
    }

    let mut owner = None;

    for folder in path.ancestors().skip(1) {
      if let Some(name) = package_in(&one.top.join(folder))? {
        owner = Some((folder, name));
        break;
      }
    }

    if let Some((folder, _)) = &owner
      && let Ok(within) = path.strip_prefix(folder)
      && UNREAD_FOLDERS.iter().any(|unread| within.starts_with(unread))
    {
      continue;
    }

    change.read = true;

    match owner {
      Some((folder, name)) if !one.folders.iter().any(|read| read == folder) => {
        change.packages.insert(name);
      }
      _ => whole = true,
    }
  }

  if whole {
    change.packages.extend(every_package(one)?);
  }

  Some(change)
}

// The root lock as the passed commit holds it and as it stands, none of the two where the checkout holds none
// and git tracks none; none at all where either cannot be read. A lock git tracks on neither side is compared
// with itself, nothing telling what it held.
fn locks(root: &Path, passed: &str) -> Option<Option<(String, String)>> {
  let tracked = git(root, &["ls-files", "--error-unmatch", LOCK]).is_some();
  let before = git(root, &["show", &format!("{passed}:{LOCK}")]);

  if before.is_none() && !tracked && !root.join(LOCK).exists() {
    return Some(None);
  }

  let after = std::fs::read_to_string(root.join(LOCK)).ok()?;
  let before = match before {
    Some(before) => String::from_utf8(before).ok()?,
    None if !tracked => after.clone(),
    None => return None,
  };

  Some(Some((before, after)))
}

/// Whether the declaration or a manifest names the root lock as something a test or a step reads: its path
/// then stands for itself, whatever its packages came to.
pub fn lock_is_declared_read(repo: &Repository) -> bool {
  // Crates or a narrowing that do not read leave the question open, which keeps the path.
  let Ok(crates) = workspace_crates(&repo.root) else {
    return true;
  };
  let layout = Layout::of_parts(repo, crates);
  let narrowings: Result<Vec<_>, _> = layout
    .projects
    .iter()
    .filter_map(|one| one.narrowing.as_ref())
    .map(Result::as_ref)
    .collect();
  let Ok(narrowings) = narrowings else {
    return true;
  };
  let narrowed = narrowings.into_iter().flat_map(|narrowing| &narrowing.test_reads);

  repo
    .declaration
    .test
    .reads
    .iter()
    .chain(narrowed)
    .flat_map(|one| &one.paths)
    .chain(repo.declaration.check.steps.iter().flat_map(|step| step.when.iter().flatten()))
    .chain(layout.crates.iter().flat_map(|one| &one.reads))
    .chain(layout.packages.iter().flat_map(|one| &one.reads))
    .any(|glob| glob_matches(glob, LOCK))
}

// The crates standing inside the checkout among the names.
fn own_among(root: &Path, names: &BTreeSet<String>) -> Option<Vec<String>> {
  Some(
    workspace_crates(root)
      .ok()?
      .into_iter()
      .filter(|one| !Path::new(&one.dir).is_absolute() && names.contains(&one.name))
      .map(|one| one.name)
      .collect(),
  )
}

/// What moved since the checkout at `root` passed on the commit `passed`: the repositories outside it given,
/// and the sourced packages of its root lock.
pub fn moved_since(root: &Path, passed: &str, outside: &[MovedRepository]) -> Moved {
  told_since(root, passed, outside).unwrap_or(Moved::All)
}

fn told_since(root: &Path, passed: &str, outside: &[MovedRepository]) -> Option<Moved> {
  let mut read = false;
  let mut packages = BTreeSet::new();

  for one in outside {
    let change = change_of(one)?;

    read |= change.read;
    packages.extend(change.packages);
  }

  // With no workspace or no lock nothing says which crates a repository that moved reaches.
  let locks = if root.join(MANIFEST).is_file() { locks(root, passed)? } else { None };
  let Some((before, after)) = locks else {
    return (!read).then_some(Moved::Nothing);
  };
  let reach = reached_packages(&before, &after, &packages)?;

  if !read && !reach.moved {
    return Some(Moved::Nothing);
  }

  own_among(root, &reach.names).map(Moved::Reaching)
}
