//! The consumer check (docs/checks.md, 「The consumer check」): the repositories whose builds read a crate a
//! change touched, laid beside one another as they stand to one another here, the changed ones at the change's
//! commit and the rest at their main's head, their locks mended and each compiled, its tests never run; and,
//! once the change is on main, each mended lock committed there (`dependents --locks`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use bmo_testbed_core::cargo_lock::{Mend, mend_lock};
use bmo_testbed_core::close_line::close_line_of;
use bmo_testbed_core::declaration::{QuickCheck, Repository};
use bmo_testbed_core::languages::{LANGUAGES, failures_of_log};
use bmo_testbed_core::left_state::{self, Ended};
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::memory::{
  Kill, MachineHands, MemoryFence, MemoryLimits, RunEnd, Standing, ceiling_met, gigabytes, judge_kill,
  run_in_turn,
};
use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::queue::{HeldSeats, LockWait, SeatWait, Spare, now_ms, take_seats};
use bmo_testbed_core::silence::{Output, Silence, Watch};
use bmo_testbed_core::step_fence::{StepFence, say_none, spawn_heavy};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Env, Lane, NOT_RUN_EXIT_CODE, Race, TestbedTurn, seat_paths};
use bmo_testbed_core::verb::local_path;
use bmo_testbed_deploy::expansion::{BuildTree, mirrored, put_build_tree};
use bmo_testbed_deploy::run::run_quiet;
use bmo_testbed_suite::cargo::{left_state_profiles, shared_invocation, turn_command};
use bmo_testbed_suite::check::{SetStops, default_log, kept_log};
use bmo_testbed_suite::consumers::{Changed, Consumer, Reached, Source, Unread, affected_consumers};
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use bmo_testbed_suite::quick::shared_versions::find_shared;
use bmo_testbed_suite::quick::shared_versions_check;
use bmo_testbed_suite::shared_units::Sharing;
use bmo_testbed_suite::static_check::OwnPackages;
use serde::{Deserialize, Serialize};

use crate::consumer_passes::Passes;
use crate::consumers_there::{BuildPlan, Built, Locks, NotBuilt, checked_on_both, machine_waited_on};
use crate::lock_line::{Made, push_in_line};
use crate::removed_names::check_removed_names;

pub(crate) const LOCK: &str = "Cargo.lock";

/// What the consumer check came to: the code it ends with, and the lines that close it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConsumersChecked {
  pub code: u8,
  pub lines: Vec<String>,
  /// The check is blocked by nothing but builds past their memory ceiling, which end alone: the set checked
  /// beside it goes on.
  pub over_ceiling_alone: bool,
}

/// What one consumer check is made with: the changed repositories, this machine's data root and environment,
/// where its progress lines go, and the signal that ends it: the build under way and every wait.
pub struct ConsumerAsk<'a> {
  pub changed: &'a [Changed],
  pub data_root: &'a Path,
  pub env: &'a Env,
  pub say: &'a (dyn Fn(&str) + Sync),
  pub stop: &'a Stop,
}

/// The consumer check running beside another check, on a thread of its own.
pub struct ConsumerRun {
  stops: SetStops,
  running: std::thread::JoinHandle<ConsumersChecked>,
  start: Start,
}

// What starts the check's thread, kept so it can be started once more.
type Start = Arc<dyn Fn(SetStops) -> std::thread::JoinHandle<ConsumersChecked> + Send + Sync>;

impl ConsumerRun {
  pub fn start(
    changed: Vec<Changed>,
    data_root: PathBuf,
    env: Env,
    say: impl Fn(&str) + Send + Sync + 'static,
  ) -> Self {
    let say = Arc::new(say);

    Self::begun(Arc::new(move |watched| {
      let (changed, data_root, env, say) = (changed.clone(), data_root.clone(), env.clone(), say.clone());

      std::thread::spawn(move || {
        let ask = ConsumerAsk {
          changed: &changed,
          data_root: &data_root,
          env: &env,
          say: &*say,
          stop: &watched.failed,
        };

        checked_beside(&ask, &watched)
      })
    }))
  }

  fn begun(start: Start) -> Self {
    let stops = SetStops::default();
    let running = start(stops.clone());

    Self {
      stops,
      running,
      start,
    }
  }

  /// This check ended and begun anew with signals of its own, for a set that runs once more.
  pub fn again(self) -> Self {
    let start = self.start.clone();

    self.finish();
    Self::begun(start)
  }

  /// The signals shared with the set checked beside it: its `failed` ends this check, and this check raises
  /// its `set` where it fails.
  pub fn stops(&self) -> SetStops {
    self.stops.clone()
  }

  /// Its end, waited for.
  pub fn finish(self) -> ConsumersChecked {
    self.running.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
  }
}

// The names first: they take seconds, and the two fetch the same remotes, so never at once.
fn checked_beside(ask: &ConsumerAsk<'_>, watched: &SetStops) -> ConsumersChecked {
  let mut checked = check_removed_names(ask);

  // A set of one checkout runs every step, as where a step of it fails.
  if checked.code != 0 && ask.changed.len() > 1 {
    watched.set.raise();
    return checked;
  }

  let built = check_consumers(ask);

  if !matches!(built.code, 0 | NOT_RUN_EXIT_CODE) && !built.over_ceiling_alone {
    watched.set.raise();
  }

  checked.code = worse(checked.code, built.code);
  checked.lines.extend(built.lines);
  checked
}

/// The code of two checks made side by side: a failure over a run that never had its turn, that over a pass.
pub fn worse(one: u8, other: u8) -> u8 {
  match (one, other) {
    (0, code) | (code, 0) => code,
    (NOT_RUN_EXIT_CODE, code) | (code, NOT_RUN_EXIT_CODE) => code,
    (code, _) => code,
  }
}

fn unchecked(why: &str) -> ConsumersChecked {
  ConsumersChecked {
    code: 1,
    lines: vec![fill_marks(&DEPENDENTS.consumers.unchecked, &[("why", why)])],
    ..ConsumersChecked::default()
  }
}

// What the selection could not read: a fault under a changed checkout leaves the change itself unread, which
// passes nothing; any other is told and goes on.
pub(crate) fn told_unread(unread: &[Unread], changed: &[Changed]) -> Result<Vec<String>, String> {
  if let Some(one) = unread.iter().find(|one| changed.iter().any(|own| one.path.starts_with(&own.checkout)))
  {
    return Err(format!("{}: {}", one.path.display(), one.why));
  }

  Ok(
    unread
      .iter()
      .map(|one| {
        fill_shown(&DEPENDENTS.consumers.unread, &[("path", &one.path.display()), ("why", &one.why)])
      })
      .collect(),
  )
}

/// The consumers of the change checked, and what that came to. Where the change reaches none, nothing is
/// locked, laid or fetched.
pub fn check_consumers(ask: &ConsumerAsk<'_>) -> ConsumersChecked {
  match consumers_of(ask) {
    Ok(checked) => checked,
    Err(why) => unchecked(&why),
  }
}

fn consumers_of(ask: &ConsumerAsk<'_>) -> Result<ConsumersChecked, String> {
  let registry = registry_path(ask.data_root, ask.env)?;
  let selected = || affected_consumers(ask.changed, &registry, ask.env).map_err(|fault| fault.to_string());
  let first = selected()?;

  if first.consumers.is_empty() {
    return Ok(ConsumersChecked {
      code: 0,
      lines: told_unread(&first.unread, ask.changed)?,
      ..ConsumersChecked::default()
    });
  }

  fetch_registered(ask, &registry)?;

  let reached = selected()?;
  let notices = told_unread(&reached.unread, ask.changed)?;

  if reached.consumers.is_empty() {
    return Ok(ConsumersChecked {
      code: 0,
      lines: notices,
      ..ConsumersChecked::default()
    });
  }

  let passes = Passes::of(ask.changed, &reached, ask.data_root, ask.env);

  if reached.consumers.iter().all(|one| passes.covers(&one.name)) {
    in_reading_order(reached.consumers).iter().for_each(|one| say_already(ask, &one.name));

    return Ok(ConsumersChecked {
      code: 0,
      lines: notices,
      ..ConsumersChecked::default()
    });
  }

  let names: Vec<&str> = reached.consumers.iter().map(|one| one.name.as_str()).collect();

  checked_in_turn(ask, &selected, &names, notices)
}

fn say_already(ask: &ConsumerAsk<'_>, name: &str) {
  (ask.say)(&fill_marks(&DEPENDENTS.consumers.already_passed, &[("name", name)]));
}

// What a turn had stands on: the consumers laid in a folder of the pool, or the answer where none is built.
enum Readied<'a> {
  Laid(Box<Laid<'a>>, Vec<String>),
  Ended(ConsumersChecked),
}

// What one turn came to: its code, what was laid in it, none where no turn was had, and each consumer's result.
struct Turned<'a> {
  code: u8,
  readied: Option<Readied<'a>>,
  outcomes: BTreeMap<String, Outcome>,
}

// What a turn's builds are made with: the turn they hold and the fence they start in.
struct InTurn<'a> {
  turn: &'a TestbedTurn,
  fence: Option<&'a StepFence>,
}

// The consumers checked in one turn of the wide lane, the folder taken only inside it, so a check waiting for
// its turn holds none; a build the kernel ended is run again with its turn, its folder and what already came.
fn in_turn<'a>(
  ask: &ConsumerAsk<'_>,
  race: &Race,
  ready: &mut dyn FnMut() -> Readied<'a>,
) -> Result<Turned<'a>, String> {
  let recorded = recorded_folder(ask.data_root)?;
  let mut readied = None;
  let mut outcomes = BTreeMap::new();
  // One fence for the turn's builds, which `run_in_turn` reads to know that one met its ceiling.
  let fence = StepFence::open_for(&DEPENDENTS.consumers.holder);
  let mut start = |turn: &TestbedTurn| match readied.get_or_insert_with(&mut *ready) {
    Readied::Laid(laid, _) => {
      let had = InTurn {
        turn,
        fence: fence.as_ref(),
      };

      laid.build_all(&had, &mut outcomes)
    }
    Readied::Ended(checked) => RunEnd {
      code: Some(i32::from(checked.code)),
      signal: None,
    },
  };
  let mut hands = MachineHands::new(
    DEPENDENTS.consumers.holder.clone(),
    Lane::Wide,
    recorded.to_string_lossy().into_owned(),
    ask.env.clone(),
    &mut start,
  );

  hands.command_fence = fence.as_ref();
  hands.stop = ask.stop.clone();
  hands.race = race.clone();

  let code = run_in_turn(&mut hands, &MemoryLimits::default(), &mut || {});

  drop(hands);

  Ok(Turned {
    code,
    readied,
    outcomes,
  })
}

fn checked_in_turn(
  ask: &ConsumerAsk<'_>,
  select: &(dyn Fn() -> Result<Reached, String> + Sync),
  names: &[&str],
  notices: Vec<String>,
) -> Result<ConsumersChecked, String> {
  match machine_waited_on(ask) {
    Ok(machine) => checked_on_both(&machine, ask, select, names, notices),
    Err(kept) => checked_here(ask, select, names, notices, &kept.map_or_else(Race::default, Race::kept)),
  }
}

/// The consumers checked in a turn of this machine's own, stood for under `race`.
pub(crate) fn checked_here(
  ask: &ConsumerAsk<'_>,
  select: &dyn Fn() -> Result<Reached, String>,
  names: &[&str],
  mut notices: Vec<String>,
  race: &Race,
) -> Result<ConsumersChecked, String> {
  let Turned {
    code,
    readied,
    outcomes,
  } = in_turn(ask, race, &mut || ready(ask, select, names))?;

  Ok(match readied {
    Some(Readied::Laid(laid, notices)) => {
      let mut checked = ended(
        ask.changed,
        &laid.consumers,
        &outcomes,
        &laid.log,
        code,
        ask.stop.raised(),
        laid.unmade.load(Ordering::Relaxed),
      );

      checked.lines.splice(0..0, notices);
      checked
    }
    Some(Readied::Ended(checked)) => checked,
    // No turn was had.
    None => {
      if ask.stop.raised() {
        notices.push(unbuilt_line(names));
      }

      ConsumersChecked {
        code,
        lines: notices,
        ..ConsumersChecked::default()
      }
    }
  })
}

/// The consumers a plan names built in one turn, each repository's commits read from its clone under `store`.
/// Where anything but a consumer's own build kept one from a result, the check was not made.
pub(crate) fn build_planned(
  plan: &BuildPlan,
  store: &Path,
  ask: &ConsumerAsk<'_>,
) -> Result<Built, NotBuilt> {
  let not_made = |why: String| NotBuilt { code: 1, why };
  let turned =
    in_turn(ask, &Race::default(), &mut || laid_as_planned(ask, plan, store)).map_err(not_made)?;
  let not_run = |why: String| NotBuilt {
    code: NOT_RUN_EXIT_CODE,
    why,
  };

  match turned.readied {
    Some(Readied::Laid(laid, _)) => {
      let outcomes = turned.outcomes;
      let failed = outcomes.values().any(|one| matches!(one, Outcome::Failed(_)));

      if laid.unmade.load(Ordering::Relaxed) {
        Err(not_made(DEPENDENTS.consumers.unfinished.clone()))
      } else if !failed && laid.consumers.iter().any(|one| !outcomes.contains_key(&one.name)) {
        Err(not_run(DEPENDENTS.consumers.unfinished.clone()))
      } else {
        Ok(Built {
          code: turned.code,
          outcomes,
          log: laid.log.clone(),
        })
      }
    }
    Some(Readied::Ended(checked)) => Err(NotBuilt {
      code: checked.code,
      why: checked.lines.join("\n"),
    }),
    None => Err(not_run(DEPENDENTS.consumers.unfinished.clone())),
  }
}

// A folder taken and the plan's trees laid in it.
fn laid_as_planned<'a>(ask: &'a ConsumerAsk<'a>, plan: &BuildPlan, store: &Path) -> Readied<'a> {
  let laid = || -> Result<Option<Laid<'a>>, String> {
    let Some(folder) = take_folder(ask)? else {
      return Ok(None);
    };
    let mut laid = Laid::new(ask, plan.reached(store), folder, plan.locks.clone());

    laid.store = Some(store.to_path_buf());
    laid.passes = Passes::told(&plan.passed);
    laid.open()?;
    Ok(Some(laid))
  };

  match laid() {
    Ok(Some(laid)) => Readied::Laid(Box::new(laid), Vec::new()),
    Ok(None) => Readied::Ended(ConsumersChecked {
      code: NOT_RUN_EXIT_CODE,
      lines: vec![DEPENDENTS.consumers.unfinished.clone()],
      ..ConsumersChecked::default()
    }),
    Err(why) => Readied::Ended(ConsumersChecked {
      code: 1,
      lines: vec![why],
      ..ConsumersChecked::default()
    }),
  }
}

// The folder taken, the consumers selected anew as they stand now, and their trees laid in it.
fn ready<'a>(
  ask: &'a ConsumerAsk<'a>,
  select: &dyn Fn() -> Result<Reached, String>,
  names: &[&str],
) -> Readied<'a> {
  let mut notices = Vec::new();
  let mut laid = || -> Result<Option<Laid<'a>>, String> {
    let Some(folder) = take_folder(ask)? else {
      return Ok(None);
    };
    let reached = select()?;

    notices = told_unread(&reached.unread, ask.changed)?;

    let passes = Passes::of(ask.changed, &reached, ask.data_root, ask.env);
    let mut laid = Laid::new(ask, reached, folder, Locks::of(ask.changed));

    laid.passes = passes;

    if !laid.consumers.is_empty() {
      laid.open()?;
    }

    Ok(Some(laid))
  };

  match laid() {
    Ok(Some(laid)) if !laid.consumers.is_empty() => Readied::Laid(Box::new(laid), notices),
    Ok(Some(_)) => Readied::Ended(ConsumersChecked {
      code: 0,
      lines: notices,
      ..ConsumersChecked::default()
    }),
    Ok(None) => Readied::Ended(ConsumersChecked {
      code: NOT_RUN_EXIT_CODE,
      lines: vec![unbuilt_line(names)],
      ..ConsumersChecked::default()
    }),
    Err(why) => {
      let mut checked = unchecked(&why);

      checked.lines.splice(0..0, notices);
      Readied::Ended(checked)
    }
  }
}

// The consumers never built because a check had already failed.
pub(crate) fn unbuilt_line(names: &[&str]) -> String {
  fill_shown(&DEPENDENTS.consumers.unbuilt, &[("count", &names.len()), ("names", &names.join(", "))])
}

// A consumers folder of the pool as one holder at a time has it, let go when dropped.
struct Folder {
  path: PathBuf,
  // The first folder's build directory alone is kept as a deployment's.
  first: bool,
  _held: HeldSeats,
}

// Where the folder of the seat at `at` stands.
fn consumers_folder(data_root: &Path, at: usize) -> PathBuf {
  let name = if at == 0 { "consumers".to_owned() } else { format!("consumers-{}", at + 1) };

  data_root.join("testbed").join(name)
}

/// The folder the check's turns have their memory and time records kept under, whichever folder builds.
pub(crate) fn recorded_folder(data_root: &Path) -> Result<PathBuf, String> {
  made_folder(&consumers_folder(data_root, 0))
}

fn made_folder(folder: &Path) -> Result<PathBuf, String> {
  let at = |why: std::io::Error| format!("{}: {why}", folder.display());

  std::fs::create_dir_all(folder).map_err(at)?;
  std::fs::canonicalize(folder).map_err(at)
}

// One folder of the pool, which holds one more than the wide lane has seats, the deployment's seat's; none
// where the wait was given up.
fn take_folder(ask: &ConsumerAsk<'_>) -> Result<Option<Folder>, String> {
  let words = &DEPENDENTS.consumers;
  let lock = ask.data_root.join("locks").join(&words.lock);
  let folders = || Lane::Wide.seats(ask.env) + 1;
  let seats = seat_paths(&lock, folders());
  let every = Duration::from_secs(SUITE.numbers.check_standing_seconds);
  let millis = |span: Duration| i64::try_from(span.as_millis()).unwrap_or(i64::MAX);
  let look = Stop::look_every();
  let mut next_said = now_ms() + millis(every);
  let mut wait_on = |_: Option<&str>| -> Option<i64> {
    if ask.stop.raised() {
      return None;
    }

    let now = now_ms();

    if now >= next_said {
      (ask.say)(&words.waiting);
      next_said = now + millis(every);
    }

    Some(next_said.min(now + millis(look)))
  };

  if let Some(dir) = lock.parent() {
    std::fs::create_dir_all(dir).map_err(|why| why.to_string())?;
  }

  let wait = SeatWait {
    lock: LockWait {
      holder: words.holder.clone(),
      wait_on: Some(&mut wait_on),
      ..LockWait::default()
    },
    seats: Some(&folders),
    deployment_seat: None,
    front: false,
    spare: &|| Spare::Start,
    looked: None,
    gate: None,
  };
  // A folder freed as the stop was raised is let go at once.
  let Some(held) = take_seats(&seats, look.min(every).as_secs_f64(), wait).filter(|_| !ask.stop.raised())
  else {
    return Ok(None);
  };
  let at = held
    .ordinal()
    .ok_or_else(|| format!("{} is no consumers folder's lock", held.seat().display()))?;

  Ok(Some(Folder {
    path: made_folder(&consumers_folder(ask.data_root, at))?,
    first: at == 0,
    _held: held,
  }))
}

// Every registered checkout's main fetched, a few at once, so a use of the changed crates that reached a remote's
// main since this machine last looked is seen. A remote that cannot be asked is told and read as it was held,
// and its repository answered.
pub(crate) fn fetch_registered(ask: &ConsumerAsk<'_>, registry: &Path) -> Result<BTreeSet<String>, String> {
  let words = &DEPENDENTS.consumers;
  let checkouts = read_registry(registry, ask.env).map_err(|fault| fault.to_string())?;

  let unfetched = Mutex::new(BTreeSet::new());

  for some in checkouts.chunks(words.fetch_at_once.max(1)) {
    std::thread::scope(|scope| {
      let unfetched = &unfetched;

      for checkout in some {
        scope.spawn(move || {
          // A registered folder with no declaration that reads is passed over, as the selection passes it.
          let Ok(repository) = Repository::read(checkout) else { return };
          let main = MainBranch::new(&repository.root, &repository.declaration.check.main);

          if let Err(why) = main.fetch() {
            (ask.say)(&fill_marks(&words.fetch_failed, &[("name", &repository.name()), ("why", &why)]));
            unfetched.lock().unwrap_or_else(PoisonError::into_inner).insert(repository.name());
          }
        });
      }
    });
  }

  Ok(unfetched.into_inner().unwrap_or_else(PoisonError::into_inner))
}

// Which commit of a changed repository its tree stands at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
  Head,
  Base,
}

// Why a consumer did not build: what failed, whether it may be excused as broken before the change, and the
// signal that ended the build where one did.
struct Broke {
  what: String,
  excusable: bool,
  signal: Option<i32>,
  // The fence whose ceiling the build reached, which says why it failed whatever else it said.
  over: Option<MemoryFence>,
}

impl Broke {
  fn of(what: String) -> Self {
    Self {
      what,
      excusable: true,
      signal: None,
      over: None,
    }
  }
}

/// What one consumer came to.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Outcome {
  Passed,
  AlreadyBroken(String),
  Failed(String),
  Skipped(String),
  /// Its build, at either side of the change, reached the memory ceiling of the fence named.
  OverCeiling {
    ceiling: String,
    fence: String,
  },
}

impl Outcome {
  fn over_ceiling(reached: &MemoryFence) -> Self {
    Self::OverCeiling {
      ceiling: gigabytes(reached.ceiling_bytes),
      fence: reached.cgroup.clone(),
    }
  }
}

/// What a failed build comes to, by its end and its memory read before and after it.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
  /// It reached the ceiling of this fence.
  OverCeiling(MemoryFence),
  /// A signal ended it, or a kill for memory may have, so it was never judged and excuses nothing.
  Unjudged,
  /// It may be excused as broken before the change.
  Excusable,
}

pub fn verdict(ended: RunEnd, before: &Standing, after: &Standing) -> Verdict {
  if let Some(reached) = ceiling_met(before, after) {
    Verdict::OverCeiling(reached.clone())
  } else if ended.signal.is_some() || judge_kill(ended, before, after) != Kill::None {
    Verdict::Unjudged
  } else {
    Verdict::Excusable
  }
}

// The consumers' trees in one folder of the pool and the check of each.
struct Laid<'a> {
  ask: &'a ConsumerAsk<'a>,
  folder: Folder,
  log: PathBuf,
  sources: Vec<Source>,
  consumers: Vec<Consumer>,
  // The changed repositories' locks, which a package entering a consumer's lock follows.
  locks: Locks,
  // The folder of clones this machine reads the commits from, on a machine the change is not on.
  store: Option<PathBuf>,
  // What the change check skips and keeps; empty where only the locks are mended.
  passes: Passes,
  // Whether a consumer's tree could not be laid, which is a check that could not be made.
  unmade: AtomicBool,
}

// The consumers in an order in which each follows every consumer it reads; where they read one another in a ring,
// the first by name goes first.
pub(crate) fn in_reading_order(mut left: Vec<Consumer>) -> Vec<Consumer> {
  let mut ordered = Vec::with_capacity(left.len());

  while !left.is_empty() {
    let waiting: BTreeSet<&str> = left.iter().map(|one| one.name.as_str()).collect();
    let at = left
      .iter()
      .position(|one| !one.reads.iter().any(|read| waiting.contains(read.as_str())))
      .unwrap_or(0);

    ordered.push(left.remove(at));
  }

  ordered
}

impl<'a> Laid<'a> {
  fn new(ask: &'a ConsumerAsk<'a>, reached: Reached, folder: Folder, locks: Locks) -> Self {
    let log = default_log(ask.data_root, &folder.path, now_ms());

    let mut sources = reached.sources;

    // An outer tree is laid before one nested in it, which its cleaning would take away.
    sources.sort_by(|one, other| one.root.cmp(&other.root));

    Self {
      ask,
      folder,
      log,
      sources,
      consumers: in_reading_order(reached.consumers),
      locks,
      store: None,
      passes: Passes::default(),
      unmade: AtomicBool::new(false),
    }
  }

  // The log begun and every tree put at the change's commit.
  fn open(&self) -> Result<(), String> {
    let names: Vec<&str> = self.consumers.iter().map(|one| one.name.as_str()).collect();

    (self.ask.say)(&fill_shown(
      &DEPENDENTS.consumers.open,
      &[("count", &names.len()), ("names", &names.join(", "))],
    ));
    self.open_log()?;
    self.lay(At::Head, &|_| true)
  }

  fn open_log(&self) -> Result<(), String> {
    if let Some(dir) = self.log.parent() {
      std::fs::create_dir_all(dir).map_err(|why| why.to_string())?;
    }

    std::fs::write(&self.log, "").map_err(|why| why.to_string())
  }

  fn changed(&self, name: &str) -> Option<&Changed> {
    self.ask.changed.iter().find(|one| one.name == name)
  }

  fn tree(&self, name: &str) -> Result<PathBuf, String> {
    self
      .sources
      .iter()
      .find(|one| one.name == name)
      .map(|one| mirrored(&self.folder.path, &one.root))
      .ok_or_else(|| format!("{name} was not selected to be laid"))
  }

  // Where git holds a source's commits: its registered checkout, or its clone in the store.
  fn held_at(&self, source: &Source) -> PathBuf {
    self
      .store
      .as_ref()
      .map_or_else(|| source.root.clone(), |store| mirrored(store, &source.root))
  }

  // Every tree `which` names put at its commit, a changed repository's at the side `at` asks.
  fn lay(&self, at: At, which: &dyn Fn(&Source) -> bool) -> Result<(), String> {
    let run = |line: &[String], cwd: &Path| run_quiet(line, Some(cwd));

    for source in self.sources.iter().filter(|source| which(source)) {
      if self.ask.stop.raised() {
        break;
      }

      let commit = match (at, self.changed(&source.name)) {
        (At::Base, Some(changed)) => &changed.base,
        _ => &source.commit,
      };
      let tree = mirrored(&self.folder.path, &source.root);

      let held = self.held_at(source);

      hold_commit(source, &held, commit)?;

      // A folder that is no worktree git can read holds nothing of anyone's but what an earlier check laid,
      // and the guarded removal takes nothing under the data root, so it goes here.
      if tree.exists() && !git_succeeds(&tree, &["rev-parse", "--git-dir"]) {
        std::fs::remove_dir_all(&tree).map_err(|why| format!("{}: {why}", tree.display()))?;
      }

      put_build_tree(
        &BuildTree {
          source: &held,
          tree,
          head: commit,
          data_root: self.ask.data_root,
          fresh: false,
        },
        &run,
      )?;
    }

    Ok(())
  }

  // One consumer's lock mended and its own packages compiled, as its tree stands.
  fn build(&self, consumer: &Consumer, at: At, had: &InTurn<'_>) -> Result<(), Broke> {
    let tree = self.tree(&consumer.name).map_err(Broke::of)?;
    let mend = self.mend(&tree, at);

    if let Some(said) = mend.said() {
      // The progress line names the laid lock, which alone was written; a failure names the checkout's.
      if at == At::Head {
        (self.ask.say)(&said);
      }

      match mend {
        Mend::Unmendable(_) => return Err(Broke::of(self.real(&said))),
        Mend::Mended(_) => self.shared_versions(&tree)?,
        Mend::Unneeded => {}
      }
    }

    let own = OwnPackages::of(&tree);

    if !own.any() {
      return Ok(());
    }

    let args: Vec<String> = std::iter::once("check".to_owned())
      .chain(own.targets.iter().cloned())
      .chain(["--locked".to_owned()])
      .chain(own.args(&["--workspace"]))
      .collect();

    self.compile(consumer, &tree, &args, had)
  }

  fn mend(&self, tree: &Path, at: At) -> Mend {
    let cargo = || shared_invocation(&self.folder.path, self.folder.first, &[]).program();
    let references = match at {
      At::Head => &self.locks.head,
      At::Base => &self.locks.base,
    };
    let references: Vec<&str> = references.iter().map(String::as_str).collect();

    mend_lock(tree, &cargo, &references)
  }

  // A mended lock still holds to the shared versions, where the consumer's declaration asks that.
  fn shared_versions(&self, tree: &Path) -> Result<(), Broke> {
    let repository =
      Repository::read(tree).map_err(|refusal| Broke::of(self.real(&refusal.to_string())))?;

    if !repository.declaration.check.quick.contains(&QuickCheck::SharedVersions) {
      return Ok(());
    }

    // Shared versions another machine cannot find are its fault, not the consumer's.
    if self.store.is_some()
      && let Some(declared) = &repository.declaration.check.shared_versions
      && let Err(why) = find_shared(&declared.repository, self.ask.env)
    {
      return Err(self.machine_fault(why));
    }

    let checked = shared_versions_check(&repository, self.ask.env);

    if checked.faulted || checked.unread {
      return Err(Broke::of(self.real(&checked.lines.join("; "))));
    }

    Ok(())
  }

  fn compile(
    &self,
    consumer: &Consumer,
    tree: &Path,
    args: &[String],
    had: &InTurn<'_>,
  ) -> Result<(), Broke> {
    let failed = |what: String| Broke {
      what,
      excusable: false,
      signal: None,
      over: None,
    };
    let unwritten = |why: std::io::Error| self.machine_fault(format!("{}: {why}", self.log.display()));
    let mut log = std::fs::File::options().append(true).open(&self.log).map_err(unwritten)?;

    std::io::Write::write_all(&mut log, format!("== {} ({})\n", consumer.name, args.join(" ")).as_bytes())
      .map_err(unwritten)?;

    let invocation = shared_invocation(&self.folder.path, self.folder.first, args);
    let sharing = Sharing::of(&invocation, tree, args);
    // One build of the consumer: where its own words start in the log, and how it ended.
    let mut attempt = |again: bool, say: &mut dyn FnMut(&str)| {
      let mut start = || {
        let from = log.metadata().map_err(unwritten)?.len();
        let watch =
          Watch::new(Output::files_only([self.log.clone()]), Silence::at(tree)).stopped_by(self.ask.stop);
        let mut command: Command = turn_command(&invocation, tree, Some(had.turn), &watch, self.ask.env);

        command
          .stdout(log.try_clone().map_err(unwritten)?)
          .stderr(log.try_clone().map_err(unwritten)?);

        if let Some(sharing) = sharing.as_ref().filter(|_| !again) {
          sharing.lay(say);
        }

        let before = Standing::read(had.fence);
        let (started, missed) = spawn_heavy(&mut command, had.fence);

        if let Some(why) = &missed {
          say_none(&DEPENDENTS.consumers.holder, why);
        }

        let mut child = started.map_err(|why| {
          self.machine_fault(fill_shown(
            &SUITE.cargo.unstarted,
            &[("command", &invocation.command[0]), ("why", &why)],
          ))
        })?;
        let waited = self.standing(&consumer.name, || watch.wait(&mut child, &consumer.name));
        let ended = RunEnd::from(&waited);
        let passed = waited.hung.is_none() && ended.passed();
        let came_to = (!passed).then(|| verdict(ended, &before, &Standing::read(had.fence)));

        Ok((from, waited, ended, came_to))
      };
      let built = start();
      let ended = match &built {
        Ok((_, waited, run, _)) if waited.hung.is_none() && run.passed() => Ended::Passed,
        Ok((_, waited, run, came_to))
          if waited.hung.is_none()
            && !waited.stopped
            && run.signal.is_none()
            && !matches!(came_to, Some(Verdict::OverCeiling(_))) =>
        {
          Ended::Failed
        }
        _ => Ended::Stopped,
      };

      (built, ended)
    };
    let profiles = left_state_profiles(&invocation, args);
    let (from, waited, ended, came_to) =
      left_state::guarded(&profiles, &mut |line| (self.ask.say)(line), &mut attempt)?;
    let passed = waited.hung.is_none() && ended.passed();

    if let Some(Verdict::OverCeiling(reached)) = &came_to {
      return Err(Broke {
        over: Some(reached.clone()),
        ..failed(String::new())
      });
    }

    if waited.hung.is_some() {
      return Err(failed(DEPENDENTS.consumers.silent.clone()));
    }

    if passed {
      if let Some(sharing) = &sharing {
        sharing.give(&mut |line| (self.ask.say)(line));
      }

      return Ok(());
    }

    let output = std::fs::read(&self.log).map_err(unwritten)?;
    let output = String::from_utf8_lossy(output.get(from as usize..).unwrap_or_default());

    Err(Broke {
      what: self.real(&first_error(&output, ended)),
      excusable: came_to == Some(Verdict::Excusable),
      signal: ended.signal,
      over: None,
    })
  }

  // A build the machine kept from being made, which on another machine is no consumer's result.
  fn machine_fault(&self, what: String) -> Broke {
    if self.store.is_some() {
      eprintln!("{what}");
      self.unmade.store(true, Ordering::Relaxed);
    }

    Broke {
      what,
      excusable: false,
      signal: None,
      over: None,
    }
  }

  // A line naming a laid tree names the checkout it stands for.
  fn real(&self, line: &str) -> String {
    line.replace(&*self.folder.path.to_string_lossy(), "")
  }

  // `run`, with a line saying it still builds every standing interval.
  fn standing<T>(&self, name: &str, run: impl FnOnce() -> T) -> T {
    let every = Duration::from_secs(SUITE.numbers.check_standing_seconds);
    let started = Instant::now();
    let (ran, ended) = mpsc::channel::<()>();

    std::thread::scope(|scope| {
      scope.spawn(move || {
        while ended.recv_timeout(every) == Err(mpsc::RecvTimeoutError::Timeout) {
          (self.ask.say)(&fill_shown(
            &DEPENDENTS.consumers.standing,
            &[("name", &name), ("seconds", &started.elapsed().as_secs())],
          ));
        }
      });

      let done = run();

      drop(ran);
      done
    })
  }

  // A consumer at the change's commit, and where it does not build, the same before the change: one broken
  // then already does not block.
  fn attempt(&self, consumer: &Consumer, had: &InTurn<'_>) -> Result<Outcome, Option<i32>> {
    let own = |source: &Source| source.name == consumer.name;
    let moved = |source: &Source| self.changed(&source.name).is_some() || own(source);

    // The consumer's lock as its commit holds it, whatever an earlier attempt wrote.
    self.lay(At::Head, &own).map_err(|why| self.ended_at_fault(why))?;

    // A tree left half laid is not built; the caller reads the stop, not what this answers.
    if self.ask.stop.raised() {
      return Err(None);
    }

    let broke = match self.build(consumer, At::Head, had) {
      Ok(()) => return Ok(Outcome::Passed),
      Err(Broke {
        over: Some(reached),
        ..
      }) => return Ok(Outcome::over_ceiling(&reached)),
      Err(Broke {
        signal: Some(signal),
        ..
      }) => return Err(Some(signal)),
      Err(broke) => broke,
    };

    if !broke.excusable {
      return Ok(Outcome::Failed(broke.what));
    }

    let before = self.lay(At::Base, &moved).map(|()| self.build(consumer, At::Base, had));
    let restored = self.lay(At::Head, &moved);

    match before.and_then(|built| restored.map(|()| built)) {
      Err(why) if self.store.is_some() => Err(self.ended_at_fault(why)),
      Err(why) => Ok(Outcome::Failed(format!("{}; {why}", broke.what))),
      Ok(Err(Broke {
        over: Some(reached),
        ..
      })) => Ok(Outcome::over_ceiling(&reached)),
      Ok(Err(Broke {
        signal: Some(signal),
        ..
      })) => Err(Some(signal)),
      Ok(Err(Broke {
        excusable: true, ..
      })) => Ok(Outcome::AlreadyBroken(broke.what)),
      Ok(_) => Ok(Outcome::Failed(broke.what)),
    }
  }

  fn ended_at_fault(&self, why: String) -> Option<i32> {
    // Said as a failure only where this machine's check is the one that counts.
    if self.store.is_some() {
      eprintln!("{why}");
    } else {
      (self.ask.say)(&fill_marks(&DEPENDENTS.consumers.unchecked, &[("why", &why)]));
    }

    self.unmade.store(true, Ordering::Relaxed);
    None
  }

  // Every consumer in turn, after those it reads; what `outcomes` already holds as passed is kept.
  fn build_all(&self, had: &InTurn<'_>, outcomes: &mut BTreeMap<String, Outcome>) -> RunEnd {
    let words = &DEPENDENTS.consumers;

    // A run again after a kill keeps what passed and asks the rest anew.
    outcomes.retain(|_, one| matches!(one, Outcome::Passed | Outcome::AlreadyBroken(_)));

    for consumer in &self.consumers {
      if self.ask.stop.raised() {
        break;
      }

      if outcomes.contains_key(&consumer.name) {
        continue;
      }

      let broken = consumer.reads.iter().find(|read| {
        matches!(
          outcomes.get(*read),
          Some(Outcome::Failed(_) | Outcome::Skipped(_) | Outcome::OverCeiling { .. })
        )
      });

      if let Some(read) = broken {
        outcomes.insert(consumer.name.clone(), Outcome::Skipped(read.clone()));
        continue;
      }

      // Looked at again here: another check may have built it while this one waited.
      if self.passes.covers(&consumer.name) {
        say_already(self.ask, &consumer.name);
        outcomes.insert(consumer.name.clone(), Outcome::Passed);
        continue;
      }

      // The check has failed already, so nothing more is built; a reader of what failed is still told.
      if outcomes.values().any(|one| matches!(one, Outcome::Failed(_))) {
        continue;
      }

      match self.attempt(consumer, had) {
        Ok(outcome @ Outcome::Passed) => {
          self.passes.keep(&consumer.name);
          (self.ask.say)(&fill_marks(&words.passed, &[("name", &consumer.name)]));
          outcomes.insert(consumer.name.clone(), outcome);
        }
        // What a stop ended or half laid reads as no failure of the consumer's.
        _ if self.ask.stop.raised() => {
          return RunEnd {
            code: Some(i32::from(NOT_RUN_EXIT_CODE)),
            signal: None,
          };
        }
        Ok(outcome) => {
          outcomes.insert(consumer.name.clone(), outcome);
        }
        Err(signal) => {
          return RunEnd {
            code: signal.is_none().then_some(1),
            signal,
          };
        }
      }
    }

    RunEnd {
      code: Some(i32::from(
        outcomes
          .values()
          .any(|one| matches!(one, Outcome::Failed(_) | Outcome::OverCeiling { .. })),
      )),
      signal: None,
    }
  }
}

/// The closing lines: every consumer that did not build, then the log, kept apart where one blocks.
pub(crate) fn ended(
  changed: &[Changed],
  consumers: &[Consumer],
  outcomes: &BTreeMap<String, Outcome>,
  log: &Path,
  code: u8,
  stopped: bool,
  unmade: bool,
) -> ConsumersChecked {
  let words = &DEPENDENTS.consumers;
  let mut lines = Vec::new();
  let mut failed = false;
  let mut over_ceiling = false;

  for consumer in consumers {
    let name = consumer.name.as_str();
    let against = consumer
      .changed
      .iter()
      .filter_map(|repository| changed.iter().find(|one| one.name == *repository))
      .map(|changed| {
        let commit = changed.head.get(..12).unwrap_or(&changed.head);

        fill_marks(&words.against, &[("repository", &changed.name), ("commit", commit)])
      })
      .collect::<Vec<_>>()
      .join(&words.against_joiner);

    match outcomes.get(name) {
      Some(Outcome::Failed(what)) => {
        failed = true;
        lines.push(fill_marks(&words.failed, &[("name", name), ("against", &against), ("what", what)]));
      }
      Some(Outcome::AlreadyBroken(what)) => lines.push(fill_marks(
        &words.already_broken,
        &[("name", name), ("against", &against), ("what", what)],
      )),
      Some(Outcome::Skipped(reads)) => {
        lines.push(fill_marks(&words.skipped, &[("name", name), ("reads", reads)]));
      }
      Some(Outcome::OverCeiling { ceiling, fence }) => {
        over_ceiling = true;
        lines.push(fill_marks(
          &words.over_ceiling,
          &[("name", name), ("against", &against), ("ceiling", ceiling), ("fence", fence)],
        ));
      }
      Some(Outcome::Passed) | None => {}
    }
  }

  let unbuilt: Vec<&str> = consumers
    .iter()
    .map(|one| one.name.as_str())
    .filter(|name| !outcomes.contains_key(*name))
    .collect();

  let blocked = failed || over_ceiling || unmade;

  if !unbuilt.is_empty() && (blocked || stopped) {
    lines.push(unbuilt_line(&unbuilt));
  }

  // A consumer with no outcome was never built, so nothing is known to pass.
  let code = if blocked {
    1
  } else if !unbuilt.is_empty() {
    NOT_RUN_EXIT_CODE
  } else {
    code
  };

  if blocked {
    let kept = kept_log(log);

    if std::fs::copy(log, &kept).is_ok() {
      lines.push(fill_shown(&SUITE.check.kept, &[("path", &local_path(&kept).display())]));
    }
  }

  lines.push(fill_shown(&SUITE.check.log, &[("path", &local_path(log).display())]));
  ConsumersChecked {
    code,
    lines,
    over_ceiling_alone: over_ceiling && !failed && !unmade,
  }
}

/// What mending the consumers' locks on main came to: the code it ends with, and a line for each consumer
/// whose lock it pushed or could not.
pub fn mend_consumers(ask: &ConsumerAsk<'_>) -> ConsumersChecked {
  // The change has landed by now, so a fault here is told in words no merge reads as its refusal.
  mended_on_main(ask).unwrap_or_else(|why| ConsumersChecked {
    code: 1,
    lines: vec![fill_marks(&DEPENDENTS.locks.unmade, &[("why", &why)])],
    ..ConsumersChecked::default()
  })
}

fn mended_on_main(ask: &ConsumerAsk<'_>) -> Result<ConsumersChecked, String> {
  let words = &DEPENDENTS.locks;
  // The change as its remote's main now holds it, which is what the consumers build against from here on.
  let changed = ask
    .changed
    .iter()
    .map(|one| {
      let repository = Repository::read(&one.checkout).map_err(|refusal| refusal.to_string())?;
      let main = MainBranch::new(&one.checkout, &repository.declaration.check.main);

      main.fetch()?;
      Ok(Changed {
        head: main.published_head()?,
        ..one.clone()
      })
    })
    .collect::<Result<Vec<_>, String>>()?;
  let ask = &ConsumerAsk {
    changed: &changed,
    ..*ask
  };
  let registry = registry_path(ask.data_root, ask.env)?;
  let selected = || affected_consumers(ask.changed, &registry, ask.env).map_err(|fault| fault.to_string());
  let none = |mut lines: Vec<String>| {
    lines.push(words.none.clone());
    Ok(ConsumersChecked {
      code: 0,
      lines,
      ..ConsumersChecked::default()
    })
  };
  let not_had = || {
    Ok(ConsumersChecked {
      code: NOT_RUN_EXIT_CODE,
      lines: Vec::new(),
      ..ConsumersChecked::default()
    })
  };
  let first = selected()?;

  if first.consumers.is_empty() {
    return none(told_unread(&first.unread, ask.changed)?);
  }

  let unfetched = fetch_registered(ask, &registry)?;
  let mut lines;
  let mut failed = false;
  let mut behind = Vec::new();
  let all_read;

  // Which locks need a commit is read first, and the folder let go: a close of a consumer holds that
  // consumer's close line while its own check waits for the folder, so no line is waited for while it is held.
  {
    let Some(folder) = take_folder(ask)? else {
      return not_had();
    };
    let reached = selected()?;

    lines = told_unread(&reached.unread, ask.changed)?;
    all_read = lines.is_empty();

    let mut laid = Laid::new(ask, reached, folder, Locks::of(ask.changed));

    laid.lay_published()?;

    for consumer in &laid.consumers {
      let name = consumer.name.as_str();
      let left = |why: &str| fill_marks(&words.left, &[("name", name), ("why", why)]);

      let mend = laid.mend(&laid.tree(name)?, At::Head);

      match (&mend, mend.said()) {
        (Mend::Unmendable(_), Some(why)) => {
          failed = true;
          lines.push(left(&laid.real(&why)));
        }
        (Mend::Mended(_), _) if !laid.reads_any(&unfetched) => behind.push(laid.source(name)?.clone()),
        (Mend::Mended(_), _) => {
          failed = true;
          lines.push(left(&words.unfetched));
        }
        _ => {}
      }
    }
  }

  let mut not_run = false;

  for source in &behind {
    // A consumer's fault is its own line: the commits already pushed are told whatever comes after them.
    match push_lock(ask, &registry, source).unwrap_or_else(Pushed::Left) {
      Pushed::Line(line) => lines.push(line),
      Pushed::Left(why) => {
        failed = true;
        lines.push(fill_marks(&words.left, &[("name", &source.name), ("why", &why)]));
      }
      Pushed::NotRun => {
        not_run = true;
        break;
      }
    }
  }

  if behind.is_empty() && !failed && all_read {
    lines.push(words.none.clone());
  }

  let code = if failed {
    1
  } else if not_run {
    NOT_RUN_EXIT_CODE
  } else {
    0
  };

  Ok(ConsumersChecked {
    code,
    lines,
    ..ConsumersChecked::default()
  })
}

// What pushing one consumer's lock came to.
pub(crate) enum Pushed {
  Line(String),
  Left(String),
  NotRun,
}

// One consumer's lock committed onto its main from that repository's close line, a consumers folder held only
// while the commit is made.
fn push_lock(ask: &ConsumerAsk<'_>, registry: &Path, source: &Source) -> Result<Pushed, String> {
  let repository = Repository::read(&source.checkout).map_err(|refusal| refusal.to_string())?;
  let main = MainBranch::new(&source.root, &repository.declaration.check.main);
  // Stood as the root, which holds every commit its trees make, for the close behind to fetch from.
  let line = close_line_of(ask.data_root, &source.root)
    .ok_or_else(|| format!("{} is no checkout of a git repository", source.root.display()))?;

  // Selected once: a main of this machine's that has parted from the remote's since would leave the consumer out.
  let reached = affected_consumers(ask.changed, registry, ask.env).map_err(|fault| fault.to_string())?;

  push_in_line(line, ask.env, ask.stop, &|line| (ask.say)(line), &main, |base, from| {
    let Some(folder) = take_folder(ask)? else {
      return Ok(Made::Ends(Pushed::NotRun));
    };

    Laid::new(ask, reached.clone(), folder, Locks::of(ask.changed)).commit_lock(
      &source.name,
      registry,
      base,
      from,
    )
  })
}

impl Laid<'_> {
  fn source(&self, name: &str) -> Result<&Source, String> {
    self
      .sources
      .iter()
      .find(|one| one.name == name)
      .ok_or_else(|| format!("{name} was not selected to be laid"))
  }

  fn reads_any(&self, repositories: &BTreeSet<String>) -> bool {
    self.sources.iter().any(|source| repositories.contains(&source.name))
  }

  // Every tree laid at its main as the remote holds it: a commit this machine alone has is nobody's to push.
  fn lay_published(&mut self) -> Result<(), String> {
    for source in &mut self.sources {
      let repository = Repository::read(&source.root).map_err(|refusal| refusal.to_string())?;

      source.commit = MainBranch::new(&source.root, &repository.declaration.check.main).published_head()?;
    }

    self.lay(At::Head, &|_| true)
  }

  // The consumer's lock mended over `base` and committed there; `from` is a checkout holding that commit, where
  // a close ahead made it.
  fn commit_lock(
    &mut self,
    name: &str,
    registry: &Path,
    base: &str,
    from: Option<&str>,
  ) -> Result<Made, String> {
    let words = &DEPENDENTS.locks;
    let left = |why: String| Ok(Made::Ends(Pushed::Left(why)));

    // Fetched first, so whatever this comes to, the close behind finds `base` in the root it is told of.
    if let Some(from) = from {
      let source = self.source(name)?;

      // A commit a close ahead has not pushed is on no branch, so it is fetched by its id.
      if !git_succeeds(&source.root, &["cat-file", "-e", &format!("{base}^{{commit}}")]) {
        git_said(&source.root, &["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", from, base])?;
      }
    }

    // Every main read again: a sibling may have moved while the line was waited for.
    if self.reads_any(&fetch_registered(self.ask, registry)?) {
      return left(words.unfetched.clone());
    }

    self.lay_published()?;

    if self.source(name)?.commit != base {
      self
        .sources
        .iter_mut()
        .filter(|one| one.name == name)
        .for_each(|one| base.clone_into(&mut one.commit));
      // Every tree again: laying an outer one takes away a tree nested in it.
      self.lay(At::Head, &|_| true)?;
    }

    let tree = self.tree(name)?;
    let current = || Ok(Made::Ends(Pushed::Line(fill_marks(&words.current, &[("name", name)]))));
    let mend = self.mend(&tree, At::Head);
    let lock = match &mend {
      Mend::Unneeded => return current(),
      Mend::Unmendable(_) => return left(self.real(&mend.said().unwrap_or_default())),
      Mend::Mended(mended) => mended.lock.to_string_lossy().into_owned(),
    };

    // A lock the repository does not track is its builds' own.
    if !git_succeeds(&tree, &["ls-files", "--error-unmatch", &lock]) {
      return current();
    }

    if let Err(broke) = self.shared_versions(&tree) {
      return left(broke.what);
    }

    let repositories: Vec<&str> = self.ask.changed.iter().map(|one| one.name.as_str()).collect();
    let message = fill_marks(&words.message, &[("repositories", &repositories.join(", "))]);
    let commit = git_said(&tree, &["commit", "--quiet", "-m", &message, "--", &lock])
      .and_then(|_| git_said(&tree, &["rev-parse", "HEAD"]))?;
    let pushed = Pushed::Line(fill_marks(
      &words.pushed,
      &[("name", name), ("commit", &commit), ("lock", &self.real(&lock))],
    ));

    Ok(Made::Commit { commit, pushed })
  }
}

// What a git command in `at` printed, or why it failed.
pub(crate) fn git_said(at: &Path, args: &[&str]) -> Result<String, String> {
  let line: Vec<String> = std::iter::once("git").chain(args.iter().copied()).map(str::to_owned).collect();
  let ran = run_quiet(&line, Some(at));

  if ran.ok {
    Ok(ran.out.trim().to_owned())
  } else {
    Err(format!("{}: {}", at.display(), ran.out))
  }
}

fn git_succeeds(at: &Path, args: &[&str]) -> bool {
  let line: Vec<String> = std::iter::once("git").chain(args.iter().copied()).map(str::to_owned).collect();

  at.is_dir() && run_quiet(&line, Some(at)).ok
}

// The commit held by the repository at `at` the tree is a worktree of, fetched from the checkout holding it
// where it is not: a change made in a clone of its own.
pub(crate) fn hold_commit(source: &Source, at: &Path, commit: &str) -> Result<(), String> {
  let held = format!("{commit}^{{commit}}");

  if git_succeeds(at, &["cat-file", "-e", &held]) {
    return Ok(());
  }

  let checkout = source.checkout.to_string_lossy();
  let line =
    ["git", "fetch", "--quiet", "--no-tags", "--no-write-fetch-head", &checkout, "HEAD"].map(str::to_owned);
  let fetched = run_quiet(&line, Some(at));

  if fetched.ok && git_succeeds(at, &["cat-file", "-e", &held]) {
    return Ok(());
  }

  Err(format!("{} does not hold {commit}: {}", at.display(), fetched.out))
}

// The first error of a build's output, the place it names first: what the languages read, else its first error
// line, else how it ended.
fn first_error(output: &str, ended: RunEnd) -> String {
  if let Some(named) = failures_of_log(&LANGUAGES, output).first() {
    let line = named.lines().next().unwrap_or_default();

    return match line.strip_suffix(')').and_then(|line| line.rsplit_once(" (")) {
      Some((said, place)) => format!("{place} {said}"),
      None => line.to_owned(),
    };
  }

  output
    .lines()
    .find(|line| line.starts_with("error"))
    .map_or_else(|| fill_marks(&DEPENDENTS.consumers.no_said, &[("end", &ended.words())]), str::to_owned)
}
