//! The gate before the compile cache (docs/deploy.md, 「The Cargo build directory」): a folder under the build
//! root holding the compiler wrapper builds go through and the two locks by which the cache's server is closed
//! to them while it is restarted, so that a compile meanwhile runs without the cache instead of failing.

use std::fs::{File, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bmo_testbed_core::policy::compile_cache::COMPILE_CACHE;
use bmo_testbed_core::queue::try_flock;

use crate::cargo::CACHE_PROGRAM;
use crate::crates::put_in_place;

/// The gate's folder under the build root. A build running through the wrapper fails where it is removed, so
/// whatever clears the build root leaves it.
pub const GATE_DIR_NAME: &str = "compile-cache";

const WRAPPER: &str = include_str!("compile-cache-wrapper.sh");
const REFUSING_WRAPPER: &str = include_str!("refusing-wrapper.sh");
const REFUSING_WRAPPER_NAME: &str = "refusing-wrapper";
// A folder of its own: a binary of an earlier version writes its wrapper, which unlinks no shared output, at
// the gate's own `sccache`.
const WRAPPER_DIR_NAME: &str = "sharing";
// The wrapper names these two itself.
const CLOSING_LOCK_NAME: &str = "closing.lock";
const IN_USE_LOCK_NAME: &str = "in-use.lock";

/// Where the wrapper of the gate in the folder `gate` stands.
pub fn wrapper_path(gate: &Path) -> PathBuf {
  gate.join(WRAPPER_DIR_NAME).join(CACHE_PROGRAM)
}

/// The wrapper of the gate in the folder `gate`, written where it does not stand as it is here. It carries the
/// cache's own program name because the `cc` crate hands C and C++ compiles to a `RUSTC_WRAPPER` only under a
/// name it knows; the folder therefore never goes on a search path, where the wrapper would call itself.
pub fn place_wrapper(gate: &Path) -> PathBuf {
  placed(wrapper_path(gate), WRAPPER)
}

/// The wrapper in the folder `gate` through which the compiler answers about itself and compiles nothing,
/// written as `place_wrapper` writes its own.
pub fn place_refusing_wrapper(gate: &Path) -> PathBuf {
  placed(gate.join(REFUSING_WRAPPER_NAME), REFUSING_WRAPPER)
}

fn placed(wrapper: PathBuf, text: &str) -> PathBuf {
  let stands = std::fs::read_to_string(&wrapper).is_ok_and(|held| held == text)
    && std::fs::metadata(&wrapper).is_ok_and(|held| held.permissions().mode() & 0o111 != 0);

  if !stands {
    put_in_place(&wrapper, |made| {
      std::fs::write(made, text)?;
      std::fs::set_permissions(made, Permissions::from_mode(0o755))
    });
  }

  wrapper
}

/// The gate held closed: compiles starting meanwhile run without the cache, until this is dropped.
pub struct ClosedGate {
  _closing: File,
  _in_use: File,
}

/// The gate in the folder `gate` closed once every compile going through the cache has ended, or none, the
/// gate left open, where they have not within `wait`.
pub fn close_gate(gate: &Path, wait: Duration) -> Option<ClosedGate> {
  let _ = std::fs::create_dir_all(gate);
  let deadline = Instant::now() + wait;

  // In this order: from the first lock no compile starts through the cache, so the second is had once those
  // already going have ended.
  let closing = locked_by(&gate.join(CLOSING_LOCK_NAME), deadline)?;
  let in_use = locked_by(&gate.join(IN_USE_LOCK_NAME), deadline)?;

  Some(ClosedGate {
    _closing: closing,
    _in_use: in_use,
  })
}

// A starting compile holds the first lock for a moment too, so each is asked for until the deadline.
fn locked_by(path: &Path, deadline: Instant) -> Option<File> {
  loop {
    if let Some(lock) = try_flock(path) {
      return Some(lock);
    }

    if Instant::now() >= deadline {
      return None;
    }

    std::thread::sleep(Duration::from_millis(COMPILE_CACHE.close_poll_milliseconds));
  }
}
