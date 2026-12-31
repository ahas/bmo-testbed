//! Where each folder of a close's bench on this machine was laid from (docs/boundary.md, 「The close's
//! benches」), written into the bench's `.git`, which no copy and no clean of the bench touches.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use bmo_testbed_deploy::expansion::{Reach, outside_roots};
use serde::{Deserialize, Serialize};

use super::runners::{Content, ignored_above, laid_tree};
use super::{BenchFor, BenchTree, git, git_ignored};

const RECORD: &str = ".git/testbed-laid.json";

/// A folder of a bench, and the folder its content was copied from.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Laid {
  at: PathBuf,
  from: PathBuf,
  /// Whether it is the copy holding the shared versions, which the build does not read there.
  #[serde(default)]
  shared: bool,
}

/// The record of a close's bench laid on this machine written over the slot's last one, the bench itself and
/// every tree copied as it stands; nothing for any other bench.
pub(super) fn record(
  (purpose, here): (BenchFor<'_>, bool),
  bench: &Path,
  checkout: &Path,
  trees: &[BenchTree],
) -> std::io::Result<()> {
  let BenchFor::Close(slot) = purpose else { return Ok(()) };

  if !here {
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
        shared: at.starts_with(&slot.shared),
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

/// The trees outside the close's bench at `dir` that a run from it takes along: the ones it was laid with and the
/// ones its own manifests name. Cargo is not asked to follow them, since a copied workspace names folders no
/// build of the bench reads. None where the folder holds no record; else one line where one is missing.
pub(super) fn outside(dir: &Path) -> Option<Result<Vec<PathBuf>, String>> {
  let records = read(dir);

  (!records.is_empty()).then(|| recorded_and_named(&records, dir))
}

fn recorded_and_named(records: &[Laid], bench: &Path) -> Result<Vec<PathBuf>, String> {
  let own = std::fs::canonicalize(bench).map_err(|why| format!("{}: {why}", bench.display()))?;
  let mut trees = records
    .iter()
    .filter(|one| !one.shared && one.at != own)
    .map(|one| match std::fs::metadata(&one.at) {
      Ok(_) => Ok(one.at.clone()),
      Err(why) => Err(format!("{}: {why}", one.at.display())),
    })
    .collect::<Result<Vec<_>, _>>()?;

  trees.extend(outside_roots(bench, bench, Reach::Named).map_err(|why| one_line(&why))?);
  trees.sort();
  // A tree inside another goes along with that one.
  trees.dedup_by(|inner, outer| inner.starts_with(outer));
  Ok(trees)
}

/// Cargo's words as the one line a refusal is said in.
pub(super) fn one_line(said: &str) -> String {
  said
    .lines()
    .map(str::trim)
    .filter(|line| !line.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// A tree of a close's bench, which is no repository itself, as one of the repository it was laid from.
pub(super) struct Copy<'a> {
  tree: &'a Path,
  pub(super) top: PathBuf,
  pub(super) content: Content,
}

/// The tree as a copy the record names; none where the record names none holding it, and for the copy of a link into
/// a repository, whose folder there does not end with the folder it stands for.
pub(super) fn copy_of<'a>(records: &[Laid], tree: &'a Path) -> Option<Copy<'a>> {
  let (at, from) = source_of(records, tree)?;
  let from = from.join(tree.strip_prefix(at).ok()?);
  let top = Some(git(&from, &["rev-parse", "--show-toplevel"])).filter(|top| !top.is_empty())?;
  let top = PathBuf::from(top);
  let within = from.strip_prefix(&top).ok().filter(|within| tree.ends_with(within))?;
  let root = tree.ancestors().nth(within.components().count())?.to_path_buf();
  let paths = Some(within.to_string_lossy().into_owned()).filter(|path| !path.is_empty());
  let content = Content {
    root,
    paths: paths.into_iter().collect(),
  };

  Some(Copy { tree, top, content })
}

impl Copy<'_> {
  /// The paths git ignores in the copy, by the rules and the index of its repository.
  pub(super) fn ignored(&self) -> Result<Vec<Vec<u8>>, String> {
    let git_dir = PathBuf::from(git(&self.top, &["rev-parse", "--absolute-git-dir"]));

    let envs = [("GIT_DIR", git_dir.as_path()), ("GIT_WORK_TREE", &self.content.root)];
    let mut ignored = git_ignored::ignored_under(self.tree, &envs)?;

    if let Some(within) = self.content.paths.first() {
      ignored.extend(ignored_above(&self.top, self.tree, within)?);
    }

    Ok(ignored)
  }

  /// The tree git would write of the repository with the copy as it stands; none where it cannot be written.
  pub(super) fn state(&self) -> Option<String> {
    laid_tree(&self.top, &self.content).ok()
  }
}

/// The deepest recorded folder `path` stands at or under, and the folder it was copied from.
pub(super) fn source_of<'a>(laid: &'a [Laid], path: &Path) -> Option<(&'a Path, &'a Path)> {
  laid
    .iter()
    .filter(|one| path.starts_with(&one.at))
    .max_by_key(|one| one.at.components().count())
    .map(|one| (one.at.as_path(), one.from.as_path()))
}
