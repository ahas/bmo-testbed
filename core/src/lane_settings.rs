//! This machine's own numbers for its lanes (docs/testbed.md, 「This machine's lane settings」), read from
//! `<data root>/env/lanes.toml`: each key may be left out, and one left out is the lane policy's. A file that does
//! not read leaves what this process last read from it, and the policy's where it has read none. A variable a
//! run's environment names stands over both.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::policy::lanes::LANES;
use crate::turn::Env;
use crate::verb::data_root_of;

/// The settings file's name under the data root's `env` folder.
pub const LANE_SETTINGS: &str = "lanes.toml";

// What this process keeps of each settings file it has read.
static KEPT: LazyLock<Mutex<HashMap<PathBuf, Kept>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Kept {
  read: Option<LaneSettings>,
  // Since when a file once read has stood blank or gone.
  emptied: Option<Instant>,
  // The fault already said, so one is said once.
  said: Option<String>,
}

impl Kept {
  fn answer(&mut self, path: &Path, text: std::io::Result<String>, settle: Duration) -> LaneSettings {
    let why = match text {
      Ok(text) if !text.trim().is_empty() => match toml::from_str::<LaneSettings>(&text) {
        Ok(read) => {
          *self = Self {
            read: Some(read.clone()),
            ..Self::default()
          };
          return read;
        }
        Err(why) => why.to_string(),
      },
      Err(why) if why.kind() != ErrorKind::NotFound => why.to_string(),
      // Blank or gone, as a file being written over is for a moment.
      _ => {
        if self.emptied.get_or_insert_with(Instant::now).elapsed() >= settle {
          *self = Self::default();
        }

        return self.read.clone().unwrap_or_default();
      }
    };

    self.emptied = None;

    if self.said.as_ref() != Some(&why) {
      let standing = if self.read.is_some() {
        "the numbers last read from it"
      } else {
        "the lane policy's numbers"
      };

      eprintln!("bmo-testbed: {} does not read, so {standing} stand: {why}", path.display());
      self.said = Some(why);
    }

    self.read.clone().unwrap_or_default()
  }
}

/// What the settings file names, each where it is named.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LaneSettings {
  /// The wide lane's own seats.
  pub seats: Option<usize>,
  /// The share of the threads, in percent, below which the machine's load makes it calm.
  pub calm_percent: Option<u64>,
  /// The seats a calm machine's wide lane opens beside its own.
  pub calm_seats: Option<usize>,
  /// The share of the threads, in percent, at or above which the machine's load makes it loaded.
  pub loaded_percent: Option<u64>,
  /// How long a run may hold a seat before a run waiting for one ends it, in minutes; 0 for never.
  pub hold_minutes: Option<u64>,
  /// How many minutes before it was asked a run told to go ahead stands in line.
  pub ahead_minutes: Option<u64>,
}

impl LaneSettings {
  /// The settings the environment's data root holds, as `at` reads them. An environment naming no data root is
  /// refused on the line naming both variables.
  pub fn of(env: &Env) -> Result<Self, String> {
    data_root_of(env).map(|root| Self::at(&root.join("env").join(LANE_SETTINGS)))
  }

  /// The settings a run's environment holds, as `of` reads them. The binary refuses to start where no data root
  /// is named (`start_refused`), so a run reaching here names one; an environment naming none stops here on the
  /// line naming both variables.
  pub fn named(env: &Env) -> Self {
    Self::of(env).unwrap_or_else(|why| panic!("{why}"))
  }

  /// The settings the file at `path` holds, read anew at every call. Where it does not read, said on the error
  /// stream, the ones this process last read from it, else the policy's; a file once read that stands blank or
  /// gone for the policy's settling time is the policy's.
  pub fn at(path: &Path) -> Self {
    Self::at_settling(path, Duration::from_secs(LANES.numbers.settings_settle_seconds))
  }

  /// `at` with the settling time given; a test sets it short.
  pub fn at_settling(path: &Path, settle: Duration) -> Self {
    let text = std::fs::read_to_string(path);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);

    kept.entry(path.to_path_buf()).or_default().answer(path, text, settle)
  }

  /// The wide lane's own seats: the settings', else the policy's, never fewer than one.
  pub fn seats(&self) -> usize {
    self.seats.filter(|seats| *seats > 0).unwrap_or(LANES.numbers.seats).max(1)
  }

  /// The share at or below which the machine is calm.
  pub fn calm_percent(&self) -> u64 {
    self.calm_percent.unwrap_or(LANES.numbers.calm_percent)
  }

  /// The seats a calm machine opens beside its own.
  pub fn calm_seats(&self) -> usize {
    self.calm_seats.unwrap_or(LANES.numbers.calm_seats)
  }

  /// The share at or above which the machine is loaded.
  pub fn loaded_percent(&self) -> u64 {
    self.loaded_percent.unwrap_or(LANES.numbers.loaded_percent)
  }

  /// The head start of a run told to go ahead, in milliseconds.
  pub fn ahead_ms(&self) -> i64 {
    let minutes = self.ahead_minutes.unwrap_or(LANES.numbers.ahead_minutes);

    i64::try_from(minutes.saturating_mul(60_000)).unwrap_or(i64::MAX)
  }

  /// How long a run may hold a seat, in milliseconds; none for never.
  pub fn hold_ms(&self) -> Option<i64> {
    let minutes = self.hold_minutes.unwrap_or(LANES.numbers.hold_minutes);

    (minutes > 0).then(|| i64::try_from(minutes.saturating_mul(60_000)).unwrap_or(i64::MAX))
  }
}

/// Whether a machine of `threads` whose load figure is `load` is calm: its load stands below `percent` of its
/// threads. A machine whose load does not read is not calm, so it never opens seats on a figure it lacks.
pub fn calm(load: Option<f64>, threads: usize, percent: u64) -> bool {
  let Some(load) = load else { return false };
  let float = |count: u64| f64::from(u32::try_from(count).unwrap_or(u32::MAX));

  load * 100.0 < float(u64::try_from(threads).unwrap_or(u64::MAX)) * float(percent)
}
