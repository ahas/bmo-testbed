//! One file merged into another of the same bytes, and a shared file kept from being written. Both sides are
//! held by a read lease, which the kernel gives only while nobody has the file open for writing and breaks
//! as soon as somebody tries to: a broken lease ends the merge. Each name is taken over by exchanging it
//! with a link to the keeper, so whatever stood there is in hand to be looked at before it goes.

use std::ffi::CString;
use std::fs::{File, Metadata, Permissions};
use std::io::{self, ErrorKind};
use std::os::fd::AsRawFd as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::fill_shown;

use crate::index::{Guarded, Index, Pending};
use crate::policy::DEDUPE;
use crate::read::{self, Pace};
use crate::survey::{Identity, WRITE_BITS, mode_of, nanos};

/// Where a merge stands as its watcher is called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
  /// Both leases are held and nothing is compared yet.
  Leased,
  /// The temporary link stands and the name is not exchanged yet.
  Linked,
  /// The name holds the keeper and the temporary name what stood there.
  Exchanged,
}

/// Called at each step of a merge with whether both leases still hold.
pub type Watch<'a> = dyn FnMut(Step, &dyn Fn() -> bool) + 'a;

/// A file as the survey saw it, under one of its names.
#[derive(Clone, Copy, Debug)]
pub struct Side<'a> {
  pub path: &'a Path,
  pub id: Identity,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Merged {
  /// How many of the loser's names now hold the keeper.
  pub names: usize,
  /// Whether no name holds the loser any longer, so its bytes are freed.
  pub freed: bool,
}

/// A read lease on an open file, given back when the file closes.
struct Lease<'a> {
  file: File,
  side: Side<'a>,
}

impl<'a> Lease<'a> {
  /// The lease on the file the survey saw; none where it is gone, changed, or open for writing.
  fn take(side: Side<'a>) -> Result<Option<Self>, String> {
    let io = |why: io::Error| failed(side.path, &why);
    let file = match read::open(side.path) {
      Ok(file) => file,
      Err(why) if unreachable(&why) => return Ok(None),
      Err(why) => return Err(io(why)),
    };

    // A broken lease is told by SIGIO, whose default ends the process; the lease is looked at instead.
    // SAFETY: ignoring a signal installs no handler, and the calls read only the open file's descriptor.
    let taken = unsafe {
      libc::signal(libc::SIGIO, libc::SIG_IGN);
      libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_RDLCK)
    };

    if taken != 0 {
      let why = io::Error::last_os_error();

      return if why.raw_os_error() == Some(libc::EAGAIN) { Ok(None) } else { Err(io(why)) };
    }

    let seen = Identity::of(&file.metadata().map_err(io)?) == side.id;

    Ok(seen.then_some(Self { file, side }))
  }

  fn holds(&self) -> bool {
    // SAFETY: the descriptor is the open file's own.
    unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_GETLEASE) == libc::F_RDLCK }
  }

  fn meta(&self) -> Result<Metadata, String> {
    self.file.metadata().map_err(|why| failed(self.side.path, &why))
  }

  fn set_mode(&self, mode: u32) -> Result<(), String> {
    self
      .file
      .set_permissions(Permissions::from_mode(mode))
      .map_err(|why| failed(self.side.path, &why))
  }

  /// The write bits taken off, the mode kept in the index first; whether any bit was there to take.
  fn guard(&self, index: &Index) -> Result<bool, String> {
    let meta = self.meta()?;
    let mode = mode_of(&meta);

    if mode & WRITE_BITS == 0 {
      return Ok(false);
    }

    index.keep_mode(&Guarded {
      id: self.side.id,
      birth_ns: meta.created().ok().and_then(nanos),
      mode,
    })?;
    self.set_mode(mode & !WRITE_BITS)?;

    Ok(true)
  }

  /// The write bits given back to a file this merge guarded and nothing came to share.
  fn unguard(&self, index: &Index) -> Result<(), String> {
    let Some(guarded) = index.guarded(&self.side.id)? else {
      return Ok(());
    };

    if self.meta()?.nlink() > 1 {
      return Ok(());
    }

    self.set_mode(guarded.mode)?;
    index.forget_mode(&self.side.id)
  }
}

// Gone, turned into a symbolic link, or under another's lease: nothing to do with it in this run.
fn unreachable(why: &io::Error) -> bool {
  matches!(why.kind(), ErrorKind::NotFound | ErrorKind::WouldBlock)
    || why.raw_os_error() == Some(libc::ELOOP)
}

fn failed(path: &Path, why: &dyn std::fmt::Display) -> String {
  fill_shown(&DEDUPE.words.file_failed, &[("path", &path.display()), ("why", why)])
}

fn named(path: &Path) -> io::Result<CString> {
  Ok(CString::new(path.as_os_str().as_bytes())?)
}

// A link made to the open file itself, so no rename over its path can put another file under it.
fn link_open(file: &File, at: &Path) -> io::Result<()> {
  let held = named(Path::new(&format!("/proc/self/fd/{}", file.as_raw_fd())))?;
  let at = named(at)?;
  // SAFETY: both paths end in a nul.
  let made = unsafe {
    libc::linkat(libc::AT_FDCWD, held.as_ptr(), libc::AT_FDCWD, at.as_ptr(), libc::AT_SYMLINK_FOLLOW)
  };

  if made == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

fn exchange(one: &Path, other: &Path) -> io::Result<()> {
  let one = named(one)?;
  let other = named(other)?;
  // SAFETY: both paths end in a nul.
  let swapped = unsafe {
    libc::renameat2(libc::AT_FDCWD, one.as_ptr(), libc::AT_FDCWD, other.as_ptr(), libc::RENAME_EXCHANGE)
  };

  if swapped == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

fn inode_at(path: &Path) -> io::Result<Option<(u64, u64)>> {
  match std::fs::symlink_metadata(path) {
    Ok(meta) => Ok(Some((meta.dev(), meta.ino()))),
    Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
    Err(why) => Err(why),
  }
}

/// A temporary name taken back down, whatever stage its merge reached: the name it was made for gets back
/// what stood there while it still holds the keeper; otherwise it has been replaced or deleted since and
/// stays as it is. Only a link to the keeper, or a loser the name has moved on from, is removed.
pub fn unwind(one: &Pending, index: &Index) -> Result<(), String> {
  let io = |why: io::Error| failed(&one.temporary, &why);
  let mut held = inode_at(&one.temporary).map_err(io)?;

  if held.is_some_and(|held| held != one.keeper) && inode_at(&one.path).map_err(io)? == Some(one.keeper) {
    exchange(&one.temporary, &one.path).map_err(io)?;
    held = inode_at(&one.temporary).map_err(io)?;
  }

  if let Some(held) = held {
    if held != one.keeper && held != one.loser {
      index.forget_pending(&one.temporary)?;

      return Err(fill_shown(
        &DEDUPE.words.left_aside,
        &[("temporary", &one.temporary.display()), ("path", &one.path.display())],
      ));
    }

    std::fs::remove_file(&one.temporary).map_err(io)?;
  }

  index.forget_pending(&one.temporary)
}

fn temporary_beside(path: &Path, loser: Identity) -> PathBuf {
  path.with_file_name(format!("{}{}-{}", DEDUPE.names.temporary_prefix, std::process::id(), loser.ino))
}

/// One name of the loser taken over by the keeper; false where something changed and nothing was.
fn take_over(
  keeper: &Lease,
  keeper_id: Identity,
  loser: Identity,
  path: &Path,
  holds: &dyn Fn() -> bool,
  index: &Index,
  watch: &mut Watch<'_>,
) -> Result<bool, String> {
  let io = |why: io::Error| failed(path, &why);
  let pending = Pending {
    temporary: temporary_beside(path, loser),
    path: path.to_owned(),
    keeper: (keeper_id.dev, keeper_id.ino),
    loser: (loser.dev, loser.ino),
  };

  index.keep_pending(&pending)?;

  if let Err(why) = link_open(&keeper.file, &pending.temporary) {
    index.forget_pending(&pending.temporary)?;

    // The keeper or the folder is gone, or the inode holds all the names it can.
    let passed = why.kind() == ErrorKind::NotFound || why.raw_os_error() == Some(libc::EMLINK);

    return if passed { Ok(false) } else { Err(io(why)) };
  }

  watch(Step::Linked, holds);

  if let Err(why) = exchange(&pending.temporary, path) {
    unwind(&pending, index)?;

    return if why.kind() == ErrorKind::NotFound { Ok(false) } else { Err(io(why)) };
  }

  watch(Step::Exchanged, holds);

  let displaced = std::fs::symlink_metadata(&pending.temporary).map(|meta| Identity::of(&meta));

  if !holds() || !displaced.is_ok_and(|displaced| displaced == loser) {
    unwind(&pending, index)?;

    return Ok(false);
  }

  std::fs::remove_file(&pending.temporary).map_err(io)?;
  index.forget_pending(&pending.temporary)?;

  Ok(true)
}

/// The loser's names given to the keeper, where both are still as seen and hold the same bytes.
pub fn merge(
  keeper: Side<'_>,
  loser: Identity,
  names: &[PathBuf],
  index: &Index,
  pace: &mut Pace,
  watch: &mut Watch<'_>,
) -> Result<Merged, String> {
  let none = Merged::default();
  let Some(first) = names.first() else {
    return Ok(none);
  };

  if keeper.id.same_inode(&loser) {
    return Ok(none);
  }

  let io = |why: io::Error| failed(first, &why);
  let Some(kept) = Lease::take(keeper)? else {
    return Ok(none);
  };
  let side = Side {
    path: first,
    id: loser,
  };
  let Some(lost) = Lease::take(side)? else {
    return Ok(none);
  };
  let holds = || kept.holds() && lost.holds();

  watch(Step::Leased, &holds);

  if !read::same_bytes(&kept.file, &lost.file, pace, &holds).map_err(io)? {
    return Ok(none);
  }

  let guarded = kept.guard(index)?;
  let mut merged = none;

  for path in names {
    if !holds() || !take_over(&kept, keeper.id, loser, path, &holds, index, watch)? {
      break;
    }

    merged.names += 1;
  }

  if guarded && merged.names == 0 {
    kept.unguard(index)?;
  }

  merged.freed = lost.meta()?.nlink() == 0;

  if merged.freed {
    index.forget_mode(&loser)?;
  }

  Ok(merged)
}

/// A file that already has several names kept from being written; nothing where it changed or is open for
/// writing.
pub fn guard(shared: Side<'_>, index: &Index) -> Result<(), String> {
  if let Some(lease) = Lease::take(shared)? {
    lease.guard(index)?;
  }

  Ok(())
}

/// The mode given back to a guarded file that is down to one name. A record that no longer describes the
/// file at its inode is dropped.
pub fn restore(path: &Path, index: &Index) -> Result<(), String> {
  let io = |why: io::Error| failed(path, &why);
  let meta = match std::fs::symlink_metadata(path) {
    Ok(meta) => meta,
    Err(why) if why.kind() == ErrorKind::NotFound => return Ok(()),
    Err(why) => return Err(io(why)),
  };
  let id = Identity::of(&meta);
  let Some(guarded) = index.guarded(&id)? else {
    return Ok(());
  };
  // The birth tells the file from a later one on the same inode; a touch moves its times, not its birth.
  let same = meta.is_file() && guarded.birth_ns == meta.created().ok().and_then(nanos);

  if same && meta.nlink() > 1 {
    return Ok(());
  }

  if same && mode_of(&meta) == guarded.mode & !WRITE_BITS {
    std::fs::set_permissions(path, Permissions::from_mode(guarded.mode)).map_err(io)?;
  }

  index.forget_mode(&id)
}
