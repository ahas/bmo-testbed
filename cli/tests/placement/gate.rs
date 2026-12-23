//! The deployment's gate and build on the placed machine: the deployed commit judged, a failed suite's log brought
//! here, and `broken` answered for a machine out of reach or a connection that breaks, whether or not the work
//! began there. A dirty working checkout is left out of the judgement, and the work comes here where the order
//! names this machine and the placed one is away.

use super::*;

// A deployment's gate on the placed machine whose `ssh` drops the first `drops` runs there, its testbed this
// binary, over a checkout whose static check is one step that passes; its order names the placed machine alone,
// so broken work is tried there again rather than coming here.
fn dropping_gate(dir: &Path, drops: usize) -> PlacedGate<'static> {
  let mut machine = released(dir, None, None);
  let ssh = dir.join("ssh");

  install(&dropping_ssh(dir, drops), &ssh);
  machine.settings.order = Some(vec!["machine-2".to_owned()]);
  machine.settings.ssh = vec![ssh.to_string_lossy().into_owned()];
  machine.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();
  checkout(
    &dir.join("repo"),
    "testbed = 0\n\n[[check.step]]\nid = \"passes\"\ncommand = \"true\"\n",
  );

  bringing(machine, false)
}

// The gate asked of the scene's checkout at its `HEAD`, its suite left out.
fn passed_at(gate: &PlacedGate<'_>, dir: &Path) -> bmo_testbed_deploy::deployment::GateOutcome {
  let repo = dir.join("repo");
  let commit = git(&repo, &["rev-parse", "HEAD"]);

  gate.pass(&GateAsk {
    root: &repo,
    tree: &repo,
    commit: &commit,
    since: None,
    suite: false,
    heads: &[],
    declaration: &Declaration::default(),
    earlier: &none_earlier,
  })
}

// "for a deployment it copies none and takes every untracked file away, the ones its git ignores among them ...
// the declaration at the deployed commit": a checkout whose working tree has its tracked file edited, a file
// added, a build's output written and its declaration changed, beside a bench holding what an earlier run built
// there, has its commit judged exactly as the clean checkout of the same commit was.
#[test]
fn a_dirty_working_checkout_leaves_the_gate_judging_the_deployed_commit_alone() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let gate = dropping_gate(&dir, 0);
  let repo = dir.join("repo");
  let bench = dir.join("deploy-bench/repo/repo");
  let judged = |outcome: &bmo_testbed_deploy::deployment::GateOutcome| {
    let codes = outcome.steps.iter().map(|step| (step.name.clone(), step.code)).collect::<Vec<_>>();

    (outcome.passed, outcome.reason.clone(), codes)
  };

  std::fs::write(repo.join(".gitignore"), "built/\n").unwrap();
  std::fs::write(repo.join("marker.txt"), "committed\n").unwrap();
  std::fs::write(
    repo.join("testbed.toml"),
    "testbed = 0\n\n[[check.step]]\nid = \"commit-alone\"\ncommand = \"grep -qx committed marker.txt && test ! -e \
     untracked.txt && test ! -e built/stale\"\n",
  )
  .unwrap();
  git(&repo, &["add", "."]);
  git(&repo, &["commit", "-q", "-m", "judged by its commit"]);

  let clean = passed_at(&gate, &dir);

  assert!(clean.passed, "{clean:?}");

  std::fs::write(repo.join("marker.txt"), "edited\n").unwrap();
  std::fs::write(repo.join("untracked.txt"), "left by a job\n").unwrap();
  std::fs::create_dir_all(repo.join("built")).unwrap();
  std::fs::write(repo.join("built/stale"), "a build's output").unwrap();
  std::fs::write(
    repo.join("testbed.toml"),
    "testbed = 0\n\n[test]\nsibling_trees = [\"../absent\"]\n\n[[check.step]]\nid = \"fails\"\ncommand = \"false\"\n",
  )
  .unwrap();
  std::fs::create_dir_all(bench.join("built")).unwrap();
  std::fs::write(bench.join("built/stale"), "an earlier run's build").unwrap();

  let dirty = passed_at(&gate, &dir);

  assert_eq!(judged(&dirty), judged(&clean));
  assert!(!bench.join("built").exists(), "the earlier build's output stayed on the bench");
}

// "Asked `--json`, the suite there ends on the line naming its log, which a failure brings here ... the reason
// names the tests the log gives as failed and the log brought"
#[test]
fn a_placed_gate_s_failed_suite_brings_its_log_here_and_names_the_failed_test() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut gate = dropping_gate(&dir, 0);
  let repo = dir.join("repo");
  let far_log = dir.join("far-home/far-suite.log");
  let wrapper = dir.join("far-testbed");

  // The testbed there answers its own verbs, but for a suite, which fails on one test and names its log.
  install(
    &format!(
      r#"#!/bin/sh
if [ "$1" = suite ]; then
  printf 'fail 0.1s tests/unit.rs\ntest unit::a_case ... FAILED\n' > {log}
  printf '{{"exitCode":1,"logPath":"%s","waitedMs":0,"spentMs":0,"testRunId":null}}\n' {log}
  exit 1
fi
exec {real} "$@"
"#,
      log = far_log.display(),
      real = env!("CARGO_BIN_EXE_bmo-testbed"),
    ),
    &wrapper,
  );
  gate.machine.settings.testbed = wrapper.to_string_lossy().into_owned();

  let commit = git(&repo, &["rev-parse", "HEAD"]);
  let outcome = gate.pass(&GateAsk {
    root: &repo,
    tree: &repo,
    commit: &commit,
    since: None,
    suite: true,
    heads: &[],
    declaration: &Declaration::default(),
    earlier: &none_earlier,
  });
  let brought = dir.join("data/testbed/placed/machine-2/far-suite.log");
  let said = &DEPLOY.run;
  let failed = fill_marks(
    &said.gate_failed_tests,
    &[
      ("reason", &fill_marks(&said.gate_suite, &[("code", "1")])),
      ("tests", "unit::a_case (tests/unit.rs)"),
    ],
  );

  assert!(!outcome.passed, "{outcome:?}");
  assert_eq!(
    outcome.reason,
    fill_marks(&said.gate_log, &[("reason", &failed), ("log", &brought.to_string_lossy())])
  );
  assert_eq!(std::fs::read_to_string(&brought).unwrap(), std::fs::read_to_string(&far_log).unwrap());
}

// "The connection counts as broken where `ssh` ends with its own code, 255 ... and runs that work again from its
// bench"
#[test]
fn a_static_check_the_connection_breaks_under_answers_broken_and_passes_when_asked_again() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  // The first two lines there break: the toolchains' read, which leaves the gate on no footing, and the static
  // check.
  let gate = dropping_gate(&dir, 2);
  let broke = fill_marks(&LANES.placed.broke, &[("machine", "machine-2")]);

  let first = passed_at(&gate, &dir);

  assert!(!first.passed && first.broken, "{first:?}");
  assert_eq!(first.reason, broke);
  assert_eq!(first.steps[0].code, i64::from(NOT_RUN_EXIT_CODE));

  let again = passed_at(&gate, &dir);

  assert!(again.passed && !again.broken, "{again:?}");
  assert_eq!(again.steps[0].code, 0);
}

// "Where the placement order names this machine, the work comes here instead of waiting ... the whole gate as
// this machine's own, or the build in this machine's build directory"
#[test]
fn a_deployment_s_work_comes_here_where_the_order_names_this_machine_and_its_placed_machine_is_away() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let refusing = dir.join("refusing-ssh");
  let repo = dir.join("repo");
  let mut gate = dropping_gate(&dir, 0);

  install("#!/bin/sh\necho 'no agent named stand is attached' >&2\nexit 255\n", &refusing);
  gate.machine.settings.order = Some(vec!["machine-2".to_owned(), LANES.placed.here.clone()]);
  gate.machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let judged = passed_at(&gate, &dir);

  assert!(judged.passed && !judged.broken, "the gate is this machine's own: {judged:?}");

  let built = gate.build(&BuildAsk {
    root: &repo,
    commit: &git(&repo, &["rev-parse", "HEAD"]),
    tree: &repo,
    profile: "release",
    binaries: &[],
    built: &dir.join("built"),
    version: "1.0.0-0.nightly.20261125",
  });

  assert_eq!(built, None, "the build runs here");
}

// "Where the order does not name this machine, a try waits for the placed machine. A try that finds the machine
// not answering is one more broken try, whether or not the deployment has begun there; nothing moves to the
// machine the deployment runs on"
#[test]
fn a_machine_out_of_reach_answers_broken_whether_or_not_begun_there_and_nothing_runs_here() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let refusing = dir.join("refusing-ssh");
  let broke = fill_marks(&LANES.placed.broke, &[("machine", "machine-2")]);
  let build = |gate: &PlacedGate<'_>, at: &Path| {
    let repo = at.join("repo");

    gate.build(&BuildAsk {
      root: &repo,
      commit: &git(&repo, &["rev-parse", "HEAD"]),
      tree: &repo,
      profile: "release",
      binaries: &[],
      built: &at.join("built"),
      version: "1.0.0-0.nightly.20261125",
    })
  };
  let (fresh_at, begun_at) = (dir.join("fresh"), dir.join("begun"));

  install("#!/bin/sh\necho 'no agent named stand is attached' >&2\nexit 255\n", &refusing);
  std::fs::create_dir_all(&fresh_at).unwrap();
  std::fs::create_dir_all(&begun_at).unwrap();

  let mut fresh = dropping_gate(&fresh_at, 0);

  fresh.machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let unreached_fresh = passed_at(&fresh, &fresh_at);

  assert!(!unreached_fresh.passed && unreached_fresh.broken, "{unreached_fresh:?}");
  assert_eq!(unreached_fresh.reason, broke);
  assert_eq!(build(&fresh, &fresh_at), Some(Err(GateFault::Broken(broke.clone()))));

  let mut begun = dropping_gate(&begun_at, 0);

  assert!(passed_at(&begun, &begun_at).passed);

  begun.machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let unreached = passed_at(&begun, &begun_at);

  assert!(!unreached.passed && unreached.broken, "{unreached:?}");
  assert_eq!(unreached.reason, broke);
  assert_eq!(build(&begun, &begun_at), Some(Err(GateFault::Broken(broke))));
}

// A deployment's suite that failed on a missing command says so ahead of the test that failed with it.
#[test]
fn a_placed_gate_s_failed_suite_names_the_missing_command_ahead_of_the_failed_test() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut gate = dropping_gate(&dir, 0);
  let repo = dir.join("repo");
  let far_log = dir.join("far-home/far-suite.log");
  let wrapper = dir.join("far-testbed");
  let line = missing_line(Some(127), "sh: 1: mailer: not found", "machine-2").unwrap();

  install(
    &format!(
      r#"#!/bin/sh
if [ "$1" = suite ]; then
  printf 'fail 0.1s tests/unit.rs\ntest unit::a_case ... FAILED\n%s\n' '{line}' > {log}
  printf '{{"exitCode":1,"logPath":"%s","waitedMs":0,"spentMs":0,"testRunId":null}}\n' {log}
  exit 1
fi
exec {real} "$@"
"#,
      log = far_log.display(),
      real = env!("CARGO_BIN_EXE_bmo-testbed"),
    ),
    &wrapper,
  );
  gate.machine.settings.testbed = wrapper.to_string_lossy().into_owned();

  let commit = git(&repo, &["rev-parse", "HEAD"]);
  let outcome = gate.pass(&GateAsk {
    root: &repo,
    tree: &repo,
    commit: &commit,
    since: None,
    suite: true,
    heads: &[],
    declaration: &Declaration::default(),
    earlier: &none_earlier,
  });
  let said = &DEPLOY.run;
  let tests = [line.as_str(), "unit::a_case (tests/unit.rs)"].join(&said.gate_tests_joiner);
  let failed = fill_marks(
    &said.gate_failed_tests,
    &[("reason", &fill_marks(&said.gate_suite, &[("code", "1")])), ("tests", &tests)],
  );

  assert!(!outcome.passed, "{outcome:?}");
  assert!(outcome.reason.starts_with(&failed), "{}", outcome.reason);
}
