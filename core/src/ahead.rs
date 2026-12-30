//! The checkouts told to go ahead in line (docs/testbed.md, 「The turn」): their runs stand as if asked some
//! minutes before they were.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::lane_settings::LaneSettings;
use crate::policy::lanes::LANES;
use crate::queue::now_ms;
use crate::turn::Env;
use crate::verb::data_root_of;

/// The variable saying a run goes ahead, handed to a run sent to another machine, which holds no list of it.
pub const AHEAD_VARIABLE: &str = "BMO_TESTBED_AHEAD";

#[derive(Serialize, Deserialize)]
struct Listed {
  written: i64,
  checkouts: Vec<PathBuf>,
}

fn list_in(data_root: &Path) -> PathBuf {
  data_root.join("testbed").join("ahead.json")
}

// A path as it is compared: resolved where it stands, made absolute where it does not.
fn resolved(path: &Path) -> PathBuf {
  path
    .canonicalize()
    .or_else(|_| std::path::absolute(path))
    .unwrap_or_else(|_| path.to_path_buf())
}

/// The whole list replaced by `checkouts` as of `now`, an empty one too.
pub fn tell(env: &Env, checkouts: &[PathBuf], now: i64) -> Result<(), String> {
  let file = list_in(&data_root_of(env)?);
  let listed = Listed {
    written: now,
    checkouts: checkouts.iter().map(|path| resolved(path)).collect(),
  };
  let text = serde_json::to_string(&listed).map_err(|why| why.to_string())?;
  let written = file.with_extension(format!("{}.tmp", std::process::id()));

  file
    .parent()
    .map_or(Ok(()), std::fs::create_dir_all)
    .and_then(|()| std::fs::write(&written, text))
    .and_then(|()| std::fs::rename(&written, &file))
    .map_err(|why| format!("{}: {why}", file.display()))
}

// Whether the list, still fresh at `now`, names a checkout `dir` stands in.
fn listed(env: &Env, dir: &Path, now: i64) -> bool {
  let Ok(root) = data_root_of(env) else { return false };
  let Some(listed) = std::fs::read_to_string(list_in(&root))
    .ok()
    .and_then(|text| serde_json::from_str::<Listed>(&text).ok())
  else {
    return false;
  };
  let keep = i64::try_from(LANES.numbers.ahead_keep_seconds.saturating_mul(1000)).unwrap_or(i64::MAX);

  if now.saturating_sub(listed.written) > keep {
    return false;
  }

  let dir = resolved(dir);

  listed.checkouts.iter().any(|checkout| dir.starts_with(checkout))
}

/// Whether a run from `dir` goes ahead: one handed the mark, or one the list names.
pub fn stands_ahead(env: &Env, dir: &Path) -> bool {
  env.get(AHEAD_VARIABLE).is_some_and(|value| value == "1") || listed(env, dir, now_ms())
}

/// The moment an ordinary run that arrived at `arrived`, and would stand as of `kept`, stands in line as of.
pub(crate) fn moment(env: &Env, dir: &str, arrived: i64, kept: i64) -> i64 {
  if !stands_ahead(env, Path::new(dir)) {
    return kept;
  }

  kept.min(arrived.saturating_sub(LaneSettings::named(env).ahead_ms()))
}
