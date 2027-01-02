//! Which unit may have written a crate's incremental state, by what Cargo records of each unit's last compile:
//! the incremental directory's name carries only the crate's name and a hash no fingerprint names.

use std::path::Path;

use crate::prune::{entries_of, modified_ms, name_of};

const INVOKED_NAME: &str = "invoked.timestamp";
const BUILD_SCRIPT: &str = "build_script_";

/// When a unit's last compile ran and the targets it compiled.
pub(crate) struct Compile {
  from: i64,
  to: i64,
  targets: Vec<String>,
}

impl Compile {
  /// The compile the fingerprint directory records: Cargo writes `invoked.timestamp` and an empty hash file
  /// before the compiler runs and fills that file once it succeeded, so one that did not leaves no start to the
  /// last that did. None where the directory records no compile.
  pub(crate) fn read(fingerprint: &Path) -> Option<Self> {
    let mut invoked = None;
    let mut written = i64::MIN;
    let mut targets = Vec::new();
    let mut unfinished = false;

    for entry in entries_of(fingerprint) {
      let name = name_of(&entry);
      let Ok(held) = entry.metadata() else { continue };

      if name == INVOKED_NAME {
        invoked = Some(modified_ms(&held));
        continue;
      }

      written = written.max(modified_ms(&held));
      unfinished |= held.len() == 0;
      targets.extend(name.strip_suffix(".json").map(|target| target.replace('-', "_")));
    }

    let invoked = invoked?;

    Some(Self {
      from: if unfinished { i64::MIN } else { invoked },
      to: written.max(invoked),
      targets,
    })
  }

  /// Whether this compile may have written the state of the crate `krate` last changed at `at`.
  pub(crate) fn may_have_written(&self, krate: &str, at: i64) -> bool {
    let target = format!("_{krate}");
    // A package's build script may be named like any crate, `build_script_main` beside `main`.
    let same = |named: &String| {
      named.ends_with(&target) && named.contains(BUILD_SCRIPT) == krate.starts_with(BUILD_SCRIPT)
    };

    (self.from..=self.to).contains(&at) && self.targets.iter().any(same)
  }
}
