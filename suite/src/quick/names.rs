//! The names check (docs/checks.md, 「The quick checks」): no file of the checkout holds a name the list kept
//! outside it gives. A finding names the file and the line, never the name.

use std::path::Path;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use serde::Deserialize;

use super::Findings;
use super::files::read_utf8;
use crate::files::checkout_files;

#[derive(Deserialize)]
struct NamesList {
  /// Matched as whole words in any case.
  #[serde(default)]
  words: Vec<String>,
  /// Matched as whole words as written.
  #[serde(default)]
  exact_words: Vec<String>,
  /// Matched wherever they stand, as a name that takes its endings with no space is.
  #[serde(default)]
  anywhere: Vec<String>,
  /// Terms holding a name as part of themselves, set aside before the names are matched.
  #[serde(default)]
  allowed: Vec<String>,
}

// Whether `text` holds `word` standing apart: no letter, digit or underscore on either side.
fn holds_word(text: &str, word: &str) -> bool {
  let apart = |one: Option<char>| one.is_none_or(|one| !(one.is_alphanumeric() || one == '_'));

  text
    .match_indices(word)
    .any(|(at, _)| apart(text[..at].chars().next_back()) && apart(text[at + word.len()..].chars().next()))
}

impl NamesList {
  fn read(from: &Path) -> Result<Self, String> {
    let path = from.display().to_string();
    let text = std::fs::read_to_string(from)
      .map_err(|why| fill_marks(&QUICK_CHECKS.unreadable, &[("path", &path), ("why", &why.to_string())]))?;
    let mut list: Self = toml::from_str(&text).map_err(|why| {
      let start = why.span().map_or(0, |span| span.start);
      let line = text[..start].matches('\n').count() + 1;

      fill_marks(&QUICK_CHECKS.names.not_list, &[("path", &path), ("line", &line.to_string())])
    })?;

    list.words = list.words.iter().map(|word| word.to_lowercase()).collect();

    Ok(list)
  }

  fn held_by(&self, line: &str) -> bool {
    let line = self.allowed.iter().fold(line.to_owned(), |line, term| line.replace(term.as_str(), " "));
    let lowered = line.to_lowercase();

    self.words.iter().any(|word| holds_word(&lowered, word))
      || self.exact_words.iter().any(|word| holds_word(&line, word))
      || self.anywhere.iter().any(|name| line.contains(name.as_str()))
  }
}

/// The check over every text file of the checkout at `root`, against the list at `from`; an error where the
/// list does not read.
pub fn checkout_listed_names(root: &Path, from: &Path) -> Result<Findings, String> {
  let list = NamesList::read(from)?;
  let mut found = Findings::default();

  for path in checkout_files(root).into_iter().filter(|path| root.join(path).is_file()) {
    let Some(text) = read_utf8(root, &path) else { continue };

    found.paths += 1;

    for (number, _) in text.lines().enumerate().filter(|(_, line)| list.held_by(line)) {
      let marks = [("path", path.as_str()), ("line", &(number + 1).to_string())];

      found.findings.push(fill_marks(&QUICK_CHECKS.names.hit, &marks));
    }
  }

  Ok(found)
}
