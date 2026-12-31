//! The list of what a runner has or can install, as a run brought it, kept under the data root: a run needing
//! something none of it gives is not sent (docs/boundary.md, 「GitHub Actions' runners」).

use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

use bmo_testbed_core::declaration::Test;
use bmo_testbed_core::policy::runners::RUNNERS;

use crate::runner_holds::Holds;

const HOLDS_FILE: &str = "testbed/runners-holds.json";

/// Whether a run is to bring a new list: none is kept, or the one kept is old.
pub(super) fn wanted(data_root: &Path) -> bool {
  let age = std::fs::metadata(data_root.join(HOLDS_FILE))
    .and_then(|kept| kept.modified())
    .ok()
    .and_then(|kept| kept.elapsed().ok());

  age.is_none_or(|age| age >= Duration::from_secs(RUNNERS.send.holds_seconds))
}

/// A list a run brought, kept in place of the one before; one that does not read is dropped.
pub(super) fn keep(data_root: &Path, list: &[u8]) {
  if serde_json::from_slice::<Holds>(list).is_err() {
    return;
  }

  let file = data_root.join(HOLDS_FILE);
  let folder = file.parent().unwrap_or(data_root);
  let kept = std::fs::create_dir_all(folder)
    .and_then(|()| tempfile::NamedTempFile::new_in(folder))
    .and_then(|mut whole| {
      whole.write_all(list)?;
      whole.persist(&file).map(drop).map_err(Into::into)
    });

  if let Err(why) = kept {
    eprintln!("{}: {why}", file.display());
  }
}

/// The programs and packages of a run a runner neither has nor can be given; none where no list is kept.
pub(super) fn lacking(data_root: &Path, test: &Test, programs: &[String]) -> Vec<String> {
  let listed = std::fs::read(data_root.join(HOLDS_FILE)).ok();
  let Some(holds) = listed.and_then(|list| serde_json::from_slice::<Holds>(&list).ok()) else {
    return Vec::new();
  };
  let given = |program: &str| {
    test.tool.iter().chain(&RUNNERS.tool).any(|tool| tool.programs.contains_key(program))
  };

  programs
    .iter()
    .filter(|program| !holds.has_program(program) && !given(program))
    .chain(test.packages.iter().filter(|package| !holds.packages.contains(*package)))
    .cloned()
    .collect()
}
