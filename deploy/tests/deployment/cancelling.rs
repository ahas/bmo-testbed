//! A deployment cancelled while it waits for its turns, and a cancel asked too late.

use super::*;

// A cancel left for the unit named under the scene's line, as `deploy cancel` leaves it.
fn cancel_left(line: &DeployLine, unit: &str) {
  let left = cancel_waiting(&MarkAsk {
    line: &line.lock,
    unit,
    mark: CancelMark::now("chat", "the batch is held"),
    running: &|_| true,
    recorded: &|_| Ok(false),
  });

  assert!(left.is_ok(), "{left:?}");
}

// "once more as its turns come, before its gate. Reading it, it says on a line who cancelled it and why, lets both
// turns go, writes nothing into its progress record or the testbed's record and exits 2"; "The mark is taken away as
// the deployment ends"
#[test]
fn a_deployment_cancelled_before_its_turns_came_ends_there_with_nothing_laid_down() {
  let scene = Scene::new();
  let line = line_of(&scene, Duration::from_secs(3600));
  let unit = "bmo-deploy-77";
  let gate = Footed::on("cargo: rustc 1.0.0\n");
  let hands = Hands::default();

  cancel_left(&line, unit);

  let ask = DeployAsk {
    unit: Some(unit.to_owned()),
    line: Some(line.clone()),
    ..DeployAsk::default()
  };
  let code = scene.run_with(&ask, &gate, &hands, &scene.env());
  let lines = said(&hands);

  assert_eq!(code, 2, "{lines}");
  assert!(lines.contains("cancelled by chat while it waited: the batch is held"), "{lines}");
  assert_eq!(gate.ran.get(), 0, "{lines}");
  assert!(hands.systemctl.borrow().is_empty(), "{:?}", hands.systemctl.borrow());
  assert!(read_deploy_record(&scene.at("live/deployed.json")).is_none());
  assert!(!scene.at("live/deploy-progress.json").exists());
  assert!(cancel_left_for(&line.lock, unit).is_none(), "the mark is taken away as the run ends");
  // Both turns are let go: the next deployment takes them at once.
  assert!(line.take(&earlier_ticket(), &|_| {}).is_some());
}

// "The deployment reads it at each look while it waits for its deploy root's turn": a deployment waiting behind
// another of its deploy root ends cancelled while that one still holds the turn.
#[test]
fn a_deployment_cancelled_while_it_waits_for_its_deploy_roots_turn_ends_without_the_turn() {
  let scene = Scene::new();
  let line = line_of(&scene, Duration::from_secs(3600));
  let unit = "bmo-deploy-78";
  let repo = Repository::read(&scene.source).unwrap();
  let root = RootTurn {
    poll: Some(Duration::from_millis(5)),
    ..RootTurn::under(&DeployPlaces::of(&repo, &scene.env()).unwrap().deploy_root)
  };
  let held = root.take(&earlier_ticket(), &|_| {}).unwrap();

  cancel_left(&line, unit);

  let ask = DeployAsk {
    unit: Some(unit.to_owned()),
    line: Some(line),
    root_poll: Some(Duration::from_millis(5)),
    ..DeployAsk::default()
  };
  let hands = Hands::default();
  let code = scene.run_with(&ask, &Told(true), &hands, &scene.env());
  let lines = said(&hands);

  drop(held);

  assert_eq!(code, 2, "{lines}");
  assert!(lines.contains(words_of(&DEPLOY.run.cancelled)), "{lines}");
  assert!(read_deploy_record(&scene.at("live/deployed.json")).is_none());
}

// "The cancel and the deployment's last look are made under the cancel lock ... a deployment that read none is marked
// as passed, so a cancel asked once it has looked for the last time is refused rather than said done"
#[test]
fn a_cancel_asked_after_the_deployments_last_look_is_refused_and_never_left_unread() {
  let scene = Scene::new();
  let line = line_of(&scene, Duration::from_secs(3600));
  let unit = "bmo-deploy-79";
  let (gate, at_gate, release) = held_gate();
  let ask = DeployAsk {
    unit: Some(unit.to_owned()),
    line: Some(line.clone()),
    ..DeployAsk::default()
  };
  let scene = &scene;
  let line = &line;

  let (code, refused) = std::thread::scope(|scope| {
    let deploying = scope.spawn(move || scene.run_with(&ask, &gate, &Hands::default(), &scene.env()));

    at_gate.recv_timeout(Duration::from_secs(60)).expect("the deployment reaches its gate");

    let refused = cancel_waiting(&MarkAsk {
      line: &line.lock,
      unit,
      mark: CancelMark::now("chat", "the batch is held"),
      running: &|_| true,
      recorded: &|_| Ok(false),
    });

    let _ = release.send(());
    (deploying.join().unwrap(), refused)
  });

  assert_eq!(refused, Err(DEPLOY.run.cancel_past.replace("{unit}", unit)));
  assert!(cancel_left_for(&line.lock, unit).is_none(), "no cancel is left that nobody reads");
  assert_eq!(code, 0, "the deployment ran on to its own end and went live");
  assert!(passed_by(&line.lock, unit).is_none(), "the passed mark is taken away as it ends");
}

// A deployment of the scene's repository at `commit` waiting for its deploy root's turn in `unit`, its ticket stood
// for this test's own process so the queue reads it as living, and named to stand behind every ticket stood now, so
// the deployment under test takes the turn ahead of it as it would of one asked after it.
fn waiting_for_the_root(scene: &Scene, commit: &str, unit: &str) {
  let repo = Repository::read(&scene.source).unwrap();
  let root = RootTurn::under(&DeployPlaces::of(&repo, &scene.env()).unwrap().deploy_root);
  let ticket = DeployTicket::asked(&repo.name(), commit, Some(unit));
  let queue = root.lock.with_file_name("deploy-run.lock.queue");

  std::fs::create_dir_all(&queue).unwrap();
  std::fs::write(
    queue.join(format!("{}-000001-{}", "9".repeat(15), std::process::id())),
    format!("{}\n", ticket.written()),
  )
  .unwrap();
}

// "A deployment whose turn comes lays down the newest commit asked for behind it": one a cancel marked is passed over,
// and one taken is marked as carried by the deployment that took it, so a cancel of it is refused
#[test]
fn a_waiting_commit_a_cancel_marked_is_not_taken_and_one_taken_can_no_longer_be_cancelled() {
  for cancelled in [true, false] {
    let scene = Scene::new();

    assert_eq!(scene.run(&Hands::default()), 0);
    scene.declare("v2", "true");

    let earlier = scene.push("second");

    scene.declare("v3", "true");

    let later = scene.push("third");
    let line = line_of(&scene, Duration::from_secs(3600));
    let waiting = "bmo-deploy-later";

    waiting_for_the_root(&scene, &later, waiting);

    if cancelled {
      cancel_left(&line, waiting);
    }

    let ask = DeployAsk {
      commit: Some(earlier.clone()),
      unit: Some("bmo-deploy-taker".to_owned()),
      line: Some(line.clone()),
      ..DeployAsk::default()
    };
    let hands = Hands::default();
    let code = scene.run_with(&ask, &Told(true), &hands, &scene.env());
    let lines = said(&hands);
    let log = std::fs::read_to_string(scene.at("live/deployed.log")).unwrap();
    let laid: Vec<&str> = log.lines().filter_map(|line| line.split_whitespace().nth(1)).collect();

    assert_eq!(code, 0, "{lines}");

    if cancelled {
      assert!(!lines.contains(words_of(&DEPLOY.run.joined)), "{lines}");
      assert_eq!(laid.last().copied(), Some(earlier.as_str()), "{log}");
    } else {
      assert!(lines.contains(words_of(&DEPLOY.run.joined)), "{lines}");
      assert_eq!(laid.last().copied(), Some(later.as_str()), "{log}");
      assert_eq!(passed_by(&line.lock, waiting).as_deref(), Some("bmo-deploy-taker"));

      let refused = cancel_waiting(&MarkAsk {
        line: &line.lock,
        unit: waiting,
        mark: CancelMark::now("chat", "the batch is held"),
        running: &|_| true,
        recorded: &|_| Ok(false),
      });

      assert_eq!(
        refused,
        Err(fill_marks(&DEPLOY.run.cancel_carried, &[("unit", waiting), ("by", "bmo-deploy-taker")]))
      );
    }
  }
}
