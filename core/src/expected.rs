//! What a run is expected to take on each machine (docs/boundary.md, 「Placement」), from the turns kept of its
//! own command and of every other.

use std::collections::BTreeMap;

use crate::policy::lanes::LANES;
use crate::turn_runs::TurnRun;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
// What keeps a command that ends at once from dividing by nothing.
const LEAST_SECONDS: f64 = 0.1;

// A command's recent run times on one machine: reusing, built from nothing, and not known to be either.
#[derive(Default)]
struct Times {
  reused: Vec<f64>,
  cold: Vec<f64>,
  unknown: Vec<f64>,
}

type Machines<'a> = BTreeMap<Option<&'a str>, Times>;

/// One run's expected seconds, by the machine's label: none for this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Expected {
  pace: BTreeMap<Option<String>, f64>,
  reused: f64,
  build: f64,
}

impl Expected {
  /// Read off `commands`, every command's kept turns with whether it is the run's own, those ended within the
  /// policy's days of `now`; `builds` where the run makes a build. None where no kept turn says how long its
  /// command takes, or, for one that builds, how long reused and from nothing. A turn not known to have built
  /// from nothing or not says nothing of a machine's pace, nor of a run that builds.
  pub fn of(commands: &[(bool, Vec<TurnRun>)], builds: bool, now: i64) -> Option<Self> {
    let since = now - i64::try_from(LANES.choice.days).unwrap_or(i64::MAX / DAY_MS) * DAY_MS;
    let read: Vec<(bool, Machines<'_>)> =
      commands.iter().map(|(own, runs)| (*own, machines_of(runs, since))).collect();
    let pace = paces(&read);
    let (_, own) = read.iter().find(|(own, _)| *own)?;
    let at_pace_one = |seconds: &dyn Fn(&Times) -> Option<f64>| {
      median(
        own
          .iter()
          .filter_map(|(machine, times)| seconds(times).map(|seconds| seconds / pace_of(&pace, *machine)))
          .collect(),
      )
    };
    let reused = at_pace_one(&|times| {
      let unknown = times.unknown.iter().filter(|_| !builds);

      median(times.reused.iter().chain(unknown).copied().collect())
    })?;
    let build = if builds {
      at_pace_one(&|times| Some((median(times.cold.clone())? - median(times.reused.clone())?).max(0.0)))?
    } else {
      0.0
    };

    Some(Self {
      pace,
      reused,
      build,
    })
  }

  /// The seconds the run takes on `machine`, where it `holds` the run's build or not.
  pub fn seconds(&self, machine: Option<&str>, holds: bool) -> f64 {
    let pace = self.pace.get(&machine.map(str::to_owned)).copied().unwrap_or(1.0);

    (self.reused + if holds { 0.0 } else { self.build }) * pace
  }
}

fn machines_of(runs: &[TurnRun], since: i64) -> Machines<'_> {
  let mut machines = Machines::new();

  for run in runs.iter().filter(|run| run.ended >= since) {
    let times = machines.entry(run.machine.as_deref()).or_default();
    let kept = match run.cold {
      Some(true) => &mut times.cold,
      Some(false) => &mut times.reused,
      None => &mut times.unknown,
    };

    kept.push(run.ran_seconds);
  }

  machines
}

// Each machine's pace: over the commands two or more machines have run often enough, the median of its reused
// seconds against the command's typical ones at pace 1. A command's typical time reads the paces found so far, so
// the rounds bring machines that ran different commands onto one scale; the middle machine then counts as 1.
fn paces(commands: &[(bool, Machines<'_>)]) -> BTreeMap<Option<String>, f64> {
  let shared: Vec<Vec<(Option<&str>, f64)>> = commands
    .iter()
    .map(|(_, machines)| {
      machines
        .iter()
        .filter(|(_, times)| times.reused.len() >= LANES.choice.least_runs)
        .filter_map(|(machine, times)| {
          median(times.reused.clone()).map(|seconds| (*machine, seconds.max(LEAST_SECONDS)))
        })
        .collect::<Vec<_>>()
    })
    .filter(|usual| usual.len() >= 2)
    .collect();
  let mut pace: BTreeMap<Option<&str>, f64> = BTreeMap::new();

  for _ in 0..LANES.choice.pace_rounds {
    let mut ratios: BTreeMap<Option<&str>, Vec<f64>> = BTreeMap::new();

    for usual in &shared {
      let at_pace_one = usual
        .iter()
        .map(|(machine, seconds)| seconds / pace.get(machine).copied().unwrap_or(1.0));
      let Some(typical) = median(at_pace_one.collect()) else { continue };

      for (machine, seconds) in usual {
        ratios.entry(*machine).or_default().push(seconds / typical);
      }
    }

    pace = ratios
      .into_iter()
      .filter_map(|(machine, ratios)| median(ratios).map(|pace| (machine, pace)))
      .collect();
  }

  let middle = median(pace.values().copied().collect()).unwrap_or(1.0);

  pace
    .into_iter()
    .map(|(machine, pace)| (machine.map(str::to_owned), pace / middle))
    .collect()
}

fn pace_of(pace: &BTreeMap<Option<String>, f64>, machine: Option<&str>) -> f64 {
  pace.get(&machine.map(str::to_owned)).copied().unwrap_or(1.0).max(f64::MIN_POSITIVE)
}

// The middle one, halfway between the two middle ones of an even number.
fn median(mut values: Vec<f64>) -> Option<f64> {
  values.sort_unstable_by(f64::total_cmp);

  let middle = values.len() / 2;
  let upper = *values.get(middle)?;

  Some(if values.len().is_multiple_of(2) {
    f64::midpoint(values[middle - 1], upper)
  } else {
    upper
  })
}
