//! The fixed numbers, names and words, read through core's policy loader from `policy/dedupe.toml`.

use std::sync::LazyLock;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
  pub min_bytes: u64,
  pub rewritten_after_seconds: u64,
  pub read_bytes_per_second: u64,
  pub chunk_bytes: usize,
  pub failures_said: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Names {
  pub settings_file: String,
  pub index_dir: String,
  pub index_file: String,
  pub temporary_prefix: String,
  pub lock: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Words {
  pub settings_unread: String,
  pub settings_wrong: String,
  pub index_failed: String,
  pub file_failed: String,
  pub left_aside: String,
  pub no_settings: String,
  pub holder: String,
  pub locked: String,
  pub set_line: String,
  pub total: String,
  pub dry_total: String,
  pub more_failures: String,
  pub failed_summary: String,
  pub failed_event: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DedupePolicy {
  pub numbers: Numbers,
  pub names: Names,
  pub words: Words,
}

pub static DEDUPE: LazyLock<DedupePolicy> = LazyLock::new(|| {
  bmo_testbed_core::policy::read(
    "dedupe.toml",
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../policy/dedupe.toml")),
  )
});
