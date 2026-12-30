use bmo_testbed_core::turn::{Env, FRONT_VARIABLE};
use bmo_testbed_suite::crates::{
  CrateDeclaration, DEPLOYMENT_MARK_NAME, TestTarget, cargo_environment, checkout_target_dir,
  deployment_built_at, libraries_build_args, mark_deployment_checkout, set_by_cargo, shared_environment,
};

#[test]
fn what_cargo_sets_for_a_package_is_told_apart_from_what_names_cargo_s_own_places() {
  for set in [
    "CARGO",
    "CARGO_MANIFEST_DIR",
    "CARGO_PKG_NAME",
    "CARGO_BIN_EXE_sample",
    "CARGO_TARGET_TMPDIR",
    "OUT_DIR",
  ] {
    assert!(set_by_cargo(set), "{set}");
  }

  for kept in ["CARGO_HOME", "CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR", "RUSTUP_HOME", "PATH"] {
    assert!(!set_by_cargo(kept), "{kept}");
  }
}

#[test]
fn a_checkout_builds_in_a_directory_of_its_own_so_builds_of_two_checkouts_take_no_lock_of_each_other() {
  let first = tempfile::tempdir().unwrap();
  let second = tempfile::tempdir().unwrap();
  let built_in = |root: &std::path::Path, name: &str| {
    cargo_environment(root).into_iter().find(|(key, _)| key == name).map(|(_, value)| value)
  };

  for root in [first.path(), second.path()] {
    let own = checkout_target_dir(root).to_string_lossy().into_owned();

    assert_eq!(built_in(root, "CARGO_BUILD_BUILD_DIR").as_deref(), Some(own.as_str()));
    assert_eq!(built_in(root, "CARGO_TARGET_DIR").as_deref(), Some(own.as_str()));
  }

  assert_ne!(
    built_in(first.path(), "CARGO_BUILD_BUILD_DIR"),
    built_in(second.path(), "CARGO_BUILD_BUILD_DIR")
  );
}

// "the Cargo verb, run for a command standing at the front ..., writes a mark into the checkout's directory under
// the build root at every such command, so the mark's time says when a deployment last built there": a
// deployment's caller marks it, any other caller leaves it unmarked, and a mark made long ago is made afresh
#[test]
fn a_build_standing_at_the_front_marks_its_checkout_s_directory_as_a_deployment_s_afresh() {
  let dir = tempfile::tempdir().unwrap();
  let working = dir.path().join("working");
  let deployment = dir.path().join("deployment");
  let front = Env::from([(FRONT_VARIABLE.to_owned(), "1".to_owned())]);
  let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);

  mark_deployment_checkout(&working, &Env::new());
  mark_deployment_checkout(&deployment, &front);

  assert!(!working.join(DEPLOYMENT_MARK_NAME).exists());
  assert_eq!(deployment_built_at(&working), None);

  std::fs::File::open(deployment.join(DEPLOYMENT_MARK_NAME))
    .unwrap()
    .set_modified(long_ago)
    .unwrap();
  assert_eq!(deployment_built_at(&deployment), Some(1_000_000_000));

  mark_deployment_checkout(&deployment, &front);

  assert!(deployment_built_at(&deployment).is_some_and(|at| at > 1_000_000_000));
}

#[test]
fn only_the_first_consumers_folder_s_build_directory_is_marked_as_a_deployment_s() {
  let first = tempfile::tempdir().unwrap();
  let further = tempfile::tempdir().unwrap();

  shared_environment(first.path(), true);
  shared_environment(further.path(), false);

  let marked = [&first, &further].map(|folder| {
    let target = checkout_target_dir(folder.path());
    let marked = target.join(DEPLOYMENT_MARK_NAME).exists();

    std::fs::remove_dir_all(target).unwrap();
    marked
  });

  assert_eq!(marked, [true, false]);
}

fn krate(name: &str, library_tested: bool, tests: &[(&str, bool)]) -> CrateDeclaration {
  CrateDeclaration {
    name: name.to_owned(),
    library: true,
    library_tested,
    tests: tests
      .iter()
      .map(|(name, nameable)| TestTarget {
        name: (*name).to_owned(),
        nameable: *nameable,
        ..TestTarget::default()
      })
      .collect(),
    ..CrateDeclaration::default()
  }
}

fn first_build(crates: &[CrateDeclaration]) -> Option<String> {
  libraries_build_args(crates).map(|args| args.join(" "))
}

#[test]
fn the_first_build_names_every_crate_and_integration_test_where_any_library_has_tests() {
  let crates = [
    krate("a", true, &[("works", true)]),
    krate("b", false, &[("works", true), ("more", true)]),
  ];

  assert_eq!(
    first_build(&crates).as_deref(),
    Some("build --locked --profile test --lib --test more --test works -p a -p b")
  );
}

#[test]
fn no_first_build_where_no_library_has_tests_of_its_own() {
  assert_eq!(first_build(&[krate("a", false, &[("works", true)]), krate("b", false, &[])]), None);
}

// Without a test or example target named, Cargo leaves dev-dependencies out of the features.
#[test]
fn the_first_build_names_the_examples_where_there_is_no_integration_test() {
  assert_eq!(
    first_build(&[krate("a", true, &[])]).as_deref(),
    Some("build --locked --profile test --lib --examples -p a")
  );
}

#[test]
fn a_test_name_any_crate_cannot_have_named_is_left_out() {
  let crates = [
    krate("a", true, &[("off", false), ("shared", true), ("kept", true)]),
    krate("b", true, &[("shared", false)]),
  ];

  assert_eq!(
    first_build(&crates).as_deref(),
    Some("build --locked --profile test --lib --test kept -p a -p b")
  );
}
