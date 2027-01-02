//! A runner's build cache (docs/boundary.md, 「`runner-cache`」 and 「GitHub Actions' runners」): the key it is
//! saved under, and the key's family the sender names.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use bmo_testbed_cli::placement::runners::tools;
use bmo_testbed_cli::runner::{Plan, PlanTestbed, PlanTools};

use crate::close_bench::write;
use crate::stand::{Ran, checkout, git, ran, testbed};

const FAMILY: &str = "runner-1.0.0-0123456789abcdef";

// A runner's home holding the bench's repository, its store and its Cargo home.
struct Runner {
  dir: tempfile::TempDir,
}

impl Runner {
  fn new() -> Self {
    let runner = Self {
      dir: tempfile::tempdir().unwrap(),
    };
    let main = runner.path().join("bench/main");
    let lock: String = ["dep", "more", "late"]
      .map(|name| format!("[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\nsource = \"registry+x\"\n"))
      .concat();

    checkout(&main, "testbed = 0\n");
    write(&main, "Cargo.lock", &lock);
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "lock"]);

    let plan = Plan {
      testbed: PlanTestbed {
        commit: String::new(),
        release: String::new(),
      },
      repositories: Vec::new(),
      main: "main".to_owned(),
      cache: FAMILY.to_owned(),
      tools: PlanTools {
        rust: "1.0.0".to_owned(),
        bun: "latest".to_owned(),
      },
      programs: Vec::new(),
      holds: false,
      browsers: Vec::new(),
      jobs: Vec::new(),
      keep: Vec::new(),
    };

    write(runner.path(), "plan.json", &serde_json::to_string(&plan).unwrap());
    runner
  }

  fn path(&self) -> &Path {
    self.dir.path()
  }

  // A finished unit of the crate `name` in the store, built after those of a lower `hash`.
  fn holds(&self, name: &str, hash: u8) -> PathBuf {
    let debug = self.path().join("store/debug");
    let unit = format!("{name}-{}", format!("{hash:02x}").repeat(8));
    let source = self.path().join(format!("cargo/registry/src/index/{name}-1.0.0/src/lib.rs"));

    write(&debug, &format!(".fingerprint/{unit}/lib"), &format!("{hash:02x}").repeat(8));
    write(&debug, &format!(".fingerprint/{unit}/lib.json"), "{\"deps\":[]}");
    write(&debug, &format!(".fingerprint/{unit}/shared-unit.json"), "{\"id\":\"a\",\"with\":{}}");
    write(&debug, &format!("deps/{unit}.d"), &format!("out: {}\n", source.display()));
    write(&debug, &format!("deps/lib{unit}.rlib"), name);
    write(&debug, &format!(".fingerprint/{unit}/invoked.timestamp"), "");
    File::open(debug.join(format!(".fingerprint/{unit}/invoked.timestamp")))
      .unwrap()
      .set_modified(UNIX_EPOCH + Duration::from_secs(u64::from(hash)))
      .unwrap();
    debug.join(format!("deps/lib{unit}.rlib"))
  }

  fn run(&self, restored: &str, on_a_runner: bool) -> Ran {
    let words = ["runner-cache", "--plan", "plan.json", "--restored", restored];
    let mut command = testbed(self.path(), &self.path().join("data"), &words);

    command
      .env("HOME", self.path())
      .env("BMO_CARGO_TARGET_DIR", self.path().join("store"))
      .env("CARGO_HOME", self.path().join("cargo"))
      .env_remove("GITHUB_ACTIONS");

    if on_a_runner {
      command.env("GITHUB_ACTIONS", "true");
    }

    ran(&mut command)
  }

  fn key(&self, restored: &str) -> String {
    let done = self.run(restored, true);

    assert_eq!(done.code, 0, "{}", done.err);
    done.out.trim_end().strip_prefix("key=").unwrap().to_owned()
  }
}

#[test]
fn only_a_store_that_holds_something_new_is_saved() {
  let runner = Runner::new();

  assert_eq!(runner.key(""), "");

  runner.holds("dep", 1);

  let first = runner.key("");
  let saved = format!("{first}-77");

  assert!(first.starts_with(&format!("{FAMILY}-")), "{first}");
  assert_eq!(runner.key(&saved), "");

  runner.holds("more", 2);

  let grown = runner.key(&saved);

  assert!(grown.starts_with(&format!("{FAMILY}-")) && grown != first, "{grown}");
}

#[test]
fn downloaded_crates_no_lock_names_are_removed() {
  let runner = Runner::new();
  let file = |name: &str| runner.path().join(format!("cargo/registry/cache/index/{name}.crate"));

  for name in ["dep-1.0.0", "gone-1.0.0"] {
    write(runner.path(), &format!("cargo/registry/cache/index/{name}.crate"), "bytes");
  }

  runner.key("");

  assert!(file("dep-1.0.0").exists() && !file("gone-1.0.0").exists());
}

#[test]
fn outside_a_runner_nothing_is_removed() {
  let runner = Runner::new();

  write(runner.path(), "store/debug/deps/loose.o", "own");

  let done = runner.run("", false);

  assert_eq!(done.code, 2);
  assert!(runner.path().join("store/debug/deps/loose.o").exists());
}

// Saved each time, the two halves a size cannot hold would replace one another without end.
#[test]
fn a_store_cut_for_its_size_twice_is_not_saved_again() {
  let runner = Runner::new();
  // A sparse file: its length alone counts.
  let great =
    |library: PathBuf| File::options().write(true).open(library).unwrap().set_len(4 << 30).unwrap();

  great(runner.holds("more", 1));
  runner.holds("dep", 2);

  let first = runner.key("");

  assert!(!first.is_empty());

  great(runner.holds("more", 3));
  runner.holds("late", 4);

  assert_eq!(runner.key(&format!("{first}-77")), "");
}

#[test]
fn the_caches_family_follows_the_outside_crates_alone() {
  let dir = tempfile::tempdir().unwrap();
  let family = |own: &str, outside: &str| {
    let lock = format!(
      "[[package]]\nname = \"mine\"\nversion = \"{own}\"\n[[package]]\nname = \"dep\"\nversion = \
       \"{outside}\"\nsource = \"registry+x\"\n"
    );

    write(dir.path(), "Cargo.lock", &lock);
    tools(dir.path()).unwrap().1
  };
  let first = family("0.1.0", "1.0.0");

  assert_eq!(family("0.2.0", "1.0.0"), first);
  assert_ne!(family("0.1.0", "1.0.1"), first);
}

// A crate fetched anew changes no unit, and would be fetched on every runner were the store not saved.
#[test]
fn a_locked_crate_new_to_the_cache_saves_it_with_no_unit_new() {
  let runner = Runner::new();
  let main = runner.path().join("bench/main");
  let lock = |version: &str| {
    format!("[[package]]\nname = \"other\"\nversion = \"{version}\"\nsource = \"registry+x\"\n")
  };

  runner.holds("dep", 1);
  write(&main, "inner/Cargo.lock", &lock("1.0.0"));
  git(&main, &["add", "."]);

  let saved = format!("{}-77", runner.key(""));

  assert_eq!(runner.key(&saved), "");

  write(&main, "inner/Cargo.lock", &lock("1.0.1"));

  assert!(runner.key(&saved).starts_with(&format!("{FAMILY}-")));
}
