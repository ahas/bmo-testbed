use std::path::Path;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_suite::crates::{
  CHECKOUT_RECORD_NAME, checkout_target_dir, checkout_target_name, resolved,
};
use bmo_testbed_suite::project_build::project_environment;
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
