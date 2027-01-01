//! What a change is measured against (docs/checks.md, 「The change check」): the numbers, what leaves a file
//! out, and the notices, each line with the `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measures {
  pub numbers: Numbers,
  pub left_out: LeftOut,
  pub words: Words,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
  pub file_lines: usize,
  pub test_seconds: u64,
  pub grown_percent: u64,
  pub file_notices: usize,
  pub slow_steps: usize,
  pub long_tests_kept: usize,
  pub long_test_seconds: i64,
  pub heard_poll_ms: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeftOut {
  pub head_lines: usize,
  pub generated_marks: Vec<String>,
  pub vendored_folders: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Words {
  pub grown_file: String,
  pub more_files: String,
  pub long_tests: String,
  pub slow_step: String,
  pub slow_tests: String,
  pub slow_test: String,
  pub slow_tests_joiner: String,
}

super::part!(pub MEASURES: Measures = "measures.toml");
