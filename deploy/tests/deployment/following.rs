//! A follow-up (docs/deploy.md, 「Following a source」): the program built from the sources as they stand,
//! deployed only where it differs, told to nobody where it goes live and once where it fails.

use std::path::Path;
use std::time::{Duration, Instant};

use bmo_testbed_deploy::deployment::follow;
use bmo_testbed_deploy::line::{DeployLine, DeployTicket, standing};
use bmo_testbed_deploy::restart_turn::RestartTurn;
use bmo_testbed_deploy::sources::{Class, Heads, Verdict, judge, read_built, write_built};

use super::*;
use crate::stand::PATIENCE;

// The follow commit put onto main as the merge line would put it.
fn pushed(repo: &Repository, head: &str, message: &str, _: &Env) -> Result<String, String> {
  let tree = format!("{head}^{{tree}}");
  let commit = must(&["commit-tree", &tree, "-p", head, "-m", message], &repo.root);

  must(&["push", "--quiet", "origin", &format!("{commit}:main")], &repo.root);
  Ok(commit)
}

// A gate that keeps the range it was asked over.
#[derive(Default)]
struct Ranged(RefCell<Vec<Option<String>>>);

impl Gate for Ranged {
  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    self.0.borrow_mut().push(ask.since.map(str::to_owned));
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }
}

// A service printing its library's word, live, its deployment refused while the file `fails` stands.
fn following() -> Scene {
  let scene = Scene::over_an_outside_tree();
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write("app/src/main.rs", "fn main() {\n  println!(\"{}\", base_lib::word());\n}\n");
  scene.write(
    "testbed.toml",
    &format!(
      "{declared}\n[[deploy.step]]\nid = \"may\"\ncommand = \"test ! -e {}\"\nphase = \"before-flip\"\n",
      scene.at("fails").display()
    ),
  );
  library(&scene, "one", "");
  scene.push("word");
  assert_eq!(scene.run(&Hands::default()), 0);
  scene
}

// The library's word and a comment, committed.
fn library(scene: &Scene, word: &str, comment: &str) -> String {
  let base = scene.at("base/text");

  std::fs::write(
    base.join("src/lib.rs"),
    format!("pub fn word() -> &'static str {{\n  \"{word}\"\n}}\n{comment}"),
  )
  .unwrap();
  must(&["commit", "-qam", word], &base);
  must(&["rev-parse", "HEAD"], &base)
}

fn follow_up(scene: &Scene, gate: &dyn Gate) -> u8 {
  follow_up_asked(scene, gate, DeployAsk::default())
}

fn follow_up_asked(scene: &Scene, gate: &dyn Gate, ask: DeployAsk) -> u8 {
  let env = scene.env();
  let repo = Repository::read(&scene.source).unwrap();
  let places = DeployPlaces::of(&repo, &env).unwrap();
  let ask = DeployAsk {
    follow: true,
    follow_commit: Some(pushed),
    ..ask
  };
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

  runtime.block_on(follow(&repo, &places, &ask, &env, gate, &Hands::default(), &scene.hook()))
}

fn live(scene: &Scene) -> String {
  read_deploy_record(&scene.at("live/deployed.json")).unwrap().commit
}

fn verdict(scene: &Scene) -> Verdict {
  let env = scene.env();
  let repo = Repository::read(&scene.source).unwrap();
  let places = DeployPlaces::of(&repo, &env).unwrap();

  judge(&repo, &places, &env, None, &mut Heads::new()).unwrap().unwrap().verdict
}

#[test]
fn the_same_program_deploys_nothing_and_a_changed_one_goes_live_told_to_nobody() {
  let scene = following();
  let first = live(&scene);
  let release = release_dir(&scene.deploy_dir(), &first);
  let events = scene.names().len();
  let commented = library(&scene, "one", "// a comment\n");
  let gate = Ranged::default();

  assert_eq!(follow_up(&scene, &gate), 0);
  assert_eq!(live(&scene), first);
  assert_eq!(read_built(&release).unwrap().sources[0].same.as_deref(), Some(commented.as_str()));
  assert!(gate.0.borrow().is_empty());
  assert_eq!(scene.names().len(), events);
  assert_eq!(verdict(&scene), Verdict::Nothing);

  let changed = library(&scene, "two", "");

  assert_eq!(follow_up(&scene, &gate), 0);

  let second = live(&scene);
  let built = read_built(&release_dir(&scene.deploy_dir(), &second)).unwrap();

  assert_ne!(second, first);
  assert_eq!(built.sources[0].commit, changed);
  // No file of its own changed, so the gate takes the whole suite.
  assert_eq!(*gate.0.borrow(), [None]);
  assert!(!scene.names()[events..].contains(&"deployed".to_owned()), "{:?}", scene.names());

  // Going back reads the older release's record, and the follow-up taken back is not made again.
  let back = DeployAsk {
    commit: Some(first.clone()),
    no_check: true,
    rollback: Some(DeploymentRollback {
      by: "tester".to_owned(),
      why: "Back".to_owned(),
    }),
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_with(&back, &Passed, &Hands::default(), &scene.env()), 0);
  assert_eq!(live(&scene), first);
  assert_eq!(read_built(&release).unwrap().sources[0].same.as_deref(), Some(commented.as_str()));
  assert_eq!(verdict(&scene), Verdict::Stopped);
}

#[test]
fn a_failed_follow_up_keeps_the_release_live_and_is_told_once() {
  let scene = following();
  let first = live(&scene);
  let events = scene.names().len();

  std::fs::write(scene.at("fails"), "").unwrap();
  library(&scene, "two", "");

  assert_eq!(follow_up(&scene, &Ranged::default()), 1);
  assert_eq!(live(&scene), first);
  assert_eq!(verdict(&scene), Verdict::Stopped);
  assert_eq!(follow_up(&scene, &Ranged::default()), 0);
  assert_eq!(scene.names()[events..].iter().filter(|name| *name == "deploy-failed").count(), 1);
}

// A gate whose machine the connection never holds to.
struct OutOfReach;

impl Gate for OutOfReach {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      broken: true,
      reason: "connection closed".to_owned(),
      ..GateOutcome::default()
    }
  }
}

#[test]
fn a_follow_up_lost_to_its_connection_is_told_once_and_tried_again() {
  let scene = following();
  let first = live(&scene);
  let events = scene.names().len();

  library(&scene, "two", "");

  assert_eq!(follow_up(&scene, &OutOfReach), 1);
  assert_eq!(verdict(&scene), Verdict::Due(Class::Daily));
  assert_eq!(follow_up(&scene, &OutOfReach), 1);
  assert_eq!(scene.names()[events..].iter().filter(|name| *name == "deploy-failed").count(), 1);
  assert_eq!(follow_up(&scene, &Ranged::default()), 0);
  assert_ne!(live(&scene), first);
}

#[test]
fn a_lost_follow_up_of_a_release_with_no_record_is_tried_again() {
  let scene = following();
  let release = release_dir(&scene.deploy_dir(), &live(&scene));

  std::fs::remove_file(release.join("bin/built-sources.json")).unwrap();
  library(&scene, "two", "");

  assert_eq!(follow_up(&scene, &OutOfReach), 1);
  assert_eq!(verdict(&scene), Verdict::Due(Class::Daily));
}

#[test]
fn a_release_with_no_record_of_its_sources_waits_for_the_daily_run() {
  let scene = following();
  let release = release_dir(&scene.deploy_dir(), &live(&scene));

  std::fs::remove_file(release.join("bin/built-sources.json")).unwrap();

  assert_eq!(verdict(&scene), Verdict::Due(Class::Daily));
}

// The tickets waiting for the turn once there are `count` of them.
fn waiting_for(lock: &Path, count: usize) -> Vec<DeployTicket> {
  let given_up = Instant::now() + PATIENCE;

  loop {
    let waiting = standing(lock).waiting;

    if waiting.len() >= count {
      return waiting;
    }

    assert!(Instant::now() < given_up, "no {count} tickets waited for the turn");
    std::thread::sleep(Duration::from_millis(5));
  }
}

#[test]
fn a_follow_up_waiting_for_the_restart_turn_stands_behind_a_deployment_asked_later() {
  let scene = following();
  let turn = RestartTurn {
    poll: Some(Duration::from_millis(5)),
    ..RestartTurn::under(&scene.at("data"))
  };
  let holder = turn.take(&DeployTicket::asked("other", "holder", None), false, &|_| {}).unwrap();

  library(&scene, "two", "");

  let asking = DeployAsk {
    restart: Some(turn.clone()),
    ..DeployAsk::default()
  };

  std::thread::scope(|scope| {
    let turn = &turn;
    let order = scope.spawn(move || {
      waiting_for(&turn.lock, 1);

      let asked = scope.spawn(|| {
        drop(turn.take(&DeployTicket::asked("other", "asked", None), false, &|_| {}));
      });
      let waiting = waiting_for(&turn.lock, 2);

      drop(holder);
      asked.join().unwrap();
      waiting.iter().map(|ticket| ticket.follow).collect::<Vec<_>>()
    });

    assert_eq!(follow_up_asked(&scene, &Ranged::default(), asking), 0);
    assert_eq!(order.join().unwrap(), [false, true]);
  });
}

// A placed gate of one machine that is out of reach, keeping the machine each build asks first, with this
// machine's own seat behind it.
struct PlacedAway {
  first: RefCell<Vec<Option<String>>>,
  here: Passed,
  fallback: BuildFallback,
}

impl Gate for PlacedAway {
  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    self.here.pass(ask)
  }

  fn machines(&self) -> Vec<String> {
    vec!["machine-2".to_owned()]
  }

  fn here(&self) -> Option<&dyn Gate> {
    Some(&self.here)
  }

  fn build_fallback(&self) -> BuildFallback {
    self.fallback
  }

  fn build(&self, ask: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    self.first.borrow_mut().push(ask.first.map(str::to_owned));
    Some(Err(GateFault::Broken("connection closed".to_owned())))
  }
}

#[test]
fn a_follow_up_on_this_machine_s_seat_asks_the_release_s_machine_first() {
  let scene = following();
  let release = release_dir(&scene.deploy_dir(), &live(&scene));
  let mut built = read_built(&release).unwrap();

  built.machine = Some("machine-2".to_owned());
  write_built(&release, &built).unwrap();
  library(&scene, "one", "// a comment\n");

  let line = DeployLine {
    lock: scene.at("data/locks/deploy-line.lock"),
    bound: Duration::from_secs(3600),
    say_every: Duration::from_millis(5),
    poll: Some(Duration::from_millis(5)),
    seats: 2,
    own_seat: true,
  };
  // The placed machine's seat is taken, so the follow-up holds this machine's.
  let _placed = line.take(&DeployTicket::asked("other", "holder", None), &|_| {}).unwrap();
  let gate = PlacedAway {
    first: RefCell::default(),
    here: Passed,
    fallback: BuildFallback::Here,
  };
  let asking = DeployAsk {
    line: Some(line.clone()),
    ..DeployAsk::default()
  };

  assert_eq!(follow_up_asked(&scene, &gate, asking), 0);
  assert_eq!(gate.first.borrow().first(), Some(&Some("machine-2".to_owned())));
  // Built here where that machine is away, and found the same program.
  assert_eq!(verdict(&scene), Verdict::Nothing);
}

// An order leaving this machine out comes here as its last resort, which says nothing of the next build.
#[test]
fn a_release_built_here_as_the_last_resort_asks_the_placed_machines_again() {
  let scene = following();
  let gate = PlacedAway {
    first: RefCell::default(),
    here: Passed,
    fallback: BuildFallback::NextThenHere,
  };

  library(&scene, "one", "// a comment\n");

  assert_eq!(follow_up(&scene, &gate), 0);
  assert!(!gate.first.borrow().is_empty());
}
