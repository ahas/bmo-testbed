//! The incremental state every prune but a clear holds down, whether or not the rest of it is due
//! (docs/deploy.md, 「The Cargo build directory」): a crate keeps its latest finished session alone, and the
//! checkouts whose state has stood unchanged keep no more than a limit of it together, the deployments' checkouts
//! a limit of their own while the disk has its room free. Each removal is made through [`crate::taking`], and a
//! profile directory a build holds is passed over.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use bmo_testbed_core::left_state::{INCREMENTAL_DIR_NAME, session_name};
use bmo_testbed_core::policy::prune::PRUNE;

use crate::ceiling::{Ceiling, Kind, Kinds};
use crate::prune::{
  CHECKOUTS_DIR_NAME, HOUR_MS, checkout_dirs, entries_of, is_dir, last_change, name_of, profile_dirs,
};
use crate::shared_files::Walked;
use crate::taking::{Heeds, Left, ReadBy, Reading, Removal, Taker};

/// What the incremental state is held down by.
pub struct IncrementalTrim<'a> {
  pub root: &'a Path,
  pub now: i64,
  /// The most the idle checkouts keep together, in bytes.
  pub idle_limit: u64,
  /// The most the idle deployments' checkouts keep apart from the others, in bytes; none where they share
  /// `idle_limit`, as the last to give theirs up.
  pub deployment_limit: Option<u64>,
  /// The checkouts that passed a check lately.
  pub passed: &'a [PathBuf],
}

/// What was taken, or would be.
#[derive(Debug, Default)]
pub struct Trimmed {
  /// The sessions and session locks a later finished session superseded.
  pub superseded: usize,
  pub superseded_bytes: u64,
  /// What each limit took, where it took anything.
  pub idle: Vec<IdleTaken>,
}

/// The checkouts' directories whose incremental state went whole for one limit.
#[derive(Debug, PartialEq, Eq)]
pub struct IdleTaken {
  /// Whether it is the deployments' checkouts' own limit.
  pub deployments: bool,
  pub limit: u64,
  /// The directories, by name.
  pub names: Vec<String>,
  pub bytes: u64,
}

/// The deployments' checkouts' own limit on a disk of `size` bytes with `free` of them free, on a machine placed
/// on under `floor`: the policy's share of the disk, never under the other checkouts' limit; none on a disk with
/// less free than a ceiling leaves, which holds them all to that one limit.
pub fn deployment_idle_limit(free: u64, size: u64, floor: Option<u64>) -> Option<u64> {
  let share = size / 100 * PRUNE.incremental_idle_deployment_percent;

  (free >= Ceiling::room_over(floor)).then(|| share.max(idle_limit()))
}

/// The most the idle checkouts keep together, in bytes.
pub fn idle_limit() -> u64 {
  PRUNE.incremental_idle_gigabytes.saturating_mul(1_000_000_000)
}

// The crate's sessions and locks but the latest finished session and its lock; none where no session finished.
// A session still named `…-working` under the build lock is one only a compiler that was stopped leaves.
fn superseded_of(krate: &Path) -> Vec<PathBuf> {
  let entries = entries_of(krate);
  let latest = entries
    .iter()
    .filter(|entry| is_dir(entry))
    .filter_map(|entry| {
      let name = name_of(entry);
      let (time, session, rest) = session_name(&name)?;

      rest.is_some_and(|rest| rest != "working").then(|| (time, session, name.clone()))
    })
    .max();
  let Some((_, session, finished)) = latest else {
    return Vec::new();
  };
  let lock = format!("{session}.lock");

  entries
    .iter()
    .filter(|entry| {
      let name = name_of(entry);

      session_name(&name).is_some() && name != finished && name != lock
    })
    .map(|entry| entry.path())
    .collect()
}

fn crate_dirs(profile: &Path) -> Vec<PathBuf> {
  entries_of(&profile.join(INCREMENTAL_DIR_NAME))
    .iter()
    .filter(|entry| is_dir(entry))
    .map(|entry| entry.path())
    .collect()
}

// One idle checkout's incremental state: when its latest session changed, and its files.
struct Idle {
  dir: PathBuf,
  kind: Kind,
  changed: i64,
  files: Walked,
}

impl IncrementalTrim<'_> {
  /// The state held down through `taker`, or counted where that only counts.
  pub fn run(&self, taker: &mut Taker<'_>) -> Trimmed {
    let mut trimmed = Trimmed::default();
    let gone = self.take_superseded(taker, &mut trimmed);

    self.take_idle(taker, &gone, &mut trimmed);
    trimmed
  }

  fn checkouts(&self) -> Vec<PathBuf> {
    entries_of(&self.root.join(CHECKOUTS_DIR_NAME))
      .iter()
      .filter(|entry| is_dir(entry))
      .map(|entry| entry.path())
      .collect()
  }

  // Every crate's superseded sessions taken: what went, so a dry run counts the rest without them.
  fn take_superseded(&self, taker: &mut Taker<'_>, trimmed: &mut Trimmed) -> HashSet<PathBuf> {
    let deploying = &taker.current_keepers().deploying;
    let checkouts = self.checkouts().into_iter().filter(|dir| !deploying.contains(dir));
    let profiles: Vec<(PathBuf, PathBuf)> = profile_dirs(self.root)
      .into_iter()
      .map(|profile| (profile.clone(), profile))
      .chain(
        checkouts.flat_map(|dir| profile_dirs(&dir).into_iter().map(move |profile| (profile, dir.clone()))),
      )
      .collect();
    let mut gone = HashSet::new();

    for (profile, dir) in profiles {
      for krate in crate_dirs(&profile) {
        let paths = superseded_of(&krate);

        if paths.is_empty() {
          continue;
        }

        let listed = paths.clone();
        let asked = krate.clone();
        let removal = Removal::read(paths, vec![profile.clone()], &dir, ReadBy::EveryFile, Reading::ToCount)
          .heeding(Heeds::Deployment)
          // Listed again under the lock, a build having perhaps finished a session since.
          .going_while(move || {
            let now = superseded_of(&asked);

            listed.iter().all(|path| now.contains(path) || !path.exists())
          })
          .keeping_date_of(&krate);

        if let Ok(freed) = taker.take(&removal) {
          trimmed.superseded += removal.paths().len();
          trimmed.superseded_bytes += freed;
          gone.extend(removal.paths().iter().cloned());
        }
      }
    }

    gone
  }

  // The checkout's incremental state but what `gone` names, where it holds some and none of it changed lately.
  fn idle(&self, dir: &Path, kinds: &Kinds, gone: &HashSet<PathBuf>) -> Option<Idle> {
    let mut changed = i64::MIN;
    let mut files = Walked::default();

    for profile in profile_dirs(dir) {
      for krate in crate_dirs(&profile) {
        // The sessions alone say when: removing from a crate's directory changes that directory.
        for entry in entries_of(&krate) {
          let path = entry.path();

          if !gone.contains(&path) {
            changed = changed.max(last_change(&path));
            files.add(&path);
          }
        }
      }
    }

    (!files.is_empty() && changed < self.now - PRUNE.incremental_idle_hours * HOUR_MS).then(|| Idle {
      dir: dir.to_path_buf(),
      kind: kinds.of(dir),
      changed,
      files,
    })
  }

  // The idle checkouts held to their limit, the deployments' apart where they have one of their own: the working
  // ones' first, then the close benches', the deployments' last, each kind's longest unchanged first.
  fn take_idle(&self, taker: &mut Taker<'_>, gone: &HashSet<PathBuf>, trimmed: &mut Trimmed) {
    let kinds = Kinds {
      now: self.now,
      passed: checkout_dirs(self.root, self.passed),
    };
    let mut idle: Vec<Idle> =
      self.checkouts().iter().filter_map(|dir| self.idle(dir, &kinds, gone)).collect();
    idle.sort_by(|one, other| {
      (one.kind, one.changed, &one.dir).cmp(&(other.kind, other.changed, &other.dir))
    });

    let (own, shared): (Vec<Idle>, Vec<Idle>) = idle
      .into_iter()
      .partition(|idle| self.deployment_limit.is_some() && idle.kind == Kind::Deployment);
    let pools = [(shared, false, self.idle_limit), (own, true, self.deployment_limit.unwrap_or_default())];

    for (pool, deployments, limit) in pools {
      let taken = IdleTaken {
        deployments,
        limit,
        names: Vec::new(),
        bytes: 0,
      };
      let taken = self.take_over(taker, gone, &kinds, pool, taken);

      if !taken.names.is_empty() {
        trimmed.idle.push(taken);
      }
    }
  }

  // While `pool` holds more than the limit of `taken`, one checkout's state taken whole, in the pool's order.
  fn take_over(
    &self,
    taker: &mut Taker<'_>,
    gone: &HashSet<PathBuf>,
    kinds: &Kinds,
    pool: Vec<Idle>,
    mut taken: IdleTaken,
  ) -> IdleTaken {
    let size = |idle: &Idle| idle.files.bytes();
    let mut held: u64 = pool.iter().map(size).sum();

    for checkout in pool {
      if held <= taken.limit {
        break;
      }

      let profiles = profile_dirs(&checkout.dir);
      let paths: Vec<PathBuf> = profiles
        .iter()
        .map(|profile| profile.join(INCREMENTAL_DIR_NAME))
        .filter(|path| path.exists())
        .collect();
      let removal = Removal::read(paths, profiles, &checkout.dir, ReadBy::EveryFile, Reading::ToCount);

      // A build may have run since the checkout was listed; one after this reading shows under the locks.
      if self.idle(&checkout.dir, kinds, gone).is_none() {
        held = held.saturating_sub(size(&checkout));
        continue;
      }

      let freed = match taker.take(&removal) {
        Ok(freed) => freed,
        // Built since it was read, so it is idle no longer.
        Err(Left::Used) => {
          held = held.saturating_sub(size(&checkout));
          continue;
        }
        Err(_) => continue,
      };

      held = held.saturating_sub(size(&checkout));
      taken.bytes += freed;
      taken
        .names
        .extend(checkout.dir.file_name().map(|name| name.to_string_lossy().into_owned()));
    }

    taken
  }
}
