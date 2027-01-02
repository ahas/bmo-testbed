//! The gate a deployment passes before anything changes: what is asked of it and what it answers.

use std::path::Path;

use bmo_testbed_client::{PartTime, TestRun};
use bmo_testbed_core::declaration::Declaration;
use bmo_testbed_core::logs::shown_log;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_record::{GateGround, GatePass, Record};

use super::iso;
use crate::expansion::LaidTree;
use crate::tree::short;

/// What the gate is asked: the commit, in the checkout it is taken from, over the range from what was live,
/// whether its suite runs: not where a passed run of the whole suite on the commit stands already, and the
/// earlier pass on the footing it finds itself on, which leaves it out whole.
pub struct GateAsk<'a> {
  /// The checkout the commit is taken from, which a gate on another machine makes its bench from.
  pub root: &'a Path,
  /// The build tree at the commit, its outside trees laid at their committed heads, which a gate on this
  /// machine reads in place of the checkout's working tree (docs/deploy.md, 「The releases」).
  pub tree: &'a Path,
  pub commit: &'a str,
  pub since: Option<&'a str>,
  pub suite: bool,
  /// The head of every repository laid beside `tree`, which a gate on this machine judges with it.
  pub heads: &'a [String],
  /// The commit's own declaration, whose static check and suite a gate on this machine runs over `tree`.
  pub declaration: &'a Declaration,
  /// The pass an earlier gate wrote on the footing given, asked once the gate knows its footing; none where
  /// none stands.
  pub earlier: &'a dyn Fn(&GateFooting) -> Option<GatePass>,
}

/// What a gate stands on beside the commit and its range: the head of every repository laid beside the tree it
/// judges, the toolchains its machine answered there, and that machine's label where it is not this one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GateFooting {
  pub heads: Vec<String>,
  pub toolchains: String,
  pub machine: Option<String>,
}

/// The gate's answer where an earlier pass on its footing leaves it out: passed, running nothing.
pub fn passed_before(footing: GateFooting, earlier: GatePass) -> GateOutcome {
  GateOutcome {
    passed: true,
    footing: Some(footing),
    earlier: Some(earlier),
    ..GateOutcome::default()
  }
}

/// A gate that asks nothing earlier: the footing it finds is never passed before.
pub fn none_earlier(_: &GateFooting) -> Option<GatePass> {
  None
}

/// A passed run of the whole suite on the commit, which the gate takes in place of its own suite: the test
/// run as the record holding it reads, and the machine whose record that is where it is not this one.
#[derive(Debug, Clone, PartialEq)]
pub struct SuitePassed {
  pub run: TestRun,
  pub machine: Option<String>,
}

/// The name of the step a gate writes where it ran nothing for want of a program.
pub const PROGRAMS_STEP: &str = "programs";
/// The name of the step running the suites of the repositories that build on the deployed one.
pub const DEPENDENTS_STEP: &str = "dependents";

/// One heavy step the gate ran, as the progress record writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct GateStep {
  pub name: String,
  pub code: i64,
  pub waited_seconds: f64,
  pub ran_seconds: f64,
}

/// What the gate came to: whether the commit passed, why not where it did not, whether that was the connection
/// to the gate's machine breaking under it, the tests that passed only when run once more, each with its unit,
/// the steps it ran, and the passed run it took in place of its suite where it found one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GateOutcome {
  pub passed: bool,
  pub reason: String,
  /// The connection to the gate's machine broke under it, as `reason` says, so the run tries again.
  pub broken: bool,
  /// The gate ran nothing, its machine's PATH finding none of a program the static check needs, as `reason` says.
  pub unprovided: bool,
  pub flaky: Vec<(String, String)>,
  pub steps: Vec<GateStep>,
  /// What the parts inside the steps took: each static step, each unit of the suite and its build.
  pub parts: Vec<PartTime>,
  pub suite_passed: Option<SuitePassed>,
  /// What the gate stood on, where it could tell; a pass is written on it.
  pub footing: Option<GateFooting>,
  /// The earlier pass on the same footing that left the gate out whole.
  pub earlier: Option<GatePass>,
}

/// The ground a deployment's gate stands on: the repository, the commit, the range's start and the footing the
/// gate found, its heads in order so the same trees read alike however they were laid.
pub fn gate_ground(
  repository: &str,
  commit: &str,
  since: Option<&str>,
  footing: &GateFooting,
) -> GateGround {
  let mut heads = footing.heads.clone();

  heads.sort();
  heads.dedup();

  GateGround {
    repository: repository.to_owned(),
    commit: commit.to_owned(),
    since: since.map(str::to_owned),
    heads,
    toolchains: footing.toolchains.clone(),
  }
}

/// The newest pass the record under a data root holds on the ground, written within the policy's hours before
/// the moment given; none where it holds none or cannot be read.
pub fn gate_passed(data_root: &Path, ground: &GateGround, now_ms: i64) -> Option<GatePass> {
  let since = now_ms.saturating_sub(DEPLOY.numbers.passed_gate_hours.saturating_mul(60 * 60 * 1000));

  Record::open(data_root)
    .and_then(|record| record.gate_passed(ground, since))
    .ok()
    .flatten()
}

/// The line saying the gate is left out for an earlier pass on the same ground.
pub fn gate_left_out_before(earlier: &GatePass) -> String {
  let said = &DEPLOY.run;
  let on = earlier
    .machine
    .as_deref()
    .map(|machine| fill_marks(&said.on, &[("machine", machine)]))
    .unwrap_or_default();

  fill_marks(
    &said.gate_passed_before,
    &[("commit", &short(&earlier.ground.commit)), ("when", &iso(earlier.at)), ("on", &on)],
  )
}

/// The passed run of a repository's whole suite on a commit that the record under a data root holds, however
/// long ago it began (docs/deploy.md, 「What the deploy run does, in order」); none where it holds none, or
/// cannot be read.
pub fn passed_suite(data_root: &Path, repository: &str, commit: &str) -> Option<TestRun> {
  Record::open(data_root)
    .and_then(|record| record.passed_suite(repository, commit))
    .ok()
    .flatten()
}

/// The line saying the gate's suite is left out for a passed run: the run, when it began, where and its log.
pub fn suite_left_out(passed: &SuitePassed) -> String {
  let said = &DEPLOY.run;
  let run = &passed.run;
  let on = passed
    .machine
    .as_deref()
    .map(|machine| fill_marks(&said.on, &[("machine", machine)]))
    .unwrap_or_default();

  fill_marks(
    &said.suite_left_out,
    &[
      ("id", &run.id.to_string()),
      ("commit", &short(run.commit.as_deref().unwrap_or_default())),
      ("when", &iso(run.started_at)),
      ("checkout", &run.checkout),
      ("on", &on),
      ("log", &shown_log(&run.log_path)),
    ],
  )
}

/// The Cargo release build asked of the gate: the commit, the build tree it is read from, the profile, the
/// binaries wanted, and the directory they are to stand in once built.
pub struct BuildAsk<'a> {
  pub root: &'a Path,
  pub commit: &'a str,
  pub tree: &'a Path,
  pub profile: &'a str,
  pub binaries: &'a [String],
  pub built: &'a Path,
  /// The labels of the gate's machines no build is asked of (docs/deploy.md, 「Where a deployment runs」).
  pub skipped: &'a [String],
  /// The machine asked ahead of the others and taken busy or not, the others where it cannot be reached.
  pub first: Option<&'a str>,
  /// The deployed version the build compiles in, handed it as the policy's variable.
  pub version: &'a str,
  /// Takes a line the deployment warns of.
  pub warn: &'a dyn Fn(String),
}

/// Why the Cargo release build the gate ran on its own machine did not end built: it failed, with the exit
/// code it ended on where one names it and what was said, or the connection to that machine broke under it,
/// as the line naming the machine says.
#[derive(Debug, Clone, PartialEq)]
pub enum GateFault {
  Failed { code: Option<i64>, said: String },
  Broken(String),
}

/// A release build a placed machine made: its label and the trees it built against, at their commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltThere {
  pub machine: String,
  pub trees: Vec<LaidTree>,
}

/// The units a live release marks for the placed machines, asked of the gate: each by its unit name with the
/// release's text of it, and the timers to start there (docs/deploy.md, 「The unit links」).
pub struct LaidUnits<'a> {
  pub units: &'a [(String, String)],
  pub timers: &'a [String],
}

/// What a gate run ahead of its turn is asked, while the deployment waits for its seat of the line.
pub struct AheadAsk<'a> {
  /// The checkout the commit is taken from.
  pub root: &'a Path,
  pub commit: &'a str,
  pub since: Option<&'a str>,
  pub suite: bool,
  pub declaration: &'a Declaration,
}

/// A gate under way ahead of the deployment's turn. Dropped, it is called off.
pub trait Ahead {
  /// Whether it has failed, on the sibling heads as they stand now.
  fn failed(&self) -> bool;

  /// The deployment's seat of the line came: it is called off where it has not claimed the gate, unless it has
  /// the gate first, which its outcome then waits for.
  fn seat_came(&self);

  /// What it came to, waited for where it claimed the gate; none where the gate is still to be run.
  fn outcome(&self) -> Option<GateOutcome>;
}

/// What stands of what a release runs elsewhere, built before it goes live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuiltAhead {
  Ready,
  Going,
  /// It is not being built ahead; the reason.
  Failed(String),
}

/// Where a release build goes once a machine's binaries ask for a newer C library than this machine's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BuildFallback {
  /// It is built here.
  #[default]
  Here,
  /// The next machine is asked, and it is built here where none is left to ask.
  NextThenHere,
  /// The next machine is asked, and the deployment fails where none is left to ask.
  NextOnly,
}

/// The gate a deployment passes before anything changes: the declared static check and the suite; and the
/// Cargo release build and the units marked for them, where the gate has other machines.
pub trait Gate {
  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome;

  /// The gate started ahead of its turn; none where it runs in the line alone.
  fn ahead(&self, _: &AheadAsk<'_>) -> Option<Box<dyn Ahead>> {
    None
  }

  /// What the release of `commit` runs elsewhere, built from the build tree at `tree` while the release before
  /// it is live: started where it was not, else looked at. Safe to ask again; none where the release has
  /// nothing of the kind.
  fn build_ahead(&self, _tree: &Path, _commit: &str) -> Option<BuiltAhead> {
    None
  }

  /// The seat of the deployment line the run holds, which says the machine the gate's work goes to first
  /// (docs/deploy.md, 「The deployment line」).
  fn start_at(&self, _seat: usize) {}

  /// The labels of the machines the gate's work may go to, in the settings' order; none where it runs here.
  fn machines(&self) -> Vec<String> {
    Vec::new()
  }

  /// The Cargo release build run elsewhere, its binaries brought into the directory asked, answered with the
  /// machine that built them; none where the build runs here.
  fn build(&self, _: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    None
  }

  /// What the deployment does with a release build built elsewhere that this machine's C library cannot run.
  fn build_fallback(&self) -> BuildFallback {
    BuildFallback::Here
  }

  /// The units laid on each of the gate's machines and their timers started there: each machine's label, with
  /// what it said where they were not.
  fn lay_units(&self, _: &LaidUnits<'_>) -> Vec<(String, Result<(), String>)> {
    Vec::new()
  }

  /// The testbed each of the gate's machines runs brought to a live release that carries one, which must then
  /// name `commit` as the release it was built from (docs/deploy.md, 「Where a deployment runs」): each machine's
  /// label, with the files written there, or what it answered where the testbed there was not brought to it;
  /// none for a machine the caller keeps as it stands, or where the release carries no testbed.
  fn bring_testbed(&self, _release: &Path, _commit: &str) -> Vec<(String, Result<Vec<String>, String>)> {
    Vec::new()
  }

  /// The gate that runs this machine's work, for a deployment holding this machine's seat of the line (docs/deploy.md,
  /// 「The deployment line」); none where this gate's work is this machine's already.
  fn here(&self) -> Option<&dyn Gate> {
    None
  }

  /// The suites of the repositories that build on this one, run where the change is major. A gate that keeps
  /// none passes.
  fn dependents(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }
}

/// A deployment's gate on this machine's seat of the line: its check, its build and its dependents' suites run by the
/// work gate, on this machine, the check passed to the placed gate where this machine lacks a program of it; the units and the testbed of the placed machines still laid by the placed gate.
pub struct HereWork<'a> {
  pub work: &'a dyn Gate,
  pub rest: &'a dyn Gate,
}

impl Gate for HereWork<'_> {
  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    let outcome = self.work.pass(ask);

    if outcome.unprovided { self.rest.pass(ask) } else { outcome }
  }

  // The machines whose builds the run keeps marks of, though this seat builds here.
  fn machines(&self) -> Vec<String> {
    self.rest.machines()
  }

  // The machine asked first is asked even from this seat, which builds where that one cannot be had.
  fn build(&self, ask: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    let machines = self.rest.machines();
    let asked =
      |first: &&str| machines.iter().any(|one| one == first) && !ask.skipped.iter().any(|one| one == first);
    let Some(first) = ask.first.filter(asked) else { return self.work.build(ask) };
    let others = machines.iter().filter(|one| *one != first);
    let skipped: Vec<String> = others.chain(ask.skipped).cloned().collect();

    match self.rest.build(&BuildAsk {
      skipped: &skipped,
      ..*ask
    }) {
      Some(Err(GateFault::Broken(_))) | None => self.work.build(ask),
      built => built,
    }
  }

  fn build_ahead(&self, tree: &Path, commit: &str) -> Option<BuiltAhead> {
    self.rest.build_ahead(tree, commit)
  }

  fn lay_units(&self, laid: &LaidUnits<'_>) -> Vec<(String, Result<(), String>)> {
    self.rest.lay_units(laid)
  }

  fn bring_testbed(&self, release: &Path, commit: &str) -> Vec<(String, Result<Vec<String>, String>)> {
    self.rest.bring_testbed(release, commit)
  }

  fn dependents(&self, ask: &GateAsk<'_>) -> GateOutcome {
    self.work.dependents(ask)
  }
}

/// The gate a caller that already ran it hands in: passed.
pub struct Passed;

impl Gate for Passed {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }
}
