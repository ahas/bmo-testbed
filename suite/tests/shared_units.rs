// The machine's store of registry units: what a passed build gives it and what a checkout is laid from it
// (docs/deploy.md, 「The Cargo build directory」).

use std::fs::{File, FileTimes};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use bmo_testbed_suite::cargo::CargoInvocation;
use bmo_testbed_suite::shared_units::{
  GIVEN_NAME, KeptUnits, LAID_NAME, LockedCrates, Sharing, keep_locked_units, usable_units,
};

use crate::stand::{words, write};

struct Machine {
  scratch: tempfile::TempDir,
}

impl Machine {
  fn new() -> Self {
    let machine = Self {
      scratch: tempfile::tempdir().unwrap(),
    };
    let registry = |name: &str| {
      format!("[[package]]\nname = \"{name}\"\nversion = \"1.0.0\"\nsource = \"registry+x\"\n")
    };
    let lock = format!(
      "{}{}{}[[package]]\nname = \"mine\"\nversion = \"0.1.0\"\n",
      registry("dep"),
      registry("user"),
      registry("other")
    );

    write(&machine.tree(), "Cargo.lock", &lock);
    machine
  }

  fn tree(&self) -> PathBuf {
    self.scratch.path().join("tree")
  }

  fn store(&self) -> PathBuf {
    self.scratch.path().join("build")
  }

  fn checkout(&self, name: &str) -> Sharing {
    Sharing {
      tree: self.tree(),
      build_dir: self.store().join("checkouts").join(name),
      store: self.store(),
      cargo_home: self.scratch.path().join("home"),
      profiles: vec![PathBuf::from("debug")],
    }
  }

  // A finished unit of `package` built on the units of `deps`, its root source in the Cargo home or, for a
  // path package, in the tree.
  fn built(&self, at: &Sharing, package: &str, deps: &[&str]) {
    let profile = at.build_dir.join("debug");
    let hash = hash_of(package);
    let fingerprint = profile.join(".fingerprint").join(format!("{package}-{hash}"));
    let home = if package == "mine" { self.tree() } else { at.cargo_home.join("registry/src/index") };
    let folder = if package == "mine" { package.to_owned() } else { format!("{package}-1.0.0") };
    let on: Vec<String> = deps.iter().map(|dep| format!("[0,\"{dep}\",false,{}]", value_of(dep))).collect();
    let recorded: String =
      value_of(package).to_le_bytes().iter().map(|byte| format!("{byte:02x}")).collect();

    write(&fingerprint, "lib", &recorded);
    write(&fingerprint, "lib.json", &format!("{{\"deps\":[{}]}}", on.join(",")));
    write(
      &profile,
      &format!("deps/{package}-{hash}.d"),
      &format!("out: {}\n", home.join(folder).join("lib.rs").display()),
    );
    write(&profile, &format!("deps/lib{package}-{hash}.rlib"), package);
  }
}

fn value_of(package: &str) -> u64 {
  package.bytes().fold(7, |value, byte| value * 131 + u64::from(byte))
}

fn hash_of(package: &str) -> String {
  format!("{:016x}", value_of(package))
}

fn library(profile_of: &Path, package: &str) -> PathBuf {
  profile_of.join(format!("debug/deps/lib{package}-{}.rlib", hash_of(package)))
}

fn fingerprint(profile_of: &Path, package: &str) -> PathBuf {
  profile_of.join(format!("debug/.fingerprint/{package}-{}", hash_of(package)))
}

fn inode(path: &Path) -> u64 {
  std::fs::metadata(path).unwrap().ino()
}

fn started(at: &Sharing, package: &str, seconds: u64) {
  let path = fingerprint(&at.build_dir, package).join("invoked.timestamp");

  std::fs::write(&path, "").unwrap();
  File::open(path)
    .unwrap()
    .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
    .unwrap();
}

// Dates the unit's hash file after whatever was just given, past the filesystem's coarse clock.
fn written_later(at: &Sharing, package: &str) {
  File::open(fingerprint(&at.build_dir, package).join("lib"))
    .unwrap()
    .set_modified(std::time::SystemTime::now() + Duration::from_secs(60))
    .unwrap();
}

fn quiet(line: &str) {
  panic!("{line}");
}

// What the compiler does through the wrapper: the shared output unlinked and written anew.
fn compile_again(at: &Sharing, package: &str) {
  let path = library(&at.build_dir, package);

  std::fs::remove_file(&path).unwrap();
  std::fs::write(path, "again").unwrap();
}

#[test]
fn a_path_package_and_what_is_built_on_it_are_not_given() {
  let machine = Machine::new();
  let first = machine.checkout("first");

  machine.built(&first, "mine", &[]);
  machine.built(&first, "user", &["mine"]);
  machine.built(&first, "dep", &[]);
  first.give(&mut quiet);

  assert!(library(&machine.store(), "dep").exists());
  assert!(!library(&machine.store(), "mine").exists());
  assert!(!library(&machine.store(), "user").exists());
}

#[test]
fn a_unit_built_on_another_version_than_the_stores_is_not_given() {
  let machine = Machine::new();
  let (first, second) = (machine.checkout("first"), machine.checkout("second"));

  machine.built(&first, "dep", &[]);
  first.give(&mut quiet);
  machine.built(&second, "dep", &[]);
  machine.built(&second, "user", &["dep"]);
  second.give(&mut quiet);

  assert!(!library(&machine.store(), "user").exists());
  assert_eq!(inode(&library(&machine.store(), "dep")), inode(&library(&first.build_dir, "dep")));
}

#[test]
fn a_unit_compiled_before_its_dependency_was_compiled_again_is_not_given() {
  let machine = Machine::new();
  let first = machine.checkout("first");

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  started(&first, "dep", 2_000);
  started(&first, "user", 1_000);
  first.give(&mut quiet);

  assert!(library(&machine.store(), "dep").exists());
  assert!(!library(&machine.store(), "user").exists());
}

#[test]
fn a_build_that_built_no_registry_unit_gives_nothing() {
  let machine = Machine::new();
  let first = machine.checkout("first");

  machine.built(&first, "dep", &[]);
  first.give(&mut quiet);
  std::fs::remove_dir_all(machine.store().join("debug")).unwrap();
  first.give(&mut quiet);

  assert!(!library(&machine.store(), "dep").exists());

  written_later(&first, "dep");
  first.give(&mut quiet);

  assert!(library(&machine.store(), "dep").exists());
}

#[test]
fn a_new_checkout_is_laid_links_and_the_times_cargo_judges_by() {
  let machine = Machine::new();
  let (first, second) = (machine.checkout("first"), machine.checkout("second"));

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  first.give(&mut quiet);
  second.lay(&mut quiet);

  for package in ["dep", "user"] {
    let laid = library(&second.build_dir, package);
    let written = |profile_of: &Path| {
      std::fs::metadata(fingerprint(profile_of, package).join("lib.json"))
        .unwrap()
        .modified()
        .unwrap()
    };

    assert_eq!(inode(&laid), inode(&library(&machine.store(), package)));
    assert_eq!(std::fs::metadata(&laid).unwrap().permissions().mode() & 0o222, 0);
    assert_eq!(written(&second.build_dir), written(&machine.store()));
  }

  assert!(second.build_dir.join(LAID_NAME).exists());
}

#[test]
fn a_unit_whose_dependency_version_is_not_the_one_it_names_is_not_laid() {
  let machine = Machine::new();
  let (first, second) = (machine.checkout("first"), machine.checkout("second"));

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  first.give(&mut quiet);
  write(
    &fingerprint(&machine.store(), "dep"),
    "shared-unit.json",
    r#"{"id":"another","with":{}}"#,
  );
  second.lay(&mut quiet);

  assert!(library(&second.build_dir, "dep").exists());
  assert!(!library(&second.build_dir, "user").exists());
}

#[test]
fn a_unit_built_again_takes_the_stores_place_and_takes_out_what_was_built_on_the_old_one() {
  let machine = Machine::new();
  let (first, second) = (machine.checkout("first"), machine.checkout("second"));

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  first.give(&mut quiet);
  second.lay(&mut quiet);
  compile_again(&second, "dep");
  std::fs::remove_dir_all(fingerprint(&second.build_dir, "user")).unwrap();
  second.give(&mut quiet);

  assert_eq!(std::fs::read_to_string(library(&machine.store(), "dep")).unwrap(), "again");
  assert!(!library(&machine.store(), "user").exists());
  assert_eq!(std::fs::read_to_string(library(&first.build_dir, "dep")).unwrap(), "dep");
}

#[test]
fn what_was_built_on_a_unit_laid_anew_is_compiled_again_and_nothing_else() {
  let machine = Machine::new();
  let (first, second) = (machine.checkout("first"), machine.checkout("second"));

  machine.built(&first, "dep", &[]);
  first.give(&mut quiet);
  machine.built(&second, "user", &["dep"]);
  machine.built(&second, "mine", &["user"]);
  machine.built(&second, "other", &[]);
  second.lay(&mut quiet);

  assert_eq!(inode(&library(&second.build_dir, "dep")), inode(&library(&machine.store(), "dep")));
  // A registry's unit goes whole, a checkout's own by its fingerprint.
  assert!(!library(&second.build_dir, "user").exists());
  assert!(!fingerprint(&second.build_dir, "mine").exists());
  assert!(library(&second.build_dir, "mine").exists());
  assert!(fingerprint(&second.build_dir, "other").exists());
}

#[test]
fn a_whole_unit_of_the_checkout_stays_though_the_store_holds_another() {
  let machine = Machine::new();
  let (first, second) = (machine.checkout("first"), machine.checkout("second"));
  let packages = ["dep", "user", "mine"];
  let held = || packages.map(|package| inode(&library(&second.build_dir, package)));
  let finished = || packages.iter().all(|package| fingerprint(&second.build_dir, package).exists());

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  first.give(&mut quiet);
  machine.built(&second, "dep", &[]);
  machine.built(&second, "user", &["dep"]);
  machine.built(&second, "mine", &["user"]);

  let built = held();

  second.lay(&mut quiet);

  assert_eq!(held(), built);
  assert!(finished());

  // The lock moves, so the checkout is laid again.
  machine.built(&first, "other", &[]);
  first.give(&mut quiet);

  let lock = machine.tree().join("Cargo.lock");
  let moved = std::fs::read_to_string(&lock).unwrap().replacen("1.0.0", "1.0.1", 1);

  std::fs::write(lock, moved).unwrap();
  second.lay(&mut quiet);

  assert!(library(&second.build_dir, "other").exists());
  assert_eq!(held(), built);
  assert!(finished());
}

#[test]
fn a_build_that_does_not_go_through_the_gates_wrapper_shares_nothing() {
  let machine = Machine::new();
  let checkout = machine.checkout("first");
  let through = |wrapper: Option<PathBuf>| {
    let named = |name: &str, path: &Path| (name.to_owned(), path.to_string_lossy().into_owned());
    let mut env = vec![
      named("CARGO_BUILD_BUILD_DIR", &checkout.build_dir),
      named("CARGO_HOME", &checkout.cargo_home),
    ];

    env.extend(wrapper.map(|wrapper| named("RUSTC_WRAPPER", &wrapper)));

    let invocation = CargoInvocation {
      command: words(&["cargo", "build"]),
      env,
    };

    Sharing::of(&invocation, &checkout.tree, &words(&["build"]))
  };

  assert!(through(Some(checkout.store.join("compile-cache/sharing/sccache"))).is_some());
  assert!(through(Some(PathBuf::from("/usr/bin/sccache"))).is_none());
  assert!(through(None).is_none());
}

#[test]
fn the_profile_directories_follow_the_commands_words() {
  let built = |line: &[&str]| bmo_testbed_suite::shared_units::built_profiles(&words(line), None);

  assert_eq!(built(&["test"]), [PathBuf::from("debug")]);
  assert_eq!(built(&["build", "--release"]), [PathBuf::from("release")]);
  assert_eq!(
    built(&["build", "--profile=dist", "--target", "wasm32-unknown-unknown", "--", "--release"]),
    [PathBuf::from("dist"), PathBuf::from("wasm32-unknown-unknown/dist")]
  );
}

#[test]
fn a_unit_cargo_did_not_finish_is_not_given() {
  let machine = Machine::new();
  let first = machine.checkout("first");

  machine.built(&first, "dep", &[]);
  std::fs::remove_file(fingerprint(&first.build_dir, "dep").join("lib")).unwrap();
  first.give(&mut quiet);

  assert!(!library(&machine.store(), "dep").exists());
}

fn lose(machine: &Machine, package: &str) {
  std::fs::remove_dir_all(fingerprint(&machine.store(), package)).unwrap();
  std::fs::remove_file(library(&machine.store(), package)).unwrap();
}

fn laid(machine: &Machine, name: &str) -> Sharing {
  let checkout = machine.checkout(name);

  checkout.lay(&mut quiet);
  checkout
}

#[test]
fn a_unit_the_store_lost_goes_back_under_its_version() {
  let machine = Machine::new();
  let first = machine.checkout("first");

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  first.give(&mut quiet);
  lose(&machine, "dep");
  machine.built(&first, "other", &[]);
  written_later(&first, "other");
  first.give(&mut quiet);

  let new = laid(&machine, "new");

  assert!(library(&new.build_dir, "dep").exists() && library(&new.build_dir, "user").exists());
}

#[test]
fn a_lost_unit_compiled_again_takes_out_what_was_built_on_it() {
  let machine = Machine::new();
  let first = machine.checkout("first");

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  first.give(&mut quiet);
  lose(&machine, "dep");
  compile_again(&first, "dep");
  started(&first, "user", 1_000);
  started(&first, "dep", 2_000);
  written_later(&first, "dep");
  first.give(&mut quiet);

  let new = laid(&machine, "new");

  assert_eq!(std::fs::read_to_string(library(&new.build_dir, "dep")).unwrap(), "again");
  assert!(!library(&new.build_dir, "user").exists());
}

#[test]
fn a_checkout_that_got_nothing_replaces_what_was_built_on_a_lost_unit() {
  let machine = Machine::new();
  let (first, second) = (machine.checkout("first"), machine.checkout("second"));

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  first.give(&mut quiet);
  lose(&machine, "dep");

  let long_ago = UNIX_EPOCH + Duration::from_secs(1_000_000);
  let kept = [
    fingerprint(&machine.store(), "user").join("lib"),
    fingerprint(&machine.store(), "user").join("shared-unit.json"),
  ];
  let accessed = |path: &PathBuf| std::fs::metadata(path).unwrap().accessed().unwrap();

  for path in &kept {
    File::open(path).unwrap().set_times(FileTimes::new().set_accessed(long_ago)).unwrap();
  }

  assert_eq!(usable_units(&machine.store()), (0, 1));
  assert!(kept.iter().all(|path| accessed(path) == long_ago));

  machine.built(&second, "dep", &[]);
  machine.built(&second, "user", &["dep"]);
  second.give(&mut quiet);

  assert_eq!(usable_units(&machine.store()), (2, 2));

  let new = laid(&machine, "new");

  assert!(library(&new.build_dir, "dep").exists() && library(&new.build_dir, "user").exists());
}

#[test]
fn a_store_unit_built_on_another_version_than_stands_is_replaced() {
  let machine = Machine::new();
  let (first, second) = (machine.checkout("first"), machine.checkout("second"));

  machine.built(&first, "dep", &[]);
  first.give(&mut quiet);
  machine.built(&first, "user", &["dep"]);
  written_later(&first, "user");
  first.give(&mut quiet);
  // The store's `dep` moved to another version and its `user` still names the old one.
  write(
    &fingerprint(&machine.store(), "dep"),
    "shared-unit.json",
    r#"{"id":"another","with":{}}"#,
  );
  second.lay(&mut quiet);
  machine.built(&second, "user", &["dep"]);
  second.give(&mut quiet);

  let new = laid(&machine, "new");

  assert!(library(&new.build_dir, "dep").exists() && library(&new.build_dir, "user").exists());
}

#[test]
fn a_checkout_recorded_under_the_old_rule_gives_whole_once() {
  let machine = Machine::new();
  let first = machine.checkout("first");

  machine.built(&first, "dep", &[]);
  first.give(&mut quiet);
  lose(&machine, "dep");

  let now = std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap() + Duration::from_secs(60);
  let old = format!("{{\"{}|debug\":{}}}", machine.tree().display(), now.as_nanos());

  std::fs::write(first.build_dir.join(GIVEN_NAME), old).unwrap();
  first.give(&mut quiet);

  assert!(library(&machine.store(), "dep").exists());

  lose(&machine, "dep");
  first.give(&mut quiet);

  assert!(!library(&machine.store(), "dep").exists());
}

// The store cut to the crates of the tree's lock, as a runner's cache takes it.
fn cut(machine: &Machine, most_bytes: u64) -> KeptUnits {
  let mut locked = LockedCrates::default();

  locked.add(&machine.tree().join("Cargo.lock"));
  keep_locked_units(&machine.store(), &machine.scratch.path().join("home"), &locked, most_bytes)
}

// A store given `dep`, `user` built on it and `other`, built in that order.
fn stocked() -> Machine {
  let machine = Machine::new();
  let first = machine.checkout("first");

  machine.built(&first, "dep", &[]);
  machine.built(&first, "user", &["dep"]);
  machine.built(&first, "other", &[]);

  for (seconds, package) in ["dep", "user", "other"].into_iter().enumerate() {
    started(&first, package, 1_000 + seconds as u64);
  }

  first.give(&mut quiet);
  machine
}

fn stands(machine: &Machine) -> [bool; 3] {
  ["dep", "user", "other"].map(|package| library(&machine.store(), package).exists())
}

#[test]
fn a_cache_keeps_no_version_the_lock_left_nor_what_was_built_on_it() {
  let machine = stocked();
  let lock = machine.tree().join("Cargo.lock");
  let moved = std::fs::read_to_string(&lock).unwrap().replacen("1.0.0", "1.0.1", 1);

  std::fs::write(lock, moved).unwrap();
  cut(&machine, u64::MAX);

  assert_eq!(stands(&machine), [false, false, true]);
}

#[test]
fn a_cache_keeps_nothing_but_finished_units_of_locked_crates() {
  let machine = stocked();
  let store = machine.store();
  let loose = ["debug/deps/mine.o", "debug/incremental/mine/part", "scratch/left", ".mark"];
  let own = machine.checkout("first").build_dir.join("debug/deps");

  for path in loose {
    write(&store, path, "own");
  }

  // A unit of the repository's own package, which no build gives the store.
  let mine = Sharing {
    build_dir: store.clone(),
    ..machine.checkout("first")
  };

  machine.built(&mine, "mine", &[]);
  std::fs::remove_file(fingerprint(&store, "other").join("lib")).unwrap();
  cut(&machine, u64::MAX);

  assert_eq!(stands(&machine), [true, true, false]);
  assert!(!library(&store, "mine").exists() && !fingerprint(&store, "mine").exists());
  assert!(loose.iter().all(|path| !store.join(path).exists()));
  // The checkouts' build directories are no part of a cache and are left alone.
  assert!(own.is_dir());
}

#[test]
fn the_same_units_built_apart_name_the_same_set() {
  let (one, two) = (stocked(), stocked());
  let set = cut(&one, u64::MAX).set.unwrap();

  assert_eq!(cut(&two, u64::MAX).set.unwrap(), set);
  assert_eq!(cut(&one, u64::MAX).set.unwrap(), set);
}

#[test]
fn past_its_size_a_cache_drops_the_oldest_unit_with_what_was_built_on_it() {
  let machine = stocked();
  let other = [library(&machine.store(), "other"), fingerprint(&machine.store(), "other")];
  let size = |path: &Path| -> u64 {
    if path.is_dir() {
      std::fs::read_dir(path)
        .unwrap()
        .map(|file| file.unwrap().metadata().unwrap().len())
        .sum()
    } else {
      std::fs::metadata(path).unwrap().len()
    }
  };
  let dep_file = machine.store().join(format!("debug/deps/other-{}.d", hash_of("other")));
  let room = other.iter().map(|path| size(path)).sum::<u64>() + size(&dep_file);
  let kept = cut(&machine, room);

  assert!(kept.capped);
  assert_eq!(stands(&machine), [false, false, true]);
}
