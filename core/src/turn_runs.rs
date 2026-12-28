//! How long a command's turns waited and ran (docs/testbed.md, 「The result」), kept by its repository and
//! command and written as each turn is let go, however short it was.

use std::path::PathBuf;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::command_record::{CommandKey, keep_record};
use crate::policy::lanes::LANES;
use crate::queue::now_ms;
use crate::turn::Env;

/// One turn of a command, from asked to let go.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnRun {
  pub waited_seconds: f64,
  pub ran_seconds: f64,
  /// It ran in a short command's seat.
  pub short: bool,
  /// When it ended, in milliseconds.
  pub ended: i64,
}

#[derive(Serialize, Deserialize)]
struct Kept {
  repository: String,
  command: String,
  runs: Vec<TurnRun>,
}

/// The file keeping the last turns of one command in one folder of a repository, whatever checkout it ran in.
#[derive(Debug)]
pub struct TurnRuns {
  file: PathBuf,
  repository: String,
  command: String,
}

impl TurnRuns {
  /// The record of `command` run in `checkout`; none where the command has no key.
  pub fn of(env: &Env, checkout: &str, command: &str) -> Option<Self> {
    CommandKey::of(env, checkout, command).map(|key| Self::keyed(&key))
  }

  pub(crate) fn keyed(key: &CommandKey) -> Self {
    Self {
      file: key.file_in("turn-runs"),
      repository: key.repository.clone(),
      command: key.command.clone(),
    }
  }

  /// The turns kept, oldest first; a record that does not read is no record.
  pub fn runs(&self) -> Vec<TurnRun> {
    std::fs::read_to_string(&self.file)
      .ok()
      .and_then(|text| serde_json::from_str::<Kept>(&text).ok())
      .map_or_else(Vec::new, |kept| kept.runs)
  }

  /// A turn kept, the oldest past the policy's count let go.
  pub fn keep(&self, run: TurnRun) {
    let mut runs = self.runs();

    runs.push(run);

    let past = runs.len().saturating_sub(LANES.memory_gate.kept_peaks);
    let kept = Kept {
      repository: self.repository.clone(),
      command: self.command.clone(),
      runs: runs.split_off(past),
    };

    if let Ok(text) = serde_json::to_string(&kept) {
      keep_record(&self.file, &text, LANES.memory_gate.keep_days);
    }
  }
}

/// A turn from the moment it came; its wait and run are kept when it is dropped.
pub(crate) struct Timing {
  runs: TurnRuns,
  waited_seconds: f64,
  short: bool,
  came: Instant,
}

impl Timing {
  pub(crate) fn start(runs: TurnRuns, waited_seconds: f64, short: bool) -> Self {
    Self {
      runs,
      waited_seconds,
      short,
      came: Instant::now(),
    }
  }
}

impl Drop for Timing {
  fn drop(&mut self) {
    self.runs.keep(TurnRun {
      waited_seconds: self.waited_seconds,
      ran_seconds: self.came.elapsed().as_secs_f64(),
      short: self.short,
      ended: now_ms(),
    });
  }
}
