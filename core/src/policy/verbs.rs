//! The binary's own words (docs/boundary.md, 「The binary」): the usage each verb prints and what each verb
//! says of itself, each line with the `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunsWords {
  pub run: String,
  pub step: String,
  pub long_test: String,
  pub none: String,
  pub no_checkout: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageWords {
  pub binary: String,
  pub run: String,
  pub runner: String,
  pub runner_packages: String,
  pub runner_tools: String,
  pub runner_holds: String,
  pub runner_cache: String,
  pub status: String,
  pub runs: String,
  pub close_line: String,
  pub close_queue: String,
  pub closes: String,
  pub classify: String,
  pub call: String,
  pub suite: String,
  pub dependents: String,
  pub passed: String,
  pub toolchain: String,
  pub count: String,
  pub log: String,
  pub delete_log: String,
  pub template: String,
  pub check: String,
  pub imports: String,
  pub cargo: String,
  pub prune: String,
  pub full: String,
  pub nightly: String,
  pub deploy: String,
  pub deploy_first: String,
  pub deploy_urgent: String,
  pub deploy_cancel: String,
  pub deploy_sources: String,
  pub deploy_follow: String,
  pub remove: String,
  pub deploy_history: String,
  pub backups: String,
  pub backup: String,
  pub dedupe: String,
  pub compile_cache: String,
  pub placed: String,
  pub crate_tests: String,
  pub serve: String,
  pub mcp: String,
  pub notice: String,
  pub identity: String,
  pub shared_versions: String,
}

/// What `shared-versions take` and `move` say (docs/boundary.md, 「`shared-versions`」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedVerbWords {
  pub unwritable: String,
  pub no_snapshot: String,
  pub undeclared: String,
  pub two_shared: String,
  pub shared_not_given: String,
  pub unlisted_twice: String,
  pub bad_spec: String,
  pub unread: String,
  pub unresolved: String,
  pub unheld: String,
  pub unheld_named: String,
  pub without_needed: String,
  pub unsettled: String,
  pub left_behind: String,
  pub left_out: String,
  pub refused: String,
  pub unwritten: String,
  pub wrote: String,
  pub unchanged: String,
  pub off_table: String,
  pub moved: String,
  pub left_without: String,
  pub unit: String,
  pub how: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValueWords {
  pub not_named: String,
  pub not_a_time: String,
  pub not_namespace: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupsWords {
  pub none_declared: String,
  pub local_only: String,
  pub holder: String,
  pub locked: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryWords {
  pub unread: String,
  pub none: String,
  pub of: String,
  pub unchanged: String,
  pub running: String,
  pub live: String,
  pub rolled_back: String,
  pub failed: String,
  pub stopped: String,
  pub gone: String,
  pub killed: String,
  pub lost: String,
  pub nothing_laid: String,
  pub rollback: String,
  pub urgent: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallWords {
  pub run: String,
  pub none: String,
  pub no_id: String,
  pub unit: String,
  pub how: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassifyWords {
  pub light: String,
  pub heavy: String,
  pub instead: String,
  pub instead_narrow: String,
  pub unread: String,
  pub depth_most: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountWords {
  pub home_unset: String,
  pub data_root_unset: String,
  pub name_unknown: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnWords {
  pub unchecked: String,
  pub untouched: String,
  pub unstarted: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogWords {
  pub unstarted_divisor: usize,
  pub missing: String,
  pub no_summary: String,
  pub failures: String,
  pub unstarted: String,
  pub item: String,
  pub count: String,
  pub joiner: String,
  pub unit: String,
  pub how: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteLogWords {
  pub removed: String,
  pub missing: String,
  pub outside: String,
  pub not_log: String,
  pub nothing: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityWords {
  pub made: String,
  pub stands: String,
  pub unreadable: String,
  pub missing: String,
  pub own_namespace: String,
  pub credential_refusals: Vec<u16>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckWords {
  pub unread: String,
  pub server_down: String,
  pub not_enabled: String,
  pub settled: String,
  pub unsettled: String,
  pub no_checkout: String,
  pub twice: String,
  pub no_commit: String,
  pub not_ancestor: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashesWords {
  pub file: String,
  pub before: String,
  pub after: String,
  pub none: String,
  pub written: String,
  pub can: String,
  pub missing: String,
  pub unreadable: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportsWords {
  pub to: String,
  pub missing: String,
  pub ambiguous: String,
  pub clean: String,
  pub not_files: String,
  pub not_checkout: String,
  pub refused: String,
  pub nothing_written: String,
  pub none_written: String,
  pub to_fix: String,
  pub fixed: String,
  pub unit: String,
  pub how: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PassedWords {
  pub found: String,
  pub none: String,
  pub found_check: String,
  pub none_check: String,
  pub found_last: String,
  pub none_last: String,
  pub no_commit: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PruneWords {
  pub gone: String,
  pub noatime: String,
  pub too_short: String,
  pub no_hours: String,
  pub locked: String,
  pub everything: String,
  pub spans: String,
  pub heading: String,
  pub removed: String,
  pub dry: String,
  pub counts: String,
  pub named: String,
  pub cleared: String,
  pub bytes: String,
  pub free: String,
  pub held: String,
  pub gigabytes: String,
  pub over: String,
  pub ceiling: String,
  pub ceiling_named: String,
  pub ceiling_policy: String,
  pub ceiling_within: String,
  pub ceiling_lowered: String,
  pub enforce_heading: String,
  pub enforced: String,
  pub enforced_held: String,
  pub still_over: String,
  pub holder: String,
  pub no_holder: String,
  pub shared_units: String,
  pub checkout_units: String,
  pub checkout_dirs: String,
  pub passed_units: String,
  pub passed_dirs: String,
  pub close_units: String,
  pub close_dirs: String,
  pub deployment_units: String,
  pub deployment_dirs: String,
  pub by_build_lock: String,
  pub by_deployment: String,
  pub by_program: String,
  pub by_turn: String,
  pub by_close_line: String,
  pub used_since: String,
  pub held_longest: String,
  pub build_heading: String,
  pub build_counts: String,
  pub build_not_removed: String,
  pub registry_unread: String,
  pub trimmed: String,
  pub trim_failed: String,
  pub trim_failed_summary: String,
  pub trim_waits: String,
  pub trim_running: String,
  pub prune_running: String,
  pub trim_gone: String,
  pub no_placed: String,
  pub disk_low_summary: String,
  pub disk_low_held: String,
  pub disk_low_outside: String,
  pub not_due: String,
  pub store_usable: String,
  pub superseded: String,
  pub idle: String,
  pub idle_deployments: String,
  pub placed_heading: String,
  pub placed_free: String,
  pub placed_low: String,
  pub placed_unread: String,
  pub placed_unreached: String,
  pub placed_disk: String,
  pub placed_low_summary: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClosesWords {
  pub row: String,
  pub total: String,
  pub none: String,
  pub unread: String,
  pub landed: String,
  pub refused: String,
  pub stopped: String,
  pub kept: String,
  pub unit: String,
  pub how: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verbs {
  pub closes: ClosesWords,
  pub usage: UsageWords,
  pub runs: RunsWords,
  pub classify: ClassifyWords,
  pub call: CallWords,
  pub account: AccountWords,
  pub own: OwnWords,
  pub log: LogWords,
  pub delete_log: DeleteLogWords,
  pub identity: IdentityWords,
  pub shared_versions: SharedVerbWords,
  pub check: CheckWords,
  pub dashes: DashesWords,
  pub imports: ImportsWords,
  pub words: ValueWords,
  pub backups: BackupsWords,
  pub history: HistoryWords,
  pub passed: PassedWords,
  pub prune: PruneWords,
}

super::part!(pub VERBS: Verbs = "verbs.toml");
