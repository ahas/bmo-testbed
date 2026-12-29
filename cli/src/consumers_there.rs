//! The consumer check built on another machine (docs/boundary.md, 「`dependents`」): the plan `dependents
//! --build` reads, and the events it says on standard output.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::process_env;
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_deploy::expansion::mirrored;
use bmo_testbed_deploy::run::run_quiet;
use bmo_testbed_suite::consumers::{Changed, Consumer, Reached, Source};
use serde::{Deserialize, Serialize};

use crate::consumers::{ConsumerAsk, LOCK, Outcome, build_planned};
use crate::own::called_from;

/// Everything another machine builds a consumer check from.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct BuildPlan {
  pub(crate) changed: Vec<PlannedChange>,
  pub(crate) consumers: Vec<PlannedConsumer>,
  pub(crate) sources: Vec<PlannedSource>,
  pub(crate) locks: Locks,
  /// The consumers already passed as they stand, which are not built.
  pub(crate) passed: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PlannedChange {
  pub(crate) name: String,
  pub(crate) base: String,
  pub(crate) head: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PlannedConsumer {
  pub(crate) name: String,
  pub(crate) reads: Vec<String>,
  pub(crate) changed: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PlannedSource {
  pub(crate) name: String,
  /// Where the repository stands on the planning machine.
  pub(crate) root: PathBuf,
  pub(crate) commit: String,
}

/// The lock texts of the changed repositories at the change's commits and before it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Locks {
  pub(crate) head: Vec<String>,
  pub(crate) base: Vec<String>,
}

impl Locks {
  /// A repository holding no lock on a side gives none there.
  pub(crate) fn of(changed: &[Changed]) -> Self {
    let held = |checkout: &Path, commit: &str| {
      let line = ["git", "show", &format!("{commit}:{LOCK}")].map(str::to_owned);
      let shown = run_quiet(&line, Some(checkout));

      shown.ok.then_some(shown.out)
    };

    Self {
      head: changed.iter().filter_map(|one| held(&one.checkout, &one.head)).collect(),
      base: changed.iter().filter_map(|one| held(&one.checkout, &one.base)).collect(),
    }
  }
}

impl BuildPlan {
  /// The plan's selection, each repository's commits read from its clone under `store`.
  pub(crate) fn reached(&self, store: &Path) -> Reached {
    Reached {
      consumers: self
        .consumers
        .iter()
        .map(|one| Consumer {
          name: one.name.clone(),
          reads: one.reads.clone(),
          changed: one.changed.clone(),
        })
        .collect(),
      sources: self
        .sources
        .iter()
        .map(|one| Source {
          name: one.name.clone(),
          root: one.root.clone(),
          checkout: mirrored(store, &one.root),
          commit: one.commit.clone(),
        })
        .collect(),
      unread: Vec::new(),
    }
  }

  // The changed repositories, whose checkouts stay on the planning machine: the plan carries their locks.
  fn changes(&self) -> Vec<Changed> {
    self
      .changed
      .iter()
      .map(|one| Changed {
        name: one.name.clone(),
        checkout: PathBuf::new(),
        base: one.base.clone(),
        head: one.head.clone(),
      })
      .collect()
  }
}

/// One line of the build's standard output.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub(crate) enum Event {
  Said { line: String },
  Passed { name: String },
  Ended(Built),
}

/// The end of a check that was made.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Built {
  pub(crate) code: u8,
  pub(crate) outcomes: BTreeMap<String, Outcome>,
  pub(crate) log: PathBuf,
}

/// A check that was not made: the code the command ends with, and why.
pub(crate) struct NotBuilt {
  pub(crate) code: u8,
  pub(crate) why: String,
}

/// One event written as one line.
pub(crate) fn tell(event: &Event) {
  match serde_json::to_string(event) {
    Ok(line) => println!("{line}"),
    Err(why) => eprintln!("{why}"),
  }
}

/// `dependents --build`: the plan in `file` built over the clones in the folder the words were given in.
pub(crate) fn build(file: &str) -> u8 {
  let base = called_from();
  let path = base.join(file);
  let read = std::fs::read(&path)
    .map_err(|why| why.to_string())
    .and_then(|text| serde_json::from_slice::<BuildPlan>(&text).map_err(|why| why.to_string()))
    .and_then(|plan| {
      let store = std::fs::canonicalize(&base).map_err(|why| why.to_string())?;

      Ok((plan, store))
    });
  let (plan, store) = match read {
    Ok(read) => read,
    Err(why) => {
      let words = &DEPENDENTS.consumers.unplanned;

      eprintln!("{}", fill_shown(words, &[("path", &path.display()), ("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };
  let ask = ConsumerAsk {
    changed: &plan.changes(),
    data_root: &data_root(),
    env: &process_env(),
    say: &|line| {
      tell(&Event::Said {
        line: line.to_owned(),
      })
    },
    stop: &Stop::default(),
  };

  match build_planned(&plan, &store, &ask) {
    Ok(built) => {
      let code = built.code;

      tell(&Event::Ended(built));
      code
    }
    Err(not) => {
      eprintln!("{}", not.why);
      not.code
    }
  }
}
