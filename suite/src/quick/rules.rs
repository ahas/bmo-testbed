//! The declared code rules (docs/checks.md, 「The quick checks」): each `[[check.rule]]` reads the files its
//! globs reach, recorded input among them, and refuses either every line its expression matches or, naming
//! no expression, the files themselves.

use std::collections::BTreeSet;
use std::path::Path;

use bmo_testbed_core::declaration::{CheckRule, glob_matches};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use regex::Regex;

use super::Findings;
use super::files::read_utf8;
use crate::files::checkout_files;

fn reaches(rule: &CheckRule, path: &str) -> bool {
  let matches = |globs: &[String]| globs.iter().any(|glob| glob_matches(glob, path));

  matches(&rule.files) && !matches(&rule.except)
}

/// The check over the checkout at `root`; the files counted are those some rule reaches.
pub fn checkout_rules(root: &Path, rules: &[CheckRule]) -> Findings {
  let words = &QUICK_CHECKS.rules;
  let mut files = checkout_files(root);
  let mut reached = BTreeSet::new();
  let mut findings = Vec::new();

  files.retain(|path| root.join(path).is_file());
  files.sort();

  for rule in rules {
    let line = rule.line.as_ref().map(|line| Regex::new(line).expect("a declared rule's line reads"));

    for path in files.iter().filter(|path| reaches(rule, path)) {
      reached.insert(path);

      let marks = [("path", path.as_str()), ("id", &rule.id), ("why", &rule.why)];
      let Some(line) = &line else {
        findings.push(fill_marks(&words.file_hit, &marks));
        continue;
      };
      let Some(text) = read_utf8(root, path) else { continue };

      for (number, _) in text.lines().enumerate().filter(|(_, text)| line.is_match(text)) {
        let number = (number + 1).to_string();

        findings.push(fill_marks(&words.line_hit, &[marks.as_slice(), &[("line", &number)]].concat()));
      }
    }
  }

  Findings {
    paths: reached.len(),
    findings,
  }
}
