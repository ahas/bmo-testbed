//! How long a command's turns waited and ran (docs/testbed.md, 「The result」), kept by its repository and
//! command and written as each turn is let go, however short it was.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::command_record::{CommandKey, keep_record};
use crate::policy::lanes::LANES;
use crate::queue::now_ms;
use crate::turn::Env;

/// One turn of a command, from asked to let go.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TurnRun {
  pub waited_seconds: f64,
  pub ran_seconds: f64,
  /// It ran in a short command's seat.
  pub short: bool,
  /// When it ended, in milliseconds.
  pub ended: i64,
  /// The placed machine that ran it; none for this one.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub machine: Option<String>,
  /// The checkout it ran for.
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub checkout: String,
  /// Whether it built from nothing; none where that is not known, and the run then says nothing of how long
  /// its command takes.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cold: Option<bool>,
}

#[derive(Serialize, Deserialize)]
struct Kept {
  repository: String,
  command: String,
  runs: Vec<TurnRun>,
}

/// The file keeping the last turns of one command in one folder of a repository, whatever checkout and machine
/// it ran in.
#[derive(Debug)]
pub struct TurnRuns {
  file: PathBuf,
  repository: String,
  command: String,
}

impl TurnRuns {
  /// The record of `command` run in `checkout`; none where the command has no key.
  pub fn of(env: &Env, checkout: &str, command: &str) -> Option<Self> {
    CommandKey::of(env, checkout, command).map(|key| Self::keyed(&key))
  }

  pub(crate) fn keyed(key: &CommandKey) -> Self {
    Self {
      file: key.file_in("turn-runs"),
      repository: key.repository.clone(),
      command: key.command.clone(),
    }
  }

  /// The turns of this machine kept, oldest first; a record that does not read is no record.
  pub fn runs(&self) -> Vec<TurnRun> {
    let mut here: Vec<TurnRun> = self.every_run().into_iter().filter(|run| run.machine.is_none()).collect();

    here.split_off(here.len().saturating_sub(LANES.memory_gate.kept_peaks))
  }

  /// The turns kept of every machine the command ran on, oldest first.
  pub fn every_run(&self) -> Vec<TurnRun> {
    runs_of(&self.file)
  }

  /// The turns of every command kept under this command's data root, by the file that keeps each.
  pub fn every_command(&self) -> Vec<(bool, Vec<TurnRun>)> {
    let folder = self.file.parent().map(std::fs::read_dir);

    folder
      .into_iter()
      .flatten()
      .flatten()
      .flatten()
      .map(|entry| (entry.path() == self.file, runs_of(&entry.path())))
      .collect()
  }

  /// A turn kept, the oldest past the policy's count let go: counted apart for each machine, and for its
  /// builds from nothing, so that neither crowds out another.
  pub fn keep(&self, run: TurnRun) {
    let alike = |other: &TurnRun| other.machine == run.machine && other.cold == run.cold;
    let mut runs = self.every_run();

    runs.push(run.clone());

    let mut past = runs
      .iter()
      .filter(|other| alike(other))
      .count()
      .saturating_sub(LANES.memory_gate.kept_peaks);

    runs.retain(|other| {
      let drop = past > 0 && alike(other);

      past -= usize::from(drop);
      !drop
    });

    let kept = Kept {
      repository: self.repository.clone(),
      command: self.command.clone(),
      runs,
    };

    if let Ok(text) = serde_json::to_string(&kept) {
      keep_record(&self.file, &text, LANES.memory_gate.keep_days);
    }
  }
}

fn runs_of(file: &Path) -> Vec<TurnRun> {
  std::fs::read_to_string(file)
    .ok()
    .and_then(|text| serde_json::from_str::<Kept>(&text).ok())
    .map_or_else(Vec::new, |kept| kept.runs)
}

/// What a run in `folder` that nobody told of a build is kept as: not from nothing where no Cargo workspace
/// holds the folder, unknown where one does.
pub(crate) fn unbuilt(folder: &Path) -> Option<bool> {
  (!folder.ancestors().any(|folder| folder.join("Cargo.toml").is_file())).then_some(false)
}

/// A turn from the moment it came; its wait and run are kept when it is dropped, unless the machine failed it.
#[derive(Debug)]
pub struct Timing {
  runs: TurnRuns,
  waited_seconds: f64,
  short: bool,
  came: Instant,
  checkout: String,
  cold: Cell<Option<bool>>,
  spoiled: Cell<bool>,
}

impl Timing {
  pub(crate) fn start(runs: TurnRuns, waited_seconds: f64, short: bool, checkout: &str) -> Self {
    Self {
      runs,
      waited_seconds,
      short,
      came: Instant::now(),
      checkout: checkout.to_owned(),
      cold: Cell::new(unbuilt(Path::new(checkout))),
      spoiled: Cell::new(false),
    }
  }

  /// Says whether the turn's command builds from nothing.
  pub fn built_from_nothing(&self, cold: bool) {
    self.cold.set(Some(cold));
  }

  /// Says the machine failed the command, whose time then says nothing of it.
  pub fn spoil(&self) {
    self.spoiled.set(true);
  }
}

impl Drop for Timing {
  fn drop(&mut self) {
    if self.spoiled.get() {
      return;
    }

    self.runs.keep(TurnRun {
      waited_seconds: self.waited_seconds,
      ran_seconds: self.came.elapsed().as_secs_f64(),
      short: self.short,
      ended: now_ms(),
      machine: None,
      checkout: std::mem::take(&mut self.checkout),
      cold: self.cold.get(),
    });
  }
}
