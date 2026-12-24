//! The numbers and words of the compile cache: the gate before it and the verb tending its server
//! (docs/deploy.md, 「The compile cache」).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompileCache {
  pub close_poll_milliseconds: u64,
  pub server_unit: String,
  pub store_dir: String,
  pub answer_seconds: u64,
  pub compile_seconds: u64,
  pub written_seconds: u64,
  pub drain_seconds: u64,
  pub control_seconds: u64,
  pub start_seconds: u64,
  pub retry_seconds: u64,
  pub poll_milliseconds: u64,
  pub words: CompileCacheWords,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompileCacheWords {
  pub no_program: String,
  pub locked: String,
  pub holder: String,
  pub healthy: String,
  pub revived: String,
  pub broken: String,
  pub summary: String,
  pub inactive: String,
  pub no_answer: String,
  pub no_server: String,
  pub elsewhere: String,
  pub compile_failed: String,
  pub not_stored: String,
  pub not_found: String,
  pub busy: String,
  pub command_failed: String,
  pub not_up: String,
  pub overran: String,
}

super::part!(pub COMPILE_CACHE: CompileCache = "compile-cache.toml");
