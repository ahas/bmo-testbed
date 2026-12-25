//! The plugged check (docs/checks.md, 「The quick checks」): the outside names read from the set a checkout
//! stands in, the forms each is found in, and what a declaration sets aside.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_suite::quick::{Checked, plugged_check};

use bmo_testbed_core::declaration::Repository;

const PRESETS: &str = r#"
[[repository]]
name = "bmo-console"
folder = "services/console"

[[repository]]
name = "bmo-library"
folder = "base/library"

[[repository]]
name = "bmo-zorblat"
folder = "services/zorblat"

[[repository]]
name = "bmo-quux-maker"
folder = "tools/quux-maker"

[[repository]]
name = "bmo-voice"
folder = "services/voice"

[[repository]]
name = "bmo-work"
folder = "services/work"

[[repository]]
name = "bmo-research"
folder = "services/research"

[[repository]]
name = "bmo-ear"
folder = "tools/bmo-ear"

[[repository]]
name = "bmo-artifact"
folder = "services/artifact"

[[repository]]
name = "bmo-node"
folder = "services/node"

[preset.core]
clone = ["bmo-library"]
units = ["bmo-console"]
"#;

fn write(root: &Path, path: &str, text: &str) {
  let path = root.join(path);

  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, text).unwrap();
}

// A set holding a core checkout of the files given, with the presets file where `presets` is one.
fn set(presets: Option<&str>, files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
  let set = tempfile::tempdir().unwrap();
  let root = set.path().join("services/console");

  if let Some(presets) = presets {
    write(set.path(), "presets.toml", presets);
  }

  write(&root, "testbed.toml", "testbed = 0\n");

  for (path, text) in files {
    write(&root, path, text);
  }

  let made = Command::new("git")
    .args(["init", "-q"])
    .current_dir(&root)
    .stdin(Stdio::null())
    .status()
    .unwrap();

  assert!(made.success());

  (set, root)
}

fn checked(root: &Path) -> Checked {
  plugged_check(&Repository::read(root).unwrap())
}

// The faults of the lines given, one file a line, as `line number name`.
fn names_found(text: &str) -> Vec<String> {
  let (_set, root) = set(Some(PRESETS), &[("held.txt", text)]);

  checked(&root)
    .lines
    .iter()
    .skip(1)
    .map(|line| {
      let (at, said) = line.trim().split_once(": names ").unwrap();
      let (name, _) = said.split_once(',').unwrap();

      format!("{} {name}", at.rsplit(':').next().unwrap())
    })
    .collect()
}

#[test]
fn a_name_of_a_row_or_of_a_folder_alone_is_outside_and_a_core_name_is_not() {
  let (set, root) = set(Some(PRESETS), &[("held.txt", "zorblat\nbmo-console and library\nmimsy\ngyre\n")]);

  write(set.path(), "apps/mimsy/tool.toml", "");
  write(set.path(), "services/console/testbed.toml", "testbed = 0\n");
  write(set.path(), "tools/gyre/notes.txt", "a folder with no manifest is no service\n");

  let found = checked(&root);

  assert!(found.faulted);
  assert_eq!(
    found.lines[1..],
    [
      "  held.txt:1: names zorblat, which is no part of the core",
      "  held.txt:3: names mimsy, which is no part of the core"
    ]
  );
}

#[test]
fn a_name_that_is_no_ordinary_word_is_found_as_a_word_however_it_is_written() {
  let text = [
    "ZORBLAT_TOKEN",
    "see Zorblat로",
    "quuxmaker, quux_maker, Quux Maker",
    "zorblats and azorblat",
    "\"bmo/zorblat_messages\"",
  ]
  .join("\n");

  assert_eq!(names_found(&text), ["1 zorblat", "2 zorblat", "3 quux-maker", "5 zorblat"]);
}

#[test]
fn a_name_that_is_an_ordinary_word_is_found_only_in_the_forms_that_name_the_service() {
  let caught = [
    ("unit = \"voice\"", "voice"),
    ("database = \"bmo_voice\"", "voice"),
    ("file = \"research/research.db\"", "research"),
    ("`ear/listen`", "ear"),
    ("\"bmo/work_room_open\"", "work"),
    ("'call bmo/work_room_open'", "work"),
    ("ARTIFACT_ADDRESS=", "artifact"),
    ("\"voice/encoder\"", "voice"),
    ("subject: service:voice,", "voice"),
    ("units = [\"console\", \"voice\"]", "voice"),
    ("\"namespace\": \"work\"", "work"),
  ];

  for (line, name) in caught {
    assert_eq!(names_found(line), [format!("1 {name}")], "{line}");
  }

  assert_eq!(
    names_found("repositories = [\n  \"console\",\n  # the second\n  \"voice\",\n]\n"),
    ["4 voice"]
  );

  let passed = [
    "bmo-node-link",
    "\"node\"",
    "NODE_TOKEN",
    "BMO_NODE",
    "a voice, a note of work",
    "service:voicemail",
    "slot = \"web/voice\"",
    "display_unit = \"voice\"",
  ];

  for line in passed {
    assert_eq!(names_found(line), Vec::<String>::new(), "{line}");
  }
}

#[test]
fn what_the_declaration_sets_aside_and_what_is_no_code_is_left_unread() {
  let declared = "testbed = 0\n[check.plugged]\nallow = [{ text = \"~/kept/bmo-node\", why = \"a folder\" }]\nexcept = [\"prompts\"]\n";
  let (_set, root) = set(
    Some(PRESETS),
    &[
      ("testbed.toml", declared),
      ("src/home.rs", "// ~/kept/bmo-node\n// zorblat\n"),
      ("prompts/say.txt", "zorblat\n"),
      ("prompts/say.md", "zorblat\n"),
      ("tests/a.rs", "zorblat\n"),
      ("docs/a.md", "zorblat\n"),
      ("Cargo.lock", "zorblat\n"),
      ("NOTICE", "zorblat\n"),
      ("src/made.ts", "// @generated\nzorblat\n"),
    ],
  );

  assert_eq!(
    checked(&root).lines[1..],
    ["  src/home.rs:2: names zorblat, which is no part of the core"]
  );
}

#[test]
fn the_markdown_an_agent_is_given_is_read_and_other_documents_are_not() {
  let (_set, root) = set(
    Some(PRESETS),
    &[
      ("SKILL.md", "zorblat\n"),
      ("docs/a.md", "zorblat\n"),
      ("prompts/a.md", "zorblat\n"),
      ("tools/x/manual.md", "zorblat\n"),
    ],
  );
  let mut found = checked(&root).lines.split_off(1);

  found.sort();

  assert_eq!(
    found,
    [
      "  SKILL.md:1: names zorblat, which is no part of the core",
      "  prompts/a.md:1: names zorblat, which is no part of the core",
      "  tools/x/manual.md:1: names zorblat, which is no part of the core"
    ]
  );
}

#[test]
fn all_the_markdown_of_a_skill_folder_is_read() {
  let (_set, root) = set(
    Some(PRESETS),
    &[
      ("skills/a/SKILL.md", "plain\n"),
      ("skills/a/references/deep/x.md", "zorblat\n"),
      ("skills/b/references/x.md", "zorblat\n"),
    ],
  );

  assert_eq!(
    checked(&root).lines[1..],
    ["  skills/a/references/deep/x.md:1: names zorblat, which is no part of the core"]
  );
}

#[test]
fn a_path_left_unread_that_does_not_stand_is_a_fault() {
  let declared = "testbed = 0\n[check.plugged]\nexcept = [\"gone\"]\n";
  let (_set, root) = set(Some(PRESETS), &[("testbed.toml", declared)]);
  let found = checked(&root);

  assert!(found.faulted);
  assert_eq!(found.lines[1..], ["  except names gone, which does not stand"]);
}

#[test]
fn with_no_presets_file_the_check_passes_and_says_no_name_was_checked_and_one_that_does_not_read_fails() {
  let (_set, root) = set(None, &[("held.txt", "zorblat\n")]);
  let found = checked(&root);

  assert!(!found.faulted);
  assert!(found.lines[0].contains("no outside name was checked"), "{:?}", found.lines);

  let (_set, root) = self::set(Some("[[repository]\n"), &[]);

  assert!(checked(&root).faulted);
}
