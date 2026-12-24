//! The names check (docs/checks.md, 「The quick checks」): each of the four lists, a list that is not named
//! and one that does not read, with no name ever said.

use bmo_testbed_suite::quick::{Checked, names_check};

use crate::quick::{checkout, env, repository};

fn checked(list: Option<&str>, text: &str) -> Checked {
  let dir = checkout(&[("held.txt", text)]);
  let kept = tempfile::tempdir().unwrap();
  let mut env = env();

  if let Some(list) = list {
    let path = kept.path().join("names.toml");

    std::fs::write(&path, list).unwrap();
    env.insert("BMO_NAMES_LIST".to_owned(), path.to_string_lossy().into_owned());
  }

  names_check(&repository(&dir), &env)
}

#[test]
fn each_list_is_matched_its_own_way_and_the_name_is_never_said() {
  let list = concat!(
    "words = [\"Zorblat\"]\n",
    "exact_words = [\"Quux\"]\n",
    "anywhere = [\"mimsy\"]\n",
    "allowed = [\"zorblat-road\"]\n",
  );
  let text = [
    "ZORBLAT here",
    "zorblats and my_zorblat",
    "Quux here",
    "quux here",
    "themimsyone",
    "the zorblat-road",
  ]
  .join("\n");
  let found = checked(Some(list), &text);

  assert!(found.faulted);
  assert_eq!(
    found.lines[1..],
    [
      "  held.txt:1: a listed name",
      "  held.txt:3: a listed name",
      "  held.txt:5: a listed name"
    ]
  );
}

#[test]
fn with_no_list_named_the_check_passes_and_says_the_names_were_not_checked() {
  let found = checked(None, "anything\n");

  assert!(!found.faulted);
  assert!(found.lines[0].contains("the names were not checked"), "{:?}", found.lines);
}

#[test]
fn a_list_that_does_not_read_fails_without_quoting_it() {
  for list in ["words = [\"zorblat\"\n", "words = \"zorblat\"\n", "words = [\"a\"]\nzorblat\n"] {
    let found = checked(Some(list), "anything\n");

    assert!(found.faulted, "{list}");
    assert!(found.lines[1].contains("does not read as a list of names"), "{:?}", found.lines);
    assert!(!found.lines.join("\n").contains("zorblat"), "{:?}", found.lines);
  }
}

#[test]
fn a_list_that_is_not_there_fails() {
  let dir = checkout(&[("held.txt", "anything\n")]);
  let mut env = env();

  env.insert("BMO_NAMES_LIST".to_owned(), "/nonexistent/names.toml".to_owned());

  assert!(names_check(&repository(&dir), &env).faulted);
}
