//! What going back holds and refuses on its own (docs/deploy.md, 「Going back: `deploy rollback`」): which commit a
//! rollback holds when it follows another, and which migration files the release being left refuses it past.

use bmo_testbed_core::declaration::Database;
use bmo_testbed_deploy::going_back::{held_after, unreadable_migrations};
use bmo_testbed_deploy::tree::DeployRecord;

// A history of commits `a` before `b` before `c`, each carrying the ones before it.
fn carries(later: &str, earlier: &str) -> bool {
  later > earlier
}

fn live(commit: &str, rolled_back_from: &str) -> DeployRecord {
  serde_json::from_value(serde_json::json!({
    "commit": commit,
    "subject": "",
    "at": "",
    "backup": "",
    "rolledBackFrom": rolled_back_from,
  }))
  .unwrap()
}

// "a rollback ... holds every later deployment of that commit or one it carries off": a second rollback keeps the
// newest commit left, and one going forward past it again lets it go
#[test]
fn a_rollback_after_another_holds_the_newest_commit_left_and_one_past_it_holds_none() {
  assert_eq!(held_after(&live("c", ""), "b", &carries), "c");
  assert_eq!(held_after(&live("b", "c"), "a", &carries), "c");
  assert_eq!(held_after(&live("a", "c"), "c", &carries), "");
}

// "a file the release being left declares among its store's migrations that it adds or changes ... unless the
// same declaration names it among the migrations an older release reads all the same"
#[test]
fn only_declared_migrations_not_named_safe_refuse_and_a_star_stays_within_its_folder() {
  let store = Database {
    migrations: vec!["migrations/*.sql".to_owned()],
    migrate: Some("true".to_owned()),
    max_files: 1,
    rollback_safe: vec!["migrations/002.sql".to_owned()],
  };
  let changed = ["migrations/002.sql", "migrations/003.sql", "migrations/old/004.sql", "src/main.rs"]
    .map(str::to_owned);

  assert_eq!(unreadable_migrations(&changed, Some(&store)), ["migrations/003.sql"]);
  assert!(unreadable_migrations(&changed, None).is_empty());
}
