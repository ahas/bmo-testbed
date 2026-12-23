//! What a check saw outside its checkout: the trees its build reads by a path and the sibling trees its
//! declaration names, as they are recorded with its run, and what a later check finds moved in them
//! (docs/checks.md, 「The change check over several checkouts」).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_client::{OutsideRepository, SeenCheckout};
use bmo_testbed_core::declaration::{Repository, root_of};
use bmo_testbed_deploy::expansion::{Reach, outside_roots};
use bmo_testbed_suite::check::Outside;
use bmo_testbed_suite::outside_change::{Moved, MovedRepository, lock_is_declared_read, moved_since};
use bmo_testbed_suite::workspace::git_lines;
use sha2::{Digest, Sha256};

/// One repository outside a checkout as it stands now: what is recorded of it, and where it is read.
pub(crate) struct Located {
  pub record: OutsideRepository,
  top: PathBuf,
  /// The folders of it the build reads, from its top.
  folders: Vec<PathBuf>,
  /// Whether the declaration names it as a sibling tree, which its tests may read any file of.
  declared: bool,
}

/// The repositories outside the checkout, one each, by name; none where one cannot be told.
pub(crate) fn located(repo: &Repository) -> Option<Vec<Located>> {
  let root = std::fs::canonicalize(&repo.root).ok()?;
  let built = if root.join("Cargo.toml").is_file() {
    outside_roots(&repo.root, &repo.root, Reach::Chained).ok()?
  } else {
    Vec::new()
  };
  let declared = repo.declaration.test.sibling_trees.iter().map(|tree| (repo.root.join(tree), true));
  let mut found: BTreeMap<PathBuf, (Vec<PathBuf>, bool)> = BTreeMap::new();

  for (tree, sibling) in built.into_iter().map(|tree| (tree, false)).chain(declared) {
    let tree = std::fs::canonicalize(tree).ok()?;
    let top = std::fs::canonicalize(root_of(&tree)?).ok()?;

    // A tree of the checkout's own repository is told by the checkout's own paths.
    if top == root {
      continue;
    }

    let folder = tree.strip_prefix(&top).ok()?.to_path_buf();
    let one = found.entry(top).or_default();

    one.0.push(folder);
    one.1 |= sibling;
  }

  let mut all: Vec<Located> = Vec::with_capacity(found.len());

  for (top, (folders, declared)) in found {
    let folder_name = top.file_name()?.to_string_lossy().into_owned();
    let repository = Repository::read(&top).map_or(folder_name, |there| there.name());

    if all.iter().any(|one| one.record.repository == repository) {
      return None;
    }

    all.push(Located {
      record: OutsideRepository {
        repository,
        commit: commit_named(&top, "HEAD")?,
        open: open_digest(&top)?,
      },
      top,
      folders,
      declared,
    });
  }

  Some(all)
}

/// What the checkout's pass leaves to be judged outside its own paths, `now` as it stands: none where the
/// pass is nothing to stand on, a repository it read having come, gone or stopped being told, or a declared
/// sibling tree having moved.
pub(crate) fn outside_since(
  repo: &Repository,
  pass: &SeenCheckout,
  now: &SeenCheckout,
  located: Option<&[Located]>,
) -> Option<Outside> {
  let unjudged = |moved| {
    Some(Outside {
      moved,
      lock_answered: false,
    })
  };

  // A run written before the record held the repositories tells only whether a tree moved.
  let Some(before) = &pass.outside else {
    return unjudged(if now.trees.is_none() || now.trees != pass.trees {
      Moved::All
    } else {
      Moved::Nothing
    });
  };
  let located = located?;

  if now.trees.is_none() {
    return unjudged(Moved::All);
  }

  if before.len() != located.len() {
    return None;
  }

  let mut moved = Vec::new();

  for one in located {
    let was = before.iter().find(|was| was.repository == one.record.repository)?;

    if *was == one.record {
      continue;
    }

    if one.declared {
      return None;
    }

    moved.push(MovedRepository {
      top: one.top.clone(),
      folders: one.folders.clone(),
      from: was.commit.clone(),
      to: one.record.commit.clone(),
      open: was.open.is_some() || one.record.open.is_some(),
    });
  }

  Some(Outside {
    moved: moved_since(&repo.root, &pass.head, &moved),
    lock_answered: !lock_is_declared_read(repo),
  })
}

/// The commit a name resolves to in the checkout; none where it resolves to none.
pub(crate) fn commit_named(root: &Path, named: &str) -> Option<String> {
  git_lines(root, &["rev-parse", "--verify", "--quiet", &format!("{named}^{{commit}}")])
    .ok()
    .and_then(|lines| lines.into_iter().next())
}

// The trees outside the checkout its build reads by a path, in order, each as its commit, followed by a digest
// of what it holds that the commit does not; none where one cannot be told, or where the checkout holds
// untracked files, which its own commit does not hold.
pub(crate) fn seen_trees(root: &Path) -> Option<Vec<String>> {
  let untracked = git_lines(root, &["ls-files", "--others", "--exclude-standard"]).ok()?;

  if !untracked.is_empty() {
    return None;
  }

  let outside = if root.join("Cargo.toml").is_file() {
    outside_roots(root, root, Reach::Chained).ok()?
  } else {
    Vec::new()
  };
  let mut commits = Vec::with_capacity(outside.len());

  for tree in outside {
    let commit = commit_named(&tree, "HEAD")?;

    commits.push(match open_digest(&tree)? {
      Some(digest) => format!("{commit}+{digest}"),
      None => commit,
    });
  }

  commits.sort();
  commits.dedup();
  Some(commits)
}

// A digest of the changes to a tree's tracked files and of each untracked file's path and content: the inner
// none where it holds neither, the outer where they cannot be told, as of a repository nested in it or of a
// submodule with changes of its own.
pub(crate) fn open_digest(tree: &Path) -> Option<Option<String>> {
  let changed =
    git_bytes(tree, &["diff", "--binary", "--no-ext-diff", "--no-textconv", "HEAD", "--", "."])?;
  let untracked = git_bytes(tree, &["ls-files", "-z", "--others", "--exclude-standard", "--", "."])?;

  if changed.is_empty() && untracked.is_empty() {
    return Some(None);
  }

  if changed
    .split(|byte| *byte == b'\n')
    .any(|line| line.starts_with(b"+Subproject commit ") && line.ends_with(b"-dirty"))
  {
    return None;
  }

  let mut digest = Sha256::new();
  let mut take = |part: &[u8]| {
    digest.update((part.len() as u64).to_le_bytes());
    digest.update(part);
  };

  take(&changed);

  for name in untracked.split(|byte| *byte == 0).filter(|name| !name.is_empty()) {
    let path = tree.join(OsStr::from_bytes(name));
    let kind = std::fs::symlink_metadata(&path).ok()?.file_type();

    take(name);

    if kind.is_symlink() {
      take(std::fs::read_link(&path).ok()?.as_os_str().as_bytes());
    } else if kind.is_file() {
      take(&std::fs::read(&path).ok()?);
    } else {
      return None;
    }
  }

  Some(Some(format!("{:x}", digest.finalize())))
}

// What a git command in a folder printed, byte for byte; none where it did not end 0.
fn git_bytes(at: &Path, args: &[&str]) -> Option<Vec<u8>> {
  let done = Command::new("git")
    .args(args)
    .current_dir(at)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()?;

  done.status.success().then_some(done.stdout)
}
