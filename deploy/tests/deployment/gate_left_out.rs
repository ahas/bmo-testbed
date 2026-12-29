//! The gate, or its suite, left out on a pass that already stands on the same ground, and a commit that is already
//! live or carried by the live one ending without a gate.

use super::*;

// A gate that passes, keeping whether each ask ran its suite, and answering the passed run it is handed as
// one its own machine's record held.
#[derive(Default)]
struct Asked {
  suites: RefCell<Vec<bool>>,
  passed_there: Option<SuitePassed>,
}

impl Gate for Asked {
  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    self.suites.borrow_mut().push(ask.suite);
    GateOutcome {
      passed: true,
      suite_passed: self.passed_there.clone(),
      ..GateOutcome::default()
    }
  }
}

// What a run of the suite written into the scene's record stood on, and how it ended.
struct Seeded<'a> {
  commit: &'a str,
  whole: bool,
  clean: bool,
  state: TestRunState,
  hours_ago: i64,
}

impl Scene {
  // A test run of the repository's suite written into the record under the scene's data root; its id.
  fn seed(&self, seeded: &Seeded<'_>) -> i64 {
    let mut record = Record::open(&self.at("testbed-data")).unwrap();
    let started_at = Machine.now_ms() - seeded.hours_ago * 60 * 60 * 1000;
    let log = self.suite_log();
    let begun = record
      .begin_test_run(&TestRun {
        id: 0,
        kind: TestRunKind::Suite,
        checkout: "/elsewhere/checkout".to_owned(),
        repository_name: Some(Repository::read(&self.source).unwrap().name()),
        commit: Some(seeded.commit.to_owned()),
        whole: Some(seeded.whole),
        clean: Some(seeded.clean),
        set: None,
        command: "bmo-testbed suite".to_owned(),
        scope: None,
        unit_name: None,
        pid: i64::from(std::process::id()),
        state: TestRunState::Running,
        passed_count: 0,
        failed_count: 0,
        skipped_count: 0,
        log_path: log.display().to_string(),
        started_at,
        ended_at: None,
        steps: Vec::new(),
        long_tests: Vec::new(),
      })
      .unwrap();
    let end = TestRunEnd {
      state: seeded.state,
      passed_count: 3,
      failed_count: 0,
      skipped_count: 0,
      ended_at: started_at + 1000,
    };

    record.end_test_run(begun.id, &end).unwrap();
    begun.id
  }

  // The log the seeded run names, written under the scene's data root so its reading still names it.
  fn suite_log(&self) -> std::path::PathBuf {
    let log = self.at("testbed-data").join("testbed").join("suite.log");

    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "3 passed\n").unwrap();
    log
  }

  // The deployment run against the scene's record with a gate keeping whether it was asked for its suite.
  fn run_asked(&self, gate: &Asked, hands: &Hands) -> u8 {
    let ask = DeployAsk {
      record: Some(self.at("testbed-data")),
      ..DeployAsk::default()
    };

    self.run_with(&ask, gate, hands, &self.env())
  }
}

// "a passed run of the whole suite on the commit, from a clean tree, leaves the gate's suite out and the
// deployment says so, naming the run"
#[test]
fn a_passed_whole_suite_on_the_commit_from_a_clean_tree_leaves_the_gate_suite_out() {
  let scene = Scene::new();
  let hands = Hands::default();
  let head = must(&["rev-parse", "HEAD"], &scene.source);
  let id = scene.seed(&Seeded {
    commit: &head,
    whole: true,
    clean: true,
    state: TestRunState::Passed,
    hours_ago: 1,
  });
  let gate = Asked::default();
  let code = scene.run_asked(&gate, &hands);

  assert_eq!(code, 0, "{}", said(&hands));
  assert_eq!(*gate.suites.borrow(), [false], "{}", said(&hands));
  assert!(
    said(&hands).contains(&format!(
      "the suite is left out: test run {id} passed the whole suite on {}",
      &head[..12]
    )),
    "{}",
    said(&hands)
  );
  assert!(
    said(&hands).contains(&format!("in /elsewhere/checkout; its log is {}", scene.suite_log().display())),
    "{}",
    said(&hands)
  );
}

// "anything less certain runs the suite: a dirty tree, a failed run, another commit, a run of part of the
// suite"
#[test]
fn a_dirty_failed_other_or_partial_run_leaves_the_gate_suite_in() {
  const OTHER: &str = "0123456789abcdef0123456789abcdef01234567";
  // Each case: the commit the run stood on, the scene's own where none is named, whether it was whole and
  // clean, how it ended, and how many hours ago it began.
  let cases = [
    ("a dirty tree", None, true, false, TestRunState::Passed, 1),
    ("a failed run", None, true, true, TestRunState::Failed, 1),
    ("another commit", Some(OTHER), true, true, TestRunState::Passed, 1),
    ("part of the suite", None, false, true, TestRunState::Passed, 1),
  ];

  for (case, commit, whole, clean, state, hours_ago) in cases {
    let scene = Scene::new();
    let hands = Hands::default();
    let head = must(&["rev-parse", "HEAD"], &scene.source);

    scene.seed(&Seeded {
      commit: commit.unwrap_or(&head),
      whole,
      clean,
      state,
      hours_ago,
    });

    let gate = Asked::default();
    let code = scene.run_asked(&gate, &hands);

    assert_eq!(code, 0, "{case}: {}", said(&hands));
    assert_eq!(*gate.suites.borrow(), [true], "{case}: {}", said(&hands));
    assert!(!said(&hands).contains("the suite is left out"), "{case}: {}", said(&hands));
  }
}

// "however long ago it began while the record still keeps it": a passed whole run from a clean tree twenty
// days old still leaves the gate's suite out
#[test]
fn a_passed_whole_suite_on_the_commit_leaves_the_gate_suite_out_however_long_ago() {
  let scene = Scene::new();
  let hands = Hands::default();
  let head = must(&["rev-parse", "HEAD"], &scene.source);
  let id = scene.seed(&Seeded {
    commit: &head,
    whole: true,
    clean: true,
    state: TestRunState::Passed,
    hours_ago: 20 * 24,
  });
  let gate = Asked::default();

  assert_eq!(scene.run_asked(&gate, &hands), 0, "{}", said(&hands));
  assert_eq!(*gate.suites.borrow(), [false], "{}", said(&hands));
  assert!(
    said(&hands).contains(&format!("the suite is left out: test run {id}")),
    "{}",
    said(&hands)
  );
}

// "a newer run of the whole suite on the commit that failed outweighs an older one that passed"
#[test]
fn a_newer_failed_whole_suite_on_the_commit_leaves_the_gate_suite_in() {
  let scene = Scene::new();
  let hands = Hands::default();
  let head = must(&["rev-parse", "HEAD"], &scene.source);

  for state in [TestRunState::Passed, TestRunState::Failed] {
    scene.seed(&Seeded {
      commit: &head,
      whole: true,
      clean: true,
      state,
      hours_ago: 1,
    });
  }

  let gate = Asked::default();

  assert_eq!(scene.run_asked(&gate, &hands), 0, "{}", said(&hands));
  assert_eq!(*gate.suites.borrow(), [true], "{}", said(&hands));
}

// "a passed run the gate's own machine's record holds is named with that machine"
#[test]
fn a_passed_run_the_gate_found_on_its_machine_is_named_with_the_machine() {
  let scene = Scene::new();
  let hands = Hands::default();
  let head = must(&["rev-parse", "HEAD"], &scene.source);
  let found = TestRun {
    id: 41,
    kind: TestRunKind::Suite,
    checkout: "/bench/checkout".to_owned(),
    repository_name: Some("sample".to_owned()),
    commit: Some(head.clone()),
    whole: Some(true),
    clean: Some(true),
    set: None,
    command: "bmo-testbed suite".to_owned(),
    scope: None,
    unit_name: None,
    pid: 1,
    state: TestRunState::Passed,
    passed_count: 3,
    failed_count: 0,
    skipped_count: 0,
    log_path: "/far/suite.log".to_owned(),
    started_at: 0,
    ended_at: Some(1),
    steps: Vec::new(),
    long_tests: Vec::new(),
  };
  let gate = Asked {
    passed_there: Some(SuitePassed {
      run: found,
      machine: Some("the-placed-machine".to_owned()),
    }),
    ..Asked::default()
  };

  assert_eq!(scene.run_asked(&gate, &hands), 0, "{}", said(&hands));
  assert_eq!(*gate.suites.borrow(), [true], "{}", said(&hands));
  assert!(said(&hands).contains("test run 41 passed the whole suite"), "{}", said(&hands));
  assert!(
    said(&hands).contains("in /bench/checkout on the-placed-machine; its log is /far/suite.log"),
    "{}",
    said(&hands)
  );
}

impl Scene {
  // A gate's pass on the repository's `HEAD`, nothing live before it, written into the scene's record.
  fn seed_gate_pass(&self, toolchains: &str) {
    let head = must(&["rev-parse", "HEAD"], &self.source);
    let footing = Footed::on(toolchains).footing;
    let pass = GatePass {
      ground: gate_ground(&Repository::read(&self.source).unwrap().name(), &head, None, &footing),
      machine: footing.machine,
      at: Machine.now_ms() - 60 * 60 * 1000,
    };

    Record::open(&self.at("testbed-data")).unwrap().write_gate_pass(&pass).unwrap();
  }
}

// "Every later gate ... asks the record for a pass of the same repository, commit, range, heads and toolchains
// ... Where one stands the gate runs nothing ... and the deployment says on one line that the gate is left out"
#[test]
fn an_earlier_pass_on_the_same_ground_leaves_the_whole_gate_out() {
  let scene = Scene::new();
  let hands = Hands::default();
  let gate = Footed::on("cargo: rustc 1.0.0\n");

  scene.seed_gate_pass("cargo: rustc 1.0.0\n");

  assert_eq!(scene.run_asked_of(&gate, &hands), 0, "{}", said(&hands));
  assert_eq!(gate.ran.get(), 0, "{}", said(&hands));
  assert!(said(&hands).contains("the gate is left out: "), "{}", said(&hands));
  assert!(said(&hands).contains(" on machine-2 over the same range"), "{}", said(&hands));
}

// "Anything less certain runs the gate: ... another toolchain"; "A gate that passes is written into this
// machine's record"
#[test]
fn a_pass_on_another_toolchain_runs_the_gate_and_its_own_pass_is_written() {
  let scene = Scene::new();
  let hands = Hands::default();
  let head = must(&["rev-parse", "HEAD"], &scene.source);
  let gate = Footed::on("cargo: rustc 2.0.0\n");

  scene.seed_gate_pass("cargo: rustc 1.0.0\n");

  assert_eq!(scene.run_asked_of(&gate, &hands), 0, "{}", said(&hands));
  assert_eq!(gate.ran.get(), 1, "{}", said(&hands));
  assert!(!said(&hands).contains("the gate is left out"), "{}", said(&hands));

  let ground = gate_ground(&Repository::read(&scene.source).unwrap().name(), &head, None, &gate.footing);
  let written = Record::open(&scene.at("testbed-data")).unwrap().gate_passed(&ground, 0).unwrap();

  assert_eq!(written.map(|pass| pass.machine), Some(Some("machine-2".to_owned())));
}

// "A commit already live when its turn comes ends the deployment there ... exits 0: no gate, no backup, no
// release, no restart"; "A deployment that lays nothing down never answers its own commit as live"
#[test]
fn a_commit_already_live_when_its_turn_comes_ends_live_without_a_gate() {
  let scene = Scene::new();
  let hands = Hands::default();
  let gate = Footed::on("cargo: rustc 1.0.0\n");
  let head = must(&["rev-parse", "HEAD"], &scene.source).trim().to_owned();

  assert_eq!(scene.run_asked_of(&gate, &hands), 0, "{}", said(&hands));

  let restarts = hands.systemctl.borrow().len();
  let again = Hands::default();

  assert_eq!(scene.run_asked_of(&gate, &again), 0, "{}", said(&again));
  assert_eq!(gate.ran.get(), 1, "{}", said(&again));
  assert!(again.systemctl.borrow().is_empty(), "{:?}", again.systemctl.borrow());
  assert!(restarts > 0);
  says_nothing_was_laid_down(&scene, &said(&again), &head);
}

// The line a deployment that laid nothing down says names what is live and the rollback verb, and its
// progress and the testbed's record keep the live commit that already contains the one asked.
fn says_nothing_was_laid_down(scene: &Scene, lines: &str, live: &str) {
  let line = lines
    .lines()
    .find(|line| line.contains(words_of(&DEPLOY.run.unchanged)))
    .unwrap_or_else(|| panic!("{lines}"));

  assert!(line.contains(&live[..7]) && line.contains("deploy rollback"), "{line}");

  let progress =
    read_deploy_progress(std::fs::read_to_string(scene.at("live/deploy-progress.json")).ok().as_deref())
      .unwrap();
  let ending = progress.ending.unwrap();

  assert_eq!((ending.outcome, progress.contained_in.as_deref()), (Outcome::Live, Some(live)));
  assert_eq!(ending.why.as_deref(), Some(line.trim()));

  let record = Record::open(&scene.at("testbed-data")).unwrap();
  let deployments = record.deployments(&PageQuery::default()).unwrap().items;
  let unchanged: Vec<_> = deployments.iter().filter(|one| one.contained_in.is_some()).collect();

  assert_eq!(unchanged.len(), 1, "{deployments:?}");
  assert_eq!(unchanged[0].contained_in.as_deref(), Some(live));
  assert_eq!(unchanged[0].state, DeploymentState::Live);
}

// "A commit the live commit already carries ends the deployment at its turn the same way ... laying nothing down"
#[test]
fn a_commit_the_live_one_carries_ends_live_without_laying_it_down() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source).trim().to_owned();
  let gate = Footed::on("cargo: rustc 1.0.0\n");

  scene.declare("v2", "true");
  scene.push("second");
  assert_eq!(scene.run_asked_of(&gate, &Hands::default()), 0);

  let back = Hands::default();
  let ask = DeployAsk {
    record: Some(scene.at("testbed-data")),
    commit: Some(first),
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&ask, &gate, &back, &scene.env()), 0, "{}", said(&back));
  assert!(back.systemctl.borrow().is_empty(), "{:?}", back.systemctl.borrow());

  let live = must(&["rev-parse", "HEAD"], &scene.source).trim().to_owned();

  says_nothing_was_laid_down(&scene, &said(&back), &live);
}

impl Scene {
  // The deployment run against the scene's record with the gate given.
  fn run_asked_of(&self, gate: &dyn Gate, hands: &Hands) -> u8 {
    let ask = DeployAsk {
      record: Some(self.at("testbed-data")),
      ..DeployAsk::default()
    };

    self.run_with(&ask, gate, hands, &self.env())
  }
}

// "This machine lacking one, its seat of the line passes the gate to the placed machines": a gate that ran
// nothing for want of a program is asked of the rest, and one that failed is not.
#[test]
fn this_machine_s_seat_passes_on_a_gate_it_lacks_a_program_for_and_no_failed_one() {
  struct Answers(GateOutcome, Cell<usize>);

  impl Gate for Answers {
    fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
      self.1.set(self.1.get() + 1);
      self.0.clone()
    }
  }

  for unprovided in [true, false] {
    let failed = GateOutcome {
      unprovided,
      ..GateOutcome::default()
    };
    let passed = GateOutcome {
      passed: true,
      ..GateOutcome::default()
    };
    let work = Answers(failed, Cell::new(0));
    let rest = Answers(passed, Cell::new(0));
    let judged = HereWork {
      work: &work,
      rest: &rest,
    }
    .pass(&GateAsk {
      root: Path::new("repo"),
      tree: Path::new("repo"),
      commit: "0",
      since: None,
      suite: false,
      heads: &[],
      declaration: &Declaration::default(),
      earlier: &none_earlier,
    });

    assert_eq!((judged.passed, rest.1.get()), (unprovided, usize::from(unprovided)));
  }
}
