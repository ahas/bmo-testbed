//! The place a job keeps for its next short test (docs/testbed.md, 「The turn」): for each checkout, when its
//! last short turns first stood in line and how long they have run from that place, taken by one test alone.

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::command_record::{keep_record, take_record};
use crate::declaration::Repository;
use crate::digest::digest_of;
use crate::policy::lanes::LANES;
use crate::queue::now_ms;
use crate::turn::Env;
use crate::verb::data_root_of;

/// A place kept: when it first stood in line, the seconds its turns have run from it, and when the last ended.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
  pub stood: i64,
  pub ran_seconds: f64,
  pub ended: i64,
}

/// The place of one checkout.
#[derive(Debug)]
pub struct Places {
  file: PathBuf,
}

impl Places {
  /// The place of the checkout `dir` stands in; none where `env` names no data root or the checkout's
  /// declaration does not read.
  pub fn of(env: &Env, dir: &str) -> Option<Self> {
    let root = data_root_of(env).ok()?;
    let top = Repository::read(Path::new(dir)).ok()?.root.canonicalize().ok()?;
    let digest = digest_of(top.as_os_str().as_encoded_bytes()).ok()?.sha256;

    Some(Self {
      file: root.join("testbed").join("places").join(digest),
    })
  }

  /// The place kept, taken away as it is read so one caller alone has it; none where the last turn ended too
  /// long before `now`.
  pub fn take(&self, now: i64) -> Option<Place> {
    let place: Place = serde_json::from_str(&take_record(&self.file)?).ok()?;
    let window = i64::try_from(LANES.short_runs.place_seconds.saturating_mul(1000)).unwrap_or(i64::MAX);

    (now - place.ended <= window).then_some(place)
  }

  /// A turn from the place first stood at `stood` ended at `now`, having run `ran` seconds after `before` of
  /// the place's earlier turns: kept where the turn and the sum are short, and no place left otherwise.
  pub fn ran(&self, stood: i64, before: f64, ran: f64, now: i64) {
    let place = Place {
      stood,
      ran_seconds: before + ran,
      ended: now,
    };
    let kept = ran <= LANES.short_runs.place_run_seconds as f64
      && place.ran_seconds <= LANES.short_runs.place_total_seconds as f64;

    if kept && let Ok(text) = serde_json::to_string(&place) {
      keep_record(&self.file, &text, LANES.memory_gate.keep_days);
    } else {
      let _ = std::fs::remove_file(&self.file);
    }
  }
}

/// A turn held from a place, which keeps or ends the place as it is let go.
pub(crate) struct Chain {
  places: Places,
  stood: i64,
  before: f64,
  came: Instant,
}

impl Chain {
  pub(crate) fn start(places: Places, stood: i64, before: f64) -> Self {
    Self {
      places,
      stood,
      before,
      came: Instant::now(),
    }
  }
}

impl Drop for Chain {
  fn drop(&mut self) {
    self.places.ran(self.stood, self.before, self.came.elapsed().as_secs_f64(), now_ms());
  }
}
