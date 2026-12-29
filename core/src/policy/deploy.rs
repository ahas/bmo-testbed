//! What a deployment says where its caller reads it (docs/deploy.md), each line with the `{name}` marks
//! its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackWords {
  pub restart_refused: String,
  pub not_answering: String,
  pub ran_out: String,
  pub died_after_start: String,
  pub step_failed: String,
  pub answers: String,
  pub silent: String,
  pub first: String,
  pub before_start: String,
  pub tree: String,
  pub overtaken: String,
  pub bot_down: String,
  pub cause: String,
  pub reason: String,
  pub step_reason: String,
  pub console_refused: String,
  pub console_reason: String,
  pub waited: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
  pub dirty_shown: usize,
  pub failed_tests_shown: usize,
  pub quoted_chars: usize,
  pub command_chars: usize,
  pub releases_told_above: usize,
  pub health_poll_ms: u64,
  pub unit_check_ms: u64,
  pub journal_lines: usize,
  pub passed_gate_hours: i64,
  pub line_say_seconds: u64,
  pub line_bound_minutes: u64,
  pub restart_bound_minutes: u64,
  pub retry_pause_seconds: u64,
  pub retry_minutes: u64,
  pub hold_poll_seconds: u64,
  pub hold_ask_seconds: u64,
  pub hold_unknown_asks: u32,
  pub other_start_seconds: u64,
  pub other_falls: u32,
  pub other_wait_seconds: u64,
  pub other_poll_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HoldWords {
  pub holding: String,
  pub goes_by_itself: String,
  pub how_urgent: String,
  pub released: String,
  pub urgent: String,
  pub given_up: String,
  pub unread: String,
  pub exit: String,
  pub signal: String,
  pub unanswered: String,
  pub not_run: String,
  pub made_urgent: String,
  pub urgent_unit: String,
  pub urgent_already: String,
  pub urgent_not_running: String,
  pub urgent_unwritten: String,
  pub urgent_harness: String,
  pub unregistered: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunWords {
  pub others_waiting: String,
  pub step_named: String,
  pub probe_named: String,
  pub refused: String,
  pub no_deploy: String,
  pub harness: String,
  pub data_relative: String,
  pub data_in_tree: String,
  pub data_missing: String,
  pub backup_in_data: String,
  pub backup_in_tree: String,
  pub env_missing: String,
  pub fetch_failed: String,
  pub no_commit: String,
  pub commit_no_deploy: String,
  pub commit_elsewhere: String,
  pub root_held: String,
  pub local_commit: String,
  pub unmerged_commit: String,
  pub deploying: String,
  pub line_waiting: String,
  pub line_taken: String,
  pub line_here: String,
  pub line_bound: String,
  pub line_nobody: String,
  pub root_waiting: String,
  pub root_taken: String,
  pub restart_waiting: String,
  pub restart_taken: String,
  pub restart_bound: String,
  pub joined: String,
  pub primary: String,
  pub first_named: String,
  pub first_marked: String,
  pub first_raised: String,
  pub line_first: String,
  pub raise_done: String,
  pub raise_unit: String,
  pub raise_holding: String,
  pub raise_already: String,
  pub raise_not_running: String,
  pub raise_past: String,
  pub raise_unread: String,
  pub raise_unwritten: String,
  pub cancelled: String,
  pub cancel_done: String,
  pub cancel_unit: String,
  pub cancel_holding: String,
  pub cancel_carried: String,
  pub cancel_already: String,
  pub cancel_not_running: String,
  pub cancel_past: String,
  pub cancel_unread: String,
  pub cancel_unwritten: String,
  pub cancel_harness: String,
  pub raise_who: String,
  pub retrying: String,
  pub connection_lost: String,
  pub gate_work: String,
  pub again: String,
  pub unchanged: String,
  pub attached: String,
  pub joined_waiting: String,
  pub failed_unmoved: String,
  pub failed_waiting: String,
  pub major: String,
  pub unit_faults: String,
  pub dry: String,
  pub nothing_live: String,
  pub adopted: String,
  pub adopt_failed: String,
  pub gate_left_out: String,
  pub gate_failed: String,
  pub gate_check: String,
  pub gate_suite: String,
  pub gate_unprovided: String,
  pub gate_failed_tests: String,
  pub gate_more_tests: String,
  pub gate_tests_joiner: String,
  pub gate_log: String,
  pub suite_left_out: String,
  pub on: String,
  pub gate_passed_before: String,
  pub flaky: String,
  pub backup_none: String,
  pub backup_unnamed: String,
  pub backup_taken: String,
  pub backup_failed: String,
  pub prepare_failed: String,
  pub prepared: String,
  pub setup_failed: String,
  pub build_failed: String,
  pub build_unfinished: String,
  pub metadata_failed: String,
  pub target_unmarked: String,
  pub place_failed: String,
  pub placed: String,
  pub built_above_c_library: String,
  pub built_here_again: String,
  pub before_failed: String,
  pub unrecorded: String,
  pub recorded: String,
  pub unresolved: String,
  pub flip_failed: String,
  pub flipped: String,
  pub relinked: String,
  pub dangling: String,
  pub set_aside: String,
  pub link_failed: String,
  pub linked: String,
  pub timer_failed: String,
  pub restarted: String,
  pub restart_failed: String,
  pub left_running: String,
  pub no_bot: String,
  pub stop_failed: String,
  pub before_start: String,
  pub before_start_step: String,
  pub before_start_failed: String,
  pub waiting: String,
  pub watching: String,
  pub stayed: String,
  pub retired: String,
  pub retired_plain: String,
  pub unretired: String,
  pub after_failed: String,
  pub pruned: String,
  pub kept_pinned: String,
  pub pinned_summary: String,
  pub retired_trees: String,
  pub warning: String,
  pub placed_laid: String,
  pub placed_unlaid: String,
  pub testbed_brought: String,
  pub testbed_unbrought: String,
  pub upload_started: String,
  pub upload_failed: String,
  pub live: String,
  pub live_alone: String,
  pub deployed_summary: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptWords {
  pub retired_earlier: String,
  pub a_file: String,
  pub no_worktree: String,
  pub not_built_from: String,
  pub adopting: String,
  pub elsewhere: String,
  pub not_exchanged: String,
  pub linked: String,
  pub retired: String,
  pub bin_not_taken: String,
  pub not_retired: String,
  pub not_repaired: String,
  pub submodule_not_pointed: String,
  pub not_removed: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootWords {
  pub not_run: String,
  pub exit: String,
  pub exit_said: String,
  pub a_signal: String,
  pub unasked: String,
  pub unit_is: String,
  pub strain: String,
  pub unknown: String,
  pub waited: String,
  pub gave_up: String,
  pub ran_out: String,
  pub cut: String,
  pub unit_unasked: String,
  pub unit: String,
  pub process: String,
  pub machine: String,
  pub journal: String,
  pub journal_unread: String,
  pub fell: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpansionWords {
  pub not_placed: String,
  pub source_unread: String,
  pub not_discarded: String,
  pub reading_not_made: String,
  pub reading_not_removed: String,
  pub not_emptied: String,
  pub failed: String,
  pub no_addresses: String,
  pub not_pinned: String,
  pub trees_unread: String,
  pub tree_absent: String,
  pub tree_unlinked: String,
  pub releases_unlinked: String,
  pub releases_blocked: String,
  pub not_committed: String,
  pub no_repository: String,
  pub holds_checkout: String,
  pub target_in_use: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollingWords {
  pub before_start: String,
  pub first: String,
  pub overtaken: String,
  pub back_to: String,
  pub would_not_stop: String,
  pub dangling: String,
  pub links_one: String,
  pub links_many: String,
  pub answers: String,
  pub silent: String,
  pub not_built: String,
  pub flip_failed: String,
  pub flipped: String,
  pub unrecorded: String,
  pub unlogged: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseWords {
  pub live_unbuilt: String,
  pub leftover: String,
  pub not_added: String,
  pub unread_processes: String,
  pub unread_under_way: String,
  pub not_removed: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeWords {
  pub dirty: String,
  pub more: String,
  pub no_commit: String,
  pub unpushed: String,
  pub unmerged: String,
  pub link_gone: String,
  pub link_several: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitWords {
  pub notice: String,
  pub not_started: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveWords {
  pub inside: String,
  pub holds: String,
}

/// What `deploy remove` says of each act it plans or makes (docs/deploy.md, 「Taking a repository off: `deploy
/// remove`」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemovalWords {
  pub planned: String,
  pub doing: String,
  pub step: String,
  pub unit: String,
  pub reload: String,
  pub tree: String,
  pub step_failed: String,
  pub unit_failed: String,
  pub tree_refused: String,
  pub no_live: String,
  pub planned_only: String,
  pub done: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deploy {
  pub rollback: RollbackWords,
  pub numbers: Numbers,
  pub run: RunWords,
  pub hold: HoldWords,
  pub adopt: AdoptWords,
  pub boot: BootWords,
  pub expansion: ExpansionWords,
  pub rolling: RollingWords,
  pub going_back: GoingBackWords,
  pub release: ReleaseWords,
  pub tree: TreeWords,
  pub unit: UnitWords,
  pub remove: RemoveWords,
  pub removal: RemovalWords,
  pub restarts: RestartWords,
  pub console: ConsoleWords,
}

/// What going back says (docs/deploy.md, 「Going back: `deploy rollback`」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoingBackWords {
  pub going_back: String,
  pub no_release: String,
  pub none_standing: String,
  pub live_mark: String,
  pub already_live: String,
  pub nothing_live: String,
  pub migrations: String,
  pub whole: String,
  pub rebuilt: String,
  pub held: String,
  pub logged: String,
  pub live: String,
  pub summary: String,
}

/// The console probe's words and the contract's routes, headers and statuses it asks by (docs/deploy.md,
/// 「The console probe」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsoleWords {
  pub layer_package: String,
  pub address_key: String,
  pub console_token_key: String,
  pub token_key: String,
  pub layer_field: String,
  pub words_field: String,
  pub bundle_field: String,
  pub stylesheet_field: String,
  pub role_field: String,
  pub owner_key_field: String,
  pub share_reads_field: String,
  pub credential_header: String,
  pub credential: String,
  pub owner_key: String,
  pub wait_seconds: u64,
  pub answered: u16,
  pub no_role: u16,
  pub not_console: u16,
  pub probing: String,
  pub held: String,
  pub no_pin: String,
  pub no_shared: String,
  pub no_layer: String,
  pub no_token: String,
  pub refused: String,
  pub point_reach: String,
  pub point_release: String,
  pub point_manifest: String,
  pub point_reading: String,
  pub point_layer: String,
  pub point_words: String,
  pub point_no_role: String,
  pub point_role: String,
  pub point_own_token: String,
  pub point_made_token: String,
  pub manifest: String,
  pub words: String,
  pub module: String,
  pub stylesheet: String,
  pub signal: String,
  pub reach_failed: String,
  pub reach_unread: String,
  pub status: String,
  pub unanswered: String,
  pub not_object: String,
  pub name_field: String,
  pub fit_file: String,
  pub fit_runtime: String,
  pub point_fit: String,
  pub no_fit: String,
  pub fit_unrun: String,
  pub fit_refused: String,
  pub fit_joiner: String,
  pub fit_quoted_chars: usize,
  pub hidden: String,
  pub no_release: String,
  pub files_joiner: String,
  pub reading_failed: String,
  pub no_field: String,
  pub layer_differs: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestartWords {
  pub putting: String,
  pub rolling_back: String,
}

super::part!(pub DEPLOY: Deploy = "deploy.toml");
