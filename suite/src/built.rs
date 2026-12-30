//! The mark a Cargo command leaves in a checkout's build directory of what a build from nothing takes there, by
//! the kind of build, and its answer while that build still stands (docs/deploy.md, 「The Cargo build
//! directory」).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bmo_testbed_core::languages::cargo_built_as;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::prune::PRUNE;
use serde::{Deserialize, Serialize};

use crate::crates::put_in_place;
use crate::prune::{DAY_MS, entries_of, unit_entries};
use crate::shared_units::built_profiles;

/// The file in a checkout's build directory holding its marks.
pub const BUILT_NAME: &str = "built.json";

#[derive(Debug, Serialize, Deserialize)]
struct Mark {
  seconds: u64,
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

/// How long the build of a Cargo run that started at `started` lasted in the build directory `target`: up to
/// the last file it wrote in a unit's fingerprint directory, so what ran after the build is left out. Asked as
/// Cargo ends, before anything else writes there.
pub fn lasted(target: &Path, kind: &str, started: SystemTime) -> u64 {
  fingerprints(target, kind)
    .iter()
    .flat_map(|unit| entries_of(unit))
    .filter_map(|file| file.metadata().and_then(|held| held.modified()).ok())
    .max()
    .and_then(|last| last.duration_since(started).ok())
    .map_or(0, |lasted| lasted.as_secs())
}

/// Marks a build of `kind` that lasted `seconds` and ended at `now`, with the units the build directory
/// `target` then holds; the longest build measured there stands.
pub fn record(target: &Path, kind: &str, seconds: u64, now: i64) {
  let mut marks = marks(target);
  let longest = marks.get(kind).map_or(seconds, |mark| mark.seconds.max(seconds));

  marks.insert(
    kind.to_owned(),
    Mark {
      seconds: longest,
      units: fingerprints(target, kind).len(),
      ended: now,
    },
  );

  if let Ok(held) = serde_json::to_vec(&marks) {
    put_in_place(&target.join(BUILT_NAME), |made| std::fs::write(made, &held));
  }
}

/// The seconds a build of `kind` from nothing takes in the build directory `target`, where that build still
/// stands at `now`: none where its mark does not read or is older than a prune leaves a unit, or where too few
/// of the units it counted are left.
pub fn seconds(target: &Path, kind: &str, now: i64) -> Option<u64> {
  let marks = marks(target);
  let mark = marks.get(kind)?;
  let fresh = mark.units > 0 && mark.ended >= now - PRUNE.older_than_days * DAY_MS;
  let kept =
    fresh && fingerprints(target, kind).len() as u64 * 100 >= mark.units as u64 * LANES.built.kept_percent;

  kept.then_some(mark.seconds)
}
