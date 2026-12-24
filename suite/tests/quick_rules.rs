//! The declared code rules (docs/checks.md, 「The quick checks」): a line rule names each line it matches, a
//! file rule each file it reaches, and `except` alone leaves a file out.

use bmo_testbed_suite::quick::{Checked, rules_check};

use crate::quick::{checkout, repository};

fn checked(rule: &str, files: &[(&str, &str)]) -> Checked {
  let declaration = format!("testbed = 0\n[check]\nquick = [\"rules\"]\n[[check.rule]]\n{rule}");
  let dir = checkout(&[files, &[("testbed.toml", declaration.as_str())]].concat());

  rules_check(&repository(&dir))
}

#[test]
fn a_line_rule_names_every_line_it_matches_in_recorded_input_too_and_not_in_an_excepted_file() {
  let rule = "id = \"no-marker\"\nfiles = [\"**/*.txt\"]\nexcept = [\"kept/**\"]\nline = \"FIXME\"\nwhy = \"mend it\"\n";
  let found = checked(
    rule,
    &[
      ("a.txt", "one\nFIXME two\n"),
      ("fixtures/b.txt", "FIXME\n"),
      ("kept/c.txt", "FIXME\n"),
      ("d.md", "FIXME\n"),
    ],
  );

  assert!(found.faulted);
  assert_eq!(
    found.lines[1..],
    ["  a.txt:2: no-marker: mend it", "  fixtures/b.txt:1: no-marker: mend it"]
  );
}

#[test]
fn a_file_rule_names_every_file_it_reaches_whatever_its_bytes() {
  let rule = "id = \"root-manifest\"\nfiles = [\"package.json\", \"*.bin\"]\nwhy = \"move it\"\n";
  let declaration = format!("testbed = 0\n[check]\nquick = [\"rules\"]\n[[check.rule]]\n{rule}");
  let dir = checkout(&[
    ("testbed.toml", declaration.as_str()),
    ("package.json", "{}"),
    ("site/package.json", "{}"),
  ]);

  std::fs::write(dir.path().join("held.bin"), [0xff, 0x00]).unwrap();

  let found = rules_check(&repository(&dir));

  assert_eq!(
    found.lines[1..],
    ["  held.bin: root-manifest: move it", "  package.json: root-manifest: move it"]
  );
}
