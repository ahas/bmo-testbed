//! Whether a failed step is excused by another repository's service restarting, over live releases made by hand
//! and a service manager that answers what a test sets.

use crate::stand::PATIENCE;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Duration;

use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::others::{Others, OthersPace, Verdict};
use bmo_testbed_deploy::run::Ran;

const NOW_MS: i64 = 1_700_000_000_000;
const NOW: i64 = NOW_MS / 1000;

// The other service as the manager shows it.
#[derive(Clone, Copy)]
struct State {
  active: &'static str,
  since: i64,
  falls: u32,
}

fn active(since: i64) -> State {
  State {
    active: "active",
    since,
    falls: 0,
  }
}

// The deploying repository `own` and another, `other`, each with a live release whose bot unit is linked.
struct Machine {
  dir: tempfile::TempDir,
  checkouts: Vec<PathBuf>,
  // What the manager shows at each ask, the last one from there on.
  states: RefCell<Vec<State>>,
  asked: RefCell<Vec<String>>,
  waited: RefCell<Vec<String>>,
  now_ms: Cell<i64>,
  // How far the wall clock moves at each reading.
  step_ms: i64,
}

impl Machine {
  fn new(health: Option<&str>, states: &[State]) -> Self {
    Self::marked("bot", health, states)
  }

  fn marked(mark: &str, health: Option<&str>, states: &[State]) -> Self {
    let dir = tempfile::tempdir().unwrap();
    let units = dir.path().join("units");

    std::fs::create_dir_all(&units).unwrap();

    let checkouts = ["own", "other"]
      .into_iter()
      .map(|name| {
        let checkout = dir.path().join(name);
        let tree = dir.path().join(format!("{name}-live/deploy"));
        let mut declared = format!(
          "testbed = 0\nname = \"{name}\"\n\n[deploy]\nroot = \"{}\"\ndata_root = \"{}\"\n",
          dir.path().join(format!("{name}-live")).display(),
          dir.path().join("data").display(),
        );

        std::fs::create_dir_all(&checkout).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(checkout.join("testbed.toml"), &declared).unwrap();

        if let Some(health) = health {
          declared.push_str(&format!("health = \"{health}\"\n"));
        }

        std::fs::write(tree.join("testbed.toml"), declared).unwrap();

        let file = tree.join(format!("{name}.service"));

        std::fs::write(&file, format!("[Install]\nX-BMO-Deploy={mark}\n")).unwrap();
        std::os::unix::fs::symlink(&file, units.join(format!("{name}.service"))).unwrap();
        checkout
      })
      .collect();

    Self {
      dir,
      checkouts,
      states: RefCell::new(states.to_vec()),
      asked: RefCell::default(),
      waited: RefCell::default(),
      now_ms: Cell::new(NOW_MS),
      step_ms: 0,
    }
  }

  fn show(&self, line: &[String]) -> Ran {
    let mut states = self.states.borrow_mut();
    let state = if states.len() > 1 { states.remove(0) } else { states[0] };
    let units: Vec<&String> = line.iter().filter(|word| word.ends_with(".service")).collect();

    self.asked.borrow_mut().extend(units.iter().map(|unit| (*unit).clone()));

    let blocks: Vec<String> = units
      .iter()
      .map(|unit| {
        format!(
          "Id={unit}\nActiveState={}\nNRestarts={}\nActiveEnterTimestamp=@{}",
          state.active, state.falls, state.since
        )
      })
      .collect();

    Ran {
      ok: true,
      code: Some(0),
      out: blocks.join("\n\n"),
    }
  }

  // One failure for each try begun at `NOW_MS`, judged by one judge.
  async fn judge(&self, limit: Duration, tries: usize) -> Vec<Verdict> {
    let env = Env::from([("HOME".to_owned(), self.dir.path().to_string_lossy().into_owned())]);
    let own = self.dir.path().join("own-live/deploy");
    let units = self.dir.path().join("units");
    let pace = OthersPace {
      limit,
      poll: Duration::from_millis(5),
      ..OthersPace::default()
    };
    let mut others = Others::new(&own, &self.checkouts, &env, &units, Some(pace));
    let mut verdicts = Vec::new();

    for _ in 0..tries {
      let run = |line: &[String]| self.show(line);
      let now_ms = || self.now_ms.replace(self.now_ms.get() + self.step_ms);
      let waiting = |names: &[String]| self.waited.borrow_mut().extend_from_slice(names);

      verdicts.push(others.judge(&run, &now_ms, NOW_MS, &waiting).await);
    }

    verdicts
  }
}

#[tokio::test]
async fn a_failure_with_no_recent_start_is_its_own_fault_at_once() {
  let machine = Machine::new(None, &[active(NOW - 3600)]);

  assert_eq!(machine.judge(PATIENCE, 1).await, [Verdict::OwnFault]);
  assert!(machine.waited.borrow().is_empty());
}

#[tokio::test]
async fn a_service_just_started_is_waited_for_until_its_health_answers() {
  let health = "echo x >> asked; test $(wc -l < asked) -gt 2";
  let machine = Machine::new(Some(health), &[active(NOW - 5)]);

  assert_eq!(machine.judge(PATIENCE, 1).await, [Verdict::TryAgain]);
  assert_eq!(*machine.waited.borrow(), ["other.service"]);
  assert!(machine.asked.borrow().iter().all(|unit| unit == "other.service"));

  let asked = std::fs::read_to_string(machine.dir.path().join("other-live/deploy/asked")).unwrap();

  assert_eq!(asked.lines().count(), 3);
}

#[tokio::test]
async fn a_service_with_no_health_is_back_once_it_has_been_active_long_enough() {
  let mut machine = Machine::new(None, &[active(NOW - 5)]);

  machine.step_ms = 10_000;

  assert_eq!(machine.judge(PATIENCE, 1).await, [Verdict::TryAgain]);
  // Four looks: the fourth is the first to find it active for thirty seconds.
  assert_eq!(machine.now_ms.get(), NOW_MS + 40_000);
}

#[tokio::test]
async fn a_unit_the_health_does_not_speak_for_is_back_by_its_age_alone() {
  let mut machine = Machine::marked("restart", Some("true"), &[active(NOW - 5)]);

  machine.step_ms = 10_000;

  assert_eq!(machine.judge(PATIENCE, 1).await, [Verdict::TryAgain]);
  assert_eq!(machine.now_ms.get(), NOW_MS + 40_000);
}

#[tokio::test]
async fn one_start_excuses_one_try_alone() {
  let changing = State {
    active: "activating",
    since: NOW - 3600,
    falls: 0,
  };
  let machine = Machine::new(Some("true"), &[changing, active(NOW - 1)]);

  assert_eq!(machine.judge(PATIENCE, 2).await, [Verdict::TryAgain, Verdict::OwnFault]);
}

#[tokio::test]
async fn a_service_that_keeps_crashing_excuses_nothing() {
  let crashing = State {
    falls: 4,
    ..active(NOW - 1)
  };
  let machine = Machine::new(None, &[crashing]);

  assert_eq!(machine.judge(PATIENCE, 1).await, [Verdict::OwnFault]);
}

#[tokio::test]
async fn the_limit_ends_the_wait_and_names_the_service() {
  let machine = Machine::new(Some("false"), &[active(NOW - 1)]);

  assert_eq!(
    machine.judge(Duration::from_millis(50), 1).await,
    [Verdict::RanOut(vec!["other.service".to_owned()])]
  );
}
