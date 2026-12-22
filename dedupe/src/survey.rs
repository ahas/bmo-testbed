//! The survey: every file of a set under the root, gathered by inode, on the root's device and of the
//! running account.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bmo_testbed_core::policy::fill_shown;

use crate::policy::DEDUPE;
use crate::settings::Plan;

/// The permission bits that let a file be written.
pub const WRITE_BITS: u32 = 0o222;

/// What tells that a file is still the one seen: its inode, its size and its modification time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity {
  pub dev: u64,
  pub ino: u64,
  pub size: u64,
  pub mtime_ns: i64,
}

impl Identity {
  pub fn of(meta: &std::fs::Metadata) -> Self {
    Self {
      dev: meta.dev(),
      ino: meta.ino(),
      size: meta.size(),
      mtime_ns: meta.mtime().saturating_mul(1_000_000_000).saturating_add(meta.mtime_nsec()),
    }
  }

  pub fn same_inode(&self, other: &Self) -> bool {
    (self.dev, self.ino) == (other.dev, other.ino)
  }
}

/// The permission bits of a file, without its type.
pub fn mode_of(meta: &std::fs::Metadata) -> u32 {
  meta.mode() & 0o7777
}

pub fn nanos(time: SystemTime) -> Option<i64> {
  time
    .duration_since(UNIX_EPOCH)
    .ok()
    .and_then(|since| i64::try_from(since.as_nanos()).ok())
}

/// An inode and the names the survey saw it under.
#[derive(Debug)]
pub struct Inode {
  pub id: Identity,
  pub mode: u32,
  pub uid: u32,
  pub gid: u32,
  pub nlink: u64,
  pub birth_ns: Option<i64>,
  /// The access list, empty where the file has none.
  pub acl: Vec<u8>,
  pub names: Vec<PathBuf>,
  /// The first set any of its names is in, under which its bytes are counted.
  pub set: usize,
  /// The longest rest any name's set asks.
  pub settle: Duration,
  pub keep_times: bool,
}

impl Inode {
  /// Whether it may be changed at `now`: every name of it was seen, it has rested, and it was not
  /// modified long after its birth, which a file system that records none cannot show.
  pub fn eligible(&self, now: SystemTime) -> bool {
    let rewritten_after = Duration::from_secs(DEDUPE.numbers.rewritten_after_seconds);
    let rested = nanos(now).is_some_and(|now| {
      i128::from(now) - i128::from(self.id.mtime_ns) >= self.settle.as_nanos().cast_signed()
    });
    let written_once = self.birth_ns.is_some_and(|birth| {
      i128::from(self.id.mtime_ns) - i128::from(birth) <= rewritten_after.as_nanos().cast_signed()
    });

    self.names.len() as u64 == self.nlink && rested && written_once
  }
}

#[derive(Debug, Default)]
pub struct Survey {
  pub inodes: Vec<Inode>,
  pub failed: Vec<String>,
}

fn acl_of(path: &Path) -> std::io::Result<Vec<u8>> {
  const NAME: &std::ffi::CStr = c"system.posix_acl_access";

  let path = CString::new(path.as_os_str().as_bytes())?;
  let mut held = vec![0_u8; 4096];
  // SAFETY: both names end in a nul, and the buffer is passed with its own length.
  let read = unsafe { libc::lgetxattr(path.as_ptr(), NAME.as_ptr(), held.as_mut_ptr().cast(), held.len()) };

  if let Ok(read) = usize::try_from(read) {
    held.truncate(read);
    return Ok(held);
  }

  let why = std::io::Error::last_os_error();

  match why.raw_os_error() {
    Some(libc::ENODATA | libc::ENOTSUP) => Ok(Vec::new()),
    _ => Err(why),
  }
}

/// The files of the plan's sets. A folder or file gone while walking, or closed to the account, is passed
/// over: its names are unseen, so nothing it shares is changed.
pub fn survey(plan: &Plan) -> Survey {
  let mut found: BTreeMap<(u64, u64), Inode> = BTreeMap::new();
  let mut failed = Vec::new();
  let mut fail = |path: &Path, why: std::io::Error| {
    if !matches!(why.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) {
      failed.push(fill_shown(&DEDUPE.words.file_failed, &[("path", &path.display()), ("why", &why)]));
    }
  };
  // SAFETY: geteuid reads nothing and cannot fail.
  let account = unsafe { libc::geteuid() };
  let device = match std::fs::metadata(&plan.root) {
    Ok(meta) => meta.dev(),
    Err(why) => {
      return Survey {
        inodes: Vec::new(),
        failed: vec![fill_shown(
          &DEDUPE.words.file_failed,
          &[("path", &plan.root.display()), ("why", &why)],
        )],
      };
    }
  };
  let mut folders = vec![plan.root.clone()];

  while let Some(folder) = folders.pop() {
    let entries = match std::fs::read_dir(&folder) {
      Ok(entries) => entries,
      Err(why) => {
        fail(&folder, why);
        continue;
      }
    };

    for entry in entries {
      let (path, meta) = match entry.and_then(|entry| Ok((entry.path(), entry.metadata()?))) {
        Ok(read) => read,
        Err(why) => {
          fail(&folder, why);
          continue;
        }
      };
      let Ok(relative) = path.strip_prefix(&plan.root) else {
        continue;
      };

      if meta.dev() != device || plan.excludes(relative) {
        continue;
      }

      if meta.is_dir() {
        folders.push(path);
        continue;
      }

      let temporary = path
        .file_name()
        .is_some_and(|name| name.as_bytes().starts_with(DEDUPE.names.temporary_prefix.as_bytes()));

      if temporary || !meta.is_file() || meta.uid() != account || meta.len() < DEDUPE.numbers.min_bytes {
        continue;
      }

      let Some(index) = plan.set_of(relative) else {
        continue;
      };
      let set = &plan.sets[index];
      let acl = match acl_of(&path) {
        Ok(acl) => acl,
        Err(why) => {
          fail(&path, why);
          continue;
        }
      };
      let inode = found.entry((meta.dev(), meta.ino())).or_insert_with(|| Inode {
        id: Identity::of(&meta),
        mode: mode_of(&meta),
        uid: meta.uid(),
        gid: meta.gid(),
        nlink: meta.nlink(),
        birth_ns: meta.created().ok().and_then(nanos),
        acl,
        names: Vec::new(),
        set: index,
        settle: set.settle,
        keep_times: false,
      });

      inode.set = inode.set.min(index);
      inode.settle = inode.settle.max(set.settle);
      inode.keep_times |= set.keep_times;
      inode.names.push(path);
    }
  }

  let mut inodes: Vec<Inode> = found.into_values().collect();

  for inode in &mut inodes {
    inode.names.sort();
  }

  Survey { inodes, failed }
}
