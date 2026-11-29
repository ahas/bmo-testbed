//! `deploy history set` and `deploy history remove` (docs/boundary.md, `deploy`): the deploy history is the
//! system's record, so a change asked of it is refused whatever it is handed, saying nobody may change it and
//! what to do instead, and the record is left as it stood.

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;

use crate::stand::{ran, testbed};

// "`deploy history set` and `deploy history remove`, whatever follows them, refuse with 2"
#[test]
fn a_change_of_the_deploy_history_is_refused_whatever_it_is_handed() {
  let dir = tempfile::tempdir().unwrap();

  for (asked, words) in [
    ("set", &["deploy", "history", "set", "7", "--state", "live"][..]),
    ("remove", &["deploy", "history", "remove", "7"]),
    ("remove", &["deploy", "history", "remove"]),
  ] {
    let refused = ran(&mut testbed(dir.path(), dir.path(), words));

    assert_eq!(refused.code, 2, "{words:?}: {}", refused.err);
    assert!(
      refused.err.contains(&fill_marks(&VERBS.history.unchanged, &[("asked", asked)])),
      "{words:?}: {}",
      refused.err
    );
    assert!(refused.err.contains("nobody may change it"), "{}", refused.err);
  }

  assert!(!dir.path().join("testbed").exists(), "no record is opened for a change refused");
}
