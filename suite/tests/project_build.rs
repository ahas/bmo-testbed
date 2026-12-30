use std::path::Path;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::turn::Env;
use bmo_testbed_suite::crates::{
  CHECKOUT_RECORD_NAME, checkout_target_dir, checkout_target_name, resolved,
};
use bmo_testbed_suite::project_build::{project_environment, step_environment};
use bmo_testbed_suite::prune::PROJECTS_DIR_NAME;

use crate::stand::{git, write};

fn manifest(name: &str) -> String {
  format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
}

// A checkout whose workspace holds one crate under `tools/`, beside the projects `apart/`, `nested/`, `plain/`
// and `tools/`.
fn checkout() -> tempfile::TempDir {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();

  write(
    root,
    "testbed.toml",
    "testbed = 0\n\n[projects]\npaths = [\"apart\", \"nested\", \"plain\", \"tools\"]\n",
  );
  write(root, "Cargo.toml", "[workspace]\nresolver = \"2\"\nmembers = [\"tools/helper\"]\n");

  for project in ["apart", "nested", "plain", "tools"] {
    write(root, &format!("{project}/package.json"), "{}\n");
  }

  for (folder, name) in [("apart", "apart"), ("nested/src-tauri", "nested"), ("tools/helper", "helper")] {
    write(root, &format!("{folder}/Cargo.toml"), &manifest(name));
    write(root, &format!("{folder}/src/lib.rs"), "");
  }

  git(root, &["init", "-q", "-b", "main"]);
  dir
}

fn handed<'a>(env: &'a [(String, String)], variable: &str) -> Option<&'a str> {
  env.iter().find(|(name, _)| name == variable).map(|(_, value)| value.as_str())
}

#[test]
fn a_rust_project_apart_from_the_workspace_builds_in_a_directory_of_its_own() {
  let dir = checkout();
  let repo = Repository::read(dir.path()).unwrap();

  for project in ["apart", "nested"] {
    let env = project_environment(&repo, Path::new(project));
    let folder = resolved(&repo.root.join(project));
    let target = checkout_target_dir(&repo.root)
      .join(PROJECTS_DIR_NAME)
      .join(checkout_target_name(&folder));

    assert_eq!(handed(&env, "CARGO_TARGET_DIR"), target.to_str(), "{project}");
    assert_eq!(handed(&env, "CARGO_BUILD_BUILD_DIR"), target.to_str(), "{project}");
    assert_eq!(handed(&env, "RUSTC_WORKSPACE_WRAPPER"), None, "{project}");
    assert_eq!(
      std::fs::read_to_string(target.join(CHECKOUT_RECORD_NAME)).unwrap(),
      folder.to_string_lossy()
    );
  }

  std::fs::remove_dir_all(checkout_target_dir(&repo.root)).unwrap();
}

#[test]
fn a_project_with_no_rust_or_the_workspaces_crates_alone_is_handed_nothing() {
  let dir = checkout();
  let repo = Repository::read(dir.path()).unwrap();

  for project in ["plain", "tools", "."] {
    assert_eq!(project_environment(&repo, Path::new(project)), [], "{project}");
  }

  assert!(!checkout_target_dir(&repo.root).exists());
}

// "a step is handed the per-test limit in whatever folder it runs, and a variable it names itself wins"
#[test]
fn a_step_is_handed_the_per_test_limit_in_every_folder_unless_it_names_the_variable() {
  let dir = tempfile::tempdir().unwrap();

  git(dir.path(), &["init", "-q"]);
  write(dir.path(), "testbed.toml", "testbed = 0\n\n[test]\ntest_timeout_seconds = 7\n");
  write(dir.path(), "web/package.json", "{}");

  let stepped = |folder: &str, own: &[(String, String)]| {
    // Read as a command takes it: the later of two entries wins.
    let env: Env = step_environment(&Env::new(), dir.path(), Path::new(folder), own)
      .unwrap()
      .into_iter()
      .collect();

    env.get("BUN_OPTIONS").cloned()
  };
  let own = [("BUN_OPTIONS".to_owned(), "--smol".to_owned())];

  assert_eq!(stepped(".", &[]).as_deref(), Some("--timeout=7000"));
  assert_eq!(stepped("web", &[]).as_deref(), Some("--timeout=7000"));
  assert_eq!(stepped(".", &own).as_deref(), Some("--smol"));
  assert_eq!(stepped("web", &own).as_deref(), Some("--smol"));
}
