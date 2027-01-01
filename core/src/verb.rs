//! The testbed's `run` verb and the `status` verb's lines (docs/boundary.md, 「The verbs」) over the words
//! the binary read for them. A run is placed first where its placement sends it elsewhere; here it waits its turn behind
//! every other heavy command of its lane on this machine, runs the command at the lane's width, keeps its
//! whole output in a log of its own and ends on one result line, with what failed under it.

use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::call_runs;
use crate::close_line::{CloseEntry, read_close_line};
use crate::languages::{LANGUAGES, language_for};
use crate::placement::{
  PLACED_VARIABLE, PlaceAsk, PlacedEntry, Placement, kept_by_caller, read_placed, runs_here,
};
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::policy::verbs::VERBS;
use crate::queue::now_ms;
use crate::run::{Handed, RunAsk, begun_line, run_in_testbed};
use crate::short_run::Invocation;
use crate::silence::Silence;
use crate::turn::{
  Env, Lane, NOT_RUN_EXIT_CODE, PlaceReason, PlaceWait, Race, StaysKind, TurnAsk, TurnEntry, WaitReason,
  gigabytes, lane_width, lock_path, machine_threads, process_env, read_lane,
};
use crate::witness::RunWitness;

/// The exit code of words the verb does not read.
pub const REFUSED_EXIT_CODE: u8 = 2;

/// A run's own words.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunWords {
  pub command: Vec<String>,
  pub narrow: bool,
  pub adapter: Option<String>,
  /// The lines go to standard error, so the binary's standard output carries the outcome alone.
  pub json: bool,
  /// The command writes files read on this machine, so it is never placed on another.
  pub stays: bool,
}

impl RunWords {
  pub fn lane(&self) -> Lane {
    if self.narrow { Lane::Narrow } else { Lane::Wide }
  }
}

/// How long ago a moment was, as the status says it; nothing for a moment not known.
pub fn age(at: i64, now: i64) -> String {
  if at > 0 {
    fill_marks(&LANES.status.age, &[("seconds", &(((now - at) as f64) / 1000.0).round().to_string())])
  } else {
    String::new()
  }
}

fn entry_line(entry: &TurnEntry, now: i64) -> String {
  let said = &LANES.status;

  [
    entry.words(),
    age(entry.since.or(entry.came).unwrap_or(entry.asked), now),
    if entry.front { said.front.clone() } else { String::new() },
    if entry.next { said.next.clone() } else { String::new() },
    if entry.short { said.short.clone() } else { String::new() },
    if entry.over { said.over.clone() } else { String::new() },
    entry.why.filter(|_| entry.since.is_none()).map(why_words).unwrap_or_default(),
    entry
      .stays
      .map(|why| fill_marks(&said.stays_here, &[("why", why.words())]))
      .unwrap_or_default(),
    places_words(&entry.places, now),
  ]
  .concat()
}

// Why each place off this machine took no run, a resting one with the time it still rests.
fn places_words(places: &[PlaceWait], now: i64) -> String {
  let said = &LANES.status;

  if places.is_empty() {
    return String::new();
  }

  let each: Vec<String> = places
    .iter()
    .map(|wait| {
      let left = match wait.why {
        PlaceReason::Resting { until_ms } => {
          let seconds = ((until_ms - now).max(0) / 1000).to_string();

          fill_marks(&said.resting_left, &[("seconds", &seconds)])
        }
        _ => String::new(),
      };

      format!("{}: {}{left}", wait.place, wait.why.words())
    })
    .collect();

  fill_marks(&said.why_places, &[("places", &each.join("; "))])
}

/// The lines naming what stays on a machine the placement order leaves out; none where it leaves it in.
pub fn stays_lines(kinds: &[StaysKind]) -> Vec<String> {
  let said = &LANES.status;

  if kinds.is_empty() {
    return Vec::new();
  }

  std::iter::once(said.stays_list.clone())
    .chain(kinds.iter().map(|kind| fill_marks(&said.stays_item, &[("why", kind.words())])))
    .collect()
}

fn why_words(why: WaitReason) -> String {
  let said = &LANES.status;

  match why {
    WaitReason::Full => said.why_full.clone(),
    WaitReason::Behind => said.why_behind.clone(),
    WaitReason::Memory {
      needed,
      available,
      remaining,
    } => fill_marks(
      &said.why_memory,
      &[
        ("needed", &gigabytes(needed)),
        ("available", &gigabytes(available)),
        ("remaining", &gigabytes(remaining)),
      ],
    ),
    WaitReason::Thrashing { percent } => {
      fill_marks(&said.why_thrashing, &[("percent", &percent.to_string())])
    }
  }
}

// A run placed elsewhere in the lane: the machine, whether it waits there or its turn there came, and the run
// with since when.
fn placed_line(placed: &PlacedEntry, now: i64) -> String {
  let said = &LANES.status;
  let state = if placed.entry.since.is_some() { &said.placed_running } else { &said.placed_waiting };

  fill_marks(
    &said.placed,
    &[("machine", &placed.machine), ("state", state), ("who", &entry_line(&placed.entry, now))],
  )
}

fn close_entry_line(entry: &CloseEntry, at: i64, now: i64) -> String {
  format!("{}{}", entry.words(), age(at, now))
}

/// Each lane's line, and the close line where the caller names one: who holds it, a line for each seat held,
/// since when, and who waits behind it in order.
pub fn status_lines(close_line: Option<&Path>) -> Vec<String> {
  let said = &LANES.status;
  let env = process_env();
  let now = now_ms();
  let holding = |who: String| fill_marks(&said.holding, &[("who", &who)]);
  let waiting =
    |at: usize, who: String| fill_marks(&said.waiting, &[("at", &(at + 1).to_string()), ("who", &who)]);
  let mut lines = Vec::new();

  for lane in Lane::ALL {
    let queue = read_lane(&env, lane);

    lines.push(fill_marks(
      &said.lane,
      &[
        ("lane", lane.words()),
        ("width", &lane_width(lane, &env, machine_threads()).to_string()),
      ],
    ));
    if queue.holders.is_empty() {
      lines.push(holding(said.nobody.clone()));
    }

    lines.extend(queue.holders.iter().map(|holder| holding(entry_line(holder, now))));
    lines.extend(queue.waiting.iter().enumerate().map(|(at, entry)| waiting(at, entry_line(entry, now))));
    lines.extend(read_placed(&lock_path(&env, lane)).iter().map(|placed| placed_line(placed, now)));
  }

  if let Some(path) = close_line {
    let line = read_close_line(path);

    lines.push(said.close_line.clone());
    lines.push(holding(line.holder.as_ref().map_or_else(
      || said.nobody.clone(),
      |holder| close_entry_line(holder, holder.since.unwrap_or(holder.asked), now),
    )));
    lines.extend(line.checking.iter().enumerate().map(|(at, entry)| {
      let who = close_entry_line(entry, entry.asked, now);

      fill_marks(&said.checking, &[("at", &(at + 1).to_string()), ("who", &who)])
    }));
    lines.extend(
      line
        .waiting
        .iter()
        .enumerate()
        .map(|(at, entry)| waiting(at, close_entry_line(entry, entry.asked, now))),
    );
  }

  lines
}

/// The path as an absolute one of this machine, so a printed path never leaves the caller to work out the
/// standing of: a relative path is read from the directory the verb runs in, and what `.` and `..` come to
/// the filesystem settles. Every log path a verb prints is said this way.
pub fn local_path(path: &Path) -> PathBuf {
  std::path::absolute(path).unwrap_or_else(|_| std::env::current_dir().unwrap_or_default().join(path))
}

/// The variable naming the account's home.
pub const HOME_VARIABLE: &str = "HOME";

/// The variable naming the data root over the one under the account's home.
pub const DATA_ROOT_VARIABLE: &str = "BMO_DATA_DIR";
/// The testbed's binary.
pub const BINARY: &str = "bmo-testbed";

/// What the binary refuses to start on, before any verb runs: the line naming `BMO_DATA_DIR` and `HOME` where
/// this process's environment names neither, since every verb keeps its logs, locks and record under the data
/// root. None where either names it; a place under the home is refused where it is read, not here.
pub fn start_refused() -> Option<String> {
  data_root_named(
    std::env::var_os(DATA_ROOT_VARIABLE).as_deref(),
    std::env::var_os(HOME_VARIABLE).as_deref(),
  )
  .err()
}

/// The account's home this process's `HOME` names; the line naming the variable where it names none.
pub fn home() -> Result<PathBuf, String> {
  home_named(std::env::var_os(HOME_VARIABLE).as_deref())
}

/// The account's home the environment `env` names in `HOME`; the line naming the variable where it names none.
pub fn home_of(env: &Env) -> Result<PathBuf, String> {
  home_named(env.get(HOME_VARIABLE).map(std::ffi::OsStr::new))
}

fn home_named(home: Option<&std::ffi::OsStr>) -> Result<PathBuf, String> {
  home
    .filter(|home| !home.is_empty())
    .map(PathBuf::from)
    .ok_or_else(|| VERBS.account.home_unset.clone())
}

/// The data root a run's log goes under: the one `BMO_DATA_DIR` names, or the one under `HOME`, always as an
/// absolute path of this machine so a log path printed from it needs no standing to work out. The binary
/// refuses to start where this process's environment names neither (`start_refused`), so a process that
/// reaches here names one; a caller that skipped that start stops here on the line naming both variables.
pub fn data_root() -> PathBuf {
  data_root_named(
    std::env::var_os(DATA_ROOT_VARIABLE).as_deref(),
    std::env::var_os(HOME_VARIABLE).as_deref(),
  )
  .map(|root| local_path(&root))
  .unwrap_or_else(|why| panic!("{why}"))
}

/// The data root the environment `env` names: its `BMO_DATA_DIR`, or the one under its `HOME`, as an
/// absolute path of this machine; the line naming both variables where it names neither.
pub fn data_root_of(env: &Env) -> Result<PathBuf, String> {
  let named = |key: &str| env.get(key).map(std::ffi::OsStr::new);

  data_root_named(named(DATA_ROOT_VARIABLE), named(HOME_VARIABLE)).map(|root| local_path(&root))
}

fn data_root_named(
  named: Option<&std::ffi::OsStr>,
  home: Option<&std::ffi::OsStr>,
) -> Result<PathBuf, String> {
  match named {
    Some(named) if !named.is_empty() => Ok(PathBuf::from(named)),
    _ => home_named(home)
      .map(|home| home.join(".local/share/bmo/data"))
      .map_err(|_| VERBS.account.data_root_unset.clone()),
  }
}

/// Where a run stands: the data root its log goes under, the environment it was started in, where it
/// goes before it takes its turn here, and whoever keeps the record of it.
pub struct VerbGround<'a> {
  pub data_root: PathBuf,
  pub env: Env,
  pub place: &'a dyn Placement,
  pub witness: &'a dyn RunWitness,
  /// What the command is handed where it runs here.
  pub handed: Handed<'a>,
}

/// What a run came to: the code it ends with, its wait and its time where it ran here or waited on both
/// machines, and where it ran here, its log and the test run its witness kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunOutcome {
  pub code: u8,
  pub log: Option<PathBuf>,
  pub waited_seconds: f64,
  pub seconds: f64,
  pub test_run: Option<i64>,
}

impl RunOutcome {
  fn ended(code: u8) -> Self {
    Self {
      code,
      ..Self::default()
    }
  }
}

// Which of this process's standard output and error are told where the run's log is: each one that is a
// regular file, one file behind both told once. Under `--json` standard output carries the outcome alone. A
// run on a placed machine tells standard error whatever it is, which the machine that placed it reads.
fn begun_streams(json: bool, placed: bool) -> (bool, bool) {
  let file_of = |stream: &str| {
    std::fs::metadata(stream)
      .ok()
      .filter(std::fs::Metadata::is_file)
      .map(|meta| (meta.dev(), meta.ino()))
  };
  let out = if json { None } else { file_of("/proc/self/fd/1") };
  let err = file_of("/proc/self/fd/2");

  let tell_err = placed || (err.is_some() && err != out);

  (out.is_some() && !(tell_err && err == out), tell_err)
}

/// A run of the command its words name, and what it came to.
pub fn run(words: &RunWords, ground: &VerbGround<'_>) -> RunOutcome {
  let said = &LANES.verb;
  let language = match language_for(&LANGUAGES, &words.command, words.adapter.as_deref()) {
    Ok(language) => language,
    Err(names) => {
      let name = words.adapter.as_deref().unwrap_or_default();

      eprintln!("{}", fill_marks(&said.no_language, &[("name", name), ("names", &names.join(", "))]));

      return RunOutcome::ended(REFUSED_EXIT_CODE);
    }
  };
  let env = ground.env.clone();
  let cwd = std::env::current_dir().unwrap_or_default();

  let placed = env.get(PLACED_VARIABLE).is_some_and(|value| !value.is_empty());
  let (tell_out, tell_err) = begun_streams(words.json, placed);
  let tell = |log: &Path| {
    if tell_out {
      println!("{}", begun_line(log));
    }
    if tell_err {
      eprintln!("{}", begun_line(log));
    }
  };
  let begun: Option<&(dyn Fn(&Path) + Sync)> = if tell_out || tell_err { Some(&tell) } else { None };

  let turn_command = words.command.join(" ");

  let say = |line: &str| eprintln!("{line}");
  let run_ask = RunAsk {
    handed: ground.handed,
    command: words.command.clone(),
    language,
    languages: &LANGUAGES,
    log_dir: ground.data_root.join("testbed"),
    cwd: cwd.clone(),
    turn: TurnAsk {
      command: turn_command.clone(),
      invocation: Some(Invocation {
        words: words.command.clone(),
        dir: cwd.clone(),
        own_build: false,
        stands_built: None,
      }),
      lane: words.lane(),
      say: &say,
      path: None,
      env: env.clone(),
      checkout: cwd.to_string_lossy().into_owned(),
      poll: None,
      notice_seconds: None,
    },
    witness: ground.witness,
    silence: Silence::at(&cwd),
    begun,
  };
  let mut ran = None;
  let mut here = |race: &Race| ran = Some(run_in_testbed(&run_ask, race));

  let asked: Vec<String> = [BINARY, "run", "--"]
    .map(str::to_owned)
    .into_iter()
    .chain(words.command.iter().cloned())
    .collect();

  call_runs::stand(&env, &asked, &cwd);

  let kept = if kept_by_caller(&env) {
    Some((StaysKind::Caller, &LANES.placed.stays_caller))
  } else {
    (words.stays && !runs_here(&env)).then_some((StaysKind::ResultFiles, &LANES.placed.stays_front))
  };

  if let Some((why, line)) = kept {
    ground.place.say_stays(why, line);
  }

  if runs_here(&env) || words.stays {
    here(&kept.map_or_else(Race::default, |(why, _)| ground.place.kept_race(why)));
  } else {
    let ask = PlaceAsk {
      asked: Instant::now(),
      command: &words.command,
      adapter: words.adapter.as_deref(),
      lane: words.lane(),
      programs: &[],
      cwd: cwd.clone(),
      env: &env,
      turn: Some(&turn_command),
      invocation: run_ask.turn.invocation.as_ref(),
      begun,
      build: None,
    };

    if let Some(there) = ground.place.place_moving(&ask, &mut here) {
      return RunOutcome {
        waited_seconds: there.waited_seconds,
        seconds: there.ran_seconds,
        ..RunOutcome::ended(there.code)
      };
    }
  }

  // A placement that ends on no code has run it here.
  let Some(result) = ran else { return RunOutcome::ended(NOT_RUN_EXIT_CODE) };
  let result = match result {
    Ok(result) => result,
    Err(why) => {
      eprintln!("{why}");

      return RunOutcome::ended(1);
    }
  };
  let print = |line: String| {
    if words.json {
      eprintln!("{line}");
    } else {
      println!("{line}");
    }
  };
  let run = &LANES.run;
  let most = LANES.numbers.failure_lines;

  print(result.line());

  if !result.failures.is_empty() {
    print(if result.failures.len() >= most {
      fill_marks(&run.failures_first, &[("count", &most.to_string())])
    } else {
      run.failures.clone()
    });

    for line in &result.failures {
      print(fill_marks(&run.failure, &[("line", line)]));
    }
  }

  RunOutcome {
    code: result.exit_code(),
    log: result.log.clone(),
    waited_seconds: result.waited_seconds,
    seconds: result.seconds,
    test_run: result.test_run,
  }
}
