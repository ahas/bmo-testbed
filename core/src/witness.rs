//! What a test run tells whoever keeps the record of it (docs/boundary.md, 「The record」): that it has
//! begun, once its turn came, and how it ended. `core` keeps no record itself; its consumer hands a run the
//! witness it keeps one through, and the default keeps none.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::policy::lanes::LANES;
use crate::policy::measures::MEASURES;
use crate::queue::now_ms;
use crate::turn::Env;

/// A test run as it begins: its words, where it runs, its log, when and in what environment.
pub struct RunBegun<'a> {
  /// The words run, as one line.
  pub command: &'a str,
  pub checkout: &'a Path,
  pub log: &'a Path,
  /// Epoch milliseconds.
  pub started_at: i64,
  /// The environment the run was started in, which names the caller's scope and the unit it runs in.
  pub env: &'a Env,
  /// Whether it runs the whole suite: every unit, with no range, no word naming a path and no word for the
  /// runner.
  pub whole: bool,
}

/// What a test run came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunVerdict {
  Passed,
  Failed,
  /// It had its turn, and ended not run all the same.
  NotRun,
}

/// How a test run ended: its verdict and its counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunEnded {
  pub verdict: RunVerdict,
  pub passed: u64,
  pub failed: u64,
  pub skipped: u64,
  /// Epoch milliseconds.
  pub ended_at: i64,
}

/// Whoever keeps the record of test runs. Nothing it answers changes the run.
pub trait RunWitness {
  /// The run has its turn and begins; the id it is kept under, where it was kept.
  fn began(&self, run: &RunBegun<'_>) -> Option<i64>;

  /// The run kept under the id has ended.
  fn ended(&self, id: i64, run: &RunEnded);

  /// What the run has seen so far of its steps and long tests, each list whole.
  fn progressed(&self, _id: i64, _steps: &[StepSeen], _long_tests: &[LongSeen]) {}
}

/// The witness that keeps no record.
pub struct Unwitnessed;

impl RunWitness for Unwitnessed {
  fn began(&self, _: &RunBegun<'_>) -> Option<i64> {
    None
  }

  fn ended(&self, _: i64, _: &RunEnded) {}
}

/// One step of a run as it goes: open until it has an end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepSeen {
  pub name: String,
  pub exit_code: Option<i64>,
  pub waited_ms: Option<i64>,
  pub spent_ms: Option<i64>,
  /// Epoch milliseconds.
  pub started_at: i64,
  pub ended_at: Option<i64>,
}

/// One test that ran long.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LongSeen {
  pub name: String,
  /// What it took, or for one still running the least it had run when it was last heard.
  pub seconds: i64,
  /// When a test still running began, epoch milliseconds; none once it ended.
  pub since: Option<i64>,
}

impl LongSeen {
  /// Its seconds as they stand at `now`.
  pub fn seconds_at(&self, now: i64) -> i64 {
    self.since.map_or(self.seconds, |since| self.seconds.max((now - since) / 1000))
  }
}

/// Set where whoever started the run takes its steps and long tests off its standard error. A testbed that
/// does not know it ignores it.
pub const TELL_VARIABLE: &str = "BMO_TESTBED_TELL_RUNS";

type Told = Box<dyn Fn(&[StepSeen], &[LongSeen]) + Send + Sync>;

/// What one run has seen of its steps and long tests, each change handed on with both lists whole, under one
/// lock so that an older list never follows a newer one.
pub struct Progress {
  seen: Mutex<(Vec<StepSeen>, Vec<LongSeen>)>,
  told: Told,
}

impl Progress {
  pub fn new(told: impl Fn(&[StepSeen], &[LongSeen]) + Send + Sync + 'static) -> Arc<Self> {
    Arc::new(Self {
      seen: Mutex::default(),
      told: Box::new(told),
    })
  }

  fn changed(&self, change: impl FnOnce(&mut Vec<StepSeen>, &mut Vec<LongSeen>)) {
    let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
    let before = seen.clone();
    let (steps, long_tests) = &mut *seen;

    change(steps, long_tests);

    if *seen != before {
      (self.told)(&seen.0, &seen.1);
    }
  }

  pub fn opened(&self, name: &str) {
    self.changed(|steps, _| {
      steps.push(StepSeen {
        name: name.to_owned(),
        exit_code: None,
        waited_ms: None,
        spent_ms: None,
        started_at: now_ms(),
        ended_at: None,
      });
    });
  }

  /// The open step of the name has ended with its code, its wait for a turn and its run.
  pub fn closed(&self, name: &str, code: i32, waited_seconds: f64, ran_seconds: f64) {
    let millis = |seconds: f64| (seconds.max(0.0) * 1000.0).round() as i64;

    self.changed(|steps, _| {
      if let Some(step) = steps.iter_mut().find(|step| step.name == name && step.ended_at.is_none()) {
        step.exit_code = Some(i64::from(code));
        step.waited_ms = Some(millis(waited_seconds));
        step.spent_ms = Some(millis(ran_seconds));
        step.ended_at = Some(now_ms());
      }
    });
  }

  /// The long tests heard so far, the longest first, each ended at the seconds it stands at now.
  pub fn long_tests(&self) -> Vec<LongSeen> {
    let now = now_ms();
    let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
    let mut long_tests: Vec<LongSeen> = seen
      .1
      .iter()
      .map(|one| LongSeen {
        name: one.name.clone(),
        seconds: one.seconds_at(now),
        since: None,
      })
      .collect();

    long_tests.sort_by_key(|one| std::cmp::Reverse(one.seconds));
    long_tests
  }

  /// The progress of one part of a run, each long test it hears handed on to the run's, where one is kept.
  pub fn of_part(run: Option<&Arc<Progress>>) -> Arc<Self> {
    let run = run.cloned();

    Self::new(move |_, long_tests| {
      if let Some(run) = &run {
        long_tests.iter().for_each(|test| run.long(test.clone()));
      }
    })
  }

  /// A long test heard of: its own entry renewed, the longest the policy keeps left standing.
  pub fn long(&self, heard: LongSeen) {
    self.changed(|_, long_tests| {
      match long_tests.iter_mut().find(|one| one.name == heard.name) {
        // An ended test keeps its time: a step run elsewhere says it before its output comes, whole and late.
        // A test of one name in two binaries keeps the longer of its ends.
        Some(one) if one.since.is_none() => {
          if heard.since.is_none() {
            one.seconds = one.seconds.max(heard.seconds);
          }
        }
        Some(one) => *one = heard,
        None => long_tests.push(heard),
      }

      let now = now_ms();

      long_tests.sort_by_key(|one| std::cmp::Reverse(one.seconds_at(now)));
      long_tests.truncate(MEASURES.numbers.long_tests_kept);
    });
  }
}

impl std::fmt::Debug for Progress {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str("Progress")
  }
}

impl PartialEq for Progress {
  fn eq(&self, other: &Self) -> bool {
    std::ptr::eq(self, other)
  }
}

impl Eq for Progress {}

/// What one process tells the one reading its output of a run it cannot write down there, as one line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marked {
  /// The repository of a set's checkout; none for the tests of one step.
  pub repository: Option<String>,
  /// When the line was made, by the clock of the machine that made it.
  pub at: i64,
  pub steps: Vec<StepSeen>,
  pub long_tests: Vec<LongSeen>,
}

/// The line that says it.
pub fn marker_line(repository: Option<&str>, steps: &[StepSeen], long_tests: &[LongSeen]) -> String {
  let marked = Marked {
    repository: repository.map(str::to_owned),
    at: now_ms(),
    steps: steps.to_vec(),
    long_tests: long_tests.to_vec(),
  };

  format!("{}{}", LANES.placed.heard, serde_json::to_string(&marked).unwrap_or_default())
}

/// What a line says, its moments moved onto this machine's clock; none for any other line.
pub fn marker_of(line: &str) -> Option<Marked> {
  let said = line.trim_end_matches(['\n', '\r']).strip_prefix(&LANES.placed.heard)?;
  let mut marked: Marked = serde_json::from_str(said).ok()?;
  let shift = now_ms() - marked.at;

  for step in &mut marked.steps {
    step.started_at += shift;
    step.ended_at = step.ended_at.map(|at| at + shift);
  }

  for test in &mut marked.long_tests {
    test.since = test.since.map(|at| at + shift);
  }

  Some(marked)
}
