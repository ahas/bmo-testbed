//! A prune's removals, one at a time. What a removal holds is read as it is chosen, under no lock. Cargo's build
//! lock of its profile directories is held only while it is checked against that reading and renamed into
//! `.prune-taken` at the build root; it is deleted once the lock is let go.

use std::collections::HashMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::queue::try_flock;

use crate::ceiling::{HeldBy, Keepers};
use crate::prune::{DAY_MS, entries_of, walk};
use crate::shared_files::is_shared;
use crate::superseded::{CARGO_BUILD_LOCK_NAME, HeldBuildLock};

/// The folder of the build directory holding what was taken and is not deleted yet.
pub const TAKEN_DIR_NAME: &str = ".prune-taken";

/// Whose times say when a removal was last read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadBy {
  /// Every file's: a removal from the build root.
  EveryFile,
  /// Those of the files that are not shared: a checkout's, as another checkout's read moves a shared one's.
  OwnFiles,
}

/// What a removal is read for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
  /// To be taken: a fingerprint file whose next read would not move its access time is made to move it.
  ToTake,
  /// To be counted alone, nothing on the disk changed.
  ToCount,
}

/// One file as a removal counts it: its inode, how many links it has, its allocated size and whether build
/// directories share it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FileSeen {
  pub inode: (u64, u64),
  pub links: u64,
  pub bytes: u64,
  pub shared: bool,
}

impl FileSeen {
  pub(crate) fn of(held: &Metadata) -> Self {
    Self {
      inode: (held.dev(), held.ino()),
      links: held.nlink(),
      bytes: held.blocks() * 512,
      shared: is_shared(held),
    }
  }
}

/// The links each inode has left once the removals made so far are made, so a removal counts the disk it frees:
/// a file's size once its last link goes.
#[derive(Debug, Default)]
pub(crate) struct Links(HashMap<(u64, u64), u64>);

impl Links {
  // Each inode among `files` with how many of their paths link it, its links and its size.
  fn grouped(files: &[FileSeen]) -> HashMap<(u64, u64), (u64, FileSeen)> {
    let mut grouped: HashMap<(u64, u64), (u64, FileSeen)> = HashMap::new();

    for file in files {
      grouped.entry(file.inode).or_insert((0, *file)).0 += 1;
    }

    grouped
  }

  fn left(&self, file: &FileSeen) -> u64 {
    self.0.get(&file.inode).copied().unwrap_or(file.links)
  }

  // Whether a shared file among `files` keeps a link outside them.
  pub(crate) fn linked_elsewhere(&self, files: &[FileSeen]) -> bool {
    Self::grouped(files)
      .values()
      .any(|(count, file)| file.shared && self.left(file) > *count)
  }

  // The disk removing `files` frees: each file whose last links they are, and none an earlier removal took.
  pub(crate) fn frees(&self, files: &[FileSeen]) -> u64 {
    Self::grouped(files)
      .values()
      .filter(|(count, file)| (1..=*count).contains(&self.left(file)))
      .map(|(_, file)| file.bytes)
      .sum()
  }

  pub(crate) fn take(&mut self, files: &[FileSeen]) {
    for (count, file) in Self::grouped(files).into_values() {
      let left = self.left(&file).saturating_sub(count);

      self.0.insert(file.inode, left);
    }
  }
}

// A file's times as it was chosen: when it was changed and, where its reads count, when it was read.
#[derive(Clone, Copy, Debug)]
struct Stamp {
  modified: (i64, i64),
  accessed: Option<(i64, i64)>,
}

fn modified(held: &Metadata) -> (i64, i64) {
  (held.mtime(), held.mtime_nsec())
}

fn accessed(held: &Metadata) -> (i64, i64) {
  (held.atime(), held.atime_nsec())
}

// A fingerprint file a build could read again without moving its access time: a relatime disk moves it only
// where it is a day old or no later than the file's last change.
fn reads_unseen(path: &Path, held: &Metadata) -> bool {
  let fingerprint = path
    .components()
    .any(|part| part.as_os_str() == ".fingerprint" || part.as_os_str() == "fingerprint");
  let now = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |since| since.as_secs() as i64);
  let day = PRUNE.relatime_days * DAY_MS / 1000;

  fingerprint
    && now - held.atime() < day
    && accessed(held) > modified(held)
    && accessed(held) > (held.ctime(), held.ctime_nsec())
}

/// The files of a removal as they stood when it was chosen, by which a later use of it is told. A directory's
/// times are not kept, since the prune's own removals move them.
#[derive(Debug, Default)]
pub(crate) struct Seen {
  files: HashMap<(u64, u64), Stamp>,
  // A file's next read could not be made to show, so the removal stays.
  untold: bool,
}

impl Seen {
  pub(crate) fn note(&mut self, path: &Path, held: &Metadata, read_by: ReadBy, reading: Reading) {
    if !held.is_file() {
      return;
    }

    let mut held = held.clone();

    if reading == Reading::ToTake && reads_unseen(path, &held) {
      // The same mode set again moves the change time past the access time, so the next read moves that.
      let armed =
        std::fs::set_permissions(path, held.permissions()).and_then(|()| std::fs::symlink_metadata(path));

      match armed {
        Ok(armed) => held = armed,
        Err(_) => self.untold = true,
      }
    }

    let counts = read_by == ReadBy::EveryFile || !is_shared(&held);

    self.files.insert(
      (held.dev(), held.ino()),
      Stamp {
        modified: modified(&held),
        accessed: counts.then(|| accessed(&held)),
      },
    );
  }

  // Whether the file is one of those seen, not changed or read since.
  fn unused(&self, held: &Metadata) -> bool {
    self.files.get(&(held.dev(), held.ino())).is_some_and(|stamp| {
      stamp.modified == modified(held) && stamp.accessed.is_none_or(|at| at == accessed(held))
    })
  }
}

/// One thing a prune may remove, as it stood when it was chosen.
#[derive(Debug)]
pub struct Removal {
  paths: Vec<PathBuf>,
  // The profile directories it stands in, whose build locks cover it.
  profiles: Vec<PathBuf>,
  // The directory a running deployment, turn, close or program keeps it by.
  dir: PathBuf,
  // It empties a checkout's directory, so what keeps that is read again however lately it was.
  whole: bool,
  seen: Seen,
  files: Vec<FileSeen>,
}

impl Removal {
  /// The removal of `paths`, standing in `profiles` and kept by whatever keeps `dir`, read as it stands now.
  pub fn read(
    paths: Vec<PathBuf>,
    profiles: Vec<PathBuf>,
    dir: &Path,
    read_by: ReadBy,
    reading: Reading,
  ) -> Self {
    let mut seen = Seen::default();
    let mut files = Vec::new();

    for path in &paths {
      walk(path, &mut |path, held| {
        seen.note(path, held, read_by, reading);

        if held.is_file() {
          files.push(FileSeen::of(held));
        }
      });
    }

    Self {
      paths,
      profiles,
      dir: dir.to_path_buf(),
      whole: false,
      seen,
      files,
    }
  }

  /// The same removal as one that empties its checkout's directory.
  pub fn emptying_its_checkout(self) -> Self {
    Self {
      whole: true,
      ..self
    }
  }

  // Whether anything of it stands, and if so that none of it was used since it was read.
  fn unchanged(&self) -> Result<(), Left> {
    let mut stands = false;
    let mut used = self.seen.untold;

    for path in &self.paths {
      walk(path, &mut |_, held| {
        stands = true;
        used |= held.is_file() && !self.seen.unused(held);
      });
    }

    match (stands, used) {
      (false, _) => Err(Left::Gone),
      (true, true) => Err(Left::Used),
      (true, false) => Ok(()),
    }
  }
}

/// Why a removal was not made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Left {
  /// Something holds the profile directory or the checkout's directory named.
  Held(PathBuf, HeldBy),
  /// It was built or read again since it was chosen.
  Used,
  /// Nothing of it stands any more.
  Gone,
  /// The path named could not be renamed away, for the reason given.
  Unmoved(PathBuf, String),
}

/// What a taker works with.
pub struct TakeAsk<'a> {
  /// The build root.
  pub root: &'a Path,
  /// What keeps output, read as it stands now.
  pub keepers: &'a dyn Fn() -> Keepers,
  /// Deletes what was renamed away, under no lock.
  pub delete: &'a dyn Fn(&Path),
  /// Whether removals are made, or only counted as they would be.
  pub remove: bool,
}

/// Makes a prune's removals one at a time, counting what each frees.
pub struct Taker<'a> {
  ask: TakeAsk<'a>,
  keepers: Option<(Instant, Keepers)>,
  links: Links,
  taken: u64,
  longest_hold: Duration,
}

impl<'a> Taker<'a> {
  /// A taker over `ask`; where it removes, what an earlier prune renamed away and left is deleted first.
  pub fn new(ask: TakeAsk<'a>) -> Self {
    if ask.remove {
      for left in entries_of(&ask.root.join(TAKEN_DIR_NAME)) {
        (ask.delete)(&left.path());
      }
    }

    Self {
      ask,
      keepers: None,
      links: Links::default(),
      taken: 0,
      longest_hold: Duration::ZERO,
    }
  }

  /// The longest any build lock was held for one removal.
  pub fn longest_hold(&self) -> Duration {
    self.longest_hold
  }

  /// The removal made, or counted, and the disk it frees; or why it stays.
  pub fn take(&mut self, removal: &Removal) -> Result<u64, Left> {
    // Compared once before any lock, which brings the files' inodes into the cache for the comparison under it, and
    // before what keeps the removal is read, so that reading is not left to age over a long walk.
    if self.ask.remove {
      removal.unchanged()?;
    }

    if let Some(by) = self.keepers(removal.whole).holder_of(&removal.dir) {
      return Err(Left::Held(removal.dir.clone(), by));
    }

    let moved = if self.ask.remove { self.rename_away(removal)? } else { Vec::new() };
    let freed = self.links.frees(&removal.files);

    self.links.take(&removal.files);

    for path in &moved {
      (self.ask.delete)(path);
    }

    Ok(freed)
  }

  fn keepers(&mut self, afresh: bool) -> &Keepers {
    let stale = Duration::from_secs(PRUNE.keepers_stale_seconds);
    let held = self.keepers.take().filter(|(at, _)| !afresh && at.elapsed() < stale);

    &self.keepers.insert(held.unwrap_or_else(|| (Instant::now(), (self.ask.keepers)()))).1
  }

  // The removal's paths renamed into the taken folder under its build locks: where each now stands.
  fn rename_away(&mut self, removal: &Removal) -> Result<Vec<PathBuf>, Left> {
    let taken = self.ask.root.join(TAKEN_DIR_NAME);

    std::fs::create_dir_all(&taken).map_err(|why| Left::Unmoved(taken.clone(), why.to_string()))?;

    let began = Instant::now();
    let moved = self.rename_locked(removal, &taken);

    self.longest_hold = self.longest_hold.max(began.elapsed());
    moved
  }

  fn rename_locked(&mut self, removal: &Removal, taken: &Path) -> Result<Vec<PathBuf>, Left> {
    let _locks = removal
      .profiles
      .iter()
      .map(|profile| {
        try_flock(&profile.join(CARGO_BUILD_LOCK_NAME))
          .map(HeldBuildLock)
          .ok_or_else(|| Left::Held(profile.clone(), HeldBy::BuildLock))
      })
      .collect::<Result<Vec<_>, _>>()?;

    removal.unchanged()?;

    let mut moved = Vec::new();

    for path in &removal.paths {
      self.taken += 1;

      let to = taken.join(format!("{}-{}", std::process::id(), self.taken));

      match std::fs::rename(path, &to) {
        Ok(()) => moved.push(to),
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
        // What was renamed already is left for the next taker to delete.
        Err(why) => return Err(Left::Unmoved(path.clone(), why.to_string())),
      }
    }

    Ok(moved)
  }
}
