//! What the machine's turn for heavy commands says and the numbers it keeps to (docs/testbed.md), each
//! line with the `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneWords {
  pub wide: String,
  pub narrow: String,
  pub short: String,
  pub own: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
  pub notice_seconds: u64,
  pub poll_milliseconds: u64,
  pub watch_seconds: u64,
  pub failure_lines: usize,
  pub said_tail_bytes: usize,
  pub panic_lines: usize,
  pub log_keep_days: u64,
  pub narrow_divisor: usize,
  pub narrow_seats: usize,
  pub seats: usize,
  pub seat_free_gigabytes: u64,
  pub silence_seconds: u64,
  pub silence_grace_seconds: u64,
  pub silence_look_seconds: u64,
  pub stop_look_milliseconds: u64,
  pub working_share_percent: u64,
  pub process_start_slack_seconds: u64,
  pub hung_named_processes: usize,
  pub hung_process_chars: usize,
  pub placed_lock_seconds: u64,
  pub alive_seconds: u64,
  pub alive_misses: u64,
  pub placed_standing_seconds: u64,
  pub close_benches: usize,
  pub consumer_ask_days: u64,
  pub loaded_percent: u64,
  pub calm_percent: u64,
  pub calm_seats: usize,
  pub hold_minutes: u64,
  pub settings_settle_seconds: u64,
  pub ahead_minutes: u64,
  pub ahead_keep_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnBuildNumbers {
  pub seats: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionNumbers {
  pub pauses_seconds: Vec<u64>,
  pub connect_seconds: u64,
  pub ask_seconds: u64,
  pub share_seconds: u64,
  pub share_wait_seconds: u64,
  pub share_poll_milliseconds: u64,
  pub survey_grace_milliseconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuiltNumbers {
  pub kept_percent: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChoiceNumbers {
  pub days: u64,
  pub least_runs: usize,
  pub pace_rounds: usize,
  /// The names a whole change check and one over several checkouts, placed elsewhere, are kept under.
  pub check_command: String,
  pub set_command: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoverNumbers {
  pub after_seconds: u64,
  pub every_seconds: u64,
  pub rest_seconds: u64,
  pub head_start_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryGateNumbers {
  pub look_seconds: u64,
  pub kept_peaks: usize,
  pub keep_days: u64,
  pub thrashing_percent: u64,
  pub pass_seconds: u64,
  pub held_tell_seconds: u64,
  pub held_gap_seconds: u64,
  pub held_groups: usize,
  pub held_describe_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldWords {
  pub summary: String,
  pub short: String,
  pub thrashing: String,
  pub group: String,
  pub unread: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortRunNumbers {
  pub seats: usize,
  pub seconds: u64,
  pub type_check_seconds: u64,
  pub test_seconds: u64,
  pub test_leave_seconds: u64,
  pub gigabytes: u64,
  pub kept_file_runs: usize,
  pub recent_file_runs: usize,
  pub unknown_file_percent: usize,
  pub built_ask_seconds: u64,
  pub over_seats: usize,
  pub place_seconds: u64,
  pub place_run_seconds: u64,
  pub place_total_seconds: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryLimitNumbers {
  pub settle_seconds: u64,
  pub needed_gigabytes: u64,
  pub poll_seconds: u64,
  pub notice_seconds: u64,
  pub runs: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitingWords {
  pub line: String,
  pub nobody: String,
  pub short: String,
  pub thrashing: String,
  pub held_by: String,
  pub between: String,
  pub overdue: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryWords {
  pub joiner: String,
  pub pid: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettledWords {
  pub inside: String,
  pub own: String,
  pub queued: String,
  pub moved: String,
  pub nobody: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedWords {
  pub heard: String,
  pub chosen_soonest: String,
  pub chosen_soonest_alone: String,
  pub chosen_least: String,
  pub chosen_order: String,
  pub chosen_waits: String,
  pub waits_for_seat: String,
  pub waits_away: String,
  pub runs_nowhere: String,
  pub cut_everywhere: String,
  pub why_full: String,
  pub why_loaded: String,
  pub why_unreached: String,
  pub why_disk_low: String,
  pub why_lacking: String,
  pub why_resting: String,
  pub why_unsendable: String,
  pub not_sent: String,
  pub local: String,
  pub failed: String,
  pub unpushed: String,
  pub uncopied: String,
  pub unread: String,
  pub no_result: String,
  pub running: String,
  pub still_running: String,
  pub unsettled: String,
  pub negative_floor: String,
  pub machine_unreachable: String,
  pub machine_here: String,
  pub machine_twice: String,
  pub here: String,
  pub runners: String,
  pub machine_runners: String,
  pub wait_nowhere: String,
  pub no_concurrent: String,
  pub order_empty: String,
  pub order_twice: String,
  pub order_unknown: String,
  pub order_paused: String,
  pub paused: String,
  pub unreached: String,
  pub lacking: String,
  pub lacking_waits: String,
  pub full: String,
  pub no_answer: String,
  pub seats_taken: String,
  pub loaded: String,
  pub log_brought: String,
  pub log_unbrought: String,
  pub run_log_unbrought: String,
  pub run_log_there: String,
  pub tree_uncopied: String,
  pub sibling_absent: String,
  pub close_waiting: String,
  pub close_outside: String,
  pub close_moved: String,
  pub this_machine: String,
  pub file_unlaid: String,
  pub cut_short: String,
  pub let_go: String,
  pub unfetched: String,
  pub broken: String,
  pub broke: String,
  pub ran_there: String,
  pub stale_removed: String,
  pub stale_unremoved: String,
  pub swept: String,
  pub swept_unswept: String,
  pub cache_missing: String,
  pub cache_missing_event: String,
  pub cache_broken: String,
  pub cache_broken_event: String,
  pub disk_low: String,
  pub disk_unread: String,
  pub disk_unread_whole: String,
  pub floor_unlaid: String,
  pub prune_unstarted: String,
  pub linger_unenabled: String,
  pub trees_gone: String,
  pub trees_unread: String,
  pub no_registry: String,
  pub no_dir: String,
  pub stale: String,
  pub unreleased: String,
  pub testbed_unreached: String,
  pub testbed_unwritten: String,
  pub testbed_unread: String,
  pub testbed_other: String,
  pub testbed_unrun: String,
  pub lock_unheld: String,
  pub brought_live: String,
  pub unbrought: String,
  pub live_uncarried: String,
  pub release_failed: String,
  pub unreached_passed_on: String,
  pub unready_passed_on: String,
  pub broke_passed_on: String,
  pub here_instead: String,
  pub moved_on: String,
  pub unrun_moved_on: String,
  pub unrun_here: String,
  pub skipped_instead: String,
  pub unreachable_event: String,
  pub recovered_event: String,
  pub release_failed_event: String,
  pub kept: String,
  pub ignored_dir: String,
  pub set_one_checkout: String,
  pub set_kept: String,
  pub stays_path: String,
  pub stays_unread: String,
  pub stays_unwritten: String,
  pub stays_build: String,
  pub stays_build_compile_only: String,
  pub compile_only_refused: String,
  pub stays_front: String,
  pub stays_caller: String,
  pub turn_came: String,
  pub go: String,
  pub alive: String,
  pub bench_busy: String,
  pub consumer_toolchain: String,
  pub stayed: String,
  pub stayed_unready: String,
  pub go_unheard: String,
  pub reached_there: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimesWords {
  pub line: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeftoverWords {
  pub head: String,
  pub process: String,
  pub unknown: String,
  pub term: String,
  pub kill: String,
  pub standing: String,
  pub said: String,
  pub unwritten: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScratchWords {
  pub unavailable: String,
  pub no_library: String,
  pub no_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SilenceWords {
  pub hung: String,
  pub standing: String,
  pub piped: String,
  pub working: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunWords {
  pub not_run: String,
  pub server_down: String,
  pub line: String,
  pub ok: String,
  pub failed: String,
  pub counts: String,
  pub exit: String,
  pub by_signal: String,
  pub failures: String,
  pub failures_first: String,
  pub failure: String,
  pub unstarted: String,
  pub missing: String,
  pub not_read: String,
  pub log_gone: String,
  pub no_log: String,
  pub begun: String,
  pub dropped: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaysWords {
  pub absolute_path: String,
  pub local_need: String,
  pub ignored_folder: String,
  pub result_files: String,
  pub test_console: String,
  pub deploy_step: String,
  pub own_steps: String,
  pub caller: String,
  pub no_place: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusWords {
  pub lane: String,
  pub holding: String,
  pub nobody: String,
  pub waiting: String,
  pub held: String,
  pub age: String,
  pub front: String,
  pub next: String,
  pub short: String,
  pub over: String,
  pub why_full: String,
  pub why_behind: String,
  pub why_memory: String,
  pub why_thrashing: String,
  pub stays_here: String,
  pub why_places: String,
  pub resting_left: String,
  pub stays_list: String,
  pub stays_item: String,
  pub placed: String,
  pub placed_waiting: String,
  pub placed_running: String,
  pub machine: String,
  pub machine_current: String,
  pub machine_behind: String,
  pub machine_unreleased: String,
  pub machine_uncompared: String,
  pub machine_unreached: String,
  pub machine_seats: String,
  pub machine_running: String,
  pub machine_run: String,
  pub machine_run_joiner: String,
  pub machine_closed: String,
  pub machine_busy: String,
  pub machine_full: String,
  pub machine_not_in_order: String,
  pub machine_outage: String,
  pub close_line: String,
  pub checking: String,
  pub deploy_line: String,
  pub for_root: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerbWords {
  pub no_language: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryWords {
  pub mark: String,
  pub not_run: String,
  pub took: String,
  pub unread: String,
  pub freed: String,
  pub short: String,
  pub fenced: String,
  pub spent: String,
  pub once: String,
  pub again: String,
  pub whose_own: String,
  pub whose_unknown: String,
  pub killed: String,
  pub times: String,
  pub exit: String,
  pub signal: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lanes {
  pub lanes: LaneWords,
  pub numbers: Numbers,
  pub own_builds: OwnBuildNumbers,
  pub connection: ConnectionNumbers,
  pub memory_limits: MemoryLimitNumbers,
  pub memory_gate: MemoryGateNumbers,
  pub held: HeldWords,
  pub built: BuiltNumbers,
  pub choice: ChoiceNumbers,
  pub mover: MoverNumbers,
  pub short_runs: ShortRunNumbers,
  pub waiting: WaitingWords,
  pub entry: EntryWords,
  pub settled: SettledWords,
  pub placed: PlacedWords,
  pub times: TimesWords,
  pub silence: SilenceWords,
  pub leftover: LeftoverWords,
  pub scratch: ScratchWords,
  pub run: RunWords,
  pub status: StatusWords,
  pub stays: StaysWords,
  pub verb: VerbWords,
  pub memory: MemoryWords,
}

super::part!(pub LANES: Lanes = "lanes.toml");
