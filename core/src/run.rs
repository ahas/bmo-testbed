//! One command run in the machine's turn and read into the testbed's one result (docs/testbed.md, 「The
//! result」): whichever language runs it, the same line — passed or not, the counts, the time it ran and the
//! time it waited, the log — and what failed under it.

use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime};

use crate::call_runs::{self, prune_calls};
use crate::declaration::Test;
use crate::file_runs::TimeReport;
use crate::languages::{
  Language, PLAIN, Tally, failures_of_log, limit_variables, tally_of_log, test_run_of,
};
use crate::logs::{prune_logs, run_stamp};
use crate::missing::{machine_name, missing_line, push_line, unstarted_line};
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::policy::suite::SUITE;
use crate::queue::now_ms;
use crate::scratch;
use crate::silence::{Output, Silence, Watch};
use crate::stop::Stop;
use crate::turn::{
  Env, NOT_RUN_EXIT_CODE, Race, TurnAsk, lane_width, machine_threads, record_turn_times, take_turn_moving,
};
use crate::witness::{RunBegun, RunEnded, RunVerdict, RunWitness};

/// How one run ended.
#[derive(Clone, Debug, PartialEq)]
pub struct TestbedResult {
  pub language: &'static str,
  /// Not had: the turn did not come, or a test run's server did not stand; nothing ran.
  pub ran: bool,
  /// Why the test server did not stand, where that kept a test run from starting.
  pub server_down: Option<String>,
  pub ok: bool,
  pub code: Option<i32>,
  pub tally: Option<Tally>,
  pub seconds: f64,
  pub waited_seconds: f64,
  pub log: Option<PathBuf>,
  pub failures: Vec<String>,
  /// The turn, as its caller says it once settled.
  pub turn: String,
  /// The id the witness kept the run under, where it kept it.
  pub test_run: Option<i64>,
}

impl TestbedResult {
  /// The one line a testbed run ends on.
  pub fn line(&self) -> String {
    let said = &LANES.run;

    if let Some(why) = &self.server_down {
      return fill_marks(&said.server_down, &[("why", why)]);
    }

    if !self.ran {
      return fill_marks(&said.not_run, &[("turn", &self.turn)]);
    }

    let counts = self.tally.map_or_else(
      || {
        let code = self.code.map_or_else(|| said.by_signal.clone(), |code| code.to_string());

        fill_marks(&said.exit, &[("code", &code)])
      },
      |tally| {
        fill_marks(
          &said.counts,
          &[
            ("pass", &tally.pass.to_string()),
            ("fail", &tally.fail.to_string()),
            ("skip", &tally.skip.to_string()),
          ],
        )
      },
    );
    let log = self.log.as_ref().map_or_else(String::new, |log| log.to_string_lossy().into_owned());

    fill_marks(
      &said.line,
      &[
        ("verdict", if self.ok { &said.ok } else { &said.failed }),
        ("seconds", &self.seconds.round().to_string()),
        ("waited", &self.waited_seconds.round().to_string()),
        ("language", self.language),
        ("counts", &counts),
        ("log", &log),
      ],
    )
  }

  /// The exit code a run ends the caller on.
  pub fn exit_code(&self) -> u8 {
    if !self.ran {
      return NOT_RUN_EXIT_CODE;
    }

    if self.ok {
      return 0;
    }

    self
      .code
      .filter(|code| *code != 0)
      .and_then(|code| u8::try_from(code).ok())
      .unwrap_or(1)
  }
}

/// A run asked for.
pub struct RunAsk<'a> {
  /// What the command is handed beyond the caller's environment, asked once its turn has come.
  pub handed: Handed<'a>,
  pub command: Vec<String>,
  /// The language that runs it, and every language, which read its log together.
  pub language: &'static dyn Language,
  pub languages: &'a [&'static dyn Language],
  pub log_dir: PathBuf,
  pub cwd: PathBuf,
  /// The turn's own ask, its lane the one the command runs in, at that lane's width.
  pub turn: TurnAsk<'a>,
  /// Whoever keeps the record of the run, told as it begins and as it ends.
  pub witness: &'a dyn RunWitness,
  /// How long the command may write nothing to its log before it is ended as hung.
  pub silence: Silence,
  /// Told the run's log once the command has started.
  pub begun: Option<&'a (dyn Fn(&Path) + Sync)>,
}

/// The variables a command is handed, read off the caller's environment and the folder it runs in; or why the
/// test server that folder's tests stand on did not stand.
pub type Handed<'a> = &'a dyn Fn(&Env, &Path) -> Result<Vec<(String, String)>, String>;

/// The line saying a command started and which log its output goes to.
pub fn begun_line(log: &Path) -> String {
  fill_marks(&LANES.run.begun, &[("log", &log.to_string_lossy())])
}

/// The log a line names, where the whole line is the one `begun_line` makes and its path is absolute.
pub fn begun_log(line: &str) -> Option<PathBuf> {
  let (before, after) = LANES.run.begun.split_once("{log}")?;
  let path = Path::new(line.strip_prefix(before)?.strip_suffix(after)?);

  path.is_absolute().then(|| path.to_path_buf())
}

// Text added at the end of a run's log. A log that cannot be written to keeps what it has, and the lines
// still stand under the result.
fn append(log: &Path, text: &str) {
  use std::io::Write as _;

  let _ = std::fs::File::options()
    .append(true)
    .open(log)
    .and_then(|mut file| file.write_all(text.as_bytes()));
}

/// A run's log, named by when it started, what runs it and this process.
pub fn log_name(started_ms: i64, language: &str) -> String {
  format!("{}-{language}-{}.log", run_stamp(started_ms), std::process::id())
}

/// The command run in its turn, wide, until it ends or falls silent, its output into a log of its own; or the
/// words of why it could not run at all. The turn is asked under `race`: not run, and nothing said, where it
/// goes to the other side.
pub fn run_in_testbed(ask: &RunAsk<'_>, race: &Race) -> Result<TestbedResult, String> {
  let turn = take_turn_moving(&ask.turn, &Stop::default(), race);
  let not_run = || TestbedResult {
    language: ask.language.name(),
    ran: false,
    server_down: None,
    ok: false,
    code: None,
    tally: None,
    seconds: 0.0,
    waited_seconds: turn.waited_seconds(),
    log: None,
    failures: Vec::new(),
    turn: turn.words(),
    test_run: None,
  };

  if !turn.had() {
    return Ok(not_run());
  }

  let handed = match (ask.handed)(&ask.turn.env, &ask.cwd) {
    Ok(handed) => handed,
    Err(why) if test_run_of(ask.languages, &ask.command) => {
      return Ok(TestbedResult {
        server_down: Some(why),
        ..not_run()
      });
    }
    Err(why) => {
      (ask.turn.say)(&fill_marks(&SUITE.lines.server_down, &[("why", &why)]));
      Vec::new()
    }
  };

  let started = Instant::now();
  let said = &LANES.run;
  let no_log = |why: std::io::Error| {
    fill_marks(&said.no_log, &[("dir", &ask.log_dir.to_string_lossy()), ("why", &why.to_string())])
  };

  std::fs::create_dir_all(&ask.log_dir).map_err(no_log)?;
  prune_logs(&ask.log_dir, SystemTime::now());
  prune_calls(&ask.log_dir, SystemTime::now());

  let started_at = now_ms();
  let log = ask.log_dir.join(log_name(started_at, ask.language.name()));
  let out = File::create(&log).map_err(no_log)?;
  let test_run = ask.witness.began(&RunBegun {
    command: &ask.turn.command,
    checkout: &ask.cwd,
    log: &log,
    started_at,
    env: &ask.turn.env,
    whole: false,
  });
  let tell_ended = |verdict: RunVerdict, tally: Option<&Tally>| {
    if let Some(id) = test_run {
      ask.witness.ended(
        id,
        &RunEnded {
          verdict,
          passed: tally.map_or(0, |tally| tally.pass),
          failed: tally.map_or(0, |tally| tally.fail),
          skipped: tally.map_or(0, |tally| tally.skip),
          ended_at: now_ms(),
        },
      );
    }
  };
  let errors = out.try_clone().map_err(no_log)?;
  let env = &ask.turn.env;
  let width = turn.width(lane_width(ask.turn.lane, env, machine_threads()));
  let widened = ask.language.widen(&ask.command, width);
  let timing = TimeReport::of(env, &ask.cwd, &widened.command);
  let command = timing.as_ref().map_or(widened.command.as_slice(), TimeReport::command);
  let Some((program, args)) = command.split_first() else {
    tell_ended(RunVerdict::NotRun, None);
    return Ok(not_run());
  };
  let watch = Watch::new(Output::Files(vec![log.clone()]), ask.silence);
  let scratch = if test_run_of(ask.languages, &ask.command) {
    scratch::test_variables(env)
  } else {
    Vec::new()
  };
  call_runs::started(env);

  // A process group of its own, so what the command started stands together under it.
  let spawned = Command::new(program)
    .args(args)
    .current_dir(&ask.cwd)
    .envs(limit_variables(env, Test::per_test_seconds_at(&ask.cwd)))
    .envs(handed)
    .envs(&widened.env)
    .envs(scratch)
    .envs(turn.held_variable())
    .envs(watch.variable())
    .stdin(Stdio::null())
    .stdout(out)
    .stderr(errors)
    .process_group(0)
    .spawn();
  let mut child = spawned.map_err(|why| {
    tell_ended(RunVerdict::Failed, None);
    unstarted_line(program, &why, &ask.cwd, &machine_name())
      .unwrap_or_else(|| fill_marks(&said.unstarted, &[("program", program), ("why", &why.to_string())]))
  })?;

  if let Some(begun) = ask.begun {
    begun(&log);
  }

  let waited = watch.wait(&mut child, &ask.turn.command);

  if let Some(timing) = timing {
    timing.keep(turn.peak_bytes());
  }

  if (waited.hung.is_some() || waited.stopped || waited.code().is_none())
    && let Some(record) = turn.timing()
  {
    record.spoil();
  }

  let code = waited.code();
  let mut text = String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()).into_owned();

  if let Some(line) = missing_line(code, &text, &machine_name()) {
    let end = text.len();

    push_line(&mut text, &line);
    append(&log, &text[end..]);
  }

  let ok = code == Some(0);
  let seconds = started.elapsed().as_secs_f64();

  record_turn_times(env, &ask.turn.command, ask.turn.lane, turn.waited_seconds(), seconds, None);

  let read = if ok { Vec::new() } else { failures_of_log(ask.languages, &text) };
  let mut failures = if read.is_empty() && !ok { PLAIN.failures(&text) } else { read };

  // A command ended as hung says so first, and its log ends on the same line.
  if let Some(hung) = &waited.hung {
    failures.insert(0, hung.clone());
    append(&log, &format!("{hung}\n"));
  }

  failures.truncate(LANES.numbers.failure_lines);

  let tally = tally_of_log(ask.languages, &text);

  tell_ended(if ok { RunVerdict::Passed } else { RunVerdict::Failed }, tally.as_ref());

  Ok(TestbedResult {
    language: ask.language.name(),
    ran: true,
    server_down: None,
    ok,
    code,
    tally,
    seconds,
    waited_seconds: turn.waited_seconds(),
    log: Some(log),
    failures,
    turn: turn.words(),
    test_run,
  })
}
