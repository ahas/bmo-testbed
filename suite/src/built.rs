//! The mark a Cargo command leaves in a checkout's build directory of the build it made, by the kind of build,
//! and its answer whether that build still stands (docs/deploy.md, 「The Cargo build directory」).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bmo_testbed_core::languages::cargo_built_as;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::turn::Env;
use serde::{Deserialize, Serialize};

use crate::crates::put_in_place;
use crate::prune::{DAY_MS, unit_entries};
use crate::shared_units::built_profiles;

/// The file in a checkout's build directory holding its marks.
pub const BUILT_NAME: &str = "built.json";

#[derive(Debug, Serialize, Deserialize)]
struct Mark {
  units: usize,
  ended: i64,
}

/// The kind of build the Cargo command `args` makes: what it leaves built and the profile directories it
/// builds in; none where it is no such build.
pub fn kind(args: &[String], env_target: Option<&str>) -> Option<String> {
  let built = cargo_built_as(args)?;
  let profiles: Vec<String> = built_profiles(args, env_target)
    .iter()
    .map(|profile| profile.to_string_lossy().into_owned())
    .collect();

  Some(format!("{built}:{}", profiles.join(",")))
}

/// The kind of build a suite's or a change check's run of the checkout at `root` makes: its tests' build in a
/// Cargo workspace, none elsewhere.
pub fn whole_build(root: &Path, env: &Env) -> Option<String> {
  let target = env.get("CARGO_BUILD_TARGET").map(String::as_str);

  root.join("Cargo.toml").is_file().then(|| kind(&["test".to_owned()], target)).flatten()
}

// The fingerprint directory of every unit in the profile directories a kind names.
fn fingerprints(target: &Path, kind: &str) -> Vec<PathBuf> {
  let profiles = kind.split_once(':').map_or("", |(_, profiles)| profiles);

  profiles
    .split(',')
    .flat_map(|profile| unit_entries(&target.join(profile)))
    .filter_map(|entry| entry.fingerprint)
    .collect()
}

fn marks(target: &Path) -> BTreeMap<String, Mark> {
  std::fs::read(target.join(BUILT_NAME))
    .ok()
    .and_then(|held| serde_json::from_slice(&held).ok())
    .unwrap_or_default()
}

/// Marks a build of `kind` that ended at `now`, with the units the build directory `target` then holds.
pub fn record(target: &Path, kind: &str, now: i64) {
  let mut marks = marks(target);

  marks.insert(
    kind.to_owned(),
    Mark {
      units: fingerprints(target, kind).len(),
      ended: now,
    },
  );

  if let Ok(held) = serde_json::to_vec(&marks) {
    put_in_place(&target.join(BUILT_NAME), |made| std::fs::write(made, &held));
  }
}

/// Whether a build of `kind` still stands in the build directory `target` at `now`: not where its mark does not
/// read or is older than a prune leaves a unit, or where too few of the units it counted are left.
pub fn stands(target: &Path, kind: &str, now: i64) -> bool {
  let marks = marks(target);
  let Some(mark) = marks.get(kind) else { return false };
  let fresh = mark.units > 0 && mark.ended >= now - PRUNE.older_than_days * DAY_MS;

  fresh && fingerprints(target, kind).len() as u64 * 100 >= mark.units as u64 * LANES.built.kept_percent
}
