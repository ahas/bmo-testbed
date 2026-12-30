//! A checkout of the testbed runs its own (docs/boundary.md, 「The binary」): a checkout is the testbed's where
//! a member of its Cargo workspace is the package the binary is built from, and no other is. The build of that
//! binary goes through the machine's store of registry units.

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use bmo_testbed_cli::own::builds_testbed;
use bmo_testbed_core::fence::user_bus_refusal;
use bmo_testbed_core::process::user_bus;

use crate::consumers::bus;
use crate::stand::{finished, git, in_own_step_fence, testbed};

fn write(root: &Path, files: &[(&str, &str)]) {
  for (path, text) in files {
    let at = root.join(path);

    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
  }
}

#[test]
fn a_checkout_is_the_testbeds_where_a_member_is_the_binarys_package() {
  let testbed = tempfile::tempdir().unwrap();
  let other = tempfile::tempdir().unwrap();

  write(
    testbed.path(),
    &[
      ("Cargo.toml", "[workspace]\nmembers = [\"core\", \"tool\"]\n"),
      ("core/Cargo.toml", "[package]\nname = \"core\"\n"),
      ("tool/Cargo.toml", "[package]\nname = \"bmo-testbed-cli\"\n"),
    ],
  );
  write(
    other.path(),
    &[
      ("Cargo.toml", "[workspace]\nmembers = [\"cli\", \"gone\"]\n"),
      ("cli/Cargo.toml", "[package]\nname = \"other-cli\"\n"),
    ],
  );

  assert!(builds_testbed(testbed.path()));
  assert!(!builds_testbed(other.path()));
  assert!(!builds_testbed(&other.path().join("cli")));
  assert!(builds_testbed(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..")));
}

// The one library of the dependency in the profile directory `profile`.
fn dependency_in(profile: &Path) -> PathBuf {
  std::fs::read_dir(profile.join("deps"))
    .unwrap()
    .map(|entry| entry.unwrap().path())
    .find(|path| {
      let name = path.file_name().unwrap().to_string_lossy();
      name.starts_with("libshared-") && name.ends_with(".rlib")
    })
    .unwrap()
}

#[test]
fn an_own_build_runs_fenced_and_gives_its_registry_units_to_the_store_for_the_next_checkout() {
  let scratch = tempfile::tempdir().unwrap();
  let at = |name: &str| scratch.path().join(name);
  let builds = at("builds");

  write(
    &at("shared"),
    &[
      ("Cargo.toml", "[package]\nname = \"shared\"\nversion = \"1.0.0\"\nedition = \"2024\"\n"),
      ("src/lib.rs", "pub fn nothing() {}\n"),
    ],
  );
  git(&at("shared"), &["init", "-q"]);
  git(&at("shared"), &["add", "."]);
  git(&at("shared"), &["commit", "-qm", "shared"]);
  // A stand-in compile cache, so no server of the machine's is reached.
  write(&at("bin"), &[("sccache", "#!/bin/sh\nexec \"$@\"\n")]);
  std::fs::set_permissions(at("bin/sccache"), std::fs::Permissions::from_mode(0o755)).unwrap();

  let manifest = format!(
    "[package]\nname = \"bmo-testbed-cli\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
     [[bin]]\nname = \"bmo-testbed\"\npath = \"src/main.rs\"\n\n\
     [dependencies]\nshared = {{ git = \"file://{}\" }}\n",
    at("shared").display()
  );
  let path = std::env::join_paths(
    std::iter::once(at("bin")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
  )
  .unwrap();
  // The build script says which control group the build stands in.
  let group = at("group");
  let script = format!(
    "fn main() {{\n  std::fs::write({group:?}, std::fs::read_to_string(\"/proc/self/cgroup\").unwrap()).unwrap();\n}}\n"
  );
  let own_build = |name: &str| {
    let checkout = at(name);

    write(
      &checkout,
      &[
        ("Cargo.toml", "[workspace]\nmembers = [\"cli\"]\nresolver = \"3\"\n"),
        ("cli/Cargo.toml", &manifest),
        ("cli/build.rs", &script),
        ("cli/src/main.rs", "fn main() {\n  shared::nothing();\n}\n"),
      ],
    );
    git(&checkout, &["init", "-q"]);

    let locked = Command::new("cargo")
      .args(["generate-lockfile", "-q"])
      .current_dir(&checkout)
      .env("CARGO_HOME", at("cargo-home"))
      .status()
      .unwrap();

    assert!(locked.success());

    let mut run = testbed(&checkout, &at("data"), &["suite"]);

    run
      .envs(bus())
      .env("BMO_CARGO_TARGET_DIR", &builds)
      .env("CARGO_HOME", at("cargo-home"))
      .env("PATH", &path);

    for inherited in [
      "RUSTC_WRAPPER",
      "RUSTC_WORKSPACE_WRAPPER",
      "CARGO_TARGET_DIR",
      "CARGO_BUILD_BUILD_DIR",
      "CARGO_BUILD_TARGET",
    ] {
      run.env_remove(inherited);
    }

    let ran = finished(run.spawn().unwrap());

    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);

    let checkouts = std::fs::read_dir(builds.join("checkouts")).unwrap();
    let built = checkouts
      .map(|entry| entry.unwrap().path())
      .find(|path| path.file_name().unwrap().to_string_lossy().starts_with(&format!("{name}-")))
      .unwrap();

    std::fs::metadata(dependency_in(&built.join("debug"))).unwrap().ino()
  };

  let first = own_build("first");
  let stored = std::fs::metadata(dependency_in(&builds.join("debug"))).unwrap().ino();

  if user_bus_refusal(&user_bus()).is_none() {
    let recorded = std::fs::read_to_string(&group).unwrap();

    assert!(in_own_step_fence(&recorded), "{recorded}");
  }

  assert_eq!(first, stored);
  assert_eq!(own_build("second"), stored);
}
