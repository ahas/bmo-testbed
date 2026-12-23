//! What moved outside a checkout's own change since its pass, and which of its crates that reaches
//! (docs/checks.md, 「The change check over several checkouts」). The checkout holds `app`, which depends on a
//! crate of another repository that depends on a third, and `other`, which takes a package from a registry.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_suite::outside_change::{Moved, MovedRepository, moved_since};

fn git(at: &Path, args: &[&str]) -> String {
  let done = Command::new("git")
    .args(args)
    .current_dir(at)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_SYSTEM", "/dev/null")
    .env("GIT_AUTHOR_NAME", "Test")
    .env("GIT_AUTHOR_EMAIL", "test@example.com")
    .env("GIT_COMMITTER_NAME", "Test")
    .env("GIT_COMMITTER_EMAIL", "test@example.com")
    .stdin(Stdio::null())
    .output()
    .expect("git runs");

  assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
  String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

fn write(dir: &Path, path: &str, text: &str) {
  let file = dir.join(path);

  std::fs::create_dir_all(file.parent().unwrap()).unwrap();
  std::fs::write(file, text).unwrap();
}

fn commit(dir: &Path) -> String {
  git(dir, &["add", "-A"]);
  git(dir, &["commit", "-qm", "a change"]);
  git(dir, &["rev-parse", "HEAD"])
}

fn package(dir: &Path, folder: &str, name: &str, dependencies: &str) {
  write(
    dir,
    &format!("{folder}/Cargo.toml"),
    &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n\n[dependencies]\n{dependencies}"),
  );
  write(dir, &format!("{folder}/src/lib.rs"), "");
}

fn lock(registry: &str, app_takes: &str, base_version: &str) -> String {
  let registry_package = |version: &str| {
    format!("[[package]]\nname = \"ext\"\nversion = \"{version}\"\nsource = \"registry+x\"\n\n")
  };

  format!(
    "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = [\"{app_takes}\", \"mid\"]\n\n\
     [[package]]\nname = \"base-core\"\nversion = \"{base_version}\"\n\n{}{}\
     [[package]]\nname = \"mid\"\nversion = \"0.1.0\"\ndependencies = [\"base-core\"]\n\n\
     [[package]]\nname = \"other\"\nversion = \"0.1.0\"\ndependencies = [\"ext {registry}\"]\n",
    registry_package(registry),
    registry_package("9.0.0"),
  )
}

// The checkout and the two repositories it reads, `base` keeping its workspace in a folder of its own.
struct Stand {
  _dir: tempfile::TempDir,
  own: PathBuf,
  base: PathBuf,
  passed: String,
  base_passed: String,
}

impl Stand {
  fn new() -> Self {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own");
    let mid = dir.path().join("mid");
    let base = dir.path().join("base");

    package(&base, "rust/core", "base-core", "");
    package(&base, "rust/extra", "base-extra", "");
    write(
      &base,
      "rust/Cargo.toml",
      "[workspace]\nmembers = [\"core\", \"extra\"]\nresolver = \"2\"\n",
    );
    package(&mid, ".", "mid", "base-core = { path = \"../base/rust/core\" }\n");
    package(&own, "app", "app", "mid = { path = \"../../mid\" }\n");
    package(&own, "other", "other", "");
    write(&own, "Cargo.toml", "[workspace]\nmembers = [\"app\", \"other\"]\nresolver = \"2\"\n");
    write(&own, "Cargo.lock", &lock("1.0.0", "ext 1.0.0", "0.1.0"));

    for repository in [&own, &base] {
      git(repository, &["init", "-q", "-b", "main"]);
    }

    let passed = commit(&own);
    let base_passed = commit(&base);

    Self {
      _dir: dir,
      own,
      base,
      passed,
      base_passed,
    }
  }

  // What moved since the pass once `base` holds a commit writing the files.
  fn after_base(&self, files: &[&str]) -> Moved {
    git(&self.base, &["reset", "-q", "--hard", &self.base_passed]);

    for file in files {
      write(&self.base, file, "// moved\n");
    }

    let to = commit(&self.base);

    moved_since(&self.own, &self.passed, &[self.repository(&to, false)])
  }

  fn repository(&self, to: &str, open: bool) -> MovedRepository {
    MovedRepository {
      top: self.base.clone(),
      folders: vec![PathBuf::from("rust")],
      from: self.base_passed.clone(),
      to: to.to_owned(),
      open,
    }
  }
}

fn reaching(crates: &[&str]) -> Moved {
  Moved::Reaching(crates.iter().map(|name| (*name).to_owned()).collect())
}

#[test]
fn only_what_a_build_reads_of_a_repository_outside_reaches_the_crates_that_depend_on_it() {
  let stand = Stand::new();

  assert_eq!(
    stand.after_base(&["docs/one.md", "rust/core/tests/one.rs", "rust/Cargo.lock"]),
    Moved::Nothing
  );
  assert_eq!(stand.after_base(&["rust/extra/src/lib.rs"]), reaching(&[]));
  // Through the repository between them.
  assert_eq!(stand.after_base(&["rust/core/src/lib.rs"]), reaching(&["app"]));
  // A file in no crate, the workspace's manifest among them, may be read by any of them.
  assert_eq!(stand.after_base(&["shared/words.md"]), reaching(&["app"]));
}

#[test]
fn what_cannot_be_told_counts_as_moved() {
  let stand = Stand::new();
  let open = moved_since(&stand.own, &stand.passed, &[stand.repository(&stand.base_passed, true)]);
  let unread = moved_since(&stand.own, &stand.passed, &[stand.repository("0123456789", false)]);

  assert_eq!(open, reaching(&["app"]));
  assert_eq!(unread, Moved::All);
}

#[test]
fn a_package_from_a_source_reaches_only_the_crates_that_build_against_what_moved() {
  let stand = Stand::new();
  let over = |lock: String| {
    write(&stand.own, "Cargo.lock", &lock);
    moved_since(&stand.own, &stand.passed, &[])
  };

  // A path package's version alone is what its own manifest says.
  assert_eq!(over(lock("1.0.0", "ext 1.0.0", "0.2.0")), Moved::Nothing);
  assert_eq!(over(lock("1.1.0", "ext 9.0.0", "0.1.0")), reaching(&["app", "other"]));
  assert_eq!(over(lock("1.0.0", "ext 9.0.0", "0.1.0")), reaching(&["app"]));
  assert_eq!(over("not a lock".to_owned()), Moved::All);
}
