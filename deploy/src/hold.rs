//! The holds a deployment waits on before it swaps releases (docs/deploy.md, 「A deployment that waits on a
//! hold」): each read off the live releases of the registry's checkouts, asked where the deploying repository is
//! one the hold names, and waited on until none stands or the deployment is urgent.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_client::{DeploymentHold, DeploymentUrgent};
use bmo_testbed_core::declaration::{Declaration, DeployHold, DeployLean, Repository, same_name};
use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::turn::Env;
use tokio::time::Instant;

use crate::boot::group_output;
use crate::deployment::DeployPlaces;
use crate::line::FirstMark;
use crate::unit::first_chars;

/// Who made a deployment urgent and why, as its record keeps it.
pub fn urgent_of(mark: &FirstMark) -> DeploymentUrgent {
  DeploymentUrgent {
    by: mark.by.clone(),
    why: mark.why.clone(),
  }
}

/// How often a held deployment asks again, and how long one ask may take.
#[derive(Debug, Clone, Copy)]
pub struct HoldPace {
  pub poll: Duration,
  pub ask: Duration,
}

impl Default for HoldPace {
  fn default() -> Self {
    Self {
      poll: Duration::from_secs(DEPLOY.numbers.hold_poll_seconds),
      ask: Duration::from_secs(DEPLOY.numbers.hold_ask_seconds),
    }
  }
}

/// What a waiting deployment tells and hears.
pub trait HoldTeller {
  fn say(&self, line: &str);
  fn warn(&self, line: String);
  /// The holds waited on now, told where they change; none once the wait is over.
  fn held(&self, holds: &[DeploymentHold]);
  /// The urgent mark left for the deployment, none where none was.
  fn urgent_mark(&self) -> Option<FirstMark>;
  fn made_urgent(&self, urgent: &DeploymentUrgent);
  fn now_ms(&self) -> i64;
  /// The deployment's unit, which `deploy urgent` names.
  fn unit(&self) -> Option<&str>;
}

// What one ask of a hold's command answered.
enum Answered {
  Free,
  Holds(String),
  Unknown(String),
}

// What one live release declares of the holds.
struct Declared {
  repository: String,
  release: PathBuf,
  holds: Vec<DeployHold>,
  leans: Vec<DeployLean>,
}

/// One deployment's waits on the holds: what it knows of them carries from each wait to the next.
pub struct HoldWatch<'a> {
  repository: String,
  checkouts: &'a [PathBuf],
  env: &'a Env,
  pace: HoldPace,
  urgent: bool,
  // The asks running a hold answered neither way, by the repository declaring it and its id.
  unknown: BTreeMap<(String, String), u32>,
  unread: BTreeSet<PathBuf>,
}

impl<'a> HoldWatch<'a> {
  /// The waits of a deployment of `repository` over the holds of the checkouts given; an urgent one never
  /// waits.
  pub fn new(
    repository: &str,
    checkouts: &'a [PathBuf],
    env: &'a Env,
    pace: Option<HoldPace>,
    urgent: bool,
  ) -> Self {
    Self {
      repository: repository.to_owned(),
      checkouts,
      env,
      pace: pace.unwrap_or_default(),
      urgent,
      unknown: BTreeMap::new(),
      unread: BTreeSet::new(),
    }
  }

  /// Waits until no hold keeps the deployment, or it is made urgent.
  pub async fn wait(&mut self, teller: &dyn HoldTeller) {
    let words = &DEPLOY.hold;
    let say_every = Duration::from_secs(DEPLOY.numbers.line_say_seconds);
    let began = Instant::now();
    let mut held: Vec<DeploymentHold> = Vec::new();
    let mut said_at = began;

    while !self.urgent {
      if let Some(mark) = teller.urgent_mark() {
        let urgent = urgent_of(&mark);

        self.urgent = true;
        teller.made_urgent(&urgent);
        teller.say(&fill_marks(&words.urgent, &[("by", &urgent.by), ("why", &urgent.why)]));
        break;
      }

      let standing = self.ask_all(&held, teller).await;

      if standing.is_empty() {
        break;
      }

      let others = standing.len() != held.len()
        || standing.iter().zip(&held).any(|(now, before)| !same_hold(now, before));

      if standing != held {
        held = standing;
        teller.held(&held);
      }

      if others || said_at.elapsed() >= say_every {
        said_at = Instant::now();
        say_held(&held, teller);
      }

      tokio::time::sleep(self.pace.poll).await;
    }

    if !held.is_empty() {
      teller.held(&[]);

      if !self.urgent {
        let seconds = began.elapsed().as_secs().to_string();

        teller.say(&fill_marks(&words.released, &[("seconds", &seconds)]));
      }
    }
  }

  /// Whether nothing keeps the deployment at this moment: it is urgent, or one ask finds no hold standing.
  pub async fn clear(&mut self, teller: &dyn HoldTeller) -> bool {
    self.urgent || self.ask_all(&[], teller).await.is_empty()
  }

  // Every hold keeping the deployment now, each since the wait first met it.
  async fn ask_all(&mut self, before: &[DeploymentHold], teller: &dyn HoldTeller) -> Vec<DeploymentHold> {
    let declared = self.declared(teller);
    let limit = DEPLOY.numbers.hold_unknown_asks;
    let mut standing = Vec::new();

    for one in &declared {
      for hold in &one.holds {
        if !reaches(hold, &declared, &self.repository) {
          continue;
        }

        let key = (one.repository.clone(), hold.id.clone());
        let said = match ask(&hold.command, &one.release, self.pace.ask).await {
          Answered::Free => {
            self.unknown.remove(&key);
            continue;
          }
          Answered::Holds(said) => {
            self.unknown.remove(&key);
            said
          }
          Answered::Unknown(why) => {
            let asks = self.unknown.entry(key).or_insert(0);

            *asks = asks.saturating_add(1);

            if *asks == limit {
              teller.warn(fill_marks(
                &DEPLOY.hold.given_up,
                &[
                  ("id", &hold.id),
                  ("repository", &one.repository),
                  ("asks", &limit.to_string()),
                  ("said", &why),
                ],
              ));
            }

            if *asks >= limit {
              continue;
            }

            why
          }
        };
        let mut held = DeploymentHold {
          id: hold.id.clone(),
          repository: one.repository.clone(),
          said,
          since: 0,
        };

        held.since = before
          .iter()
          .find(|earlier| same_hold(earlier, &held))
          .map_or_else(|| teller.now_ms(), |earlier| earlier.since);
        standing.push(held);
      }
    }

    standing
  }

  // What the live release of each checkout of the registry declares, one for each deploy tree, read afresh so
  // a repository put live while the deployment waits is read by its new release.
  fn declared(&mut self, teller: &dyn HoldTeller) -> Vec<Declared> {
    let mut trees = BTreeSet::new();
    let mut declared = Vec::new();

    for checkout in self.checkouts {
      let repository = match Repository::read(checkout) {
        Ok(repository) => repository,
        Err(why) => {
          self.unreadable(&checkout.join(&DECLARATION.file), &why.0, teller);
          continue;
        }
      };
      // A repository that deploys nothing has no live release to hold anything.
      let Ok(places) = DeployPlaces::of(&repository, self.env) else {
        continue;
      };

      if !trees.insert(places.deploy_dir.clone()) {
        continue;
      }

      let file = places.deploy_dir.join(&DECLARATION.file);
      let read = match std::fs::read_to_string(&file) {
        Ok(text) => Declaration::parse(&file.to_string_lossy(), &text).map_err(|refusal| refusal.0),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
        Err(error) => Err(error.to_string()),
      };

      match read {
        Ok(live) => declared.push(Declared {
          repository: live.name.clone().unwrap_or_else(|| repository.name()),
          release: places.deploy_dir,
          holds: live.deploy.holds,
          leans: live.deploy.leans,
        }),
        Err(why) => self.unreadable(&file, &why, teller),
      }
    }

    declared
  }

  // A declaration that does not read, warned of once a deployment.
  fn unreadable(&mut self, file: &Path, why: &str, teller: &dyn HoldTeller) {
    if self.unread.insert(file.to_path_buf()) {
      teller.warn(fill_marks(&DEPLOY.hold.unread, &[("file", &file.to_string_lossy()), ("why", why)]));
    }
  }
}

fn same_hold(one: &DeploymentHold, other: &DeploymentHold) -> bool {
  one.id == other.id && one.repository == other.repository
}

fn say_held(held: &[DeploymentHold], teller: &dyn HoldTeller) {
  let words = &DEPLOY.hold;

  for hold in held {
    teller.say(&fill_marks(
      &words.holding,
      &[("id", &hold.id), ("repository", &hold.repository), ("said", &hold.said)],
    ));
  }

  let how = teller.unit().map(|unit| fill_marks(&words.how_urgent, &[("unit", unit)]));

  teller.say(&format!("{}{}", words.goes_by_itself, how.unwrap_or_default()));
}

// Whether the hold names the repository, itself or along the leans of the repositories it names.
fn reaches(hold: &DeployHold, declared: &[Declared], repository: &str) -> bool {
  let mut names: Vec<&str> = hold.repositories.iter().map(String::as_str).collect();
  let mut at = 0;

  while let Some(&name) = names.get(at) {
    let leaning = declared
      .iter()
      .filter(|one| same_name(&one.repository, name))
      .flat_map(|one| &one.leans)
      .filter(|lean| lean.hold == hold.id)
      .flat_map(|lean| &lean.repositories);

    for also in leaning {
      if !names.iter().any(|name| same_name(name, also)) {
        names.push(also);
      }
    }

    at += 1;
  }

  names.iter().any(|name| same_name(name, repository))
}

// One ask of a hold's command, run in the release declaring it and ended where it outlasts `bound`.
async fn ask(command: &str, release: &Path, bound: Duration) -> Answered {
  let words = &DEPLOY.hold;
  let Ok(done) = tokio::time::timeout(bound, group_output(command, release)).await else {
    let seconds = bound.as_secs().to_string();

    return Answered::Unknown(fill_marks(&words.unanswered, &[("seconds", &seconds)]));
  };
  let done = match done {
    Ok(done) => done,
    Err(why) => return Answered::Unknown(fill_marks(&words.not_run, &[("why", &why.to_string())])),
  };
  let said = format!("{}{}", String::from_utf8_lossy(&done.stdout), String::from_utf8_lossy(&done.stderr));
  let said = first_chars(said.trim(), DEPLOY.numbers.quoted_chars);

  match done.status.code() {
    Some(0) => Answered::Free,
    Some(1) => Answered::Holds(said),
    Some(code) => {
      Answered::Unknown(fill_marks(&words.exit, &[("code", &code.to_string()), ("said", &said)]))
    }
    None => Answered::Unknown(fill_marks(&words.signal, &[("said", &said)])),
  }
}
