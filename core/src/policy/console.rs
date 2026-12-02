//! `bmo test console` (docs/boundary.md, 「`test console`」): the one browser-console verb's usage, its
//! numbers and its lines, each with the `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Console {
  pub words: Words,
  pub numbers: Numbers,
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
  pub ready_seconds: u64,
  pub poll_ms: u64,
  pub ask_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lines {
  pub mark: String,
  pub probing: String,
  pub up: String,
  pub ready: String,
  pub waiting: String,
  pub half_start: String,
  pub restart: String,
  pub down: String,
  pub down_done: String,
  pub kept: String,
  pub elsewhere: String,
  pub no_declaration: String,
  pub restart_elsewhere: String,
  pub failed: String,
  pub tally: String,
  pub run_log: String,
  pub console_log: String,
}

super::part!(pub CONSOLE: Console = "console.toml");
