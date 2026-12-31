//! How long the tests of a Cargo test run took and what they held (docs/testbed.md, 「The lanes」), kept by its
//! repository, folder and whole words, so a run of chosen tests and a whole one stand apart.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command_record::{CommandKey, keep_record};
use crate::memory_gate::TestsTook;
use crate::policy::lanes::LANES;
use crate::queue::now_ms;
use crate::short_run::usual_seconds;
use crate::turn::Env;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct TestRun {
  seconds: f64,
  bytes: Option<u64>,
  ended: i64,
}

/// The record of one Cargo test command's test times.
pub struct TestRunRecord {
  file: PathBuf,
}

impl TestRunRecord {
  /// The record of `cargo` with `args` run in `dir`; none where `env` names no data root or the checkout's
  /// declaration does not read.
  pub fn of(env: &Env, dir: &Path, args: &[String]) -> Option<Self> {
    let words = shlex::try_join(std::iter::once("cargo").chain(args.iter().map(String::as_str))).ok()?;
    let key = CommandKey::of(env, &dir.to_string_lossy(), &words)?;

    Some(Self {
      file: key.file_in("test-runs"),
    })
  }

  // A record that does not read is no record.
  fn runs(&self) -> Vec<TestRun> {
    std::fs::read_to_string(&self.file)
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default()
  }

  /// The usual time of the kept runs and the largest peak of the last of them; none before the first.
  pub fn known(&self) -> Option<TestsTook> {
    let runs = self.runs();
    let recent = LANES.short_runs.recent_file_runs;

    Some(TestsTook {
      seconds: usual_seconds(runs.iter().map(|run| run.seconds))?,
      bytes: runs.iter().rev().filter_map(|run| run.bytes).take(recent).max(),
    })
  }

  pub fn keep(&self, took: TestsTook) {
    let mut runs = self.runs();

    runs.push(TestRun {
      seconds: took.seconds,
      bytes: took.bytes,
      ended: now_ms(),
    });

    let past = runs.len().saturating_sub(LANES.short_runs.kept_file_runs);

    if let Ok(text) = serde_json::to_string(&runs[past..]) {
      keep_record(&self.file, &text, LANES.memory_gate.keep_days);
    }
  }
}
