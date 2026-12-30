//! The machine's restart turn (docs/deploy.md, 「The restart turn」): one holder at a time, and a bound past which
//! a deployment goes on without it.

use crate::stand::PATIENCE;
use std::sync::mpsc;
use std::time::Duration;

use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_deploy::line::DeployTicket;
use bmo_testbed_deploy::restart_turn::RestartTurn;

fn turn(dir: &tempfile::TempDir) -> RestartTurn {
  RestartTurn {
    poll: Some(Duration::from_millis(5)),
    ..RestartTurn::under(dir.path())
  }
}

fn ticket(repository: &str) -> DeployTicket {
  DeployTicket::asked(repository, "0123456789", None)
}

#[test]
fn a_second_taker_gets_the_turn_only_once_the_first_lets_it_go() {
  let dir = tempfile::tempdir().unwrap();
  let turn = turn(&dir);
  let first = turn.take(&ticket("first"), false, &|_| {}).unwrap();
  let (told, heard) = mpsc::channel();

  std::thread::scope(|scope| {
    let second = scope.spawn(|| {
      turn.take(&ticket("second"), false, &|line| {
        let _ = told.send(line.to_owned());
      })
    });
    let line = heard.recv_timeout(PATIENCE).unwrap();

    assert!(line.contains(&ticket("first").words), "{line}");
    assert!(!second.is_finished());
    drop(first);
    assert!(second.join().unwrap().is_some());
  });
}

#[test]
fn past_the_bound_a_taker_gets_no_turn_and_says_so() {
  let dir = tempfile::tempdir().unwrap();
  let turn = turn(&dir);
  let _first = turn.take(&ticket("first"), false, &|_| {}).unwrap();
  let late = RestartTurn {
    bound: Duration::ZERO,
    ..turn.clone()
  };
  let said = std::cell::RefCell::new(Vec::new());

  assert!(
    late
      .take(&ticket("second"), false, &|line| said.borrow_mut().push(line.to_owned()))
      .is_none()
  );

  let bound =
    fill_marks(&DEPLOY.run.restart_bound, &[("minutes", "0"), ("holder", &ticket("first").words)]);

  assert_eq!(said.into_inner(), [bound]);
}
