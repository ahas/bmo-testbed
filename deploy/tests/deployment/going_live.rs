//! A commit that goes live with its `bot` service restarted and watched, and, once live, the testbed the placed
//! machine runs brought to the release, a machine that does not take it leaving the deployment live with a
//! warning. What may not be deployed is refused with nothing changed, a commit held only on this machine excepted,
//! which goes live with a warning once the run asks for it.

use super::*;
use bmo_testbed_core::left_state::names_left_state;

// A gate whose machine builds elsewhere: it passes, and the Cargo release build it is asked puts a binary
// of its own into the directory asked, keeping what it was asked.
#[derive(Default)]
struct BuiltElsewhere(RefCell<Vec<(String, String, Vec<String>)>>);

impl Gate for BuiltElsewhere {
  fn here(&self) -> Option<&dyn Gate> {
    Some(&Passed)
  }

  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }

  fn build(&self, ask: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    self
      .0
      .borrow_mut()
      .push((ask.commit.to_owned(), ask.profile.to_owned(), ask.binaries.to_vec()));
    std::fs::create_dir_all(ask.built).unwrap();
    std::fs::write(ask.built.join("app"), "built elsewhere").unwrap();
    Some(Ok(there("machine-2".to_owned())))
  }
}

// A gate whose machine builds elsewhere and brings back a binary asking the C library for some symbol version: this
// test program itself, an ELF file linked against the C library.
// It has the machines `machine-2` and on, the count given or one, builds on the first of them not skipped, and
// keeps who built.
#[derive(Default)]
struct BuiltAgainstACLibrary {
  further: usize,
  built: RefCell<Vec<String>>,
  fallback: BuildFallback,
  // The machine whose binary asks for no library, and the one out of reach.
  plain: Option<&'static str>,
  away: Option<&'static str>,
}

impl Gate for BuiltAgainstACLibrary {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }

  fn machines(&self) -> Vec<String> {
    (2..3 + self.further).map(|number| format!("machine-{number}")).collect()
  }

  fn build(&self, ask: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    let machine = self.machines().into_iter().find(|machine| !ask.skipped.contains(machine))?;

    if self.away == Some(machine.as_str()) {
      return Some(Err(GateFault::Broken(format!("{machine} is out of reach"))));
    }

    self.built.borrow_mut().push(machine.clone());
    std::fs::create_dir_all(ask.built).unwrap();

    if self.plain == Some(machine.as_str()) {
      std::fs::write(ask.built.join("app"), "built elsewhere").unwrap();
    } else {
      std::fs::copy(std::env::current_exe().unwrap(), ask.built.join("app")).unwrap();
    }

    Some(Ok(there(machine)))
  }

  fn build_fallback(&self) -> BuildFallback {
    self.fallback
  }
}

// An order without this machine: a build this machine's library cannot run is asked of the next machine, and with
// none left it is built here, or fails the deployment naming machines and binaries, the live release untouched.
#[test]
fn a_build_asking_a_newer_c_library_goes_to_the_next_machine() {
  let moves = "so that build is not used";

  for (fallback, plain, away, code, says) in [
    (BuildFallback::NextThenHere, Some("machine-3"), None, 0, moves),
    (BuildFallback::NextOnly, Some("machine-3"), None, 0, moves),
    (
      BuildFallback::NextThenHere,
      None,
      None,
      0,
      "so the release build runs here from the start",
    ),
    (
      BuildFallback::NextOnly,
      None,
      None,
      1,
      "on machine-2, machine-3, asks for a newer C library",
    ),
    (BuildFallback::NextOnly, None, Some("machine-3"), 1, "no build is asked of machine-2"),
    (
      BuildFallback::NextThenHere,
      None,
      Some("machine-3"),
      0,
      "on 2 tries running, so the release build runs",
    ),
  ] {
    let scene = Scene::over_an_outside_tree();
    let hands = Hands::default();
    let gate = BuiltAgainstACLibrary {
      further: 1,
      fallback,
      plain,
      away,
      ..BuiltAgainstACLibrary::default()
    };
    let ask = DeployAsk {
      record: Some(scene.at("data")),
      c_library: Some("2.0".to_owned()),
      retry: vec![Duration::ZERO],
      ..DeployAsk::default()
    };
    let ran = scene.run_with(&ask, &gate, &hands, &scene.env());
    let case = format!("{fallback:?} {plain:?} {away:?}\n{}", said(&hands));

    assert_eq!(ran, code, "{case}");
    assert!(said(&hands).contains(says), "{case}");
    assert_eq!(scene.at("live/deploy/bin/app").exists(), code == 0, "{case}");

    if plain.is_some() {
      assert_eq!(*gate.built.borrow(), ["machine-2", "machine-3"], "{case}");
      assert_eq!(std::fs::read_to_string(scene.at("live/deploy/bin/app")).unwrap(), "built elsewhere");
    }
  }
}

// One ask to lay units: each unit's name with its text, and the timers to start.
type LayAsked = (Vec<(String, String)>, Vec<String>);

// A gate whose machine is another, which passes, keeps the units it is asked to lay there and the timers to
// start, and answers that machine's label with the failure given.
#[derive(Default)]
struct LaysElsewhere {
  asked: RefCell<Vec<LayAsked>>,
  fails: Option<String>,
}

impl Gate for LaysElsewhere {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }

  fn lay_units(&self, ask: &LaidUnits<'_>) -> Vec<(String, Result<(), String>)> {
    self.asked.borrow_mut().push((ask.units.to_vec(), ask.timers.to_vec()));
    vec![("machine-2".to_owned(), self.fails.clone().map_or(Ok(()), Err))]
  }
}

// A gate whose machine is another, which passes, keeps each live release and commit it is asked to bring that
// machine's testbed to, and answers that machine's label with the answer given.
struct BringsElsewhere {
  asked: RefCell<Vec<(PathBuf, String)>>,
  answer: Result<Vec<String>, String>,
}

impl Gate for BringsElsewhere {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }

  fn bring_testbed(&self, release: &Path, commit: &str) -> Vec<(String, Result<Vec<String>, String>)> {
    self.asked.borrow_mut().push((release.to_path_buf(), commit.to_owned()));
    vec![("machine-2".to_owned(), self.answer.clone())]
  }
}

// "a commit goes live: built into a release of its own, flipped onto, its bot restarted and watched"
#[test]
fn a_commit_goes_live_with_its_bot_restarted_and_watched() {
  let scene = Scene::new();
  let hands = Hands::default();
  let head = must(&["rev-parse", "HEAD"], &scene.source);
  let recorded = DeployAsk {
    record: Some(scene.at("testbed-data")),
    ..DeployAsk::default()
  };
  let code = scene.run_with(&recorded, &Told(true), &hands, &scene.env());
  let release = release_dir(&scene.deploy_dir(), &head);

  assert_eq!(code, 0, "{}", said(&hands));
  assert_eq!(
    std::fs::canonicalize(scene.deploy_dir()).unwrap(),
    std::fs::canonicalize(&release).unwrap()
  );
  assert_eq!(std::fs::read_to_string(release.join("bin/app")).unwrap(), "echo v1\n");
  assert_eq!(std::fs::read_to_string(release.join("bin/built-from")).unwrap().trim(), head);
  let written = read_deploy_record(&scene.at("live/deployed.json")).unwrap();

  assert_eq!(written.commit, head);
  // No reason was named, so the record's message is the commit's subject, and the commit reaches no release
  // tag, so it is the day's nightly of the first release.
  assert_eq!(written.message, "first");
  assert_eq!(
    written.version,
    format!("1.0.0-0.nightly.{}", platform_day(Machine.now_ms()).format("%Y%m%d"))
  );
  assert_eq!(
    std::fs::read_link(scene.unit_link()).unwrap(),
    scene.deploy_dir().join("units/app.service")
  );
  assert!(scene.at("after-ran").exists(), "{}", said(&hands));

  let systemctl = hands.systemctl.borrow();

  for asked in ["daemon-reload", "enable app", "reset-failed app", "restart app"] {
    assert!(systemctl.iter().any(|one| one == asked), "{asked}: {systemctl:?}");
  }

  let backups: Vec<_> = std::fs::read_dir(scene.at("live/backups")).unwrap().flatten().collect();

  assert_eq!(backups.len(), 1);
  assert!(backups[0].file_name().to_string_lossy().starts_with("sample-"));

  let events = scene.events();

  assert_eq!(scene.names(), ["deployed"]);
  assert_eq!(events[0]["detail"]["message"], "first");
  assert_eq!(
    events[0]["detail"]["flaky"],
    serde_json::json!([{ "test": "a test", "unit": "a.test.ts" }])
  );

  let progress =
    read_deploy_progress(std::fs::read_to_string(scene.at("live/deploy-progress.json")).ok().as_deref());

  assert_eq!(progress.unwrap().ending.unwrap().outcome, Outcome::Live);
  // The hook heard of the deployment only once its ending was written.
  assert_eq!(scene.endings(), ["deployed ended"]);

  // The testbed's record holds the deployment as it went live, the lines it said, and why it restarted its
  // bot service.
  let record = Record::open(&scene.at("testbed-data")).unwrap();
  let deployment = record.deployments(&PageQuery::default()).unwrap().items.remove(0);
  let restarts = record.restarts(&RestartsQuery::default()).unwrap().items;

  assert_eq!(
    (deployment.state, deployment.commit.as_deref()),
    (DeploymentState::Live, Some(head.as_str()))
  );
  assert!(
    !record
      .log_lines(deployment.id, &PageQuery::default())
      .unwrap()
      .unwrap()
      .items
      .is_empty()
  );
  assert!(
    restarts.iter().any(|one| one.unit_name == "app" && one.deployment_id == deployment.id),
    "{restarts:?}"
  );
}

// "the reason a deploy is made and the deployed version are written into the record and the event": the
// commit its release tag names records the release, and a later commit the day's nightly after it
#[test]
fn the_message_overrides_the_subject_and_the_deployed_version_is_recorded() {
  let scene = Scene::new();
  let hands = Hands::default();

  scene.write("released.txt", "the release\n");
  let released = scene.push("the release");
  must(&["tag", "v3.4.0", &released], &scene.source);

  assert_eq!(
    scene.run_with(&DeployAsk::default(), &Told(true), &hands, &scene.env()),
    0,
    "{}",
    said(&hands)
  );
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().version, "3.4.0");

  scene.write("later.txt", "a later change\n");
  let head = scene.push("a later commit subject");

  let ask = DeployAsk {
    record: Some(scene.at("testbed-data")),
    message: Some("hotfix for the placement bug".to_owned()),
    ..DeployAsk::default()
  };
  let code = scene.run_with(&ask, &Told(true), &hands, &scene.env());

  assert_eq!(code, 0, "{}", said(&hands));

  let written = read_deploy_record(&scene.at("live/deployed.json")).unwrap();
  let day = platform_day(Machine.now_ms()).format("%Y%m%d");

  assert_eq!(written.commit, head);
  assert_eq!(written.subject, "a later commit subject");
  assert_eq!(written.message, "hotfix for the placement bug");
  assert_eq!(written.version, format!("3.5.0-0.nightly.{day}"));

  let events = scene.events();

  assert_eq!(events.last().unwrap()["detail"]["message"], "hotfix for the placement bug");
}

// "a first deployment lays the base-library tree beside the release and the build tree" as links into its
// committed tree; "A deployment builds committed trees only": the library's checkout holding an edit half
// written changes nothing the release or the build tree reads
#[test]
fn a_first_deployment_lays_the_trees_outside_the_workspace_at_their_committed_heads() {
  let scene = Scene::over_an_outside_tree();
  let library = scene.at("base/text");
  let main = must(&["rev-parse", "main"], &library).trim().to_owned();

  std::fs::write(library.join("src/lib.rs"), "pub fn half_written(\n").unwrap();

  let hands = Hands::default();
  let code = scene.run(&hands);
  let committed = committed_tree(&library, &scene.source)
    .unwrap()
    .worktree(&scene.at("live/deploy-trees"));

  assert_eq!(code, 0, "{}", said(&hands));
  assert_eq!(
    symlink(&scene.at("live/deploy-releases/base/text")),
    Some(committed.clone()),
    "the tree the release names outside it stands as a link into its committed tree: {}",
    said(&hands)
  );
  assert_eq!(
    symlink(&mirrored(&scene.at("live/deploy-expand"), &library)),
    Some(committed.clone()),
    "the tree the build tree names outside it stands as a link into its committed tree: {}",
    said(&hands)
  );
  assert_eq!(must(&["rev-parse", "HEAD"], &committed).trim(), main);
  assert_eq!(std::fs::read_to_string(committed.join("src/lib.rs")).unwrap(), "");
  assert!(scene.at("live/deploy/bin/app").exists(), "{}", said(&hands));
}

// "the Cargo release build goes to the gate's machine where it builds elsewhere, and the binaries it brings
// back are placed"
#[test]
fn a_release_build_the_gate_makes_elsewhere_is_placed_from_what_it_brought_back() {
  let scene = Scene::over_an_outside_tree();
  let hands = Hands::default();
  let gate = BuiltElsewhere::default();
  let ask = DeployAsk {
    record: Some(scene.at("data")),
    ..DeployAsk::default()
  };
  let code = scene.run_with(&ask, &gate, &hands, &scene.env());
  let head = must(&["rev-parse", "HEAD"], &scene.source);

  assert_eq!(code, 0, "{}", said(&hands));
  assert_eq!(
    std::fs::read_to_string(scene.at("live/deploy/bin/app")).unwrap(),
    "built elsewhere",
    "{}",
    said(&hands)
  );
  assert_eq!(
    gate.0.borrow().as_slice(),
    [(head, "release".to_owned(), vec!["app".to_owned()])],
    "the gate is asked the commit, the profile and the workspace's binaries"
  );
}

// "a binary built there that asks the C library for a newer version than this machine's is built here instead"
#[test]
fn a_release_build_from_elsewhere_asking_a_newer_c_library_than_this_machine_has_is_built_here() {
  let scene = Scene::over_an_outside_tree();
  let hands = Hands::default();
  let ask = DeployAsk {
    record: Some(scene.at("data")),
    c_library: Some("2.0".to_owned()),
    ..DeployAsk::default()
  };
  let code = scene.run_with(&ask, &BuiltAgainstACLibrary::default(), &hands, &scene.env());
  let brought = std::fs::read(std::env::current_exe().unwrap()).unwrap();
  let placed = std::fs::read(scene.at("live/deploy/bin/app")).unwrap();

  assert_eq!(code, 0, "{}", said(&hands));
  assert!(placed != brought, "the binary brought back is built afresh here\n{}", said(&hands));
  let needed = glibc_needed(&brought).unwrap();
  let line = fill_marks(
    &DEPLOY.run.built_above_c_library,
    &[("machine", "machine-2"), ("binaries", &format!("app (glibc {needed})")), ("has", "2.0")],
  );

  assert!(said(&hands).contains(&line), "{line}\n{}", said(&hands));
}

// "a repository whose last build there asked for a newer C library than this machine's, which it still has, is
// built here from the start"
#[test]
fn a_repository_whose_build_elsewhere_asked_a_newer_c_library_is_built_here_from_the_start_while_this_machine_has_its_library()
 {
  let scene = Scene::over_an_outside_tree();
  let gate = BuiltAgainstACLibrary::default();
  let ask = |library: &str| DeployAsk {
    record: Some(scene.at("data")),
    c_library: Some(library.to_owned()),
    ..DeployAsk::default()
  };
  let again = |hands: &Hands| {
    said(hands)
      .lines()
      .any(|line| line.contains("so the release build runs here from the start"))
  };

  let first = Hands::default();

  assert_eq!(scene.run_with(&ask("2.0"), &gate, &first, &scene.env()), 0, "{}", said(&first));
  assert_eq!(gate.built.borrow().len(), 1, "the first build is asked of the placed machine");
  assert!(!again(&first), "{}", said(&first));

  // The next deployment of the repository asks the placed machine for no build while this machine's library stands.
  scene.write("app/src/main.rs", "fn main() { println!(); }\n");
  scene.push("second");

  let second = Hands::default();

  assert_eq!(scene.run_with(&ask("2.0"), &gate, &second, &scene.env()), 0, "{}", said(&second));
  assert_eq!(
    gate.built.borrow().len(),
    1,
    "no build is asked of the placed machine\n{}",
    said(&second)
  );
  assert!(again(&second), "{}", said(&second));

  // Another library on this machine asks the placed machine again.
  scene.write("app/src/main.rs", "fn main() { println!(\"x\"); }\n");
  scene.push("third");

  let third = Hands::default();

  assert_eq!(scene.run_with(&ask("3.0"), &gate, &third, &scene.env()), 0, "{}", said(&third));
  assert_eq!(
    gate.built.borrow().len(),
    2,
    "a machine whose library moved asks the placed machine again\n{}",
    said(&third)
  );
}

// "a machine whose build asked is not asked for this repository's next build, another is, and with every one of
// them kept so the build runs here from the start"; "a record naming no machine is the first machine's"
#[test]
fn a_build_that_asked_a_newer_c_library_keeps_that_machine_alone_from_the_next_one() {
  let scene = Scene::over_an_outside_tree();
  let gate = BuiltAgainstACLibrary {
    further: 1,
    ..BuiltAgainstACLibrary::default()
  };
  let ask = DeployAsk {
    record: Some(scene.at("data")),
    c_library: Some("2.0".to_owned()),
    ..DeployAsk::default()
  };
  let deployed = |line: &str| {
    let hands = Hands::default();

    scene.write("app/src/main.rs", line);
    scene.push(line);
    assert_eq!(scene.run_with(&ask, &gate, &hands, &scene.env()), 0, "{}", said(&hands));
    said(&hands)
  };
  let from_the_start = "so the release build runs here from the start";

  assert!(!deployed("fn main() { println!(\"1\"); }\n").contains(from_the_start));
  assert!(!deployed("fn main() { println!(\"2\"); }\n").contains(from_the_start));
  assert!(deployed("fn main() { println!(\"3\"); }\n").contains(from_the_start));
  assert_eq!(*gate.built.borrow(), ["machine-2", "machine-3"]);

  std::fs::write(
    scene.at("live/deploy-built-here.json"),
    r#"{"cLibrary":"2.0","binaries":["app (glibc 9.9)"]}"#,
  )
  .unwrap();
  deployed("fn main() { println!(\"4\"); }\n");

  assert_eq!(*gate.built.borrow(), ["machine-2", "machine-3", "machine-3"]);
}

// "A record naming no machine is read as the first machine's": with that one machine alone, no build is asked.
#[test]
fn a_record_naming_no_machine_keeps_the_only_machine_from_the_build() {
  let scene = Scene::over_an_outside_tree();
  let gate = BuiltAgainstACLibrary::default();
  let hands = Hands::default();
  let ask = DeployAsk {
    record: Some(scene.at("data")),
    c_library: Some("2.0".to_owned()),
    ..DeployAsk::default()
  };

  std::fs::create_dir_all(scene.at("live")).unwrap();
  std::fs::write(
    scene.at("live/deploy-built-here.json"),
    r#"{"cLibrary":"2.0","binaries":["app (glibc 9.9)"]}"#,
  )
  .unwrap();

  assert_eq!(scene.run_with(&ask, &gate, &hands, &scene.env()), 0, "{}", said(&hands));
  assert!(gate.built.borrow().is_empty(), "{}", said(&hands));
}

// "one on this machine's own seat passes them on this machine": the release build runs here too.
#[test]
fn a_deployment_on_this_machine_s_seat_of_the_line_builds_here() {
  let scene = Scene::over_an_outside_tree();
  let hands = Hands::default();
  let line = DeployLine {
    seats: 2,
    ..DeployLine::under(&scene.at("data"))
  };
  let _first = line.take(&DeployTicket::asked("app", "other", None), &|_| {}).unwrap();
  let gate = BuiltElsewhere::default();
  let ask = DeployAsk {
    record: Some(scene.at("data")),
    line: Some(line.clone()),
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&ask, &gate, &hands, &scene.env()), 0, "{}", said(&hands));
  assert!(gate.0.borrow().is_empty(), "no build is asked of a placed machine\n{}", said(&hands));
}

// "every deployment lays these units there once it is live"; "a unit that cannot be laid or a timer started
// there, is a warning naming the machine and what it said, and the deployment goes on"
#[test]
fn a_live_release_lays_the_units_it_marks_for_the_placed_machine_and_a_failure_there_is_a_warning() {
  let scene = Scene::new();
  let timer = "[Timer]\nOnCalendar=daily\n\n[Install]\nX-BMO-Deploy=timer\nX-BMO-Placed=timer\n";
  let service = "[Service]\nType=oneshot\nExecStart=%h/live/deploy/bin/app\n";

  scene.write("units/sweep.timer", timer);
  scene.write("units/sweep.service", service);
  scene.push("a timer the placed machine keeps too");

  let hands = Hands::default();
  let gate = LaysElsewhere {
    fails: Some("connection closed".to_owned()),
    ..LaysElsewhere::default()
  };
  let code = scene.run_with(&DeployAsk::default(), &gate, &hands, &scene.env());
  let unlaid = fill_marks(
    &DEPLOY.run.placed_unlaid,
    &[
      ("names", "sweep.timer, sweep.service"),
      ("machine", "machine-2"),
      ("said", "connection closed"),
    ],
  );

  assert_eq!(code, 0, "{}", said(&hands));
  assert_eq!(
    gate.asked.borrow().as_slice(),
    [(
      vec![
        ("sweep.timer".to_owned(), timer.to_owned()),
        ("sweep.service".to_owned(), service.to_owned())
      ],
      vec!["sweep.timer".to_owned()]
    )]
  );
  assert!(said(&hands).contains(&unlaid), "{}", said(&hands));
}

// "once it is live ... copies ... then reads that built-from back ... The deployment's line names the machine,
// the files written there and the commit read back"; "a machine that cannot be reached ... is a warning on a
// line naming the machine and what it answered: the deployment here stays live"
#[test]
fn a_live_release_brings_the_placed_testbed_to_it_and_a_machine_out_of_reach_leaves_it_live_with_a_warning()
{
  let far = vec!["~/bin/bmo-testbed".to_owned(), "~/bin/built-from".to_owned()];
  let unreached = "it cannot be reached (ssh: connect to host stand port 22: No route to host)".to_owned();

  for answer in [Ok(far.clone()), Err(unreached.clone())] {
    let scene = Scene::new();
    let hands = Hands::default();
    let gate = BringsElsewhere {
      asked: RefCell::default(),
      answer: answer.clone(),
    };
    let code = scene.run_with(&DeployAsk::default(), &gate, &hands, &scene.env());
    let head = must(&["rev-parse", "HEAD"], &scene.source);
    let shown = &head[..12];
    let line = match &answer {
      Ok(files) => fill_marks(
        &DEPLOY.run.testbed_brought,
        &[("machine", "machine-2"), ("files", &files.join(", ")), ("commit", shown)],
      ),
      Err(why) => fill_marks(
        &DEPLOY.run.testbed_unbrought,
        &[("machine", "machine-2"), ("commit", shown), ("said", why)],
      ),
    };
    let progress =
      read_deploy_progress(std::fs::read_to_string(scene.at("live/deploy-progress.json")).ok().as_deref());

    assert_eq!(code, 0, "{}", said(&hands));
    assert_eq!(progress.unwrap().ending.unwrap().outcome, Outcome::Live, "{}", said(&hands));
    let asked: Vec<(PathBuf, String)> = gate
      .asked
      .borrow()
      .iter()
      .map(|(release, commit)| (std::fs::canonicalize(release).unwrap(), commit.clone()))
      .collect();

    assert_eq!(
      asked,
      [(std::fs::canonicalize(scene.at("live/deploy")).unwrap(), head.clone())],
      "the machine's testbed is brought to the live release, at the commit put live"
    );
    assert!(said(&hands).contains(&line), "{}", said(&hands));
  }
}

// "the records stand under the deploy root, and a data root another deployment records into is left alone"
#[test]
fn the_records_stand_under_the_deploy_root_and_leave_a_shared_data_root_alone() {
  let scene = Scene::new();
  let elsewhere = "{\n  \"commit\": \"another\",\n  \"subject\": \"another deployment\"\n}\n";
  let elsewhere_log = "2026-10-20T00:00:00.000Z another backup another deployment\n";

  std::fs::write(scene.at("data/deployed.json"), elsewhere).unwrap();
  std::fs::write(scene.at("data/deployed.log"), elsewhere_log).unwrap();

  let hands = Hands::default();

  assert_eq!(scene.run(&hands), 0, "{}", said(&hands));

  assert_eq!(std::fs::read_to_string(scene.at("data/deployed.json")).unwrap(), elsewhere);
  assert_eq!(std::fs::read_to_string(scene.at("data/deployed.log")).unwrap(), elsewhere_log);
  assert!(!scene.at("data/deploy-progress.json").exists());

  let head = must(&["rev-parse", "HEAD"], &scene.source);

  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, head);
  assert!(scene.at("live/deployed.log").exists());
  assert!(scene.at("live/deploy-progress.json").exists());
  assert!(scene.at("live/backups").is_dir());
}

// "a second commit goes live beside the first, the binary that changed placed and the first release kept"
#[test]
fn a_second_commit_goes_live_beside_the_first() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "true");

  let second = scene.push("second");
  let hands = Hands::default();

  assert_eq!(scene.run(&hands), 0, "{}", said(&hands));
  assert_eq!(std::fs::read_to_string(scene.deploy_dir().join("bin/app")).unwrap(), "echo v2\n");
  assert!(release_dir(&scene.deploy_dir(), &first).join("bin/app").exists());
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, second);
}

// "a commit is deployed by its own declaration, never by the checkout's work tree"
#[test]
fn a_commit_goes_live_by_the_declaration_it_carries_not_the_checkouts() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);
  let marker = scene.at("commit-step-ran");

  scene.declare("v2", "true");

  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write(
    "testbed.toml",
    &format!(
      "{declared}\n[[deploy.step]]\nid = \"commit-only\"\ncommand = \"touch {}\"\nphase = \"after-health\"\n",
      marker.display()
    ),
  );

  let second = scene.push("second");

  // The checkout stands on the first commit, whose declaration builds v1 and has no such step.
  must(&["checkout", "--quiet", &first], &scene.source);

  let hands = Hands::default();
  let ask = DeployAsk {
    commit: Some(second.clone()),
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&ask, &Told(true), &hands, &scene.env()), 0, "{}", said(&hands));
  assert_eq!(std::fs::read_to_string(scene.deploy_dir().join("bin/app")).unwrap(), "echo v2\n");
  assert!(marker.exists(), "{}", said(&hands));
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, second);
}

// "a commit whose declaration stands the deployment elsewhere is refused with nothing changed"
#[test]
fn a_commit_whose_declaration_moves_the_deploy_root_is_refused() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();
  let live = scene.at("live").display().to_string();
  let moved = scene.at("moved").display().to_string();

  scene.write("testbed.toml", &declared.replace(&live, &moved));

  let second = scene.push("moved");

  must(&["checkout", "--quiet", &first], &scene.source);

  let hands = Hands::default();
  let ask = DeployAsk {
    commit: Some(second),
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&ask, &Told(true), &hands, &scene.env()), 2);
  assert!(said(&hands).contains("places the deployment otherwise"), "{}", said(&hands));
  assert!(!scene.deploy_dir().exists());
  assert!(!scene.at("moved").exists());
  assert!(scene.events().is_empty());
}

// "a commit that only adds the `bmo-` prefix to the repository's name names the same repository and deploys"
#[test]
fn a_commit_that_renames_the_repository_with_the_bmo_prefix_still_deploys_from_the_checkout() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write("testbed.toml", &declared.replace("name = \"sample\"", "name = \"bmo-sample\""));

  let second = scene.push("renamed");

  // The checkout stands on the first commit, whose declaration names the repository without the prefix.
  must(&["checkout", "--quiet", &first], &scene.source);

  let hands = Hands::default();
  let ask = DeployAsk {
    commit: Some(second),
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&ask, &Told(true), &hands, &scene.env()), 0, "{}", said(&hands));
  assert_eq!(std::fs::read_to_string(scene.deploy_dir().join("bin/app")).unwrap(), "echo v1\n");
}

fn unpushed_refusal(commit: &str) -> String {
  fill_marks(&DEPLOY.tree.unpushed, &[("commit", commit), ("branch", "origin/main")])
}

fn deploy_of(scene: &Scene, commit: &str, local_commit: bool, hands: &Hands) -> u8 {
  let asked = DeployAsk {
    commit: Some(commit.to_owned()),
    local_commit,
    ..DeployAsk::default()
  };

  scene.run_with(&asked, &Told(true), hands, &scene.env())
}

#[test]
fn a_commit_only_another_branch_holds_is_refused_and_goes_live_with_a_warning_once_asked() {
  let scene = Scene::new();
  let commit = off_main(&scene, "unmerged work", Some("work/1"));
  let shown = short(&commit);
  let marks = [("commit", shown.as_str()), ("branch", "origin/main"), ("named", "work/1"), ("rest", "")];
  let refused = Hands::default();

  assert_eq!(deploy_of(&scene, &commit, false, &refused), 2, "{}", said(&refused));
  assert!(
    said(&refused).contains(&fill_marks(&DEPLOY.tree.unmerged, &marks)),
    "{}",
    said(&refused)
  );
  assert!(!scene.deploy_dir().exists());
  assert!(scene.events().is_empty());

  let live = Hands::default();

  assert_eq!(deploy_of(&scene, &commit, true, &live), 0, "{}", said(&live));
  assert_eq!(
    scene.events()[0]["detail"]["warnings"][0],
    fill_marks(&DEPLOY.run.unmerged_commit, &marks)
  );
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, commit);
}

#[test]
fn a_release_branchs_commit_and_a_pushed_release_tags_commit_are_deployed_and_an_unpushed_one_is_not() {
  let scene = Scene::new();
  let released = off_main(&scene, "a fix for the release", Some("release/1.0"));
  let tagged = off_main(&scene, "a beta", Some("work/1"));
  let local = off_main(&scene, "a beta nobody sent", None);

  must(&["tag", "v1.0.0-beta.1", &tagged], &scene.source);
  must(&["tag", "v1.0.0-beta.2", &local], &scene.source);

  for commit in [&released, &tagged] {
    let hands = Hands::default();

    assert_eq!(deploy_of(&scene, commit, false, &hands), 0, "{}", said(&hands));
  }

  let refused = Hands::default();

  assert_eq!(deploy_of(&scene, &local, false, &refused), 2, "{}", said(&refused));
  assert!(said(&refused).contains(&unpushed_refusal(&short(&local))), "{}", said(&refused));
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, tagged);
}

// "what may not be deployed is refused before anything changes"
#[test]
fn an_open_change_an_unpushed_commit_and_a_backup_inside_the_data_root_are_refused() {
  let scene = Scene::new();

  scene.write("units/app.service", "changed\n");

  let open = Hands::default();

  assert_eq!(scene.run(&open), 2);
  assert!(said(&open).contains("uncommitted"), "{}", said(&open));

  must(&["commit", "--quiet", "-am", "local"], &scene.source);

  let unpushed = Hands::default();

  assert_eq!(scene.run(&unpushed), 2);
  let head = short(&must(&["rev-parse", "HEAD"], &scene.source));

  assert!(said(&unpushed).contains(&unpushed_refusal(&head)), "{}", said(&unpushed));

  must(&["push", "--quiet", "origin", "HEAD:main"], &scene.source);

  let mut env = scene.env();
  let inside = Hands::default();

  env.insert("BMO_BACKUP_DIR".to_owned(), scene.at("data/backups").to_string_lossy().into_owned());
  assert_eq!(scene.run_with(&DeployAsk::default(), &Told(true), &inside, &env), 2);
  assert!(said(&inside).contains("inside the data root"), "{}", said(&inside));

  let job = Hands::default();

  env = scene.env();
  env.insert("CLAUDE_PID".to_owned(), "4242".to_owned());
  assert_eq!(scene.run_with(&DeployAsk::default(), &Told(true), &job, &env), 2);

  assert!(!scene.deploy_dir().exists());
  assert!(scene.events().is_empty());
  assert!(read_deploy_record(&scene.at("live/deployed.json")).is_none());
}

// "A commit the remote has never seen, which --local-commit lifts for the run asked with it ... the run
// says one warning line naming the commit and that no branch of the remote holds it ... The word lifts
// this refusal alone"
#[test]
fn a_commit_only_this_machine_holds_is_refused_and_goes_live_with_a_warning_once_asked() {
  let scene = Scene::new();

  // A fix made here and not sent anywhere: the commit stands in no branch of the remote.
  scene.write("note", "a local fix\n");
  must(&["add", "."], &scene.source);
  must(&["commit", "--quiet", "-m", "a local fix"], &scene.source);
  let local = must(&["rev-parse", "HEAD"], &scene.source);

  let refused = Hands::default();
  let asked = DeployAsk {
    commit: Some(local.clone()),
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&asked, &Told(true), &refused, &scene.env()), 2, "{}", said(&refused));
  assert!(said(&refused).contains(&unpushed_refusal(&short(&local))), "{}", said(&refused));
  assert!(!scene.deploy_dir().exists());
  assert!(scene.events().is_empty());

  // The same run, asked with the word: the commit goes live, and the fact the refusal stood for is said.
  let live = Hands::default();
  let worded = DeployAsk {
    commit: Some(local.clone()),
    local_commit: true,
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&worded, &Told(true), &live, &scene.env()), 0, "{}", said(&live));

  let warning = fill_marks(&DEPLOY.run.local_commit, &[("commit", &short(&local))]);

  assert!(
    said(&live).contains(&fill_marks(&DEPLOY.run.warning, &[("warning", &warning)])),
    "{}",
    said(&live)
  );
  assert!(scene.deploy_dir().exists());
  assert_eq!(read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit, local);
  assert_eq!(scene.names(), ["deployed"]);
  assert_eq!(scene.events()[0]["detail"]["warnings"][0], warning);

  // The word lifts that refusal alone: a run taking its own HEAD with the tree left open is refused.
  scene.write("units/app.service", "changed\n");

  let open = Hands::default();
  let by_head = DeployAsk {
    local_commit: true,
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&by_head, &Told(true), &open, &scene.env()), 2, "{}", said(&open));
  assert!(said(&open).contains("uncommitted"), "{}", said(&open));
}

// "the deploy tree is the declaration's alone, whatever release the caller stands in"
#[test]
fn the_deploy_tree_is_the_declarations_whatever_release_the_caller_stands_in() {
  let scene = Scene::new();
  let repo = Repository::read(&scene.source).unwrap();
  let mut env = scene.env();

  env.insert("BMO_DEPLOY_DIR".to_owned(), "/another/release".to_owned());

  assert_eq!(DeployPlaces::of(&repo, &env).unwrap().deploy_dir, scene.deploy_dir());
}

// "a dry run says what it would do and changes nothing"
#[test]
fn a_dry_run_changes_nothing() {
  let scene = Scene::new();
  let hands = Hands::default();
  let ask = DeployAsk {
    dry_run: true,
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&ask, &Told(true), &hands, &scene.env()), 0);
  assert!(said(&hands).contains("--dry-run"), "{}", said(&hands));
  assert!(!scene.deploy_dir().exists());
  assert!(!scene.at("live/backups").exists());
}

#[test]
fn a_release_build_s_slow_library_is_a_warning_of_a_deployment_that_goes_live() {
  let scene = Scene::over_an_outside_tree();
  let hands = Hands {
    slow_build: true,
    ..Hands::default()
  };

  assert_eq!(scene.run(&hands), 0, "{}", said(&hands));

  let warnings = &scene.events()[0]["detail"]["warnings"];

  assert_eq!(scene.names(), ["deployed"]);
  assert!(
    warnings
      .as_array()
      .unwrap()
      .iter()
      .any(|line| names_slow_library(line.as_str().unwrap())),
    "{warnings}"
  );
}

// A gate that always finds its connection broken, this machine its order's last resort, counting what it is asked
// there and here.
#[derive(Default)]
struct AlwaysBroken {
  there: Cell<usize>,
  here: CountedPass,
}

#[derive(Default)]
struct CountedPass(Cell<usize>);

impl Gate for CountedPass {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    self.0.set(self.0.get() + 1);
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }
}

impl Gate for AlwaysBroken {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    self.there.set(self.there.get() + 1);
    GateOutcome {
      broken: true,
      reason: "machine-2 is out of reach".to_owned(),
      ..GateOutcome::default()
    }
  }

  fn build_fallback(&self) -> BuildFallback {
    BuildFallback::NextThenHere
  }

  fn here(&self) -> Option<&dyn Gate> {
    Some(&self.here)
  }
}

#[test]
fn a_gate_of_a_left_out_machine_comes_here_only_once_its_tries_are_spent() {
  let scene = Scene::over_an_outside_tree();
  let hands = Hands::default();
  let gate = AlwaysBroken::default();
  let ask = DeployAsk {
    record: Some(scene.at("data")),
    retry: vec![Duration::ZERO],
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&ask, &gate, &hands, &scene.env()), 0, "{}", said(&hands));
  assert_eq!((gate.there.get(), gate.here.0.get()), (2, 1), "{}", said(&hands));
}

// A gate here that keeps what the sibling tree beside its build tree holds and the heads it is handed.
#[derive(Default)]
struct SeesSibling(RefCell<Option<(String, Vec<String>)>>);

impl Gate for SeesSibling {
  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    let held = std::fs::read_to_string(ask.tree.join("../words/held")).unwrap_or_default();

    *self.0.borrow_mut() = Some((held, ask.heads.to_vec()));
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }
}

#[test]
fn the_gate_here_reads_a_sibling_tree_at_its_committed_head() {
  let scene = Scene::over_an_outside_tree();
  let words = scene.at("words");

  std::fs::create_dir_all(&words).unwrap();
  std::fs::write(words.join("held"), "committed\n").unwrap();
  must(&["init", "-q", "-b", "main"], &words);
  must(&["add", "."], &words);
  must(&["commit", "-q", "-m", "words"], &words);

  let head = must(&["rev-parse", "HEAD"], &words).trim().to_owned();
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  std::fs::write(words.join("held"), "half written\n").unwrap();
  scene.write("testbed.toml", &format!("{declared}\n[test]\nsibling_trees = [\"../words\"]\n"));
  must(&["commit", "-q", "-a", "-m", "sibling"], &scene.source);
  must(&["push", "-q", "origin", "HEAD:main"], &scene.source);

  let gate = SeesSibling::default();
  let hands = Hands::default();
  let code = scene.run_with(&DeployAsk::default(), &gate, &hands, &scene.env());

  assert_eq!(code, 0, "{}", said(&hands));

  let (held, heads) = gate.0.take().expect("the gate was asked");

  assert_eq!(held, "committed\n");
  assert!(heads.contains(&head), "{heads:?}");
}

#[test]
fn a_release_build_that_failed_on_left_state_is_built_once_more_and_goes_live() {
  let scene = Scene::over_an_outside_tree();
  let hands = Hands {
    left_state_builds: Some(Default::default()),
    ..Hands::default()
  };

  assert_eq!(scene.run(&hands), 0, "{}", said(&hands));
  assert_eq!(hands.left_state_builds.as_ref().unwrap().get(), 2);

  let warnings = &scene.events()[0]["detail"]["warnings"];

  assert_eq!(scene.names(), ["deployed"]);
  assert!(
    warnings
      .as_array()
      .unwrap()
      .iter()
      .any(|line| names_left_state(line.as_str().unwrap()) && line.as_str().unwrap().contains("E0786")),
    "{warnings}"
  );
}
