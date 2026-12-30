//! A sibling a checkout builds on that now stands somewhere else (docs/deploy.md, 「The Cargo build directory」):
//! Cargo knows a path package by the path its manifest names and judges it fresh by its files' times, so where a
//! link on that path is pointed at another checkout of the sibling, as a job tree is linked to a checkout its job
//! holds, a build would go on with what it compiled from the folder before. Each checkout's directory under the
//! build root records where every path its manifests lead outside it resolves, and where one resolves elsewhere
//! than at the last build, Cargo's record of every package of that sibling's repository is forgotten, so those
//! packages and what stands on them are compiled again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::crates::{put_in_place, resolved};
use crate::quick::dependencies::{Origin, checkout_outside_paths};

/// The file in a checkout's directory under the build root naming where each path its Cargo manifests lead
/// outside it resolved at the last build.
pub const OUTSIDE_RECORD_NAME: &str = "outside-sources";

/// How deep under a checkout's directory the build root keeps Cargo's records: a profile's folder, or a target
/// platform's and then its profile's, either of them also under a project's own directory.
const FINGERPRINT_DEPTH: usize = 5;

/// Where each path the checkout's Cargo manifests lead outside it resolves now: the path as it stands beside the
/// checkout, a tab, and the folder it resolves to, empty where it resolves to none; one line each, in order.
pub fn outside_sources(root: &Path) -> String {
  let mut lines = BTreeSet::new();

  for one in checkout_outside_paths(root) {
    let Origin::Outside(named) = &one.origin else {
      continue;
    };

    if !one.manifest.ends_with("Cargo.toml") || named.starts_with('~') {
      continue;
    }

    let folder = one.manifest.rsplit_once('/').map_or("", |(folder, _)| folder);
    let at = if named.starts_with('/') {
      PathBuf::from(named)
    } else {
      resolved(&root.join(folder).join(named))
    };
    let real = std::fs::canonicalize(&at).map(|real| real.display().to_string()).unwrap_or_default();

    lines.insert(format!("{}\t{real}", at.display()));
  }

  lines.into_iter().collect::<Vec<_>>().join("\n")
}

/// The record of where the checkout's siblings resolve brought up to date in its directory under the build root,
/// and Cargo's record of every package of a sibling now resolving elsewhere forgotten first. A directory with no
/// record yet only gets one.
pub fn forget_moved_siblings(root: &Path, target: &Path) {
  let now = outside_sources(root);
  let record = target.join(OUTSIDE_RECORD_NAME);
  let before = std::fs::read_to_string(&record);

  if before.as_deref().is_ok_and(|before| before == now) {
    return;
  }

  if let Ok(before) = before {
    let names = moved_packages(&before, &now);

    if !names.is_empty() {
      forget(target, &names);
    }
  }

  put_in_place(&record, |made| std::fs::write(made, &now));
}

/// The names of the packages of every sibling whose path resolves elsewhere in `now` than in `before`, both
/// records as `outside_sources` writes them: those of the repository it resolved to and of the one it resolves to.
pub fn moved_packages(before: &str, now: &str) -> BTreeSet<String> {
  let (before, now) = (read_record(before), read_record(now));
  let mut names = BTreeSet::new();

  for (at, real) in &now {
    if before.get(at) != Some(real) {
      names.extend(package_names(Path::new(real)));
      names.extend(before.get(at).into_iter().flat_map(|old| package_names(Path::new(old))));
    }
  }

  for (at, old) in &before {
    if !now.contains_key(at) {
      names.extend(package_names(Path::new(old)));
    }
  }

  names
}

fn read_record(text: &str) -> BTreeMap<String, String> {
  text
    .lines()
    .filter_map(|line| line.split_once('\t'))
    .map(|(at, real)| (at.to_owned(), real.to_owned()))
    .collect()
}

/// The names of the packages of the repository a folder stands in, by every Cargo manifest git tracks there; the
/// folder's own manifest alone where it stands in no repository git reads.
pub fn package_names(folder: &Path) -> BTreeSet<String> {
  if folder.as_os_str().is_empty() || !folder.is_dir() {
    return BTreeSet::new();
  }

  let top = git_top(folder);
  let manifests: Vec<PathBuf> = match &top {
    Some(top) => tracked_manifests(top),
    None => vec![folder.join("Cargo.toml")],
  };

  manifests
    .iter()
    .filter_map(|manifest| std::fs::read_to_string(manifest).ok())
    .filter_map(|text| text.parse::<toml::Table>().ok())
    .filter_map(|table| table.get("package")?.get("name")?.as_str().map(str::to_owned))
    .collect()
}

fn git_top(folder: &Path) -> Option<PathBuf> {
  let read = Command::new("git")
    .args(["rev-parse", "--show-toplevel"])
    .current_dir(folder)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()
    .filter(|read| read.status.success())?;

  Some(PathBuf::from(String::from_utf8_lossy(&read.stdout).trim()))
}

fn tracked_manifests(top: &Path) -> Vec<PathBuf> {
  let Some(read) = Command::new("git")
    .args(["ls-files", "-z", "--", "Cargo.toml", ":(glob)**/Cargo.toml"])
    .current_dir(top)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()
    .filter(|read| read.status.success())
  else {
    return vec![top.join("Cargo.toml")];
  };

  read
    .stdout
    .split(|byte| *byte == 0)
    .filter(|name| !name.is_empty())
    .map(|name| top.join(String::from_utf8_lossy(name).as_ref()))
    .collect()
}

/// Cargo's record of each named package forgotten in a checkout's directory under the build root: every entry of
/// a `.fingerprint` folder named for one of them, the package's name and a hash, and the `fingerprint` of every
/// unit under `build/<package>/`, in every profile.
pub fn forget(target: &Path, names: &BTreeSet<String>) {
  for records in record_folders(target, FINGERPRINT_DEPTH) {
    if records.file_name().is_some_and(|name| name == "build") {
      forget_units(&records, names);
      continue;
    }

    let Ok(entries) = std::fs::read_dir(&records) else {
      continue;
    };

    for entry in entries.flatten() {
      let name = entry.file_name().to_string_lossy().into_owned();

      if names.iter().any(|package| of_package(&name, package)) {
        let _ = std::fs::remove_dir_all(entry.path());
      }
    }
  }
}

fn forget_units(build: &Path, names: &BTreeSet<String>) {
  for package in names {
    let Ok(units) = std::fs::read_dir(build.join(package)) else {
      continue;
    };

    for unit in units.flatten() {
      let _ = std::fs::remove_dir_all(unit.path().join("fingerprint"));
    }
  }
}

/// Whether an entry of Cargo's records is the package's: its name, a dash and a hash of hexadecimal digits.
pub fn of_package(entry: &str, package: &str) -> bool {
  entry
    .strip_prefix(package)
    .and_then(|rest| rest.strip_prefix('-'))
    .is_some_and(|hash| !hash.is_empty() && hash.chars().all(|digit| digit.is_ascii_hexdigit()))
}

// The `.fingerprint` and `build` folders of every profile under `folder`.
fn record_folders(folder: &Path, depth: usize) -> Vec<PathBuf> {
  let Ok(entries) = std::fs::read_dir(folder) else {
    return Vec::new();
  };
  let mut found = Vec::new();

  for entry in entries.flatten() {
    let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());

    if !is_folder {
      continue;
    }

    if entry.file_name() == ".fingerprint" || entry.file_name() == "build" {
      found.push(entry.path());
    } else if depth > 1 {
      found.extend(record_folders(&entry.path(), depth - 1));
    }
  }

  found
}
