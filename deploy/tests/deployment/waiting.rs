//! A deployment that waits in the line or behind one of its repository: going live once its turn comes, and laying
//! down the later commit asked for meanwhile.

use super::*;

// "Every deployment stands in the machine's one deployment line ... the unit waits its turn in the line and ends
// with its own outcome"; "While it waits it says so"; "A deployment waiting there has written nothing into its
// progress record"
#[test]
fn a_deployment_that_must_wait_in_the_line_ends_live_once_its_turn_comes() {
  let scene = Scene::new();
  let line = line_of(&scene, Duration::from_secs(3600));
  let held = line.take(&earlier_ticket(), &|_| {}).unwrap();
  let (told, heard) = std::sync::mpsc::channel();
  let ask = DeployAsk {
    line: Some(line),
    ..DeployAsk::default()
  };

  let ((code, lines), waiting, unwritten) = std::thread::scope(|scope| {
    let deploying = scope.spawn(|| {
      let hands = Hands {
        told: Some(told),
        ..Hands::default()
      };
      let code = scene.run_with(&ask, &Told(true), &hands, &scene.env());

      (code, said(&hands))
    });
    // Its turn is let go once it has said it waits behind the holder, or once a minute has gone without it.
    let given_up = Instant::now() + Duration::from_secs(60);
    let waiting =
      std::iter::from_fn(|| heard.recv_timeout(given_up.saturating_duration_since(Instant::now())).ok())
        .find(|line| line.contains("waiting for the deployment line"));
    let unwritten = !scene.at("live/deploy-progress.json").exists();

    drop(held);
    (deploying.join().unwrap(), waiting, unwritten)
  });
  let waiting = waiting.expect("the deployment says it waits");

  assert!(waiting.contains("held by an earlier deployment"), "{waiting}");
  assert!(unwritten, "nothing is written while it waits: {lines}");
  assert_eq!(code, 0, "{lines}");
  assert!(scene.deploy_dir().exists(), "{lines}");
}

// "The deploy verb's `--first <why>` marks it"; "The deployment says both on a line once it is marked": the
// mark the run is asked with stands its ticket first and is said with who and why.
#[test]
fn a_deployment_asked_first_says_who_marked_it_and_why_and_ends_live() {
  let scene = Scene::new();
  let hands = Hands::default();
  let ask = DeployAsk {
    line: Some(line_of(&scene, Duration::from_secs(3600))),
    first: Some(FirstMark::now("ops", "the paint fix is urgent")),
    ..DeployAsk::default()
  };
  let code = scene.run_with(&ask, &Told(true), &hands, &scene.env());
  let marked = fill_marks(&DEPLOY.run.first_marked, &[("by", "ops"), ("why", "the paint fix is urgent")]);

  assert_eq!(code, 0, "{}", said(&hands));
  assert!(said(&hands).contains(&marked), "{marked}\n{}", said(&hands));
}

// "Once it has waited the policy's minutes ... it says so on a line naming the holder and goes on beside it,
// outside the line"
#[test]
fn a_deployment_whose_wait_in_the_line_passes_its_bound_goes_on_beside_the_holder_and_ends_live() {
  let scene = Scene::new();
  let hands = Hands::default();
  let line = line_of(&scene, Duration::ZERO);
  let _held = line.take(&earlier_ticket(), &|_| {}).unwrap();
  let ask = DeployAsk {
    line: Some(line),
    ..DeployAsk::default()
  };
  let code = scene.run_with(&ask, &Told(true), &hands, &scene.env());
  let passed = fill_marks(&DEPLOY.run.line_bound, &[("minutes", "0"), ("holder", "an earlier deployment")]);

  assert_eq!(code, 0, "{}", said(&hands));
  assert!(said(&hands).contains(&passed), "{passed}\n{}", said(&hands));
  assert!(scene.deploy_dir().exists(), "{}", said(&hands));
}

// The first line out of the channel given holding one of the words given, waiting until the moment given; none
// where the channel closes or the moment passes first.
fn heard_until(
  heard: &std::sync::mpsc::Receiver<String>,
  words: &[&str],
  until: Instant,
) -> Option<String> {
  std::iter::from_fn(|| heard.recv_timeout(until.saturating_duration_since(Instant::now())).ok())
    .find(|line| words.iter().any(|word| line.contains(word)))
}

// "One deployment of a deploy root runs at a time ... waits there until that one has ended, however long that
// takes"; "While it waits it says so, at once ... naming the deployment it waits behind"
#[test]
fn a_deployment_asked_while_one_of_its_repository_stands_under_way_waits_for_it_and_both_go_live() {
  let scene = Scene::new();

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.write("note", "second");
  let earlier = scene.push("second");
  let ask = DeployAsk {
    root_poll: Some(Duration::from_millis(5)),
    ..DeployAsk::default()
  };
  let (gate, has_begun, let_go) = held_gate();
  let (told_later, heard_later) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let (scene, ask) = (&scene, &ask);

  let (later, (earlier_code, earlier_said), (later_code, later_said)) = std::thread::scope(|scope| {
    let deploying_earlier = scope.spawn(move || {
      let hands = Hands::default();

      (scene.run_paused_through(ask, &gate, &hands), said(&hands))
    });

    // The earlier deployment holds its deploy root's turn from its gate until its build ends.
    has_begun
      .recv_timeout(Duration::from_secs(60))
      .expect("the earlier deployment's gate began");
    scene.declare("v3", "true");

    let later = scene.push("third");
    let deploying_later = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_later),
        ..Hands::default()
      };

      (scene.run_paused_through(ask, &Told(true), &hands), said(&hands))
    });

    // The later waits behind the earlier until the earlier's gate is let go.
    heard_until(&heard_later, &[words_of(&DEPLOY.run.root_waiting)], given_up);
    let_go.send(()).unwrap();

    (later, deploying_earlier.join().unwrap(), deploying_later.join().unwrap())
  });
  let log = std::fs::read_to_string(scene.at("live/deployed.log")).unwrap();
  let laid: Vec<&str> = log.lines().filter_map(|line| line.split_whitespace().nth(1)).collect();

  assert_eq!(earlier_code, 0, "{earlier_said}");
  assert_eq!(later_code, 0, "{later_said}");
  assert!(
    later_said
      .lines()
      .any(|line| line.contains(words_of(&DEPLOY.run.root_waiting)) && line.contains(&short(&earlier))),
    "{later_said}"
  );
  assert_eq!(laid[laid.len() - 2..], [earlier.as_str(), later.as_str()], "{log}");
}

// "A deployment whose turn comes lays down the newest commit asked for behind it ... the repository is checked,
// built and restarted once for all of them, and each deployment it took the commit of ends at its own turn on the
// commit already live"
#[test]
fn a_deployment_whose_turn_comes_lays_down_the_commit_a_waiting_one_asks_for_that_carries_its_own() {
  let scene = Scene::new();

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "true");

  let earlier = scene.push("second");

  scene.declare("v3", "true");

  let later = scene.push("third");
  let repo = Repository::read(&scene.source).unwrap();
  let root = RootTurn {
    poll: Some(Duration::from_millis(5)),
    ..RootTurn::under(&DeployPlaces::of(&repo, &scene.env()).unwrap().deploy_root)
  };
  let held = root.take(&earlier_ticket(), &|_| {});
  let asking = |commit: &str| DeployAsk {
    commit: Some(commit.to_owned()),
    root_poll: Some(Duration::from_millis(5)),
    ..DeployAsk::default()
  };
  let (ask_earlier, ask_later) = (asking(&earlier), asking(&later));
  let (told_earlier, heard_earlier) = std::sync::mpsc::channel();
  let (told_later, heard_later) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let scene = &scene;

  let ((earlier_code, earlier_said), (later_code, later_said)) = std::thread::scope(|scope| {
    let deploying_earlier = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_earlier),
        ..Hands::default()
      };

      (scene.run_with(&ask_earlier, &Told(true), &hands, &scene.env()), said(&hands))
    });

    heard_until(&heard_earlier, &[words_of(&DEPLOY.run.root_waiting)], given_up);

    let deploying_later = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_later),
        ..Hands::default()
      };

      (scene.run_with(&ask_later, &Told(true), &hands, &scene.env()), said(&hands))
    });

    // The turn is let go once both wait for it, the earlier one first.
    heard_until(&heard_later, &[words_of(&DEPLOY.run.root_waiting)], given_up);
    drop(held);

    (deploying_earlier.join().unwrap(), deploying_later.join().unwrap())
  });
  let log = std::fs::read_to_string(scene.at("live/deployed.log")).unwrap();
  let laid: Vec<&str> = log.lines().filter_map(|line| line.split_whitespace().nth(1)).collect();

  assert_eq!(earlier_code, 0, "{earlier_said}");
  assert_eq!(later_code, 0, "{later_said}");
  assert!(earlier_said.contains(words_of(&DEPLOY.run.joined)), "{earlier_said}");
  assert!(later_said.contains(words_of(&DEPLOY.run.unchanged)), "{later_said}");
  // One release: the later commit alone was laid down after the first deploy.
  assert_eq!(laid.last().copied(), Some(later.as_str()), "{log}");
  assert!(!laid.contains(&earlier.as_str()), "{log}");
}

// "The line's turn may come long after the root's": a deployment that took its deploy root's turn at once and then
// waited in the machine's line lays down the commit asked for behind it meanwhile, once its line turn comes.
#[test]
fn a_deployment_waiting_in_the_line_lays_down_the_commit_asked_for_behind_it_meanwhile() {
  let scene = Scene::new();

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "true");

  let earlier = scene.push("second");

  scene.declare("v3", "true");

  let later = scene.push("third");
  let line = line_of(&scene, Duration::from_secs(3600));
  let held = line.take(&earlier_ticket(), &|_| {}).unwrap();
  let asking = |commit: &str| DeployAsk {
    commit: Some(commit.to_owned()),
    root_poll: Some(Duration::from_millis(5)),
    line: Some(line_of(&scene, Duration::from_secs(3600))),
    ..DeployAsk::default()
  };
  let (ask_earlier, ask_later) = (asking(&earlier), asking(&later));
  let (told_earlier, heard_earlier) = std::sync::mpsc::channel();
  let (told_later, heard_later) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let scene = &scene;

  let ((earlier_code, earlier_said), (later_code, later_said)) = std::thread::scope(|scope| {
    let deploying_earlier = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_earlier),
        ..Hands::default()
      };

      (scene.run_with(&ask_earlier, &Told(true), &hands, &scene.env()), said(&hands))
    });

    // The earlier one holds its deploy root's turn and waits in the line.
    heard_until(&heard_earlier, &[words_of(&DEPLOY.run.line_waiting)], given_up);

    let deploying_later = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_later),
        ..Hands::default()
      };

      (scene.run_with(&ask_later, &Told(true), &hands, &scene.env()), said(&hands))
    });

    heard_until(&heard_later, &[words_of(&DEPLOY.run.root_waiting)], given_up);
    drop(held);

    (deploying_earlier.join().unwrap(), deploying_later.join().unwrap())
  });
  let log = std::fs::read_to_string(scene.at("live/deployed.log")).unwrap();
  let laid: Vec<&str> = log.lines().filter_map(|line| line.split_whitespace().nth(1)).collect();

  assert_eq!(earlier_code, 0, "{earlier_said}");
  assert_eq!(later_code, 0, "{later_said}");
  assert!(earlier_said.contains(words_of(&DEPLOY.run.joined)), "{earlier_said}");
  assert!(later_said.contains(words_of(&DEPLOY.run.unchanged)), "{later_said}");
  assert_eq!(laid.last().copied(), Some(later.as_str()), "{log}");
  assert!(!laid.contains(&earlier.as_str()), "{log}");
}

// "A later commit asked while a deployment of the repository waits joins it": the call leaves the commit for the
// waiting deployment, which lays it down in place of its own once its turn comes, the line holding one deployment
// of the repository throughout.
#[test]
fn a_later_commit_left_for_a_waiting_deployment_is_laid_down_in_its_place() {
  let scene = Scene::new();

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "true");

  let earlier = scene.push("second");

  scene.declare("v3", "true");

  let later = scene.push("third");
  let line = line_of(&scene, Duration::from_secs(3600));
  let held = line.take(&earlier_ticket(), &|_| {}).unwrap();
  let unit = "bmo-deploy-1795000000000";
  let ask = DeployAsk {
    commit: Some(earlier.clone()),
    unit: Some(unit.to_owned()),
    root_poll: Some(Duration::from_millis(5)),
    line: Some(line_of(&scene, Duration::from_secs(3600))),
    ..DeployAsk::default()
  };
  let repo = Repository::read(&scene.source).unwrap();
  let turn = RootTurn::under(&DeployPlaces::of(&repo, &scene.env()).unwrap().deploy_root).lock;
  let (told, heard) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let scene = &scene;

  let (code, lines) = std::thread::scope(|scope| {
    let deploying = scope.spawn(|| {
      let hands = Hands {
        told: Some(told),
        ..Hands::default()
      };

      (scene.run_with(&ask, &Told(true), &hands, &scene.env()), said(&hands))
    });

    heard_until(&heard, &[words_of(&DEPLOY.run.line_waiting)], given_up);

    let carries = |later: &str, earlier: &str| {
      std::process::Command::new("git")
        .args(["merge-base", "--is-ancestor", earlier, later])
        .current_dir(&scene.source)
        .status()
        .is_ok_and(|status| status.success())
    };
    let waiting =
      bmo_testbed_deploy::again::waiting_behind(&turn, &line.lock, &repo.name(), &later, &carries);

    assert_eq!(waiting.and_then(|ticket| ticket.unit).as_deref(), Some(unit));
    assert!(bmo_testbed_deploy::line::leave_later(&turn, unit, &later));
    drop(held);

    deploying.join().unwrap()
  });
  let log = std::fs::read_to_string(scene.at("live/deployed.log")).unwrap();
  let laid: Vec<&str> = log.lines().filter_map(|line| line.split_whitespace().nth(1)).collect();

  assert_eq!(code, 0, "{lines}");
  assert!(lines.contains(words_of(&DEPLOY.run.joined)), "{lines}");
  assert_eq!(laid.last().copied(), Some(later.as_str()), "{log}");
  assert!(!laid.contains(&earlier.as_str()), "{log}");
  assert!(
    bmo_testbed_deploy::line::later_left(&turn, unit).is_none(),
    "the mark is taken away as the run ends"
  );
}

// "A deployment whose commit went live while it waited ends there": a deployment waiting for its deploy root's turn
// whose commit the live one carries ends without the turn, while another holds it still.
#[test]
fn a_deployment_whose_commit_the_live_one_carries_ends_while_it_waits() {
  let scene = Scene::new();

  scene.declare("v2", "true");

  let earlier = scene.push("second");

  scene.declare("v3", "true");

  let later = scene.push("third");
  let latest = DeployAsk {
    commit: Some(later.clone()),
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&latest, &Told(true), &Hands::default(), &scene.env()), 0);

  let repo = Repository::read(&scene.source).unwrap();
  let root = RootTurn {
    poll: Some(Duration::from_millis(5)),
    ..RootTurn::under(&DeployPlaces::of(&repo, &scene.env()).unwrap().deploy_root)
  };
  let held = root.take(&earlier_ticket(), &|_| {}).unwrap();
  let ask = DeployAsk {
    commit: Some(earlier.clone()),
    root_poll: Some(Duration::from_millis(5)),
    ..DeployAsk::default()
  };
  let (told, heard) = std::sync::mpsc::channel();
  let scene = &scene;

  let (code, lines) = std::thread::scope(|scope| {
    let deploying = scope.spawn(move || {
      let hands = Hands {
        told: Some(told),
        ..Hands::default()
      };

      (scene.run_with(&ask, &Told(true), &hands, &scene.env()), said(&hands))
    });

    // It ends while the turn is still held: nothing is let go for it.
    heard_until(&heard, &[words_of(&DEPLOY.run.unchanged)], Instant::now() + Duration::from_secs(60));

    let ended = deploying.join().unwrap();

    drop(held);
    ended
  });
  let log = std::fs::read_to_string(scene.at("live/deployed.log")).unwrap();
  let laid: Vec<&str> = log.lines().filter_map(|line| line.split_whitespace().nth(1)).collect();

  assert_eq!(code, 0, "{lines}");
  assert!(lines.contains(words_of(&DEPLOY.run.unchanged)), "{lines}");
  assert!(!laid.contains(&earlier.as_str()), "{log}");
}

impl Scene {
  // A deployment of the commit given that failed in its gate, written into the scene's record as ending now.
  fn failed_in_gate(&self, commit: &str) {
    let repo = Repository::read(&self.source).unwrap();
    let now = bmo_testbed_core::queue::now_ms();
    let failed = Deployment {
      id: 0,
      repository_name: Some(repo.name()),
      unit_name: Some("bmo-deploy-1".to_owned()),
      pid: 1,
      commit: Some(commit.to_owned()),
      state: DeploymentState::Failed,
      plan: vec![],
      stages: vec![],
      steps: vec![],
      rolled_back: false,
      stopped_for: Some(StopCode::Check),
      reason: Some("the suite failed: a.test.ts".to_owned()),
      started_at: now,
      ended_at: Some(now),
      rollback: None,
      contained_in: None,
    };

    Record::open(&self.at("testbed-data")).unwrap().write_deployment(&failed).unwrap();
  }

  // The deploy root's turn of the scene's repository, looked at every few milliseconds.
  fn root_turn(&self) -> RootTurn {
    let repo = Repository::read(&self.source).unwrap();

    RootTurn {
      poll: Some(Duration::from_millis(5)),
      ..RootTurn::under(&DeployPlaces::of(&repo, &self.env()).unwrap().deploy_root)
    }
  }

  // The commits laid down, in the order they went live.
  fn laid(&self) -> Vec<String> {
    let log = std::fs::read_to_string(self.at("live/deployed.log")).unwrap();

    log
      .lines()
      .filter_map(|line| line.split_whitespace().nth(1))
      .map(str::to_owned)
      .collect()
  }
}

// An ask of the commit given against the scene's record, its deploy root's turn looked at every few milliseconds.
fn asked_of(scene: &Scene, commit: &str) -> DeployAsk {
  DeployAsk {
    commit: Some(commit.to_owned()),
    record: Some(scene.at("testbed-data")),
    root_poll: Some(Duration::from_millis(5)),
    ..DeployAsk::default()
  }
}

// "A waiting commit whose newest ended deployment in the testbed's record failed in its gate is not taken ... its
// own deployment answers for it at its own turn"
#[test]
fn a_deployment_whose_turn_comes_does_not_take_a_waiting_commit_whose_gate_failed() {
  let scene = Scene::new();

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "true");

  let earlier = scene.push("second");

  scene.declare("v3", "true");

  let later = scene.push("third");

  scene.failed_in_gate(&later);

  let held = scene.root_turn().take(&earlier_ticket(), &|_| {});
  let (ask_earlier, ask_later) = (asked_of(&scene, &earlier), asked_of(&scene, &later));
  let (told_earlier, heard_earlier) = std::sync::mpsc::channel();
  let (told_later, heard_later) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let scene = &scene;

  let ((earlier_code, earlier_said), (later_code, later_said)) = std::thread::scope(|scope| {
    let deploying_earlier = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_earlier),
        ..Hands::default()
      };

      (scene.run_with(&ask_earlier, &Told(true), &hands, &scene.env()), said(&hands))
    });

    heard_until(&heard_earlier, &[words_of(&DEPLOY.run.root_waiting)], given_up);

    let deploying_later = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_later),
        ..Hands::default()
      };

      (scene.run_with(&ask_later, &Told(true), &hands, &scene.env()), said(&hands))
    });

    heard_until(&heard_later, &[words_of(&DEPLOY.run.root_waiting)], given_up);
    drop(held);

    (deploying_earlier.join().unwrap(), deploying_later.join().unwrap())
  });
  let laid = scene.laid();

  assert_eq!(earlier_code, 0, "{earlier_said}");
  assert_eq!(later_code, 0, "{later_said}");
  assert!(!earlier_said.contains(words_of(&DEPLOY.run.joined)), "{earlier_said}");
  assert_eq!(laid[laid.len() - 2..], [earlier.as_str(), later.as_str()]);
}

// A waiting commit outside main is not taken, though a person's word lets it go live at its own turn.
#[test]
fn a_deployment_whose_turn_comes_does_not_take_a_waiting_commit_outside_main() {
  let scene = Scene::new();

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "true");

  let earlier = scene.push("second");

  scene.declare("v3", "true");

  let later = off_main(&scene, "unmerged work", Some("work/1"));
  let held = scene.root_turn().take(&earlier_ticket(), &|_| {});
  let ask_earlier = asked_of(&scene, &earlier);
  let ask_later = DeployAsk {
    local_commit: true,
    ..asked_of(&scene, &later)
  };
  let (told_earlier, heard_earlier) = std::sync::mpsc::channel();
  let (told_later, heard_later) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let scene = &scene;

  let ((earlier_code, earlier_said), (later_code, later_said)) = std::thread::scope(|scope| {
    let deploying_earlier = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_earlier),
        ..Hands::default()
      };

      (scene.run_with(&ask_earlier, &Told(true), &hands, &scene.env()), said(&hands))
    });

    heard_until(&heard_earlier, &[words_of(&DEPLOY.run.root_waiting)], given_up);

    let deploying_later = scope.spawn(move || {
      let hands = Hands {
        told: Some(told_later),
        ..Hands::default()
      };

      (scene.run_with(&ask_later, &Told(true), &hands, &scene.env()), said(&hands))
    });

    heard_until(&heard_later, &[words_of(&DEPLOY.run.root_waiting)], given_up);
    drop(held);

    (deploying_earlier.join().unwrap(), deploying_later.join().unwrap())
  });
  let laid = scene.laid();

  assert_eq!(earlier_code, 0, "{earlier_said}");
  assert_eq!(later_code, 0, "{later_said}");
  assert!(!earlier_said.contains(words_of(&DEPLOY.run.joined)), "{earlier_said}");
  assert_eq!(laid[laid.len() - 2..], [earlier.as_str(), later.as_str()]);
}

// "A commit whose gate failed while the deployment waited ends it at its turn ... it refuses with 2, naming that
// deployment"
#[test]
fn a_deployment_whose_commit_failed_in_its_gate_while_it_waited_ends_refused_before_its_gate() {
  let scene = Scene::new();

  assert_eq!(scene.run(&Hands::default()), 0);

  scene.declare("v2", "true");

  let commit = scene.push("second");
  let held = scene.root_turn().take(&earlier_ticket(), &|_| {});
  let ask = asked_of(&scene, &commit);
  let (told, heard) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let scene = &scene;

  let (code, lines) = std::thread::scope(|scope| {
    let deploying = scope.spawn(move || {
      let hands = Hands {
        told: Some(told),
        ..Hands::default()
      };

      (scene.run_with(&ask, &Told(true), &hands, &scene.env()), said(&hands))
    });

    heard_until(&heard, &[words_of(&DEPLOY.run.root_waiting)], given_up);
    scene.failed_in_gate(&commit);
    drop(held);
    deploying.join().unwrap()
  });

  assert_eq!(code, 2, "{lines}");
  assert!(lines.contains(words_of(&DEPLOY.run.failed_waiting)), "{lines}");
  assert!(lines.contains("bmo-deploy-1"), "{lines}");
  assert!(!scene.laid().contains(&commit), "{lines}");
}

// "Once it has picked its commit, a deployment reads its repository through the repository's primary checkout":
// a job's checkout removed while its own deployment runs its gate, and another's removed while its deployment
// waits behind that one for its deploy root's turn, leave both to go live in turn.
#[test]
fn two_deployments_of_one_repository_asked_back_to_back_from_checkouts_removed_meanwhile_both_go_live() {
  let scene = Scene::new();
  let first_job = scene.job_checkout("job-1");
  let earlier = must(&["rev-parse", "HEAD"], &first_job);

  scene.declare("v2", "true");

  let later = scene.push("second");
  let second_job = scene.job_checkout("job-2");
  let ask = DeployAsk {
    root_poll: Some(Duration::from_millis(5)),
    ..DeployAsk::default()
  };
  let (gate, has_begun, go) = held_gate();
  let (told, heard) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let (scene, ask, gate) = (&scene, &ask, &gate);
  let (first, second) = (&first_job, &second_job);

  let ((earlier_code, earlier_said), (later_code, later_said)) = std::thread::scope(|scope| {
    let deploying_earlier = scope.spawn(move || {
      let hands = Hands::default();

      (scene.run_from(first, ask, gate, &hands), said(&hands))
    });

    let _ = has_begun.recv_timeout(given_up.saturating_duration_since(Instant::now()));

    let deploying_later = scope.spawn(move || {
      let hands = Hands {
        told: Some(told),
        ..Hands::default()
      };

      (scene.run_from(second, ask, &Told(true), &hands), said(&hands))
    });

    heard_until(&heard, &[words_of(&DEPLOY.run.root_waiting)], given_up);

    for job in [first, second] {
      must(&["worktree", "remove", "--force", &job.to_string_lossy()], &scene.source);
    }

    drop(go);
    (deploying_earlier.join().unwrap(), deploying_later.join().unwrap())
  });
  let log = std::fs::read_to_string(scene.at("live/deployed.log")).unwrap();
  let laid: Vec<&str> = log.lines().filter_map(|line| line.split_whitespace().nth(1)).collect();

  assert_eq!(earlier_code, 0, "{earlier_said}");
  assert_eq!(later_code, 0, "{later_said}");
  assert!(later_said.contains(words_of(&DEPLOY.run.root_waiting)), "{later_said}");
  assert_eq!(laid, [earlier.as_str(), later.as_str()], "{log}");
}

// A deployment asked from a job's checkout waits in the line behind another repository's deployment while that
// checkout is removed, and goes live once its turn comes.
#[test]
fn a_deployment_behind_another_repositorys_in_the_line_goes_live_with_its_checkout_removed_meanwhile() {
  let scene = Scene::new();
  let other = Scene::new();
  let job = scene.job_checkout("job");
  let line = line_of(&scene, Duration::from_secs(3600));
  let (gate, has_begun, go) = held_gate();
  let (told, heard) = std::sync::mpsc::channel();
  let given_up = Instant::now() + Duration::from_secs(60);
  let ask = DeployAsk {
    line: Some(line),
    ..DeployAsk::default()
  };
  let (scene, other, ask, gate, job) = (&scene, &other, &ask, &gate, &job);

  let ((other_code, other_said), (code, lines)) = std::thread::scope(|scope| {
    let deploying_other = scope.spawn(move || {
      let hands = Hands::default();

      (other.run_from(&other.source, ask, gate, &hands), said(&hands))
    });

    let _ = has_begun.recv_timeout(given_up.saturating_duration_since(Instant::now()));

    let deploying = scope.spawn(move || {
      let hands = Hands {
        told: Some(told),
        ..Hands::default()
      };

      (scene.run_from(job, ask, &Told(true), &hands), said(&hands))
    });

    heard_until(&heard, &[words_of(&DEPLOY.run.line_waiting)], given_up);
    must(&["worktree", "remove", "--force", &job.to_string_lossy()], &scene.source);
    drop(go);
    (deploying_other.join().unwrap(), deploying.join().unwrap())
  });

  assert_eq!(other_code, 0, "{other_said}");
  assert_eq!(code, 0, "{lines}");
  assert!(lines.contains(words_of(&DEPLOY.run.line_waiting)), "{lines}");
  assert!(
    lines.contains(&fill_marks(&DEPLOY.run.primary, &[("checkout", &scene.source.to_string_lossy())])),
    "{lines}"
  );
  assert!(scene.deploy_dir().exists(), "{lines}");
}

// "A deployment is under way where ... the testbed's record holds it for the repository without an end, and its
// process lives"
#[test]
fn a_release_the_testbeds_record_holds_under_way_outlasts_a_later_deployments_prune() {
  let scene = Scene::new();
  let first = must(&["rev-parse", "HEAD"], &scene.source);
  let ask = DeployAsk {
    record: Some(scene.at("testbed-data")),
    ..DeployAsk::default()
  };
  let deploy = |version: &str| {
    let hands = Hands::default();

    scene.declare(version, "true");
    scene.push(version);
    assert_eq!(scene.run_with(&ask, &Told(true), &hands, &scene.env()), 0, "{}", said(&hands));
  };

  assert_eq!(scene.run_with(&ask, &Told(true), &Hands::default(), &scene.env()), 0);
  deploy("v2");
  Record::open(&scene.at("testbed-data"))
    .unwrap()
    .write_deployment(&Deployment {
      id: 0,
      repository_name: Some("sample".to_owned()),
      unit_name: None,
      pid: i64::from(std::process::id()),
      commit: Some(first.clone()),
      state: DeploymentState::Running,
      plan: Vec::new(),
      stages: Vec::new(),
      steps: Vec::new(),
      rolled_back: false,
      stopped_for: None,
      reason: None,
      started_at: Machine.now_ms(),
      ended_at: None,
      rollback: None,
      contained_in: None,
    })
    .unwrap();
  deploy("v3");

  assert!(release_dir(&scene.deploy_dir(), &first).exists());
}
