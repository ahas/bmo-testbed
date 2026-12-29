//! A run split into shares (docs/suite.md, 「A share of a run」): the shares together run every test once.

use std::path::Path;

use crate::stand::{Ran, checkout, ended, testbed};

fn shared(repo: &Path, data: &Path, share: &str, args: &[&str]) -> Ran {
  let mut command = testbed(repo, data, args);

  command.env("BMO_TESTBED_SHARE", share).env("BMO_CARGO_TARGET_DIR", data.join("target"));
  std::os::unix::process::CommandExt::process_group(&mut command, 0);
  ended(command.spawn().unwrap())
}

#[test]
fn the_shares_of_a_cargo_test_run_each_test_once_and_a_failure_fails_its_share() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");
  let names: Vec<String> = (0..6).map(|at| format!("case_{at}")).collect();
  let cases: String = names.iter().map(|name| format!("#[test]\nfn {name}() {{}}\n")).collect();

  checkout(&repo, "testbed = 0\n");
  std::fs::create_dir_all(repo.join("src")).unwrap();
  std::fs::create_dir_all(repo.join("tests")).unwrap();
  std::fs::write(
    repo.join("Cargo.toml"),
    "[package]\nname = \"sample\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
  )
  .unwrap();
  std::fs::write(
    repo.join("src/lib.rs"),
    "/// ```\n/// assert!(true);\n/// ```\npub fn documented() {}\n",
  )
  .unwrap();
  std::fs::write(repo.join("tests/cases.rs"), format!("{cases}#[test]\nfn broken() {{ panic!() }}\n"))
    .unwrap();

  let runs: Vec<Ran> = ["1/3", "2/3", "3/3"]
    .iter()
    .map(|share| shared(&repo, dir.path(), share, &["cargo", "test", "--offline", "--no-fail-fast"]))
    .collect();
  let said: String = runs.iter().map(|run| format!("{}\n{}", run.out, run.err)).collect();

  for name in names.iter().map(String::as_str).chain(["broken"]) {
    let ran = said.lines().filter(|line| line.starts_with(&format!("test {name} "))).count();

    assert_eq!(ran, 1, "{name}\n{said}");
  }

  assert_eq!(said.matches("test src/lib.rs - documented").count(), 1, "{said}");
  assert_eq!(runs.iter().filter(|run| run.code != 0).count(), 1, "{said}");
}

#[test]
fn the_shares_of_a_suite_run_each_test_file_once() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");
  let files: Vec<String> = (0..6).map(|at| format!("case_{at}.test.ts")).collect();

  checkout(&repo, "testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n");

  for file in &files {
    let test = "import { test } from \"bun:test\";\ntest(\"passes\", () => {});\n";

    std::fs::write(repo.join(file), test).unwrap();
  }

  let runs: Vec<Ran> = ["1/2", "2/2"]
    .iter()
    .map(|share| shared(&repo, dir.path(), share, &["suite"]))
    .collect();
  let said: String = runs.iter().map(|run| format!("{}\n{}", run.out, run.err)).collect();

  assert!(runs.iter().all(|run| run.code == 0), "{said}");

  for file in &files {
    let holding = runs
      .iter()
      .filter(|run| format!("{}{}", run.out, run.err).contains(file.as_str()))
      .count();

    assert_eq!(holding, 1, "{file}\n{said}");
  }
}
