//! The plugged check (docs/checks.md, 「The quick checks」): no code, settings file or agent instruction of a
//! core repository names a service that plugs into the core. The names are read from the set the checkout
//! stands in, so a new service is caught with no change here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use bmo_testbed_core::declaration::Check;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::{PluggedWords, QUICK_CHECKS};
use regex::{Regex, RegexSet};
use serde::Deserialize;

use super::Findings;
use super::files::{checkout_own_files, is_recorded, is_test_file, read_utf8};
use crate::measures::marked_generated;

/// What the check read and found, and the presets file it missed where it could look for no name.
#[derive(Debug, Default)]
pub struct Plugged {
  pub read: Findings,
  pub unchecked: Option<String>,
}

// The part of the set's presets file the names are read from.
#[derive(Deserialize)]
struct Presets {
  #[serde(default)]
  repository: Vec<Row>,
  #[serde(default)]
  preset: BTreeMap<String, Preset>,
}

#[derive(Deserialize)]
struct Row {
  name: String,
  folder: String,
}

#[derive(Default, Deserialize)]
struct Preset {
  #[serde(default)]
  clone: Vec<String>,
  #[serde(default)]
  units: Vec<String>,
}

// The names of the services outside the core: of the presets' rows and of the set's folders.
fn outside_names(words: &PluggedWords, presets: &Path) -> Result<BTreeSet<String>, String> {
  let unread = |why: String| {
    let path = presets.display().to_string();

    fill_marks(&words.not_presets, &[("path", &path), ("why", &why)])
  };
  let text = std::fs::read_to_string(presets).map_err(|why| unread(why.to_string()))?;
  let listed: Presets = toml::from_str(&text).map_err(|why| unread(why.message().to_owned()))?;
  let short = |name: &str| name.strip_prefix(words.prefix.as_str()).unwrap_or(name).to_owned();
  let core_rows: BTreeSet<&String> = listed
    .preset
    .get(&words.core_preset)
    .into_iter()
    .flat_map(|core| core.units.iter().chain(&core.clone))
    .collect();
  let mut core = BTreeSet::new();
  let mut names = BTreeSet::new();

  for row in &listed.repository {
    let (parent, folder) = row.folder.split_once('/').unwrap_or(("", &row.folder));

    if core_rows.contains(&row.name) {
      core.extend([short(&row.name), short(folder)]);
    } else if words.folders.iter().any(|one| one == parent) {
      names.insert(short(&row.name));
    }
  }

  let set = presets.parent().unwrap_or(presets);

  for folder in &words.folders {
    let Ok(entries) = std::fs::read_dir(set.join(folder)) else { continue };

    for entry in entries.flatten() {
      if words.manifests.iter().any(|manifest| entry.path().join(manifest).is_file()) {
        names.insert(short(&entry.file_name().to_string_lossy()));
      }
    }
  }

  names.retain(|name| !core.contains(name));

  Ok(names)
}

// The forms every outside name is looked for in, each with its name.
struct Sought {
  any: RegexSet,
  each: Vec<(String, Regex)>,
}

impl Sought {
  fn new(words: &PluggedWords, names: &BTreeSet<String>) -> Result<Self, String> {
    let mut patterns = Vec::new();
    let mut of = Vec::new();

    for name in names {
      let word = regex::escape(name);
      let upper = regex::escape(&name.to_uppercase().replace('-', "_"));
      let loose = name.split(['-', '_', ' ']).map(regex::escape).collect::<Vec<_>>().join("[-_ ]?");
      let marks = [("word", word.as_str()), ("upper", &upper), ("loose", &loose)];
      let forms = if words.common.contains(name) {
        words.common_forms.as_slice()
      } else {
        std::slice::from_ref(&words.word_form)
      };

      for form in forms {
        patterns.push(fill_marks(form, &marks));
        of.push(name.clone());
      }
    }

    let unread = |why: regex::Error| why.to_string();
    let any = RegexSet::new(&patterns).map_err(unread)?;
    let each = of
      .into_iter()
      .zip(&patterns)
      .map(|(name, pattern)| Ok((name, Regex::new(pattern).map_err(unread)?)))
      .collect::<Result<_, String>>()?;

    Ok(Self { any, each })
  }

  // Each line of a text with each name it holds, once.
  fn found_in(&self, text: &str) -> BTreeSet<(usize, &str)> {
    let mut found = BTreeSet::new();

    for at in self.any.matches(text) {
      let (name, form) = &self.each[at];

      for name_at in form.captures_iter(text).filter_map(|captures| captures.name("name")) {
        let line = text[..name_at.start()].matches('\n').count() + 1;

        found.insert((line, name.as_str()));
      }
    }

    found
  }
}

// The text with every allowed text taken out, each line keeping its number. The longest goes first, so one
// allowed text holding another is taken out whole.
fn set_aside(text: String, allowed: &[&str]) -> String {
  allowed.iter().fold(text, |text, one| {
    let kept_lines = format!(" {}", "\n".repeat(one.matches('\n').count()));

    text.replace(one, &kept_lines)
  })
}

fn globs(patterns: &[String]) -> Result<Vec<glob::Pattern>, String> {
  patterns
    .iter()
    .map(|one| glob::Pattern::new(one).map_err(|why| why.to_string()))
    .collect()
}

// The folders a skill file stands in; the root is none, else every document of the checkout would be one.
fn skill_folders<'a>(words: &PluggedWords, files: &'a [String]) -> BTreeSet<&'a Path> {
  files
    .iter()
    .map(Path::new)
    .filter(|path| path.file_name().is_some_and(|name| name == words.skill_file.as_str()))
    .filter_map(Path::parent)
    .filter(|folder| !folder.as_os_str().is_empty())
    .collect()
}

fn is_skill_document(skills: &BTreeSet<&Path>, path: &str) -> bool {
  let path = Path::new(path);

  path.extension().is_some_and(|extension| extension == "md")
    && path.ancestors().skip(1).any(|folder| skills.contains(folder))
}

/// The check over the checkout at `root`, with what its declaration's `check` table sets aside; an error
/// where the set's presets file does not read.
pub fn checkout_plugged_names(root: &Path, check: &Check) -> Result<Plugged, String> {
  let words = &QUICK_CHECKS.plugged;
  let mut found = Plugged::default();

  for path in check.plugged.except.iter().filter(|path| !root.join(path).exists()) {
    let path = path.display().to_string();

    found.read.findings.push(fill_marks(&words.gone, &[("path", &path)]));
  }

  let set = root.ancestors().nth(2).unwrap_or(root);
  let presets = set.join(&words.presets);

  if !presets.is_file() {
    found.unchecked = Some(presets.display().to_string());

    return Ok(found);
  }

  let sought = Sought::new(words, &outside_names(words, &presets)?)?;
  let instructions = globs(&words.instructions)?;
  let skipped = globs(&words.skipped)?;
  let mut allowed: Vec<&str> = check.plugged.allow.iter().map(|one| one.text.as_str()).collect();

  allowed.sort_by_key(|one| std::cmp::Reverse(one.len()));

  let files = checkout_own_files(root, |_| true);
  let skills = skill_folders(words, &files);
  let read = |path: &str| {
    !is_recorded(path)
      && !is_test_file(path)
      && (instructions.iter().any(|one| one.matches(path))
        || is_skill_document(&skills, path)
        || !skipped.iter().any(|one| one.matches(path)))
      && !check.plugged.except.iter().any(|one| Path::new(path).starts_with(one))
      && check.language_ledger.as_deref() != Some(Path::new(path))
  };

  for path in files.iter().filter(|path| read(path)) {
    let Some(text) = read_utf8(root, path) else { continue };

    if marked_generated(text.as_bytes()) {
      continue;
    }

    found.read.paths += 1;

    for (line, name) in sought.found_in(&set_aside(text, &allowed)) {
      let marks = [("path", path.as_str()), ("line", &line.to_string()), ("name", name)];

      found.read.findings.push(fill_marks(&words.hit, &marks));
    }
  }

  Ok(found)
}
