//! Who stands on whom in the close lines and who may take them (`close_order`), over tickets as they would read.

use std::collections::BTreeSet;
use std::path::PathBuf;

use bmo_testbed_core::close_order::{Ahead, Blocker, Why, choose, may_land};
use bmo_testbed_core::policy::close_line::CLOSE_LINE;

fn lines(repositories: &[&str]) -> BTreeSet<PathBuf> {
  repositories.iter().map(PathBuf::from).collect()
}

// A close standing in the lines of `repositories`, its commit said in each, standing on `under`.
fn close(name: &str, repositories: &[&str], under: &[&str]) -> Ahead {
  Ahead {
    name: name.to_owned(),
    lines: lines(repositories),
    commits: lines(repositories).into_iter().map(|line| (line, name.to_owned())).collect(),
    under: Some(under.iter().map(|&under| under.to_owned()).collect()),
    ..Ahead::default()
  }
}

fn waits(name: &str, why: Why) -> Result<(), Blocker> {
  Err(Blocker {
    name: name.to_owned(),
    why,
  })
}

#[test]
fn a_close_holding_a_repository_of_none_of_mine_is_not_stood_on() {
  let ahead = [close("a", &["shop", "ledger"], &[]), close("b", &["shop"], &["a"])];

  assert_eq!(choose(&lines(&["shop"]), &ahead), Ok(vec![]));
  assert_eq!(choose(&lines(&["shop", "ledger"]), &ahead), Ok(vec!["a".to_owned(), "b".to_owned()]));
}

#[test]
fn two_closes_that_do_not_stand_on_one_another_are_not_mixed() {
  let ahead = [close("a", &["shop"], &[]), close("b", &["shop"], &[])];

  assert_eq!(choose(&lines(&["shop"]), &ahead), Ok(vec!["a".to_owned()]));
}

#[test]
fn a_commit_still_unsaid_is_waited_for_and_a_ticket_saying_nothing_under_it_is_not_stood_on() {
  let unsaid = Ahead {
    commits: Default::default(),
    under: None,
    ..close("a", &["shop"], &[])
  };
  let old = Ahead {
    under: None,
    ..close("a", &["shop"], &[])
  };
  let own = lines(&["shop"]);

  assert_eq!(choose(&own, &[unsaid]).unwrap_err().why, Why::NoCommit);
  assert_eq!(choose(&own, &[old]), Ok(vec![]));
}

#[test]
fn a_doubted_close_is_passed_rather_than_stood_on() {
  let doubted = [Ahead {
    doubted: true,
    commits: Default::default(),
    ..close("a", &["shop"], &[])
  }];

  assert_eq!(choose(&lines(&["shop"]), &doubted), Ok(vec![]));
  assert_eq!(may_land(false, &[], &doubted), Ok(()));
}

#[test]
fn a_close_passed_as_often_as_the_line_allows_is_not_passed_again() {
  let passed = |times| {
    [Ahead {
      passed: times,
      ..close("a", &["shop"], &[])
    }]
  };
  let limit = CLOSE_LINE.numbers.pass_limit;

  assert_eq!(may_land(false, &[], &passed(limit - 1)), Ok(()));
  assert_eq!(may_land(false, &[], &passed(limit)), waits("a", Why::Protected));
}

#[test]
fn a_close_about_to_land_is_not_passed() {
  let ready = [Ahead {
    checked: true,
    ..close("a", &["shop"], &[])
  }];

  assert_eq!(may_land(false, &[], &ready), waits("a", Why::Landing));
}

#[test]
fn a_stand_that_follows_passes_nobody_and_may_itself_be_passed() {
  let ahead = [close("a", &["shop"], &[])];

  assert_eq!(may_land(true, &[], &ahead), waits("a", Why::Under));

  let lock = Ahead {
    follows: true,
    passed: CLOSE_LINE.numbers.pass_limit,
    checked: true,
    ..close("b", &["shop"], &[])
  };

  assert_eq!(may_land(false, &[], std::slice::from_ref(&lock)), Ok(()));
  // Nothing stands on it while a close it does not stand on is ahead of it.
  assert_eq!(choose(&lines(&["shop"]), &[ahead[0].clone(), lock]), Ok(vec!["a".to_owned()]));
}

#[test]
fn a_close_that_has_gone_holds_nobody_through_what_stood_on_it() {
  let behind = [close("b", &["shop"], &["gone"])];

  assert_eq!(choose(&lines(&["shop"]), &behind), Ok(vec!["b".to_owned()]));
  assert_eq!(may_land(false, &["gone".to_owned()], &[]), Ok(()));
}
