//! The dependency check (docs/checks.md, 「The quick checks」): every dependency a manifest of the checkout
//! names is one the declaration allows. A registry crate or package passes, and so does one inside the
//! repository; one from another repository passes only where it is a declared base library.
//!
//! A crate's manifest is read by the TOML reader and a package's by the JSON reader. A package's version
//! spec is npm's own short syntax, told apart here by its leading word alone: a protocol, a path or a
//! hosted repository's `owner/name`; no maintained reader of it ships for Rust.

use std::collections::BTreeMap;
use std::path::Path;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use serde_json::Value;

use super::files::{checkout_files_where, read_text};

// The tables of a crate's manifest naming what it depends on, at its top and under each `[target.…]`.
const CARGO_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

// The lists of a package's manifest naming what it depends on.
const PACKAGE_LISTS: [&str; 4] =
  ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"];

/// Where a dependency comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
  /// A registry's crate or package.
  Registry,
  /// A folder of this repository, by its path from the root, or none for another package of its
  /// workspace named by no path.
  Inside(Option<String>),
  /// Another repository, by a path leading outside this root: a sibling checkout a build reads.
  Outside(String),
  /// Another repository, by what names it: a git address, a package spec naming no registry.
  Foreign(String),
}

/// One dependency a manifest names: the manifest, the name it is known by and where it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
  pub manifest: String,
  pub name: String,
  pub origin: Origin,
  /// Whether a development list alone names it here.
  pub dev: bool,
}

fn joined(folder: &str, path: &str) -> String {
  if folder.is_empty() { path.to_owned() } else { format!("{folder}/{path}") }
}

/// A path from the root with its `.` and `..` worked out, or none where it climbs above the root or
/// begins at the file system's.
pub fn normal(path: &str) -> Option<String> {
  if path.starts_with('/') || path.starts_with('~') {
    return None;
  }

  let mut parts: Vec<&str> = Vec::new();

  for part in path.split('/') {
    match part {
      "" | "." => {}
      ".." => {
        parts.pop()?;
      }
      _ => parts.push(part),
    }
  }

  Some(parts.join("/"))
}

// Where a path a manifest in `folder` names leads: one beginning at the file system's root or the home
// leads out of the checkout whatever folder names it.
fn path_origin(folder: &str, path: &str) -> Origin {
  let from_root = if path.starts_with(['/', '~']) { None } else { normal(&joined(folder, path)) };

  match from_root {
    Some(folder) => Origin::Inside(Some(folder)),
    None => Origin::Outside(path.to_owned()),
  }
}

// Where a crate's dependency entry, written in a manifest in `folder`, comes from; `shared` is the
// workspace's own table and the folder it stands in, which an entry taken from the workspace reads.
fn cargo_origin(
  folder: &str,
  name: &str,
  entry: &toml::Value,
  shared: Option<(&str, &toml::Table)>,
) -> Origin {
  if entry.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
    return match shared.and_then(|(at, table)| table.get(name).map(|entry| (at, entry))) {
      Some((at, entry)) => cargo_origin(at, name, entry, None),
      None => Origin::Registry,
    };
  }

  if let Some(git) = entry.get("git").and_then(toml::Value::as_str) {
    return Origin::Foreign(git.to_owned());
  }

  match entry.get("path").and_then(toml::Value::as_str) {
    Some(path) => path_origin(folder, path),
    None => Origin::Registry,
  }
}

/// Every dependency a crate's manifest in `folder` names, in every table, a target's included; `shared`
/// is the workspace's own table of dependencies and the folder it stands in.
pub fn cargo_dependencies(
  manifest: &str,
  folder: &str,
  table: &toml::Table,
  shared: Option<(&str, &toml::Table)>,
) -> Vec<Dependency> {
  let at_top = CARGO_TABLES.iter().filter_map(|name| Some((*name, table.get(*name)?)));
  let per_target = table
    .get("target")
    .and_then(toml::Value::as_table)
    .into_iter()
    .flat_map(|targets| targets.values())
    .flat_map(|target| CARGO_TABLES.iter().filter_map(move |name| Some((*name, target.get(*name)?))));

  at_top
    .chain(per_target)
    .filter_map(|(list, listed)| Some((list == "dev-dependencies", listed.as_table()?)))
    .flat_map(|(dev, listed)| {
      listed.iter().map(move |(key, entry)| {
        // A dependency renamed, in the manifest or in the workspace entry it takes, is known by the
        // package it names.
        let taken = (entry.get("workspace").and_then(toml::Value::as_bool) == Some(true))
          .then(|| shared.and_then(|(_, table)| table.get(key)))
          .flatten();
        let name = [Some(entry), taken]
          .into_iter()
          .flatten()
          .find_map(|one| one.get("package").and_then(toml::Value::as_str))
          .unwrap_or(key);

        // An entry taken from the workspace (`taken` stands only where the crate asks for one) holds
        // its path in the workspace manifest, which the build reads from that manifest's folder: the
        // workspace manifest is where the path stands, so it names the dependency.
        let written = match (shared.map(|(at, _)| at), taken) {
          (Some(at), Some(one)) if one.get("path").is_some() => joined(at, "Cargo.toml"),
          _ => manifest.to_owned(),
        };

        Dependency {
          manifest: written,
          name: name.to_owned(),
          origin: cargo_origin(folder, key, entry, shared),
          dev,
        }
      })
    })
    .collect()
}

// Where a package's version spec, written in a manifest in `folder`, comes from.
fn package_origin(folder: &str, spec: &str) -> Origin {
  if spec.starts_with("workspace:") {
    return Origin::Inside(None);
  }

  for protocol in ["file:", "link:", "portal:"] {
    if let Some(path) = spec.strip_prefix(protocol) {
      return path_origin(folder, path);
    }
  }

  if spec.starts_with('.') || spec.starts_with('/') || spec.starts_with('~') {
    return path_origin(folder, spec);
  }

  // A registry's own protocol, an alias or a catalog entry, names a registry package; any other
  // protocol, or a hosted repository's `owner/name`, names another repository.
  if ["npm:", "jsr:", "catalog:"].iter().any(|registry| spec.starts_with(registry)) {
    Origin::Registry
  } else if spec.contains(':') || spec.contains('/') {
    Origin::Foreign(spec.to_owned())
  } else {
    Origin::Registry
  }
}

/// Every dependency a package's manifest in `folder` names, in every list.
pub fn package_dependencies(manifest: &str, folder: &str, package: &Value) -> Vec<Dependency> {
  PACKAGE_LISTS
    .iter()
    .filter_map(|list| Some((*list == "devDependencies", package[*list].as_object()?)))
    .flat_map(|(dev, listed)| {
      listed.iter().map(move |(name, spec)| Dependency {
        manifest: manifest.to_owned(),
        name: name.clone(),
        origin: package_origin(folder, spec.as_str().unwrap_or_default()),
        dev,
      })
    })
    .collect()
}

/// The fault in one dependency, where the declaration does not allow it: one from another repository
/// that is no declared base library.
pub fn dependency_fault(dependency: &Dependency, base_libraries: &[String]) -> Option<String> {
  let words = &QUICK_CHECKS.dependencies;
  let (Origin::Foreign(source) | Origin::Outside(source)) = &dependency.origin else {
    return None;
  };

  if base_libraries.contains(&dependency.name) {
    return None;
  }

  Some(fill_marks(
    &words.foreign,
    &[("manifest", &dependency.manifest), ("name", &dependency.name), ("source", source)],
  ))
}

/// What the check came to: how many dependencies it read and a line for each it does not allow, or for
/// each manifest that does not read.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DependencyFindings {
  pub dependencies: usize,
  pub findings: Vec<String>,
}

fn file_name(path: &str) -> &str {
  path.rsplit('/').next().unwrap_or_default()
}

fn folder_of(path: &str) -> &str {
  path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The check over every crate's and package's manifest the checkout tracks or holds new.
pub fn checkout_dependencies(root: &Path, base_libraries: &[String]) -> DependencyFindings {
  let (dependencies, mut findings) = checkout_manifests(root);

  findings.dependencies = dependencies.len();
  findings
    .findings
    .extend(dependencies.iter().filter_map(|one| dependency_fault(one, base_libraries)));
  findings
}

/// The dependencies a checkout's manifests name by a path leading outside its own root: the sibling
/// checkouts a build reads, each with the manifest and the path as it is written there.
pub fn checkout_outside_paths(root: &Path) -> Vec<Dependency> {
  checkout_manifests(root)
    .0
    .into_iter()
    .filter(|one| matches!(one.origin, Origin::Outside(_)))
    .collect()
}

/// Every dependency the crate and package manifests the checkout tracks or holds new name, and a line for
/// each manifest that does not read.
fn checkout_manifests(root: &Path) -> (Vec<Dependency>, DependencyFindings) {
  let unreadable =
    |path: &str, why: String| fill_marks(&QUICK_CHECKS.unreadable, &[("path", path), ("why", &why)]);
  let manifests =
    checkout_files_where(root, |path| matches!(file_name(path), "Cargo.toml" | "package.json"));
  let mut crates: BTreeMap<String, toml::Table> = BTreeMap::new();
  let mut found = DependencyFindings::default();
  let mut dependencies = Vec::new();

  for manifest in &manifests {
    let text = read_text(root, manifest);

    if file_name(manifest) == "package.json" {
      match serde_json::from_str::<Value>(&text) {
        Ok(package) => {
          dependencies.extend(package_dependencies(manifest, folder_of(manifest), &package));
        }
        Err(why) => found.findings.push(unreadable(manifest, why.to_string())),
      }
    } else {
      match text.parse::<toml::Table>() {
        Ok(table) => {
          crates.insert(folder_of(manifest).to_owned(), table);
        }
        Err(why) => found.findings.push(unreadable(manifest, why.to_string())),
      }
    }
  }

  for folder in crates.keys() {
    dependencies.extend(crate_dependencies(&crates, folder));
  }

  (dependencies, found)
}

/// Every dependency the crate in `folder` names, among the manifests of one repository by their folders.
pub(crate) fn crate_dependencies(crates: &BTreeMap<String, toml::Table>, folder: &str) -> Vec<Dependency> {
  let Some(table) = crates.get(folder) else {
    return Vec::new();
  };
  // The workspace a crate takes shared entries from: the nearest folder at or above its own whose
  // manifest declares one.
  let mut above = Some(folder);
  let mut shared = None;

  while let Some(at) = above {
    if let Some((at, table)) = crates
      .get_key_value(at)
      .and_then(|(at, manifest)| Some((at, manifest.get("workspace")?.get("dependencies")?.as_table()?)))
    {
      shared = Some((at.as_str(), table));
      break;
    }

    above = (!at.is_empty()).then(|| folder_of(at));
  }

  cargo_dependencies(&joined(folder, "Cargo.toml"), folder, table, shared)
}
