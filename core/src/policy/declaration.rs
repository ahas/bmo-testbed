//! A repository's declaration (docs/declaration.md): the file it is read from, the default each key it
//! leaves out takes, and what a declaration that does not read is refused with, each line with the
//! `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestDefaults {
  pub memory_gb: u64,
  pub test_timeout_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseDefaults {
  pub max_files: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectsDefaults {
  pub check_script: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolsDefaults {
  pub manifest: String,
  pub check_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckDefaults {
  pub main: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildDefaults {
  pub cargo_profile: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployDefaults {
  pub link: String,
  pub health_wait_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupDefaults {
  pub keep: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
  pub test: TestDefaults,
  pub database: DatabaseDefaults,
  pub projects: ProjectsDefaults,
  pub tools: ToolsDefaults,
  pub check: CheckDefaults,
  pub build: BuildDefaults,
  pub deploy: DeployDefaults,
  pub backup: BackupDefaults,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhyWords {
  pub unknown_language: String,
  pub needs_input: String,
  pub needs_data_root: String,
  pub half_database: String,
  pub half_reads: String,
  pub no_silence: String,
  pub no_test_limit: String,
  pub bad_toolchain: String,
  pub bad_test_program: String,
  pub bad_program: String,
  pub bad_tool_url: String,
  pub bad_tool_sha256: String,
  pub no_tool_programs: String,
  pub bad_tool_program: String,
  pub bad_tool_path: String,
  pub bad_package: String,
  pub bad_rust_target: String,
  pub duplicate_step: String,
  pub duplicate_rule: String,
  pub bad_glob: String,
  pub bad_line: String,
  pub no_reason: String,
  pub empty_exception: String,
  pub empty_allowance: String,
  pub no_allowance_reason: String,
  pub no_ready: String,
  pub two_ready: String,
  pub zero_port: String,
  pub half_console: String,
  pub restart_alone: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefusalWords {
  pub unreadable: String,
  pub top_level: String,
  pub other_major: String,
  pub breaks: String,
  pub why: WhyWords,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
  pub file: String,
  pub schema_major: u64,
  pub defaults: Defaults,
  pub refusal: RefusalWords,
}

super::part!(pub DECLARATION: Declaration = "declaration.toml");
