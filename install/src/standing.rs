//! The values an install's standing settings files hold, read back by matching each file against the template its
//! declaration writes it from (docs/install.md, 「A settings file that is absent」).
//!
//! The files are matched line by line, not parsed: what is read is a template's own output, which is TOML, an
//! environment file or a bare value as its declaration chose, and the template is none of these until filled.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::template::{cut, read_value};

/// Each value found, by the name its marks call it; none where the files hold different ones.
pub type Recovered = BTreeMap<String, Option<String>>;

/// The values the standing files hold, each file given with its template. `values` are the declared values, whose
/// marks are read through them; a file that does not stand gives nothing.
pub fn recover(files: &[(PathBuf, &str)], values: &BTreeMap<&str, &str>) -> Recovered {
  let mut found = Recovered::new();

  for (path, template) in files {
    let Some(held) = read_value(path) else {
      continue;
    };

    if let Some(name) = whole(template) {
      if !held.contains('\n') {
        keep(&mut found, name, &held);
      }

      continue;
    }

    let held = keyed_lines(&held);

    for (table, key, value) in keyed_lines(&expanded(template, values)) {
      let Some((literals, names)) = cut(value).filter(|(_, names)| !names.is_empty()) else {
        continue;
      };

      for (_, _, line) in held.iter().filter(|(there, name, _)| *there == table && *name == key) {
        for (name, capture) in names.iter().zip(captures(&literals, line).unwrap_or_default()) {
          keep(&mut found, name, capture);
        }
      }
    }
  }

  found
}

// The mark a template is nothing but, as a token's or an input's own file is written.
fn whole(template: &str) -> Option<&str> {
  match cut(template.trim())? {
    (literals, names) if names.len() == 1 && literals.iter().all(|literal| literal.is_empty()) => {
      Some(names[0])
    }
    _ => None,
  }
}

// The template with each declared value that names others written out, so those are read back too.
fn expanded(template: &str, values: &BTreeMap<&str, &str>) -> String {
  values
    .iter()
    .filter(|(_, value)| value.contains("{{"))
    .fold(template.to_owned(), |text, (name, value)| {
      text.replace(&format!("{{{{{name}}}}}"), value)
    })
}

// Every `key = value` line with the table it stands under. A list of tables is passed over, since its entries share
// their keys.
fn keyed_lines(text: &str) -> Vec<(&str, &str, &str)> {
  let mut table = "";
  let mut lines = Vec::new();

  for line in text.lines() {
    let line = line.trim_end();
    let header = line.split_once('#').map_or(line, |(before, _)| before).trim();

    if header.starts_with('[') && header.ends_with(']') {
      table = header;
    } else if let Some((key, value)) = line.split_once('=') {
      let key = key.trim();
      let plain = !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || "._-\"".contains(c));

      if plain && !table.starts_with("[[") {
        lines.push((table, key, value.trim()));
      }
    }
  }

  lines
}

// What stands in a line where the marks stood, where its literal parts match; none where they do not, or where a
// part between two marks is empty or found twice, so the line could be split more than one way.
fn captures<'a>(literals: &[&str], line: &'a str) -> Option<Vec<&'a str>> {
  let (first, rest) = literals.split_first()?;
  let (last, between) = rest.split_last()?;
  let mut left = line.strip_prefix(first)?.strip_suffix(last)?;
  let mut found = Vec::new();

  for literal in between {
    if literal.is_empty() || left.matches(literal).count() != 1 {
      return None;
    }

    let (capture, after) = left.split_once(literal)?;

    found.push(capture);
    left = after;
  }

  found.push(left);
  Some(found)
}

// A capture kept under its name, where it can be a value of it. Quotes and backslashes are the file's own writing
// of a value, which is not undone here.
fn keep(found: &mut Recovered, name: &str, capture: &str) {
  let name = name.strip_suffix('?').unwrap_or(name);
  let fits = match name.split_once('.') {
    Some(("port", _)) => capture.parse::<u16>().is_ok(),
    Some(("token", _)) => !capture.contains(char::is_whitespace),
    Some(("input" | "postgres", _)) => true,
    _ => name == "valkey.url",
  };

  if !fits || capture.is_empty() || capture.contains(['"', '\'', '\\']) {
    return;
  }

  let held = found.entry(name.to_owned()).or_insert_with(|| Some(capture.to_owned()));

  if held.as_deref().is_some_and(|held| held != capture) {
    *held = None;
  }
}
