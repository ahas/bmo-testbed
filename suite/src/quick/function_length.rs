//! The functions a change took or grew past the limit of their length (docs/checks.md, 「The quick checks」),
//! each held to the length it had at the change's base.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::{FunctionLengthWords, QUICK_CHECKS};

use super::functions::{Function, Language};
use crate::files::submodule_paths;
use crate::measures::{git_bytes, left_out_path, marked_generated};
use crate::selection::{ChangedPaths, changed_paths};

/// What the check found: a line for each function past the limit, and the `notice:` lines.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Judged {
  pub faults: Vec<String>,
  pub notices: Vec<String>,
}

// A changed file's functions as they stand on one side of the change.
type Sides = HashMap<String, Vec<Function>>;

/// The change since `since`, the working tree's with it; nothing is judged where `since` is no commit this
/// checkout's history holds.
pub fn judge(root: &Path, since: &str) -> Result<Judged, String> {
  let words = &QUICK_CHECKS.function_length;
  let mut judged = Judged::default();
  let ChangedPaths::Paths(changed) = changed_paths(root, since)? else {
    judged.notices.push(fill_marks(&words.unread_base, &[("since", since)]));
    return Ok(judged);
  };
  let submodules = submodule_paths(root);
  let changed: Vec<String> = changed.into_iter().filter(|path| !left_out_path(path, &submodules)).collect();
  let now = standing(root, &changed, words, &mut judged.notices);
  let mut long: Vec<(&String, &Function)> = now
    .iter()
    .flat_map(|(path, functions)| functions.iter().map(move |one| (path, one)))
    .filter(|(_, one)| one.counted.len() > words.limit)
    .collect();

  if long.is_empty() {
    return Ok(judged);
  }

  long.sort_by_key(|(path, one)| (*path, one.line));

  let base = at_base(root, since, &changed)?;
  let gone = vanished(&base, &now);

  judged.faults = long
    .into_iter()
    .filter_map(|(path, one)| fault(path, one, before(path, one, &base, &gone, words), words))
    .collect();
  Ok(judged)
}

// The functions of a text, none where it is generated, written in no language read here, or no text.
fn read(path: &str, bytes: &[u8]) -> Option<Result<Vec<Function>, ()>> {
  if marked_generated(bytes) {
    return None;
  }

  let text = std::str::from_utf8(bytes).ok()?;
  let language = Language::of(path, text)?;

  Some(language.functions(text).map_err(|_| ()))
}

// The functions of each changed file as it stands, a file that cannot be read said in a notice.
fn standing(
  root: &Path,
  changed: &[String],
  words: &FunctionLengthWords,
  notices: &mut Vec<String>,
) -> Sides {
  let mut sides = Sides::new();

  for path in changed {
    let file = root.join(path);

    if !std::fs::symlink_metadata(&file).is_ok_and(|one| one.is_file()) {
      continue;
    }

    match std::fs::read(&file).ok().and_then(|bytes| read(path, &bytes)) {
      Some(Ok(functions)) => {
        sides.insert(path.clone(), functions);
      }
      Some(Err(())) => notices.push(fill_marks(&words.unread, &[("path", path)])),
      None => {}
    }
  }

  sides
}

// The functions of each changed file as the base holds it.
fn at_base(root: &Path, since: &str, changed: &[String]) -> Result<Sides, String> {
  let mut listing = vec!["ls-tree", "-r", "-z", "--name-only", since, "--"];

  listing.extend(changed.iter().map(String::as_str));

  let held = git_bytes(root, &listing)?;
  let held = String::from_utf8_lossy(&held);
  let held: HashSet<&str> = held.split('\0').collect();
  let mut sides = Sides::new();

  for path in changed.iter().filter(|path| held.contains(path.as_str())) {
    let bytes = git_bytes(root, &["show", &format!("{since}:{path}")])?;

    if let Some(Ok(functions)) = read(path, &bytes) {
      sides.insert(path.clone(), functions);
    }
  }

  Ok(sides)
}

// The functions of the base that no longer stand under their name in their file.
fn vanished<'a>(base: &'a Sides, now: &Sides) -> Vec<&'a Function> {
  base
    .iter()
    .flat_map(|(path, functions)| {
      functions
        .iter()
        .filter(move |old| !now.get(path).is_some_and(|new| new.iter().any(|one| one.name == old.name)))
    })
    .collect()
}

// Whether two functions have more than the share of the counted lines of each in common.
fn same_body(one: &Function, other: &Function, percent: usize) -> bool {
  let mut left: HashMap<&str, usize> = HashMap::new();

  for line in &one.counted {
    *left.entry(line).or_default() += 1;
  }

  let common = other
    .counted
    .iter()
    .filter(|line| {
      left.get_mut(line.as_str()).is_some_and(|count| {
        let held = *count > 0;

        *count = count.saturating_sub(1);
        held
      })
    })
    .count();

  [one, other].iter().all(|side| common * 100 > side.counted.len() * percent)
}

// The length a function had at the base: the longest under its name in its file, else the longest of those
// gone that it is the moved or renamed one of; none where it is new.
fn before(
  path: &str,
  function: &Function,
  base: &Sides,
  gone: &[&Function],
  words: &FunctionLengthWords,
) -> Option<usize> {
  let named = base
    .get(path)
    .into_iter()
    .flatten()
    .filter(|old| old.name == function.name)
    .map(|old| old.counted.len())
    .max();

  named.or_else(|| {
    gone
      .iter()
      .filter(|old| same_body(function, old, words.kept_percent))
      .map(|old| old.counted.len())
      .max()
  })
}

// The line of a function past the limit; none where it stood at least as long.
fn fault(
  path: &str,
  function: &Function,
  before: Option<usize>,
  words: &FunctionLengthWords,
) -> Option<String> {
  let lines = function.counted.len();

  if before.is_some_and(|before| before >= lines) {
    return None;
  }

  let template = if before.is_some() { &words.grown } else { &words.new };

  Some(fill_marks(
    template,
    &[
      ("path", path),
      ("line", &function.line.to_string()),
      ("function", &function.name),
      ("lines", &lines.to_string()),
      ("before", &before.unwrap_or_default().to_string()),
      ("limit", &words.limit.to_string()),
    ],
  ))
}
