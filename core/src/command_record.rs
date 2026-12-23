//! The records kept for one command of one repository, whatever checkout it runs in: where each stands, how it
//! is written, and when one no run writes any more is taken away (docs/testbed.md, 「Memory」).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::declaration::Repository;
use crate::digest::digest_of;
use crate::policy::lanes::LANES;
use crate::turn::Env;
use crate::verb::data_root_of;

/// One command of one repository, as its records are named.
#[derive(Debug)]
pub struct CommandKey {
  root: PathBuf,
  pub repository: String,
  pub command: String,
  digest: String,
}

impl CommandKey {
  /// The key of `command` run in `checkout`, under the data root `env` names; none where `env` names no data
  /// root or the checkout's declaration does not read.
  pub fn of(env: &Env, checkout: &str, command: &str) -> Option<Self> {
    let root = data_root_of(env).ok()?;
    let repository = Repository::read(Path::new(checkout)).ok()?.name();
    let digest = digest_of(format!("{repository}\0{command}").as_bytes()).ok()?.sha256;

    Some(Self {
      root,
      repository,
      command: command.to_owned(),
      digest,
    })
  }

  /// The command's record among those `folder` of the data root holds.
  pub(crate) fn file_in(&self, folder: &str) -> PathBuf {
    self.root.join("testbed").join(folder).join(&self.digest)
  }
}

/// A record written whole in place of the one before, and the records beside it no run has written for the
/// policy's days taken away.
pub(crate) fn keep_record(file: &Path, text: &str) {
  static WRITES: AtomicU64 = AtomicU64::new(0);

  let Some(dir) = file.parent() else { return };
  let written = dir.join(format!(".{}-{}", std::process::id(), WRITES.fetch_add(1, Ordering::Relaxed)));

  // What the record says is for the runs after this one; a command never fails over it.
  let _ = std::fs::create_dir_all(dir)
    .and_then(|()| std::fs::write(&written, text))
    .and_then(|()| std::fs::rename(&written, file));

  prune(dir, SystemTime::now());
}

fn prune(dir: &Path, now: SystemTime) {
  let keep = Duration::from_secs(LANES.memory_gate.keep_days * 24 * 60 * 60);

  for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
    let old = entry
      .metadata()
      .and_then(|meta| meta.modified())
      .ok()
      .and_then(|modified| now.duration_since(modified).ok())
      .is_some_and(|age| age > keep);

    // Taken by another run's prune between the listing and the look, where it fails.
    if old {
      let _ = std::fs::remove_file(entry.path());
    }
  }
}
