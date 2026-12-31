//! The scratch folder a test run and a suite unit are handed, gone once the testbed has ended.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::stand::{checkout, ran, testbed};

// The binary with a temporary folder of the test's own.
fn with_temporary(dir: &Path, data: &Path, args: &[&str]) -> Command {
  let temporary = data.join("tmp");
  std::fs::create_dir_all(&temporary).unwrap();
  let mut command = testbed(dir, data, args);

  command.env("TMPDIR", temporary);
  command
}

#[test]
fn a_test_run_is_handed_a_scratch_folder_that_goes_with_it() {
  use std::os::unix::fs::PermissionsExt as _;

  let dir = tempfile::tempdir().unwrap();
  let cargo = dir.path().join("cargo");
  std::fs::write(&cargo, "#!/bin/sh\ntest -d \"$BMO_TESTBED_SCRATCH\" && echo \"$TMPDIR\" >said\n")
    .unwrap();
  std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
  let path = format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap());

  let done = ran(with_temporary(dir.path(), dir.path(), &["run", "--", "cargo", "test"]).env("PATH", path));

  assert_eq!(done.code, 0, "{}", done.err);
  let scratch = PathBuf::from(std::fs::read_to_string(dir.path().join("said")).unwrap().trim());
  assert!(scratch.starts_with(dir.path().join("tmp").canonicalize().unwrap()), "{scratch:?}");
  assert!(!scratch.exists(), "gone with the testbed");
}

const UNIT: &str = r#"import { expect, test } from "bun:test";
import { existsSync, writeFileSync } from "node:fs";

test("stands in a scratch folder", () => {
  expect(existsSync(process.env.BMO_TESTBED_SCRATCH ?? "")).toBe(true);
  writeFileSync("said", process.env.TMPDIR ?? "");
});
"#;

#[test]
fn a_suite_unit_is_handed_a_scratch_folder_that_goes_with_the_suite() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");
  checkout(&repo, "testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n");
  std::fs::write(repo.join("scratch.test.ts"), UNIT).unwrap();

  let done = ran(&mut with_temporary(&repo, dir.path(), &["suite"]));

  assert_eq!(done.code, 0, "{}", done.err);
  let scratch = PathBuf::from(std::fs::read_to_string(repo.join("said")).unwrap());
  assert!(scratch.starts_with(dir.path().join("tmp").canonicalize().unwrap()), "{scratch:?}");
  assert!(!scratch.exists(), "gone with the testbed");
}
