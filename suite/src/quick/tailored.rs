//! Lines comparing a name with fixed text (docs/checks.md, 「Lines tailored to one」): a language, a model,
//! a platform, a user and the like, as the policy names them. A change of a checkout that turns it on is told
//! those it adds; the report lists those any checkout holds.
//!
//! The files are those copies compares, test files and recorded input aside, their lines read as text.

use std::collections::HashSet;
use std::sync::LazyLock;

use bmo_testbed_core::declaration::{QuickCheck, Repository};
use bmo_testbed_core::policy::quick_checks::{QUICK_CHECKS, TailoredWords};
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use regex::Regex;
use serde::Serialize;

use super::copies::{Change, Files, changed, committed, compared, language, standing};
use super::files::{is_recorded, is_test_file};
use crate::files::checkout_files;

fn words() -> &'static TailoredWords {
  &QUICK_CHECKS.tailored
}

struct Patterns {
  unwrapped: Regex,
  word: Regex,
  comparisons: Vec<Regex>,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
  let words = words();
  let of = |pattern: &str| {
    Regex::new(pattern).unwrap_or_else(|why| panic!("the testbed's tailored policy does not read: {why}"))
  };

  Patterns {
    unwrapped: of(&words.unwrapped),
    word: of("[A-Z]?[a-z]+|[A-Z]+"),
    comparisons: words
      .comparisons
      .iter()
      .map(|one| of(&one.replace("{name}", &words.name).replace("{literal}", &words.literal)))
      .collect(),
  }
});

// Whether a compared name ends in one of the policy's names, generic last words passed over.
fn tailored_name(name: &str) -> bool {
  let words = words();
  let mut parts: Vec<String> =
    PATTERNS.word.find_iter(name).map(|one| one.as_str().to_ascii_lowercase()).collect();

  while let Some(last) = parts.pop() {
    let joined = parts.last().map(|before| format!("{before}{last}"));

    if words.names.contains(&last) || joined.is_some_and(|joined| words.names.contains(&joined)) {
      return true;
    }

    if !words.generic.contains(&last) {
      break;
    }
  }

  false
}

fn tailored(line: &str) -> bool {
  let line = PATTERNS.unwrapped.replace_all(line, "");

  PATTERNS.comparisons.iter().any(|comparison| {
    comparison
      .captures_iter(&line)
      .any(|found| found.name("name").is_some_and(|name| tailored_name(name.as_str())))
  })
}

/// One line comparing a name with fixed text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
  pub path: String,
  pub line: u32,
  pub text: String,
}

fn found(files: Files) -> Vec<Line> {
  let mut lines = Vec::new();

  for (path, text) in files {
    let Some(language) = language(&path) else {
      continue;
    };

    if is_test_file(&path) || is_recorded(&path) {
      continue;
    }

    lines.extend(compared(language, &text).into_iter().filter(|(_, line)| tailored(line)).map(
      |(number, text)| Line {
        path: path.clone(),
        line: number,
        text,
      },
    ));
  }

  lines
}

/// Every such line the checkout holds now.
pub fn tailored_report(repository: &Repository) -> Vec<Line> {
  found(standing(repository, checkout_files(&repository.root)))
}

// The change's lines that no file of the commit it is read since holds, so a moved line is none.
fn added(change: &Change<'_>) -> Result<Vec<Line>, String> {
  let mut lines = found(changed(change)?);

  if lines.is_empty() {
    return Ok(lines);
  }

  let held: HashSet<String> = committed(change.repository, change.since)?
    .into_iter()
    .filter_map(|(path, text)| language(&path).map(|one| compared(one, &text)))
    .flatten()
    .map(|(_, line)| line)
    .collect();

  lines.retain(|line| !held.contains(&line.text));

  Ok(lines)
}

/// A line telling of each such line a change adds to a checkout whose quick checks name `tailored`. It refuses
/// nothing, so what keeps it from looking is said as a line too.
pub fn added_tailored(changes: &[Change<'_>]) -> Vec<String> {
  let words = words();
  let mut said = Vec::new();
  let mut told = Vec::new();

  for change in changes {
    if !change.repository.declaration.check.quick.contains(&QuickCheck::Tailored) {
      continue;
    }

    let own = change.repository.name();

    match added(change) {
      Ok(lines) => told.extend(lines.into_iter().map(|line| {
        let text: String = line.text.chars().take(words.most_chars).collect();

        fill_shown(
          &words.told,
          &[("own", &own), ("file", &line.path), ("line", &line.line), ("text", &text)],
        )
      })),
      Err(why) => said.push(fill_marks(&words.unlooked, &[("why", &why)])),
    }
  }

  if told.len() > words.most_told {
    let more = (told.len() - words.most_told).to_string();

    told.truncate(words.most_told);
    told.push(fill_marks(&words.more_told, &[("count", &more)]));
  }

  said.extend(told);

  said
}
