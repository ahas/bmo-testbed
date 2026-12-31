//! The repositories a checkout reads outside itself, learnt once for what its manifests and lock say and those
//! of the trees they lead to, and kept under the data root.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::{Repository, root_of};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::main_copy::MAIN_COPY;
use bmo_testbed_core::verb::data_root;
use bmo_testbed_deploy::expansion::{Reach, outside_trees};
use bmo_testbed_suite::check::checkout_names;
use bmo_testbed_suite::workspace::git_lines;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

// The trees are kept by the paths they are named by and resolved at every read, so a link pointed elsewhere is
// another answer.
#[derive(Serialize, Deserialize)]
struct Learnt {
  key: String,
  named: Vec<PathBuf>,
}

/// The tops of the trees the checkout at `root` reads; none where they cannot be told.
pub(crate) fn read_by(root: &Path) -> Option<HashSet<PathBuf>> {
  let (folder, hash) = checkout_names(root);
  let name = fill_marks(&MAIN_COPY.read_trees_kept, &[("folder", &folder), ("hash", &hash)]);
  let kept = data_root().join("testbed").join(name);
  let known = std::fs::read(&kept)
    .ok()
    .and_then(|bytes| serde_json::from_slice::<Learnt>(&bytes).ok())
    .and_then(|learnt| {
      let trees = tops(&learnt.named);

      (key(root, &trees).as_ref() == Some(&learnt.key)).then_some(trees)
    });

  if let Some(trees) = known {
    return Some(trees.into_iter().collect());
  }

  let named = named_by(root)?;
  let trees = tops(&named);

  if let Some(key) = key(root, &trees) {
    keep(&kept, &Learnt { key, named });
  }

  Some(trees.into_iter().collect())
}

fn named_by(root: &Path) -> Option<Vec<PathBuf>> {
  let repo = Repository::read(root).ok()?;
  let built = outside_trees(root, root, Reach::Chained).ok()?;
  let declared = repo.declaration.test.sibling_trees.iter().map(|tree| root.join(tree));

  Some(built.into_iter().chain(declared).collect())
}

// The repositories' tops the named paths stand in now; one standing nowhere reads nothing.
fn tops(named: &[PathBuf]) -> Vec<PathBuf> {
  let mut tops: Vec<PathBuf> = named
    .iter()
    .filter_map(|tree| std::fs::canonicalize(tree).ok())
    .filter_map(|tree| std::fs::canonicalize(root_of(&tree)?).ok())
    .collect();

  tops.sort();
  tops.dedup();
  tops
}

// What the answer rests on: the manifests, locks and declaration of the checkout and of each tree read.
fn key(root: &Path, trees: &[PathBuf]) -> Option<String> {
  let named = [
    "ls-files",
    "-co",
    "--exclude-standard",
    "--",
    ":(glob)**/Cargo.toml",
    ":(glob)**/Cargo.lock",
    "testbed.toml",
  ];
  let mut hasher = Sha256::new();

  for tree in std::iter::once(root).chain(trees.iter().map(PathBuf::as_path)) {
    for file in git_lines(tree, &named).ok()? {
      let path = tree.join(file);

      hasher.update(path.as_os_str().as_encoded_bytes());
      hasher.update([0]);
      hasher.update(std::fs::read(&path).unwrap_or_default());
      hasher.update([0]);
    }
  }

  Some(format!("{:x}", hasher.finalize()))
}

// Renamed into place, so a reader never meets half of it; one not written is only learnt again.
fn keep(kept: &Path, learnt: &Learnt) {
  let Ok(written) = serde_json::to_vec(learnt) else { return };
  let beside = kept.with_extension(format!("{}.new", std::process::id()));
  let done = kept
    .parent()
    .map_or(Ok(()), std::fs::create_dir_all)
    .and_then(|()| std::fs::write(&beside, written))
    .and_then(|()| std::fs::rename(&beside, kept));

  if let Err(why) = done {
    eprintln!("{}: {why}", kept.display());
  }
}
