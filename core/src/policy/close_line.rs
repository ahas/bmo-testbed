//! What the repository's close line says and the number it keeps to (docs/testbed.md, 「The close
//! line」), each line with the `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineWords {
  pub waiting: String,
  pub blocked: String,
  pub nobody: String,
  pub joiner: String,
  pub pid: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineNumbers {
  pub notice_seconds: u64,
  pub pass_limit: usize,
  pub held_tell_seconds: i64,
  pub lock_name_chars: usize,
  pub lock_digest_chars: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StretchWords {
  pub command: String,
  pub front_first: String,
  pub held: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldWords {
  pub held: String,
  pub joiner: String,
  pub not_a_checkout: String,
  pub gone: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueWords {
  pub not_a_checkout: String,
  pub same_repository: String,
  pub unread: String,
  pub unknown_checkout: String,
  pub gone: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhyWords {
  pub no_commit: String,
  pub under: String,
  pub protected: String,
  pub landing: String,
  pub held: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldWords {
  pub summary: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloseLine {
  pub line: LineWords,
  pub why: WhyWords,
  pub held: HeldWords,
  pub hold: HoldWords,
  pub queue: QueueWords,
  pub numbers: LineNumbers,
  pub stretch: StretchWords,
}

super::part!(pub CLOSE_LINE: CloseLine = "close-line.toml");
