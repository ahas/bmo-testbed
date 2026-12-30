//! The libraries a build took too long to compile, read from the times Cargo leaves in its fingerprint
//! directories.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::policy::fill_shown;
use crate::policy::suite::SUITE;

pub const FINGERPRINT_DIR: &str = ".fingerprint";
/// The file Cargo writes as a unit's compile or build script run starts.
pub const INVOKED_NAME: &str = "invoked.timestamp";
// The file Cargo writes as a library unit's compile ends is named by this and the library.
const LIBRARY_PREFIX: &str = "lib-";

/// A line for each library in the build directory `profile` whose compile started at `since` or later and took
/// past the limit.
pub fn slow_libraries(profile: &Path, since: SystemTime) -> Vec<String> {
  let words = &SUITE.slow_library;
  let limit = Duration::from_secs(words.seconds);
  let Ok(units) = std::fs::read_dir(profile.join(FINGERPRINT_DIR)) else {
    return Vec::new();
  };
  let mut lines = Vec::new();

  for unit in units.flatten().map(|unit| unit.path()) {
    let modified = |name: &str| std::fs::metadata(unit.join(name)).and_then(|file| file.modified());
    let Ok(invoked) = modified(INVOKED_NAME) else { continue };

    if invoked < since {
      continue;
    }

    for file in std::fs::read_dir(&unit).into_iter().flatten().flatten() {
      let name = file.file_name().to_string_lossy().into_owned();
      let Some(library) = name.strip_prefix(LIBRARY_PREFIX).filter(|library| !library.ends_with(".json"))
      else {
        continue;
      };
      let Ok(took) = modified(&name).map(|done| done.duration_since(invoked).unwrap_or_default()) else {
        continue;
      };

      if took > limit {
        let minutes = |span: Duration| format!("{:.1}", span.as_secs_f64() / 60.0);

        lines.push(fill_shown(
          &words.line,
          &[("library", &library), ("minutes", &minutes(took)), ("limit", &minutes(limit))],
        ));
      }
    }
  }

  lines.sort();
  lines
}

/// Whether a line of a build's output is one `slow_libraries` wrote.
pub fn names_slow_library(line: &str) -> bool {
  SUITE
    .slow_library
    .line
    .split_once('{')
    .is_some_and(|(opening, _)| line.starts_with(opening))
}
