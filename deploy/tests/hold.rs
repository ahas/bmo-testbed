//! Which holds keep a deployment and when the wait ends (docs/deploy.md, 「A deployment that waits on a hold」),
//! over live releases made by hand.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_client::{DeploymentHold, DeploymentUrgent};
use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::hold::{HoldPace, HoldTeller, HoldWatch};
use bmo_testbed_deploy::line::FirstMark;

// Holds after its first `times` asks no longer; each ask is counted in `asked`.
const TWICE: &str = "echo x >> asked; test $(wc -l < asked) -gt 2 || { echo busy; exit 1; }";

#[derive(Default)]
struct Heard {
  said: RefCell<Vec<String>>,
  warned: RefCell<Vec<String>>,
  held: RefCell<Vec<Vec<DeploymentHold>>>,
  now: Cell<i64>,
}

impl HoldTeller for Heard {
  fn say(&self, line: &str) {
    self.said.borrow_mut().push(line.to_owned());
  }

  fn warn(&self, line: String) {
    self.warned.borrow_mut().push(line);
  }

  fn held(&self, holds: &[DeploymentHold]) {
    self.held.borrow_mut().push(holds.to_vec());
  }

  fn urgent_mark(&self) -> Option<FirstMark> {
    None
  }

  fn made_urgent(&self, _: &DeploymentUrgent) {}

  fn now_ms(&self) -> i64 {
    self.now.set(self.now.get() + 1);
    self.now.get()
  }

  fn unit(&self) -> Option<&str> {
    None
  }
}

// A checkout of each name, its live release declaring the tables given.
struct Machine {
  dir: tempfile::TempDir,
  checkouts: Vec<PathBuf>,
}

impl Machine {
  fn new(repositories: &[(&str, &str)]) -> Self {
    let dir = tempfile::tempdir().unwrap();
    let checkouts = repositories
      .iter()
      .map(|(name, tables)| {
        let checkout = dir.path().join(name);
        let live = dir.path().join(format!("{name}-live"));
        let declared = format!(
          "testbed = 0\nname = \"{name}\"\n\n[deploy]\nroot = \"{}\"\ndata_root = \"{}\"\n",
          live.display(),
          dir.path().join("data").display(),
        );

        std::fs::create_dir_all(&checkout).unwrap();
        std::fs::create_dir_all(live.join("deploy")).unwrap();
        std::fs::write(checkout.join("testbed.toml"), &declared).unwrap();
        std::fs::write(live.join("deploy/testbed.toml"), format!("{declared}{tables}")).unwrap();
        checkout
      })
      .collect();

    Self { dir, checkouts }
  }

  fn release(&self, name: &str) -> PathBuf {
    self.dir.path().join(format!("{name}-live/deploy"))
  }

  fn asks(&self, name: &str) -> usize {
    std::fs::read_to_string(self.release(name).join("asked")).map_or(0, |asked| asked.lines().count())
  }
}

fn hold(command: &str, repositories: &str) -> String {
  format!("\n[[deploy.hold]]\nid = \"session\"\ncommand = '{command}'\nrepositories = [{repositories}]\n")
}

fn lean(repositories: &str) -> String {
  format!("\n[[deploy.lean]]\nhold = \"session\"\nrepositories = [{repositories}]\n")
}

fn wait(machine: &Machine, repository: &str, ask: Duration, waits: usize) -> Heard {
  let heard = Heard::default();
  let env = Env::from([("HOME".to_owned(), machine.dir.path().to_string_lossy().into_owned())]);
  let pace = HoldPace {
    poll: Duration::from_millis(1),
    ask,
  };
  let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
  let mut watch = HoldWatch::new(repository, &machine.checkouts, &env, Some(pace), false);

  for _ in 0..waits {
    runtime.block_on(watch.wait(&heard));
  }

  heard
}

const PATIENT: Duration = Duration::from_secs(60);

#[test]
fn a_hold_reaches_along_the_leans_and_asks_nothing_for_an_unrelated_repository() {
  let repositories = [
    ("alpha", hold(TWICE, "\"bmo-beta\"")),
    ("beta", lean("\"gamma\"")),
    ("gamma", lean("\"delta\"")),
    ("delta", lean("\"beta\"")),
    ("epsilon", String::new()),
  ];
  let tables: Vec<(&str, &str)> =
    repositories.iter().map(|(name, tables)| (*name, tables.as_str())).collect();
  let machine = Machine::new(&tables);

  let unrelated = wait(&machine, "epsilon", PATIENT, 1);

  assert_eq!(machine.asks("alpha"), 0);
  assert!(unrelated.said.borrow().is_empty());

  let leaning = wait(&machine, "delta", PATIENT, 1);
  let held = leaning.held.borrow();

  assert_eq!(machine.asks("alpha"), 3);
  assert_eq!(held.len(), 2, "{held:?}");
  assert_eq!(
    (held[0][0].id.as_str(), held[0][0].repository.as_str(), held[0][0].said.as_str()),
    ("session", "alpha", "busy")
  );
  assert!(held[1].is_empty());
}

#[test]
fn a_hold_that_cannot_tell_is_given_up_after_its_asks_and_stays_given_up() {
  let tables = hold("echo x >> asked; exit 7", "\"alpha\"");
  let machine = Machine::new(&[("alpha", &tables)]);
  let heard = wait(&machine, "alpha", PATIENT, 2);
  let warned = heard.warned.borrow();

  assert_eq!(machine.asks("alpha"), 7, "six asks in the first wait, one in the second");
  assert_eq!(warned.len(), 1, "{warned:?}");
  assert!(warned[0].contains("exit 7"), "{warned:?}");
}

#[test]
fn a_command_that_never_answers_is_ended_and_the_deployment_goes_on() {
  let tables = hold("sleep 60", "\"alpha\"");
  let machine = Machine::new(&[("alpha", &tables)]);
  let heard = wait(&machine, "alpha", Duration::from_millis(20), 1);
  let warned = heard.warned.borrow();

  assert!(warned.iter().any(|line| line.contains("no answer")), "{warned:?}");
}

#[test]
fn a_release_that_does_not_read_is_warned_of_once_and_holds_nothing() {
  let tables = hold(TWICE, "\"alpha\"");
  let machine = Machine::new(&[("alpha", &tables), ("broken", "\nnot a declaration\n")]);
  let heard = wait(&machine, "alpha", PATIENT, 1);
  let warned = heard.warned.borrow();

  assert_eq!(machine.asks("alpha"), 3);
  assert_eq!(warned.len(), 1, "{warned:?}");
  assert!(warned[0].contains("broken-live"), "{warned:?}");
}

#[test]
fn with_no_hold_declared_nothing_is_said() {
  let machine = Machine::new(&[("alpha", "")]);
  let heard = wait(&machine, "alpha", PATIENT, 2);

  assert!(heard.said.borrow().is_empty());
  assert!(heard.warned.borrow().is_empty());
  assert!(!Path::new(&machine.release("alpha").join("asked")).exists());
}
