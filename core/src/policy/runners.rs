//! What a run on GitHub Actions' runners says and keeps to (`policy/runners.toml`), and the two workflows
//! that run there, carried in the binary.

use crate::declaration::Tool;
use serde::Deserialize;

/// The workflow running a plan's jobs, committed as `.github/workflows/bench.yml` onto the bench branch.
pub const BENCH_WORKFLOW: &str =
  include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../policy/runners/bench.yml"));

/// Where a bench commit holds that workflow.
pub const BENCH_WORKFLOW_PATH: &str = ".github/workflows/bench.yml";

/// Where a bench commit holds the plan the workflow reads.
pub const PLAN_PATH: &str = "plan.json";

/// The workflow building the testbed's binary for the runners and publishing it as a prerelease.
pub const BINARY_WORKFLOW: &str =
  include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../policy/runners/binary.yml"));

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerNumbers {
  pub bench: String,
  pub free_disk_gigabytes: u64,
  pub cached_units_gigabytes: u64,
  pub disk_look_seconds: u64,
  pub crates_seconds: u64,
  pub crates_kill_seconds: u64,
  pub withheld_prefixes: Vec<String>,
  pub withheld: Vec<String>,
  pub set: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendNumbers {
  /// The most runner jobs standing at once, where the settings name no other.
  pub concurrent: u64,
  /// A run waiting this long for a seat is sent to the runners as well.
  pub after_seconds: u64,
  /// The past run time one share is given.
  pub share_seconds: u64,
  pub most_shares: u64,
  pub cache_gigabytes: u64,
  /// The package whose locked versions say which browsers a run's tests open.
  pub browser_package: String,
  /// A claimed run is given up no sooner than this.
  pub least_limit_seconds: u64,
  /// A run whose jobs have not all started by now is given up.
  pub start_seconds: u64,
  /// How long a run sent ahead of the other places of its order is theirs to wait for.
  pub lead_seconds: u64,
  /// The longer wait for such a run whose jobs are only late in preparing.
  pub preparing_seconds: u64,
  /// How long the runners rest after GitHub refused or a push failed.
  pub rest_seconds: u64,
  /// How long the runners rest after the first late start with none started beside it.
  pub slow_rest_seconds: u64,
  /// How long a repository rests after a runner lacked a program it needs.
  pub unfit_rest_seconds: u64,
  /// How long a build of the runners' binary is waited for, and left to run before another is started.
  pub binary_seconds: u64,
  pub release_look_seconds: u64,
  pub record_seconds: u64,
  pub tool_seconds: u64,
  pub tool_tries: u32,
  pub holds_seconds: u64,
  /// How often a run cancelled before GitHub lists it is looked for.
  pub cancel_looks: u64,
  pub why_characters: usize,
  pub answer_millis: u64,
  pub log_retries: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerWords {
  pub unread_plan: String,
  pub unread_index: String,
  pub no_job: String,
  pub no_home: String,
  pub outside: String,
  pub no_program: String,
  pub no_browser: String,
  pub no_library: String,
  pub no_service: String,
  pub refused_answering: String,
  pub refused_unplaced: String,
  pub no_disk: String,
  pub unplaced: String,
  pub unstarted: String,
  pub crates_unfetched: String,
  pub crates_overdue: String,
  pub crates_fetched: String,
  pub not_run: String,
  pub unwritten: String,
  pub git_failed: String,
  pub refused_push: String,
  pub unrelated: String,
  pub no_index: String,
  pub unremoved: String,
  pub no_names: String,
  pub bad_name: String,
  pub the_plan: String,
  pub no_plan: String,
  pub shape: String,
  pub shape_unlined: String,
  pub name: String,
  pub name_unlined: String,
  pub unreadable: String,
  pub unread_path: String,
  pub a_path: String,
  pub a_file: String,
  pub no_token: String,
  pub empty_token: String,
  pub not_public: String,
  pub elsewhere: String,
  pub refused: String,
  pub unreached: String,
  pub unwhole: String,
  pub too_large: String,
  pub partial: String,
  pub sent: String,
  pub held: String,
  pub off: String,
  pub lost: String,
  pub failed_there: String,
  pub step_there: String,
  pub linked_within: String,
  pub unbuilt: String,
  pub unbuilt_why: String,
  pub binary_late: String,
  pub ahead_lost: String,
  pub binary_failed: String,
  pub rested: String,
  pub lacking: String,
  pub lacks_needed: String,
  pub unread_holds: String,
  pub not_a_runner: String,
  pub unlisted_locks: String,
  pub unfetched: String,
  pub tool_kept: String,
  pub tool_fetching: String,
  pub tool_fetched: String,
  pub tool_again: String,
  pub tool_overdue: String,
  pub other_hash: String,
  pub not_unpacked: String,
  pub not_inside: String,
  pub unlinked: String,
  pub no_targets: String,
  pub slow_start: String,
  pub overdue: String,
  pub unpushed_since: String,
  pub status_line: String,
  pub status_resting: String,
  pub far_apart: String,
  pub no_rust: String,
  pub unreleased: String,
  pub ended_early: String,
  pub incomplete: String,
  pub local_path: String,
  pub shared_name: String,
  pub shared_moved: String,
  pub one_stream: String,
  pub short_run: String,
  pub own_words: String,
  pub lacks_here: String,
  pub lead_over: String,
  pub unsent_over: String,
  pub preparing_waited: String,
  pub preparing_late: String,
  pub preparing_over: String,
  pub failed_early: String,
  pub unnamed_step: String,
  pub kept: String,
  pub early_job: String,
  pub early_step: String,
  pub early_said: String,
  pub jobs_unread: String,
  pub log_unread: String,
}

/// The files whose lines of public digests look like secrets: in them the one shape is not read.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CleanNumbers {
  pub digest_files: Vec<String>,
  pub digest_shape: String,
  /// The shapes that run over several lines.
  pub spanning_shapes: Vec<String>,
  /// The lines of a names file at which its names end.
  pub name_sections: Vec<String>,
  /// The shape whose values in a changed file are read for being code, and what that reading holds to.
  pub code_shape: String,
  pub code_literal_characters: usize,
  pub code_number_characters: usize,
  pub code_name_digits: usize,
  pub code_part_letters: f64,
  pub code_left_words: usize,
}

/// How GitHub is asked.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GithubNumbers {
  pub api: String,
  /// The name a request says it comes from, which GitHub asks of every one.
  pub agent: String,
  pub request_seconds: u64,
  /// The most one git command of the sender's is waited for.
  pub git_seconds: u64,
  /// The pause between two looks at a run.
  pub look_seconds: u64,
  /// The most bytes of one answer, or of one file of an artifact, read.
  pub most_artifact_bytes: u64,
}

/// Who the commit made of a checkout says wrote it, and what it says.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotWords {
  pub name: String,
  pub email: String,
  pub message: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runners {
  pub runner: RunnerNumbers,
  pub tool: Vec<Tool>,
  pub send: SendNumbers,
  pub snapshot: SnapshotWords,
  pub clean: CleanNumbers,
  pub github: GithubNumbers,
  pub words: RunnerWords,
}

super::part!(pub RUNNERS: Runners = "runners.toml");
