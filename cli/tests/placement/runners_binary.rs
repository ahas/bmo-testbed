//! The runners' binary is built there once, and runs stay here until it stands.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::runners_stand::{Stand, Ways, stand};
use super::*;

fn built(stand: &Stand) -> String {
  git(
    &stand.testbed,
    &["for-each-ref", "--format=%(objectname)", "refs/heads/bmo-bench-binary"],
  )
}

// "with no file released the build is started once, and the run runs on this computer"
#[test]
fn a_missing_binary_starts_one_build_and_the_run_stays_here() {
  let stand = stand(Ways::Unbuilt);
  let within = Duration::from_secs(60);

  assert_eq!(
    stand.run(|| until("the build is asked for", || !built(&stand).is_empty(), within)),
    (None, 1)
  );
  assert_eq!(
    git(&stand.testbed, &["ls-tree", "-r", "--name-only", &built(&stand)]),
    ".github/workflows/binary.yml\nplan.json"
  );

  // Taken away, so a second start would be seen.
  git(&stand.testbed, &["update-ref", "-d", "refs/heads/bmo-bench-binary"]);

  let asked = stand.hub.releases.load(Ordering::SeqCst);

  // Asked twice more: once before the plan and once before the start.
  assert_eq!(
    stand.run(|| until(
      "the release is asked again",
      || stand.hub.releases.load(Ordering::SeqCst) >= asked + 2,
      within
    )),
    (None, 1)
  );
  assert_eq!(built(&stand), "");
  assert!(stand.bench().is_empty());
}
