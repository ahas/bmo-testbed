//! The placed machine's own prune, told the floor this machine places under and started as its build disk comes
//! below it (docs/deploy.md, 「The Cargo build directory」).

use bmo_testbed_suite::prune::PLACED_FLOOR_NAME;

use super::*;

// Under the data root, a mark per machine of when its prune was last started for its low disk.
const PRUNE_STARTED_DIR: &str = "testbed/placed-prune-started";

const START_PRUNE: &str = "systemctl --user start --no-block bmo-cargo-prune.service";

impl MachinePlacement {
  /// The settings' floor laid at the build root there, which its own prune reads; a failure is said on a line.
  pub(crate) fn lay_disk_floor(&self) {
    let laid = self.ran_there(&self.floor_line());

    if !succeeded(&laid) {
      self.say_of_far_prune(&LANES.placed.floor_unlaid, &said(&laid));
    }
  }

  /// The prune there started, the floor laid with it, where `readings` show its build disk below the floor and it
  /// was not started for that within the prune policy's due span; the mark saying so taken away where the disk
  /// stands at or above it. Nothing where the build disk did not read.
  pub(crate) fn keep_disk_room(&self, readings: &[(String, Option<FarDisk>)]) {
    let Some(disk) = readings
      .iter()
      .find(|(path, _)| *path == self.settings.cargo_target)
      .and_then(|(_, disk)| disk.as_ref())
    else {
      return;
    };
    let marked = self.data_root.join(PRUNE_STARTED_DIR).join(self.settings.label());

    if disk.free_bytes >= self.settings.disk_floor_bytes() {
      forget_sent(&marked);
    } else if sent_due(&marked, now_ms()) {
      let started = self.ran_there(&format!("{} && {START_PRUNE}", self.floor_line()));

      if !succeeded(&started) {
        self.say_of_far_prune(&LANES.placed.prune_unstarted, &said(&started));
      }
    }
  }

  // The line writing the floor at the build root there, renamed over the last so its prune reads it whole.
  fn floor_line(&self) -> String {
    let root = self.settings.cargo_target.trim_end_matches('/');
    let file = far_path(&format!("{root}/{PLACED_FLOOR_NAME}"));

    format!(
      "mkdir -p {} && echo {} > {file}.$$ && mv -f {file}.$$ {file}",
      far_path(root),
      self.settings.disk_floor_bytes()
    )
  }

  fn say_of_far_prune(&self, words: &str, why: &str) {
    eprintln!("{}", fill_marks(words, &[("machine", self.settings.label()), ("said", why)]));
  }
}
