//! Whether a turn's command is a short one, and the memory it is expected to take (docs/testbed.md, 「The
//! lanes」): by its own kept runs, for a command never run by the kept runs of the test files it names, and for a
//! Cargo test run also by the kept test times of its own words.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crate::command_record::CommandKey;
use crate::file_runs::{FileRecords, KnownFile};
use crate::languages::{AtOnce, LANGUAGES, named_tests_of};
use crate::memory_gate::PeakRecord;
use crate::policy::lanes::LANES;
use crate::test_runs::TestRunRecord;
use crate::turn::{Env, Lane, Seats, lane_width, machine_threads, short_command, short_seconds};
use crate::turn_runs::TurnRuns;

/// The question whether the test build of some Cargo arguments stands built in a folder, so nothing is left to
/// compile. It is asked once for a run, its clones sharing the answer.
#[derive(Clone, Debug)]
pub struct BuiltAsk {
  ask: fn(&Path, &[String]) -> bool,
  answer: Arc<OnceLock<bool>>,
}

impl BuiltAsk {
  pub fn new(ask: fn(&Path, &[String]) -> bool) -> Self {
    Self {
      ask,
      answer: Arc::default(),
    }
  }

  fn stands(&self, dir: &Path, args: &[String]) -> bool {
    *self.answer.get_or_init(|| (self.ask)(dir, args))
  }
}

/// The words a turn runs and the folder they run in.
#[derive(Clone, Debug)]
pub struct Invocation {
  pub words: Vec<String>,
  pub dir: PathBuf,
  /// The words build a checkout's own testbed binary, which stands in a line of its own.
  pub own_build: bool,
  /// None where the caller cannot ask.
  pub stands_built: Option<BuiltAsk>,
}

/// What a command is expected to be before it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Expectation {
  pub short: bool,
  pub expected_bytes: Option<u64>,
  /// How long it keeps a short command's seat before it leaves it.
  pub leave_seconds: u64,
}

/// Whether the turn runs chosen tests: test files by name, or a test run with a filter.
pub(crate) fn narrows_tests(invocation: &Invocation) -> bool {
  LANGUAGES.iter().any(|one| one.narrows_tests(&invocation.words, &invocation.dir))
}

/// Whether the turn runs whole test files it names.
pub(crate) fn runs_test_files(invocation: &Invocation) -> bool {
  named_tests_of(&LANGUAGES, &invocation.words, &invocation.dir).is_some()
}

/// The middle one of the times sorted, the lower of the two middle ones where their number is even; none of no
/// time.
pub(crate) fn usual_seconds(times: impl Iterator<Item = f64>) -> Option<f64> {
  let mut sorted: Vec<f64> = times.collect();

  sorted.sort_unstable_by(f64::total_cmp);
  sorted.get(sorted.len().saturating_sub(1) / 2).copied()
}

/// A command with kept runs of its own is judged by them; one with none is short where every test file it
/// names is known and together they stay within a short command's bounds. A Cargo test run is judged by the
/// kept test times of its own words too.
pub(crate) fn expectation(
  env: &Env,
  lane: Lane,
  key: &CommandKey,
  command: &str,
  invocation: Option<&Invocation>,
) -> Expectation {
  let runs = TurnRuns::keyed(key);
  let peaks = PeakRecord::keyed(key);

  if runs.runs().is_empty()
    && let Some(files) = invocation.and_then(|invocation| of_files(env, lane, invocation))
  {
    return files;
  }

  let by_name = Expectation {
    short: short_command(command, invocation, &runs, &peaks),
    expected_bytes: peaks.expected_bytes(),
    leave_seconds: if invocation.is_some_and(runs_test_files) {
      LANES.short_runs.test_leave_seconds
    } else {
      short_seconds(command)
    },
  };

  invocation.map_or(by_name, |invocation| of_cargo_test(env, invocation, by_name))
}

// The arguments of a `cargo test`; none for any other command.
fn cargo_test_args(invocation: &Invocation) -> Option<&[String]> {
  let (program, args) = invocation.words.split_first()?;
  let tests = LANGUAGES.iter().any(|one| one.is_test_run(program, args));

  (program == "cargo" && tests).then_some(args)
}

fn within_short(seconds: f64, bytes: Option<u64>) -> bool {
  seconds <= LANES.short_runs.test_seconds as f64
    && bytes.is_none_or(|bytes| bytes <= LANES.short_runs.gigabytes << 30)
}

// A `cargo test`'s time turns on what is left to compile more than on its name, which every run of it shares.
// One whose own words were seen to run long is not short by the name; one not short by the name is short where
// its own words were seen to run short, or, never seen, it names tests or runs none, and nothing is left to
// compile.
fn of_cargo_test(env: &Env, invocation: &Invocation, by_name: Expectation) -> Expectation {
  let Some(args) = cargo_test_args(invocation) else { return by_name };
  let known = TestRunRecord::of(env, &invocation.dir, args).and_then(|record| record.known());
  let fits = known.map(|known| within_short(known.seconds, known.bytes));

  if by_name.short && fits != Some(false) {
    return by_name;
  }

  let may_be_short = fits.unwrap_or_else(|| {
    narrows_tests(invocation) || args.iter().take_while(|word| *word != "--").any(|word| word == "--no-run")
  });

  if may_be_short
    && invocation
      .stands_built
      .as_ref()
      .is_some_and(|built| built.stands(&invocation.dir, args))
  {
    Expectation {
      short: true,
      expected_bytes: known.and_then(|known| known.bytes),
      leave_seconds: LANES.short_runs.test_leave_seconds,
    }
  } else {
    Expectation {
      short: false,
      ..by_name
    }
  }
}

// What the named test files add up to, where that is a short command; none otherwise.
fn of_files(env: &Env, lane: Lane, invocation: &Invocation) -> Option<Expectation> {
  let named = named_tests_of(&LANGUAGES, &invocation.words, &invocation.dir)?;
  let records = FileRecords::of(env, &invocation.dir)?;
  let known: Vec<KnownFile> = named
    .files
    .iter()
    .map(|file| records.known(file).or_else(|| records.alike(file)))
    .collect::<Option<_>>()?;
  // A number left unnamed is taken low for the time and high for the memory.
  let (for_time, for_memory) = match named.at_once {
    AtOnce::One => (1, 1),
    AtOnce::Named(count) => (count.max(1), count.max(1)),
    AtOnce::Unnamed => {
      let seat = Seats {
        held: 1,
        of: lane.seats(env),
      };

      (seat.width(lane_width(lane, env, machine_threads())), machine_threads())
    }
  };
  let total: f64 = known.iter().map(|file| file.seconds).sum();
  let longest = known.iter().map(|file| file.seconds).fold(0.0, f64::max);
  let at_once = for_time.min(known.len());
  let seconds = if at_once <= 1 {
    total
  } else {
    longest.max(total / f64::from(u32::try_from(at_once).unwrap_or(u32::MAX)))
  };
  // The files whose memory is known are held to the bound even where another's is not.
  let mut bytes: Vec<u64> = known.iter().filter_map(|file| file.bytes).collect();

  bytes.sort_unstable_by(|one, other| other.cmp(one));

  let largest: u64 = bytes.iter().take(for_memory).sum();

  within_short(seconds, Some(largest)).then(|| Expectation {
    short: true,
    expected_bytes: (bytes.len() == known.len()).then_some(largest),
    leave_seconds: LANES.short_runs.test_leave_seconds,
  })
}
