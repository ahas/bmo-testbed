//! What a run of the suite says (docs/suite.md), each line with the `{name}` marks its file names, and the
//! numbers it and the change check hold to.

use serde::Deserialize;

/// The numbers a run and the change check hold to.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
  pub build_job_tenths_gb: u64,
  pub fence_swap_gb: u64,
  pub fence_tasks: u64,
  pub fence_move_poll_ms: u64,
  pub fence_move_tries: u32,
  pub server_start_poll_ms: u64,
  pub server_journal_lines: u64,
  pub check_shown_lines: usize,
  pub handed_ground_bytes: usize,
  pub check_standing_seconds: u64,
  pub stand_waiting_seconds: u64,
}

/// How long a library may take to compile in a release build, and the line naming one that took longer:
/// `{library}`, `{minutes}` and `{limit}`, both in minutes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlowLibraryWords {
  pub seconds: u64,
  pub line: String,
}

/// What tells a failed build on state an earlier one left from one on the code, and the lines saying what
/// was thrown away, each opening with `mark`: `{crates}`, `{profile}`, `{why}`, `{path}` and `{symbol}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeftStateWords {
  pub mark: String,
  pub changed: String,
  pub once: String,
  pub again: String,
  pub kept: String,
  pub codes: Vec<String>,
  pub internal: String,
  pub panicked: String,
  pub compiler_stopped: String,
  pub symbol_errors: Vec<String>,
  pub symbol_holds: Vec<String>,
  pub symbol_opens: Vec<String>,
  pub symbol: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunWords {
  pub whole: String,
  pub selected: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReasonWords {
  pub owner: String,
  pub root: String,
  pub reads: String,
  pub unclaimed: String,
  pub runs: String,
  pub runs_loading: String,
  pub dependent: String,
  pub always: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reach {
  pub documents: Vec<String>,
  pub unsearched: Vec<String>,
  pub root_crate: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionWords {
  pub heading: String,
  pub unmarked: String,
  pub marked: String,
  pub more: String,
  pub project_unmarked: String,
  pub project_marked: String,
  pub project_reads: String,
  pub tool_unmarked: String,
  pub tool_marked: String,
  pub tool_runs: String,
  pub crate_unmarked: String,
  pub crate_marked: String,
  pub changed: String,
  pub unknown: String,
  pub not_a_range: String,
  pub commit_not_in_history: String,
  pub no_crates: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateWords {
  pub superseded_kept_seconds: u64,
  pub bad_name: String,
  pub no_migrate: String,
  pub migrate_failed: String,
  pub failed: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgainWords {
  pub once_more: String,
  pub whole: String,
  pub tests: String,
  pub binary: String,
  pub files: String,
  pub joiner: String,
  pub flaky_summary: String,
  pub unrecorded: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineWords {
  pub mark: String,
  pub turn: String,
  pub cargo_jobs: String,
  pub fence_none: String,
  pub fence_held: String,
  pub fence_refused: String,
  pub fence_not_moved: String,
  pub fence_killed: String,
  pub process: String,
  pub processes: String,
  pub gone: String,
  pub no_runtime: String,
  pub no_socket: String,
  pub server_down: String,
  pub server_remaking: String,
  pub server_silent: String,
  pub stand_waiting: String,
  pub server_restarting: String,
  pub server_settings_held: String,
  pub on_postgres: String,
  pub template_stands: String,
  pub template_failed: String,
  pub building_tests: String,
  pub building: String,
  pub tests: String,
  pub libraries: String,
  pub binaries: String,
  pub build_part: String,
  pub plan: String,
  pub no_browser: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileWords {
  pub ok: String,
  pub failed: String,
  pub redo: String,
  pub heading: String,
  pub signalled: String,
  pub silent: String,
  pub test_overran: String,
  pub no_check: String,
  pub no_runner: String,
  pub unread_narrowing: String,
  pub tests_step: String,
  pub browser_step: String,
  pub no_tool_check: String,
  pub unread_manifest: String,
  pub unbuilt_crate: String,
}

/// What the crate-tests verb says (docs/boundary.md, 「crate-tests」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateTestsWords {
  pub running: String,
  pub none: String,
  pub unread: String,
  pub unwritten: String,
  pub unstarted: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShareWords {
  pub unread: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndingWords {
  pub summary: String,
  pub failed_files: String,
  pub verdict: String,
  pub ok: String,
  pub failed: String,
  pub not_run: String,
  pub all_passed: String,
  pub passed: String,
  pub failed_count: String,
  pub skipped_count: String,
  pub joiner: String,
  pub unbuilt: String,
  pub server_down: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckWords {
  pub heading: String,
  pub since: String,
  pub over_pass: String,
  pub left_browser: String,
  pub flaky: String,
  pub given: String,
  #[serde(rename = "where")]
  pub where_it_runs: String,
  pub step: String,
  pub ok: String,
  pub failed: String,
  pub left_out: String,
  pub not_run: String,
  pub set_unrun: String,
  pub logged: String,
  pub stopped: String,
  pub log: String,
  pub totals: String,
  pub more: String,
  pub earlier: String,
  pub skipped: String,
  pub kept: String,
  pub kept_mark: String,
  pub no_turn: String,
  pub standing: String,
  pub standing_again: String,
  pub first_failed: String,
  pub set_line: String,
  pub set_ended: String,
  pub set_open: String,
  pub set_logged: String,
  pub set_failed: String,
  pub set_steps_joiner: String,
  pub set_log: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupWords {
  pub install: String,
  pub made: String,
  pub ready: String,
  pub none: String,
  pub failed: String,
  pub dirtied: String,
  pub unread: String,
  pub joiner: String,
  pub mark: String,
  pub lock: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoWords {
  pub own_build_turn: String,
  pub not_removed: String,
  pub not_shared: String,
  pub unasked: String,
  pub no_code: String,
  pub locked: String,
  pub removed: String,
  pub unstarted: String,
  pub path_aligned: String,
  pub path_moved: String,
  pub path_absent: String,
  pub installing: String,
  pub not_installed: String,
  pub path_declined: String,
  pub path_unlocated: String,
  pub path_unread: String,
  pub path_unstarted: String,
  pub path_unresolved: String,
  pub path_offline: String,
  pub path_online: String,
  pub path_retried: String,
  pub path_beyond: String,
}

/// What no test unit inherits: the deployment's own variables, which name the live data rather than the
/// test's (docs/suite.md, 「What a test unit is handed」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Environment {
  pub stripped: Vec<String>,
}

/// One setting the suite's own test server is started with (docs/suite.md, 「The test database」): handed
/// only to a server of the major version `since` names or later, where it names one.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSetting {
  pub name: String,
  pub value: String,
  pub since: Option<u32>,
}

impl ServerSetting {
  /// Whether a server of this major version has the setting.
  pub fn held_by(&self, major: u32) -> bool {
    self.since.is_none_or(|since| major >= since)
  }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
  pub settings: Vec<ServerSetting>,
}

impl Server {
  /// The settings a server of this major version is started with.
  pub fn settings_for(&self, major: u32) -> Vec<&ServerSetting> {
    self.settings.iter().filter(|setting| setting.held_by(major)).collect()
  }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suite {
  pub numbers: Numbers,
  pub environment: Environment,
  pub server: Server,
  pub run: RunWords,
  pub reasons: ReasonWords,
  pub reach: Reach,
  pub selection: SelectionWords,
  pub template: TemplateWords,
  pub again: AgainWords,
  pub lines: LineWords,
  pub file: FileWords,
  pub crate_tests: CrateTestsWords,
  pub share: ShareWords,
  pub ending: EndingWords,
  pub check: CheckWords,
  pub setup: SetupWords,
  pub cargo: CargoWords,
  pub slow_library: SlowLibraryWords,
  pub left_state: LeftStateWords,
}

super::part!(pub SUITE: Suite = "suite.toml");
