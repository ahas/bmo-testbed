//! A sibling a checkout builds on that now resolves elsewhere: the record of where each resolves, the packages of
//! the sibling's repository named once it moves, and Cargo's record of those packages alone forgotten.

use std::collections::BTreeSet;
use std::path::Path;

use bmo_testbed_suite::moved_siblings::{
  OUTSIDE_RECORD_NAME, forget, forget_moved_siblings, of_package, outside_sources, package_names,
};

use crate::stand::{git, write};

// A repository of a library workspace of two packages, its manifests tracked.
fn library(at: &Path) {
  write(at, "Cargo.toml", "[workspace]\nmembers = [\"client\", \"chain\"]\n");
  write(
    at,
    "client/Cargo.toml",
    "[package]\nname = \"lib-client\"\n[dependencies]\nlib-chain = { path = \"../chain\" }\n",
  );
  write(at, "chain/Cargo.toml", "[package]\nname = \"lib-chain\"\n");
  git(at, &["init", "-q"]);
  git(at, &["add", "."]);
}

struct Layout {
  root: tempfile::TempDir,
}

impl Layout {
  // A base library under `real/base/lib`, a lent checkout of it elsewhere, and a consumer in a tree whose `base` is
  // a link to the real one, naming the library's client by a path outside it.
  fn new() -> Self {
    let root = tempfile::tempdir().unwrap();
    let at = root.path();

    library(&at.join("real/base/lib"));
    library(&at.join("lent/lib"));
    write(
      &at.join("tree/services/app"),
      "Cargo.toml",
      "[package]\nname = \"app\"\n[dependencies]\nlib-client = { path = \"../../base/lib/client\" }\n",
    );
    git(&at.join("tree/services/app"), &["init", "-q"]);
    std::os::unix::fs::symlink(at.join("real/base"), at.join("tree/base")).unwrap();

    Self { root }
  }

  fn app(&self) -> std::path::PathBuf {
    self.root.path().join("tree/services/app")
  }

  // The tree's `base` made a folder whose `lib` links to the lent checkout.
  fn lend(&self) {
    let base = self.root.path().join("tree/base");

    std::fs::remove_file(&base).unwrap();
    std::fs::create_dir(&base).unwrap();
    std::os::unix::fs::symlink(self.root.path().join("lent/lib"), base.join("lib")).unwrap();
  }
}

fn fingerprints(target: &Path, entries: &[&str]) {
  for entry in entries {
    std::fs::create_dir_all(target.join("debug/.fingerprint").join(entry)).unwrap();
  }
}

fn standing(target: &Path) -> BTreeSet<String> {
  std::fs::read_dir(target.join("debug/.fingerprint"))
    .unwrap()
    .flatten()
    .map(|entry| entry.file_name().to_string_lossy().into_owned())
    .collect()
}

#[test]
fn a_sibling_is_recorded_by_its_path_beside_the_checkout_and_the_folder_it_resolves_to() {
  let layout = Layout::new();
  let real = std::fs::canonicalize(layout.root.path().join("real/base/lib/client")).unwrap();
  let named = layout.root.path().join("tree/base/lib/client");

  assert_eq!(outside_sources(&layout.app()), format!("{}\t{}", named.display(), real.display()));
}

#[test]
fn the_packages_of_a_sibling_are_every_package_its_repository_tracks() {
  let layout = Layout::new();
  let names = package_names(&layout.root.path().join("lent/lib/client"));

  assert_eq!(names, BTreeSet::from(["lib-client".to_owned(), "lib-chain".to_owned()]));
}

#[test]
fn only_an_entry_of_the_package_s_name_and_a_hash_is_the_package_s() {
  assert!(of_package("lib-chain-0123456789abcdef", "lib-chain"));
  assert!(!of_package("lib-chain-extra-0123456789abcdef", "lib-chain"));
  assert!(!of_package("lib-chain", "lib-chain"));
}

#[test]
fn a_sibling_resolving_elsewhere_has_its_packages_compiled_again_and_nothing_else() {
  let layout = Layout::new();
  let target = tempfile::tempdir().unwrap();
  let entries = [
    "app-00aa11bb22cc33dd",
    "lib-chain-0123456789abcdef",
    "lib-client-fedcba9876543210",
    "serde-1111",
  ];

  fingerprints(target.path(), &entries);

  // The first build only records where the sibling resolves.
  forget_moved_siblings(&layout.app(), target.path());

  assert_eq!(standing(target.path()).len(), entries.len());
  assert!(target.path().join(OUTSIDE_RECORD_NAME).exists());

  // Resolving where it did, nothing is forgotten.
  forget_moved_siblings(&layout.app(), target.path());

  assert_eq!(standing(target.path()).len(), entries.len());

  // Lent, the library's packages are compiled again, and so again once it reads the base once more.
  layout.lend();
  forget_moved_siblings(&layout.app(), target.path());

  assert_eq!(
    standing(target.path()),
    BTreeSet::from(["app-00aa11bb22cc33dd".to_owned(), "serde-1111".to_owned()])
  );

  fingerprints(target.path(), &entries[1..3]);
  std::fs::remove_dir_all(layout.root.path().join("tree/base")).unwrap();
  std::os::unix::fs::symlink(layout.root.path().join("real/base"), layout.root.path().join("tree/base"))
    .unwrap();
  forget_moved_siblings(&layout.app(), target.path());

  assert!(!standing(target.path()).contains("lib-chain-0123456789abcdef"));
}

#[test]
fn a_package_named_is_forgotten_in_every_profile() {
  let target = tempfile::tempdir().unwrap();

  let profiles = [
    "debug",
    "release",
    "x86_64-unknown-linux-gnu/debug",
    "projects/app-0123456789ab/debug",
    "projects/app-0123456789ab/x86_64-pc-windows-gnu/debug",
  ];

  for profile in profiles {
    std::fs::create_dir_all(target.path().join(profile).join(".fingerprint/lib-chain-abc123")).unwrap();
  }

  forget(target.path(), &BTreeSet::from(["lib-chain".to_owned()]));

  for profile in profiles {
    assert!(!target.path().join(profile).join(".fingerprint/lib-chain-abc123").exists(), "{profile}");
  }
}

#[test]
fn a_named_package_s_unit_folders_lose_their_fingerprints_alone() {
  let target = tempfile::tempdir().unwrap();
  let profiles = ["debug", "x86_64-unknown-linux-gnu/debug"];
  let unit = |profile: &str, package: &str| {
    target.path().join(profile).join("build").join(package).join("0123456789abcdef")
  };

  for profile in profiles {
    for package in ["lib-chain", "lib-chain-extra"] {
      for inside in ["fingerprint", "out"] {
        std::fs::create_dir_all(unit(profile, package).join(inside)).unwrap();
      }
    }
  }

  forget(target.path(), &BTreeSet::from(["lib-chain".to_owned()]));

  for profile in profiles {
    assert!(!unit(profile, "lib-chain").join("fingerprint").exists(), "{profile}");
    assert!(unit(profile, "lib-chain").join("out").exists(), "{profile}");
    assert!(unit(profile, "lib-chain-extra").join("fingerprint").exists(), "{profile}");
  }
}
