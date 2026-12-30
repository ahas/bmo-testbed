//! The functions a change added or grew past the limit of their length (docs/checks.md, 「The quick
//! checks」), over a scratch repository.

use std::path::Path;

use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_suite::quick::function_length::{Judged, judge};

use crate::stand::{git, write};

// A Rust function of `lines` counted lines, its body's lines its own by `tag`.
fn function(name: &str, tag: &str, lines: usize) -> String {
  let body: String = (0..lines - 2).map(|at| format!("  let {tag}{at} = {at};\n")).collect();

  format!("fn {name}() {{\n{body}}}\n")
}

fn repository(files: &[(&str, String)]) -> (tempfile::TempDir, String) {
  let dir = tempfile::tempdir().unwrap();

  git(dir.path(), &["init", "-q", "-b", "main"]);

  for (path, text) in files {
    write(dir.path(), path, text);
  }

  git(dir.path(), &["add", "-A"]);
  git(dir.path(), &["commit", "-qm", "base", "--allow-empty"]);

  let base = git(dir.path(), &["rev-parse", "HEAD"]);

  (dir, base)
}

fn faults(root: &Path, since: &str) -> Vec<String> {
  judge(root, since).unwrap().faults
}

// The path, line and name of each fault with its lengths, as the policy's words open them.
fn opens(faults: &[String]) -> Vec<&str> {
  faults.iter().map(|one| one.split(", over").next().unwrap()).collect()
}

#[test]
fn a_new_function_is_held_to_the_limit_and_a_grown_one_to_what_it_was() {
  let limit = QUICK_CHECKS.function_length.limit;
  let (dir, base) = repository(&[("old.rs", function("long", "a", limit + 9))]);

  write(dir.path(), "old.rs", &function("long", "a", limit + 10));
  write(dir.path(), "new.rs", &function("over", "b", limit + 1));
  write(dir.path(), "full.rs", &function("full", "c", limit));

  let found = faults(dir.path(), &base);

  assert_eq!(
    opens(&found),
    [
      format!("new.rs:1: over holds {} lines", limit + 1),
      format!("old.rs:1: long holds {} lines, {} before this change", limit + 10, limit + 9),
    ]
  );
}

#[test]
fn a_long_function_edited_shrunk_renamed_or_moved_passes() {
  let limit = QUICK_CHECKS.function_length.limit;
  let (dir, base) = repository(&[
    ("edited.rs", function("edited", "a", limit + 9)),
    ("shrunk.rs", function("shrunk", "b", limit + 9)),
    ("renamed.rs", function("old_name", "c", limit + 9)),
    ("gone.rs", function("moved", "d", limit + 9)),
  ]);
  let root = dir.path();

  write(root, "edited.rs", &function("edited", "a", limit + 9).replace("= 0;", "= 100;"));
  write(root, "shrunk.rs", &function("shrunk", "b", limit + 3));
  write(root, "renamed.rs", &function("new_name", "c", limit + 9));
  std::fs::remove_file(root.join("gone.rs")).unwrap();
  write(root, "there.rs", &function("moved", "d", limit + 9));
  git(root, &["add", "-A"]);
  git(root, &["commit", "-qm", "change"]);

  assert_eq!(faults(root, &base), Vec::<String>::new());
}

#[test]
fn a_piece_of_half_a_removed_function_or_a_copy_of_a_standing_one_is_new() {
  let limit = QUICK_CHECKS.function_length.limit;
  let whole = function("whole", "a", 2 * limit + 40);
  let (dir, base) =
    repository(&[("split.rs", whole.clone()), ("kept.rs", function("kept", "b", limit + 9))]);
  let piece: String = whole.lines().skip(1).take(limit).map(|line| format!("{line}\n")).collect();

  write(dir.path(), "split.rs", &format!("fn piece() {{\n{piece}}}\n"));
  write(dir.path(), "copy.rs", &function("copy", "b", limit + 9));
  write(dir.path(), "kept.rs", &format!("// touched\n{}", function("kept", "b", limit + 9)));

  let found = faults(dir.path(), &base);

  assert_eq!(
    opens(&found),
    [
      format!("copy.rs:1: copy holds {} lines", limit + 9),
      format!("split.rs:1: piece holds {} lines", limit + 2),
    ]
  );
}

#[test]
fn generated_and_foreign_files_are_left_out_and_an_unread_one_is_named() {
  let long = function("long", "a", QUICK_CHECKS.function_length.limit + 1);
  let (dir, base) = repository(&[]);

  write(dir.path(), "made.rs", &format!("// @generated\n{long}"));
  write(dir.path(), "vendor/lib.rs", &long);
  write(dir.path(), "fixtures/input.rs", &long);
  write(dir.path(), "broken.rs", "fn (");

  let judged = judge(dir.path(), &base).unwrap();

  assert_eq!(judged.faults, Vec::<String>::new());
  assert_eq!(judged.notices.len(), 1, "{:?}", judged.notices);
  assert!(judged.notices[0].contains("broken.rs"), "{:?}", judged.notices);
}

#[test]
fn a_base_the_history_does_not_hold_judges_nothing_and_says_so() {
  let (dir, _) = repository(&[]);
  let missing = "0123456789012345678901234567890123456789";

  write(dir.path(), "new.rs", &function("over", "a", QUICK_CHECKS.function_length.limit + 1));

  let Judged { faults, notices } = judge(dir.path(), missing).unwrap();

  assert_eq!(faults, Vec::<String>::new());
  assert!(notices.iter().any(|line| line.contains(missing)), "{notices:?}");
}
