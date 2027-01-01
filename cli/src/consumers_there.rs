//! The consumer check built on another machine (docs/boundary.md, 「`dependents`」): the check waiting on both
//! machines that sends it there, the plan `dependents --build` reads there, and the events it says on standard
//! output.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use bmo_testbed_core::placement::{PlaceAsk, kept_by_caller, runs_here};
use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Lane, NOT_RUN_EXIT_CODE, PlaceReason, Race, StaysKind, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_deploy::expansion::mirrored;
use bmo_testbed_deploy::run::run_quiet;
use bmo_testbed_suite::consumers::{Changed, Consumer, Reached, Source};
use serde::{Deserialize, Serialize};

use crate::consumer_passes::Passes;
use crate::consumers::{
  ConsumerAsk, ConsumersChecked, LOCK, Outcome, build_planned, checked_here, ended, in_reading_order,
  recorded_folder, told_unread, unbuilt_line,
};
use crate::own::called_from;
use crate::placement::{
  ConsumerTrees, MachinePlacement, Moved, Ordered, PLACEMENT_VARIABLE, PlacedMachines, ReadyBench, Sending,
};
use bmo_testbed_core::placement::Placement as _;

/// Everything another machine builds a consumer check from.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct BuildPlan {
  pub(crate) changed: Vec<PlannedChange>,
  pub(crate) consumers: Vec<PlannedConsumer>,
  pub(crate) sources: Vec<PlannedSource>,
  pub(crate) locks: Locks,
  /// The consumers already passed as they stand, which are not built.
  pub(crate) passed: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PlannedChange {
  pub(crate) name: String,
  pub(crate) base: String,
  pub(crate) head: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PlannedConsumer {
  pub(crate) name: String,
  pub(crate) reads: Vec<String>,
  pub(crate) changed: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PlannedSource {
  pub(crate) name: String,
  /// Where the repository stands on the planning machine.
  pub(crate) root: PathBuf,
  pub(crate) commit: String,
}

/// The lock texts of the changed repositories at the change's commits and before it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Locks {
  pub(crate) head: Vec<String>,
  pub(crate) base: Vec<String>,
}

impl Locks {
  /// A repository holding no lock on a side gives none there.
  pub(crate) fn of(changed: &[Changed]) -> Self {
    let held = |checkout: &Path, commit: &str| {
      let line = ["git", "show", &format!("{commit}:{LOCK}")].map(str::to_owned);
      let shown = run_quiet(&line, Some(checkout));

      shown.ok.then_some(shown.out)
    };

    Self {
      head: changed.iter().filter_map(|one| held(&one.checkout, &one.head)).collect(),
      base: changed.iter().filter_map(|one| held(&one.checkout, &one.base)).collect(),
    }
  }
}

impl BuildPlan {
  fn of(changed: &[Changed], reached: &Reached, passed: Vec<String>) -> Self {
    Self {
      changed: changed
        .iter()
        .map(|one| PlannedChange {
          name: one.name.clone(),
          base: one.base.clone(),
          head: one.head.clone(),
        })
        .collect(),
      consumers: reached
        .consumers
        .iter()
        .map(|one| PlannedConsumer {
          name: one.name.clone(),
          reads: one.reads.clone(),
          changed: one.changed.clone(),
        })
        .collect(),
      sources: reached
        .sources
        .iter()
        .map(|one| PlannedSource {
          name: one.name.clone(),
          root: one.root.clone(),
          commit: one.commit.clone(),
        })
        .collect(),
      locks: Locks::of(changed),
      passed,
    }
  }

  /// The plan's selection, each repository's commits read from its clone under `store`.
  pub(crate) fn reached(&self, store: &Path) -> Reached {
    Reached {
      consumers: self
        .consumers
        .iter()
        .map(|one| Consumer {
          name: one.name.clone(),
          reads: one.reads.clone(),
          changed: one.changed.clone(),
        })
        .collect(),
      sources: self
        .sources
        .iter()
        .map(|one| Source {
          name: one.name.clone(),
          root: one.root.clone(),
          checkout: mirrored(store, &one.root),
          commit: one.commit.clone(),
        })
        .collect(),
      unread: Vec::new(),
    }
  }

  // The changed repositories, whose checkouts stay on the planning machine: the plan carries their locks.
  fn changes(&self) -> Vec<Changed> {
    self
      .changed
      .iter()
      .map(|one| Changed {
        name: one.name.clone(),
        checkout: PathBuf::new(),
        base: one.base.clone(),
        head: one.head.clone(),
      })
      .collect()
  }
}

/// One line of the build's standard output.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub(crate) enum Event {
  Said { line: String },
  Passed { name: String },
  Ended(Built),
}

/// The end of a check that was made.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Built {
  pub(crate) code: u8,
  pub(crate) outcomes: BTreeMap<String, Outcome>,
  pub(crate) log: PathBuf,
}

/// A check that was not made: the code the command ends with, and why.
pub(crate) struct NotBuilt {
  pub(crate) code: u8,
  pub(crate) why: String,
}

/// The placed machines the check waits on beside this one; where it is only this machine's to build, why it
/// stays on one the order leaves out.
pub(crate) fn machine_waited_on(ask: &ConsumerAsk<'_>) -> Result<PlacedMachines, Option<StaysKind>> {
  let named = || PlacedMachines::named(ask.data_root, ask.env);

  if runs_here(ask.env) || ask.env.get(PLACEMENT_VARIABLE).is_some_and(|endpoint| !endpoint.is_empty()) {
    let kept =
      kept_by_caller(ask.env) && matches!(named(), Some(Ok(machines)) if machines.leaves_here_out());

    return Err(kept.then_some(StaysKind::Caller));
  }

  match named().ok_or(None)? {
    // The check is sent only to a machine, never to the runners.
    Ok(machines)
      if machines.moves() && machines.order.iter().any(|ordered| matches!(ordered, Ordered::Placed(_))) =>
    {
      Ok(machines)
    }
    Ok(machines) => Err(machines.leaves_here_out().then_some(StaysKind::NoPlace)),
    Err(why) => {
      eprintln!("{why}");
      Err(None)
    }
  }
}

// What one sending of the check made of this machine, and what has come back of it.
struct There {
  consumers: Vec<Consumer>,
  passes: Passes,
  notices: Vec<String>,
  passed: BTreeSet<String>,
  built: Option<Built>,
  // A line that is no event leaves the whole answer unread.
  garbled: bool,
  // The build's log as brought here, where what came back is a result.
  log: Option<PathBuf>,
}

impl There {
  fn hear(&mut self, ask: &ConsumerAsk<'_>, line: &[u8]) {
    match serde_json::from_slice::<Event>(line) {
      Ok(Event::Said { line }) => (ask.say)(&line),
      Ok(Event::Passed { name }) => {
        self.passes.keep(&name);
        self.passed.insert(name);
      }
      Ok(Event::Ended(built)) => self.built = Some(built),
      Err(why) => {
        eprintln!("{why}: {}", String::from_utf8_lossy(line).trim_end());
        self.garbled = true;
      }
    }
  }

  // Whether what came back is a result, its log then brought here.
  fn answered(&mut self, machine: &MachinePlacement) -> bool {
    let built = self.built.as_ref().filter(|_| !self.garbled);

    self.log = built.and_then(|built| machine.bring_run_log(&built.log.to_string_lossy()));
    self.log.is_some()
  }

  // The check as it ended there; none where what came back is no result.
  fn checked(&mut self, ask: &ConsumerAsk<'_>) -> Option<ConsumersChecked> {
    let log = self.log.take()?;
    let built = self.built.take()?;

    let mut checked = ended(
      ask.changed,
      &self.consumers,
      &built.outcomes,
      &log,
      built.code,
      ask.stop.raised(),
      false,
    );

    checked.lines.splice(0..0, self.notices.drain(..));
    Some(checked)
  }
}

// The consumers selected as they stand now, their trees sent to the machine and the plan laid beside them; none
// where nothing is left to send or the check was given up.
fn sent_there(
  machine: &MachinePlacement,
  ask: &ConsumerAsk<'_>,
  select: &dyn Fn() -> Result<Reached, String>,
  given_up: &(dyn Fn() -> bool + Sync),
) -> Result<Option<(There, ReadyBench, Vec<String>)>, String> {
  let reached = select()?;
  let notices = told_unread(&reached.unread, ask.changed)?;
  let passes = Passes::of(ask.changed, &reached, ask.data_root, ask.env);
  let names: Vec<String> = reached.consumers.iter().map(|one| one.name.clone()).collect();
  let passed: Vec<String> = names.iter().filter(|name| passes.covers(name)).cloned().collect();

  if passed.len() == names.len() {
    return Ok(None);
  }

  let plan =
    serde_json::to_vec(&BuildPlan::of(ask.changed, &reached, passed)).map_err(|why| why.to_string())?;
  let sent = machine.send_trees(&ConsumerTrees {
    sources: &reached.sources,
    consumers: &names,
    plan: &plan,
    env: ask.env,
    given_up,
  })?;

  Ok(sent.map(|(bench, words)| {
    let there = There {
      consumers: in_reading_order(reached.consumers),
      passes,
      notices,
      passed: BTreeSet::new(),
      built: None,
      garbled: false,
      log: None,
    };

    (there, bench, words)
  }))
}

/// The check waited for on every machine of the order, whichever has a seat for it first building it. Where what
/// comes back from there is no result of the consumers', it is built here from its beginning, or ends not run
/// where the run waits off this machine.
pub(crate) fn checked_on_both(
  machines: &PlacedMachines,
  ask: &ConsumerAsk<'_>,
  select: &(dyn Fn() -> Result<Reached, String> + Sync),
  names: &[&str],
  notices: Vec<String>,
) -> Result<ConsumersChecked, String> {
  let recorded = recorded_folder(ask.data_root)?;
  let holder = &DEPENDENTS.consumers.holder;
  let command = std::slice::from_ref(holder);
  let place = PlaceAsk {
    asked: Instant::now(),
    command,
    adapter: None,
    lane: Lane::Wide,
    programs: &[],
    cwd: recorded.clone(),
    env: ask.env,
    turn: Some(holder),
    invocation: None,
    begun: None,
    build: None,
  };
  // What each machine the check was sent to has said, by its place in the settings.
  let there: Mutex<BTreeMap<usize, There>> = Mutex::default();
  let heard = || there.lock().unwrap_or_else(PoisonError::into_inner);
  let made = |machine: &MachinePlacement, at: usize, race: &Race| {
    let given_up = || race.side().is_some() || ask.stop.raised();
    let sent = sent_there(machine, ask, select, &given_up).unwrap_or_else(|why| {
      let marks = [("machine", machine.settings.label()), ("said", why.as_str())];

      // A sending given up for another machine's run is no fault of this one.
      if race.side().is_none() {
        eprintln!("{}", fill_marks(&LANES.placed.stayed_unready, &marks));
      }

      None
    });
    let (sent, bench, words) = sent.ok_or_else(|| PlaceReason::Unsendable {
      why: LANES.placed.not_sent.clone(),
    })?;

    heard().insert(at, sent);
    Ok((bench, words))
  };
  let out = |at: usize, line: &[u8]| {
    if let Some(there) = heard().get_mut(&at) {
      there.hear(ask, line);
    }
  };
  let answered =
    |at: usize| heard().get_mut(&at).is_some_and(|there| there.answered(&machines.machines[at]));
  let mut here = None;
  let moved = machines.moving(
    &place,
    &mut |race| here = Some(checked_here(ask, select, names, notices.clone(), race)),
    Some(&Sending {
      made: &made,
      setup: false,
      stop: ask.stop,
      out: Some(&out),
      answered: Some(&answered),
    }),
  );
  let at = match moved {
    Moved::There(_, at) => at,
    Moved::Here => {
      let race = machines.kept_race(StaysKind::NoPlace);

      return here.unwrap_or_else(|| checked_here(ask, select, names, notices, &race));
    }
    Moved::Nowhere => return Ok(unrun(&std::mem::take(&mut *heard()), names, notices)),
  };
  let mut sent = std::mem::take(&mut *heard());

  if let Some(checked) = sent.get_mut(&at).and_then(|sent| sent.checked(ask)) {
    return Ok(checked);
  }

  if ask.stop.raised() || machines.waits_off() {
    return Ok(unrun(&sent, names, notices));
  }

  checked_here(ask, select, names, notices, &machines.kept_race(StaysKind::NoPlace))
}

// The check of consumers no place finished and this machine does not take up, with those none of them built.
fn unrun(sent: &BTreeMap<usize, There>, names: &[&str], mut lines: Vec<String>) -> ConsumersChecked {
  let passed =
    |name: &str| sent.values().any(|sent| sent.passed.contains(name) || sent.passes.covers(name));
  let unbuilt: Vec<&str> = names.iter().copied().filter(|name| !passed(name)).collect();

  if !unbuilt.is_empty() {
    lines.push(unbuilt_line(&unbuilt));
  }

  ConsumersChecked {
    code: NOT_RUN_EXIT_CODE,
    lines,
    ..ConsumersChecked::default()
  }
}

/// One event written as one line.
pub(crate) fn tell(event: &Event) {
  match serde_json::to_string(event) {
    Ok(line) => println!("{line}"),
    Err(why) => eprintln!("{why}"),
  }
}

/// `dependents --build`: the plan in `file` built over the clones in the folder the words were given in.
pub(crate) fn build(file: &str) -> u8 {
  let base = called_from();
  let path = base.join(file);
  let read = std::fs::read(&path)
    .map_err(|why| why.to_string())
    .and_then(|text| serde_json::from_slice::<BuildPlan>(&text).map_err(|why| why.to_string()))
    .and_then(|plan| {
      let store = std::fs::canonicalize(&base).map_err(|why| why.to_string())?;

      Ok((plan, store))
    });
  let (plan, store) = match read {
    Ok(read) => read,
    Err(why) => {
      let words = &DEPENDENTS.consumers.unplanned;

      eprintln!("{}", fill_shown(words, &[("path", &path.display()), ("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };
  let ask = ConsumerAsk {
    changed: &plan.changes(),
    data_root: &data_root(),
    env: &process_env(),
    say: &|line| {
      tell(&Event::Said {
        line: line.to_owned(),
      })
    },
    stop: &Stop::default(),
  };

  match build_planned(&plan, &store, &ask) {
    Ok(built) => {
      let code = built.code;

      tell(&Event::Ended(built));
      code
    }
    Err(not) => {
      eprintln!("{}", not.why);
      not.code
    }
  }
}
