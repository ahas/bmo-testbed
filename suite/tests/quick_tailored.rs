//! Lines tailored to one (docs/checks.md, 「Lines tailored to one」): a change is told the comparisons with
//! fixed text it adds, and no line it held or moved, no test file's and no comparison of two variables.

use std::path::Path;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_suite::quick::copies::Change;
use bmo_testbed_suite::quick::tailored::{added_tailored, tailored_report};

use crate::stand::{git, write};

fn committed(root: &Path, files: &[(&str, &str)]) -> Repository {
  write(root, "testbed.toml", "testbed = 0\nname = \"own\"\n\n[check]\nquick = [\"tailored\"]\n");

  for (path, text) in files {
    write(root, path, text);
  }

  git(root, &["init", "-q", "-b", "main"]);
  git(root, &["add", "-A"]);
  git(root, &["commit", "-qm", "start"]);
  Repository::read(root).unwrap()
}

// "a change is told the comparison it adds, and no line it held or moved, no test file, no two variables"
#[test]
fn a_change_is_told_the_comparison_it_adds_alone() {
  let dir = tempfile::tempdir().unwrap();
  let held = "if (lang === 'xx') pick()\n";
  let moved = "if (user.id == 'first') pick()\n";
  let own = committed(dir.path(), &[("src/held.ts", held), ("src/from.ts", moved)]);
  let change = [Change {
    repository: &own,
    since: "main",
  }];

  write(
    &own.root,
    "src/held.ts",
    &format!("{held}if (lang === other.lang) pick()\nif (typeof model === 'string') pick()\n"),
  );
  write(&own.root, "src/from.ts", "");
  write(&own.root, "src/to.ts", moved);
  write(&own.root, "tests/new.ts", "if (model == 'some') pick()\n");
  assert!(added_tailored(&change).is_empty());

  write(&own.root, "src/added.rs", "  if model.name.as_str() == \"some\" {}\n");
  assert_eq!(
    added_tailored(&change),
    [
      "notice: tailored: own: src/added.rs:1: this change adds a comparison of a name with fixed text: if model.name.as_str() == \"some\" {}"
    ]
  );
}

// "a repository that does not turn the notice on is told nothing, and may still ask for the report"
#[test]
fn a_repository_saying_nothing_is_told_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let mut own = committed(dir.path(), &[]);

  write(&own.root, "testbed.toml", "testbed = 0\nname = \"own\"\n");
  own = Repository::read(&own.root).unwrap();
  write(&own.root, "src/added.ts", "if (lang === 'xx') pick()\n");

  assert!(
    added_tailored(&[Change {
      repository: &own,
      since: "main"
    }])
    .is_empty()
  );
  assert_eq!(tailored_report(&own).len(), 1);
}

// "each shape of comparison is found, and a name that is none of the policy's is not"
#[test]
fn each_shape_of_comparison_is_found() {
  let dir = tempfile::tempdir().unwrap();
  let found = [
    "if 'xx' != userLang: pass",
    "locale.startsWith(\"xx\")",
    "process.platform === 'some'",
    "['a', 'b'].includes(provider)",
    "if time_zone == Some(\"Some/Where\") {}",
    "if (os.type() == 'Some') {}",
  ];
  let passed = [
    "status == 'open'",
    "cost == 'free'",
    "lang == ''",
    "account.status == 'on'",
    "account.ends_with('\\n')",
  ];
  let text = format!("{}\n{}\n", found.join("\n"), passed.join("\n"));
  let own = committed(dir.path(), &[("src/all.ts", &text)]);
  let lines: Vec<String> = tailored_report(&own).into_iter().map(|line| line.text).collect();

  assert_eq!(lines, found);
}
