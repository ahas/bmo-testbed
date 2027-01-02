//! `deploy` and `backups` (docs/boundary.md, 「The verbs」; docs/deploy.md): the deploy run started in a
//! transient unit of its own and run there, its gate answered by the suite crate; and the backups sent away
//! and rotated, one run at a time. The runs themselves are the deploy crate's; this is the verbs' side.

use crate::deploy_sources::daily_place;
use crate::lock_line::follow_commit;
use bmo_testbed_deploy::deployment::BuiltThere;
use bmo_testbed_deploy::deployment::{FollowCommit, follow};
use bmo_testbed_deploy::expansion::LaidTree;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bmo_testbed_client::{CommandRun, DeploymentRollback, PageQuery, PartTime, TestRun, TestRunState};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::machine_hook::machine_hook;
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::missing::missing_lines;
use bmo_testbed_core::policy::artifacts::ARTIFACTS;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::deploy_steps::DeployStep as OwnStep;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::policy::versions::VERSIONS;
use bmo_testbed_core::queue::{LockWait, now_ms, take_lock};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  Env, FRONT_VARIABLE, Lane, NOT_RUN_EXIT_CODE, Race, StaysKind, harness_pid, process_env,
};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_deploy::again::{AskAgain, Asked, judged};
use bmo_testbed_deploy::artifact_deploy::checked;
use bmo_testbed_deploy::console::{LayerPin, LayerRelease, PinnedLayer};
use bmo_testbed_deploy::deployment::{
  BuildAsk, BuildFallback, DEPENDENTS_STEP, DeployAsk, DeployPlaces, Gate, GateAsk, GateFault, GateFooting,
  GateOutcome, GateStep, LaidUnits, Machine, PROGRAMS_STEP, Passed, SuitePassed, deploy as deploy_run, iso,
  passed_before,
};
use bmo_testbed_deploy::line::{
  CancelMark, DeployLine, DeployTicket, FirstMark, MarkAsk, RootTurn, cancel_waiting, make_urgent,
  raise_first as raise_first_in_line,
};
use bmo_testbed_deploy::progress::DEPLOY_PROGRESS_VARIABLE;
use bmo_testbed_deploy::release::live_release_real;
use bmo_testbed_deploy::release::primary_checkout;
use bmo_testbed_deploy::removal::{self, RemovalHands};
use bmo_testbed_deploy::restart_turn::RestartTurn;
use bmo_testbed_deploy::run::run_quiet;
use bmo_testbed_deploy::settings::SettingsHand;
use bmo_testbed_deploy::tree::{commit_standing, short, tree_fault};
use bmo_testbed_deploy::unit::{
  DEPLOY_SLICE, DEPLOY_UNIT_PREFIX, DeployUnitStart, deploy_unit_name, deploy_unit_of_process,
  deploy_unit_stamp, hand_off, this_again,
};
use bmo_testbed_deploy::upload::{
  AwsHands, BackupNames, Remote, send_backups, upload_failed_detail, upload_failed_summary,
};
use bmo_testbed_install::run::{INDEX_VARIABLE, SERVICE_VARIABLES};
use bmo_testbed_record::Record;
use bmo_testbed_suite::crates::missing_programs;
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use bmo_testbed_suite::log::{FailedTest, failed_tests_of, failures_of, standing_text, verdict_of};
use bmo_testbed_suite::once_more::run_judged;
use bmo_testbed_suite::quick::shared_versions::find_shared;
use bmo_testbed_suite::run::{SuiteAsk, SuiteWords, ask_of};
use bmo_testbed_suite::static_check::{check_steps, deploying_steps, run_static_check, spawn_step_moving};
use bmo_testbed_suite::toolchain::{toolchain_text, toolchains};

use crate::placement::PlacementSettings;
use crate::placement::runners::RunnerPlacement;
use crate::placement::{
  BenchFor, FarEnd, LastResort, MachinePlacement, Ordered, PLACEMENT_VARIABLE, PlacedMachines, ReadyBench,
};
use crate::recorded::{part_tests, part_times, suite_record};
use crate::settings::release_settings;
use crate::suite::repository;
use crate::words::{BINARY, CancelArgs, DeployFlags, FirstArgs, RemoveArgs, RollbackArgs};

mod runners_gate;

use runners_gate::judged_now;
pub use runners_gate::{RunnersGate, runners_of};

/// The gate a deployment passes: the declared static check over the range from what was live, then the
/// suite over the same range, what failed run once more, unless the deployment left the suite out; nothing
/// where an earlier pass stands on the same footing.
pub struct SuiteGate<'a> {
  pub repo: &'a Repository,
  pub hook: &'a Hook,
  /// Why the gate's turns say they run here, where the placement order leaves this machine out.
  pub stays: Option<StaysKind>,
}

impl Gate for SuiteGate<'_> {
  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    // The gate judges the commit's committed trees, by the commit's own declaration (docs/deploy.md, 「What the
    // deploy run does, in order」).
    let repo = Repository {
      root: ask.tree.to_path_buf(),
      declaration: ask.declaration.clone(),
    };
    let footing = GateFooting {
      heads: ask.heads.to_vec(),
      toolchains: toolchain_text(&toolchains(&repo.root)),
      machine: None,
    };

    if let Some(earlier) = (ask.earlier)(&footing) {
      return passed_before(footing, earlier);
    }

    let missing = missing_programs(&gate_programs(&repo, ask.since));

    if !missing.is_empty() {
      let reason = fill_marks(&DEPLOY.run.gate_unprovided, &[("programs", &missing.join(", "))]);

      eprintln!("{reason}");

      return GateOutcome {
        passed: false,
        reason,
        unprovided: true,
        // The step that keeps the deployment from counting against its commit.
        steps: vec![GateStep {
          name: PROGRAMS_STEP.to_owned(),
          code: i64::from(NOT_RUN_EXIT_CODE),
          waited_seconds: 0.0,
          ran_seconds: 0.0,
        }],
        footing: Some(footing),
        ..GateOutcome::default()
      };
    }

    GateOutcome {
      footing: Some(footing),
      ..self.judged(&repo, ask)
    }
  }

  fn dependents(&self, _: &GateAsk<'_>) -> GateOutcome {
    let started = Instant::now();
    let ended = crate::dependents::ended(self.repo, true);
    let step = GateStep {
      name: DEPENDENTS_STEP.to_owned(),
      code: i64::from(ended.code),
      waited_seconds: 0.0,
      ran_seconds: started.elapsed().as_secs_f64(),
    };

    GateOutcome {
      passed: ended.code == 0,
      reason: ended.line,
      steps: vec![step],
      ..GateOutcome::default()
    }
  }
}

impl SuiteGate<'_> {
  fn race(&self) -> Race {
    self.stays.map_or_else(Race::default, Race::kept)
  }

  // The static check, then the suite where it is asked, in the tree the gate judges.
  fn judged(&self, repo: &Repository, ask: &GateAsk<'_>) -> GateOutcome {
    let mut steps = Vec::new();
    let mut parts = Vec::new();
    let failed = run_static_check(
      &repo.root,
      &deploying_steps(repo, ask.since),
      &mut |text| eprint!("{text}"),
      &|root, step| spawn_step_moving(root, step, &Stop::default(), &self.race()),
      &mut |done| {
        parts.push(PartTime {
          name: done.id.clone(),
          millis: ((done.waited_seconds + done.ran_seconds) * 1000.0).round() as i64,
          long_tests: part_tests(&done.long_tests),
        });
        steps.push(GateStep {
          name: done.id.clone(),
          code: i64::from(done.code),
          waited_seconds: done.waited_seconds,
          ran_seconds: done.ran_seconds,
        })
      },
    );

    if let Some(fell) = failed {
      return GateOutcome {
        passed: false,
        reason: fell.line,
        steps,
        parts,
        ..GateOutcome::default()
      };
    }

    if !ask.suite {
      return GateOutcome {
        passed: true,
        steps,
        parts,
        ..GateOutcome::default()
      };
    }

    let words = SuiteWords {
      since: ask.since.map(str::to_owned),
      ..SuiteWords::default()
    };
    let started = Instant::now();
    let command = [BINARY, "suite", "--again"]
      .into_iter()
      .map(str::to_owned)
      .chain(ask.since.iter().flat_map(|since| ["--since".to_owned(), (*since).to_owned()]))
      .collect::<Vec<_>>()
      .join(" ");
    let judged = SuiteAsk {
      record: Some(suite_record(&data_root(), repo, command)),
      race: self.race(),
      ..ask_of(&words, &repo.declaration.test)
    };
    let (ended, flaky) = run_judged(repo, &judged, &data_root(), self.hook);
    let code = ended.code;

    if ended.waited_seconds > 0.0 {
      parts.push(PartTime {
        name: DEPLOY.run.turn_wait_part.clone(),
        millis: (ended.waited_seconds * 1000.0).round() as i64,
        long_tests: Vec::new(),
      });
    }

    parts.extend(part_times(&ended.parts));
    steps.push(GateStep {
      name: OwnStep::Tests.name().to_owned(),
      code: i64::from(code),
      waited_seconds: 0.0,
      ran_seconds: started.elapsed().as_secs_f64(),
    });

    GateOutcome {
      passed: code == 0,
      reason: suite_reason(i64::from(code), ended.log.as_deref()),
      flaky: flaky.tests.iter().map(|one| (one.test.clone(), one.file.clone())).collect(),
      steps,
      parts,
      ..GateOutcome::default()
    }
  }
}

// The programs the gate's static check and the build steps it leaves to the deployment need, each once: a step
// left out for any other reason runs nothing.
fn gate_programs(repo: &Repository, since: Option<&str>) -> Vec<String> {
  let programs: BTreeSet<String> = check_steps(repo, since)
    .into_iter()
    .filter(|step| step.left_out.is_none())
    .flat_map(|step| step.programs)
    .collect();

  programs.into_iter().collect()
}

// The words of the gate's static check's steps, for the programs they run.
fn gate_commands(repo: &Repository, since: Option<&str>) -> Vec<Vec<String>> {
  check_steps(repo, since)
    .into_iter()
    .filter(|step| step.left_out.is_none())
    .map(|step| step.command)
    .collect()
}

/// One placed machine's part of a deployment's gate (docs/deploy.md, 「Where a deployment runs」): the commit
/// benched there with the checkout's outside trees, in the repository's own deployment bench, the static check
/// and the suite run there as that machine's own verbs, the suite left out where that machine's record holds a
/// passed run of the whole suite on the commit, and the Cargo release build run there and read back.
pub struct PlacedGate {
  pub machine: MachinePlacement,
  /// The deployed repository's name, which its bench there stands under.
  pub repository: String,
  /// Whether the testbed there is brought to the live testbed release before the bench and to a live release
  /// that carries one; not where the caller set the placement empty (docs/boundary.md, 「The environment」).
  pub brings_testbed: bool,
}

/// A deployment's gate and build on the placed machines the settings name, nothing of it run here while one of
/// them does it: from the machine of the line's seat on, a machine that does not answer or whose connection
/// breaks passes the work to the next, which starts it over, as does one whose gate's suite ran nothing; a check,
/// suite or build that fails there is not passed on. A machine lacking a program of the static check is passed
/// over, and where every one is and none broke, the gate comes here. Where every one broke, the work comes here if
/// the placement order names this machine and
/// answers broken otherwise, which the run tries again (docs/deploy.md, 「A connection that breaks under the
/// placed machine」). Under an order leaving this machine out, a gate no machine judged goes to the runners, then
/// by the last resort.
pub struct PlacedGates<'a> {
  pub machines: Vec<PlacedGate>,
  pub here: &'a dyn Gate,
  /// Whether the gate is passed at all; the build goes to the machines either way.
  pub checked: bool,
  /// Whether the placement order names this machine, where broken work then comes.
  pub here_in_order: bool,
  /// Where the order leaves this machine out, what becomes of work no place off it does.
  pub left_out: Option<LastResort>,
  /// The runners the gate is asked of where no machine judged it, with the deployed repository's name and
  /// where the checkouts of this machine are looked up.
  pub runners: Option<(RunnerPlacement, String, Env)>,
  // The machine the work goes to first: the line's seat's, then the one that passed the gate.
  first: Cell<usize>,
}

// The work that no machine did: the machines that broke under it and what the last one that began it left, and
// the last machine that could not run it, with what it answered.
struct Unplaced<T, B> {
  broke: Vec<usize>,
  left: Option<B>,
  unrun: Option<(usize, T)>,
}

impl<'a> PlacedGates<'a> {
  pub fn new(machines: Vec<PlacedGate>, here: &'a dyn Gate, checked: bool, here_in_order: bool) -> Self {
    Self {
      machines,
      here,
      checked,
      here_in_order,
      left_out: None,
      runners: None,
      first: Cell::new(0),
    }
  }

  // The work sent to the machines not `skipped` and lacking none of `programs`, `first` ahead of the others and
  // else from the gate's first one on, until one does it: one that answers what `unrun` reads as not run passes it on as a broken one does. A busy machine,
  // or one short of disk, is put behind the others and then taken as it stands.
  fn walked<T, B>(
    &self,
    skipped: &[String],
    first: Option<&str>,
    work: &str,
    programs: &[String],
    send: impl Fn(&PlacedGate) -> Result<T, B>,
    unrun: impl Fn(&T) -> Option<&str>,
  ) -> Result<(usize, T), Unplaced<T, B>> {
    let count = self.machines.len();
    let mut waiting: VecDeque<usize> = (0..count)
      .map(|step| (self.first.get() + step) % count)
      .filter(|at| !skipped.iter().any(|label| label == self.label(*at)))
      .collect();
    let preferred = first.and_then(|label| waiting.iter().position(|at| self.label(*at) == label));

    if let Some(at) = preferred.and_then(|at| waiting.remove(at)) {
      waiting.push_front(at);
    }

    let mut deferred = VecDeque::new();
    let mut unplaced = Unplaced {
      broke: Vec::new(),
      left: None,
      unrun: None,
    };

    while let Some((at, again)) = waiting
      .pop_front()
      .map(|at| (at, false))
      .or_else(|| deferred.pop_front().map(|at| (at, true)))
    {
      let gate = &self.machines[at];
      let another = !waiting.is_empty() || !deferred.is_empty();

      if !gate.machine.reached() {
        unplaced.broke.push(at);
        continue;
      }

      match gate.machine.lacking(programs) {
        Ok(lacking) if lacking.is_empty() => {}
        Ok(lacking) => {
          gate.machine.say_lacking(&lacking);
          continue;
        }
        Err(_) => {
          unplaced.broke.push(at);
          continue;
        }
      }

      if !again && another && first != Some(self.label(at)) && !gate.machine.takes_run(Lane::Wide, true) {
        deferred.push_back(at);
        continue;
      }

      match send(gate) {
        Ok(done) => {
          let Some(said) = unrun(&done) else { return Ok((at, done)) };

          if another {
            self.say_unrun(&LANES.placed.unrun_moved_on, at, said);
          }

          unplaced.unrun = Some((at, done));
          continue;
        }
        Err(left) => {
          unplaced.broke.push(at);
          unplaced.left = Some(left);
        }
      }

      if another {
        eprintln!(
          "{}",
          fill_marks(
            &LANES.placed.moved_on,
            &[("machine", self.label(at)), ("work", work), ("said", &gate.machine.broke())],
          )
        );
      }
    }

    Err(unplaced)
  }

  fn label(&self, at: usize) -> &str {
    self.machines[at].machine.settings.label()
  }

  // The line saying a machine ran none of the gate's suite, and where it goes.
  fn say_unrun(&self, line: &str, at: usize, said: &str) {
    eprintln!("{}", fill_marks(line, &[("machine", self.label(at)), ("said", said)]));
  }

  // The line saying the connection to the machines that broke did.
  fn broke(&self, broke: &[usize]) -> String {
    fill_marks(&LANES.placed.broke, &[("machine", &self.named(broke))])
  }

  fn named(&self, machines: &[usize]) -> String {
    machines.iter().map(|at| self.label(*at)).collect::<Vec<_>>().join(", ")
  }

  // Whether work no machine did comes here: where the placement order names this machine (docs/deploy.md, 「A
  // connection that breaks under the placed machine」). Said on its line where it does.
  fn comes_here(&self, work: &str, broke: &[usize]) -> bool {
    if self.here_in_order {
      self.say_here_instead(work, broke);
    }

    self.here_in_order
  }

  fn say_here_instead(&self, work: &str, broke: &[usize]) {
    eprintln!(
      "{}",
      fill_marks(
        &LANES.placed.here_instead,
        &[("machine", &self.named(broke)), ("work", work), ("said", &self.broke(broke))],
      )
    );
  }

  // The gate no machine judged, under an order leaving this machine out: the runners are asked first, then the
  // last resort decides. Where it waits, the answer is broken, so the run tries again and ends on its reason.
  fn judged_away(
    &self,
    ask: &GateAsk<'_>,
    programs: &[String],
    unplaced: Unplaced<GateOutcome, Vec<GateStep>>,
  ) -> GateOutcome {
    let runners = self.runners.as_ref();

    if let Some(judged) =
      runners.and_then(|(runners, repository, env)| judged_now(runners, env, repository, ask))
    {
      return judged;
    }

    // A broken connection is one the run tries again; this machine is come to only once the tries are spent.
    if self.left_out != Some(LastResort::Wait) && unplaced.broke.is_empty() {
      if let Some((at, judged)) = &unplaced.unrun {
        self.say_unrun(&LANES.placed.unrun_here, *at, &judged.reason);
      }

      return self.here.pass(ask);
    }

    // What a machine that ran none of the suite answered stands, as one the run tries again.
    if let Some((_, judged)) = unplaced.unrun {
      return GateOutcome {
        passed: false,
        broken: true,
        ..judged
      };
    }

    let reason = if unplaced.broke.is_empty() {
      fill_marks(&DEPLOY.run.gate_unprovided_away, &[("programs", &programs.join(", "))])
    } else {
      self.broke(&unplaced.broke)
    };

    GateOutcome {
      passed: false,
      reason,
      broken: true,
      steps: unplaced.left.unwrap_or_default(),
      ..GateOutcome::default()
    }
  }

  // What `run` answers for every machine, all asked at once, in the settings' order.
  fn each<T: Send>(&self, run: impl Fn(&MachinePlacement, bool) -> T + Sync) -> Vec<(String, T)> {
    std::thread::scope(|scope| {
      let run = &run;
      let asked: Vec<_> = self
        .machines
        .iter()
        .map(|gate| {
          let (machine, brings) = (&gate.machine, gate.brings_testbed);

          (machine.settings.label().to_owned(), scope.spawn(move || run(machine, brings)))
        })
        .collect();

      asked
        .into_iter()
        .map(|(label, ran)| (label, ran.join().unwrap_or_else(|why| std::panic::resume_unwind(why))))
        .collect()
    })
  }
}

// What one step the gate ran there came to: its step as the progress record writes it, whether the connection
// broke under it, the last line its standard output gave, the failing logs it kept there, brought here, and the
// lines naming a slow library.
struct FarStep {
  step: GateStep,
  broken: bool,
  last_line: Option<String>,
  brought: Vec<PathBuf>,
  notices: Vec<String>,
}

// Where a check that ran long is told: the machine's own hook, naming the repository it checked.
fn slow_hook(repo: &Repository, env: &Env) -> Hook {
  Hook {
    repository: Some(repo.name()),
    root: Some(repo.root.clone()),
    ..machine_hook(&data_root(), env)
  }
}

// Where the time of one step there went: the parts its `--json` run named, its suite's wait for that machine's
// turn, and what passed outside that run, which is that machine being set up; the step itself where it ended on
// no command run.
fn far_parts(ran: &FarStep, machine: &str) -> Vec<PartTime> {
  let whole = (ran.step.ran_seconds * 1000.0).round() as i64;
  let part = |name: &str, millis: i64| PartTime {
    name: name.to_owned(),
    millis,
    long_tests: Vec::new(),
  };
  let named = ran.last_line.as_deref().and_then(|line| serde_json::from_str::<CommandRun>(line).ok());
  let Some(run) = named else {
    return vec![part(&ran.step.name, whole)];
  };
  // A suite's wait stands apart from its run; a static check's time holds its steps' waits already.
  let waited = if ran.step.name == OwnStep::Tests.name() { run.waited_ms } else { 0 };
  let outside = whole - run.spent_ms - waited;
  let said = &DEPLOY.run;
  let setup = fill_marks(&said.far_setup_part, &[("machine", machine)]);
  let around = [(&said.turn_wait_part, waited), (&setup, outside)];

  around
    .into_iter()
    .filter(|(_, millis)| *millis > 0)
    .map(|(name, millis)| part(name, millis))
    .chain(run.parts)
    .collect()
}

// The time a machine took to be made ready for the check, under the one part naming its set-up.
fn add_setup(parts: &mut Vec<PartTime>, machine: &str, millis: i64) {
  let name = fill_marks(&DEPLOY.run.far_setup_part, &[("machine", machine)]);

  match parts.iter_mut().find(|part| part.name == name) {
    Some(part) => part.millis += millis,
    None => parts.insert(
      0,
      PartTime {
        name,
        millis,
        long_tests: Vec::new(),
      },
    ),
  }
}

// The reason a gate's suite ended as it did: its exit, and where it failed the tests its log names as failed
// and the log itself, where one stands to be read (docs/deploy.md, 「What the deploy run does, in order」).
fn suite_reason(code: i64, log: Option<&Path>) -> String {
  let said = &DEPLOY.run;
  let reason = fill_marks(&said.gate_suite, &[("code", &code.to_string())]);

  if code == i64::from(NOT_RUN_EXIT_CODE) {
    return unrun_reason(reason, log);
  }

  let Some(log) = log.filter(|_| code != 0) else {
    return reason;
  };
  // Each failing test by its name and its unit, as Cargo's and bun's lines give them; where none stands under a
  // unit, what the sweep names as failed.
  let failed = std::fs::read_to_string(log)
    .map(|text| {
      let placed = failed_tests_of(&text).iter().map(FailedTest::named).collect::<Vec<_>>();

      let tests = if placed.is_empty() { failures_of(&text) } else { placed };
      let mut named = missing_lines(&standing_text(&text));
      let others: Vec<String> = tests.into_iter().filter(|test| !named.contains(test)).collect();

      named.extend(others);
      named
    })
    .unwrap_or_default();
  let shown = DEPLOY.numbers.failed_tests_shown;
  let reason = if failed.is_empty() {
    reason
  } else {
    let named = failed.iter().take(shown).cloned().collect::<Vec<_>>().join(&said.gate_tests_joiner);
    let tests = if failed.len() > shown {
      fill_marks(
        &said.gate_more_tests,
        &[("tests", &named), ("count", &(failed.len() - shown).to_string())],
      )
    } else {
      named
    };

    fill_marks(&said.gate_failed_tests, &[("reason", &reason), ("tests", &tests)])
  };

  logged_reason(reason, Some(log))
}

// The reason of a suite that ran nothing: the verdict its log ends on, which says why, in place of failed tests.
fn unrun_reason(reason: String, log: Option<&Path>) -> String {
  let verdict = log.and_then(|log| std::fs::read_to_string(log).ok()).and_then(|text| verdict_of(&text));
  let reason = match verdict {
    Some(said) => fill_marks(&DEPLOY.run.gate_unrun, &[("reason", &reason), ("said", &said)]),
    None => reason,
  };

  logged_reason(reason, log)
}

// The reason of a machine's gate that ended on a suite which ran nothing there, as where its test server did not
// stand.
fn suite_unrun(judged: &GateOutcome) -> Option<&str> {
  let unrun = !judged.broken
    && judged
      .steps
      .last()
      .is_some_and(|step| step.name == OwnStep::Tests.name() && step.code == i64::from(NOT_RUN_EXIT_CODE));

  unrun.then_some(judged.reason.as_str())
}

// A gate's reason with the log it names, where there is one.
fn logged_reason(reason: String, log: Option<&Path>) -> String {
  match log {
    Some(log) => fill_marks(&DEPLOY.run.gate_log, &[("reason", &reason), ("log", &log.to_string_lossy())]),
    None => reason,
  }
}

impl PlacedGate {
  fn testbed(&self) -> String {
    self.machine.settings.testbed.clone()
  }

  // Work there that failed, as the gate's machine left it: broken where that machine no longer answers, the
  // failure's own otherwise.
  fn failed(&self, why: String) -> GateFault {
    if self.machine.reached() {
      GateFault::Failed {
        code: None,
        said: why,
      }
    } else {
      GateFault::Broken(self.machine.broke())
    }
  }

  // The repository's deployment bench there, made ready at the commit once the testbed there is brought to
  // the live testbed release, unless the caller keeps it as it stands.
  fn bench(&self, root: &Path, commit: &str) -> Result<ReadyBench, GateFault> {
    let made = if self.brings_testbed { self.machine.brought_live() } else { Ok(()) };

    made
      .and_then(|()| self.machine.ready(root, commit, BenchFor::Deployment(&self.repository)))
      .map_err(|why| self.failed(why))
  }

  // One verb of the machine's testbed run in the bench, timed: its step, which a broken connection ends as not
  // run.
  fn step(&self, bench: &ReadyBench, name: &str, words: &[String], setup: bool) -> FarStep {
    let started = Instant::now();
    let ran = self.machine.run_read(bench, words, setup, None, &Arc::default(), &Stop::default());
    let (code, broken) = match ran.end {
      FarEnd::Ended(code) => (i64::from(code), false),
      FarEnd::Broken => (i64::from(NOT_RUN_EXIT_CODE), true),
    };

    FarStep {
      step: GateStep {
        name: name.to_owned(),
        code,
        waited_seconds: 0.0,
        ran_seconds: started.elapsed().as_secs_f64(),
      },
      broken,
      last_line: ran.last_line,
      brought: ran.brought,
      notices: ran.notices,
    }
  }

  // The suite's log a failed run there named on its `--json` line, brought here; none where the line names none
  // or the log could not be brought, which is said.
  fn suite_log(&self, ran: &FarStep) -> Option<PathBuf> {
    let named: CommandRun = serde_json::from_str(ran.last_line.as_deref()?).ok()?;

    (ran.step.code != 0 && !named.log_path.is_empty())
      .then(|| self.machine.bring(&named.log_path))
      .flatten()
  }

  // The gate's answer where the connection to the machine broke under it, with the steps it ran.
  fn broken(&self, steps: Vec<GateStep>) -> GateOutcome {
    GateOutcome {
      passed: false,
      reason: self.machine.broke(),
      broken: true,
      steps,
      ..GateOutcome::default()
    }
  }

  // What the gate stands on there: the heads laid beside the bench and the toolchains that machine's testbed
  // answers in it, with the machine's label; none where the toolchains could not be read.
  fn footing(&self, bench: &ReadyBench) -> Option<GateFooting> {
    let toolchains = self.machine.read(bench, &[self.testbed(), "toolchain".to_owned()])?;

    Some(GateFooting {
      heads: bench.heads.iter().map(|tree| tree.commit.clone()).collect(),
      toolchains,
      machine: Some(self.machine.settings.label().to_owned()),
    })
  }

  // The static check there, then the suite where it is asked and the machine's own record holds no passed run
  // of the whole suite on the commit, each as that machine's own verb in the bench.
  fn judged_there(&self, bench: &ReadyBench, ask: &GateAsk<'_>) -> GateOutcome {
    let since = ask.since.iter().flat_map(|since| ["--since".to_owned(), (*since).to_owned()]);
    let check = ["check", "static", "--deploying", "--json"].into_iter().map(str::to_owned);
    let check = std::iter::once(self.testbed()).chain(check).chain(since.clone()).collect::<Vec<_>>();
    let checked = self.step(bench, "check", &check, true);
    let mut parts = far_parts(&checked, self.machine.settings.label());
    let mut steps = vec![checked.step];

    if checked.broken {
      return GateOutcome {
        parts,
        ..self.broken(steps)
      };
    }

    if steps[0].code != 0 {
      return GateOutcome {
        passed: false,
        reason: logged_reason(
          fill_marks(&DEPLOY.run.gate_check, &[("code", &steps[0].code.to_string())]),
          checked.brought.first().map(PathBuf::as_path),
        ),
        steps,
        parts,
        ..GateOutcome::default()
      };
    }

    // Where the deploying machine's record held no passed run of the whole suite on the commit, the placed
    // machine's own record is asked, since a suite placed there is written there alone.
    let suite_passed = if ask.suite { self.passed_there(bench, ask.commit) } else { None };

    if !ask.suite || suite_passed.is_some() {
      return GateOutcome {
        passed: true,
        steps,
        parts,
        suite_passed,
        ..GateOutcome::default()
      };
    }

    // Asked `--json`, the suite there ends on the line naming its log, which a failure brings here.
    let suite = [self.testbed(), "suite".to_owned(), "--again".to_owned(), "--json".to_owned()]
      .into_iter()
      .chain(since)
      .collect::<Vec<_>>();
    let ran = self.step(bench, OwnStep::Tests.name(), &suite, false);

    if ran.broken {
      parts.extend(far_parts(&ran, self.machine.settings.label()));
      steps.push(ran.step);
      return GateOutcome {
        parts,
        ..self.broken(steps)
      };
    }

    let code = ran.step.code;
    let log = self.suite_log(&ran);

    parts.extend(far_parts(&ran, self.machine.settings.label()));
    steps.push(ran.step);

    GateOutcome {
      passed: code == 0,
      reason: suite_reason(code, log.as_deref()),
      steps,
      parts,
      ..GateOutcome::default()
    }
  }

  // The passed run of the whole suite on the commit that the machine's own record holds, asked of its
  // `passed` verb in the bench; none where it answers none, answers a run that is not one, or does not answer
  // at all.
  fn passed_there(&self, bench: &ReadyBench, commit: &str) -> Option<SuitePassed> {
    let words = [
      self.testbed(),
      "passed".to_owned(),
      "--commit".to_owned(),
      commit.to_owned(),
      "--json".to_owned(),
    ];
    let run: TestRun = serde_json::from_str(self.machine.read(bench, &words)?.trim()).ok()?;
    let taken = run.commit.as_deref() == Some(commit)
      && run.whole == Some(true)
      && run.clean == Some(true)
      && run.state == TestRunState::Passed;

    taken.then(|| SuitePassed {
      run,
      machine: Some(self.machine.settings.label().to_owned()),
    })
  }

  // The gate on this machine's part: its answer, or the steps it ran and what they took where the connection
  // broke under it.
  fn gate(&self, ask: &GateAsk<'_>) -> Result<GateOutcome, (Vec<GateStep>, Vec<PartTime>)> {
    let label = self.machine.settings.label();
    let began = Instant::now();
    let readying = || i64::try_from(began.elapsed().as_millis()).unwrap_or(i64::MAX);
    let bench = match self.bench(ask.root, ask.commit) {
      Ok(bench) => bench,
      Err(GateFault::Broken(_)) => {
        let mut parts = Vec::new();

        add_setup(&mut parts, label, readying());
        return Err((Vec::new(), parts));
      }
      Err(GateFault::Failed { said, .. }) => {
        return Ok(GateOutcome {
          passed: false,
          reason: said,
          ..GateOutcome::default()
        });
      }
    };
    let footing = self.footing(&bench);

    if let Some(footing) = &footing
      && let Some(earlier) = (ask.earlier)(footing)
    {
      return Ok(passed_before(footing.clone(), earlier));
    }

    let readied = readying();
    let mut judged = self.judged_there(&bench, ask);

    add_setup(&mut judged.parts, label, readied);

    if judged.broken {
      return Err((judged.steps, judged.parts));
    }

    Ok(GateOutcome { footing, ..judged })
  }

  // The release build on this machine, its binaries read back.
  fn built(&self, ask: &BuildAsk<'_>) -> Result<Vec<LaidTree>, GateFault> {
    let broke = || GateFault::Broken(self.machine.broke());
    let bench = self.bench(ask.root, ask.commit)?;
    // The deployed version goes with the build to the machine it runs on (docs/deploy.md, 「The deployed version」).
    let version = format!("{}={}", VERSIONS.variable, ask.version);
    let build = ["env".to_owned(), version, self.testbed(), "cargo".to_owned()]
      .into_iter()
      .chain(["build", "--workspace", "--locked", "--profile", ask.profile].map(str::to_owned))
      .collect::<Vec<_>>();
    let built = self.step(&bench, OwnStep::CargoRelease.name(), &build, true);

    if built.broken {
      return Err(broke());
    }

    if built.step.code != 0 {
      let there = fill_marks(
        &LANES.placed.ran_there,
        &[("machine", self.machine.settings.label()), ("bench", &bench.path)],
      );

      return Err(GateFault::Failed {
        code: Some(built.step.code),
        said: there,
      });
    }

    match self.machine.fetch_binaries(&bench, ask.profile, ask.binaries, ask.built, ask.tree) {
      Ok(()) => {
        built.notices.into_iter().for_each(ask.warn);
        Ok(bench.heads)
      }
      // A connection that broke is no failed build, whether or not the machine answers by now.
      Err(unfetched) if unfetched.broken => {
        eprintln!("{}", unfetched.said);
        Err(broke())
      }
      Err(unfetched) => Err(self.failed(unfetched.said)),
    }
  }
}

impl Gate for PlacedGates<'_> {
  fn here(&self) -> Option<&dyn Gate> {
    Some(self.here)
  }

  fn start_at(&self, seat: usize) {
    self.first.set(seat);
  }

  fn machines(&self) -> Vec<String> {
    (0..self.machines.len()).map(|at| self.label(at).to_owned()).collect()
  }

  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    if !self.checked {
      return self.here.pass(ask);
    }

    let judged_tree = Repository {
      root: ask.tree.to_path_buf(),
      declaration: ask.declaration.clone(),
    };
    let programs = gate_programs(&judged_tree, ask.since);

    // What each machine the gate moved on from took, which the check spent all the same.
    let left: RefCell<Vec<PartTime>> = RefCell::default();
    let walked = self.walked(
      &[],
      None,
      "gate",
      &programs,
      |machine| {
        machine
          .gate(ask)
          .map(|mut judged| {
            if suite_unrun(&judged).is_some() {
              left.borrow_mut().append(&mut judged.parts);
            }

            judged
          })
          .map_err(|(steps, parts)| {
            left.borrow_mut().extend(parts);
            steps
          })
      },
      suite_unrun,
    );
    let mut left = left.borrow().clone();
    let outcome = match walked {
      Ok((at, judged)) => {
        if judged.passed {
          self.first.set(at);
        }

        judged
      }
      Err(unplaced) if self.left_out.is_some() => self.judged_away(ask, &programs, unplaced),
      // Trying again would find a machine that could not run it as before, whatever broke beside it: the gate
      // comes here or ends on what that one said.
      Err(Unplaced {
        unrun: Some((at, judged)),
        ..
      }) => {
        if self.here_in_order {
          self.say_unrun(&LANES.placed.unrun_here, at, &judged.reason);
          self.here.pass(ask)
        } else {
          judged
        }
      }
      // None broke, so every machine lacks a program: this one judges, or says what it lacks itself.
      Err(unplaced) if unplaced.broke.is_empty() => self.here.pass(ask),
      Err(unplaced) if self.comes_here("gate", &unplaced.broke) => self.here.pass(ask),
      Err(unplaced) => GateOutcome {
        passed: false,
        reason: self.broke(&unplaced.broke),
        broken: true,
        steps: unplaced.left.unwrap_or_default(),
        ..GateOutcome::default()
      },
    };

    left.extend(outcome.parts.iter().cloned());
    GateOutcome {
      parts: left,
      ..outcome
    }
  }

  fn dependents(&self, ask: &GateAsk<'_>) -> GateOutcome {
    self.here.dependents(ask)
  }

  fn build_fallback(&self) -> BuildFallback {
    match self.left_out {
      Some(LastResort::Wait) => BuildFallback::NextOnly,
      Some(LastResort::Local) => BuildFallback::NextThenHere,
      None => BuildFallback::Here,
    }
  }

  fn build(&self, ask: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    // No machine to ask: only an order whose last resort is this machine names none.
    if self.machines.is_empty() {
      return None;
    }

    let send = |machine: &PlacedGate| match machine.built(ask) {
      Err(GateFault::Broken(_)) => Err(()),
      built => Ok(built),
    };
    let built = self.walked(ask.skipped, ask.first, "build", &[], send, |_| None);

    match built {
      Ok((at, built)) => Some(built.map(|trees| BuiltThere {
        machine: self.label(at).to_owned(),
        trees,
      })),
      Err(unplaced) if self.left_out.is_some() => Some(Err(GateFault::Broken(self.broke(&unplaced.broke)))),
      Err(unplaced) if self.comes_here("build", &unplaced.broke) => None,
      // A machine skipped for its C library has its build here anyway, so the others being away keeps nothing.
      Err(unplaced) if !ask.skipped.is_empty() => {
        let values = [("machine", &*self.named(&unplaced.broke)), ("said", &self.broke(&unplaced.broke))];

        eprintln!("{}", fill_marks(&LANES.placed.skipped_instead, &values));
        None
      }
      Err(unplaced) => Some(Err(GateFault::Broken(self.broke(&unplaced.broke)))),
    }
  }

  fn lay_units(&self, ask: &LaidUnits<'_>) -> Vec<(String, Result<(), String>)> {
    self.each(|machine, _| machine.lay_units(ask.units, ask.timers))
  }

  fn bring_testbed(&self, release: &Path, commit: &str) -> Vec<(String, Result<Vec<String>, String>)> {
    self
      .each(|machine, brings| {
        let binary = machine.testbed_in(release).filter(|_| brings)?;

        Some(machine.bring_testbed(&binary, commit))
      })
      .into_iter()
      .filter_map(|(label, brought)| Some((label, brought?)))
      .collect()
  }
}

/// Whether a deployment brings the placed machine's testbed to its release: not where the caller set the
/// placement empty, which keeps that testbed as it stands.
pub fn brings_testbed(env: &Env) -> bool {
  env.get(PLACEMENT_VARIABLE).is_none_or(|placement| !placement.is_empty())
}

// The variables a unit of the run is handed so it aims at what this caller aimed at: the places resolved,
// and whatever of the testbed's own the caller named.
pub(crate) fn handed(places: &DeployPlaces, env: &Env) -> Vec<(String, String)> {
  let shown = |path: &Path| path.to_string_lossy().into_owned();
  let mut handed = vec![
    (DEPLOY_PROGRESS_VARIABLE.to_owned(), shown(&places.progress)),
    ("BMO_DATA_DIR".to_owned(), shown(&data_root())),
    (FRONT_VARIABLE.to_owned(), "1".to_owned()),
  ];

  if let Some(config) = places.unit_dir.parent().and_then(Path::parent) {
    handed.push(("XDG_CONFIG_HOME".to_owned(), shown(config)));
  }

  if let Some(backups) = &places.backup_dir {
    handed.push(("BMO_BACKUP_DIR".to_owned(), shown(backups)));
  }

  // A placement set empty is handed on as it is, since it keeps the placed machine's testbed as it stands.
  if !brings_testbed(env) {
    handed.push((PLACEMENT_VARIABLE.to_owned(), String::new()));
  }

  // What a settings file's values are read from where no standing file holds them.
  for name in SERVICE_VARIABLES.into_iter().chain([INDEX_VARIABLE]).chain([
    "BMO_UNIT",
    "BMO_TESTBED_EVENT_HOOK",
    "BMO_CARGO_TARGET_DIR",
    "BMO_TESTBED_LOCK",
    "BMO_TESTBED_CHECKOUTS",
  ]) {
    if let Some(value) = env.get(name).filter(|value| !value.is_empty()) {
      handed.push((name.to_owned(), value.clone()));
    }
  }

  handed
}

/// The pauses between the tries of a deployment's work on the placed machine (docs/deploy.md, 「A connection that
/// breaks under the placed machine」): the policy's pause, as many times as the policy's minutes hold it.
pub fn retry_pauses() -> Vec<Duration> {
  let numbers = &DEPLOY.numbers;
  let pause = numbers.retry_pause_seconds.max(1);
  let pauses = usize::try_from(numbers.retry_minutes * 60 / pause).unwrap_or(usize::MAX);

  vec![Duration::from_secs(pause); pauses]
}

fn refused(line: &str) -> u8 {
  eprintln!("{}", fill_marks(&DEPLOY.run.refused, &[("why", line)]));
  REFUSED_EXIT_CODE
}

// The console layer the shared versions of a repository pin, its pinned release and the compatible ones, whose
// vendored release the console probe reads a manifest by and holds its layer to (docs/deploy.md,
// 「The console probe」); the deploy run asks it of the repository the deployed commit's declaration names,
// where that commit brings a console screen.
fn pinned_layer(repository: &str, env: &Env) -> PinnedLayer {
  let layer_release = |version: &str, file: &str, sha256: &str| LayerRelease {
    version: version.to_owned(),
    file: file.to_owned(),
    sha256: sha256.to_owned(),
  };

  match find_shared(repository, env) {
    Ok(found) => match found.packages.get(&DEPLOY.console.layer_package) {
      Some(pin) => PinnedLayer::Pinned(LayerPin {
        pinned: layer_release(&pin.version, &pin.file, &pin.sha256),
        compatible: pin
          .compatible
          .iter()
          .map(|release| layer_release(&release.version, &release.file, &release.sha256))
          .collect(),
      }),
      None => PinnedLayer::Unpinned,
    },
    Err(why) => PinnedLayer::Unread(why),
  }
}

/// `deploy`: outside a deployment's unit it starts one and ends; inside it, the run. A refusal and a dry
/// run stay in the caller's process.
pub fn deploy(args: &DeployFlags) -> u8 {
  let env = process_env();

  if let Some(archive) = &args.artifact {
    if args.verify {
      return verify_artifact(archive, &env);
    }

    return from_artifact(archive, args, &env);
  }

  let repo = match repository() {
    Ok(repo) => repo,
    Err(code) => return code,
  };
  let places = match DeployPlaces::of(&repo, &env) {
    Ok(places) => places,
    Err(why) => return refused(&why),
  };

  if harness_pid(&env).is_some() {
    return refused(&DEPLOY.run.harness);
  }

  let unit = deploy_unit_of_process();

  if unit.is_none() && !args.dry_run {
    if !args.follow
      && let Some(code) = asked_again(args, &repo, &places, &env)
    {
      return code;
    }

    let start = DeployUnitStart {
      unit: deploy_unit_name(bmo_testbed_core::queue::now_ms(), std::process::id()),
      slice: DEPLOY_SLICE.to_owned(),
      cwd: repo.root.clone(),
      command: this_again(),
      env: handed(&places, &env),
    };

    return hand_off(&start, env.get("PATH").map_or("", String::as_str), &|line| println!("{line}"));
  }

  // A scheduled daily follow-up holds one of the daily run's places as long as it lives.
  let _place = if args.daily {
    let Some(place) = daily_place(&data_root()) else {
      let count = DEPLOY.follow.at_once.to_string();

      println!("{}", fill_marks(&DEPLOY.follow.no_slot, &[("count", &count)]));
      return 0;
    };

    Some(place)
  } else {
    None
  };
  let ask = DeployAsk {
    follow: args.follow,
    follow_commit: args.follow.then_some(follow_commit as FollowCommit),
    settings: (!args.no_settings).then_some(release_settings as SettingsHand),
    commit: args.commit.clone(),
    message: args.message.clone(),
    dry_run: args.dry_run,
    no_check: args.no_check,
    before_start: args.before_start.clone(),
    local_commit: args.local_commit,
    unit,
    first: args.first.as_deref().map(|why| FirstMark::now(&who(args.by.as_deref(), &env), why)),
    urgent: args.urgent.as_deref().map(|why| FirstMark::now(&who(args.by.as_deref(), &env), why)),
    ..DeployAsk::default()
  };

  run_here(&repo, &places, ask, &env)
}

/// `deploy rollback`: outside a deployment's unit it judges its refusals in the caller's own process, then starts
/// one and ends; inside it, the run, on the deployment's own road with no gate (docs/deploy.md, 「Going back:
/// `deploy rollback`」).
pub fn rollback(args: &RollbackArgs) -> u8 {
  let env = process_env();
  let repo = match repository() {
    Ok(repo) => repo,
    Err(code) => return code,
  };
  let places = match DeployPlaces::of(&repo, &env) {
    Ok(places) => places,
    Err(why) => return refused(&why),
  };

  if harness_pid(&env).is_some() {
    return refused(&DEPLOY.run.harness);
  }

  let unit = deploy_unit_of_process();
  let ask = DeployAsk {
    commit: Some(args.commit.clone()),
    message: Some(args.why.clone()),
    no_check: true,
    unit: unit.clone(),
    rollback: Some(DeploymentRollback {
      by: who(args.by.as_deref(), &env),
      why: args.why.clone(),
    }),
    urgent: args.urgent.as_deref().map(|why| FirstMark::now(&who(args.by.as_deref(), &env), why)),
    ..DeployAsk::default()
  };

  if unit.is_none() {
    let judged = run_here(
      &repo,
      &places,
      DeployAsk {
        dry_run: true,
        ..ask
      },
      &env,
    );

    if judged != 0 {
      return judged;
    }

    let start = DeployUnitStart {
      unit: deploy_unit_name(bmo_testbed_core::queue::now_ms(), std::process::id()),
      slice: DEPLOY_SLICE.to_owned(),
      cwd: repo.root.clone(),
      command: this_again(),
      env: handed(&places, &env),
    };

    return hand_off(&start, env.get("PATH").map_or("", String::as_str), &|line| println!("{line}"));
  }

  run_here(&repo, &places, ask, &env)
}

// The deploy run in this process, the ask filled with what every run of the machine's binary is handed: the
// backup upload, the record, the console layer's pin, the deployment line and the pauses between tries; the gate
// the suite's where the run checks, wrapped in the placed machine's where one is named.
fn run_here(repo: &Repository, places: &DeployPlaces, ask: DeployAsk, env: &Env) -> u8 {
  // Inside its unit the run's own process stands in the repository's primary checkout, so nothing it starts
  // without a directory of its own inherits a checkout that may go while it runs (docs/deploy.md, 「The
  // releases」); every path the run names is absolute.
  if ask.unit.is_some() {
    let git = |args: &[&str], cwd: &Path| {
      let line: Vec<String> =
        std::iter::once("git").chain(args.iter().copied()).map(str::to_owned).collect();

      run_quiet(&line, Some(cwd))
    };
    let _ = std::env::set_current_dir(primary_checkout(&repo.root, &git));
  }

  let hook = Hook::of(Some(repo), env);
  let placed = match PlacedMachines::named(&data_root(), env).transpose() {
    Ok(placed) => placed,
    Err(why) => return refused(&why),
  };
  // The upload runs in a unit of its own, in the repository's primary checkout the run names, aiming at the
  // backups this run took.
  let upload: Vec<String> = handed(places, env)
    .into_iter()
    .map(|(name, value)| format!("--setenv={name}={value}"))
    .chain([this_again()[0].clone(), "backups".to_owned()])
    .collect();
  // An order leaving this machine out leaves it no seat of the line.
  let kept_out = placed.as_ref().is_some_and(PlacedMachines::leaves_here_out);
  let seats = placed.as_ref().map_or(1, |placed| {
    if kept_out { placed.machines.len().max(1) } else { placed.machines.len() + 1 }
  });
  let ask = DeployAsk {
    upload: Some(upload),
    record: Some(data_root()),
    layer_pin: Some(pinned_layer),
    line: Some(DeployLine {
      seats,
      own_seat: !kept_out,
      ..DeployLine::under(&data_root())
    }),
    restart: Some(RestartTurn::under(&data_root())),
    root_poll: None,
    retry: retry_pauses(),
    checkouts: registered(env),
    slow_hook: Some(slow_hook(repo, env)),
    ..ask
  };
  let no_check = ask.no_check;
  let suite = SuiteGate {
    repo,
    hook: &hook,
    stays: kept_out.then_some(StaysKind::NoPlace),
  };
  let here: &dyn Gate = if no_check { &Passed } else { &suite };
  let runners = runners_of(placed.as_ref(), repo, env);
  let first = placed
    .as_ref()
    .is_some_and(|placed| PlacementSettings::around_runners(&placed.order).is_some());
  // With no machine named, the gate is this machine's own, unless the order leaves it out.
  let placed = placed.filter(|placed| kept_out || !placed.machines.is_empty()).map(|placed| {
    let here_in_order = placed.order.contains(&Ordered::Here);
    let left_out = kept_out.then_some(placed.last_resort);
    let away = runners.clone().map(|runners| (runners, repo.name(), env.clone()));
    let machines = placed
      .machines
      .into_iter()
      .map(|machine| PlacedGate {
        machine,
        repository: repo.name(),
        brings_testbed: brings_testbed(env),
      })
      .collect();

    let mut gates = PlacedGates::new(machines, here, !no_check, here_in_order);

    gates.left_out = left_out;
    gates.runners = away;
    gates
  });
  let gate: &dyn Gate = placed.as_ref().map_or(here, |placed| placed);
  let ahead = runners.map(|runners| {
    let live = live_release_real(&places.deploy_dir);
    let deploys_runners =
      live.is_some() && runners.deploy_tree.as_deref().and_then(live_release_real) == live;

    RunnersGate {
      inner: gate,
      runners,
      env: env.clone(),
      repository: repo.name(),
      deploys_runners,
      first,
    }
  });
  let gate: &dyn Gate = ahead.as_ref().map_or(gate, |ahead| ahead);
  let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
    Ok(runtime) => runtime,
    Err(why) => return refused(&why.to_string()),
  };

  if ask.follow {
    runtime.block_on(follow(repo, places, &ask, env, gate, &Machine, &hook))
  } else {
    runtime.block_on(deploy_run(repo, places, &ask, env, gate, &Machine, &hook))
  }
}

// The checkouts of the machine's registry, whose live releases declare the holds; a registry that does not read
// is said, and no hold is asked.
fn registered(env: &Env) -> Vec<PathBuf> {
  let read = registry_path(&data_root(), env).and_then(|path| {
    read_registry(&path, env).map_err(|fault| {
      fill_marks(&DEPLOY.hold.unregistered, &[("file", &path.to_string_lossy()), ("why", &fault.why)])
    })
  });

  read.unwrap_or_else(|why| {
    println!("{}", fill_marks(&DEPLOY.run.warning, &[("warning", &why)]));
    Vec::new()
  })
}

// What a call that would start a deployment finds already standing for its commit (docs/deploy.md, 「The
// deployment line」), judged in the caller's own process before any unit starts: a deployment of the same
// commit, read as a commit, standing for the deploy root, which the call attaches to, raising it first where
// asked; or a commit that is not deployable as asked, or one whose newest ended deployment failed in its gate
// while main still stands on it, refused.
// None where the call starts its own, among them every call whose commit or remote cannot be read here.
fn asked_again(args: &DeployFlags, repo: &Repository, places: &DeployPlaces, env: &Env) -> Option<u8> {
  let said = &DEPLOY.run;
  let git = |words: &[&str]| {
    let line: Vec<String> =
      std::iter::once("git").chain(words.iter().copied()).map(str::to_owned).collect();

    run_quiet(&line, Some(&repo.root))
  };
  let resolve = |named: &str| {
    let resolved = git(&["rev-parse", "--verify", "--quiet", &format!("{named}^{{commit}}")]);

    resolved.ok.then(|| resolved.out.trim().to_owned())
  };

  if !git(&["fetch", "--quiet", "origin"]).ok {
    return None;
  }

  let commit = resolve(args.commit.as_deref().unwrap_or("HEAD"))?;
  let main = &repo.declaration.check.main;
  let standing = commit_standing(&git, main, &commit);

  if let Some(fault) = tree_fault(&[], &commit, &standing, args.local_commit, &format!("origin/{main}")) {
    return Some(refused(&fault));
  }

  let main_head = || MainBranch::new(&repo.root, &repo.declaration.check.main).head().ok();
  let judged = judged(&AskAgain {
    repository: &repo.name(),
    commit: &commit,
    turn: &RootTurn::under(&places.deploy_root).lock,
    data_root: &data_root(),
    own_run: args.before_start.is_some() || args.no_check,
    no_check: args.no_check,
    first: args.first.is_some(),
    resolve: &resolve,
    main_head: &main_head,
  });

  // A deployment of the repository still waiting takes this later commit in place of its own, so the line keeps one
  // deployment of the repository rather than one more (docs/deploy.md, 「The deployment line」).
  if matches!(judged, Asked::Start)
    && args.before_start.is_none()
    && !args.no_check
    && args.first.is_none()
    && args.urgent.is_none()
    && !args.local_commit
  {
    let turn = RootTurn::under(&places.deploy_root).lock;
    let line = bmo_testbed_deploy::line::DeployLine::under(&data_root()).lock;
    let carries = |later: &str, earlier: &str| git(&["merge-base", "--is-ancestor", earlier, later]).ok;

    if let Some(waiting) =
      bmo_testbed_deploy::again::waiting_behind(&turn, &line, &repo.name(), &commit, &carries)
      && let Some(unit) = waiting.unit.as_deref()
      && bmo_testbed_deploy::line::leave_later(&turn, unit, &commit)
    {
      println!(
        "{}",
        fill_marks(
          &said.joined_waiting,
          &[("unit", unit), ("words", &waiting.words), ("commit", &short(&commit))]
        )
      );
      return Some(0);
    }
  }

  match judged {
    Asked::Standing(standing) => Some(attach(args, &standing, env)),
    Asked::FailedUnmoved(failed) => Some(refused(&fill_marks(
      &said.failed_unmoved,
      &[
        ("commit", &short(&commit)),
        ("unit", failed.unit_name.as_deref().unwrap_or_default()),
        ("when", &iso(failed.ended_at.unwrap_or(failed.started_at))),
        ("reason", failed.reason.as_deref().unwrap_or_default()),
      ],
    ))),
    Asked::Start => None,
  }
}

// The call attached to the deployment standing for its commit: raised to first where it asks so, the raise's
// own line said whether it took or not, since one holding the line or marked first already is followed as it
// stands; made urgent where it asks so, that line said too; then the line naming the unit it follows. Exits 0.
fn attach(args: &DeployFlags, standing: &DeployTicket, env: &Env) -> u8 {
  let unit = standing.unit.as_deref().unwrap_or_default();

  if let Some(why) = &args.first {
    let mark = FirstMark::now(&who(args.by.as_deref(), env), why);

    match mark_unit(unit, mark, raise_first_in_line) {
      Ok(line) | Err(line) => println!("{line}"),
    }
  }

  if let Some(why) = &args.urgent {
    let mark = FirstMark::now(&who(args.by.as_deref(), env), why);

    match mark_unit(unit, mark, make_urgent) {
      Ok(line) | Err(line) => println!("{line}"),
    }
  }

  let seconds = standing.asked_at.map_or(0, |at| (now_ms() - at).max(0) / 1000);

  println!(
    "{}",
    fill_marks(
      &DEPLOY.run.attached,
      &[("unit", unit), ("words", &standing.words), ("seconds", &seconds.to_string())]
    )
  );
  0
}

// Who marks a deployment first: the one named, else the account the verb runs as.
fn who(named: Option<&str>, env: &Env) -> String {
  named
    .map(str::to_owned)
    .or_else(|| env.get("USER").filter(|user| !user.is_empty()).cloned())
    .unwrap_or_else(|| DEPLOY.run.raise_who.clone())
}

// Whether the testbed's record holds a deployment run in the unit, read newest first and no further back than
// the moment the unit's name carries, since its deployment begins its record after it.
fn recorded_in(record: &Record, unit: &str) -> Result<bool, String> {
  let since = deploy_unit_stamp(unit).unwrap_or(0);
  let mut query = PageQuery::default();

  loop {
    let page = record.deployments(&query)?;

    if page.items.iter().any(|deployment| deployment.unit_name.as_deref() == Some(unit)) {
      return Ok(true);
    }

    match page.items.last() {
      Some(last) if page.more && last.started_at >= since => query.after = Some(last.id),
      _ => return Ok(false),
    }
  }
}

// A mark left for a waiting deployment in the machine's line by its unit, a raise or a cancel as `leave` makes it:
// the line saying so, or the refusal.
fn mark_unit(
  unit: &str,
  mark: FirstMark,
  leave: fn(&MarkAsk<'_>) -> Result<String, String>,
) -> Result<String, String> {
  let line = DeployLine::under(&data_root());
  let running = |unit: &str| {
    unit.starts_with(DEPLOY_UNIT_PREFIX)
      && run_quiet(&["systemctl", "--user", "is-active", "--quiet", unit].map(str::to_owned), None).ok
  };
  let recorded = |unit: &str| Record::open(&data_root()).and_then(|record| recorded_in(&record, unit));

  leave(&MarkAsk {
    line: &line.lock,
    unit,
    mark,
    running: &running,
    recorded: &recorded,
  })
}

/// `deploy first`: a waiting deployment raised to first in the deployment line by its unit (docs/deploy.md,
/// 「The deployment line」); a refusal exits 2.
pub fn raise_first(args: &FirstArgs) -> u8 {
  let env = process_env();

  match mark_unit(
    &args.unit,
    FirstMark::now(&who(args.by.as_deref(), &env), &args.why),
    raise_first_in_line,
  ) {
    Ok(line) => {
      println!("{line}");
      0
    }
    Err(why) => refused(&why),
  }
}

/// `deploy urgent`: a deployment made to wait on no hold by its unit (docs/deploy.md, 「A deployment that waits on
/// a hold」); refused from a harness's shell, and a refusal exits 2.
pub fn urgent(args: &FirstArgs) -> u8 {
  let env = process_env();

  if harness_pid(&env).is_some() {
    return refused(&DEPLOY.hold.urgent_harness);
  }

  match mark_unit(&args.unit, FirstMark::now(&who(args.by.as_deref(), &env), &args.why), make_urgent) {
    Ok(line) => {
      println!("{line}");
      0
    }
    Err(why) => refused(&why),
  }
}

/// `deploy cancel`: a waiting deployment cancelled before its gate by its unit (docs/deploy.md, 「The deployment
/// line」); refused from a harness's shell, and a refusal exits 2.
pub fn cancel(args: &CancelArgs) -> u8 {
  let env = process_env();

  if harness_pid(&env).is_some() {
    return refused(&DEPLOY.run.cancel_harness);
  }

  match mark_unit(&args.unit, CancelMark::now(&who(args.by.as_deref(), &env), &args.why), cancel_waiting) {
    Ok(line) => {
      println!("{line}");
      0
    }
    Err(why) => refused(&why),
  }
}

/// `backups`: every backup not yet confirmed sent and read back, the rotation after it, one run at a time;
/// 1 where any failed to send, the rest sent all the same.
pub fn backups() -> u8 {
  let said = &VERBS.backups;
  let env = process_env();
  let repo = match repository() {
    Ok(repo) => repo,
    Err(code) => return code,
  };
  let places = match DeployPlaces::of(&repo, &env) {
    Ok(places) => places,
    Err(why) => return refused(&why),
  };
  let (Some(declared), Some(dir)) = (&repo.declaration.deploy.backup, &places.backup_dir) else {
    return refused(&said.none_declared);
  };
  let Some(address) = &declared.remote else {
    println!("{}", fill_marks(&said.local_only, &[("dir", &dir.to_string_lossy())]));
    return 0;
  };
  let remote = match Remote::parse(address) {
    Ok(remote) => remote,
    Err(why) => return refused(&why),
  };
  let lock = data_root().join("locks").join(format!("backups-{}.lock", repo.name()));
  // Another run's upload is waited out, however long it takes.
  let notice = LANES.numbers.notice_seconds;
  let mut wait_on = |_: Option<&str>| -> Option<i64> {
    eprintln!("{}", said.locked);

    Some(now_ms() + i64::try_from(notice * 1000).unwrap_or(i64::MAX))
  };
  let wait = LockWait {
    holder: said.holder.clone(),
    wait_on: Some(&mut wait_on),
    ..LockWait::default()
  };
  let Some(_held) = take_lock(&lock, notice as f64, wait) else {
    return NOT_RUN_EXIT_CODE;
  };
  let mut hands = AwsHands {
    dir: dir.clone(),
    remote,
    profile: declared.profile.clone(),
    say: Box::new(|line| println!("{line}")),
  };
  let names = BackupNames::new(declared.name.as_deref().unwrap_or(&repo.name()));
  let outcome = send_backups(&mut hands, &names, usize::try_from(declared.keep).unwrap_or(usize::MAX));

  if outcome.failed.is_empty() {
    return 0;
  }

  Hook::of(Some(&repo), &env).send(&Event {
    name: "backup-upload-failed",
    commit: None,
    summary: upload_failed_summary(&outcome),
    detail: upload_failed_detail(&outcome),
  });

  1
}

// `deploy --artifact --verify`: the deployment's own check of the artifact and nothing after it.
fn verify_artifact(archive: &Path, env: &Env) -> u8 {
  match checked(archive, &ARTIFACTS.signing, env) {
    Ok(_) => {
      println!("{}", fill_marks(&ARTIFACTS.said.verified, &[("file", &archive.display().to_string())]));
      0
    }
    Err(why) => refused(&why),
  }
}

// A deployment from an artifact (docs/artifacts.md, 「A deployment from an artifact」): no checkout is read, and the
// run says each line as it comes and the last one on its own line.
fn from_artifact(archive: &std::path::Path, args: &DeployFlags, env: &bmo_testbed_core::turn::Env) -> u8 {
  let ask = bmo_testbed_deploy::artifact_deploy::ArtifactAsk {
    archive: archive.to_path_buf(),
    message: args.message.clone(),
    dry_run: args.dry_run,
    urgent: args.urgent.as_deref().map(|why| FirstMark::now(&who(args.by.as_deref(), env), why)),
    checkouts: registered(env),
    hold_pace: None,
    root_poll: None,
    line: DeployLine::under(&data_root()).lock,
    restart: Some(RestartTurn::under(&data_root())),
    settings: (!args.no_settings).then_some(release_settings as SettingsHand),
  };
  let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
    Ok(runtime) => runtime,
    Err(why) => return refused(&why.to_string()),
  };

  let say = |line: &str| println!("{line}");
  let done = runtime.block_on(async {
    use bmo_testbed_deploy::artifact_deploy::{deploy_artifact, deploy_owed};

    if args.owed {
      deploy_owed(&ask, env, &say).await
    } else {
      deploy_artifact(&ask, env, &say).await
    }
  });

  match done {
    Ok(line) => {
      println!("{line}");
      0
    }
    Err(why) => {
      eprintln!("{why}");
      1
    }
  }
}

// The machine's own hands for a removal: a command run to its end, a line printed.
struct MachineRemoval;

impl RemovalHands for MachineRemoval {
  fn run(&self, words: &[String], cwd: &Path) -> bmo_testbed_deploy::run::Ran {
    run_quiet(words, Some(cwd))
  }

  fn say(&self, line: &str) {
    println!("{line}");
  }
}

/// `deploy remove`: the repository's deployment taken off this machine (docs/deploy.md, 「Taking a repository
/// off: `deploy remove`」), planned unless `--yes` is said.
pub fn remove(args: &RemoveArgs) -> u8 {
  let env = process_env();

  if harness_pid(&env).is_some() {
    return refused(&DEPLOY.run.harness);
  }

  let repo = match repository() {
    Ok(repo) => repo,
    Err(code) => return code,
  };
  let places = match DeployPlaces::of(&repo, &env) {
    Ok(places) => places,
    Err(why) => return refused(&why),
  };
  let hands = MachineRemoval;
  let live = removal::live_declaration(&places, &hands);

  removal::remove(&removal::acts(&places, live.as_ref()), args.yes, &places, &hands)
}
