//! Whether a step that failed did so because another repository's service was restarting: read off the units
//! the other live releases restart, as the service manager holds them, and the step run again where one was
//! (docs/deploy.md, 「A step that fails while another service restarts」).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::turn::Env;
use tokio::time::Instant;

use crate::boot::ask_health;
use crate::live::{LiveRelease, live_releases};
use crate::run::Ran;
use crate::tree::{UnitMark, marked_units, unit_links};

/// The judge's fixed times and counts.
#[derive(Debug, Clone, Copy)]
pub struct OthersPace {
  /// How long before a failed try a unit may have become active and still excuse it, and how long a unit
  /// with no declared health has been active once it counts as back.
  pub start: Duration,
  /// How many times systemd may have brought a unit back before it excuses nothing.
  pub falls: u32,
  /// How long a deployment waits for restarting services, from the first failure excused.
  pub limit: Duration,
  pub poll: Duration,
}

impl Default for OthersPace {
  fn default() -> Self {
    let numbers = &DEPLOY.numbers;

    Self {
      start: Duration::from_secs(numbers.other_start_seconds),
      falls: numbers.other_falls,
      limit: Duration::from_secs(numbers.other_wait_seconds),
      poll: Duration::from_secs(numbers.other_poll_seconds),
    }
  }
}

/// What a failure comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
  /// The services that excused it are back.
  TryAgain,
  OwnFault,
  /// The limit passed with these units still not back.
  RanOut(Vec<String>),
}

/// What a judged try reaches the machine through.
pub struct Judging<'a> {
  pub run: &'a dyn Fn(&[String]) -> Ran,
  pub now_ms: &'a dyn Fn() -> i64,
  pub say: &'a dyn Fn(&str),
}

/// A try that failed for good, with the units the limit passed waiting for, where it did.
#[derive(Debug)]
pub struct Failed<E> {
  pub why: E,
  pub waited_for: Option<String>,
}

// A unit another repository's release restarts, with what says it is back.
struct Other {
  unit: String,
  health: Option<String>,
  tree: PathBuf,
}

// One unit as the service manager holds it.
struct Shown {
  active: String,
  since_ms: i64,
  falls: u32,
}

impl Shown {
  fn changing(&self) -> bool {
    matches!(self.active.as_str(), "activating" | "deactivating")
  }
}

/// One deployment's judge: the starts that have excused a try and the limit carry from each failure to the
/// next.
pub struct Others<'a> {
  own_tree: &'a Path,
  checkouts: &'a [PathBuf],
  env: &'a Env,
  unit_dir: &'a Path,
  pace: OthersPace,
  // Each unit and the start of it that has excused a try.
  used: BTreeSet<(String, i64)>,
  deadline: Option<Instant>,
}

impl<'a> Others<'a> {
  /// The judge of the deployment whose deploy tree is `own_tree`, over the other live releases of the
  /// checkouts given.
  pub fn new(
    own_tree: &'a Path,
    checkouts: &'a [PathBuf],
    env: &'a Env,
    unit_dir: &'a Path,
    pace: Option<OthersPace>,
  ) -> Self {
    Self {
      own_tree,
      checkouts,
      env,
      unit_dir,
      pace: pace.unwrap_or_default(),
      used: BTreeSet::new(),
      deadline: None,
    }
  }

  /// Makes the try named `what`, and again each time it fails while another service was restarting.
  pub async fn retried<T, E>(
    &mut self,
    hands: &Judging<'_>,
    what: &str,
    mut attempt: impl AsyncFnMut() -> Result<T, E>,
  ) -> Result<T, Failed<E>> {
    loop {
      let began_ms = (hands.now_ms)();
      let why = match attempt().await {
        Ok(done) => return Ok(done),
        Err(why) => why,
      };
      let waiting = |names: &[String]| {
        let names = names.join(", ");

        (hands.say)(&fill_marks(&DEPLOY.run.others_waiting, &[("what", what), ("names", &names)]));
      };
      let waited_for = match self.judge(hands.run, hands.now_ms, began_ms, &waiting).await {
        Verdict::TryAgain => continue,
        Verdict::OwnFault => None,
        Verdict::RanOut(names) => Some(names.join(", ")),
      };

      return Err(Failed { why, waited_for });
    }
  }

  /// Judges a try that began at `began_ms` and failed. Where another service excuses it, `waiting` is told
  /// the units waited for and the answer comes once they are back or the limit has passed.
  pub async fn judge(
    &mut self,
    run: &dyn Fn(&[String]) -> Ran,
    now_ms: &dyn Fn() -> i64,
    began_ms: i64,
    waiting: &dyn Fn(&[String]),
  ) -> Verdict {
    let others = self.others();
    let Some(shown) = show(run, &others) else {
      return Verdict::OwnFault;
    };
    let recent_ms = began_ms.saturating_sub(millis(self.pace.start));
    let excusing: Vec<Other> = others
      .into_iter()
      .filter(|other| shown.get(&other.unit).is_some_and(|now| self.excuses(&other.unit, now, recent_ms)))
      .collect();

    if excusing.is_empty() {
      return Verdict::OwnFault;
    }

    let names: Vec<String> = excusing.iter().map(|other| other.unit.clone()).collect();
    let limit = self.pace.limit;
    let deadline = *self.deadline.get_or_insert_with(|| Instant::now() + limit);

    if Instant::now() >= deadline {
      return Verdict::RanOut(names);
    }

    waiting(&names);
    self.wait(run, now_ms, &excusing, deadline).await
  }

  fn excuses(&self, unit: &str, now: &Shown, recent_ms: i64) -> bool {
    if now.falls > self.pace.falls {
      return false;
    }

    // A unit still changing shows the start before this one, which says nothing of this one.
    now.changing() || (now.since_ms >= recent_ms && !self.used.contains(&(unit.to_owned(), now.since_ms)))
  }

  // Looks until every unit is back, keeping the start each came back by as one that has excused a try.
  async fn wait(
    &mut self,
    run: &dyn Fn(&[String]) -> Ran,
    now_ms: &dyn Fn() -> i64,
    excusing: &[Other],
    deadline: Instant,
  ) -> Verdict {
    let mut back: BTreeMap<&str, i64> = BTreeMap::new();

    loop {
      let shown = show(run, excusing).unwrap_or_default();

      for other in excusing {
        let Some(now) = shown.get(&other.unit).filter(|now| now.active == "active") else {
          back.remove(other.unit.as_str());
          continue;
        };
        let answers = match &other.health {
          Some(health) => {
            let ask = ask_health(health.clone(), other.tree.clone());

            tokio::time::timeout_at(deadline, ask).await.is_ok_and(|(answered, _)| answered)
          }
          None => now_ms().saturating_sub(now.since_ms) >= millis(self.pace.start),
        };

        if answers {
          back.insert(&other.unit, now.since_ms);
        } else {
          back.remove(other.unit.as_str());
        }
      }

      if back.len() == excusing.len() {
        self.used.extend(back.into_iter().map(|(unit, since)| (unit.to_owned(), since)));

        return Verdict::TryAgain;
      }

      if Instant::now() >= deadline {
        let out = excusing.iter().filter(|other| !back.contains_key(other.unit.as_str()));

        return Verdict::RanOut(out.map(|other| other.unit.clone()).collect());
      }

      tokio::time::sleep_until(deadline.min(Instant::now() + self.pace.poll)).await;
    }
  }

  // The units every other live release has linked into its own deploy tree and marks to be restarted.
  fn others(&self) -> Vec<Other> {
    let links = unit_links(self.unit_dir);
    // A declaration that does not read is the hold wait's to warn of.
    let live = live_releases(self.checkouts, self.env, &mut |_, _| {});

    live
      .iter()
      .filter(|release| release.tree != self.own_tree)
      .flat_map(|release| {
        links.iter().filter_map(|link| {
          let mark = restarted_as(release, &link.target)?;
          // The declared health speaks for the `bot` unit alone.
          let health = release.declaration.deploy.health.clone().filter(|_| mark == UnitMark::Bot);

          Some(Other {
            unit: link.name.clone(),
            health,
            tree: release.tree.clone(),
          })
        })
      })
      .collect()
  }
}

// The mark under which a deployment of the release restarts the unit file's service, none where it does not.
fn restarted_as(release: &LiveRelease, file: &Path) -> Option<UnitMark> {
  let path = file.strip_prefix(&release.tree).ok()?;
  let tracked = [path.to_string_lossy().into_owned()];
  let read = |_: &str| std::fs::read_to_string(file).unwrap_or_default();

  [UnitMark::Bot, UnitMark::Restart, UnitMark::Binary]
    .into_iter()
    .find(|&mark| !marked_units(&tracked, &read, ".service", mark).is_empty())
}

// The units as the service manager holds them, by their ids; none where it would not say.
fn show(run: &dyn Fn(&[String]) -> Ran, others: &[Other]) -> Option<BTreeMap<String, Shown>> {
  if others.is_empty() {
    return Some(BTreeMap::new());
  }

  let mut line: Vec<String> = [
    "systemctl",
    "--user",
    "show",
    "--timestamp=unix",
    "-p",
    "Id,ActiveState,ActiveEnterTimestamp,NRestarts",
  ]
  .map(str::to_owned)
  .to_vec();

  line.extend(others.iter().map(|other| other.unit.clone()));

  let shown = run(&line);

  if !shown.ok {
    return None;
  }

  // `systemctl show` prints `Name=value` lines, a block a unit, its own listing rather than a file format
  // any reader is kept for.
  let units = shown.out.split("\n\n").filter_map(|block| {
    let property =
      |name: &str| block.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('=')).map(str::trim);
    let since = property("ActiveEnterTimestamp")
      .and_then(|stamp| stamp.strip_prefix('@'))
      .and_then(|seconds| seconds.parse::<i64>().ok())
      .map_or(0, |seconds| seconds.saturating_mul(1000));

    Some((
      property("Id")?.to_owned(),
      Shown {
        active: property("ActiveState")?.to_owned(),
        since_ms: since,
        falls: property("NRestarts").and_then(|falls| falls.parse().ok()).unwrap_or(0),
      },
    ))
  });

  Some(units.collect())
}

fn millis(duration: Duration) -> i64 {
  i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}
