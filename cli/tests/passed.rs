//! What a run of the suite writes of what it ran on, and the `passed` verb reading it back (docs/boundary.md,
//! 「The record」 and 「`passed`」): a whole run from a clean checkout is the passed run a deployment's gate
//! takes, and a run from a checkout with uncommitted changes to tracked files, or of part of the suite, is
//! none; and the `toolchain` verb, which tells the gate the toolchains it judged with (「`toolchain`」).

use std::path::Path;

use bmo_testbed_client::{TestRun, TestRunKind};

use crate::stand::{Ran, checkout, git, ran, testbed};

fn suite(repo: &Path, data: &Path, args: &[&str]) -> Ran {
  ran(&mut testbed(repo, data, &[&["suite"][..], args].concat()))
}

fn passed(repo: &Path, data: &Path) -> Ran {
  ran(&mut testbed(repo, data, &["passed", "--json"]))
}

// "a whole run of the suite from a clean checkout is written with its commit, whole and clean, and `passed`
// answers it"
#[test]
fn a_whole_suite_from_a_clean_checkout_is_the_passed_run() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");
  let data = dir.path().join("data");

  checkout(&repo, "testbed = 0\nname = \"sample\"\n");
  std::fs::create_dir_all(&data).unwrap();

  let none = passed(&repo, &data);

  assert_eq!(none.code, 1, "{}\n{}", none.out, none.err);
  assert!(none.out.contains("no run of the whole suite"), "{}", none.out);

  let run = suite(&repo, &data, &[]);

  assert_eq!(run.code, 0, "{}", run.err);

  let found = passed(&repo, &data);

  assert_eq!(found.code, 0, "{}\n{}", found.out, found.err);

  let answered: TestRun = serde_json::from_str(found.out.trim()).expect("one test run");

  assert_eq!(answered.commit.as_deref(), Some(git(&repo, &["rev-parse", "HEAD"]).as_str()));
  assert_eq!((answered.whole, answered.clean), (Some(true), Some(true)));

  let named = ran(&mut testbed(&repo, &data, &["passed"]));

  assert_eq!(named.code, 0, "{}", named.err);
  assert!(
    named.out.contains(&format!("passed: test run {} passed the whole suite", answered.id)),
    "{}",
    named.out
  );
}

// "with `--check` the newest change check of the repository begun on the commit from a clean tree that
// recorded the checkouts its set saw, where that run passed"
#[test]
fn a_passed_change_check_is_answered_with_the_checkouts_its_set_saw() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("work/alpha");
  let beta = dir.join("base/beta");
  let data = dir.join("data");

  crate::stand::checkout(&alpha, "testbed = 0\nname = \"alpha\"\n");
  crate::stand::checkout(&beta, "testbed = 0\nname = \"beta\"\n");
  std::fs::write(alpha.join("page.md"), "a page\n").unwrap();
  std::fs::write(beta.join("page.md"), "a page\n").unwrap();

  let nothing = ran(&mut testbed(&alpha, &data, &["passed", "--check", "--json"]));

  assert_eq!(nothing.code, 1, "{}\n{}", nothing.out, nothing.err);
  assert!(nothing.out.contains("no change check on"), "{}", nothing.out);

  let checked = ran(
    testbed(&alpha, &data, &["check", "--checkout", ".", "--checkout", "../../base/beta"])
      .env("BMO_TESTBED_PLACED", "1"),
  );

  assert_eq!(checked.code, 0, "{}\n{}", checked.out, checked.err);

  let found = ran(&mut testbed(&alpha, &data, &["passed", "--check", "--json"]));

  assert_eq!(found.code, 0, "{}\n{}", found.out, found.err);

  let answered: TestRun = serde_json::from_str(found.out.trim()).expect("one test run");
  let seen: Vec<(String, String, String)> = answered
    .set
    .expect("the checkouts the set saw")
    .into_iter()
    .map(|one| (one.repository, one.head, one.since))
    .collect();

  assert_eq!(answered.kind, TestRunKind::Check);
  assert_eq!(answered.clean, Some(true));
  assert_eq!(
    seen,
    vec![
      (
        "alpha".to_owned(),
        crate::stand::git(&alpha, &["rev-parse", "HEAD"]),
        crate::stand::git(&alpha, &["rev-parse", "HEAD"])
      ),
      (
        "beta".to_owned(),
        crate::stand::git(&beta, &["rev-parse", "HEAD"]),
        crate::stand::git(&beta, &["rev-parse", "HEAD"])
      ),
    ]
  );

  let said = ran(&mut testbed(&alpha, &data, &["passed", "--check"]));

  assert_eq!(said.code, 0, "{}\n{}", said.out, said.err);
  assert!(said.out.contains("passed the change check over 2 checkout(s)"), "{}", said.out);

  // A change check is no whole suite: the plain form still asks for one, and none was run.
  let suite = ran(&mut testbed(&alpha, &data, &["passed", "--json"]));

  assert_eq!(suite.code, 1, "{}\n{}", suite.out, suite.err);
  assert!(suite.out.contains("no run of the whole suite"), "{}", suite.out);
}

// "a run from a checkout with an uncommitted change to a tracked file, or a run of part of the suite, is no
// passed run"
#[test]
fn a_dirty_or_partial_run_is_no_passed_run() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");
  let data = dir.path().join("data");

  checkout(&repo, "testbed = 0\nname = \"sample\"\n");
  std::fs::create_dir_all(&data).unwrap();

  let partial = suite(&repo, &data, &["--since", "HEAD"]);

  assert_eq!(partial.code, 0, "{}", partial.err);
  assert_eq!(passed(&repo, &data).code, 1);

  std::fs::write(repo.join("testbed.toml"), "testbed = 0\nname = \"sample\"\n\n").unwrap();

  let dirty = suite(&repo, &data, &[]);

  assert_eq!(dirty.code, 0, "{}", dirty.err);
  assert_eq!(passed(&repo, &data).code, 1);

  let refused = ran(&mut testbed(&repo, &data, &["passed", "--commit", "no-such-commit"]));

  assert_eq!(refused.code, 2, "{}", refused.err);
}

// "`toolchain` ... for each such language in the order of their names, a line with its name and a colon, then what
// the command printed ... `--json` prints one object instead"
#[test]
fn toolchain_answers_each_language_naming_a_toolchain_command_in_the_order_of_their_names() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");
  let data = dir.path().join("data");

  checkout(&repo, "testbed = 0\n");
  std::fs::create_dir_all(&data).unwrap();

  let thin = ran(&mut testbed(&repo, &data, &["toolchain"]));

  assert_eq!(thin.code, 0, "{}", thin.err);
  assert!(thin.out.starts_with("bun: "), "{}", thin.out);

  let cargo = thin.out.find("\ncargo: ").expect("a cargo line");
  let node = thin.out.find("\nnode: ").expect("a node line");

  assert!(cargo < node, "{}", thin.out);

  let structured = ran(&mut testbed(&repo, &data, &["toolchain", "--json"]));
  let answered: serde_json::Map<String, serde_json::Value> =
    serde_json::from_str(structured.out.trim()).expect("one object");

  assert_eq!(answered.keys().map(String::as_str).collect::<Vec<_>>(), ["bun", "cargo", "node"]);
}
