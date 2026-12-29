//! The Cargo profile check (docs/checks.md, 「The quick checks」): the workspace manifest holds every setting
//! that keeps each build small, a setting left out or set otherwise named, and a repository with no
//! manifest has nothing to hold.

use bmo_testbed_suite::quick::Findings;
use bmo_testbed_suite::quick::cargo_profile::checkout_cargo_profile;

use crate::quick::checkout;

const SMALL: &str = "[workspace]\nmembers = []\n\n[profile.dev]\ndebug = \"line-tables-only\"\nsplit-debuginfo = \"unpacked\"\nincremental = false\n\n[profile.dev.package.\"*\"]\ndebug = false\n\n[profile.test]\ndebug = \"line-tables-only\"\nstrip = \"debuginfo\"\nincremental = false\n\n[profile.test.package.\"*\"]\ndebug = false\n\n[profile.release]\ndebug = false\nstrip = \"debuginfo\"\n";

// "a manifest holding every setting passes, each setting read"
#[test]
fn a_manifest_holding_every_setting_passes() {
  let dir = checkout(&[("Cargo.toml", SMALL)]);

  assert_eq!(
    checkout_cargo_profile(dir.path()),
    Findings {
      paths: 10,
      findings: vec![],
    }
  );
}

// "a setting set otherwise or left out is named with what it should be"
#[test]
fn a_setting_set_otherwise_or_left_out_is_named_with_what_it_should_be() {
  let dir = checkout(&[(
    "Cargo.toml",
    "[workspace]\n\n[profile.dev]\ndebug = true\nsplit-debuginfo = \"unpacked\"\nincremental = false\n\n[profile.test]\ndebug = \"line-tables-only\"\nincremental = true\n\n[profile.release]\ndebug = false\n",
  )]);

  assert_eq!(
    checkout_cargo_profile(dir.path()).findings,
    [
      "Cargo.toml: [profile.dev] debug is true where it should be \"line-tables-only\"",
      "Cargo.toml: [profile.dev] package.*.debug is not set where it should be false",
      "Cargo.toml: [profile.release] strip is not set where it should be \"debuginfo\"",
      "Cargo.toml: [profile.test] incremental is true where it should be false",
      "Cargo.toml: [profile.test] package.*.debug is not set where it should be false",
      "Cargo.toml: [profile.test] strip is not set where it should be \"debuginfo\"",
    ]
  );
}

// The checkout `app`, building `tool` of a neighbouring workspace, which builds `deep` through a path its
// workspace holds and names `spare` for its tests alone; `idle` is a crate the build never reaches.
fn neighbours(app_settings: &str, owner_settings: &str) -> tempfile::TempDir {
  let app = format!(
    "{SMALL}{app_settings}\n[package]\nname = \"app\"\n\n[dependencies]\ntool = {{ path = \"../lib/tool\" }}\n"
  );
  let lib = format!(
    "[workspace]\nmembers = [\"*\"]\n\n[workspace.dependencies]\ndeep = {{ path = \"deep\" }}\n{owner_settings}"
  );

  checkout(&[
    ("app/Cargo.toml", &app),
    (
      "app/Cargo.lock",
      "[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"tool\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"deep\"\nversion = \"0.1.0\"\n",
    ),
    ("lib/Cargo.toml", &lib),
    (
      "lib/tool/Cargo.toml",
      "[package]\nname = \"tool\"\n\n[dependencies]\ndeep.workspace = true\n\n[dev-dependencies]\nspare = { path = \"../spare\" }\n",
    ),
    ("lib/deep/Cargo.toml", "[package]\nname = \"deep\"\n"),
  ])
}

const OWNER_SETTINGS: &str = "\n[profile.release.package.deep]\nopt-level = 0\n\n[profile.release.package.tool]\nopt-level = 1\n\n[profile.release.package.spare]\nopt-level = 0\n\n[profile.release.package.idle]\nopt-level = 0\n\n[profile.release.package.\"*\"]\nopt-level = 2\n";

// "a setting the owner makes for a crate the build reaches is wanted with the same value"
#[test]
fn a_setting_of_a_crate_reached_in_another_repository_is_wanted_with_the_same_value() {
  let dir = neighbours("\n[profile.release.package.tool]\nopt-level = 3\n", OWNER_SETTINGS);
  let found = checkout_cargo_profile(&dir.path().join("app"));
  let owner = dir.path().join("lib/Cargo.toml").display().to_string();

  assert_eq!(found.paths, 12);
  assert_eq!(
    found.findings,
    [
      format!("Cargo.toml: [profile.release.package.deep] opt-level is not set where {owner} sets it to 0"),
      format!("Cargo.toml: [profile.release.package.tool] opt-level is 3 where {owner} sets it to 1"),
    ]
  );
}

// "a manifest holding the owner's values passes"
#[test]
fn a_manifest_holding_the_owners_values_passes() {
  let dir = neighbours(
    "\n[profile.release.package.deep]\nopt-level = 0\n\n[profile.release.package.tool]\nopt-level = 1\n",
    OWNER_SETTINGS,
  );

  assert_eq!(
    checkout_cargo_profile(&dir.path().join("app")),
    Findings {
      paths: 12,
      findings: vec![],
    }
  );
}

// "a neighbour's manifest that does not read is said to"
#[test]
fn a_neighbours_manifest_that_does_not_read_is_said_to() {
  let dir = neighbours("", "[profile.release\n");
  let found = checkout_cargo_profile(&dir.path().join("app"));
  let owner = dir.path().join("lib/Cargo.toml").display().to_string();

  assert_eq!(found.findings.len(), 1, "{:?}", found.findings);
  assert!(found.findings[0].contains(&owner), "{:?}", found.findings);
}

// "a repository with no workspace manifest has nothing to hold, and one that does not read is said to"
#[test]
fn no_manifest_has_nothing_to_hold_and_one_that_does_not_read_is_said_to() {
  let empty = checkout(&[("README.md", "nothing built\n")]);
  let broken = checkout(&[("Cargo.toml", "[profile.dev\n")]);

  assert_eq!(checkout_cargo_profile(empty.path()), Findings::default());
  assert!(
    checkout_cargo_profile(broken.path()).findings[0]
      .starts_with("Cargo.toml does not read as a Cargo manifest: ")
  );
}
