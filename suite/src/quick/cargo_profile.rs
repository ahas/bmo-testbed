//! The Cargo profile check (docs/checks.md, 「The quick checks」): the repository's workspace manifest holds
//! every profile setting the policy says keeps each build's output small, and every setting another
//! repository's workspace makes for a crate of its own that this build reads, since Cargo takes profiles
//! from the manifest of the workspace it builds alone. A repository with no workspace manifest builds
//! nothing with Cargo and has nothing to hold.

use std::path::Path;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;

use super::Findings;
use super::dependencies::{OutsideCrate, outside_crates};

// A setting's value as the manifest writes it: a string quoted, a boolean or a number bare.
fn shown(value: &toml::Value) -> String {
  serde_json::to_string(value).unwrap_or_default()
}

// The settings the manifest must repeat for one crate of another repository, against what it sets: how
// many there are, and a line for each it leaves out or sets otherwise.
fn crate_settings(manifest: &toml::Table, outside: &OutsideCrate) -> Findings {
  let words = &QUICK_CHECKS.cargo_profile;
  let owner = outside.owner.display().to_string();
  let mut held = Findings::default();
  let profiles = outside.owner_manifest.get("profile").and_then(toml::Value::as_table);

  for (profile, settings) in profiles.into_iter().flatten() {
    let wanted = settings.get("package").and_then(|packages| packages.get(&outside.name));

    for (key, wanted) in wanted.and_then(toml::Value::as_table).into_iter().flatten() {
      held.paths += 1;

      let found = manifest
        .get("profile")
        .and_then(|profiles| profiles.get(profile)?.get("package")?.get(&outside.name)?.get(key));

      if found == Some(wanted) {
        continue;
      }

      let wanted = shown(wanted);
      let found = found.map(shown);
      let mut at = vec![
        ("manifest", words.manifest.as_str()),
        ("profile", profile),
        ("crate", &outside.name),
        ("key", key),
        ("wanted", &wanted),
        ("owner", &owner),
      ];
      let line = match &found {
        Some(found) => {
          at.push(("found", found));
          &words.outside_differs
        }
        None => &words.outside_missing,
      };

      held.findings.push(fill_marks(line, &at));
    }
  }

  held
}

/// The manifest at the root of the checkout at `root` held to the wanted settings and to those of the
/// crates it builds from other repositories: a line for each setting it leaves out or sets otherwise, and
/// how many settings it read.
pub fn checkout_cargo_profile(root: &Path) -> Findings {
  let words = &QUICK_CHECKS.cargo_profile;
  let Ok(text) = std::fs::read_to_string(root.join(&words.manifest)) else {
    return Findings::default();
  };
  let manifest = match toml::from_str::<toml::Table>(&text) {
    Ok(manifest) => manifest,
    Err(why) => {
      return Findings {
        paths: 0,
        findings: vec![fill_marks(
          &words.not_manifest,
          &[("manifest", &words.manifest), ("why", &why.to_string())],
        )],
      };
    }
  };
  let mut findings = Vec::new();
  let mut read = 0;

  for (profile, settings) in &words.wanted {
    let standing = manifest.get("profile").and_then(|profiles| profiles.get(profile));

    for (key, wanted) in settings {
      read += 1;

      let wanted_shown = shown(wanted);
      let at = [
        ("manifest", words.manifest.as_str()),
        ("profile", profile),
        ("key", key),
        ("wanted", &wanted_shown),
      ];

      // A key with dots in it is a path through the profile's tables, `package.*.debug` among them.
      match standing.and_then(|one| key.split('.').try_fold(one, |at, part| at.get(part))) {
        None => findings.push(fill_marks(&words.missing, &at)),
        Some(found) if found != wanted => {
          let found = shown(found);

          findings.push(fill_marks(&words.differs, &[at.as_slice(), &[("found", &found)]].concat()));
        }
        Some(_) => {}
      }
    }
  }

  let outside = outside_crates(root);

  for one in &outside.crates {
    let held = crate_settings(&manifest, one);

    read += held.paths;
    findings.extend(held.findings);
  }

  findings.extend(outside.unreadable);

  Findings {
    paths: read,
    findings,
  }
}
