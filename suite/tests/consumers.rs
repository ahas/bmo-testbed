//! Which registered checkouts a change of shared crates reaches, read through git with no Cargo run.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bmo_testbed_suite::consumers::{Changed, Reached, affected_consumers};

use crate::stand::{git, write};

fn package(name: &str, rest: &str) -> String {
  format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n{rest}")
}

fn commit(at: &Path) -> String {
  git(at, &["add", "-A"]);
  git(at, &["commit", "-q", "--allow-empty", "-m", "step"]);
  git(at, &["rev-parse", "HEAD"])
}

// A repository on `main` holding `files` beside its declaration and its lock.
fn repository(root: &Path, name: &str, files: &[(&str, String)]) -> PathBuf {
  let at = root.join(name);

  write(&at, "testbed.toml", &format!("testbed = 0\nname = \"{name}\"\n"));
  write(&at, "Cargo.lock", "");

  for (file, text) in files {
    write(&at, file, text);
  }

  git(&at, &["init", "-q", "-b", "main"]);
  commit(&at);
  at
}

// `shared` holds two crates and a nested repository's place; `direct` reads one through its workspace's table,
// `through` reads `middle`, which reads it, and `apart` reads `middle` in its tests alone.
fn machine(root: &Path) -> (PathBuf, PathBuf) {
  let shared = repository(
    root,
    "shared",
    &[
      ("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n".to_owned()),
      ("crates/used/Cargo.toml", package("used", "")),
      ("crates/used/src/lib.rs", String::new()),
      ("crates/unused/Cargo.toml", package("unused", "")),
      ("crates/unused/src/lib.rs", String::new()),
      ("README.md", String::new()),
    ],
  );

  repository(
    root,
    "direct",
    &[
      (
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\"]\n[workspace.dependencies]\nused = { path = \"../shared/crates/used\" }\n"
          .to_owned(),
      ),
      ("app/Cargo.toml", package("direct", "[dependencies]\nused.workspace = true\n")),
    ],
  );
  repository(
    root,
    "middle",
    &[(
      "Cargo.toml",
      package("middle", "[dependencies]\nused = { path = \"../shared/crates/used\" }\n"),
    )],
  );
  repository(
    root,
    "through",
    &[("Cargo.toml", package("through", "[dependencies]\nmiddle = { path = \"../middle\" }\n"))],
  );
  repository(
    root,
    "helper",
    &[(
      "Cargo.toml",
      package("helper", "[dev-dependencies]\nused = { path = \"../shared/crates/used\" }\n"),
    )],
  );
  repository(
    root,
    "apart",
    &[("Cargo.toml", package("apart", "[dependencies]\nhelper = { path = \"../helper\" }\n"))],
  );

  let registry = root.join("checkouts.toml");

  // The folder above them all is registered too, as an umbrella checkout is.
  git(root, &["init", "-q", "-b", "main"]);
  git(root, &["commit", "-q", "--allow-empty", "-m", "step"]);
  std::fs::write(
    &registry,
    "checkouts = [\".\", \"shared\", \"direct\", \"middle\", \"through\", \"helper\", \"apart\", \"gone\"]\n",
  )
  .unwrap();
  (shared, registry)
}

// What a change of `shared` made by `edit` reaches.
fn reached(edit: impl Fn(&Path)) -> Reached {
  let dir = tempfile::tempdir().unwrap();
  let (shared, registry) = machine(dir.path());
  let base = git(&shared, &["rev-parse", "HEAD"]);
  let work = dir.path().join("work");

  git(&shared, &["worktree", "add", "-q", "-b", "work", work.to_str().unwrap()]);
  edit(&work);

  let changed = Changed {
    name: "shared".to_owned(),
    checkout: work.clone(),
    base,
    head: commit(&work),
  };

  affected_consumers(&[changed], &registry, &HashMap::new()).unwrap()
}

fn names(reached: &Reached) -> Vec<&str> {
  reached.consumers.iter().map(|one| one.name.as_str()).collect()
}

#[test]
fn a_changed_crate_reaches_who_reads_it_directly_through_another_or_through_a_workspace_entry() {
  let found = reached(|work| write(work, "crates/used/src/lib.rs", "pub fn added() {}\n"));

  // `helper` reads it in its own tests, which `apart` never builds.
  assert_eq!(names(&found), ["direct", "helper", "middle", "through"]);

  let through = found.consumers.iter().find(|one| one.name == "through").unwrap();

  assert_eq!(
    (through.reads.clone(), through.changed.clone()),
    (vec!["middle".to_owned(), "shared".to_owned()], vec!["shared".to_owned()])
  );

  let sources: Vec<&str> = found.sources.iter().map(|one| one.name.as_str()).collect();

  assert_eq!(sources, ["direct", "helper", "middle", "shared", "through"]);

  let shared = found.sources.iter().find(|one| one.name == "shared").unwrap();

  assert!(shared.checkout.ends_with("work") && shared.root.ends_with("shared"), "{shared:?}");
}

#[test]
fn a_removed_crate_still_reaches_who_names_it() {
  let found = reached(|work| std::fs::remove_dir_all(work.join("crates/used")).unwrap());

  assert_eq!(names(&found), ["direct", "helper", "middle", "through"]);
}

#[test]
fn a_crate_nobody_reads_its_tests_and_documents_reach_nobody() {
  let found = reached(|work| {
    write(work, "crates/unused/src/lib.rs", "pub fn added() {}\n");
    write(work, "crates/used/tests/main.rs", "#[test]\nfn added() {}\n");
    write(work, "README.md", "More.\n");
  });

  assert_eq!(
    found,
    Reached {
      sources: Vec::new(),
      ..Reached::default()
    }
  );
}

// `client` is reached twice, as a member and back through `other`, which `server` reads.
#[test]
fn a_consumers_own_crate_keeps_its_development_dependencies_when_another_repository_reads_it_back() {
  let dir = tempfile::tempdir().unwrap();
  let (shared, registry) = machine(dir.path());

  repository(
    dir.path(),
    "other",
    &[(
      "Cargo.toml",
      package("other", "[dependencies]\nclient = { path = \"../back/client\" }\n"),
    )],
  );
  repository(
    dir.path(),
    "back",
    &[
      ("Cargo.toml", "[workspace]\nmembers = [\"client\", \"server\"]\n".to_owned()),
      (
        "client/Cargo.toml",
        package("client", "[dev-dependencies]\nused = { path = \"../../shared/crates/used\" }\n"),
      ),
      (
        "server/Cargo.toml",
        package("server", "[dependencies]\nother = { path = \"../../other\" }\n"),
      ),
    ],
  );
  std::fs::write(&registry, "checkouts = [\"shared\", \"back\"]\n").unwrap();

  let base = git(&shared, &["rev-parse", "HEAD"]);

  write(&shared, "crates/used/src/lib.rs", "pub fn added() {}\n");

  let changed = Changed {
    name: "shared".to_owned(),
    checkout: shared.clone(),
    base,
    head: commit(&shared),
  };

  assert_eq!(names(&affected_consumers(&[changed], &registry, &HashMap::new()).unwrap()), ["back"]);
}
