//! The tree a deployment's gate reads (docs/deploy.md, 「What the deploy run does, in order」): the build tree
//! at the commit, never the checkout, the declared setup run there before the static check and the suite, so
//! a fresh tree whose check needs installed packages passes, and a check that fails for its own reason still blocks the deployment; and
//! the suite a passed run of the whole suite on the commit already stands for is left out. A release carrying
//! the testbed binary, once live, brings the placed machine's testbed to it over that machine's `ssh`, and a
//! machine out of reach leaves the deployment live with a warning naming it and what it answered.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bmo_testbed_cli::deploy::{PlacedGates, RunnersGate};
use bmo_testbed_cli::placement::LastResort;
use bmo_testbed_cli::placement::runners::{RunnerPlacement, Seats};
use bmo_testbed_client::{
  Deployment, DeploymentState, DeploymentStep, StepState, TestRun, TestRunKind, TestRunState, TestRunsQuery,
};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::turn::Env;
use bmo_testbed_core::turn_runs::TurnRuns;
use bmo_testbed_core::verb::DATA_ROOT_VARIABLE;
use bmo_testbed_deploy::deployment::{
  Ahead, AheadAsk, BuiltAhead, Gate, GateAsk, GateOutcome, Passed, none_earlier,
};
use bmo_testbed_deploy::expansion::expansion_tree;
use bmo_testbed_record::{Record, TestRunEnd};
use std::sync::atomic::Ordering;

use crate::placement::runners_stand::{Ways, built, stand, to_come, unpush};
use crate::stand::{Ran, finished, git, install, ran, testbed, until};

// A declaration whose one check runs the package its setup installs, ending 0.
const PASSING: &str = r#"[test]
setup = ["mkdir -p node_modules/.bin && ln -sf /bin/true node_modules/.bin/dep-check"]

[[check.step]]
id = "needs-packages"
command = "node_modules/.bin/dep-check"
"#;

// The same, its installed package ending 1: a check that fails of its own account.
const FAILING: &str = r#"[test]
setup = ["mkdir -p node_modules/.bin && ln -sf /bin/false node_modules/.bin/dep-check"]

[[check.step]]
id = "needs-packages"
command = "node_modules/.bin/dep-check"
"#;

// A repository with a remote, its declaration deploying into the scene's own places.
struct Scene {
  dir: tempfile::TempDir,
  repo: PathBuf,
  data: PathBuf,
}

impl Scene {
  fn new(body: &str) -> Self {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("origin.git");
    let repo = dir.path().join("repo");
    let data = dir.path().join("testbed-data");

    git(dir.path(), &["init", "-q", "--bare", "-b", "main", &origin.to_string_lossy()]);
    git(dir.path(), &["clone", "-q", &origin.to_string_lossy(), &repo.to_string_lossy()]);
    std::fs::create_dir_all(dir.path().join("runtime")).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
      repo.join("testbed.toml"),
      format!(
        r#"testbed = 0
name = "sample"

{body}

[deploy]
root = "{live}"
data_root = "{runtime}"
"#,
        live = dir.path().join("live").display(),
        runtime = dir.path().join("runtime").display(),
      ),
    )
    .unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    git(&repo, &["push", "-q", "origin", "HEAD:main"]);

    Self { dir, repo, data }
  }

  // The deployment run inside a unit of its own, with a service manager that says every command passed.
  fn run(&self) -> Ran {
    self.run_with(&["deploy"], &[])
  }

  // The same, with the words and the variables given.
  fn run_with(&self, args: &[&str], variables: &[(&str, &str)]) -> Ran {
    ran(&mut self.deploying(&self.data, args, variables))
  }

  // The deployment as a command, its testbed data root the one given.
  fn deploying(&self, data: &Path, args: &[&str], variables: &[(&str, &str)]) -> Command {
    let bin = self.dir.path().join("bin");

    std::fs::create_dir_all(&bin).unwrap();
    install("#!/bin/sh\nexit 0\n", &bin.join("systemctl"));

    let mut command = testbed(&self.repo, data, args);

    command
      .env("BMO_DEPLOY_UNIT", "bmo-deploy-test")
      .env("XDG_CONFIG_HOME", self.dir.path().join("config"))
      .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()))
      .envs(variables.iter().copied());

    command
  }

  fn deployed(&self) -> bool {
    std::fs::canonicalize(self.dir.path().join("live/deploy")).is_ok()
  }

  // A passed run of the repository's whole suite on its HEAD written into the record, from a clean tree or
  // not; its id.
  fn passed_before(&self, clean: bool) -> i64 {
    let mut record = Record::open(&self.data).unwrap();
    let started_at = now_ms() - 60_000;
    let begun = record
      .begin_test_run(&TestRun {
        id: 0,
        kind: TestRunKind::Suite,
        checkout: "/a/close/checkout".to_owned(),
        repository_name: Some("sample".to_owned()),
        commit: Some(git(&self.repo, &["rev-parse", "HEAD"])),
        whole: Some(true),
        clean: Some(clean),
        set: None,
        command: "bmo-testbed suite".to_owned(),
        scope: None,
        unit_name: None,
        pid: i64::from(std::process::id()),
        state: TestRunState::Running,
        passed_count: 0,
        failed_count: 0,
        skipped_count: 0,
        log_path: self.suite_log().display().to_string(),
        started_at,
        ended_at: None,
        steps: Vec::new(),
        long_tests: Vec::new(),
      })
      .unwrap();
    let end = TestRunEnd {
      state: TestRunState::Passed,
      passed_count: 5,
      failed_count: 0,
      skipped_count: 0,
      ended_at: started_at + 1000,
    };

    record.end_test_run(begun.id, &end).unwrap();
    begun.id
  }

  // The log the suite run written before kept, which stands under the scene's data root.
  fn suite_log(&self) -> PathBuf {
    let log = self.data.join("testbed/close-suite.log");

    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "ok\n").unwrap();
    log
  }

  // How many runs of the suite the record holds.
  fn suite_runs(&self) -> usize {
    let query = TestRunsQuery::default();

    Record::open(&self.data)
      .unwrap()
      .test_runs(&query)
      .unwrap()
      .items
      .iter()
      .filter(|run| run.kind == TestRunKind::Suite)
      .count()
  }
}

// "On this machine it runs in the build tree, put at the commit ... and never in the checkout"; "a fresh tree is
// set up before the gate: a check that needs its installed packages passes and the commit goes live"
#[test]
fn the_gate_reads_a_tree_its_declared_setup_has_set_up() {
  let scene = Scene::new(PASSING);
  let build_tree = expansion_tree(&scene.dir.path().join("live/deploy"), &scene.repo);

  let done = scene.run();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(build_tree.join("node_modules/.bin/dep-check").exists(), "{}", done.err);
  assert!(!scene.repo.join("node_modules").exists(), "the checkout is neither set up nor read");
  assert!(scene.deployed(), "{}", done.err);
}

// "a commit that changes its own steps is therefore judged ... by the steps it changes them to"; "the checkout's
// working tree, which may stand at an older commit, declares none of them"
#[test]
fn the_gate_runs_the_setup_the_deployed_commit_declares_not_the_checkouts() {
  // The commit before declares a setup step the next commit no longer carries what it needs for.
  let scene = Scene::new("[test]\nsetup = [\"test -f vendored.txt\"]\n");
  let declaration = scene.repo.join("testbed.toml");
  let before = std::fs::read_to_string(&declaration).unwrap();

  std::fs::write(&declaration, before.replace("[test]\nsetup = [\"test -f vendored.txt\"]\n", PASSING))
    .unwrap();
  git(&scene.repo, &["commit", "-q", "-am", "set up without vendoring"]);
  git(&scene.repo, &["push", "-q", "origin", "HEAD:main"]);
  let deployed = git(&scene.repo, &["rev-parse", "HEAD"]);

  git(&scene.repo, &["reset", "-q", "--hard", "HEAD~1"]);

  let done = scene.run_with(&["deploy", "--commit", &deployed], &[]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!done.err.contains("vendored.txt"), "the checkout's setup does not run: {}", done.err);
  assert!(
    expansion_tree(&scene.dir.path().join("live/deploy"), &scene.repo)
      .join("node_modules/.bin/dep-check")
      .exists(),
    "the commit's setup ran: {}",
    done.err
  );
  assert!(scene.deployed(), "{}", done.err);
}

// "a check that genuinely fails still blocks the deployment: nothing goes live"
#[test]
fn a_check_that_fails_still_blocks_the_deployment() {
  let scene = Scene::new(FAILING);
  let done = scene.run();

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(done.err.contains("needs-packages"), "{}", done.err);
  assert!(done.err.contains(", exit 1"), "{}", done.err);
  assert!(!scene.deployed(), "{}", done.err);
}

// "a passed run of the whole suite on the commit from a clean tree leaves the gate's suite out: the static
// check runs, the line names the run, and no suite runs"
#[test]
fn a_passed_whole_suite_on_the_commit_leaves_the_gate_suite_out() {
  let scene = Scene::new(PASSING);
  let id = scene.passed_before(true);
  let done = scene.run();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(done.err.contains("needs-packages"), "the static check runs: {}", done.err);
  // The deploy run's own lines stand on standard output.
  assert!(
    done
      .out
      .contains(&format!("the suite is left out: test run {id} passed the whole suite")),
    "{}",
    done.out
  );
  assert!(
    done.out.contains(&format!("its log is {}", scene.suite_log().display())),
    "{}",
    done.out
  );
  assert_eq!(scene.suite_runs(), 1, "{}", done.err);
  assert!(scene.deployed(), "{}", done.err);
}

// "a passed run from a tree with uncommitted changes to tracked files leaves the gate's suite in"
#[test]
fn a_passed_whole_suite_from_a_dirty_tree_leaves_the_gate_suite_in() {
  let scene = Scene::new(PASSING);

  scene.passed_before(false);

  let done = scene.run();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!done.out.contains("the suite is left out"), "{}", done.out);
  assert_eq!(scene.suite_runs(), 2, "the gate ran its own suite: {}", done.err);
}

// The release carries the testbed binary: committed as `bin/bmo-testbed`, so the release's `bin/` holds it beside
// the `built-from` the deployment writes. The placement settings name a machine whose `ssh` is the stand-in the
// scene's directory gives, the testbed there at its default place under that machine's home.
fn carrying_the_testbed(ssh: impl Fn(&Path) -> String) -> Scene {
  let scene = Scene::new("");
  let far_ssh = scene.dir.path().join("far-ssh");

  std::fs::create_dir_all(scene.repo.join("bin")).unwrap();
  std::fs::write(scene.repo.join("bin/bmo-testbed"), "#!/bin/sh\necho the released testbed\n").unwrap();
  git(&scene.repo, &["add", "."]);
  git(&scene.repo, &["commit", "-q", "-m", "carry the testbed"]);
  git(&scene.repo, &["push", "-q", "origin", "HEAD:main"]);
  install(&ssh(scene.dir.path()), &far_ssh);
  std::fs::create_dir_all(scene.data.join("env")).unwrap();
  std::fs::write(
    scene.data.join("env/placement.toml"),
    format!(
      "machine = \"machine-2\"\ndestination = \"stand\"\nssh = [\"{ssh}\"]\nbench = \"{bench}\"\n\
       deploy_bench = \"{bench}\"\ncargo_target = \"{bench}\"\ndisk_free_gigabytes = 0.0\n",
      ssh = far_ssh.display(),
      bench = scene.dir.path().join("bench").display(),
    ),
  )
  .unwrap();

  scene
}

// A stand-in `ssh` whose far side is a home of its own under the directory given: past the options and the
// destination, the line runs there.
fn far_home_ssh(dir: &Path) -> String {
  format!(
    "#!/bin/sh\nwhile [ \"$1\" = -o ]; do shift 2; done\nshift\n\
     case \"$*\" in *bmo-cargo-prune.service*) exit 0 ;; esac\nexport HOME='{}'\nexec sh -c \"$*\"\n",
    dir.join("far-home").display()
  )
}

// Where the testbed binary stands on the stand-in machine.
fn far_bin(scene: &Scene) -> PathBuf {
  scene.dir.path().join("far-home/.local/share/bmo-testbed/deploy/bin")
}

// "once it is live ... copies the live release's binary of that name onto the settings' `testbed` and the
// release's `bin/built-from` beside it ... then reads that `built-from` back ... The deployment's line names the
// machine, the files written there and the commit read back"
#[test]
fn a_live_release_carrying_the_testbed_brings_the_placed_machine_s_testbed_to_its_commit() {
  let scene = carrying_the_testbed(far_home_ssh);
  let done = scene.run_with(&["deploy", "--no-check"], &[]);
  let head = git(&scene.repo, &["rev-parse", "HEAD"]);
  let brought = fill_marks(
    &DEPLOY.run.testbed_brought,
    &[
      ("machine", "machine-2"),
      (
        "files",
        "~/.local/share/bmo-testbed/deploy/bin/bmo-testbed, ~/.local/share/bmo-testbed/deploy/bin/built-from",
      ),
      ("commit", &head[..12]),
    ],
  );

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(scene.deployed(), "{}", done.err);
  assert_eq!(
    std::fs::read(far_bin(&scene).join("bmo-testbed")).unwrap(),
    std::fs::read(scene.dir.path().join("live/deploy/bin/bmo-testbed")).unwrap()
  );
  assert_eq!(std::fs::read_to_string(far_bin(&scene).join("built-from")).unwrap().trim(), head);
  assert!(done.out.contains(&brought), "{}\n{}", done.out, done.err);
}

// "A machine that cannot be reached ... is a warning on a line naming the machine and what it answered: the
// deployment here stays live"
#[test]
fn a_placed_machine_out_of_reach_leaves_the_deployment_live_with_a_line_naming_it() {
  let answered = "ssh: connect to host stand port 22: No route to host";
  let scene = carrying_the_testbed(|_| format!("#!/bin/sh\necho '{answered}' >&2\nexit 255\n"));
  let done = scene.run_with(&["deploy", "--no-check"], &[]);
  let head = git(&scene.repo, &["rev-parse", "HEAD"]);
  let unbrought = fill_marks(
    &DEPLOY.run.testbed_unbrought,
    &[
      ("machine", "machine-2"),
      ("commit", &head[..12]),
      ("said", &fill_marks(&LANES.placed.testbed_unreached, &[("said", answered)])),
    ],
  );

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(scene.deployed(), "{}", done.err);
  assert!(done.out.contains(&unbrought), "{}\n{}", done.out, done.err);
}

// "Nothing is copied where ... the deployment's caller sets `BMO_TESTBED_PLACEMENT` empty"
#[test]
fn a_placement_set_empty_leaves_the_placed_machine_s_testbed_as_it_stands() {
  let scene = carrying_the_testbed(far_home_ssh);
  let done = scene.run_with(&["deploy", "--no-check"], &[("BMO_TESTBED_PLACEMENT", "")]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(scene.deployed(), "{}", done.err);
  assert!(!far_bin(&scene).exists(), "{}", done.out);
}

// A declaration whose check writes into the file given that the deployment of that name began its gate, and whose
// build step writes that it ended its build; one whose check fails writes both and ends 1, since its stretch in
// the line ends there.
fn noting(file: &Path, name: &str, passes: bool) -> String {
  let file = file.display();

  if passes {
    format!(
      "[[check.step]]\nid = \"notes\"\ncommand = \"echo begins {name} >> {file}\"\n\n\
       [[build.step]]\nid = \"notes-built\"\ncommand = \"echo ends {name} >> {file}\"\n"
    )
  } else {
    format!(
      "[[check.step]]\nid = \"notes\"\ncommand = \"echo begins {name} >> {file}; echo ends {name} >> {file}; exit 1\"\n"
    )
  }
}

// "The verb and the hosted tool take any number of deployments at once. Each call starts its own unit as before;
// the unit waits its turn in the line and ends with its own outcome"; "Deployments on one machine pass their gate and
// their build one after the other"
#[test]
fn deployments_asked_at_once_pass_their_gates_one_after_the_other_and_each_ends_with_its_own_outcome() {
  let shared = tempfile::tempdir().unwrap();
  let notes = shared.path().join("notes");
  let data = shared.path().join("testbed-data");
  let scenes: Vec<(Scene, bool)> = [("first", true), ("second", false), ("third", true)]
    .into_iter()
    .map(|(name, passes)| (Scene::new(&noting(&notes, name, passes)), passes))
    .collect();

  std::fs::create_dir_all(&data).unwrap();

  let started: Vec<_> = scenes
    .iter()
    .map(|(scene, _)| scene.deploying(&data, &["deploy"], &[]).spawn().expect("the binary starts"))
    .collect();
  let ended: Vec<Ran> = started.into_iter().map(finished).collect();

  for ((scene, passes), done) in scenes.iter().zip(&ended) {
    let head = git(&scene.repo, &["rev-parse", "HEAD"]);
    // The line naming the deployment's own failure: its gate, and the check step that failed it.
    let failed = fill_marks(&DEPLOY.run.gate_failed, &[("commit", &head[..12]), ("reason", "")]);
    let own_cause =
      |said: &str| said.lines().any(|line| line.starts_with(&failed) && line.contains("notes"));

    if *passes {
      assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
      assert!(scene.deployed(), "{}", done.err);
    } else {
      assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
      assert!(!scene.deployed(), "{}", done.err);
      assert!(own_cause(&done.out) || own_cause(&done.err), "{}\n{}", done.out, done.err);
    }
  }

  // Each deployment's gate began only once the one before it had ended its build, or failed its gate.
  let lines: Vec<String> = std::fs::read_to_string(&notes).unwrap().lines().map(str::to_owned).collect();

  assert_eq!(lines.len(), 6, "{lines:?}");

  for pair in lines.chunks(2) {
    let name = pair[0].strip_prefix("begins ").expect("a gate begins");

    assert_eq!(pair[1], format!("ends {name}"), "{lines:?}");
  }
}

// "from the machine of the line's seat on, a machine that does not answer ... passes the work to the next": the
// settings name two machines and no place in the order for this one, so the deployment goes live only through the
// second.
#[test]
fn a_deployment_whose_first_placed_machine_is_off_passes_its_gate_on_the_second() {
  let scene = Scene::new("[[check.step]]\nid = \"passes\"\ncommand = \"true\"\n");
  let dir = scene.dir.path();
  let (off, on) = (dir.join("off-ssh"), dir.join("on-ssh"));

  install("#!/bin/sh\necho 'no route to stand' >&2\nexit 255\n", &off);
  install(
    &format!(
      "#!/bin/sh\nwhile [ \"$1\" = -o ]; do shift 2; done\nshift\nmkdir -p '{far}/data'\n\
       export HOME='{far}' BMO_DATA_DIR='{far}/data' XDG_RUNTIME_DIR='{far}/data' BMO_TESTBED_LOADED_PERCENT=1000000\n\
       unset BMO_TESTBED_HELD BMO_TESTBED_PLACEMENT BMO_DEPLOY_UNIT\nexec sh -c \"$*\"\n",
      far = dir.join("far-home").display()
    ),
    &on,
  );
  std::fs::create_dir_all(scene.data.join("env")).unwrap();

  let machine = |label: &str, ssh: &Path| {
    format!(
      "[[machines]]\nmachine = \"{label}\"\ndestination = \"stand\"\nssh = [\"{ssh}\"]\n\
       bench = \"{bench}\"\ndeploy_bench = \"{bench}\"\ncargo_target = \"{bench}\"\ntestbed = \"{testbed}\"\ndisk_free_gigabytes = 0.0\n",
      ssh = ssh.display(),
      bench = dir.join(label).display(),
      testbed = env!("CARGO_BIN_EXE_bmo-testbed"),
    )
  };

  std::fs::write(
    scene.data.join("env/placement.toml"),
    format!(
      "order = [\"machine-2\", \"machine-3\"]\n\n{}\n{}",
      machine("machine-2", &off),
      machine("machine-3", &on)
    ),
  )
  .unwrap();

  let done = scene.run();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(scene.deployed(), "{}", done.err);
  assert!(dir.join("machine-3").exists(), "{}", done.err);
}

// The gate run ahead on a stand-in GitHub over the stand's checkout, its suite split in two by its past runs.
fn ahead_of(ways: Ways) -> (crate::placement::runners_stand::Stand, Option<GateOutcome>) {
  let (stand, ahead) = started_ahead(ways);
  let outcome = ahead.outcome();

  (stand, outcome)
}

// A live deployment of the stand's repository whose tests passed in that time.
fn deployed(spent_ms: i64, at: i64) -> Deployment {
  let tests = DeploymentStep {
    name: "tests".to_owned(),
    stage: None,
    part: None,
    state: StepState::Ended,
    exit_code: Some(0),
    waited_ms: Some(0),
    spent_ms: Some(spent_ms),
    started_at: None,
    ended_at: None,
  };
  Deployment {
    id: 0,
    repository_name: Some("sample".to_owned()),
    unit_name: None,
    pid: i64::from(std::process::id()),
    commit: None,
    state: DeploymentState::Live,
    plan: Vec::new(),
    stages: Vec::new(),
    steps: vec![tests],
    rolled_back: false,
    rollback: None,
    urgent: None,
    held: Vec::new(),
    contained_in: None,
    stopped_for: None,
    reason: None,
    started_at: now_ms() - 90_000 + at,
    ended_at: Some(now_ms()),
  }
}

// The same, left under way once the stand-in has been asked what follows its claim.
fn started_ahead(ways: Ways) -> (crate::placement::runners_stand::Stand, Box<dyn Ahead>) {
  let stand = stand(ways);
  let mut record = Record::open(&stand.root).unwrap();
  record.write_deployment(&deployed(90_000, 0)).unwrap();

  let ahead = asked_ahead(&stand);

  (stand, ahead)
}

// A gate asked ahead over the stand's commit, left under way once the stand-in has been asked what follows its
// claim.
fn asked_ahead(stand: &crate::placement::runners_stand::Stand) -> Box<dyn Ahead> {
  let gate = RunnersGate {
    inner: &Passed,
    runners: stand.runners(),
    env: stand.env(),
    repository: "sample".to_owned(),
    deploys_runners: false,
    first: false,
  };
  let commit = git(&stand.work, &["rev-parse", "HEAD"]);
  let declaration = Repository::read(&stand.work).unwrap().declaration;
  let ahead = gate
    .ahead(&AheadAsk {
      root: &stand.work,
      commit: &commit,
      since: None,
      suite: true,
      declaration: &declaration,
    })
    .unwrap();

  stand.told();

  ahead
}

#[test]
fn a_gate_reads_the_shared_versions_at_their_main_commit_and_is_left_to_the_line_once_it_moves() {
  for ends in [0, 4] {
    let stand = stand(Ways::Ends(ends));
    let base = stand.shares_versions("");
    let head = git(&base, &["rev-parse", "HEAD"]);
    let ahead = asked_ahead(&stand);

    until("the runners judged it", || ahead.outcome().is_some(), Duration::from_secs(60));

    let plan = stand.hub.plan();
    let shared = serde_json::json!({
      "url": "https://github.com/one/base.git", "commit": head, "at": "shared/base"
    });

    assert!(plan["repositories"].as_array().unwrap().contains(&shared), "{plan}");

    git(&base, &["commit", "-q", "--allow-empty", "-m", "moved"]);
    git(&base, &["push", "-q", "origin", "HEAD:main"]);

    assert!(!ahead.failed());
    assert_eq!(ahead.outcome(), None);
  }
}

#[test]
fn a_gate_called_off_after_its_claim_is_cancelled_there() {
  let (stand, ahead) = started_ahead(Ways::Running);

  drop(ahead);

  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
}

#[test]
fn every_share_passing_there_is_a_passed_gate() {
  let (stand, outcome) = ahead_of(Ways::Ends(0));
  let outcome = outcome.expect("the runners judged it");
  let plan = git(&stand.remote, &["show", "bmo-bench:plan.json"]);

  assert!(outcome.passed, "{}", outcome.reason);
  assert!(plan.contains(r#""share":"1/2""#) && plan.contains(r#""share":"2/2""#), "{plan}");
  assert_eq!(outcome.flaky, [("one_test".to_owned(), "crate/".to_owned())]);

  // A part several jobs answered takes the longest time and the long tests of every one.
  let parts: Vec<(&str, i64, Vec<&str>)> = outcome
    .parts
    .iter()
    .map(|part| {
      let tests = part.long_tests.iter().map(|test| test.name.as_str()).collect();

      (part.name.as_str(), part.millis, tests)
    })
    .collect();

  assert_eq!(parts, [("crate/", 3000, vec!["share::2", "share::1", "share::0"])]);

  let data = Env::from([(DATA_ROOT_VARIABLE.to_owned(), stand.root.to_string_lossy().into_owned())]);
  let kept = TurnRuns::of(&data, &stand.work.to_string_lossy(), "gate suite on the runners")
    .unwrap()
    .every_run();

  assert!(
    matches!(&kept[..], [run] if Path::new(&run.checkout) == stand.work && run.waited_seconds > 0.0),
    "{kept:?}"
  );

  // A deployment records the longest share, which leaves the next gate's split as it was.
  let mut record = Record::open(&stand.root).unwrap();

  for at in 1..=5 {
    record.write_deployment(&deployed(1_000, at)).unwrap();
  }

  stand.listen_again();
  assert!(asked_ahead(&stand).outcome().is_some());

  let next = git(&stand.remote, &["show", "bmo-bench:plan.json"]);

  assert!(next.contains(r#""share":"2/2""#), "{next}");
}

// "the gate's plan names what the repository needs on a runner, as a run's does"
#[test]
fn a_gate_s_plan_names_the_programs_its_tests_declare() {
  let stand = stand(Ways::Running);

  std::fs::write(stand.work.join("testbed.toml"), "testbed = 0\n[test]\nprograms = [\"litellm\"]\n")
    .unwrap();
  git(&stand.work, &["add", "testbed.toml"]);
  git(&stand.work, &["commit", "-q", "-m", "programs"]);
  git(&stand.work, &["push", "-q", "origin", "HEAD:main"]);

  let _ahead = asked_ahead(&stand);
  let plan = git(&stand.remote, &["show", "bmo-bench:plan.json"]);

  assert!(plan.contains(r#""programs":["litellm"]"#), "{plan}");
}

#[test]
fn a_gate_waiting_while_the_binary_is_built_is_sent_once_it_stands() {
  let (stand, ahead) = started_ahead(Ways::Unbuilt);

  stand.listen_again();
  stand.hub.released.store(true, std::sync::atomic::Ordering::SeqCst);
  stand.told();

  assert!(ahead.outcome().is_some_and(|outcome| outcome.passed));
}

#[test]
fn one_share_failing_there_fails_the_gate() {
  let (_stand, outcome) = ahead_of(Ways::Ends(4));
  let outcome = outcome.expect("the runners judged it");

  assert!(!outcome.passed && !outcome.broken);
  assert_eq!(outcome.steps.iter().map(|step| step.code).collect::<Vec<_>>(), [0, 4]);
}

#[test]
fn a_result_missing_there_leaves_the_gate_to_the_line() {
  assert_eq!(ahead_of(Ways::Resultless).1, None);
}

#[test]
fn a_seat_that_comes_while_the_run_is_pushed_still_cancels_it_there() {
  let stand = stand(Ways::Preparing);
  let (pushing, go) = (stand.root.join("pushing"), stand.root.join("go"));
  let hook = format!(
    "#!/bin/sh\ntouch '{}'\nuntil [ -e '{}' ]; do sleep 0.02; done\n",
    pushing.display(),
    go.display()
  );

  install(&hook, &stand.remote.join("hooks/pre-receive"));

  let gate = RunnersGate {
    inner: &Passed,
    runners: stand.runners(),
    env: stand.env(),
    repository: "sample".to_owned(),
    deploys_runners: false,
    first: false,
  };
  let commit = git(&stand.work, &["rev-parse", "HEAD"]);
  let declaration = Repository::read(&stand.work).unwrap().declaration;
  let ahead = gate
    .ahead(&AheadAsk {
      root: &stand.work,
      commit: &commit,
      since: None,
      suite: true,
      declaration: &declaration,
    })
    .unwrap();

  until("the push is under way", || pushing.exists(), Duration::from_secs(60));
  ahead.seat_came();
  std::fs::write(&go, "").unwrap();
  drop(ahead);

  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
}

#[test]
fn only_the_testbed_s_own_deployment_builds_the_runners_binary_ahead() {
  let stand = stand(Ways::Unbuilt);
  let (tree, commit) = to_come(&stand);
  let gate = |deploys_runners| RunnersGate {
    inner: &Passed,
    runners: stand.runners(),
    env: stand.env(),
    repository: "sample".to_owned(),
    deploys_runners,
    first: false,
  };
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

  runtime.block_on(async {
    assert_eq!(gate(false).build_ahead(&tree, &commit), None);
    assert_eq!(built(&stand), "");
    assert_eq!(gate(true).build_ahead(&tree, &commit), Some(BuiltAhead::Going));
    assert!(!built(&stand).is_empty());
    unpush(&stand);
    assert_eq!(gate(true).build_ahead(&tree, &commit), Some(BuiltAhead::Going));
    assert_eq!(built(&stand), "");
  });
}

// An order without this machine whose machines judge nothing, here with none named: the runners are asked before
// the last resort, from inside the runtime a deployment runs on.
#[test]
fn a_gate_no_machine_judges_is_asked_of_the_runners_first() {
  for (ways, comes) in [(Ways::Ends(0), 0), (Ways::Resultless, 1)] {
    let stand = stand(ways);
    let here = CountedHere::default();
    let mut gate = PlacedGates::new(Vec::new(), &here, true, false);

    gate.left_out = Some(LastResort::Local);
    gate.runners = Some((stand.runners(), "sample".to_owned(), stand.env()));

    let commit = git(&stand.work, &["rev-parse", "HEAD"]);
    let declaration = Repository::read(&stand.work).unwrap().declaration;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let outcome = runtime.block_on(async {
      gate.pass(&GateAsk {
        root: &stand.work,
        tree: &stand.work,
        commit: &commit,
        since: None,
        suite: true,
        heads: &[],
        declaration: &declaration,
        earlier: &none_earlier,
      })
    });

    assert!(outcome.passed, "{}", outcome.reason);
    assert_eq!(here.0.get(), comes);
  }
}

#[derive(Default)]
struct CountedHere(std::cell::Cell<usize>);

impl Gate for CountedHere {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    self.0.set(self.0.get() + 1);
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }
}

// A gate the runners have first, sent as it is asked however long the line's own wait for them is.
fn first_ahead(
  stand: &crate::placement::runners_stand::Stand,
  lead: Duration,
  after: Duration,
) -> Box<dyn Ahead> {
  let gate = RunnersGate {
    inner: &Passed,
    runners: RunnerPlacement {
      lead,
      after,
      ..stand.runners()
    },
    env: stand.env(),
    repository: "sample".to_owned(),
    deploys_runners: false,
    first: true,
  };
  let commit = git(&stand.work, &["rev-parse", "HEAD"]);
  let declaration = Repository::read(&stand.work).unwrap().declaration;

  gate
    .ahead(&AheadAsk {
      root: &stand.work,
      commit: &commit,
      since: None,
      suite: true,
      declaration: &declaration,
    })
    .unwrap()
}

#[test]
fn a_seat_that_comes_first_still_takes_the_result_of_runners_ahead_in_the_order() {
  let stand = stand(Ways::Ends(0));
  let (pushing, go) = (stand.root.join("pushing"), stand.root.join("go"));
  let hook = format!(
    "#!/bin/sh\ntouch '{}'\nuntil [ -e '{}' ]; do sleep 0.02; done\n",
    pushing.display(),
    go.display()
  );

  install(&hook, &stand.remote.join("hooks/pre-receive"));

  let ahead = first_ahead(&stand, Duration::from_secs(60), Duration::from_secs(600));

  until("the push is under way", || pushing.exists(), Duration::from_secs(60));
  ahead.seat_came();
  std::fs::write(&go, "").unwrap();

  assert!(ahead.outcome().is_some_and(|outcome| outcome.passed));
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 0);
}

#[test]
fn a_gate_runners_ahead_in_the_order_pass_on_is_left_to_the_line_at_once() {
  let stand = stand(Ways::Ends(0));
  let held = Seats::take(&stand.root, 4, 4).unwrap();
  let ahead = first_ahead(&stand, Duration::from_secs(600), Duration::ZERO);

  ahead.seat_came();

  assert_eq!(ahead.outcome(), None);
  assert_eq!(stand.hub.asked.load(Ordering::SeqCst), 0);
  assert_eq!(
    *stand.said.lock().unwrap(),
    [fill_marks(&RUNNERS.words.held, &[("why", &LANES.placed.why_full)])]
  );
  drop(held);
}

#[test]
fn a_gate_with_one_job_late_past_the_lead_takes_the_runners_result() {
  let stand = stand(Ways::OneSlow);

  Record::open(&stand.root).unwrap().write_deployment(&deployed(90_000, 0)).unwrap();

  let waiting =
    fill_marks(&RUNNERS.words.preparing_waited, &[("jobs", "bench 2 (packages)"), ("seconds", "60")]);
  let ahead = first_ahead(&stand, Duration::from_secs(1), Duration::ZERO);

  ahead.seat_came();

  let outcome = std::thread::scope(|scope| {
    scope.spawn(|| stand.ready_once_said(&waiting));
    ahead.outcome()
  });

  assert!(outcome.is_some_and(|outcome| outcome.passed));
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 0);
}

#[test]
fn a_gate_runners_ahead_in_the_order_do_not_start_within_their_lead_is_called_off() {
  let stand = stand(Ways::Preparing);
  let ahead = first_ahead(&stand, Duration::from_millis(500), Duration::ZERO);

  stand.told();
  ahead.seat_came();

  assert_eq!(ahead.outcome(), None);
  drop(ahead);
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
}
