//! The records kept for one command of one repository run in one folder of it, whatever checkout it runs in: where
//! each stands, how it is written, and when one no run writes any more is taken away (docs/testbed.md,
//! 「Memory」).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::declaration::Repository;
use crate::digest::digest_of;
use crate::turn::Env;
use crate::verb::data_root_of;

/// One command of one repository in one folder, as its records are named.
#[derive(Debug)]
pub struct CommandKey {
  root: PathBuf,
  pub repository: String,
  pub command: String,
  digest: String,
}

impl CommandKey {
  /// The key of `command` run in the folder `checkout`, under the data root `env` names; none where `env` names no data
  /// root or the checkout's declaration does not read.
  pub fn of(env: &Env, checkout: &str, command: &str) -> Option<Self> {
    let root = data_root_of(env).ok()?;
    let read = Repository::read(Path::new(checkout)).ok()?;
    let repository = read.name();
    let named = match folder_under(&read.root, Path::new(checkout)) {
      Some(folder) => format!("{repository}\0{command}\0{folder}"),
      None => format!("{repository}\0{command}"),
    };
    let digest = digest_of(named.as_bytes()).ok()?.sha256;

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

// The folder a run stands in as a path from the checkout's top; none at the top. Git names the top with every
// link resolved, so both are resolved before they are compared.
fn folder_under(top: &Path, folder: &Path) -> Option<String> {
  let under = folder.canonicalize().ok()?.strip_prefix(top.canonicalize().ok()?).ok()?.to_path_buf();

  (!under.as_os_str().is_empty()).then(|| under.to_string_lossy().into_owned())
}

/// A record written whole in place of the one before, and the records beside it no run has written for
/// `keep_days` days taken away.
pub fn keep_record(file: &Path, text: &str, keep_days: u64) {
  let Some(dir) = file.parent() else { return };

  write_record(file, text);
  prune(dir, keep_days, SystemTime::now());
}

/// A record written whole in place of the one before.
pub(crate) fn write_record(file: &Path, text: &str) {
  static WRITES: AtomicU64 = AtomicU64::new(0);

  let Some(dir) = file.parent() else { return };
  let written = dir.join(format!(".{}-{}", std::process::id(), WRITES.fetch_add(1, Ordering::Relaxed)));

  // What the record says is for the runs after this one; a command never fails over it.
  let _ = std::fs::create_dir_all(dir)
    .and_then(|()| std::fs::write(&written, text))
    .and_then(|()| std::fs::rename(&written, file));
}

/// A record read and taken away in one step, so that of two readers at once one alone has it.
pub(crate) fn take_record(file: &Path) -> Option<String> {
  static TAKES: AtomicU64 = AtomicU64::new(0);

  let taken =
    file.with_file_name(format!(".{}-taken-{}", std::process::id(), TAKES.fetch_add(1, Ordering::Relaxed)));

  std::fs::rename(file, &taken).ok()?;

  let text = std::fs::read_to_string(&taken).ok();
  let _ = std::fs::remove_file(&taken);

  text
}

/// The records of a folder no run has written for `keep_days` days taken away.
pub(crate) fn prune(dir: &Path, keep_days: u64, now: SystemTime) {
  let keep = Duration::from_secs(keep_days * 24 * 60 * 60);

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
