//! Where a project of its own builds its Rust apart from its checkout's workspace (docs/deploy.md, 「The Cargo
//! build directory」): a directory of its own under the checkout's, which outlives the checkout's files.

use std::path::Path;

use bmo_testbed_core::declaration::{Refusal, Repository, Test};
use bmo_testbed_core::languages::limit_variables;
use bmo_testbed_core::turn::Env;

use crate::cargo::build_environment;
use crate::crates::{
  CHECKOUT_RECORD_NAME, checkout_target_dir, checkout_target_name, put_in_place, resolved, workspace_crates,
};
use crate::files::checkout_files;
use crate::prune::PROJECTS_DIR_NAME;
use crate::workspace::{OwnProject, nested_project_holds, own_project_of, own_projects};

/// The environment a command run in `dir`, a folder of the repository, builds its project's Rust in: the
/// checkout's own, with the project's directory as its build and target directory and no workspace wrapper.
/// None where the folder lies in no project of its own, or in one holding no crate apart from the workspace's.
pub fn project_environment(repo: &Repository, dir: &Path) -> Vec<(String, String)> {
  let projects = own_projects(repo);
  let Some(project) = own_project_of(&projects, &dir.to_string_lossy()) else {
    return Vec::new();
  };

  if !builds_apart(&repo.root, project, &projects) {
    return Vec::new();
  }

  let folder = resolved(&repo.root.join(&project.dir));
  let target = checkout_target_dir(&repo.root)
    .join(PROJECTS_DIR_NAME)
    .join(checkout_target_name(&folder));
  let shown = target.to_string_lossy().into_owned();
  let mut env = build_environment(&repo.root);

  put_in_place(&target.join(CHECKOUT_RECORD_NAME), |made| {
    std::fs::write(made, folder.to_string_lossy().as_bytes())
  });
  env.retain(|(name, _)| name != "RUSTC_WORKSPACE_WRAPPER");

  for (name, value) in &mut env {
    if name == "CARGO_TARGET_DIR" || name == "CARGO_BUILD_BUILD_DIR" {
      value.clone_from(&shown);
    }
  }

  env
}

/// What a step run in `dir` of the checkout at `root` is handed over `caller`'s environment: the per-test
/// limit of its runners, its project's build environment, then the variables the step names itself, which win.
pub fn step_environment(
  caller: &Env,
  root: &Path,
  dir: &Path,
  own: &[(String, String)],
) -> Result<Vec<(String, String)>, Refusal> {
  let (seconds, built) = if dir == Path::new(".") {
    (Test::per_test_seconds_at(root), Vec::new())
  } else {
    let repo = Repository::read(root)?;

    (repo.declaration.test.per_test_seconds(), project_environment(&repo, dir))
  };
  let mut env = limit_variables(caller, seconds);

  env.extend(built);
  env.extend(own.iter().cloned());
  Ok(env)
}

// Whether the project holds a Cargo manifest of its own that is no crate of the checkout's workspace. A
// workspace Cargo cannot read has no crate to leave out.
fn builds_apart(root: &Path, project: &OwnProject, projects: &[OwnProject]) -> bool {
  let inside = format!("{}/", project.dir);
  let folders: Vec<String> = checkout_files(root)
    .into_iter()
    .filter(|file| file.starts_with(&inside) && !nested_project_holds(projects, project, file))
    .filter_map(|file| file.strip_suffix("/Cargo.toml").map(str::to_owned))
    .collect();

  if folders.is_empty() {
    return false;
  }

  let crates = workspace_crates(root).unwrap_or_default();

  folders.iter().any(|folder| crates.iter().all(|one| one.dir != *folder))
}
