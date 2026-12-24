//! The lock this machine keeps for each bench of the placed machine (docs/boundary.md, 「The placed
//! machine」): held alone while the bench is brought to a checkout's state, which is then written beside it, and
//! shared while a run uses it, so no bench a command runs in is laid over with another state.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::Stood;

/// A bench's lock as a run holds it, let go when dropped.
#[derive(Debug)]
pub struct BenchHold {
  lock: File,
  record: PathBuf,
}

/// What asking for a bench came to.
pub(super) enum Asked {
  /// Nobody else holds it: it is brought to the state and then marked ready.
  Alone(BenchHold),
  /// Others run in it, and it stands as asked for.
  Shared(BenchHold),
  /// Others run in it at another state, or one is laying it now; whoever lays it all the same takes its record
  /// away first.
  Busy(BenchHold),
}

/// What a bench is laid from: each tree's commit and open files, and the texts written over them; none where
/// one of them cannot be told, which stands for no state any other can be.
pub(super) fn state_of(stood: &[Stood], laid: &[(String, String)]) -> Option<String> {
  let trees = stood
    .iter()
    .map(|one| Some(json!([one.tree, one.commit.as_ref()?, one.open.as_ref()?])))
    .collect::<Option<Vec<_>>>()?;

  Some(json!({ "trees": trees, "laid": laid }).to_string())
}

fn flock(file: &File, how: libc::c_int) -> bool {
  // SAFETY: the descriptor is the open file's own, and flock reads nothing else.
  unsafe { libc::flock(file.as_raw_fd(), how) == 0 }
}

impl BenchHold {
  /// The bench whose lock stands in `dir` under `name` asked for at `state`.
  pub(super) fn ask(dir: &Path, name: &str, state: Option<&str>) -> io::Result<Asked> {
    std::fs::create_dir_all(dir)?;

    let held = Self {
      lock: File::options().append(true).create(true).open(dir.join(format!("{name}.lock")))?,
      record: dir.join(format!("{name}.json")),
    };

    if flock(&held.lock, libc::LOCK_EX | libc::LOCK_NB) {
      held.forget();
      return Ok(Asked::Alone(held));
    }

    if flock(&held.lock, libc::LOCK_SH | libc::LOCK_NB) && held.stands_at(state) {
      return Ok(Asked::Shared(held));
    }

    flock(&held.lock, libc::LOCK_UN);
    Ok(Asked::Busy(held))
  }

  /// The record taken away, before the bench is laid over.
  pub(super) fn forget(&self) {
    let _ = std::fs::remove_file(&self.record);
  }

  // The state written for those who would share the bench.
  fn write(&self, state: Option<&str>) {
    if let Some(state) = state {
      // One not written is a bench nobody shares.
      let _ = std::fs::write(&self.record, state);
    }
  }

  fn stands_at(&self, state: Option<&str>) -> bool {
    state.is_some_and(|state| std::fs::read_to_string(&self.record).is_ok_and(|kept| kept == state))
  }

  /// A bench laid alone marked ready at `state` and held shared from now; whether it still stands so, which
  /// another laying it between the two holds would end.
  pub(super) fn laid(&self, state: Option<&str>) -> bool {
    self.write(state);

    flock(&self.lock, libc::LOCK_SH) && (state.is_none() || self.stands_at(state))
  }
}
