//! Code repeated across repositories (docs/checks.md, 「Code repeated across repositories」): ten lines two
//! repositories share are found and nine are not, nor are imports, comments or generated files, and a change
//! is told the runs it adds and none it already held.

use std::path::Path;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::turn::Env;
use bmo_testbed_suite::quick::copies::{Change, added_copies, copies_report};

use crate::stand::{git, write};

fn code(name: &str, count: usize) -> String {
  (0..count).map(|line| format!("let {name}_{line} = read_value({line});\n")).collect()
}

// A repository on `main` holding the files, committed.
fn committed(root: &Path, name: &str, files: &[(&str, &str)]) -> Repository {
  write(root, "testbed.toml", &format!("testbed = 0\nname = \"{name}\"\n"));

  for (path, text) in files {
    write(root, path, text);
  }

  git(root, &["init", "-q", "-b", "main"]);
  git(root, &["add", "-A"]);
  git(root, &["commit", "-qm", "start"]);
  Repository::read(root).unwrap()
}

// The environment naming a registry of the repositories.
fn registry(dir: &Path, repositories: &[&str]) -> Env {
  let listed: Vec<String> = repositories.iter().map(|one| format!("\"{one}\"")).collect();

  write(dir, "checkouts.toml", &format!("checkouts = [{}]\n", listed.join(", ")));
  Env::from([
    ("HOME".to_owned(), dir.to_string_lossy().into_owned()),
    (
      "BMO_TESTBED_CHECKOUTS".to_owned(),
      dir.join("checkouts.toml").to_string_lossy().into_owned(),
    ),
  ])
}

// "ten lines two repositories share are found; nine lines, imports, comments and generated files are not"
#[test]
fn ten_shared_lines_are_found_and_nine_imports_comments_and_generated_files_are_not() {
  let dir = tempfile::tempdir().unwrap();
  let imports: String = (0..12).map(|one| format!("use crate::part_{one}::Thing;\n")).collect();
  let comments: String = (0..12).map(|one| format!("// the reason number {one} stands\n")).collect();
  let generated = format!("// @generated\n{}", code("made", 12));
  let shared = [
    ("src/ten.rs", code("ten", 10)),
    ("src/nine.rs", code("nine", 9)),
    ("src/imports.rs", imports),
    ("src/comments.rs", comments),
    ("src/made.rs", generated),
  ];
  let files: Vec<(&str, &str)> = shared.iter().map(|(path, text)| (*path, text.as_str())).collect();

  committed(&dir.path().join("one"), "one", &files);
  committed(&dir.path().join("two"), "two", &files);

  let report = copies_report(&registry(dir.path(), &["one", "two"])).unwrap();
  let found: Vec<&str> = report
    .groups
    .iter()
    .flat_map(|group| &group.places)
    .map(|place| place.path.as_str())
    .collect();

  assert_eq!(found, ["src/ten.rs", "src/ten.rs"]);
  assert_eq!(report.product.repeated, 20);
}

// "a change is told the run it adds that another repository holds, and no copy it held before"
#[test]
fn a_change_is_told_the_copy_it_adds_and_not_one_it_held() {
  let dir = tempfile::tempdir().unwrap();
  let (old, new) = (code("old", 10), code("new", 12));

  committed(&dir.path().join("other"), "other", &[("src/old.rs", &old), ("src/new.rs", &new)]);

  let own = committed(&dir.path().join("own"), "own", &[("src/old.rs", &old)]);
  let env = registry(dir.path(), &["other", "own"]);
  let change = [Change {
    repository: &own,
    since: "main",
  }];

  write(&own.root, "src/old.rs", &format!("{old}let mine = 1;\n"));
  assert!(added_copies(&change, &env).is_empty());

  write(&own.root, "src/added.rs", &new);
  assert_eq!(
    added_copies(&change, &env),
    ["notice: own: src/added.rs:1-12: 12 lines this change adds stand in other src/new.rs too"]
  );
}

// "where no registry stands, a change with something to look up is told copies were not looked for"
#[test]
fn a_missing_registry_is_said() {
  let dir = tempfile::tempdir().unwrap();
  let own = committed(&dir.path().join("own"), "own", &[]);
  let env = Env::from([("HOME".to_owned(), dir.path().to_string_lossy().into_owned())]);

  write(&own.root, "src/added.rs", &code("new", 10));

  let said = added_copies(
    &[Change {
      repository: &own,
      since: "main",
    }],
    &env,
  );

  assert!(said.len() == 1 && said[0].contains("copies were not looked for"), "{said:?}");
}

// "a run moved from a checkout changed beside this one is no copy, though its main still holds it"
#[test]
fn a_run_moved_from_a_checkout_of_the_same_set_is_not_told() {
  let dir = tempfile::tempdir().unwrap();
  let moved = code("moved", 10);
  let base = committed(&dir.path().join("base"), "base", &[]);
  let service = committed(&dir.path().join("service"), "service", &[("src/moved.rs", &moved)]);
  let env = registry(dir.path(), &["base", "service"]);

  write(&base.root, "src/moved.rs", &moved);
  std::fs::remove_file(service.root.join("src/moved.rs")).unwrap();

  let changes = [&base, &service].map(|repository| Change {
    repository,
    since: "main",
  });

  assert!(added_copies(&changes, &env).is_empty());
  assert_eq!(added_copies(&changes[..1], &env).len(), 1);
}
