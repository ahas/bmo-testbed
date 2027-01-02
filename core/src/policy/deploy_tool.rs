//! What the hosted deploy tool reads and says (docs/deploy.md, 「The hosted deploy tool」): the entries it
//! answers, how it waits a deployment out, and the lines it answers with.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
  pub poll_seconds: u64,
  pub journal_lines: usize,
  pub commit_shortest: usize,
  pub commit_longest: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lines {
  pub taken_back: String,
  pub live: String,
  pub unchanged: String,
  pub going_back: String,
  pub previous: String,
  pub no_previous: String,
  pub message: String,
  pub unit: String,
  pub deployment: String,
  pub live_bare: String,
  pub ended: String,
  pub journal_heading: String,
  pub no_stage: String,
  pub no_reason: String,
  pub no_unit_named: String,
  pub not_live: String,
  pub not_written: String,
  pub nothing_recorded: String,
  pub unasked: String,
  pub journal_unread: String,
  pub refused: String,
  pub not_raised: String,
  pub not_urgent: String,
  pub held: String,
  pub held_behind: String,
  pub held_on: String,
  pub held_goes: String,
  pub held_urgent: String,
  pub held_attach: String,
  pub failed: String,
  pub no_code: String,
  pub no_unit: String,
  pub not_started: String,
  pub said_unit: String,
  pub said_how: String,
  pub arguments: String,
  pub empty: String,
  pub commit: String,
  pub no_registry: String,
  pub registry: String,
  pub unknown: String,
  pub unread: String,
  pub no_names: String,
  pub ambiguous: String,
  pub no_deploy: String,
  pub waiting_answer: String,
  pub waiting_none: String,
  pub waiting_dry: String,
  pub waiting_never: String,
  pub waiting_head: String,
  pub waiting_unread: String,
  pub waiting_passed: String,
  pub waiting_held: String,
  pub waiting_lock: String,
  pub waiting_follow: String,
  pub waiting_source: String,
  pub waiting_empty: String,
  pub cancel_none: String,
  pub cancel_carried: String,
  pub cancel_refused: String,
  pub cancelled: String,
  pub cancel_begun: String,
  pub cancel_unread: String,
  pub nobody: String,
  pub attach_none: String,
  pub attach_unread: String,
  pub taken_up_none: String,
  pub request: String,
  pub protocol: String,
  pub other_entry: String,
  pub no_resources: String,
  pub other_kind: String,
}

/// The entries the tool answers, by their full names.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entries {
  pub deploy: String,
  pub waiting: String,
  pub cancel: String,
  pub rollback: String,
  pub history: String,
  pub history_set: String,
  pub history_remove: String,
}

impl Entries {
  /// Every entry, in the manifest's order.
  pub fn all(&self) -> [&str; 7] {
    [
      &self.deploy,
      &self.waiting,
      &self.cancel,
      &self.rollback,
      &self.history,
      &self.history_set,
      &self.history_remove,
    ]
  }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployTool {
  pub entries: Entries,
  pub numbers: Numbers,
  pub lines: Lines,
}

super::part!(pub DEPLOY_TOOL: DeployTool = "deploy-tool.toml");
