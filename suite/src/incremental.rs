//! The incremental state every prune but a clear holds down, whether or not the rest of it is due
//! (docs/deploy.md, 「The Cargo build directory」): a crate keeps its latest finished session alone, and the
//! checkouts whose state has stood unchanged keep no more than a limit of it together. Each removal is made
//! holding Cargo's build lock of the profile directory, and a directory a build holds is passed over.

use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::queue::try_flock;

use crate::ceiling::{Keepers, Kind, Kinds};
use crate::prune::{
  CHECKOUTS_DIR_NAME, HOUR_MS, checkout_dirs, entries_of, is_dir, last_change, name_of, profile_dirs,
  remove_path,
};
use crate::shared_files::Walked;
use crate::superseded::{CARGO_BUILD_LOCK_NAME, HeldBuildLock};

const INCREMENTAL_DIR_NAME: &str = "incremental";

/// What the incremental state is held down by.
pub struct IncrementalTrim<'a> {
  pub root: &'a Path,
  pub now: i64,
  /// The most the idle checkouts keep together, in bytes.
  pub idle_limit: u64,
  pub keepers: &'a Keepers,
  /// The checkouts that passed a check lately.
  pub passed: &'a [PathBuf],
}

/// What was taken, or would be.
#[derive(Debug, Default)]
pub struct Trimmed {
  /// The sessions and session locks a later finished session superseded.
  pub superseded: usize,
  pub superseded_bytes: u64,
  /// The checkouts' directories whose incremental state went whole for the limit, by name.
  pub idle: Vec<String>,
  pub idle_bytes: u64,
}

// The time and the random part of a session's or a session lock's name, and what follows them in a session's.
fn session_name(name: &str) -> Option<(u128, String, Option<&str>)> {
  let mut parts = name.strip_prefix("s-")?.trim_end_matches(".lock").splitn(3, '-');
  let time = parts.next()?;
  let random = parts.next()?;

  Some((u128::from_str_radix(time, 36).ok()?, format!("s-{time}-{random}"), parts.next()))
}

// The crate's sessions and locks but the latest finished session and its lock; none where no session finished.
// rustc names a session `s-<time>-<random>-<hash>` once finished and `…-working` while it writes it, which,
// under the build lock, only a compiler that was stopped leaves.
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

fn lock_of(profile: &Path) -> Option<HeldBuildLock> {
  try_flock(&profile.join(CARGO_BUILD_LOCK_NAME)).map(HeldBuildLock)
}

// The paths removed from `dir`, its modification time put back so the ceiling does not take it for lately used.
fn remove_keeping_date(dir: &Path, paths: &[PathBuf]) {
  let modified = std::fs::metadata(dir).and_then(|held| held.modified());

  for path in paths {
    remove_path(path);
  }

  if let Ok(modified) = modified {
    drop(File::open(dir).and_then(|dir| dir.set_modified(modified)));
  }
}

// One idle checkout's incremental state: when its latest session changed, and its files.
struct Idle {
  dir: PathBuf,
  kind: Kind,
  changed: i64,
  files: Walked,
}

impl IncrementalTrim<'_> {
  /// The state held down; where `remove` does not hold, nothing is removed and no lock taken, and what would be
  /// is counted.
  pub fn run(&self, remove: bool) -> Trimmed {
    let mut trimmed = Trimmed::default();
    let gone = self.take_superseded(remove, &mut trimmed);

    self.take_idle(remove, &gone, &mut trimmed);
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
  fn take_superseded(&self, remove: bool, trimmed: &mut Trimmed) -> HashSet<PathBuf> {
    let checkouts = self.checkouts().into_iter().filter(|dir| !self.keepers.deploying.contains(dir));
    let profiles = profile_dirs(self.root).into_iter().chain(checkouts.flat_map(|dir| profile_dirs(&dir)));
    let mut gone = HashSet::new();
    let mut files = Walked::default();

    for profile in profiles {
      let crates: Vec<PathBuf> = crate_dirs(&profile)
        .into_iter()
        .filter(|krate| !superseded_of(krate).is_empty())
        .collect();

      if crates.is_empty() {
        continue;
      }

      let lock = if remove { lock_of(&profile) } else { None };

      if remove && lock.is_none() {
        continue;
      }

      for krate in crates {
        // Listed again under the lock, a build having perhaps finished a session since.
        let paths = superseded_of(&krate);

        for path in &paths {
          files.add(path);
        }

        if remove {
          remove_keeping_date(&krate, &paths);
        }

        gone.extend(paths);
      }
    }

    trimmed.superseded = gone.len();
    trimmed.superseded_bytes = files.freed();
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

  // While the idle checkouts hold more than the limit, one's state taken whole: the working ones' first, then
  // the close benches', the deployments' last, each kind's longest unchanged first.
  fn take_idle(&self, remove: bool, gone: &HashSet<PathBuf>, trimmed: &mut Trimmed) {
    let kinds = Kinds {
      now: self.now,
      passed: checkout_dirs(self.root, self.passed),
    };
    let mut idle: Vec<Idle> =
      self.checkouts().iter().filter_map(|dir| self.idle(dir, &kinds, gone)).collect();
    let size = |idle: &Idle| idle.files.bytes();
    let mut held: u64 = idle.iter().map(size).sum();

    idle.sort_by(|one, other| {
      (one.kind, one.changed, &one.dir).cmp(&(other.kind, other.changed, &other.dir))
    });

    for checkout in idle {
      if held <= self.idle_limit {
        break;
      }

      if self.keepers.holder_of(&checkout.dir).is_some() {
        continue;
      }

      let profiles = profile_dirs(&checkout.dir);

      if remove {
        let Some(_locks) = profiles.iter().map(|profile| lock_of(profile)).collect::<Option<Vec<_>>>()
        else {
          continue;
        };

        // A build may have run since the checkout was read.
        if self.idle(&checkout.dir, &kinds, gone).is_none() {
          held = held.saturating_sub(size(&checkout));
          continue;
        }

        for profile in &profiles {
          remove_path(&profile.join(INCREMENTAL_DIR_NAME));
        }
      }

      held = held.saturating_sub(size(&checkout));
      trimmed.idle_bytes += checkout.files.freed();
      trimmed
        .idle
        .extend(checkout.dir.file_name().map(|name| name.to_string_lossy().into_owned()));
    }
  }
}
