//! The machine's turns for heavy test and build commands (docs/testbed.md, 「The turn」): two lanes, each
//! with its seats on the whole machine, whatever checkout or repository a holder runs in, the rest in line
//! behind them in the order they asked, a caller at the front ahead of them and a caller standing next
//! between the two. The wide lane is the machine's whole width shared by a few seats; the narrow lane runs
//! beside it, a quarter of it shared by seats of its own; a command its kept runs show to be short stands in
//! a line of its own with seats of its own, whichever lane it asks for; so does the build of a checkout's own
//! testbed binary. A command beside a running one takes its seat only while the machine has the memory for it.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::mem::discriminant;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::command_record::CommandKey;
use crate::languages::{FrontEnd, LANGUAGES, front_end_of};
use crate::leftovers;
use crate::memory_gate::{Caller, Measuring, PeakRecord, Records, TestsTook, Verdict};
use crate::memory_held::{Stall, Telling};
use crate::over_line::Seat;
use crate::placement::PLACED_VARIABLE;
use crate::places::{Chain, Places};
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::process::{Ending, TIED_VARIABLE, TiedMark, own_process_mark, process_alive, process_named};
use crate::queue::{
  LockWait, Look, Rank, SeatWait, Spare, holder_record_path, now_ms, queue_tickets, reword_ticket,
  stand_apart, take_seats,
};
use crate::short_run::{Invocation, expectation, narrows_tests, runs_test_files, usual_seconds};
use crate::stop::Stop;
use crate::turn_runs::{Timing, TurnRuns};
use crate::verb::data_root_of;

/// The exit code of a command that did not run because its turn did not come.
pub const NOT_RUN_EXIT_CODE: u8 = 75;
/// The variable a holder hands its children: its own process number, so a command started under it runs
/// inside its turn, whichever lane it asks for.
pub const HELD_VARIABLE: &str = "BMO_TESTBED_HELD";
/// The variable standing a caller at the front of every lane: a deployment's.
pub const FRONT_VARIABLE: &str = "BMO_TESTBED_FRONT";
/// The variable standing a caller next, behind the front: a close's once its line has come.
pub const NEXT_VARIABLE: &str = "BMO_TESTBED_NEXT";
/// The variable naming a file every turn taken under it writes its wait and its run into.
pub const TURN_TIMES_VARIABLE: &str = "BMO_TESTBED_TIMES";
/// The variable naming the machine a second run of a failed step goes back to: a placed machine's name, or the
/// orders' word for this one.
pub const BACK_ON_VARIABLE: &str = "BMO_TESTBED_BACK_ON";
/// The variable naming the wide lane's seats over the policy's.
pub const SEATS_VARIABLE: &str = "BMO_TESTBED_SEATS";
/// The variable naming the gigabytes a command beside a running one needs at least, over the policy's; `0`
/// turns the memory gate off.
pub const SEAT_FREE_VARIABLE: &str = "BMO_TESTBED_SEAT_FREE_GB";

/// The variable naming the file that stands once a placed run's caller says go: a turn holds its seat until
/// then. Set empty, the turn is not the run's own: it neither says it came nor waits.
pub const GO_VARIABLE: &str = "BMO_TESTBED_GO";

/// The variables a turn reads, as the process holds them or a test hands them.
pub type Env = HashMap<String, String>;

/// The process's own variables.
pub fn process_env() -> Env {
  std::env::vars().collect()
}

/// The lanes, named in a declaration by their own lowercase names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lane {
  /// The machine's whole width.
  Wide,
  /// A quarter of it, beside the wide lane.
  Narrow,
}

impl Lane {
  /// Every lane, in the order a caller holding them all takes them.
  pub const ALL: [Lane; 2] = [Lane::Wide, Lane::Narrow];

  /// The lane's turn, in words.
  pub fn words(self) -> &'static str {
    match self {
      Self::Wide => &LANES.lanes.wide,
      Self::Narrow => &LANES.lanes.narrow,
    }
  }

  /// How many seats the lane has: for the wide lane, `BMO_TESTBED_SEATS` where it names some, else this
  /// machine's lane settings', else the policy's, with the calm seats beside them while the machine is calm
  /// (docs/testbed.md, 「This machine's lane settings」); the policy's for the narrow lane.
  pub fn seats(self, env: &Env) -> usize {
    match self {
      Self::Wide => match env.get(SEATS_VARIABLE).and_then(|given| leading_number(given)) {
        Some(given) if given > 0 => given as usize,
        _ => {
          let settings = crate::lane_settings::LaneSettings::named(env);
          let calm = settings.calm_seats() > 0
            && crate::lane_settings::calm(
              crate::placement::machine_load(),
              machine_threads(),
              settings.calm_percent(),
            );

          settings.seats() + if calm { settings.calm_seats() } else { 0 }
        }
      },
      Self::Narrow => LANES.numbers.narrow_seats.max(1),
    }
  }
}

fn named<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
  env.get(name).map(String::as_str).filter(|value| !value.is_empty())
}

/// The variable naming the seconds a short command keeps a short command's seat, over the policy's.
pub const OVERRUN_VARIABLE: &str = "BMO_TESTBED_OVERRUN_SECONDS";

/// A lane's lock: the wide lane's in the machine's temporary directory, `BMO_TESTBED_LOCK` naming another,
/// and the narrow lane's beside it.
pub fn lock_path(env: &Env, lane: Lane) -> PathBuf {
  let wide = named(env, "BMO_TESTBED_LOCK")
    .map_or_else(|| crate::scratch::machine_temp(env).join("bmo-testbed.lock"), PathBuf::from);

  match lane {
    Lane::Wide => wide,
    Lane::Narrow => beside(&wide, "-narrow.lock"),
  }
}

/// The lock of the short commands' first seat, beside the wide lane's.
pub fn short_lock_path(env: &Env) -> PathBuf {
  beside(&lock_path(env, Lane::Wide), "-short.lock")
}

/// The lock of the first seat of the short commands that ran past their time, beside the wide lane's.
pub fn over_lock_path(env: &Env) -> PathBuf {
  beside(&lock_path(env, Lane::Wide), "-over.lock")
}

/// The lock of the first seat of the builds of a checkout's own binary, beside the wide lane's.
pub fn own_lock_path(env: &Env) -> PathBuf {
  beside(&lock_path(env, Lane::Wide), "-own.lock")
}

/// The lock naming a lane's line of the runs waiting for a seat off this machine, beside the lane's: it has no
/// seat and nobody takes it.
pub fn away_lock_path(env: &Env, lane: Lane) -> PathBuf {
  beside(&lock_path(env, lane), "-away.lock")
}

// The lock standing beside `path` whose name ends in `ending` in place of `.lock`.
fn beside(path: &Path, ending: &str) -> PathBuf {
  let text = path.to_string_lossy();

  PathBuf::from(format!("{}{ending}", text.strip_suffix(".lock").unwrap_or(&text)))
}

/// One line of the machine's turn: its first seat's lock, how many seats it has, and whether it is the short
/// commands'.
pub(crate) struct Line {
  pub path: PathBuf,
  pub seats: usize,
  pub short: bool,
}

/// Where `lines` holds the line of the own binary's builds.
pub(crate) const OWN_LINE: usize = Lane::ALL.len() + 2;

/// Every line of the machine's turn: the lanes', the short commands', that of the short commands past their
/// time, then the own binary builds'.
pub(crate) fn lines(env: &Env) -> Vec<Line> {
  Lane::ALL
    .map(|lane| Line {
      path: lock_path(env, lane),
      seats: lane.seats(env),
      short: false,
    })
    .into_iter()
    .chain([
      Line {
        path: short_lock_path(env),
        seats: LANES.short_runs.seats,
        short: true,
      },
      Line {
        path: over_lock_path(env),
        seats: LANES.short_runs.over_seats,
        short: false,
      },
      Line {
        path: own_lock_path(env),
        seats: LANES.own_builds.seats,
        short: false,
      },
    ])
    .collect()
}

/// Whether a command's records show it to be short: it has run before, none of its kept runs ran past the
/// policy's seconds, a type check's own where it is one, and no peak of it kept is past the policy's gigabytes.
/// One running whole test files is held by its usual time to the tests' seconds, not by its longest.
pub fn short_command(
  command: &str,
  invocation: Option<&Invocation>,
  runs: &TurnRuns,
  peaks: &PeakRecord,
) -> bool {
  let kept = runs.runs();
  let mut times = kept.iter().map(|run| run.ran_seconds);
  let in_time = if invocation.is_some_and(runs_test_files) {
    usual_seconds(times).is_some_and(|usual| usual <= LANES.short_runs.test_seconds as f64)
  } else {
    let longest = short_seconds(command) as f64;

    !kept.is_empty() && times.all(|seconds| seconds <= longest)
  };

  in_time && peaks.expected_bytes().is_none_or(|bytes| bytes <= LANES.short_runs.gigabytes << 30)
}

// The longest a short command that runs no test file runs, a type check's own where it is one.
pub(crate) fn short_seconds(command: &str) -> u64 {
  let type_check = shlex::split(command).and_then(|words| front_end_of(&LANGUAGES, &words));

  if type_check == Some(FrontEnd::TypeCheck) {
    LANES.short_runs.type_check_seconds
  } else {
    LANES.short_runs.seconds
  }
}

/// A lane's seats from its first one's lock: that lock, then each further seat's beside it, `-seat2.lock`
/// and on in place of `.lock`.
pub fn seat_paths(path: &Path, seats: usize) -> Vec<PathBuf> {
  let text = path.to_string_lossy();
  let stem = text.strip_suffix(".lock").unwrap_or(&text);

  std::iter::once(path.to_path_buf())
    .chain((2..=seats).map(|seat| PathBuf::from(format!("{stem}-seat{seat}.lock"))))
    .collect()
}

/// A lane's deployment's seat from its first seat's lock: `-front.lock` in place of `.lock`.
pub fn front_seat_path(path: &Path) -> PathBuf {
  let text = path.to_string_lossy();

  PathBuf::from(format!("{}-front.lock", text.strip_suffix(".lock").unwrap_or(&text)))
}

/// How many of the lane's own seats are held, the deployment's seat left out: what a run asks before it goes
/// to another machine for want of a seat here.
pub fn lane_seats_held(path: &Path) -> usize {
  lane_seats(path).iter().filter(|seat| read_holder_record(seat).is_some()).count()
}

// The lane's own seats as they stand on the disk, whatever number its takers were given: the first one's lock
// and each further one whose lock stands, in order.
pub(crate) fn lane_seats(path: &Path) -> Vec<PathBuf> {
  let mut seats = vec![path.to_path_buf()];

  while let Some(next) = seat_paths(path, seats.len() + 1).pop().filter(|next| next.exists()) {
    seats.push(next);
  }

  seats
}

// Every seat of a lane as it stands on the disk: its own, then its deployment's seat where that stands.
fn standing_seats(path: &Path) -> Vec<PathBuf> {
  let mut seats = lane_seats(path);
  let front = front_seat_path(path);

  if front.exists() {
    seats.push(front);
  }

  seats
}

/// The bytes of memory a command beside a running one needs at least: the policy's gigabytes, or the ones
/// `BMO_TESTBED_SEAT_FREE_GB` names.
pub fn seat_free_bytes(env: &Env) -> u64 {
  let gigabytes = match env.get(SEAT_FREE_VARIABLE).and_then(|given| leading_number(given)) {
    Some(given) if given >= 0 => given as u64,
    _ => LANES.numbers.seat_free_gigabytes,
  };

  gigabytes.saturating_mul(1 << 30)
}

/// A whole number at the head of a word, as JavaScript's `parseInt` reads one: `12x` is 12, `x` none.
pub fn leading_number(word: &str) -> Option<i64> {
  let word = word.trim_start();
  let (sign, digits) = match word.strip_prefix('-') {
    Some(rest) => (-1, rest),
    None => (1, word.strip_prefix('+').unwrap_or(word)),
  };
  let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());

  digits[..end].parse::<i64>().ok().map(|value| sign * value)
}

/// The machine's width for the one command holding the wide lane: every thread, `BMO_TEST_PARALLEL` naming
/// another; anything that is not a positive whole number means the default.
pub fn machine_width(env: &Env, threads: usize) -> usize {
  match env.get("BMO_TEST_PARALLEL").and_then(|given| leading_number(given)) {
    Some(given) if given > 0 => given as usize,
    _ => threads.max(1),
  }
}

/// The threads this machine has.
pub fn machine_threads() -> usize {
  std::thread::available_parallelism().map_or(1, usize::from)
}

/// A lane's whole width, which a holder of every seat runs on: the machine's for the wide lane, a quarter of
/// it for the narrow one.
pub fn lane_width(lane: Lane, env: &Env, threads: usize) -> usize {
  let width = machine_width(env, threads);

  match lane {
    Lane::Wide => width,
    Lane::Narrow => (width / LANES.numbers.narrow_divisor).max(1),
  }
}

/// Why a waiter waits, as its ticket says it; the memory in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum WaitReason {
  Full,
  Behind,
  Memory {
    needed: u64,
    available: u64,
    /// What the running commands may still take.
    remaining: u64,
  },
  Thrashing {
    percent: u64,
  },
}

impl WaitReason {
  // Why the gate keeps a waiter; one giving way waits behind the other lane's.
  fn of(verdict: Verdict) -> Self {
    match verdict {
      Verdict::Start | Verdict::Yield => Self::Behind,
      Verdict::Full => Self::Full,
      Verdict::Thrashing { percent } => Self::Thrashing {
        percent: percent.round() as u64,
      },
      Verdict::Short {
        available,
        remaining,
        needed,
      } => Self::Memory {
        needed,
        available,
        remaining,
      },
    }
  }
}

/// Who stands in the line, or holds the turn.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnEntry {
  /// The caller's opaque scope, which the testbed never reads; tickets an earlier binary stood carry it
  /// as `place`.
  #[serde(alias = "place")]
  pub scope: Option<String>,
  pub checkout: String,
  pub command: String,
  /// When it asked for the turn, and when the turn came, in milliseconds.
  pub asked: i64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub since: Option<i64>,
  pub pid: i64,
  /// The machine's mark for the process it stands on; an entry an earlier testbed stood carries none
  /// (docs/testbed.md, 「A holder that dies lets go」).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub process_start: Option<String>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub front: bool,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub next: bool,
  /// It stands in the short commands' line.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub short: bool,
  /// It was taken for short, ran past its time and holds a seat of the line for those.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub over: bool,
  /// The bytes of memory its command is expected to take, where its runs have been measured.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub expected_bytes: Option<u64>,
  /// When it was really asked, where it stands in line as of an earlier moment.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub came: Option<i64>,
  /// Why it waits, as its last look found; none once its turn came, and before it first looked.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub why: Option<WaitReason>,
  /// Why each place off this machine took no run as it was last looked at, where it waits for one.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub places: Vec<PlaceWait>,
  /// Why it runs here, under a placement order leaving this machine out.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub stays: Option<StaysKind>,
}

/// A place off this machine a run waits for, by the label the lines name it by, and why it took none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaceWait {
  pub place: String,
  #[serde(flatten)]
  pub why: PlaceReason,
}

/// Why a place off this machine took no run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum PlaceReason {
  /// Every seat of it is held or waited for, or it lacks the memory for one more.
  Full,
  /// It takes no run for its load.
  Loaded,
  Unreached,
  /// A disk of it is below the free floor.
  DiskLow,
  Lacking {
    programs: Vec<String>,
  },
  /// No run is sent there before this moment, in milliseconds.
  Resting {
    until_ms: i64,
  },
  /// This run is not sent there.
  Unsendable {
    why: String,
  },
}

impl PlaceReason {
  /// The reason as the lines say it.
  pub fn words(&self) -> String {
    let words = &LANES.placed;

    match self {
      Self::Full => words.why_full.clone(),
      Self::Loaded => words.why_loaded.clone(),
      Self::Unreached => words.why_unreached.clone(),
      Self::DiskLow => words.why_disk_low.clone(),
      Self::Lacking { programs } => fill_marks(&words.why_lacking, &[("programs", &programs.join(", "))]),
      Self::Resting { .. } => words.why_resting.clone(),
      Self::Unsendable { why } => fill_marks(&words.why_unsendable, &[("why", why)]),
    }
  }
}

/// A run's place in the line of those waiting for a seat off this machine, which holds no seat here and is left
/// when dropped. A line that cannot be written keeps nobody from waiting.
pub struct AwayWait {
  ticket: Option<PathBuf>,
  entry: Mutex<TurnEntry>,
}

impl AwayWait {
  /// Stands the run of `command` from `checkout` in the lane's line, as waiting since `asked`.
  pub fn stand(env: &Env, lane: Lane, checkout: &str, command: &str, asked: i64) -> Self {
    let (front, next) = (stands_at_front(env), stands_next(env));
    let mark = own_process_mark();
    let stood = if front || next || mark.is_none() {
      asked
    } else {
      crate::ahead::moment(env, checkout, asked, asked)
    };
    let entry = TurnEntry {
      scope: scope_of(env),
      checkout: checkout.to_owned(),
      command: command.to_owned(),
      asked: stood,
      came: (stood != asked).then_some(asked),
      pid: i64::from(std::process::id()),
      process_start: mark,
      front,
      next,
      ..TurnEntry::default()
    };
    let rank = match (front, next) {
      (true, _) => Rank::Front,
      (_, true) => Rank::Next,
      _ => Rank::Ordinary,
    };
    let ticket = serde_json::to_string(&entry)
      .ok()
      .and_then(|words| stand_apart(&away_lock_path(env, lane), rank, stood, &words));

    Self {
      ticket,
      entry: Mutex::new(entry),
    }
  }

  /// Keeps `why` as the last reason `place` took no run.
  pub fn note(&self, place: &str, why: PlaceReason) {
    let mut entry = self.entry.lock().unwrap_or_else(PoisonError::into_inner);

    match entry.places.iter_mut().find(|kept| kept.place == place) {
      Some(kept) if kept.why == why => return,
      Some(kept) => kept.why = why,
      None => entry.places.push(PlaceWait {
        place: place.to_owned(),
        why,
      }),
    }

    if let (Some(ticket), Ok(words)) = (&self.ticket, serde_json::to_string(&*entry)) {
      reword_ticket(ticket, &words);
    }
  }
}

impl Drop for AwayWait {
  fn drop(&mut self) {
    if let Some(ticket) = &self.ticket {
      let _ = std::fs::remove_file(ticket);
    }
  }
}

impl TurnEntry {
  /// Where it stands, in a few words: its caller's scope, its checkout and its command.
  pub fn words(&self) -> String {
    let parts: Vec<&str> = [self.scope.as_deref().unwrap_or(""), &self.checkout, &self.command]
      .into_iter()
      .filter(|part| !part.is_empty())
      .collect();

    if parts.is_empty() {
      fill_marks(&LANES.entry.pid, &[("pid", &self.pid.to_string())])
    } else {
      parts.join(&LANES.entry.joiner)
    }
  }
}

/// How many of a lane's seats a turn runs in, and how many the lane has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seats {
  pub held: usize,
  pub of: usize,
}

impl Seats {
  /// The share of the lane's whole width a command in these seats runs on: the width divided by the seats
  /// for each one held, never less than one, and the whole width for every seat.
  pub fn width(self, lane_width: usize) -> usize {
    if self.held >= self.of {
      return lane_width;
    }

    (lane_width * self.held / self.of.max(1)).max(1)
  }
}

/// A lane's line as it stands: who holds each seat held, in the seats' order, the deployment's seat last, and
/// who waits behind them in order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct TestbedQueue {
  pub holders: Vec<TurnEntry>,
  pub waiting: Vec<TurnEntry>,
}

impl TestbedQueue {
  /// The first seat's holder held, or none where no seat is.
  pub fn holder(&self) -> Option<&TurnEntry> {
    self.holders.first()
  }
}

// Who holds a lane's seats, as a waiter says it: each holder as an entry names it, once however many seats it
// holds, or nobody.
fn holders_words(holders: &[TurnEntry], nobody: &str) -> String {
  if holders.is_empty() {
    return nobody.to_owned();
  }

  let mut who: Vec<String> = Vec::new();

  for (at, holder) in holders.iter().enumerate() {
    if holders[..at].iter().all(|earlier| earlier.pid != holder.pid) {
      who.push(holder.words());
    }
  }

  fill_marks(&LANES.waiting.held_by, &[("who", &who.join(&LANES.waiting.between))])
}

// The record a holder wrote beside its seat: its holder, where the process it names still stands. One
// whose process is gone is nobody's, and is taken away.
pub(crate) fn read_holder_record(path: &Path) -> Option<TurnEntry> {
  let record = holder_record_path(path);
  let entry: TurnEntry = serde_json::from_str(&std::fs::read_to_string(&record).ok()?).ok()?;

  if process_named(entry.pid, entry.process_start.as_deref(), entry.asked) {
    return Some(entry);
  }

  let _ = std::fs::remove_file(&record);
  None
}

/// One lane's line read now, from its first seat's lock: every seat that stands. A holder record whose
/// process is gone is nobody's.
pub fn read_queue(path: &Path) -> TestbedQueue {
  let holders: Vec<TurnEntry> =
    standing_seats(path).iter().filter_map(|seat| read_holder_record(seat)).collect();
  let waiting = queue_tickets(path)
    .into_iter()
    .map(|ticket| {
      // A ticket stood by a taker outside the testbed names itself in words, or not at all.
      let mut entry = serde_json::from_str::<TurnEntry>(&ticket.holder).unwrap_or_else(|_| TurnEntry {
        command: ticket.holder.clone(),
        ..TurnEntry::default()
      });

      entry.pid = ticket.pid;
      entry.front = ticket.front;
      entry.next = ticket.next;
      entry
    })
    .filter(|entry| holders.iter().all(|holder| holder.pid != entry.pid))
    .collect();

  TestbedQueue { holders, waiting }
}

/// A lane as its readers see it: its own line and those waiting for a seat off this machine, and for the wide lane the holders and waiters of the own
/// binary's builds and of the short commands after its own, those past their time last.
pub fn read_lane(env: &Env, lane: Lane) -> TestbedQueue {
  let mut queue = read_queue(&lock_path(env, lane));

  if lane == Lane::Wide {
    let own = read_queue(&own_lock_path(env));

    queue.holders.extend(own.holders);
    queue.waiting.extend(own.waiting);

    let short = read_queue(&short_lock_path(env));

    queue.holders.extend(short.holders);
    queue.waiting.extend(short.waiting);
    // Read after the short line, so a command moving between the two is never missed.
    queue.holders.extend(read_queue(&over_lock_path(env)).holders);
  }

  queue.waiting.extend(read_queue(&away_lock_path(env, lane)).waiting);

  queue
}

// Whether the caller named in `BMO_TESTBED_HELD` holds a seat of a line other than the lane `asked`: the other
// lane's, a short command's, or an own binary build's.
fn held_in_another_lane(asked: Lane, env: &Env) -> bool {
  Lane::ALL
    .into_iter()
    .filter(|lane| *lane != asked)
    .map(|lane| lock_path(env, lane))
    .chain([short_lock_path(env), over_lock_path(env), own_lock_path(env)])
    .any(|path| seats_held_by_caller(&standing_seats(&path), env) > 0)
}

// How many of these seats the caller named in `BMO_TESTBED_HELD` holds.
fn seats_held_by_caller(seats: &[PathBuf], env: &Env) -> usize {
  let Some(held) = env.get(HELD_VARIABLE).and_then(|pid| leading_number(pid)) else {
    return 0;
  };

  seats
    .iter()
    .filter(|seat| read_holder_record(seat).is_some_and(|record| record.pid == held))
    .count()
}

/// The variable naming the caller's opaque scope.
pub const SCOPE_VARIABLE: &str = "BMO_TESTBED_SCOPE";

/// The caller's scope, as the environment names it.
pub fn scope_of(env: &Env) -> Option<String> {
  named(env, SCOPE_VARIABLE).map(str::to_owned)
}

/// The harness a command runs for, by its harness process.
pub fn harness_pid(env: &Env) -> Option<i64> {
  env.get("CLAUDE_PID").and_then(|pid| leading_number(pid)).filter(|pid| *pid > 0)
}

/// Whether a caller stands at the front: one the environment stands there, and no harness's.
pub fn stands_at_front(env: &Env) -> bool {
  env.get(FRONT_VARIABLE).is_some_and(|value| value == "1") && harness_pid(env).is_none()
}

/// Whether a caller stands next: one the environment stands there, a harness's among them, and not at the front.
pub fn stands_next(env: &Env) -> bool {
  env.get(NEXT_VARIABLE).is_some_and(|value| value == "1") && !stands_at_front(env)
}

/// A turn asked for.
pub struct TurnAsk<'a> {
  /// The command, as the line names it.
  pub command: String,
  /// The words the turn runs and the folder they run in, where their test files may show them to be short.
  pub invocation: Option<Invocation>,
  pub lane: Lane,
  pub say: &'a dyn Fn(&str),
  /// The lock, for a test; the lane's own otherwise.
  pub path: Option<PathBuf>,
  pub env: Env,
  /// The directory the command runs in, which the line names.
  pub checkout: String,
  /// How often the line is looked at while waiting, and how often the waiter says where it stands.
  pub poll: Option<Duration>,
  pub notice_seconds: Option<f64>,
}

/// The side a run waiting both on this machine and on others runs on: here, or the machine at its place in
/// the placement's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
  Here,
  There(usize),
}

/// What keeps a run on a machine the placement order leaves out: what a run says as it stays and what `status`
/// lists (docs/boundary.md, 「`status`」).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StaysKind {
  AbsolutePath,
  LocalNeed,
  IgnoredFolder,
  ResultFiles,
  TestConsole,
  DeployStep,
  OwnSteps,
  Caller,
  NoPlace,
}

impl StaysKind {
  pub const ALL: [Self; 9] = [
    Self::AbsolutePath,
    Self::LocalNeed,
    Self::IgnoredFolder,
    Self::ResultFiles,
    Self::TestConsole,
    Self::DeployStep,
    Self::OwnSteps,
    Self::Caller,
    Self::NoPlace,
  ];

  pub fn words(self) -> &'static str {
    let said = &LANES.stays;

    match self {
      Self::AbsolutePath => &said.absolute_path,
      Self::LocalNeed => &said.local_need,
      Self::IgnoredFolder => &said.ignored_folder,
      Self::ResultFiles => &said.result_files,
      Self::TestConsole => &said.test_console,
      Self::DeployStep => &said.deploy_step,
      Self::OwnSteps => &said.own_steps,
      Self::Caller => &said.caller,
      Self::NoPlace => &said.no_place,
    }
  }
}

/// Which side such a run runs on, settled once for all, and why a run kept here stays.
#[derive(Clone, Debug, Default)]
pub struct Race(Arc<OnceLock<(Side, Instant)>>, Option<StaysKind>);

impl Race {
  /// The race of a run that stays here for `why`.
  pub fn kept(why: StaysKind) -> Self {
    Self(Arc::default(), Some(why))
  }

  pub fn stays(&self) -> Option<StaysKind> {
    self.1
  }

  /// Settles the run for `side` where nothing has yet; whether the caller has it. There is had by the one call
  /// that settled it, since each call there starts a run; here by every call once settled here.
  pub fn claim(&self, side: Side) -> bool {
    self.0.set((side, Instant::now())).is_ok() || side == Side::Here && self.side() == Some(Side::Here)
  }

  pub fn side(&self) -> Option<Side> {
    self.0.get().map(|(side, _)| *side)
  }

  /// When the run was settled for a side.
  pub fn settled_at(&self) -> Option<Instant> {
    self.0.get().map(|(_, at)| *at)
  }
}

/// A turn asked for: had, had already by a caller in its seats, not had within the wait, or given up to the
/// other side of its race.
pub enum TestbedTurn {
  Inside {
    seats: Seats,
  },
  Own {
    waited_seconds: f64,
    held: Holding,
  },
  Queued {
    waited_seconds: f64,
    ahead: usize,
    holders: Vec<TurnEntry>,
  },
  Moved {
    waited_seconds: f64,
  },
}

impl TestbedTurn {
  /// The record this turn's run is kept in, where it is kept: told of a build from nothing, or of a failure of
  /// the machine's.
  pub fn timing(&self) -> Option<&Timing> {
    match self {
      Self::Own { held, .. } => held.timing.as_deref(),
      Self::Inside { .. } | Self::Queued { .. } | Self::Moved { .. } => None,
    }
  }
}

/// A lane's seats held by this process, let go when dropped: the watch on its harness stopped, their records
/// taken away, the turn's wait and run kept, and the seats let go.
pub struct Holding {
  seats: Seats,
  // Both dropped before the seats, so the turn and its peak are kept before the next taker asks.
  timing: Option<Box<Timing>>,
  _place: Option<Chain>,
  measuring: Measuring,
  seat: Seat,
  watching: Option<Arc<AtomicBool>>,
  // Waited for after the seats are let go, so a telling under way holds no seat.
  _telling: Telling,
}

impl Drop for Holding {
  fn drop(&mut self) {
    if let Some(watching) = &self.watching {
      watching.store(false, Ordering::Relaxed);
    }

    self.seat.forget();
  }
}

impl TestbedTurn {
  /// Whether the caller may run its command: inside a turn or holding its own.
  pub fn had(&self) -> bool {
    !matches!(self, Self::Queued { .. } | Self::Moved { .. })
  }

  pub fn waited_seconds(&self) -> f64 {
    match self {
      Self::Inside { .. } => 0.0,
      Self::Own { waited_seconds, .. }
      | Self::Queued { waited_seconds, .. }
      | Self::Moved { waited_seconds } => *waited_seconds,
    }
  }

  /// The share of the lane's whole width a command run under this turn is handed: its seats' share, inside a
  /// caller's turn its caller's, and the whole width for a turn not had.
  pub fn width(&self, lane_width: usize) -> usize {
    match self {
      Self::Inside { seats } => seats.width(lane_width),
      Self::Own { held, .. } => held.seats.width(lane_width),
      Self::Queued { .. } | Self::Moved { .. } => lane_width,
    }
  }

  /// The largest the command held, as far as it was seen; none inside a caller's turn.
  pub fn peak_bytes(&self) -> Option<u64> {
    match self {
      Self::Own { held, .. } => held.measuring.peak(),
      _ => None,
    }
  }

  /// What the command's tests have taken until now, as far as they were seen; none inside a caller's turn.
  pub fn tests_took(&self) -> Option<TestsTook> {
    match self {
      Self::Own { held, .. } => held.measuring.tests_took(),
      _ => None,
    }
  }

  /// The variable a command started under this turn is handed, so it runs inside it.
  pub fn held_variable(&self) -> Option<(&'static str, String)> {
    matches!(self, Self::Own { .. }).then(|| (HELD_VARIABLE, std::process::id().to_string()))
  }

  /// What a caller says once its turn is settled.
  pub fn words(&self) -> String {
    let said = &LANES.settled;
    let waited = self.waited_seconds().round().to_string();

    match self {
      Self::Inside { .. } => said.inside.clone(),
      Self::Own { .. } => fill_marks(&said.own, &[("seconds", &waited)]),
      Self::Moved { .. } => fill_marks(&said.moved, &[("seconds", &waited)]),
      Self::Queued { ahead, holders, .. } => {
        let holder = holders_words(holders, &said.nobody);

        fill_marks(
          &said.queued,
          &[("seconds", &waited), ("ahead", &ahead.to_string()), ("holder", &holder)],
        )
      }
    }
  }
}

// Every process under one, read from the kernel's own children lists, nearest first.
pub(crate) fn descendants_of(pid: i64) -> Vec<i64> {
  descendants_short_of(pid, &BTreeSet::new())
}

/// The processes `descendants_of` reads, each one in `apart` left out with everything under it.
pub(crate) fn descendants_short_of(pid: i64, apart: &BTreeSet<i64>) -> Vec<i64> {
  let mut found: Vec<i64> = Vec::new();
  let mut next = vec![pid];

  while let Some(parent) = next.pop() {
    let Ok(tasks) = std::fs::read_dir(format!("/proc/{parent}/task")) else { continue };

    for task in tasks.flatten() {
      let Ok(children) = std::fs::read_to_string(task.path().join("children")) else {
        continue;
      };

      for child in children.split_whitespace().filter_map(|word| word.parse::<i64>().ok()) {
        if !apart.contains(&child) && !found.contains(&child) {
          found.push(child);
          next.push(child);
        }
      }
    }
  }

  found
}

pub(crate) fn signal(pids: &[i64], signal: i32) {
  for pid in pids {
    // SAFETY: a signal to a process of this holder's own tree.
    unsafe { libc::kill(*pid as i32, signal) };
  }
}

/// The watch on a harness holding a turn or a line: once the harness's process is gone, this process and
/// everything under it are killed at once, since nobody is left to read what they would answer, and what it
/// held goes with them. Answers the switch that stops the watch.
pub fn watch_harness(job: i64) -> Arc<AtomicBool> {
  let watching = Arc::new(AtomicBool::new(true));
  let still = Arc::clone(&watching);

  std::thread::spawn(move || {
    while still.load(Ordering::Relaxed) {
      if !process_alive(job) {
        let me = i64::from(std::process::id());
        signal(&descendants_of(me), libc::SIGKILL);
        std::process::exit(i32::from(NOT_RUN_EXIT_CODE));
      }

      std::thread::sleep(Duration::from_secs(LANES.numbers.watch_seconds));
    }
  });

  watching
}

// Bytes as the lines that name memory say them.
pub(crate) fn gigabytes(bytes: u64) -> String {
  format!("{:.1}", bytes as f64 / (1u64 << 30) as f64)
}

// What the gate's verdict adds to a waiter's line: the memory it waits for, or nothing.
fn memory_words(verdict: Verdict) -> String {
  match verdict {
    Verdict::Start | Verdict::Yield | Verdict::Full => String::new(),
    Verdict::Thrashing { percent } => {
      fill_marks(&LANES.waiting.thrashing, &[("percent", &format!("{percent:.1}"))])
    }
    Verdict::Short {
      available,
      remaining,
      needed,
    } => fill_marks(
      &LANES.waiting.short,
      &[
        ("available", &gigabytes(available)),
        ("remaining", &gigabytes(remaining)),
        ("needed", &gigabytes(needed)),
      ],
    ),
  }
}

fn waiting_line(ask: &TurnAsk<'_>, lane: &str, queue: &TestbedQueue, waited: f64) -> String {
  let me = i64::from(std::process::id());
  let ahead = queue.waiting.iter().position(|entry| entry.pid == me).unwrap_or(queue.waiting.len());
  let holder = holders_words(&queue.holders, &LANES.waiting.nobody);

  fill_marks(
    &LANES.waiting.line,
    &[
      ("command", &ask.command),
      ("lane", lane),
      ("seconds", &waited.round().to_string()),
      ("ahead", &ahead.to_string()),
      ("holder", &holder),
    ],
  )
}

/// Each holder of `seats` that has held its seat `hold_ms` or longer ended, the processes below it with it
/// (docs/testbed.md, 「This machine's lane settings」): a run whose caller is long gone, or whose command hangs where
/// silence does not reach it, lets the line go on. The ending is said on the error stream, naming the holder.
pub fn end_overdue_holders(seats: &[PathBuf], hold_ms: i64) {
  let now = now_ms();

  for seat in seats {
    let Some(entry) = read_holder_record(seat) else { continue };
    let Some(since) = entry.since.filter(|since| now - since >= hold_ms) else { continue };

    eprintln!(
      "{}",
      fill_marks(
        &LANES.waiting.overdue,
        &[
          ("holder", &entry.words()),
          ("minutes", &((now - since) / 60_000).to_string()),
          ("allowed", &(hold_ms / 60_000).to_string()),
        ],
      )
    );
    crate::process::end_tree(entry.pid);
  }
}

/// A lane's turn: at once inside a caller's, a seat of any line counting, in line otherwise for as long as the
/// line takes, and not had only where the harness the caller runs for is gone while it waits. Every caller takes
/// one seat, a short command one of the short commands'; one at the front takes the lane's deployment's seat
/// first, and else the next of the lane's seats that frees, ahead of everyone.
pub fn take_turn(ask: &TurnAsk<'_>) -> TestbedTurn {
  take_turn_until(ask, &Stop::default())
}

/// The turn `take_turn` takes, given up once `stop` is raised while it is waited for: the waiter leaves the
/// line and the turn is not had.
pub fn take_turn_until(ask: &TurnAsk<'_>, stop: &Stop) -> TestbedTurn {
  turn_until(ask, stop, ask.path.is_none(), &Race::default())
}

/// The turn `take_turn_until` takes, for a run also waiting on another machine: a seat had here settles
/// `race` for here, and once it is settled for there the waiter leaves the line with `Moved`.
pub fn take_turn_moving(ask: &TurnAsk<'_>, stop: &Stop, race: &Race) -> TestbedTurn {
  turn_until(ask, stop, ask.path.is_none(), race)
}

/// The turn `take_turn` takes, always in the lane asked for: for a turn kept while other commands run inside
/// it, whose own kept runs say nothing of theirs.
pub fn take_lane_turn(ask: &TurnAsk<'_>) -> TestbedTurn {
  turn_until(ask, &Stop::default(), false, &Race::default())
}

// When a turn arrived, and as of when it stands in line.
struct Stood {
  arrived: i64,
  asked: i64,
  // What the checkout's kept place goes on from, which no head start moves.
  kept: i64,
  ran_before: f64,
}

impl Stood {
  // Only an ordinary taker with a process mark stands as of another moment than it arrived: a ticket older
  // than its process reads as a gone one's without the mark.
  fn of(ask: &TurnAsk<'_>, places: Option<&Places>, marked: bool, ordinary: bool) -> Self {
    // Read after the key and the place, which ask git, so the moment arrived is the moment the ticket is stood.
    let arrived = now_ms();
    let inherited = places
      .filter(|_| marked && ask.invocation.as_ref().is_some_and(narrows_tests))
      .and_then(|places| places.take(arrived));
    let kept = inherited.map_or(arrived, |place| place.stood);
    let asked = if ordinary && marked {
      crate::ahead::moment(&ask.env, &ask.checkout, arrived, kept)
    } else {
      kept
    };

    Self {
      arrived,
      asked,
      kept,
      ran_before: inherited.map_or(0.0, |place| place.ran_seconds),
    }
  }

  // The moment the ticket is stood as, where that is not the one it arrived at.
  fn moved(&self) -> Option<i64> {
    (self.asked != self.arrived).then_some(self.asked)
  }
}

// The line a turn stands in.
struct TurnLine {
  path: PathBuf,
  seats: Vec<PathBuf>,
  deployment_seat: Option<PathBuf>,
  // The lane asked for, whose number of seats is followed while waited for.
  asked: bool,
}

impl TurnLine {
  fn of(env: &Env, path: PathBuf, seats: usize, short: bool, own_build: bool) -> Self {
    let fixed = |path: PathBuf, seats: usize| Self {
      seats: seat_paths(&path, seats),
      path,
      deployment_seat: None,
      asked: false,
    };

    if short {
      fixed(short_lock_path(env), LANES.short_runs.seats)
    } else if own_build {
      fixed(own_lock_path(env), LANES.own_builds.seats)
    } else {
      Self {
        seats: seat_paths(&path, seats),
        deployment_seat: Some(front_seat_path(&path)),
        path,
        asked: true,
      }
    }
  }
}

fn turn_until(ask: &TurnAsk<'_>, stop: &Stop, may_be_short: bool, race: &Race) -> TestbedTurn {
  let env = &ask.env;
  let path = ask.path.clone().unwrap_or_else(|| lock_path(env, ask.lane));
  // One for every line: beside the wide lane's lock, or the lock the turn was handed.
  let gate = beside(&ask.path.clone().unwrap_or_else(|| lock_path(env, Lane::Wide)), "-gate.lock");
  let asked_seats = || ask.lane.seats(env);
  // Every seat standing, so one past a number since lowered still counts as its caller's.
  let mut inside = seats_held_by_caller(&standing_seats(&path), env);

  // A seat of the other lane counts as one of this lane's, or the two commands would wait on each other. A turn
  // handed a lock of its own knows that lock alone.
  if inside == 0 && ask.path.is_none() && held_in_another_lane(ask.lane, env) {
    inside = 1;
  }

  if inside > 0 {
    if !race.claim(Side::Here) {
      return TestbedTurn::Moved {
        waited_seconds: 0.0,
      };
    }

    return TestbedTurn::Inside {
      seats: Seats {
        held: inside,
        of: asked_seats(),
      },
    };
  }

  let job = harness_pid(env);
  // A run tied to a `placed` that is gone has nobody left to tell it to go or to read what it answers.
  let tied = env.get(TIED_VARIABLE).and_then(|words| TiedMark::read(words));
  let abandoned =
    || job.is_some_and(|job| !process_alive(job)) || tied.as_ref().is_some_and(TiedMark::gone);
  let front = stands_at_front(env);
  let next = stands_next(env);
  let notice = ask.notice_seconds.unwrap_or(LANES.numbers.notice_seconds as f64);
  let me = i64::from(std::process::id());
  let key = CommandKey::of(env, &ask.checkout, &ask.command);
  // A turn handed a lock of its own knows that lock alone, so it has no line of its own to stand in.
  let own_build = ask.path.is_none() && !front && ask.invocation.as_ref().is_some_and(|one| one.own_build);
  let may_be_short = may_be_short && !front && !own_build;
  let invocation = ask.invocation.as_ref().filter(|_| may_be_short);
  let expected = key.as_ref().map(|key| expectation(env, ask.lane, key, &ask.command, invocation));
  let short = may_be_short && expected.is_some_and(|expected| expected.short);
  // Read before the wait, while the files it names still stand as they were judged.
  let leave = expected.map_or(0, |expected| expected.leave_seconds);
  let line = TurnLine::of(env, path, asked_seats(), short, own_build);
  // A deployment's turn, a close's and one held for others neither keep a place nor take one.
  let places = (may_be_short && !next).then(|| Places::of(env, &ask.checkout)).flatten();
  let mark = own_process_mark();
  // Every wait and notice is counted from the arrival.
  let stood = Stood::of(ask, places.as_ref(), mark.is_some(), !front && !next);
  let arrived = stood.arrived;
  let entry = TurnEntry {
    scope: scope_of(env),
    checkout: ask.checkout.clone(),
    command: ask.command.clone(),
    asked: stood.asked,
    pid: me,
    process_start: mark,
    front,
    next,
    short,
    expected_bytes: expected.and_then(|expected| expected.expected_bytes),
    came: stood.moved().map(|_| arrived),
    stays: race.stays(),
    ..TurnEntry::default()
  };
  // The wait goes on until the turn comes; only a gone harness or a gone `placed` ends it, since nobody is left
  // to run what it waits for. The notice says where the waiter stands now and again, and each time it is said a
  // holder that has kept its seat past what this machine's lane settings allow is ended, so no run long gone
  // keeps the line.
  let hold = crate::lane_settings::LaneSettings::named(env).hold_ms();
  // What the gate last answered; it is asked only where a seat is free and nobody ahead keeps this waiter back.
  let verdict = Cell::new(Verdict::default());
  let caller = Caller {
    env,
    lane: ask.lane,
    path: ask.path.as_deref(),
    entry: &entry,
    own_build,
  };
  let stall = data_root_of(env).ok().map(|root| Stall::of(&root));
  let telling = Cell::new(Telling::default());
  let spare = || {
    verdict.set(caller.verdict());

    if matches!(verdict.get(), Verdict::Short { .. } | Verdict::Thrashing { .. })
      && let Some(stall) = &stall
      && let Some(since) = stall.looked(now_ms())
    {
      let waiting_in = match &ask.path {
        Some(path) => vec![path.clone()],
        None => lines(env).into_iter().map(|line| line.path).collect(),
      };

      telling.set(stall.tell(env, since, verdict.get(), waiting_in));
    }

    match verdict.get() {
      Verdict::Start => Spare::Start,
      Verdict::Yield | Verdict::Full | Verdict::Thrashing { .. } => Spare::Wait,
      Verdict::Short { .. } => Spare::Short,
    }
  };
  // The ticket is written again where the kind of its reason changes, and once a notice for its numbers.
  let due = Cell::new(false);
  let told = Cell::new(None::<WaitReason>);
  let looked = |look: Look| {
    let why = match look {
      Look::Behind => WaitReason::Behind,
      Look::Full => WaitReason::Full,
      Look::Refused => WaitReason::of(verdict.get()),
    };
    let same_kind = told.get().is_some_and(|told| discriminant(&told) == discriminant(&why));

    if same_kind && !due.get() {
      return None;
    }

    due.set(false);
    told.set(Some(why));
    serde_json::to_string(&TurnEntry {
      why: Some(why),
      ..entry.clone()
    })
    .ok()
  };
  // One already gone when the turn is asked for is seen at once, not a notice later.
  let first_wait = if abandoned() { 0.0 } else { notice };
  let look_ms = Stop::look_every().as_millis() as i64;
  let mut next_notice = arrived + (first_wait * 1000.0) as i64;
  let mut wait_on = |_: Option<&str>| -> Option<i64> {
    let now = now_ms();

    let moved = matches!(race.side(), Some(Side::There(_)));

    if moved || stop.raised() || abandoned() {
      return None;
    }

    if now < next_notice {
      return Some(next_notice.min(now + look_ms));
    }

    // Whatever the machine's lane settings, since a run long gone may stand in a seat.
    if let Ok(root) = data_root_of(env) {
      leftovers::sweep(&root, &Ending::default());
    }

    if let Some(hold) = hold {
      end_overdue_holders(&lane_seats(&line.path), hold);

      // A command that ran past a short one's time keeps a wide waiter out as a wide holder does.
      if !short && !own_build && ask.lane == Lane::Wide && ask.path.is_none() {
        end_overdue_holders(&seat_paths(&over_lock_path(env), LANES.short_runs.over_seats), hold);
      }
    }

    let lane = if short {
      &LANES.lanes.short
    } else if own_build {
      &LANES.lanes.own
    } else {
      ask.lane.words()
    };
    let said = waiting_line(ask, lane, &read_queue(&line.path), (now - arrived) as f64 / 1000.0);

    // A seat taken up meanwhile leaves the last answer behind, so each notice starts it anew.
    (ask.say)(&(said + &memory_words(verdict.take())));

    due.set(true);
    next_notice = now + (notice * 1000.0) as i64;

    Some(next_notice.min(now + look_ms))
  };
  let held = take_seats(
    &line.seats,
    first_wait.min(Stop::look_every().as_secs_f64()),
    SeatWait {
      lock: LockWait {
        holder: serde_json::to_string(&entry).unwrap_or_default(),
        wait_on: Some(&mut wait_on),
        rank: if front {
          Rank::Front
        } else if next {
          Rank::Next
        } else {
          Rank::Ordinary
        },
        poll: ask.poll,
        // A front or next ticket stands as of now, whatever place its checkout kept.
        stood: stood.moved().filter(|_| !front && !next),
        ..LockWait::default()
      },
      seats: line.asked.then_some(&asked_seats),
      deployment_seat: line.deployment_seat.as_deref(),
      front,
      spare: &spare,
      looked: Some(&looked),
      gate: (!front).then_some(gate.as_path()),
    },
  );
  let waited_seconds = (now_ms() - arrived) as f64 / 1000.0;

  // A seat that freed as the stop was raised is let go at once.
  let taken = held.filter(|_| !stop.raised());

  // Settled for here on every way out, a wait given up too, so the other side cannot start it later; a seat
  // taken for a run already gone there is let go.
  if !race.claim(Side::Here) {
    return TestbedTurn::Moved { waited_seconds };
  }

  let Some(taken) = taken else {
    let queue = read_queue(&line.path);

    return TestbedTurn::Queued {
      waited_seconds,
      ahead: queue.waiting.len(),
      holders: queue.holders,
    };
  };

  // The share of the width is that of the number standing as the seat is taken.
  let of = asked_seats();

  // A short command and an own build start while the bigger ones may still stand still for memory.
  if let Some(stall) = stall.as_ref().filter(|_| !front && !short && !own_build) {
    stall.ended();
  }

  let record = TurnEntry {
    since: Some(now_ms()),
    ..entry
  };
  let path = taken.seat().to_path_buf();
  let _ = std::fs::write(holder_record_path(&path), serde_json::to_string(&record).unwrap_or_default());

  let go = env.get(GO_VARIABLE).map(String::as_str);

  // A run on a placed machine says its turn came, which the machine that placed it reads off its output.
  if named(env, PLACED_VARIABLE).is_some() && go != Some("") {
    eprintln!("{}", LANES.placed.turn_came);
  }

  if let Some(go) = go.filter(|go| !go.is_empty())
    && !go_given(Path::new(go), stop, &abandoned)
  {
    let _ = std::fs::remove_file(holder_record_path(&path));

    return TestbedTurn::Queued {
      waited_seconds,
      ahead: 0,
      holders: Vec::new(),
    };
  }

  // A short command's seat may move to the over line, so its ticket is left as it was taken.
  let records = key.as_ref().map(|key| Records {
    whole: PeakRecord::keyed(key),
    tests: PeakRecord::keyed_tests(key),
    lowered: (!short).then(|| taken.ticket().to_path_buf()),
    lines: match &ask.path {
      Some(path) => vec![path.clone()],
      None => lines(env).into_iter().map(|line| line.path).collect(),
    },
  });

  TestbedTurn::Own {
    waited_seconds,
    held: Holding {
      seats: Seats { held: 1, of },
      timing: key
        .as_ref()
        .map(|key| Box::new(Timing::start(TurnRuns::keyed(key), waited_seconds, short, &ask.checkout))),
      _place: places.map(|places| Chain::start(places, stood.kept, stood.ran_before)),
      measuring: Measuring::start(records),
      seat: if short {
        let limit = env
          .get(OVERRUN_VARIABLE)
          .and_then(|given| leading_number(given))
          .map_or(leave, |given| given.max(0).unsigned_abs());

        Seat::watched(taken, env.clone(), record, Duration::from_secs(limit))
      } else {
        Seat::kept(taken)
      },
      watching: job.map(watch_harness),
      _telling: telling.take(),
    },
  }
}

// Waits, the seat held, for the file standing once the caller says go; false where nobody is left to run it.
fn go_given(go: &Path, stop: &Stop, abandoned: &dyn Fn() -> bool) -> bool {
  loop {
    // Asked before the file, which a `placed` that died may have left standing.
    if stop.raised() || abandoned() {
      return false;
    }

    if go.exists() {
      return true;
    }

    std::thread::sleep(Stop::look_every());
  }
}

/// A command's wait and run written into the file the environment names, with the placed machine it ran on,
/// none for this one; nothing where it names no file.
pub fn record_turn_times(
  env: &Env,
  command: &str,
  lane: Lane,
  waited_seconds: f64,
  ran_seconds: f64,
  machine: Option<&str>,
) {
  let Some(file) = named(env, TURN_TIMES_VARIABLE) else { return };
  let mut line = serde_json::json!({
    "command": command,
    "lane": match lane { Lane::Wide => "wide", Lane::Narrow => "narrow" },
    "waitedSeconds": waited_seconds,
    "ranSeconds": ran_seconds,
    "at": now_ms(),
  });

  if let Some(machine) = machine {
    line["machine"] = machine.into();
  }

  // What the file says is for whoever reads the run; a command never fails over it.
  let _ = std::fs::OpenOptions::new()
    .append(true)
    .create(true)
    .open(file)
    .and_then(|mut out| std::io::Write::write_all(&mut out, format!("{line}\n").as_bytes()));
}

/// One heavy command's wait for its turn and its run, as a turn taken under `BMO_TESTBED_TIMES` writes it.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnTimes {
  pub command: String,
  pub lane: Lane,
  pub waited_seconds: f64,
  pub ran_seconds: f64,
  /// When it ended, in milliseconds.
  pub at: i64,
  /// The placed machine it ran on; none for this one.
  pub machine: Option<String>,
}

/// Every wait and run the file holds, in the order written; a line that does not read is passed over.
pub fn read_turn_times(file: &Path) -> Vec<TurnTimes> {
  std::fs::read_to_string(file)
    .unwrap_or_default()
    .lines()
    .filter_map(|line| {
      let one: serde_json::Value = serde_json::from_str(line).ok()?;

      Some(TurnTimes {
        command: one["command"].as_str()?.to_owned(),
        lane: if one["lane"] == "narrow" { Lane::Narrow } else { Lane::Wide },
        waited_seconds: one["waitedSeconds"].as_f64()?,
        ran_seconds: one["ranSeconds"].as_f64()?,
        at: one["at"].as_f64()? as i64,
        machine: one["machine"].as_str().map(str::to_owned),
      })
    })
    .collect()
}

/// A wait and a run in words, as every step of a check says them.
pub fn times_words(waited_seconds: f64, ran_seconds: f64) -> String {
  fill_marks(
    &LANES.times.line,
    &[("waited", &waited_seconds.round().to_string()), ("ran", &format!("{ran_seconds:.1}"))],
  )
}
