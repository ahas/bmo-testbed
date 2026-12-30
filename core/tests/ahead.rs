//! The checkouts told to go ahead (docs/testbed.md, 「The turn」): the list replaced whole, gone stale, matched
//! by the folders under a checkout, and the mark a run sent here carries in its place.

use std::path::{Path, PathBuf};

use bmo_testbed_core::ahead::{AHEAD_VARIABLE, stands_ahead, tell};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::turn::Env;

#[test]
fn a_list_told_replaces_the_last_one_and_covers_what_stands_under_each_checkout() {
  let dir = tempfile::tempdir().unwrap();
  let env = Env::from([("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned())]);
  let [first, sibling, second] = ["work-1", "work-13", "other"].map(|name| dir.path().join(name));
  let within = first.join("crates/one");

  for folder in [&within, &sibling, &second] {
    std::fs::create_dir_all(folder).unwrap();
  }

  let ahead = |folder: &Path| stands_ahead(&env, folder);

  assert!(!ahead(&first), "nothing told yet");

  tell(&env, std::slice::from_ref(&first), now_ms()).unwrap();
  assert!(ahead(&first) && ahead(&within));
  assert!(!ahead(&sibling), "a name that only begins alike");

  tell(&env, std::slice::from_ref(&second), now_ms()).unwrap();
  assert!(ahead(&second) && !ahead(&first));

  tell(&env, &[] as &[PathBuf], now_ms()).unwrap();
  assert!(!ahead(&second), "an empty list leaves nobody ahead");

  let kept_ms = i64::try_from(LANES.numbers.ahead_keep_seconds).unwrap() * 1000;

  tell(&env, std::slice::from_ref(&first), now_ms() - kept_ms - 1).unwrap();
  assert!(!ahead(&first), "a list gone stale");

  let mut marked = env.clone();

  marked.insert(AHEAD_VARIABLE.to_owned(), "1".to_owned());
  assert!(stands_ahead(&marked, &first), "the mark needs no list");
}
