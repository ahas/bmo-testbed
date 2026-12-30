//! The `dependents` verb (docs/suite.md, 「The dependents of a major change」): the checkouts whose own
//! declarations name this repository as an upstream, and with `--run` each one's suite run through the suite
//! runner.

use std::path::Path;

use crate::placement::leaving_here_out;
use crate::stand::{checkout, git, ran, testbed};

fn declaration(name: &str, upstream: &str) -> String {
  format!("testbed = 0\nname = \"{name}\"\nupstreams = [\"{upstream}\"]\n")
}

// A registry naming the consumer beside the upstream.
fn registry(dir: &Path, consumer: &Path) -> std::path::PathBuf {
  let at = dir.join("checkouts.toml");

  std::fs::write(&at, format!("checkouts = [\"{}\"]\n", consumer.display())).unwrap();
  at
}

// "the checkouts whose declaration names this repository among their upstreams"
#[test]
fn the_verb_lists_the_checkouts_that_name_the_repository() {
  let dir = tempfile::tempdir().unwrap();
  let upstream = dir.path().join("upstream");
  let consumer = dir.path().join("consumer");
  let other = dir.path().join("other");
  let data = dir.path().join("data");

  checkout(&upstream, "testbed = 0\nname = \"shared\"\n");
  checkout(&consumer, &declaration("consumer", "shared"));
  checkout(&other, "testbed = 0\nname = \"other\"\nupstreams = [\"elsewhere\"]\n");

  let at = dir.path().join("checkouts.toml");

  std::fs::write(&at, format!("checkouts = [\"{}\", \"{}\"]\n", consumer.display(), other.display()))
    .unwrap();

  let mut command = testbed(&upstream, &data, &["dependents"]);

  command.env("BMO_TESTBED_CHECKOUTS", &at);
  let done = ran(&mut command);

  assert_eq!(done.code, 0, "{}", done.err);
  assert!(done.out.contains("consumer"), "{}", done.out);
  assert!(!done.out.contains("other"), "{}", done.out);
}

// "with --run, each consumer's suite runs through the suite runner"
#[test]
fn the_verb_runs_each_consumers_suite_with_the_run_flag() {
  let dir = tempfile::tempdir().unwrap();
  let upstream = dir.path().join("upstream");
  let consumer = dir.path().join("consumer");
  let data = dir.path().join("data");

  checkout(&upstream, "testbed = 0\nname = \"shared\"\n");
  checkout(&consumer, &declaration("consumer", "shared"));

  let at = registry(dir.path(), &consumer);
  let mut command = testbed(&upstream, &data, &["dependents", "--run"]);

  command.env("BMO_TESTBED_CHECKOUTS", &at);
  let done = ran(&mut command);

  assert_eq!(done.code, 0, "stdout: {}\nstderr: {}", done.out, done.err);
  assert!(done.out.contains("passed"), "{}", done.out);
  assert!(done.err.contains("suite:"), "{}", done.err);
}

// An order without this machine sends each consumer's suite off it, in a deployment's unit too, and a suite that
// failed is told apart from one that did not run.
#[test]
fn an_order_without_this_machine_sends_each_consumers_suite() {
  let dir = tempfile::tempdir().unwrap();
  let upstream = dir.path().join("upstream");
  let data = dir.path().join("data");
  let bun = "\n[test]\nlanguages = [\"bun\"]\n";
  let lacking = "\n[test]\nlanguages = [\"bun\"]\nprograms = [\"sample-program\"]\n";

  leaving_here_out(&data);
  checkout(&upstream, "testbed = 0\nname = \"shared\"\n");

  for (name, table, body, code, says) in [
    ("passing", bun, "1", 0, "passed  passing"),
    ("failing", bun, "2", 1, "failed  failing"),
    ("unstarted", lacking, "1", 75, "not run  unstarted"),
  ] {
    let consumer = dir.path().join(name);
    let test = format!(
      "import {{ expect, test }} from \"bun:test\";\ntest(\"one\", () => expect(1).toBe({body}));\n"
    );

    checkout(&consumer, &format!("{}{table}", declaration(name, "shared")));
    std::fs::write(consumer.join("one.test.ts"), test).unwrap();
    git(&consumer, &["add", "."]);
    git(&consumer, &["commit", "-q", "-m", "a test"]);

    let at = registry(dir.path(), &consumer);
    let mut command = testbed(&upstream, &data, &["dependents", "--run"]);

    command.env("BMO_TESTBED_CHECKOUTS", &at).env("BMO_DEPLOY_UNIT", "bmo-deploy-1-1");
    let done = ran(&mut command);

    assert_eq!(done.code, code, "{name}\n{}\n{}", done.out, done.err);
    assert!(done.out.contains(says), "{name}\n{}", done.out);
  }

  let sent = std::fs::read_to_string(data.join("lines")).unwrap();

  assert!(sent.contains(" suite"), "{sent}");

  // A caller keeping the run here keeps each consumer's suite here too.
  std::fs::remove_file(data.join("lines")).unwrap();

  let at = registry(dir.path(), &dir.path().join("passing"));
  let mut command = testbed(&upstream, &data, &["dependents", "--run"]);

  command.env("BMO_TESTBED_CHECKOUTS", &at).env("BMO_TESTBED_PLACED", "1");
  let done = ran(&mut command);
  let sent = std::fs::read_to_string(data.join("lines")).unwrap_or_default();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!sent.contains(" suite"), "{sent}");
}
