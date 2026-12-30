//! What the `dependents` verb reads and says (docs/suite.md, 「The dependents of a major change」): the
//! machine-level registry of checkouts and the lines it answers with.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineWords {
  pub heading: String,
  pub none: String,
  pub unread: String,
  pub declaration: String,
  pub entry: String,
  pub running: String,
  pub pass: String,
  pub fail: String,
  pub fail_above: String,
  pub unstarted: String,
  pub passed_all: String,
  pub failed_some: String,
  pub unstarted_some: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsumerWords {
  pub no_repository: String,
  pub lock: String,
  pub holder: String,
  pub fetch_at_once: usize,
  pub pass_days: u64,
  pub open: String,
  pub waiting: String,
  pub fetch_failed: String,
  pub passed: String,
  pub already_passed: String,
  pub standing: String,
  pub unread: String,
  pub skipped: String,
  pub unbuilt: String,
  pub already_broken: String,
  pub over_ceiling: String,
  pub failed: String,
  pub against: String,
  pub against_joiner: String,
  pub unchecked: String,
  pub used: String,
  pub command_ended: String,
  pub command_over_ceiling: String,
  pub no_command: String,
  pub signal: String,
  pub silent: String,
  pub no_said: String,
  pub unplanned: String,
  pub unfinished: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MendWords {
  pub mended: String,
  pub mended_entries: String,
  pub added: String,
  pub removed: String,
  pub unmendable: String,
  pub unread: String,
  pub unparsed: String,
  pub unparsed_reference: String,
  pub moved: String,
  pub moved_entry: String,
  pub off_reference: String,
  pub unpinned: String,
  pub circling: String,
  pub step: String,
  pub step_joiner: String,
  pub stray_joiner: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockWords {
  pub attempts: usize,
  pub message: String,
  pub no_since: String,
  pub none: String,
  pub pushed: String,
  pub current: String,
  pub left: String,
  pub unfetched: String,
  pub moved: String,
  pub unmade: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependents {
  pub registry: String,
  pub lines: LineWords,
  pub consumers: ConsumerWords,
  pub mend: MendWords,
  pub locks: LockWords,
}

super::part!(pub DEPENDENTS: Dependents = "dependents.toml");
