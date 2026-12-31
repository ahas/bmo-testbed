//! The main copies (docs/checks.md, 「The main copies」), each line with the `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MainCopyPolicy {
  pub read_trees_kept: String,
  pub lock_seconds: u64,
  pub line_seconds: u64,
  pub rounds: u32,
  pub brought: String,
  pub brought_known: String,
  pub unmoved: String,
  pub unreadable: String,
  pub line_held: String,
  pub moving: String,
  pub locked: String,
  pub headless: String,
  pub behind: String,
  pub behind_failed: String,
  pub moved_under: String,
}

super::part!(pub MAIN_COPY: MainCopyPolicy = "main-copy.toml");
