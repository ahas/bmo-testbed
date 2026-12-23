//! `bmo wait` (docs/boundary.md, 「`wait`」): the one waiting device's usage, its numbers, the road to the
//! agency service, and the lines it ends on, each with the `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wait {
  pub words: Words,
  pub numbers: Numbers,
  pub agency: Agency,
  pub lines: Lines,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Words {
  pub usage: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
  pub timeout_seconds: u64,
  pub poll_ms: u64,
  pub ask_seconds: u64,
  pub window_bytes: u64,
  pub writer_check_ms: u64,
  pub writer_misses: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agency {
  /// Each variable naming the service's base address, environment first and then the settings file.
  pub address_variables: Vec<String>,
  pub port_variable: String,
  /// {port} is the named port, on this machine's loopback.
  pub port_address: String,
  /// Each variable naming the old token itself, optional.
  pub token_variables: Vec<String>,
  /// Each variable naming a file whose contents are the old token itself.
  pub token_file_variables: Vec<String>,
  pub env_file: String,
  /// {id} is the run's id.
  pub run_route: String,
  /// The states the service answers for a run that is going.
  pub going: Vec<String>,
  pub absent: String,
  pub unnamed: String,
  pub no_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lines {
  pub run_ended: String,
  pub run_still: String,
  pub agent_ended: String,
  pub agent_still: String,
  pub log_seen: String,
  pub log_arrived: String,
  pub log_still: String,
  pub log_lines_still: String,
  pub log_writer_gone: String,
  pub log_lines_writer_gone: String,
  pub process_gone: String,
  pub process_still: String,
  pub log_unasked: String,
  pub no_lines: String,
  pub no_id: String,
}

super::part!(pub WAIT: Wait = "wait.toml");
