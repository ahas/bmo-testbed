//! The record as the binary's verbs keep it (docs/boundary.md, 「The record」): a test run written through
//! the record as its turn comes and ended with its counts, and a verb's outcome printed as one command run.
//! A record that cannot be written is said once and changes nothing.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bmo_testbed_client::{
  CommandRun, LongTest, PartTime, SeenCheckout, TestRun, TestRunKind, TestRunState,
};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::placement::DEPLOY_UNIT_VARIABLE;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::turn::{NOT_RUN_EXIT_CODE, scope_of};
use bmo_testbed_core::verb::local_path;
use bmo_testbed_core::witness::{LongSeen, RunBegun, RunEnded, RunVerdict, RunWitness, StepSeen};
use bmo_testbed_record::{Record, TestRunEnd, TestTime, say_unwritten};
use bmo_testbed_suite::check::StepTime;
use bmo_testbed_suite::run::SuiteRecord;
use bmo_testbed_suite::workspace::git_lines;

/// The witness keeping a verb's test runs in the record under a data root, as runs of one kind.
pub struct Recorded {
  pub data_root: PathBuf,
  pub kind: TestRunKind,
  pub repository_name: Option<String>,
  /// Every checkout a change check over several checkouts saw, written on each of its runs; none for a run of
  /// anything else.
  pub set: Option<Vec<SeenCheckout>>,
}

impl Recorded {
  /// The command runs of the `run` verb.
  pub fn commands(data_root: &Path) -> Self {
    Self {
      data_root: data_root.to_path_buf(),
      kind: TestRunKind::Command,
      repository_name: None,
      set: None,
    }
  }

  fn written<T>(&self, write: impl FnOnce(&mut Record) -> Result<T, String>) -> Option<T> {
    with_record(&self.data_root, write)
  }
}

// What the record answers; none where it cannot be opened or written, said once.
fn with_record<T>(data_root: &Path, ask: impl FnOnce(&mut Record) -> Result<T, String>) -> Option<T> {
  match Record::open(data_root).and_then(|mut record| ask(&mut record)) {
    Ok(answered) => Some(answered),
    Err(why) => {
      say_unwritten(&why);
      None
    }
  }
}

/// The longest each test step of the repository took on a commit that `since` holds, by the step: what a
/// change's own times are held to.
pub fn earlier_times(data_root: &Path, repo: &Repository, since: &str) -> BTreeMap<String, Duration> {
  let times = with_record(data_root, |record| record.test_times(&repo.name())).unwrap_or_default();
  let mut held: HashMap<String, bool> = HashMap::new();
  let mut longest = BTreeMap::new();

  for one in times {
    let ancestor = *held.entry(one.commit.clone()).or_insert_with(|| {
      git_lines(&repo.root, &["merge-base", "--is-ancestor", &one.commit, since]).is_ok()
    });

    if ancestor {
      let took = Duration::try_from_secs_f64(one.seconds).unwrap_or_default();
      let standing: &mut Duration = longest.entry(one.step).or_default();

      *standing = took.max(*standing);
    }
  }

  longest
}

/// The times of a passed check kept on the commit its checkout stood on before it ran; nothing where its
/// tracked files stood changed against it, since the times are then of no commit.
pub fn keep_times(data_root: &Path, repo: &Repository, stood: &Standing, times: &[StepTime]) {
  let (Some(commit), Some(true)) = (&stood.commit, stood.clean) else {
    return;
  };

  if times.is_empty() {
    return;
  }

  let at = now_ms();
  let rows: Vec<TestTime> = times
    .iter()
    .map(|one| TestTime {
      repository: repo.name(),
      commit: commit.clone(),
      step: one.step.clone(),
      seconds: one.took.as_secs_f64(),
      at,
    })
    .collect();

  with_record(data_root, |record| record.write_test_times(&rows));
}

/// What a checkout stands on: its commit, and whether its tracked files stand unchanged against it, each none
/// where git cannot tell.
#[derive(Clone)]
pub struct Standing {
  commit: Option<String>,
  clean: Option<bool>,
}

impl Standing {
  pub fn read(checkout: &Path) -> Self {
    Self {
      commit: git_lines(checkout, &["rev-parse", "HEAD"])
        .ok()
        .and_then(|lines| lines.into_iter().next()),
      clean: git_lines(checkout, &["status", "--porcelain", "--untracked-files=no"])
        .ok()
        .map(|changed| changed.is_empty()),
    }
  }
}

impl Recorded {
  /// A run that has already ended on another machine with the code given, written with what its checkout
  /// stood on as it was placed; it keeps no log and counts nothing.
  pub fn ended_elsewhere(&self, run: &RunBegun<'_>, stood: Standing, code: u8) {
    if let Some(id) = self.begin(run, stood) {
      self.closed_elsewhere(id, code);
    }
  }

  /// A run begun for one going elsewhere, with what its checkout stood on as it was placed; it keeps no log.
  pub fn began_elsewhere(&self, run: &RunBegun<'_>, stood: Standing) -> Option<i64> {
    self.begin(run, stood)
  }

  /// A run that ran elsewhere ended with the code its set came to; it counts nothing.
  pub fn closed_elsewhere(&self, id: i64, code: u8) {
    let verdict = match code {
      0 => RunVerdict::Passed,
      NOT_RUN_EXIT_CODE => RunVerdict::NotRun,
      _ => RunVerdict::Failed,
    };

    self.ended(
      id,
      &RunEnded {
        verdict,
        passed: 0,
        failed: 0,
        skipped: 0,
        ended_at: now_ms(),
      },
    );
  }

  fn begin(&self, run: &RunBegun<'_>, stood: Standing) -> Option<i64> {
    let begun = TestRun {
      id: 0,
      kind: self.kind,
      checkout: run.checkout.to_string_lossy().into_owned(),
      repository_name: self.repository_name.clone(),
      commit: stood.commit,
      whole: Some(run.whole),
      clean: stood.clean,
      set: self.set.clone(),
      command: run.command.to_owned(),
      scope: scope_of(run.env),
      unit_name: run.env.get(DEPLOY_UNIT_VARIABLE).filter(|unit| !unit.is_empty()).cloned(),
      pid: i64::from(std::process::id()),
      state: TestRunState::Running,
      passed_count: 0,
      failed_count: 0,
      skipped_count: 0,
      log_path: run.log.to_string_lossy().into_owned(),
      started_at: run.started_at,
      ended_at: None,
      steps: Vec::new(),
      long_tests: Vec::new(),
    };

    self.written(|record| record.begin_test_run(&begun)).map(|run| run.id)
  }
}

impl RunWitness for Recorded {
  fn began(&self, run: &RunBegun<'_>) -> Option<i64> {
    // Read as the run's turn comes.
    self.begin(run, Standing::read(run.checkout))
  }

  fn ended(&self, id: i64, run: &RunEnded) {
    let end = TestRunEnd {
      state: match run.verdict {
        RunVerdict::Passed => TestRunState::Passed,
        RunVerdict::Failed => TestRunState::Failed,
        RunVerdict::NotRun => TestRunState::NotRun,
      },
      passed_count: run.passed as i64,
      failed_count: run.failed as i64,
      skipped_count: run.skipped as i64,
      ended_at: run.ended_at,
    };

    self.written(|record| record.end_test_run(id, &end));
  }

  fn progressed(&self, id: i64, steps: &[StepSeen], long_tests: &[LongSeen]) {
    self.written(|record| record.progress_test_run(id, steps, long_tests));
  }
}

/// Where a suite run of the repository keeps its own log and its test run: under the data root, its words
/// as given, and the repository's name.
pub fn suite_record(data_root: &Path, repo: &Repository, command: String) -> SuiteRecord {
  SuiteRecord {
    log_dir: data_root.join("testbed"),
    command,
    witness: Arc::new(suite_witness(data_root, repo)),
  }
}

/// What writes a suite run of the repository in this machine's record.
pub fn suite_witness(data_root: &Path, repo: &Repository) -> Recorded {
  Recorded {
    data_root: data_root.to_path_buf(),
    kind: TestRunKind::Suite,
    repository_name: Some(repo.name()),
    set: None,
  }
}

/// A run's timed steps as the parts its answer carries.
pub fn part_times(times: &[StepTime]) -> Vec<PartTime> {
  times
    .iter()
    .map(|one| PartTime {
      name: one.step.clone(),
      millis: i64::try_from(one.took.as_millis()).unwrap_or(i64::MAX),
      long_tests: part_tests(&one.long_tests),
    })
    .collect()
}

/// The long tests of a part of a run, all ended, as its answer carries them.
pub fn part_tests(tests: &[LongSeen]) -> Vec<LongTest> {
  tests
    .iter()
    .map(|one| LongTest {
      name: one.name.clone(),
      seconds: one.seconds,
      running_since: one.since,
    })
    .collect()
}

/// A verb's outcome as the one command run its `--json` prints: its code, its log, its wait and its time.
pub fn command_run(
  code: u8,
  log: Option<&Path>,
  waited_seconds: f64,
  seconds: f64,
  test_run: Option<i64>,
  parts: Vec<PartTime>,
) -> String {
  let run = CommandRun {
    exit_code: i64::from(code),
    log_path: log.map(|log| local_path(log).to_string_lossy().into_owned()).unwrap_or_default(),
    waited_ms: (waited_seconds * 1000.0).round() as i64,
    spent_ms: (seconds * 1000.0).round() as i64,
    test_run_id: test_run,
    parts,
  };

  serde_json::to_string(&run).unwrap_or_default()
}
