//! The testbed's own logs under the data root (docs/boundary.md, 「`delete-log`」): where they stand, how a
//! line names one, the prune of old ones, and the removal of past logs by name, which touches nothing else.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::policy::lanes::LANES;
use crate::verb::local_path;

/// The folder every testbed log stands under: the data root's `testbed/`, its subfolders among it.
pub fn logs_dir(data_root: &Path) -> PathBuf {
  data_root.join("testbed")
}

/// A log path a line names: the absolute path where the record still names one, and the policy's words for a
/// removed log where its reading left it empty.
pub fn shown_log(path: &str) -> String {
  if path.is_empty() {
    LANES.run.log_gone.clone()
  } else {
    local_path(Path::new(path)).display().to_string()
  }
}

/// When a run started, as its log's name carries it, so no two runs' logs share a name.
pub fn run_stamp(started_ms: i64) -> String {
  chrono::DateTime::from_timestamp_millis(started_ms)
    .map_or_else(|| started_ms.to_string(), |at| at.format("%Y-%m-%dT%H-%M-%S-%3fZ").to_string())
}

/// Whether what stands at `path`, described by `meta` without following a link, is a log: a plain `.log` file.
fn is_log(path: &Path, meta: &Metadata) -> bool {
  meta.file_type().is_file() && path.extension().is_some_and(|extension| extension == "log")
}

/// The logs standing directly in `dir` older than the days the policy keeps them, taken away as the next
/// run starts. No other file is touched.
pub fn prune_logs(dir: &Path, now: SystemTime) {
  let keep = Duration::from_secs(LANES.numbers.log_keep_days * 24 * 60 * 60);

  for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
    let path = entry.path();
    let old = entry
      .metadata()
      .ok()
      .filter(|meta| is_log(&path, meta))
      .and_then(|meta| meta.modified().ok())
      .and_then(|modified| now.duration_since(modified).ok())
      .is_some_and(|age| age > keep);

    // Taken by another run's prune between the listing and the look, where it fails.
    if old {
      let _ = std::fs::remove_file(path);
    }
  }
}

/// Why a name handed to the removal names no log it may remove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRemovable {
  /// No file stands under the name.
  Missing,
  /// The file stands outside the data root's `testbed/`.
  Outside,
  /// The file is no log: not a plain `.log` file.
  NotLog,
}

/// The testbed log `name` names: a path read from `base` where it holds a folder or is absolute, and a bare
/// file name read from the data root's `testbed/`; or why it names none that may be removed.
pub fn removable_log(data_root: &Path, base: &Path, name: &str) -> Result<PathBuf, NotRemovable> {
  let named = Path::new(name);
  let path = if named.components().count() > 1 || named.is_absolute() {
    base.join(named)
  } else {
    logs_dir(data_root).join(named)
  };
  let meta = std::fs::symlink_metadata(&path).map_err(|_| NotRemovable::Missing)?;
  let file_name = path.file_name().ok_or(NotRemovable::NotLog)?;
  let parent = path.parent().ok_or(NotRemovable::Outside)?;
  let within = std::fs::canonicalize(logs_dir(data_root)).ok();
  let parent = std::fs::canonicalize(parent).map_err(|_| NotRemovable::Missing)?;

  if !within.is_some_and(|within| parent.starts_with(within)) {
    return Err(NotRemovable::Outside);
  }

  if !is_log(&path, &meta) {
    return Err(NotRemovable::NotLog);
  }

  Ok(parent.join(file_name))
}

/// Each name's log removed where every name names one that may be removed; where any does not, nothing is
/// removed and each such name comes back with why.
pub fn remove_logs(
  data_root: &Path,
  base: &Path,
  names: &[String],
) -> Result<Vec<PathBuf>, Vec<(String, NotRemovable)>> {
  let read: Vec<_> = names.iter().map(|name| (name, removable_log(data_root, base, name))).collect();
  let refused: Vec<_> = read
    .iter()
    .filter_map(|(name, read)| read.as_ref().err().map(|why| ((*name).clone(), *why)))
    .collect();

  if !refused.is_empty() {
    return Err(refused);
  }

  let mut removed: Vec<PathBuf> = Vec::new();

  for path in read.into_iter().filter_map(|(_, read)| read.ok()) {
    // A name given twice, or a log another call removed in between, is already gone.
    if !removed.contains(&path) && std::fs::remove_file(&path).is_ok() {
      removed.push(path);
    }
  }

  Ok(removed)
}
