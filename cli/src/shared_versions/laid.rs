//! The scratch tree `shared-versions` solves in: each registered checkout's manifests and locks laid at the
//! place its siblings name it by, a given checkout's as its working tree holds them and every other's as its
//! main branch does, so a path dependency reads what the move is moving. Source files stand empty, which is
//! all Cargo needs of them to resolve.

use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_suite::files::checkout_files;
use bmo_testbed_suite::quick::files::is_recorded;
use bmo_testbed_suite::quick::shared_versions::git_fed;

const MANIFEST: &str = "Cargo.toml";
const LOCK: &str = "Cargo.lock";
const CARGO_SETTINGS: [&str; 4] =
  [".cargo/config.toml", ".cargo/config", "rust-toolchain.toml", "rust-toolchain"];
const SOURCE_SUFFIX: &str = ".rs";
const SUBMODULE: &str = "commit";

fn file_name(path: &str) -> &str {
  path.rsplit('/').next().unwrap_or_default()
}

// Whether Cargo reads the file's words to resolve a workspace.
fn read_whole(path: &str) -> bool {
  [MANIFEST, LOCK].contains(&file_name(path)) || CARGO_SETTINGS.iter().any(|one| path.ends_with(one))
}

fn wanted(path: &str) -> bool {
  read_whole(path) || path.ends_with(SOURCE_SUFFIX)
}

/// Where the checkout standing at `place` is laid under `scratch`.
pub fn mirrored(scratch: &Path, place: &Path) -> PathBuf {
  scratch.join(place.strip_prefix("/").unwrap_or(place))
}

fn write(at: &Path, bytes: &[u8]) -> Result<(), String> {
  let made = at
    .parent()
    .map_or(Ok(()), std::fs::create_dir_all)
    .and_then(|()| std::fs::write(at, bytes));

  made.map_err(|why| format!("{}: {why}", at.display()))
}

/// The working tree of `checkout` laid as `tree`: the files it wrote, the paths from its root.
pub fn lay_working(checkout: &Path, tree: &Path) -> Result<Vec<String>, String> {
  let mut laid = Vec::new();

  for path in checkout_files(checkout).into_iter().filter(|path| wanted(path)) {
    let at = checkout.join(&path);

    if !at.is_file() {
      continue;
    }

    let bytes = if read_whole(&path) {
      std::fs::read(&at).map_err(|why| format!("{}: {why}", at.display()))?
    } else {
      Vec::new()
    };

    write(&tree.join(&path), &bytes)?;
    laid.push(path);
  }

  Ok(laid)
}

/// The head of the main branch `repository`'s declaration names, laid as `tree`: the files it wrote.
pub fn lay_main(repository: &Repository, tree: &Path) -> Result<Vec<String>, String> {
  let root = &repository.root;
  let head = MainBranch::new(root, &repository.declaration.check.main).head()?;
  let listed = git_fed(root, &["ls-tree", "-r", "-z", "--full-tree", &head], None)?;
  let mut laid = Vec::new();

  for entry in String::from_utf8_lossy(&listed).split('\0') {
    let Some((about, path)) = entry.split_once('\t') else {
      continue;
    };
    let mut about = about.split(' ').skip(1);
    let (Some(kind), Some(object)) = (about.next(), about.next()) else {
      continue;
    };

    if kind == SUBMODULE || !wanted(path) {
      continue;
    }

    let bytes = if read_whole(path) {
      git_fed(root, &["cat-file", "blob", object], None)?
    } else {
      Vec::new()
    };

    write(&tree.join(path), &bytes)?;
    laid.push(path.to_owned());
  }

  Ok(laid)
}

/// The files of `laid` named `name` that no `exclude` glob reaches, recorded input left out.
pub fn named<'a>(laid: &'a [String], name: &str, exclude: &[String]) -> Vec<&'a str> {
  laid
    .iter()
    .map(String::as_str)
    .filter(|path| {
      file_name(path) == name
        && !is_recorded(path)
        && !exclude.iter().any(|glob| bmo_testbed_core::declaration::glob_matches(glob, path))
    })
    .collect()
}

/// Every manifest of `laid` the check reads.
pub fn manifests<'a>(laid: &'a [String], exclude: &[String]) -> Vec<&'a str> {
  named(laid, MANIFEST, exclude)
}

/// Every lock of `laid` the check reads.
pub fn locks<'a>(laid: &'a [String], exclude: &[String]) -> Vec<&'a str> {
  named(laid, LOCK, exclude)
}
