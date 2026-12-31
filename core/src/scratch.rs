//! The scratch folder the tests this process starts write in, whose syncs a preloaded library answers at once
//! (docs/testbed.md, 「Test scratch」).

use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::Write as _;
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::turn::Env;

/// The variable naming the scratch folder, the one the preloaded library leaves unsynced.
pub const SCRATCH_VARIABLE: &str = "BMO_TESTBED_SCRATCH";
/// The variable naming the machine's own temporary folder inside a test run.
pub const MACHINE_VARIABLE: &str = "BMO_TESTBED_TMPDIR";

const TEMPORARY: &str = "TMPDIR";
const PRELOAD: &str = "LD_PRELOAD";
// The name stays short, since a socket's whole path ends at 108 bytes.
const PREFIX: &str = "bmo-tb-";
const DIGITS: usize = 8;
const LIBRARY_NAME: &str = "quiet.so";
const LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/quiet.so"));

// The folder this process made, its lock held until the process ends.
struct Own {
  path: PathBuf,
  _lock: File,
}

static OWN: OnceLock<Option<Own>> = OnceLock::new();

fn named<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
  env.get(name).map(String::as_str).filter(|value| !value.is_empty())
}

/// The machine's own temporary folder, for what must outlive a run: `TMPDIR`, and inside a test run, where
/// that is the run's scratch folder, the one named before it.
pub fn machine_temp(env: &Env) -> PathBuf {
  let temporary = named(env, TEMPORARY);
  let inside = temporary.is_some() && temporary == named(env, SCRATCH_VARIABLE);

  inside
    .then(|| named(env, MACHINE_VARIABLE))
    .flatten()
    .or(temporary)
    .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

/// The variables a test run is started with, over `env`: the scratch folder this process stands in, else one
/// made once. None where the library cannot be preloaded here, which is said once.
pub fn test_variables(env: &Env) -> Vec<(String, String)> {
  let inherited =
    named(env, SCRATCH_VARIABLE).map(PathBuf::from).filter(|root| root.join(LIBRARY_NAME).is_file());
  let root = inherited.or_else(|| {
    let own = OWN.get_or_init(|| {
      make(&machine_temp(env))
        .inspect_err(|why| eprintln!("{}", fill_marks(&LANES.scratch.unavailable, &[("why", why)])))
        .ok()
    });

    own.as_ref().map(|own| own.path.clone())
  });
  let Some(root) = root else {
    return Vec::new();
  };
  let library = root.join(LIBRARY_NAME).to_string_lossy().into_owned();
  let preload = match named(env, PRELOAD) {
    Some(others) if others.split(':').any(|one| one == library) => others.to_owned(),
    Some(others) => format!("{library}:{others}"),
    None => library,
  };
  let root = root.to_string_lossy().into_owned();

  [
    (TEMPORARY, root.clone()),
    (SCRATCH_VARIABLE, root),
    (MACHINE_VARIABLE, machine_temp(env).to_string_lossy().into_owned()),
    (PRELOAD, preload),
  ]
  .map(|(name, value)| (name.to_owned(), value))
  .to_vec()
}

/// The folder this process made, taken away as it ends.
pub fn remove_own() {
  if let Some(Some(own)) = OWN.get() {
    clear(&own.path);
  }
}

/// Takes away every scratch folder under `base` whose process has let its lock go.
pub fn sweep(base: &Path) {
  // SAFETY: the call reads the process's own user and nothing else.
  let user = unsafe { libc::geteuid() };

  for entry in std::fs::read_dir(base).into_iter().flatten().flatten() {
    let name = entry.file_name();
    let ours = name.to_str().and_then(|name| name.strip_prefix(PREFIX)).is_some_and(|tail| {
      tail.len() == DIGITS && tail.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    let path = entry.path();

    if ours
      && entry.metadata().is_ok_and(|found| found.is_dir() && found.uid() == user)
      && let Some(_lock) = held(&path)
    {
      clear(&path);
    }
  }
}

// The folder's lock, where nobody holds it and the path still names the folder locked.
fn held(path: &Path) -> Option<File> {
  let folder = OpenOptions::new()
    .read(true)
    .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
    .open(path)
    .ok()?;
  // SAFETY: the descriptor is the open folder's own, and flock reads nothing else.
  let taken = unsafe { libc::flock(folder.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
  let locked = folder.metadata().ok()?;
  let standing = std::fs::symlink_metadata(path).ok()?;

  (taken && locked.dev() == standing.dev() && locked.ino() == standing.ino()).then_some(folder)
}

// Removes the folder. A test may leave a folder its owner cannot write, which is opened up first; what
// another user wrote stays.
fn clear(path: &Path) {
  if std::fs::remove_dir_all(path).is_err() {
    open_up(path);
    let _ = std::fs::remove_dir_all(path);
  }
}

fn open_up(folder: &Path) {
  let _ = std::fs::set_permissions(folder, Permissions::from_mode(0o700));

  for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
    if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
      open_up(&entry.path());
    }
  }
}

fn make(base: &Path) -> Result<Own, String> {
  let why = |error: std::io::Error| error.to_string();

  if LIBRARY.is_empty() {
    return Err(LANES.scratch.no_library.clone());
  }

  let base = base.canonicalize().map_err(why)?;
  sweep(&base);

  let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.subsec_nanos());

  for attempt in 0..16 {
    let number = clock.wrapping_add(std::process::id().rotate_left(16)).wrapping_add(attempt);
    let path = base.join(format!("{PREFIX}{number:0DIGITS$x}"));

    match DirBuilder::new().mode(0o700).create(&path) {
      Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
      made => made.map_err(why)?,
    }

    let Some(lock) = held(&path) else {
      continue;
    };

    return match furnish(&path) {
      Ok(()) => Ok(Own { path, _lock: lock }),
      Err(error) => {
        clear(&path);
        Err(error)
      }
    };
  }

  Err(LANES.scratch.no_name.clone())
}

// Writes the library into the fresh folder, opens the folder as `/tmp` is open and tries the preload.
fn furnish(folder: &Path) -> Result<(), String> {
  let why = |error: std::io::Error| error.to_string();
  let library = folder.join(LIBRARY_NAME);

  OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&library)
    .and_then(|mut file| file.write_all(LIBRARY))
    .map_err(why)?;
  std::fs::set_permissions(&library, Permissions::from_mode(0o755)).map_err(why)?;
  std::fs::set_permissions(folder, Permissions::from_mode(0o1777)).map_err(why)?;

  // The loader says it cannot preload on standard error and runs the program all the same.
  let tried = Command::new("true")
    .env(PRELOAD, &library)
    .stdin(Stdio::null())
    .output()
    .map_err(why)?;

  if tried.status.success() && tried.stderr.is_empty() {
    Ok(())
  } else {
    Err(String::from_utf8_lossy(&tried.stderr).trim().to_owned())
  }
}
