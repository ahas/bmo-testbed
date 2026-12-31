//! The `runner-holds` verb (docs/boundary.md, 「`runner-holds`」): what a runner has or can install, which the
//! sending side reads before it sends a run.

use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;
use serde::{Deserialize, Serialize};

use crate::runner_packages::read_index;
use crate::words::RunnerHoldsArgs;

/// The file of a job's results holding it.
pub(crate) const HOLDS_NAME: &str = "holds.json";

/// What a runner has or can install.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Holds {
  /// The programs its `PATH` finds.
  pub programs: BTreeSet<String>,
  /// The programs its distribution's command index gives a package for.
  pub commands: BTreeSet<String>,
  /// The distribution's packages.
  pub packages: BTreeSet<String>,
}

impl Holds {
  pub fn has_program(&self, program: &str) -> bool {
    self.programs.contains(program) || self.commands.contains(program)
  }
}

/// `runner-holds`: the lists as JSON; 2 where the index or the package names do not read.
pub(crate) fn runner_holds(args: &RunnerHoldsArgs) -> u8 {
  let unread = |path: &Path, why: &str| {
    let marks: [(&str, &dyn std::fmt::Display); 2] = [("path", &path.display()), ("why", &why)];

    eprintln!("{}", fill_shown(&RUNNERS.words.unread_holds, &marks));
    REFUSED_EXIT_CODE
  };
  let index = match read_index(&args.index) {
    Ok(index) => index,
    Err(why) => return unread(&args.index, &why),
  };
  let packages = match std::fs::read_to_string(&args.packages) {
    Ok(text) => text.lines().map(str::to_owned).collect(),
    Err(why) => return unread(&args.packages, &why.to_string()),
  };
  let commands = index
    .iter()
    .filter_map(|paragraph| paragraph.get("commands"))
    .flat_map(|commands| commands.split(',').map(|one| one.trim().to_owned()).collect::<Vec<_>>())
    .collect();
  let holds = Holds {
    programs: on_the_path(),
    commands,
    packages,
  };

  match serde_json::to_string(&holds) {
    Ok(text) => {
      println!("{text}");
      0
    }
    Err(why) => unread(&args.index, &why.to_string()),
  }
}

fn on_the_path() -> BTreeSet<String> {
  let path = std::env::var_os("PATH").unwrap_or_default();

  std::env::split_paths(&path)
    .filter_map(|folder| std::fs::read_dir(folder).ok())
    .flatten()
    .filter_map(Result::ok)
    .filter(|entry| {
      std::fs::metadata(entry.path())
        .is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
    })
    .filter_map(|entry| entry.file_name().into_string().ok())
    .collect()
}
