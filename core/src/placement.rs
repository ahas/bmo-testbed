//! Where a heavy run goes before it asks for its turn (docs/boundary.md, 「Placement」): here, or on another
//! machine, whose output and exit code come back. The common type asks one thing of a placement; the local
//! placement, always here, is the default every caller with no other stands on. A run placed elsewhere stands
//! on this machine while it lasts, in the lane it asked for (docs/boundary.md, 「A run placed elsewhere stands
//! here too」), one file for each run beside the lane's lock.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::call_runs;
use crate::command_record::CommandKey;
use crate::main_copy::CopyLock;
use crate::memory_gate::spare_bytes;
use crate::missing::MACHINE_VARIABLE;
use crate::over_line::moved_into;
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::process::{own_process_mark, process_named};
use crate::queue::now_ms;
use crate::short_run::{Invocation, expectation};
use crate::silence::HUNG_EXIT_CODE;
use crate::stop::Stop;
use crate::turn::{
  Env, HELD_VARIABLE, Lane, NOT_RUN_EXIT_CODE, Race, StaysKind, TurnEntry, lane_seats_held, leading_number,
  lock_path, machine_threads, read_queue, scope_of, short_lock_path, stands_at_front, stands_next,
};
use crate::turn_runs::{TurnRun, TurnRuns, unbuilt};
use crate::witness::Marked;

/// The variable a deployment's or a whole run's unit is named by inside it.
pub const DEPLOY_UNIT_VARIABLE: &str = "BMO_DEPLOY_UNIT";
/// The variable the `placed` verb marks the run it starts with: a run on a placed machine, never placed again.
pub const PLACED_VARIABLE: &str = "BMO_TESTBED_PLACED";

/// The value of `PLACED_VARIABLE` in a bench of this machine whose heavy work may still move to the placed one.
pub const PLACED_HERE: &str = "here";

/// A run asked about before its turn: its words, its lane and where its caller stands.
pub struct PlaceAsk<'a> {
  /// When the run was asked for, from which a run placed elsewhere counts its wait.
  pub asked: Instant,
  pub command: &'a [String],
  /// The language the caller named to read the command, where it named one.
  pub adapter: Option<&'a str>,
  pub lane: Lane,
  /// The programs a machine needs on its `PATH` to take the run.
  pub programs: &'a [String],
  /// The directory the run was started in.
  pub cwd: PathBuf,
  pub env: &'a Env,
  /// The name the run's turn here is taken under, where its kept runs may show it to be short.
  pub turn: Option<&'a str>,
  /// The words that turn runs and the folder they run in, where their test files may show them to be short.
  pub invocation: Option<&'a Invocation>,
  /// Told the log of this machine that fills with what the run placed elsewhere writes, as it starts.
  pub begun: Option<&'a (dyn Fn(&Path) + Sync)>,
  /// The kind of Cargo build the run makes, by which a machine says whether it holds the checkout's build; none
  /// where the run is not known to make one.
  pub build: Option<&'a str>,
}

/// A change check over several checkouts asked about before its turn (docs/boundary.md, 「Placement」): the run as
/// one placed run, its checkouts' top levels in the order given, and the words that run the set elsewhere.
pub struct SetAsk<'a> {
  /// The set as one run: the words it was started with, the wide lane, where it was started.
  pub run: PlaceAsk<'a>,
  pub checkouts: &'a [PathBuf],
  /// The testbed's words, after its binary, that run the set there, handed each checkout's path from the first
  /// checkout's place there, in the order of `checkouts`.
  pub words: &'a dyn Fn(&[String]) -> Vec<String>,
  /// Told what the run elsewhere says of each checkout's steps and long tests.
  pub heard: &'a (dyn Fn(Marked) + Sync),
  /// Raised where the check has already failed: the set is then let go wherever it waits or runs, and ends as
  /// not run.
  pub stop: &'a Stop,
  /// The main copies the set reads brought up and held still until the locks given are dropped, asked for as
  /// the set is laid; none where that is refused, which the caller says.
  pub hold: &'a dyn Fn() -> Option<Vec<CopyLock>>,
}

/// The code a change check over several checkouts ends with where a placement refuses it.
pub const SET_REFUSED_EXIT_CODE: u8 = 1;

/// A run that ended elsewhere: its exit code, and its wait and run where it waited on this machine too, both
/// zero otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EndedThere {
  pub code: u8,
  pub waited_seconds: f64,
  pub ran_seconds: f64,
}

impl EndedThere {
  /// A run that ended with `code` and was not timed.
  pub fn untimed(code: u8) -> Self {
    Self {
      code,
      ..Self::default()
    }
  }
}

/// Where a run goes.
pub trait Placement {
  /// A run that takes its turn here through `here`, which stands it in this machine's line under the race it is
  /// handed, and may wait elsewhere meanwhile: how it ended there, or none where `here` ran it.
  /// `here` may be called again, with a new race, where the run came back. A placement that moves no waiting run
  /// places it as `place` does, before it stands.
  fn place_moving(&self, ask: &PlaceAsk<'_>, here: &mut dyn FnMut(&Race)) -> Option<EndedThere> {
    let ended = self.place(ask).map(EndedThere::untimed);

    if ended.is_none() {
      here(&Race::default());
    }

    ended
  }

  /// Whether a run waiting here may move elsewhere, so that its heavy work is better waited for here than sent
  /// off whole.
  fn moves(&self) -> bool {
    false
  }

  /// Whether a change check's every declared step goes apart, one naming no lane in the narrow one: asked of
  /// a placement leaving this machine out, where a step kept here would be work this machine is not to do.
  fn sends_every_step(&self) -> bool {
    false
  }

  /// Whether a change check over several checkouts is run here with its heavy steps moving, rather than placed
  /// whole.
  fn moves_set(&self) -> bool {
    false
  }

  /// Whether the paths a run's words name inside its checkout are written again for the copy it runs in, so
  /// that a run naming them means the same elsewhere.
  fn rewrites_paths(&self) -> bool {
    false
  }

  /// Whether a waiting run may be sent to GitHub Actions' runners.
  fn sends_to_runners(&self) -> bool {
    false
  }

  /// The line to write for a run that stays here as `line` says why: none from a placement that could not have
  /// sent it to another machine.
  fn stays(&self, _line: &str) -> Option<String> {
    None
  }

  /// The line of a placement that keeps every run here, whatever the run.
  fn keeps_every_run(&self) -> Option<String> {
    None
  }

  /// Whether the placement order leaves this machine out, so that a run staying here is one to tell of.
  fn leaves_here_out(&self) -> bool {
    false
  }

  /// The race a run staying here for `why` stands under, which keeps the reason only where the order leaves
  /// this machine out.
  fn kept_race(&self, why: StaysKind) -> Race {
    if self.leaves_here_out() { Race::kept(why) } else { Race::default() }
  }

  /// Told, before the run stands in this machine's line, the line saying why it stays here, and writes what
  /// `stays` answers.
  fn say_stays(&self, _why: StaysKind, line: &str) {
    if let Some(said) = self.stays(line) {
      eprintln!("{said}");
    }
  }

  /// The exit code the run ended with where it ran elsewhere, or none where it runs here.
  fn place(&self, ask: &PlaceAsk<'_>) -> Option<u8>;

  /// The exit code a change check over several checkouts ended with where it ran elsewhere or was refused, or
  /// none where it runs here. A placement carrying one checkout refuses the set, said on a line, and never
  /// runs it here.
  fn place_set(&self, _: &SetAsk<'_>) -> Option<u8> {
    eprintln!("{}", LANES.placed.set_one_checkout);
    Some(SET_REFUSED_EXIT_CODE)
  }
}

/// The placement that keeps every run where it was started.
pub struct Local;

impl Placement for Local {
  fn place(&self, _: &PlaceAsk<'_>) -> Option<u8> {
    None
  }

  /// A change check over several checkouts runs here too: no placed machine is named to take it.
  fn place_set(&self, _: &SetAsk<'_>) -> Option<u8> {
    None
  }
}

/// The placement of a run whose placement could not be read for want of what it needs, such as the home a
/// placed machine's benches stand under: every run and every set is refused on the line saying what is missing,
/// and none runs here instead.
pub struct Refused {
  pub why: String,
}

impl Placement for Refused {
  fn place(&self, _: &PlaceAsk<'_>) -> Option<u8> {
    eprintln!("{}", self.why);
    Some(crate::verb::REFUSED_EXIT_CODE)
  }

  fn place_set(&self, _: &SetAsk<'_>) -> Option<u8> {
    eprintln!("{}", self.why);
    Some(crate::verb::REFUSED_EXIT_CODE)
  }
}

/// The placement of a run that reads what only this machine reaches: a variable its checkout's declaration
/// names, set in its environment, or a file it names, which the checkout holds. Asked, it says which variable or
/// file keeps the run here, and keeps it here.
pub struct KeptHere {
  /// The variable or the file, as the declaration names it.
  pub named: String,
  /// Whether a change check over several checkouts may stay here too: the settings name no placed machine,
  /// or the placed machine's `combined_order` names this machine.
  pub set_here: bool,
  /// Whether the placement order leaves this machine out.
  pub left_out: bool,
}

impl KeptHere {
  /// The placement of a run whose environment sets one of the variables named, the first of them it sets;
  /// none where it sets none.
  pub fn of(env: &Env, variables: &[String]) -> Option<Self> {
    variables
      .iter()
      .find(|name| env.get(*name).is_some_and(|value| !value.is_empty()))
      .map(|variable| Self {
        named: variable.clone(),
        set_here: false,
        left_out: false,
      })
  }

  /// The placement of a run whose checkout holds one of the files named, each found where `resolved` puts it,
  /// the first of them it holds, a link to a file counting as the file; none where it holds none.
  /// The line `resolved` gives where a file cannot be put anywhere, such as one under a home no variable names.
  pub fn holding(
    files: &[PathBuf],
    resolved: impl Fn(&Path) -> Result<PathBuf, String>,
  ) -> Result<Option<Self>, String> {
    for file in files {
      if resolved(file)?.is_file() {
        return Ok(Some(Self {
          named: file.to_string_lossy().into_owned(),
          set_here: false,
          left_out: false,
        }));
      }
    }

    Ok(None)
  }
}

impl Placement for KeptHere {
  /// Its own variable or file keeps the run here whatever else would.
  fn stays(&self, _: &str) -> Option<String> {
    self.keeps_every_run()
  }

  fn keeps_every_run(&self) -> Option<String> {
    Some(fill_marks(&LANES.placed.kept, &[("named", &self.named)]))
  }

  fn leaves_here_out(&self) -> bool {
    self.left_out
  }

  fn place_moving(&self, ask: &PlaceAsk<'_>, here: &mut dyn FnMut(&Race)) -> Option<EndedThere> {
    self.place(ask);
    here(&self.kept_race(StaysKind::LocalNeed));
    None
  }

  fn place(&self, _: &PlaceAsk<'_>) -> Option<u8> {
    eprintln!("{}", fill_marks(&LANES.placed.kept, &[("named", &self.named)]));
    None
  }

  /// The set stays here where no placed machine is named or its `combined_order` names this machine; otherwise
  /// it is refused, naming the variable or the file that would keep it here.
  fn place_set(&self, ask: &SetAsk<'_>) -> Option<u8> {
    if self.set_here {
      return self.place(&ask.run);
    }

    eprintln!("{}", fill_marks(&LANES.placed.set_kept, &[("named", &self.named)]));
    Some(SET_REFUSED_EXIT_CODE)
  }
}

/// Whether a run goes where it stands whatever a placement would answer: one started inside a turn its
/// caller holds, one on a placed machine, and one inside a deployment's or a whole run's unit whose
/// `PLACED_VARIABLE` does not say `PLACED_HERE`.
pub fn runs_here(env: &Env) -> bool {
  let set = |name: &str| env.get(name).filter(|value| !value.is_empty());
  let placed = set(PLACED_VARIABLE);

  // `PLACED_HERE` says a run's work may move, one started in a deployment's unit too.
  set(HELD_VARIABLE).is_some()
    || match placed {
      Some(value) => value != PLACED_HERE,
      None => set(DEPLOY_UNIT_VARIABLE).is_some(),
    }
}

/// Whether the caller's own `PLACED_VARIABLE` keeps a run here: set on the machine the run was started on,
/// where no `placed` verb named the machine, and by no held turn or unit.
pub fn kept_by_caller(env: &Env) -> bool {
  let set = |name: &str| env.get(name).filter(|value| !value.is_empty());

  set(PLACED_VARIABLE).is_some_and(|value| value != PLACED_HERE)
    && [MACHINE_VARIABLE, HELD_VARIABLE, DEPLOY_UNIT_VARIABLE]
      .iter()
      .all(|name| set(name).is_none())
}

/// The variable naming another share of the machine's threads, in percent, at or above which its load makes it
/// loaded, over the lane policy's `loaded_percent`.
pub const LOADED_VARIABLE: &str = "BMO_TESTBED_LOADED_PERCENT";

/// The code `status --free` ends with where the machine takes no run because every seat of the lane is held or
/// waited for.
pub const SEATS_EXIT_CODE: u8 = 1;

/// The code `status --free` ends with where the machine takes no run because it is loaded. Taking a run ends
/// with 0. The placement road reads these codes off the far machine's answer (docs/boundary.md, 「`status`」).
pub const LOADED_EXIT_CODE: u8 = 3;

/// Why a lane takes no run now, and what a machine standing last in a placement order does about it.
#[derive(Debug, PartialEq, Eq)]
pub enum Closed {
  /// Every seat of the lane is held or someone already waits for one. A run that comes to a machine with
  /// this answer last in the order waits in its line all the same: the line is what the order is for.
  Seats,
  /// The machine's load stands at or above the share of its threads, with the line naming its figures. This
  /// takes no run wherever the machine stands, since a run sent to a loaded machine takes many times what it
  /// takes on a calm one.
  Loaded(String),
}

impl Closed {
  /// The line `status --free` says the reason in.
  pub fn said(&self) -> &str {
    match self {
      Self::Seats => &LANES.placed.seats_taken,
      Self::Loaded(line) => line,
    }
  }

  /// The code `status --free` ends with for this reason.
  pub fn code(&self) -> u8 {
    match self {
      Self::Seats => SEATS_EXIT_CODE,
      Self::Loaded(..) => LOADED_EXIT_CODE,
    }
  }
}

// The short commands past their time, which take the wide lane's seats from it.
fn moved_beside(env: &Env, lane: Lane) -> usize {
  match lane {
    Lane::Wide => moved_into(env),
    Lane::Narrow => 0,
  }
}

/// Why a lane of this machine takes no run now: every one of its own seats held or someone already waiting for
/// one, or the machine loaded (docs/testbed.md, 「A run on another machine」); none where it takes one. The
/// deployment's seat is never one such a run could take.
pub fn lane_closed(env: &Env, lane: Lane) -> Option<Closed> {
  let lock = lock_path(env, lane);

  if lane_seats_held(&lock) + moved_beside(env, lane) >= lane.seats(env)
    || !read_queue(&lock).waiting.is_empty()
  {
    return Some(Closed::Seats);
  }

  loaded(machine_load()?, machine_threads(), loaded_percent(env))
}

/// Whether a run would start at once in a short command's seat here: its turn is one kept runs, its own or
/// its test files', show to be short, a short command's seat is free with nobody waiting for one, and the machine is not loaded. A
/// deployment's run takes no short command's seat.
pub fn takes_short_run(ask: &PlaceAsk<'_>) -> bool {
  let env = ask.env;
  let Some(command) = ask.turn.filter(|_| !stands_at_front(env)) else { return false };
  let Some(key) = CommandKey::of(env, &ask.cwd.to_string_lossy(), command) else {
    return false;
  };
  let lock = short_lock_path(env);

  // The judgement last, since it may ask Cargo.
  lane_seats_held(&lock) < LANES.short_runs.seats
    && read_queue(&lock).waiting.is_empty()
    && machine_loaded(env).is_none()
    && expectation(env, ask.lane, &key, command, ask.invocation).short
}

/// Whether a lane takes a run from a machine standing `last` in a placement order: seats and waiters turn a
/// run away only where another machine follows, while load turns it away wherever the machine stands. Where
/// none of the order's machines takes a run, the run runs where it was started.
pub fn lane_takes(closed: Option<Closed>, last: bool) -> bool {
  match closed {
    None => true,
    Some(Closed::Seats) => last,
    Some(Closed::Loaded(..)) => false,
  }
}

/// Where the machine is loaded: `load`, its load figure, stands at or above `percent` of its `threads`. The
/// share of 0 takes any machine for loaded, and the line it carries names its own figures.
pub fn loaded(load: f64, threads: usize, percent: u64) -> Option<Closed> {
  let float = |count: u64| f64::from(u32::try_from(count).unwrap_or(u32::MAX));
  let bound = float(u64::try_from(threads).unwrap_or(u64::MAX)) * float(percent);

  (load * 100.0 >= bound).then(|| Closed::Loaded(loaded_line(load, threads, percent)))
}

/// The line naming a machine's load figures in the words the policy holds.
fn loaded_line(load: f64, threads: usize, percent: u64) -> String {
  fill_marks(
    &LANES.placed.loaded,
    &[
      ("load", &format!("{load:.2}")),
      ("threads", &threads.to_string()),
      ("percent", &percent.to_string()),
    ],
  )
}

/// The share of the machine's threads, in percent, at or above which its load makes it loaded: the whole number
/// of 0 or more `BMO_TESTBED_LOADED_PERCENT` names, else this machine's lane settings', else the lane policy's.
pub fn loaded_percent(env: &Env) -> u64 {
  match env.get(LOADED_VARIABLE).and_then(|given| leading_number(given)) {
    Some(given) if given >= 0 => given.unsigned_abs(),
    _ => crate::lane_settings::LaneSettings::named(env).loaded_percent(),
  }
}

/// Why this machine takes no run for its load, where it is loaded: the line naming its figures.
pub fn machine_loaded(env: &Env) -> Option<Closed> {
  loaded(machine_load()?, machine_threads(), loaded_percent(env))
}

/// How full a lane of this machine stands for a run choosing between machines (docs/boundary.md,
/// 「Placement」): its seats held and its waiters, beside its seats, the calm seats among them while the machine
/// is calm, and the memory a command starting now may take; none where the machine is loaded, which takes no
/// run wherever it stands.
pub fn lane_fill(env: &Env, lane: Lane) -> Option<Fill> {
  if machine_loaded(env).is_some() {
    return None;
  }

  Some(Fill {
    memory: Some(spare_bytes(env)),
    ..lane_taken(env, lane)
  })
}

/// How full a lane of this machine stands, loaded or not: its seats held and its waiters, beside its seats.
pub fn lane_taken(env: &Env, lane: Lane) -> Fill {
  let lock = lock_path(env, lane);

  Fill {
    taken: lane_seats_held(&lock) + moved_beside(env, lane) + read_queue(&lock).waiting.len(),
    seats: lane.seats(env),
    memory: None,
    holds: false,
  }
}

/// How full a lane stands: the seats held and the runs waiting for one, its seats, and the bytes a command
/// starting now may take, none where that is not told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill {
  pub taken: usize,
  pub seats: usize,
  pub memory: Option<u64>,
  /// Whether the build asked about stands there; told only where the bytes are.
  pub holds: bool,
}

impl Fill {
  /// Whether a seat stands free, one a run taking it would start in now.
  pub fn free(&self) -> bool {
    self.taken < self.seats
  }

  /// The line `status --fill` answers: taken first, then the seats, then the bytes where they are told.
  pub fn said(&self) -> String {
    let memory = self.memory.map_or_else(String::new, |bytes| {
      let built = if self.holds { " built" } else { "" };

      format!(" {bytes}{built}")
    });

    format!("{} {}{memory}", self.taken, self.seats)
  }

  /// A fill read back off that line; none where it does not read.
  pub fn read(line: &str) -> Option<Self> {
    let mut words = line.split_whitespace();
    let taken = words.next()?.parse().ok()?;
    let seats = words.next()?.parse().ok().filter(|seats| *seats > 0)?;
    let memory = words.next().and_then(|bytes| bytes.parse().ok());
    let holds = words.next() == Some("built");

    Some(Self {
      taken,
      seats,
      memory,
      holds,
    })
  }

  /// Whether this lane stands less full than `other`, each read as its share of its own seats: the share
  /// compared as whole numbers, so two machines of different seats are weighed evenly.
  pub fn less_than(&self, other: &Self) -> bool {
    self.taken * other.seats < other.taken * self.seats
  }
}

/// The machine's load figure; none where it does not read, which counts as no load.
pub fn machine_load() -> Option<f64> {
  load_figure(&std::fs::read_to_string("/proc/loadavg").ok()?)
}

/// The larger of the first two figures `written` names, the last-minute and last-five-minute averages the
/// kernel writes in /proc/loadavg: a minute that has only just eased off does not stand for a calm machine.
/// None where neither reads.
pub fn load_figure(written: &str) -> Option<f64> {
  written
    .split_whitespace()
    .take(2)
    .map_while(|figure| figure.parse::<f64>().ok())
    .reduce(f64::max)
}

// A code of this or more is a command ended by a signal.
const SIGNALLED_EXIT_CODES: u8 = 128;

static PLACED_RUNS: AtomicU64 = AtomicU64::new(0);

/// A run this machine placed on another, as its lane here keeps it while it lasts: the entry a run here would
/// stand under, its `since` the moment its first turn there came, and the machine it runs on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedEntry {
  #[serde(flatten)]
  pub entry: TurnEntry,
  /// The label of the machine it runs on.
  pub machine: String,
}

// The directory a lane's placed runs stand in, beside its first seat's lock.
fn placed_dir_of(lock: &Path) -> PathBuf {
  let mut dir = lock.as_os_str().to_owned();

  dir.push(".placed");
  PathBuf::from(dir)
}

// Every entry the directory holds, by its file, in the order the files sort: the order the runs were placed.
fn placed_files(dir: &Path) -> Vec<(PathBuf, PlacedEntry)> {
  let Ok(files) = std::fs::read_dir(dir) else { return Vec::new() };
  let mut files: Vec<PathBuf> = files.filter_map(|file| file.ok().map(|file| file.path())).collect();

  files.sort();
  files
    .into_iter()
    .filter_map(|file| {
      let entry = serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()?;

      Some((file, entry))
    })
    .collect()
}

/// The runs this machine placed elsewhere in a lane, from the lane's first seat's lock, in the order they were
/// placed. An entry whose process is gone is nobody's, is left out, and is taken away.
pub fn read_placed(lock: &Path) -> Vec<PlacedEntry> {
  placed_files(&placed_dir_of(lock))
    .into_iter()
    .filter(|(file, placed)| placed_stands(file, placed))
    .map(|(_, placed)| placed)
    .collect()
}

// Whether a placed run's entry still stands on the process that placed it; one whose process is gone is
// taken away (docs/testbed.md, 「A holder that dies lets go」).
fn placed_stands(file: &Path, placed: &PlacedEntry) -> bool {
  let entry = &placed.entry;

  if process_named(entry.pid, entry.process_start.as_deref(), entry.asked) {
    return true;
  }

  let _ = std::fs::remove_file(file);
  false
}

/// A placed run standing in its lane here while it lasts, taken away when dropped. Writing it never changes
/// the run: a file that cannot be written leaves the run unnamed here, and it goes all the same.
pub struct PlacedRun<'a> {
  builds: bool,
  begun: Option<&'a (dyn Fn(&Path) + Sync)>,
  heard: Option<&'a (dyn Fn(Marked) + Sync)>,
  file: PathBuf,
  placed: PlacedEntry,
  came: AtomicBool,
  // The record the run's time there is kept in, where its command names one.
  record: Option<TurnRuns>,
  env: &'a Env,
  // When the run was asked for.
  asked: Instant,
  // When its turn there came, once it has.
  since: OnceLock<Instant>,
  // Whether it builds from nothing there, where that is known.
  cold: Option<bool>,
}

impl<'a> PlacedRun<'a> {
  /// The run a placement is about to send to a machine, standing from now in the lane it asked for, under the
  /// checkout it runs from. Entries whose process is gone are taken away as it stands.
  pub fn stand(ask: &PlaceAsk<'a>, checkout: &Path, machine: &str) -> Self {
    let dir = placed_dir_of(&lock_path(ask.env, ask.lane));
    let pid = std::process::id();
    let asked = now_ms();
    let counter = PLACED_RUNS.fetch_add(1, Ordering::Relaxed) + 1;
    let placed = PlacedEntry {
      entry: TurnEntry {
        scope: scope_of(ask.env),
        checkout: checkout.to_string_lossy().into_owned(),
        command: ask.command.join(" "),
        asked,
        since: None,
        pid: i64::from(pid),
        process_start: own_process_mark(),
        why: None,
        places: Vec::new(),
        front: stands_at_front(ask.env),
        next: stands_next(ask.env),
        short: false,
        over: false,
        came: None,
        expected_bytes: None,
        stays: None,
      },
      machine: machine.to_owned(),
    };

    for (file, gone) in placed_files(&dir) {
      placed_stands(&file, &gone);
    }

    let run = Self {
      begun: ask.begun,
      heard: None,
      file: dir.join(format!("{asked:015}-{counter:06}-{pid}")),
      placed,
      came: AtomicBool::new(false),
      builds: ask.build.is_some(),
      env: ask.env,
      asked: ask.asked,
      record: ask.turn.and_then(|turn| TurnRuns::of(ask.env, &ask.cwd.to_string_lossy(), turn)),
      since: OnceLock::new(),
      cold: unbuilt(checkout),
    };

    let _ = std::fs::create_dir_all(&dir);
    run.write(&run.placed);
    run
  }

  fn write(&self, placed: &PlacedEntry) {
    let _ = std::fs::write(&self.file, serde_json::to_string(placed).unwrap_or_default());
  }

  /// The run, what it says of its steps and long tests told to `heard`.
  pub fn hearing(mut self, heard: &'a (dyn Fn(Marked) + Sync)) -> Self {
    self.heard = Some(heard);
    self
  }

  /// Whom the run's steps and long tests are told to, where its asker keeps them.
  pub fn heard(&self) -> Option<&'a (dyn Fn(Marked) + Sync)> {
    self.heard
  }

  /// Whom the run's asker named to tell its log to, where it named one.
  pub fn begun(&self) -> Option<&'a (dyn Fn(&Path) + Sync)> {
    self.begun
  }

  /// The command may begin there from now on: the call this process runs under keeps it as started.
  pub fn command_starts(&self) {
    call_runs::started(self.env);
  }

  /// Its first turn there came: the entry says since when, once, whatever later turns there say.
  pub fn turn_came(&self) {
    let _ = self.since.set(Instant::now());

    if self.came.swap(true, Ordering::Relaxed) {
      return;
    }

    self.command_starts();

    let placed = PlacedEntry {
      entry: TurnEntry {
        since: Some(now_ms()),
        ..self.placed.entry.clone()
      },
      machine: self.placed.machine.clone(),
    };

    self.write(&placed);
  }
}

impl PlacedRun<'_> {
  /// The run, having `holds` its build or not as the machine said, kept as building from nothing where it
  /// makes a build the machine does not hold.
  pub fn building(mut self, holds: Option<bool>) -> Self {
    if self.builds {
      self.cold = holds.map(|holds| !holds);
    }

    self
  }

  /// The run ended there on `code`: its wait until its turn came and its time since are kept, unless the
  /// machine failed it.
  pub fn ran(&self, code: u8) {
    let failed =
      [NOT_RUN_EXIT_CODE, LOADED_EXIT_CODE, HUNG_EXIT_CODE].contains(&code) || code >= SIGNALLED_EXIT_CODES;
    let (Some(record), Some(since), false) = (&self.record, self.since.get(), failed) else {
      return;
    };

    record.keep(TurnRun {
      waited_seconds: since.duration_since(self.asked).as_secs_f64(),
      ran_seconds: since.elapsed().as_secs_f64(),
      ended: now_ms(),
      machine: Some(self.placed.machine.clone()),
      checkout: self.placed.entry.checkout.clone(),
      cold: self.cold,
      ..TurnRun::default()
    });
  }
}

impl Drop for PlacedRun<'_> {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.file);
  }
}
