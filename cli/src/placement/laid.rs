//! Where each folder of a close's bench on this machine was laid from (docs/boundary.md, 「The close's
//! benches」), written into the bench's `.git`, which no copy and no clean of the bench touches.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{BenchFor, BenchTree};

const RECORD: &str = ".git/testbed-laid.json";

/// A folder of a bench, and the folder its content was copied from.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Laid {
  at: PathBuf,
  from: PathBuf,
}

/// The record of a close's bench laid on this machine written over the slot's last one, the bench itself and
/// every tree copied as it stands; nothing for any other bench.
pub(super) fn record(
  (purpose, here): (BenchFor<'_>, bool),
  bench: &Path,
  checkout: &Path,
  trees: &[BenchTree],
) -> std::io::Result<()> {
  if !(here && matches!(purpose, BenchFor::Close(_))) {
    return Ok(());
  }

  let copied = trees.iter().filter_map(|tree| match tree {
    BenchTree::AsItStands { tree, place, .. } => Some((Path::new(place), tree.as_path())),
    BenchTree::Committed { .. } => None,
  });
  let folders = std::iter::once((bench, checkout))
    .chain(copied)
    .map(|(at, from)| {
      Ok(Laid {
        at: std::fs::canonicalize(at)?,
        from: std::fs::canonicalize(from)?,
      })
    })
    .collect::<std::io::Result<Vec<_>>>()?;
  let file = bench.join(RECORD);
  let mut written = tempfile::NamedTempFile::new_in(file.parent().unwrap_or(bench))?;

  written.write_all(&serde_json::to_vec(&folders)?)?;
  written.persist(file)?;
  Ok(())
}

/// What the record of the bench at `dir` names; none where it holds none that reads.
pub(super) fn read(dir: &Path) -> Vec<Laid> {
  std::fs::read(dir.join(RECORD))
    .ok()
    .and_then(|text| serde_json::from_slice(&text).ok())
    .unwrap_or_default()
}

/// The deepest recorded folder `path` stands at or under, and the folder it was copied from.
pub(super) fn source_of<'a>(laid: &'a [Laid], path: &Path) -> Option<(&'a Path, &'a Path)> {
  laid
    .iter()
    .filter(|one| path.starts_with(&one.at))
    .max_by_key(|one| one.at.components().count())
    .map(|one| (one.at.as_path(), one.from.as_path()))
}
