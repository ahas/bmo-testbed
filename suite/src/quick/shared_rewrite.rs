//! The files `shared-versions take` and `move` write (docs/checks.md, 「The quick checks」, `shared-versions`):
//! a manifest's entries brought to the shared lines, a named crate's requirement raised to reach its new
//! version, a declaration's exception lines, and the shared versions' own file. Every edit is made by the
//! format-keeping TOML writer, so comments and layout stay.

use std::collections::BTreeMap;

use bmo_testbed_core::cargo_lock::{Versions, line_of};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_core::policy::verbs::VERBS;
use semver::{BuildMetadata, Version, VersionReq};
use toml_edit::{Array, DocumentMut, Item, TableLike, Value};

use super::shared_versions::{CARGO_TABLES, inherits, written};

fn parsed(text: &str) -> Result<DocumentMut, String> {
  text.parse().map_err(|why: toml_edit::TomlError| why.to_string())
}

/// A version as a requirement writes it: without its build metadata.
pub fn required(version: &Version) -> String {
  let mut version = version.clone();

  version.build = BuildMetadata::EMPTY;
  version.to_string()
}

// Each dependency table of a manifest, handed in turn: the workspace's own, those at the top and those
// under each target.
fn each_table(document: &mut DocumentMut, visit: &mut dyn FnMut(&mut dyn TableLike)) {
  fn under<'a>(table: &'a mut dyn TableLike, key: &str) -> Option<&'a mut dyn TableLike> {
    table.get_mut(key).and_then(Item::as_table_like_mut)
  }

  let top: &mut dyn TableLike = document.as_table_mut();

  if let Some(listed) = under(top, "workspace").and_then(|workspace| under(workspace, "dependencies")) {
    visit(listed);
  }

  for name in CARGO_TABLES {
    if let Some(listed) = under(top, name) {
      visit(listed);
    }
  }

  if let Some(targets) = under(top, "target") {
    for (_, target) in targets.iter_mut() {
      let Some(target) = target.as_table_like_mut() else {
        continue;
      };

      for name in CARGO_TABLES {
        if let Some(listed) = under(target, name) {
          visit(listed);
        }
      }
    }
  }
}

// The crate an entry names: the package it renames, else its key.
fn crate_of(key: &str, item: &Item) -> String {
  item
    .as_table_like()
    .and_then(|entry| entry.get("package"))
    .and_then(Item::as_str)
    .unwrap_or(key)
    .to_owned()
}

fn features_of(value: Option<&Item>) -> Vec<String> {
  value
    .and_then(Item::as_table_like)
    .and_then(|entry| entry.get("features"))
    .and_then(Item::as_array)
    .into_iter()
    .flat_map(Array::iter)
    .filter_map(|feature| feature.as_str().map(str::to_owned))
    .collect()
}

// The value of a shared line, the text after its key.
fn line_value(line: &str) -> Result<Value, String> {
  line.parse().map_err(|why: toml_edit::TomlError| why.to_string())
}

// `value` put where `item` stands, the space and comments around the old value kept.
fn put(item: &mut Item, mut value: Value) {
  if let Some(old) = item.as_value() {
    *value.decor_mut() = old.decor().clone();
  }

  *item = Item::Value(value);
}

/// The manifest `text` with every entry naming a listed crate brought to the line it is held to, or one
/// sentence for each entry that cannot be written so: a renamed one, one that asks more of the crate than the
/// line does, and one that is optional where the line is written whole.
pub fn lined(text: &str, held_to: &BTreeMap<String, String>) -> Result<String, Vec<String>> {
  let words = &VERBS.shared_versions;
  let inherit = &QUICK_CHECKS.shared_versions.inherit_keys;
  let mut document = parsed(text).map_err(|why| vec![why])?;
  let mut refused = Vec::new();
  let mut moved = false;

  each_table(&mut document, &mut |listed| {
    let keys: Vec<String> = listed.iter().map(|(key, _)| key.to_owned()).collect();

    for key in keys {
      let Some(item) = listed.get_mut(&key) else {
        continue;
      };
      let name = crate_of(&key, item);
      let Some(line) = held_to.get(&name) else {
        continue;
      };
      let Ok(value) = line_value(line) else {
        refused.push(fill_marks(&words.unwritable, &[("name", &key), ("found", &written(item))]));
        continue;
      };
      let asked = features_of(Some(item));
      let given = features_of(Some(&Item::Value(value.clone())));
      let beyond = asked.iter().any(|feature| !given.contains(feature));
      let entry = item.as_table_like();
      let optional = entry.and_then(|entry| entry.get("optional")).is_some();
      let other =
        entry.is_some_and(|entry| entry.iter().any(|(key, _)| !inherit.iter().any(|kept| kept == key)));

      if inherits(item) {
        if !other {
          continue;
        }

        if !asked.is_empty() {
          refused.push(fill_marks(&words.unwritable, &[("name", &key), ("found", &written(item))]));
          continue;
        }

        if let Some(entry) = item.as_table_like_mut() {
          let dropped: Vec<String> = entry
            .iter()
            .map(|(key, _)| key.to_owned())
            .filter(|key| !inherit.iter().any(|kept| kept == key))
            .collect();

          for key in dropped {
            entry.remove(&key);
          }

          moved = true;
        }
      } else if written(item) != *line || name != key {
        if name != key || beyond || optional {
          refused.push(fill_marks(&words.unwritable, &[("name", &key), ("found", &written(item))]));
          continue;
        }

        put(item, value);
        moved = true;
      }
    }
  });

  match refused.is_empty() {
    true if moved => Ok(document.to_string()),
    true => Ok(text.to_owned()),
    false => Err(refused),
  }
}

// The version requirement an entry writes: its whole string, or its `version`.
fn requirement(item: &Item) -> Option<&str> {
  item.as_str().or_else(|| item.as_table_like()?.get("version")?.as_str())
}

// The requirement of the entry written as `text`.
fn require(item: &mut Item, text: &str) {
  if item.as_str().is_some() {
    put(item, Value::from(text));
  } else if let Some(version) = item.as_table_like_mut().and_then(|entry| entry.get_mut("version")) {
    put(version, Value::from(text));
  }
}

/// The manifest `text` with each named crate's requirement that does not take its new version written as
/// that version.
pub fn raised(text: &str, named: &BTreeMap<String, Version>) -> Result<String, String> {
  let mut document = parsed(text)?;
  let mut moved = false;

  each_table(&mut document, &mut |listed| {
    let keys: Vec<String> = listed.iter().map(|(key, _)| key.to_owned()).collect();

    for key in keys {
      let Some(item) = listed.get_mut(&key) else {
        continue;
      };
      let Some(version) = named.get(&crate_of(&key, item)) else {
        continue;
      };
      let takes = requirement(item)
        .is_none_or(|text| VersionReq::parse(text).is_ok_and(|wanted| wanted.matches(version)));

      if !takes {
        require(item, &required(version));
        moved = true;
      }
    }
  });

  Ok(if moved { document.to_string() } else { text.to_owned() })
}

/// The line `line` with its requirement moved to the version `table` holds for the crate on the
/// requirement's semver line, or to the version `named` gives the crate.
pub fn line_at(
  line: &str,
  name: &str,
  table: &Versions,
  named: &BTreeMap<String, Version>,
) -> Result<String, String> {
  let mut item = Item::Value(line_value(line)?);
  let held = requirement(&item).and_then(|text| Version::parse(text).ok());
  let wanted = named.get(name).or_else(|| {
    let held = held.as_ref()?;

    table.get(name)?.iter().find(|one| line_of(one) == line_of(held))
  });

  if let Some(wanted) = wanted {
    require(&mut item, &required(wanted));
  }

  Ok(written(&item))
}

/// The declaration `text` with each exception's line moved as the shared line of its crate is.
pub fn excepted(text: &str, table: &Versions, named: &BTreeMap<String, Version>) -> Result<String, String> {
  let mut document = parsed(text)?;
  let mut moved = false;
  let exceptions = document
    .get_mut("check")
    .and_then(|check| check.get_mut("shared_versions"))
    .and_then(|shared| shared.get_mut("exceptions"))
    .and_then(Item::as_table_like_mut);

  for (name, exception) in exceptions.into_iter().flat_map(TableLike::iter_mut) {
    let name = name.get().to_owned();
    let Some(entry) = exception.as_table_like_mut().and_then(|exception| exception.get_mut("line")) else {
      continue;
    };
    let Some(line) = entry.as_str().map(str::to_owned) else {
      continue;
    };
    let mut held = parsed(&line)?;

    if let Some(item) = held.get_mut(&name) {
      let now = written(item);
      let then = line_at(&now, &name, table, named)?;

      if then != now {
        put(item, line_value(&then)?);
        put(entry, Value::from(held.to_string().trim_end()));
        moved = true;
      }
    }
  }

  Ok(if moved { document.to_string() } else { text.to_owned() })
}

/// The shared versions' file `text` with each listed line as `lines` holds it and its snapshot as `table`
/// does.
pub fn tabled(text: &str, lines: &BTreeMap<String, String>, table: &Versions) -> Result<String, String> {
  let words = &QUICK_CHECKS.shared_versions;
  let mut document = parsed(text)?;

  if let Some(listed) = document.get_mut(&words.lines).and_then(Item::as_table_like_mut) {
    for (name, line) in lines {
      if let Some(item) = listed.get_mut(name)
        && written(item) != *line
      {
        put(item, line_value(line)?);
      }
    }
  }

  let snapshot = document
    .get_mut(&words.snapshot)
    .and_then(Item::as_table_mut)
    .ok_or_else(|| fill_marks(&VERBS.shared_versions.no_snapshot, &[("table", &words.snapshot)]))?;

  snapshot.clear();

  for (name, versions) in table {
    let mut versions = versions.clone();

    versions.sort();

    let value = match versions.as_slice() {
      [] => continue,
      [one] => Value::from(one.to_string()),
      many => Value::Array(many.iter().map(Version::to_string).collect()),
    };

    snapshot.insert(name, Item::Value(value));
  }

  Ok(document.to_string())
}
