//! The deployment's gate and build on the placed machine: the deployed commit judged, a failed suite's log brought
//! here, and `broken` answered for a machine out of reach or a connection that breaks, whether or not the work
//! began there. A dirty working checkout is left out of the judgement, and the work comes here where the order
//! names this machine and the placed one is away. Of two machines and more, the one that is away or breaks passes
//! the work to the next, and one that is busy is gone to after the others.

use super::*;
use bmo_testbed_deploy::deployment::BuiltThere;

// A deployment's gate on the placed machine whose `ssh` drops the first `drops` runs there, its testbed this
// binary, over a checkout whose static check is one step that passes; its order names the placed machine alone,
// so broken work is tried there again rather than coming here.
fn dropping_gate(dir: &Path, drops: usize) -> PlacedGates<'static> {
  let mut machine = released(dir, None, None);
  let ssh = dir.join("ssh");

  install(&dropping_ssh(dir, drops), &ssh);
  machine.settings.ssh = vec![ssh.to_string_lossy().into_owned()];
  machine.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();
  checkout(
    &dir.join("repo"),
    "testbed = 0\n\n[[check.step]]\nid = \"passes\"\ncommand = \"true\"\n",
  );

  let mut gate = bringing(machine, false);

  gate.here_in_order = false;
  gate
}

// The gate asked of the scene's checkout at its `HEAD`, its suite left out.
fn passed_at(gate: &PlacedGates<'_>, dir: &Path) -> bmo_testbed_deploy::deployment::GateOutcome {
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

  // Each step there is named with its time, and so is what passed around the check's own run.
  let parts: Vec<&str> = clean.parts.iter().map(|part| part.name.as_str()).collect();

  let setup = fill_marks(&DEPLOY.run.far_setup_part, &[("machine", "machine-2")]);

  assert_eq!(parts, [setup.as_str(), "commit-alone"]);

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
  printf '{{"exitCode":1,"logPath":"%s","waitedMs":0,"spentMs":0,"testRunId":null,"parts":[{{"name":"crate/","millis":400000,"longTests":[{{"name":"unit::a_case","seconds":240,"runningSince":null}}]}}]}}\n' {log}
  exit 1
fi
exec {real} "$@"
"#,
      log = far_log.display(),
      real = env!("CARGO_BIN_EXE_bmo-testbed"),
    ),
    &wrapper,
  );
  gate.machines[0].machine.settings.testbed = wrapper.to_string_lossy().into_owned();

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
  // The long tests the run there named come back with its parts.
  assert!(
    outcome.parts.iter().any(|part| {
      part.long_tests.iter().any(|test| test.name == "unit::a_case" && test.seconds == 240)
    }),
    "{:?}",
    outcome.parts
  );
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
  let setup = fill_marks(&DEPLOY.run.far_setup_part, &[("machine", "machine-2")]);

  assert_eq!(
    first.parts.iter().map(|part| part.name.as_str()).collect::<Vec<_>>(),
    [setup.as_str(), "check"]
  );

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
  gate.here_in_order = true;
  gate.machines[0].machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let judged = passed_at(&gate, &dir);

  assert!(judged.passed && !judged.broken, "the gate is this machine's own: {judged:?}");

  let built = gate.build(&BuildAsk {
    root: &repo,
    commit: &git(&repo, &["rev-parse", "HEAD"]),
    tree: &repo,
    profile: "release",
    binaries: &[],
    built: &dir.join("built"),
    skipped: &[],
    first: None,
    version: "1.0.0-0.nightly.20261125",
    warn: &|_| {},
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
  let build = |gate: &PlacedGates<'_>, at: &Path| {
    let repo = at.join("repo");

    gate.build(&BuildAsk {
      root: &repo,
      commit: &git(&repo, &["rev-parse", "HEAD"]),
      tree: &repo,
      profile: "release",
      binaries: &[],
      built: &at.join("built"),
      skipped: &[],
      first: None,
      version: "1.0.0-0.nightly.20261125",
      warn: &|_| {},
    })
  };
  let (fresh_at, begun_at) = (dir.join("fresh"), dir.join("begun"));

  install("#!/bin/sh\necho 'no agent named stand is attached' >&2\nexit 255\n", &refusing);
  std::fs::create_dir_all(&fresh_at).unwrap();
  std::fs::create_dir_all(&begun_at).unwrap();

  let mut fresh = dropping_gate(&fresh_at, 0);

  fresh.machines[0].machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let unreached_fresh = passed_at(&fresh, &fresh_at);

  assert!(!unreached_fresh.passed && unreached_fresh.broken, "{unreached_fresh:?}");
  assert_eq!(unreached_fresh.reason, broke);
  assert_eq!(build(&fresh, &fresh_at), Some(Err(GateFault::Broken(broke.clone()))));

  let mut begun = dropping_gate(&begun_at, 0);

  assert!(passed_at(&begun, &begun_at).passed);

  begun.machines[0].machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let unreached = passed_at(&begun, &begun_at);

  assert!(!unreached.passed && unreached.broken, "{unreached:?}");
  assert_eq!(unreached.reason, broke);
  assert_eq!(build(&begun, &begun_at), Some(Err(GateFault::Broken(broke))));
}

// A release build on the placed machine that names a slow library and passes hands the deployment that line.
#[test]
fn a_placed_build_s_slow_library_line_is_warned_of_once() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut gate = dropping_gate(&dir, 0);
  let repo = dir.join("repo");
  let wrapper = dir.join("far-testbed");
  let line =
    fill_marks(&SUITE.slow_library.line, &[("library", "wide"), ("minutes", "9.0"), ("limit", "4.0")]);

  install(
    &format!(
      "#!/bin/sh\nif [ \"$1\" = cargo ]; then echo '{line}' >&2; exit 0; fi\nexec {real} \"$@\"\n",
      real = env!("CARGO_BIN_EXE_bmo-testbed"),
    ),
    &wrapper,
  );
  gate.machines[0].machine.settings.testbed = wrapper.to_string_lossy().into_owned();

  let warned = std::cell::RefCell::new(Vec::new());
  let built = gate.build(&BuildAsk {
    root: &repo,
    commit: &git(&repo, &["rev-parse", "HEAD"]),
    tree: &repo,
    profile: "release",
    binaries: &[],
    built: &dir.join("built"),
    skipped: &[],
    first: None,
    version: "1.0.0-0.nightly.20261125",
    warn: &|line| warned.borrow_mut().push(line),
  });

  assert!(matches!(built, Some(Ok(_))), "{built:?}");
  assert_eq!(*warned.borrow(), [line]);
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
  gate.machines[0].machine.settings.testbed = wrapper.to_string_lossy().into_owned();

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

// A machine labelled `label` in a directory of its own under `dir`, its testbed this binary and its `ssh`
// dropping the first `drops` runs there, asking no free disk.
fn far_machine(dir: &Path, label: &str, drops: usize) -> MachinePlacement {
  let own = dir.join(label);

  std::fs::create_dir_all(&own).unwrap();

  let mut machine = released(&own, None, None);
  let ssh = own.join("ssh");

  install(&dropping_ssh(&own, drops), &ssh);
  machine.settings.machine = Some(label.to_owned());
  machine.settings.ssh = vec![ssh.to_string_lossy().into_owned()];
  machine.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();
  machine.settings.disk_free_gigabytes = Some(0.0);
  machine
}

// The machine's `ssh` made one that reaches nothing and marks that it was asked.
fn away(machine: &mut MachinePlacement, dir: &Path) {
  let ssh = dir.join(format!("{}-away", machine.settings.label()));
  let asked = asked_mark(dir, machine.settings.label());

  install(
    &format!("#!/bin/sh\ntouch '{}'\necho 'no route' >&2\nexit 255\n", asked.display()),
    &ssh,
  );
  machine.settings.ssh = vec![ssh.to_string_lossy().into_owned()];
}

fn asked_mark(dir: &Path, label: &str) -> PathBuf {
  dir.join(format!("{label}-asked"))
}

// The gate on these machines over a checkout of one static check, its order naming them alone.
fn gate_over(dir: &Path, check: &str, machines: Vec<MachinePlacement>) -> PlacedGates<'static> {
  checkout(
    &dir.join("repo"),
    &format!("testbed = 0\n\n[[check.step]]\nid = \"step\"\ncommand = \"{check}\"\n"),
  );

  let mut gate = gates(machines, false);

  gate.here_in_order = false;
  gate
}

fn judged_on(outcome: &bmo_testbed_deploy::deployment::GateOutcome) -> Option<&str> {
  outcome.footing.as_ref().and_then(|footing| footing.machine.as_deref())
}

// The build of the scene's checkout, which holds no Cargo workspace, so a machine that is asked it fails it.
fn built_of(
  gate: &PlacedGates<'_>,
  dir: &Path,
  skipped: &[String],
) -> Option<Result<BuiltThere, GateFault>> {
  built_asking(gate, dir, skipped, None)
}

fn built_asking(
  gate: &PlacedGates<'_>,
  dir: &Path,
  skipped: &[String],
  first: Option<&str>,
) -> Option<Result<BuiltThere, GateFault>> {
  let repo = dir.join("repo");

  gate.build(&BuildAsk {
    root: &repo,
    commit: &git(&repo, &["rev-parse", "HEAD"]),
    tree: &repo,
    profile: "release",
    binaries: &[],
    built: &dir.join("built"),
    skipped,
    first,
    version: "1.0.0-0.nightly.20261125",
    warn: &|_| {},
  })
}

fn failed_on(built: &Option<Result<BuiltThere, GateFault>>, label: &str) -> bool {
  matches!(built, Some(Err(GateFault::Failed { said, .. })) if said.contains(label))
}

// "a machine that does not answer or whose connection breaks passes the work to the next, which starts it over ...
// the build starts on the machine that passed the gate", of two machines and of five
#[test]
fn a_gate_passes_from_the_machines_away_to_the_next_and_the_build_starts_where_it_passed() {
  for count in [2, 5] {
    let dir = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(dir.path()).unwrap();
    let labels: Vec<String> = (2..2 + count).map(|number| format!("machine-{number}")).collect();
    let last = labels.last().unwrap();
    let mut machines: Vec<MachinePlacement> =
      labels.iter().map(|label| far_machine(&dir, label, 0)).collect();

    for machine in &mut machines[..count - 1] {
      away(machine, &dir);
    }

    let gate = gate_over(&dir, "true", machines);
    let judged = passed_at(&gate, &dir);

    assert!(judged.passed && !judged.broken, "{judged:?}");
    assert_eq!(judged_on(&judged), Some(last.as_str()));

    std::fs::remove_file(asked_mark(&dir, "machine-2")).unwrap();

    let built = built_of(&gate, &dir, &[]);

    assert!(failed_on(&built, last), "{built:?}");
    assert!(!asked_mark(&dir, "machine-2").exists(), "the build went back to a machine passed over");
  }
}

// "the connection breaks under it": the check the first machine's connection drops under passes on the second.
#[test]
fn a_gate_the_connection_breaks_under_starts_over_on_the_next_machine() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let machines =
    vec![far_machine(&dir, "machine-2", usize::from(u8::MAX)), far_machine(&dir, "machine-3", 0)];
  let judged = passed_at(&gate_over(&dir, "true", machines), &dir);

  assert!(judged.passed && !judged.broken, "{judged:?}");
  assert_eq!(judged_on(&judged), Some("machine-3"));
  assert_eq!(judged.steps.len(), 1);
}

// "a check, suite or build that fails there is not passed on"
#[test]
fn a_check_that_fails_on_a_machine_is_asked_of_no_other() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut second = far_machine(&dir, "machine-3", 0);

  away(&mut second, &dir);

  let judged = passed_at(&gate_over(&dir, "false", vec![far_machine(&dir, "machine-2", 0), second]), &dir);

  assert!(!judged.passed && !judged.broken, "{judged:?}");
  assert!(!asked_mark(&dir, "machine-3").exists());
}

// "A busy machine, or one short of disk, is put behind the others and then taken as it stands"
#[test]
fn a_loaded_machine_is_gone_to_only_after_the_others() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let loaded = |label: &str| {
    let mut machine = far_machine(&dir, label, 0);
    let wrapper = dir.join(format!("{label}-testbed"));

    install(
      &format!(
        "#!/bin/sh\nif [ \"$1 $2\" = 'status --free' ]; then echo loaded; exit {LOADED_EXIT_CODE}; fi\nexec {} \
         \"$@\"\n",
        env!("CARGO_BIN_EXE_bmo-testbed")
      ),
      &wrapper,
    );
    machine.settings.testbed = wrapper.to_string_lossy().into_owned();
    machine
  };
  let one_loaded = vec![loaded("machine-2"), far_machine(&dir, "machine-3", 0)];

  assert_eq!(judged_on(&passed_at(&gate_over(&dir, "true", one_loaded), &dir)), Some("machine-3"));

  let gate = gates(vec![loaded("machine-4"), loaded("machine-5")], false);

  assert_eq!(judged_on(&passed_at(&gate, &dir)), Some("machine-4"));
}

// "Where every one broke ... answers broken"; "no build is asked of" a machine skipped
#[test]
fn every_machine_away_answers_broken_naming_each_and_a_skipped_one_is_asked_no_build() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let machines = vec![far_machine(&dir, "machine-2", 0), far_machine(&dir, "machine-3", 0)];
  let gate = gate_over(&dir, "true", machines);
  let built = built_of(&gate, &dir, &["machine-2".to_owned()]);

  assert!(failed_on(&built, "machine-3"), "{built:?}");

  // With the one left to ask away and another skipped for its C library, the build runs here.
  let mut left = far_machine(&dir, "machine-6", 0);

  away(&mut left, &dir);

  let mut skipping = gates(vec![far_machine(&dir, "machine-2", 0), left], false);

  skipping.here_in_order = false;

  assert_eq!(built_of(&skipping, &dir, &["machine-2".to_owned()]), None);

  let mut machines = vec![far_machine(&dir, "machine-4", 0), far_machine(&dir, "machine-5", 0)];

  for machine in &mut machines {
    away(machine, &dir);
  }

  let mut gate = gates(machines, false);

  gate.here_in_order = false;

  let judged = passed_at(&gate, &dir);
  let broke = fill_marks(&LANES.placed.broke, &[("machine", "machine-4, machine-5")]);

  assert!(!judged.passed && judged.broken, "{judged:?}");
  assert_eq!(judged.reason, broke);
}

// The machine asked first is asked ahead of the order, and the next one where it cannot be reached, though this
// machine builds none.
#[test]
fn a_build_asks_its_first_machine_ahead_and_the_others_where_that_one_is_away() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let machines = vec![far_machine(&dir, "machine-2", 0), far_machine(&dir, "machine-3", 0)];
  let built = built_asking(&gate_over(&dir, "true", machines), &dir, &[], Some("machine-3"));

  assert!(failed_on(&built, "machine-3"), "{built:?}");

  let mut first = far_machine(&dir, "machine-4", 0);

  away(&mut first, &dir);

  let mut gate = gates(vec![far_machine(&dir, "machine-5", 0), first], false);

  gate.here_in_order = false;

  let built = built_asking(&gate, &dir, &[], Some("machine-4"));

  assert!(failed_on(&built, "machine-5"), "{built:?}");
}

// "a machine that ... connection breaks under the work passes it to the next": a build no gate was passed
// before, dropped by the first machine's connection, runs on the second.
#[test]
fn a_build_the_connection_breaks_under_moves_to_the_next_machine() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let machines =
    vec![far_machine(&dir, "machine-2", usize::from(u8::MAX)), far_machine(&dir, "machine-3", 0)];
  let built = built_of(&gate_over(&dir, "true", machines), &dir, &[]);

  assert!(failed_on(&built, "machine-3"), "{built:?}");
}

// A machine labelled `label` whose `PATH` alone finds `sample-program` where it has it.
fn providing_machine(dir: &Path, label: &str, has: bool) -> MachinePlacement {
  let machine = far_machine(dir, label, 0);
  let own = dir.join(label);

  if has {
    std::fs::create_dir_all(own.join("bin")).unwrap();
    install("#!/bin/sh\n", &own.join("bin/sample-program"));

    let ssh = dropping_ssh(&own, 0).replace(
      "exec sh -c",
      &format!("export PATH='{}':\"$PATH\"; exec sh -c", own.join("bin").display()),
    );

    install(&ssh, &own.join("ssh"));
  }

  machine
}

// A machine lacking a program of the static check is passed over for one that has it; where all lack it the gate
// comes here, whatever the order, and this machine lacking it too says so rather than answering broken.
#[test]
fn a_gate_passes_over_machines_lacking_a_program_and_comes_here_where_all_do() {
  for has in [true, false] {
    let dir = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(dir.path()).unwrap();
    let repo = dir.join("repo");
    let machines =
      vec![providing_machine(&dir, "machine-2", false), providing_machine(&dir, "machine-3", has)];

    let declared = "testbed = 0\n\n[[check.step]]\nid = \"native\"\nprograms = [\"sample-program\"]\ncommand = \"true\"\n";

    checkout(&repo, declared);

    let judged_here = Repository {
      root: repo.clone(),
      declaration: Declaration::parse("testbed.toml", declared).unwrap(),
    };
    let hook = machine_hook(&dir, &data_env(&dir));
    let here = SuiteGate {
      repo: &judged_here,
      hook: &hook,
      stays: None,
    };
    let mut gate = gates(machines, false);

    gate.here = &here;
    gate.here_in_order = false;

    let commit = git(&repo, &["rev-parse", "HEAD"]);
    let judged = gate.pass(&GateAsk {
      root: &repo,
      tree: &repo,
      commit: &commit,
      since: None,
      suite: false,
      heads: &[],
      declaration: &judged_here.declaration,
      earlier: &none_earlier,
    });

    assert!(!judged.broken, "{judged:?}");

    if has {
      assert!(judged.passed, "{judged:?}");
      assert_eq!(judged_on(&judged), Some("machine-3"));
    } else {
      assert!(!judged.passed && judged.unprovided, "{judged:?}");

      let steps: Vec<_> = judged.steps.iter().map(|step| (step.name.as_str(), step.code)).collect();

      assert_eq!(steps, [(PROGRAMS_STEP, i64::from(NOT_RUN_EXIT_CODE))]);
      assert!(judged.reason.contains("sample-program"), "{}", judged.reason);
    }
  }
}

// The line a suite whose test server does not stand ends on.
fn unrun_verdict() -> String {
  format!("{} {} in 0s: not run: no server there", SUITE.lines.mark, SUITE.ending.failed)
}

// The machine's testbed answering its own verbs, but for a suite, which runs nothing and names its log.
fn unrun_suite(dir: &Path, machine: &mut MachinePlacement) {
  let wrapper = dir.join("unrun-testbed");
  let far_log = dir.join("unrun-suite.log");

  install(
    &format!(
      r#"#!/bin/sh
if [ "$1" = suite ]; then
  printf '%s\n' '{said}' > {log}
  printf '{{"exitCode":75,"logPath":"%s","waitedMs":0,"spentMs":0,"testRunId":null}}\n' {log}
  exit 75
fi
exec {real} "$@"
"#,
      said = unrun_verdict(),
      log = far_log.display(),
      real = env!("CARGO_BIN_EXE_bmo-testbed"),
    ),
    &wrapper,
  );
  machine.settings.testbed = wrapper.to_string_lossy().into_owned();
}

fn passed_with_suite(gate: &PlacedGates<'_>, dir: &Path) -> bmo_testbed_deploy::deployment::GateOutcome {
  let repo = dir.join("repo");

  gate.pass(&GateAsk {
    root: &repo,
    tree: &repo,
    commit: &git(&repo, &["rev-parse", "HEAD"]),
    since: None,
    suite: true,
    heads: &[],
    declaration: &Declaration::default(),
    earlier: &none_earlier,
  })
}

#[test]
fn a_placed_suite_that_ran_nothing_is_said_by_its_verdict_and_the_gate_comes_here_where_it_may() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut gate = dropping_gate(&dir, 0);

  unrun_suite(&dir, &mut gate.machines[0].machine);

  let outcome = passed_with_suite(&gate, &dir);
  let brought = dir.join("data/testbed/placed/machine-2/unrun-suite.log");
  let said = &DEPLOY.run;
  let unrun = fill_marks(
    &said.gate_unrun,
    &[("reason", &fill_marks(&said.gate_suite, &[("code", "75")])), ("said", &unrun_verdict())],
  );

  assert!(!outcome.passed && !outcome.broken, "{outcome:?}");
  assert_eq!(
    outcome.reason,
    fill_marks(&said.gate_log, &[("reason", &unrun), ("log", &brought.to_string_lossy())])
  );

  gate.here_in_order = true;

  let here = passed_with_suite(&gate, &dir);

  assert!(here.passed && here.steps.is_empty(), "the gate is this machine's own: {here:?}");
}

#[test]
fn a_suite_that_ran_nothing_passes_the_gate_to_the_next_machine() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut first = far_machine(&dir, "machine-2", 0);

  unrun_suite(&dir, &mut first);

  let gate = gate_over(&dir, "true", vec![first, far_machine(&dir, "machine-3", 0)]);
  let judged = passed_with_suite(&gate, &dir);

  assert!(judged.passed && !judged.broken, "{judged:?}");
  assert_eq!(judged_on(&judged), Some("machine-3"));
}

#[test]
fn a_suite_that_ran_nothing_ends_the_gate_on_its_reason_though_another_machine_is_away() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut first = far_machine(&dir, "machine-2", 0);
  let mut second = far_machine(&dir, "machine-3", 0);

  away(&mut first, &dir);
  unrun_suite(&dir, &mut second);

  let judged = passed_with_suite(&gate_over(&dir, "true", vec![first, second]), &dir);

  assert!(!judged.passed && !judged.broken, "{judged:?}");
  assert!(judged.reason.contains(&unrun_verdict()), "{judged:?}");
}

// A gate of this machine's that passes and counts what it was asked.
#[derive(Default)]
struct AskedHere(std::cell::Cell<usize>);

impl Gate for AskedHere {
  fn pass(&self, _: &GateAsk<'_>) -> bmo_testbed_deploy::deployment::GateOutcome {
    self.0.set(self.0.get() + 1);
    bmo_testbed_deploy::deployment::GateOutcome {
      passed: true,
      ..Default::default()
    }
  }
}

// An order without this machine whose machines cannot judge: where it waits, the gate is answered broken with why
// and nothing is asked here; where the last resort is this machine, it is asked here unless a connection broke.
#[test]
fn a_gate_no_machine_judges_comes_here_only_where_the_last_resort_is_this_machine() {
  for (wait, lacks, comes) in [(true, true, 0), (true, false, 0), (false, true, 1), (false, false, 0)] {
    let held = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(held.path()).unwrap();
    let mut machine = providing_machine(&dir, "machine-2", false);

    if !lacks {
      away(&mut machine, &dir);
    }

    checkout(
      &dir.join("repo"),
      "testbed = 0\n\n[[check.step]]\nid = \"native\"\nprograms = [\"sample-program\"]\ncommand = \"true\"\n",
    );

    let here = AskedHere::default();
    let mut gate = gates(vec![machine], false);

    gate.here = &here;
    gate.here_in_order = false;
    gate.left_out = Some(if wait { LastResort::Wait } else { LastResort::Local });

    let repo = dir.join("repo");
    let commit = git(&repo, &["rev-parse", "HEAD"]);
    let declared = Repository::read(&repo).unwrap().declaration;
    let judged = gate.pass(&GateAsk {
      root: &repo,
      tree: &repo,
      commit: &commit,
      since: None,
      suite: false,
      heads: &[],
      declaration: &declared,
      earlier: &none_earlier,
    });
    let why = if lacks { "sample-program" } else { "machine-2" };

    assert_eq!(here.0.get(), comes, "{wait} {lacks} {judged:?}");
    // A connection that breaks is tried again whatever the last resort is.
    let broken = wait || !lacks;

    assert_eq!((judged.passed, judged.broken), (!broken, broken), "{wait} {lacks} {judged:?}");
    assert!(!broken || judged.reason.contains(why), "{wait} {lacks} {judged:?}");
  }
}
