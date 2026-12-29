//! What a run on GitHub Actions' runners says and keeps to (`policy/runners.toml`), and the two workflows
//! that run there, carried in the binary.

use serde::Deserialize;

/// The workflow running a plan's jobs, committed as `.github/workflows/bench.yml` onto the bench branch.
pub const BENCH_WORKFLOW: &str =
  include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../policy/runners/bench.yml"));

/// The workflow building the testbed's binary for the runners and publishing it as a prerelease.
pub const BINARY_WORKFLOW: &str =
  include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../policy/runners/binary.yml"));

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerNumbers {
  pub bench: String,
  pub free_disk_gigabytes: u64,
  pub disk_look_seconds: u64,
  pub withheld_prefixes: Vec<String>,
  pub withheld: Vec<String>,
  pub set: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendNumbers {
  /// The most runner jobs standing at once, where the settings name no other.
  pub concurrent: u64,
  /// A run waiting this long for a seat is sent to the runners as well.
  pub after_seconds: u64,
  /// The past run time one share is given.
  pub share_seconds: u64,
  pub most_shares: u64,
  /// A claimed run is given up no sooner than this.
  pub least_limit_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerWords {
  pub unread_plan: String,
  pub no_job: String,
  pub no_home: String,
  pub outside: String,
  pub no_program: String,
  pub no_disk: String,
  pub unplaced: String,
  pub unstarted: String,
  pub not_run: String,
  pub unwritten: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runners {
  pub runner: RunnerNumbers,
  pub send: SendNumbers,
  pub words: RunnerWords,
}

super::part!(pub RUNNERS: Runners = "runners.toml");
