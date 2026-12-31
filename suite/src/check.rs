//! The change check, in one call (docs/checks.md, 「The change check」): the static check's own steps for the
//! change, the Cargo workspace's formatting and lints among them where it marks a crate, then the tests it
//! touches and the check of each project, tool and package it reaches, the steps that read the tree alone
//! first and no other once one of those fails, every step written to one log, and what the tests came to
//! read back by the `log` verb. What the change touches is `touched`'s answer alone.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use bmo_testbed_core::ahead::AHEAD_VARIABLE;
use bmo_testbed_core::declaration::{QuickCheck, Repository, Test, glob_matches};
use bmo_testbed_core::file_runs::TimeReport;
use bmo_testbed_core::languages::{LANGUAGES, TestProgress, failures_of_log, tally_of_log};
use bmo_testbed_core::logs::{logs_dir, run_stamp};
use bmo_testbed_core::placement::{PLACED_HERE, PLACED_VARIABLE};
use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::policy::deploy_steps::DeployStep;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::measures::MEASURES;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::scratch;
use bmo_testbed_core::short_run::Invocation;
use bmo_testbed_core::silence::Silence;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  BACK_ON_VARIABLE, Env, Lane, NEXT_VARIABLE, NOT_RUN_EXIT_CODE, Race, StaysKind, TurnAsk, process_env,
  take_turn_moving,
};
use bmo_testbed_core::verb::local_path;
use bmo_testbed_core::witness::{Progress, RunBegun, RunEnded, RunVerdict, RunWitness, TELL_VARIABLE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cargo::cargo_verb_line;
use crate::check_again::{Again, Change, SecondRun, ran_them, second_run};
use crate::crates::{is_cargo_path, missing_programs};
use crate::log::{FailedTest, standing_text};
use crate::measures::{GrownFile, grown_files};
use crate::once_more::{Flaky, FlakySeen, write_flaky};
use crate::outside_change::Moved;
use crate::own_binary::testbed_line;
use crate::project_build::step_environment;
use crate::run::{browser_file, file_groups, limit_words, script_runner};
use crate::selection::{ChangedPaths, Layout, changed_paths, tracked_paths};
use crate::static_check::{
  CheckStep, LeftOut, TimedRun, quick_check, quick_check_with_language, run_fenced, spawn_step,
  spawn_step_apart, spawn_step_moving, static_steps_within, unread_declaration,
};
use crate::test_server::test_postgres;
use crate::test_targets::TargetTests;
use crate::tool_checks::CheckedTool;
use crate::touched::{Touched, narrowed, touched};
use crate::workspace::{OwnProject, git_lines, own_project_of};

/// What one call is asked for: a change named by its files, or read from a commit to the working tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckAsk {
  pub since: Option<String>,
  pub files: Vec<String>,
}

/// What a checkout's last pass leaves for a check of it to owe.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassedGround {
  /// The commit that passed.
  pub commit: String,
  /// The paths whose content differs from that commit's, and those of the change its check did not cover.
  pub paths: Vec<String>,
  /// The browser test files that pass left out, which this check owes whatever changed.
  pub left: Vec<String>,
  /// What moved outside those paths, which owes the change's Cargo lints and declared steps whole, and the
  /// tests of the crates it reaches. A ground handed on without it does not read, and narrows nothing.
  pub moved: Moved,
  /// Whether nothing in `paths` is a path of the change: what differs since the pass came from the commits the
  /// change now stands on alone.
  pub rebased: bool,
}

/// What a later check read outside the paths of the checkout since its pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outside {
  pub moved: Moved,
  /// Whether `moved` answers for the root lock, whose path then says nothing more.
  pub lock_answered: bool,
}

/// The ground a pass of `commit`, read since `pass_since`, gives a check of the change since `since`; none where
/// the history cannot tell what changed, and the change is then checked whole.
pub fn passed_ground(
  root: &Path,
  since: &str,
  commit: &str,
  pass_since: &str,
  left: Vec<String>,
  outside: Outside,
) -> Option<PassedGround> {
  let read = |from: &str| match changed_paths(root, from) {
    Ok(ChangedPaths::Paths(paths)) => Some(paths),
    _ => None,
  };
  let covered = git_lines(root, &["diff", "--name-only", "--no-renames", pass_since, commit]).ok()?;
  let mut paths = read(commit)?;
  let changed = read(since)?;
  let uncovered: Vec<String> = changed.iter().filter(|path| !covered.contains(path)).cloned().collect();

  // A lock that could not be judged, or one the pass's change never covered, is not answered by comparing it
  // with the passed commit's.
  if outside.lock_answered && outside.moved != Moved::All && !uncovered.iter().any(|path| path == ROOT_LOCK)
  {
    paths.retain(|path| path != ROOT_LOCK);
  }

  for path in uncovered {
    if !paths.contains(&path) {
      paths.push(path);
    }
  }

  paths.sort();
  let rebased = !paths.iter().any(|path| changed.contains(path) || covered.contains(path));

  Some(PassedGround {
    commit: commit.to_owned(),
    paths,
    left,
    moved: outside.moved,
    rebased,
  })
}

// Whether the paths hold what every step is chosen or run by, which leaves nothing of an earlier pass to stand on.
fn moves_the_ground(repo: &Repository, paths: &[String]) -> bool {
  let configuration: Vec<&str> = repo
    .declaration
    .test
    .languages()
    .into_iter()
    .flat_map(|language| language.root_configuration().iter().copied())
    .collect();

  paths
    .iter()
    .any(|path| path == &DECLARATION.file || is_cargo_path(path) || configuration.contains(&path.as_str()))
}

// The browser files a pass left out, added to what is owed where they still stand.
fn owe_left(repo: &Repository, owed: &mut Touched, left: &[String]) {
  let projects = Layout::of_parts(repo, Vec::new()).projects;

  for file in left.iter().filter(|file| repo.root.join(file).is_file()) {
    let Some(project) = own_project_of(&projects, file) else {
      if !owed.tests.contains(file) {
        owed.tests.push(file.clone());
      }

      continue;
    };
    let files = owed.project_tests.entry(project.dir.clone()).or_default();

    if !files.contains(file) {
      files.push(file.clone());
    }

    if !owed.projects.iter().any(|one| one.dir == project.dir) {
      owed.projects.push(project.clone());
    }
  }
}

/// One step of the check: what it runs and where, as a person reads it by `name`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
  pub name: String,
  pub step: CheckStep,
  /// Whether it runs the test files, which wait for the machine's turn as any test run does and whose log
  /// the `log` verb reads back.
  pub tests: bool,
  pub again: Again,
  /// Whether this is the second run of a step that failed.
  pub once_more: bool,
}

impl Step {
  // Whether it is the workspace's lints or a crate's tests, which a checkout of a set runs beside its other steps.
  fn builds_the_workspace(&self) -> bool {
    self.again == Again::Cargo || self.step.id == DeployStep::CargoLint.name()
  }
}

/// What a call will run, and the change it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckPlan {
  /// Where the change was read from: the files given, or the commit it was read since.
  pub from: String,
  pub changed: Vec<String>,
  pub touched: Touched,
  pub steps: Vec<Step>,
  /// The files the change took or grew past the measure of a file's length.
  pub grown: Vec<GrownFile>,
  /// The commit the change is read since.
  pub since: String,
  /// The longest each test step took on a commit that one holds, by the step; empty until whoever runs the
  /// check reads them.
  pub earlier: BTreeMap<String, Duration>,
  /// The browser test files owed and left out of the steps, each a path from the root.
  pub left: Vec<String>,
  /// The data root whose record keeps what passed only when run once more.
  pub flaky_record: Option<PathBuf>,
  /// Whether the plan runs less than a whole check of the change, narrowed by a pass, leaving browser files out
  /// or running nothing, so its test times are neither kept as the repository's nor held to a whole run's.
  pub partial: bool,
  /// What the quick checks said in refusing the change before anything else of its check: the plan's one step
  /// fails with it unrun, and the checkout is made ready for nothing.
  pub refused: Option<String>,
}

impl CheckPlan {
  /// The plan cut to the quick checks alone, for a change they refused saying `said`; `set` where the checkout
  /// is one of several, whose quick checks take the language check in, declared or not.
  pub fn refuse(&mut self, repo: &Repository, set: bool, said: String) {
    let language = set && !repo.declaration.check.quick.contains(&QuickCheck::Language);

    self.steps = vec![of(if language { quick_check_with_language() } else { quick_check() })];
    self.partial = true;
    self.refused = Some(said);
  }
}

/// What one passed test step took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepTime {
  pub step: String,
  pub took: Duration,
}

// The lock of the checkout's own workspace, by its path from the root.
const ROOT_LOCK: &str = "Cargo.lock";

// The name the Cargo test steps are timed under, however the change narrowed them.
const CARGO_TESTS: &str = "cargo test";

fn git(root: &Path, args: &[&str]) -> Option<String> {
  let done = Command::new("git").args(args).current_dir(root).stdin(Stdio::null()).output().ok()?;

  done.status.success().then(|| String::from_utf8_lossy(&done.stdout).trim().to_owned())
}

/// The commit a change is read since where none is named: the one the branch was made from, its merge base
/// with the declared main branch, or HEAD itself where it stands on main or has none, so only what is not
/// committed is read.
pub fn default_since(repo: &Repository) -> String {
  git(&repo.root, &["merge-base", "HEAD", &repo.declaration.check.main])
    .filter(|base| !base.is_empty())
    .unwrap_or_else(|| "HEAD".to_owned())
}

// A step of the change's own, run where it stands at the root or in `dir`: a test file, a crate's tests, a
// project's or a tool's check. Every one of them runs part of the tree.
fn plain(dir: &str, command: Vec<String>, env: Vec<(String, String)>) -> CheckStep {
  CheckStep {
    id: String::new(),
    dir: PathBuf::from(dir),
    command,
    env,
    lane: None,
    heavy: true,
    retry_out_of_memory: false,
    watched: false,
    left_out: None,
    programs: Vec::new(),
    heard: None,
  }
}

// Where a step runs, as its name says it: nothing at the root.
fn where_it_runs(dir: &Path) -> String {
  if dir == Path::new(".") {
    String::new()
  } else {
    fill_shown(&SUITE.check.where_it_runs, &[("dir", &dir.display())])
  }
}

// A static step, named by its id and where it runs, which is how a person reads it.
fn of(step: CheckStep) -> Step {
  Step {
    name: format!("{}{}", step.id, where_it_runs(&step.dir)),
    step,
    tests: false,
    again: Again::Never,
    once_more: false,
  }
}

// The crates owing their tests whole, in one step.
fn whole_tests(crates: &[String], env: Vec<(String, String)>) -> Step {
  let mut command = cargo_verb_line(&["test", "--locked", "--no-fail-fast"]);

  for one in crates {
    command.extend(["-p".to_owned(), one.clone()]);
  }

  Step {
    name: CARGO_TESTS.to_owned(),
    step: plain(".", command, env),
    tests: false,
    again: Again::Cargo,
    once_more: false,
  }
}

// One target's tests of one crate, whole or by its modules' filters.
fn target_step(one: &TargetTests, env: Vec<(String, String)>) -> Step {
  let mut command = cargo_verb_line(&["test", "--locked", "--no-fail-fast"]);

  command.extend(["-p".to_owned(), one.krate.clone(), "--test".to_owned(), one.target.clone()]);

  if !one.filters.is_empty() {
    command.push("--".to_owned());
    command.extend(one.filters.iter().cloned());
  }

  Step {
    name: format!("cargo test -p {} --test {}", one.krate, one.target),
    step: plain(".", command, env),
    tests: false,
    again: Again::Cargo,
    once_more: false,
  }
}

// A command that fails with the reason it could not run, as the suite's unit for it fails.
fn refusal(why: String) -> Vec<String> {
  ["sh", "-c", "printf '%s\\n' \"$1\" >&2; exit 1", "sh"]
    .map(str::to_owned)
    .into_iter()
    .chain([why])
    .collect()
}

// A tool's own check in its folder; where its manifest gives it none to run, a step failing with the reason.
fn tool_step(root: &Path, tool: &CheckedTool) -> Step {
  let (command, env) = tool.command(root).unwrap_or_else(|why| (refusal(why), vec![]));

  Step {
    name: format!("{}/ check", tool.dir),
    step: plain(&tool.dir, command, env),
    tests: false,
    again: Again::Never,
    once_more: false,
  }
}

// A script of a project's manifest run in its folder by the declared language that runs scripts, in the
// narrow lane, or the reason it cannot be, as a step named by the script.
fn script_step(project: &OwnProject, script: &str, named: bool, test: &Test) -> Step {
  let name = format!("{}/ {script}", project.dir);
  let refused = |why: &str| plain(&project.dir, refusal(fill_marks(why, &[("script", script)])), vec![]);
  let step = match script_runner(test).and_then(|runner| runner.script_command(script)) {
    _ if !named => refused(&SUITE.file.no_check),
    Some(command) => CheckStep {
      id: name.clone(),
      lane: Some(Lane::Narrow),
      ..plain(&project.dir, command, vec![])
    },
    None => refused(&SUITE.file.no_runner),
  };

  Step {
    name,
    step,
    tests: false,
    again: Again::Never,
    once_more: false,
  }
}

// The steps a marked project owes: its own check whole, or where it is narrowed its static check and then the
// test files of its the change touches; where its narrowing cannot be followed, a step failing with why.
fn project_steps(
  repo: &Repository,
  project: &OwnProject,
  tests: &[String],
  env: &[(String, String)],
  leave: Option<&mut Vec<String>>,
) -> Vec<Step> {
  let test = &repo.declaration.test;
  let script = &repo.declaration.projects.check_script;

  match &project.narrowing {
    None => vec![script_step(project, script, project.check, test)],
    Some(Err(why)) => vec![Step {
      name: format!("{}/ {script}", project.dir),
      step: plain(&project.dir, refusal(why.clone()), vec![]),
      tests: false,
      again: Again::Never,
      once_more: false,
    }],
    Some(Ok(narrowing)) => {
      let inside = format!("{}/", project.dir);
      let files: Vec<String> =
        tests.iter().filter_map(|file| file.strip_prefix(&inside)).map(str::to_owned).collect();
      let browser: Vec<String> = project.browser.iter().map(|glob| format!("{inside}{glob}")).collect();
      let drives =
        |file: &str| browser_file(test, file) || browser.iter().any(|glob| glob_matches(glob, file));
      let mut steps = vec![script_step(project, &narrowing.static_script, true, test)];

      steps.extend(file_steps(repo, &project.dir, &files, &drives, env, true, leave));
      steps
    }
  }
}

// The steps running these test files, each a path from `base`, a folder of the checkout: one to each declared
// language that runs some of them and folder it runs them from, and one to each browser file among them after
// it, `drives` saying by its path from the root which those are. `own` runs them as their package's own script
// does, where otherwise the runner is asked to run them side by side. Where `leave` is given, a browser file
// gets no step and is named in it.
fn file_steps(
  repo: &Repository,
  base: &str,
  files: &[String],
  drives: &dyn Fn(&str) -> bool,
  env: &[(String, String)],
  own: bool,
  mut leave: Option<&mut Vec<String>>,
) -> Vec<Step> {
  let test = &repo.declaration.test;
  let mut steps = Vec::new();

  for group in file_groups(&repo.root.join(base), test, files) {
    let dir = match (base, group.dir.as_os_str().is_empty()) {
      ("", true) => PathBuf::from("."),
      (_, true) => PathBuf::from(base),
      (_, false) => Path::new(base).join(&group.dir),
    };
    let (browser, other): (Vec<String>, Vec<String>) = group
      .files
      .iter()
      .cloned()
      .partition(|file| drives(&Path::new(base).join(&group.dir).join(file).to_string_lossy()));
    let language = group.language;
    let from_root =
      |file: &String| Path::new(base).join(&group.dir).join(file).to_string_lossy().into_owned();
    let mut push = |files: &[String], name: String, browser: bool| {
      // A browser file's runner is handed no limit of its own: a runner that ends one test of such a file takes
      // down the browser every later test of it shares (docs/suite.md, 「How long a unit and a test may run」).
      let limit = limit_words(language, &[], test.per_test_seconds(), browser);

      let command = if own {
        language.own_test_command(files, &limit)
      } else {
        language.test_command(files, &limit)
      };

      if let Some(command) = command {
        let again = match files {
          [file] if browser => Again::Browser {
            file: from_root(file),
          },
          _ => Again::Files {
            language: language.name().to_owned(),
            // The words the command names its files by are its last ones, in the files' order.
            files: command[command.len().saturating_sub(files.len())..]
              .iter()
              .cloned()
              .zip(files.iter().map(&from_root))
              .collect(),
          },
        };
        let step = plain(&dir.to_string_lossy(), command, env.to_vec());

        steps.push(Step {
          name: format!("{name}{}", where_it_runs(&step.dir)),
          step,
          tests: true,
          again,
          once_more: false,
        });
      }
    };

    if !other.is_empty() {
      push(&other, fill_marks(&SUITE.file.tests_step, &[("language", language.name())]), false);
    }

    if let Some(left) = leave.as_deref_mut() {
      left.extend(browser.iter().map(&from_root));
      continue;
    }

    for file in &browser {
      let name = fill_marks(&SUITE.file.browser_step, &[("language", language.name()), ("file", file)]);

      push(std::slice::from_ref(file), name, true);
    }
  }

  steps
}

/// The steps a change owes, in the order they run: what it changes is the files `ask` names, or every path
/// changed since its commit.
pub fn plan(repo: &Repository, ask: &CheckAsk) -> Result<CheckPlan, String> {
  planned(repo, ask, None)
}

/// What a check of one checkout of a set is asked beside its change.
#[derive(Clone, Copy, Debug, Default)]
pub struct SetAsking<'a> {
  /// The ground of the checkout's last pass, which narrows the check.
  pub ground: Option<&'a PassedGround>,
  /// Whether the browser test files owed are left for a later check.
  pub leave_browser: bool,
}

/// The steps of `plan` for a checkout of a change check over several checkouts: narrowed to what changed since
/// a pass where its ground is given, its browser files left out where asked, and the language check among the
/// quick checks whether or not the declaration enables it.
pub fn plan_over(repo: &Repository, ask: &CheckAsk, set: SetAsking<'_>) -> Result<CheckPlan, String> {
  planned(repo, ask, Some(set))
}

fn planned(repo: &Repository, ask: &CheckAsk, set: Option<SetAsking<'_>>) -> Result<CheckPlan, String> {
  let ground = set.and_then(|set| set.ground);
  let mut left = Vec::new();
  let since = ask.since.clone().unwrap_or_else(|| default_since(repo));
  let (mut from, changed) = if ask.files.is_empty() {
    // A base this checkout's history does not hold narrows nothing: every tracked path counts as changed.
    let changed = match changed_paths(&repo.root, &since)? {
      ChangedPaths::Paths(changed) => changed,
      ChangedPaths::CommitNotInHistory => tracked_paths(&repo.root)?,
    };

    (fill_shown(&SUITE.check.since, &[("since", &since)]), changed)
  } else {
    (fill_shown(&SUITE.check.given, &[("count", &ask.files.len())]), ask.files.clone())
  };
  let ground = ground.filter(|ground| !moves_the_ground(repo, &ground.paths));
  let mut touched = touched(repo, &changed);
  // Nothing differs from what passed, and nothing it left out: nothing runs.
  let mut idle = false;
  let mut within = None;

  if let Some(ground) = ground {
    from = fill_shown(&SUITE.check.over_pass, &[("from", &from), ("commit", &ground.commit)]);
    let unmoved = ground.moved == Moved::Nothing;

    idle = ground.paths.is_empty() && ground.left.is_empty() && unmoved;
    // What moved outside can change what any lint or declared step comes to, so the change owes them all.
    within = unmoved.then_some(ground.paths.as_slice());
    touched = narrowed(repo, touched, ground, &changed);
    owe_left(repo, &mut touched, &ground.left);
  }

  // The pass an idle plan stands on already told of its grown files.
  let grown = if idle { Vec::new() } else { grown_files(&repo.root, &since, &changed)? };
  let mut steps: Vec<Step> = if idle {
    Vec::new()
  } else {
    static_steps_within(repo, Some(&changed), within).into_iter().map(of).collect()
  };
  let database: Vec<(String, String)> = if repo.declaration.test.database.is_some() {
    vec![(DATABASE_VARIABLE.to_owned(), test_postgres())]
  } else {
    vec![]
  };

  if set.is_some() && !idle && !repo.declaration.check.quick.contains(&QuickCheck::Language) {
    steps.retain(|step| step.step.id != DeployStep::Quick.name());
    steps.insert(0, of(quick_check_with_language()));
  }

  let mut leave = set.is_some_and(|set| set.leave_browser).then_some(&mut left);

  // The touched test files, one step to each declared language that runs some of them and folder it runs them
  // from, and one to each browser file among them after it (docs/checks.md, 「The change check」).
  let test = &repo.declaration.test;

  let drives = |file: &str| browser_file(test, file);

  steps.extend(file_steps(repo, "", &touched.tests, &drives, &database, false, leave.as_deref_mut()));

  // The crates owing their tests whole run in one step; a crate whose only changed paths are its test files runs
  // those tests alone, a step for each target they reach.
  let whole: Vec<String> = touched
    .tested_crates
    .iter()
    .filter(|name| !touched.targets.iter().any(|one| one.krate == **name))
    .cloned()
    .collect();

  if !whole.is_empty() {
    steps.push(whole_tests(&whole, database.clone()));
  }

  for one in &touched.targets {
    steps.push(target_step(one, database.clone()));
  }

  for project in &touched.projects {
    let tests = touched.project_tests.get(&project.dir).map_or(&[][..], Vec::as_slice);

    steps.extend(project_steps(repo, project, tests, &database, leave.as_deref_mut()));
  }

  for tool in &touched.tools {
    steps.push(tool_step(&repo.root, tool));
  }

  let partial = !left.is_empty()
    || steps.is_empty()
    || match ground {
      Some(_) => {
        planned(
          repo,
          ask,
          set.map(|set| SetAsking {
            ground: None,
            ..set
          }),
        )?
        .steps
          != steps
      }
      None => false,
    };

  Ok(CheckPlan {
    from,
    changed,
    touched,
    steps,
    grown,
    since,
    earlier: BTreeMap::new(),
    left,
    flaky_record: None,
    partial,
    refused: None,
  })
}

/// What a call came to: the lines it prints, the code it ends with, how long its steps waited for their turns,
/// added up, and the names of the steps that failed.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
  pub lines: Vec<String>,
  pub code: u8,
  pub waited_seconds: f64,
  pub failed: Vec<String>,
  /// What each passed test step took.
  pub times: Vec<StepTime>,
  /// The steps not run for want of a program, in the plan's order.
  pub unrun: Vec<String>,
}

// What a step's runs came to before it is written down: the run it stands on, and what a second run passed.
struct Attempt {
  done: TimedRun,
  flaky: Option<(String, SecondRun)>,
}

impl Attempt {
  // A step that failed saying `output`, nothing run for it.
  fn failed(output: &str) -> Self {
    Self {
      done: TimedRun {
        code: 1,
        signal: None,
        output: output.to_owned(),
        waited_seconds: 0.0,
        ran_seconds: 0.0,
        stopped: false,
        machine: None,
      },
      flaky: None,
    }
  }
}

// The first run of a test step that failed and is about to run once more: its account for the log, what it
// printed, how long it ran and what runs again.
struct FirstFailure<'a> {
  account: &'a str,
  output: &'a str,
  ran_seconds: f64,
  what: &'a str,
}

// A step run, and a failed test step run once more where its failures can be named (docs/suite.md, 「What
// failed runs once more」): the first account set apart from what the log's readers count, the second run's after
// it.
fn attempt(
  root: &Path,
  plan: &CheckPlan,
  step: &Step,
  run: &dyn Fn(&Path, &Step) -> TimedRun,
  failed_once: &mut dyn FnMut(&FirstFailure),
) -> Attempt {
  let first = run(root, step);
  let once = |done| Attempt { done, flaky: None };

  if first.stopped || first.code == 0 || first.code == i32::from(NOT_RUN_EXIT_CODE) {
    return once(first);
  }

  let change = Change {
    root,
    since: &plan.since,
    changed: &plan.changed,
  };
  let Some(second) = second_run(&step.again, &step.step.command, &first.output, change) else {
    return once(first);
  };
  let named = if second.tests.is_empty() { &second.files } else { &second.tests };
  let what = named.join(&SUITE.again.joiner);
  let what = match second.tests.is_empty() {
    true => fill_marks(&SUITE.again.files, &[("names", &what)]),
    false => fill_marks(&SUITE.again.tests, &[("names", &what)]),
  };
  let account = format!(
    "{} {:.0}s  {}\n{}\n{}\n",
    SUITE.file.redo,
    first.ran_seconds.max(0.0),
    step.name.replace(' ', "-"),
    first.output.trim_end(),
    fill_marks(
      &SUITE.again.once_more,
      &[("mark", &SUITE.lines.mark), ("unit", &step.name), ("what", &what)]
    ),
  );
  let mut again = step.clone();

  again.step.command = second.command.clone();
  again.once_more = true;
  // Back to where the first ran, into what it built there, and next in that line.
  let back = first.machine.clone().unwrap_or_else(|| LANES.placed.here.clone());

  again
    .step
    .env
    .extend([(BACK_ON_VARIABLE.to_owned(), back), (NEXT_VARIABLE.to_owned(), "1".to_owned())]);
  failed_once(&FirstFailure {
    account: &account,
    output: &first.output,
    ran_seconds: first.ran_seconds,
    what: &what,
  });

  let mut done = run(root, &again);

  if done.code == 0 && !ran_them(&second, &done.output) {
    done.code = 1;
  }

  done.waited_seconds += first.waited_seconds;
  done.ran_seconds += first.ran_seconds;

  Attempt {
    flaky: (done.code == 0).then_some((what, second)),
    done,
  }
}

fn hearing(progress: Option<&Arc<Progress>>, step: &Step) -> Step {
  let mut step = step.clone();

  step.step.heard = progress.cloned();
  step
}

impl CheckGoing<'_> {
  fn record_flaky(&self, step: &Step, second: &SecondRun) {
    let Some(data_root) = &self.plan.flaky_record else { return };
    let flaky = Flaky {
      tests: second
        .tests
        .iter()
        .map(|test| FailedTest {
          file: step.name.clone(),
          test: test.clone(),
        })
        .collect(),
      files: second.files.clone(),
    };
    let head = git(&self.root, &["rev-parse", "HEAD"]).unwrap_or_default();
    let seen = FlakySeen {
      flaky: &flaky,
      head: &head,
      log: &self.log.to_string_lossy(),
    };

    if let Err(why) = write_flaky(data_root, &seen) {
      eprintln!(
        "{}",
        fill_marks(&SUITE.again.unrecorded, &[("mark", &SUITE.lines.mark), ("why", &why.to_string())])
      );
    }
  }
}

/// The plan's steps run through `run`, each one's output appended to `log`, a step the Cargo workspace check
/// covers not run and said as passed in one line; then, where test files ran, the `log` verb's reading of that
/// log through the same `run`. Every step that reads the tree alone runs first; where one of them fails, no
/// step that runs part of the tree starts, and otherwise each of those runs to its end.
pub fn run_check(
  root: &Path,
  plan: &CheckPlan,
  log: &Path,
  run: &dyn Fn(&Path, &Step) -> TimedRun,
) -> Checked {
  run_check_saying(root, plan, log, run, &mut |_| {})
}

/// The check `run_check` runs, each line handed to `say` as it is made: the heading first, each step's line as
/// the step ends.
pub fn run_check_saying(
  root: &Path,
  plan: &CheckPlan,
  log: &Path,
  run: &dyn Fn(&Path, &Step) -> TimedRun,
  say: &mut dyn FnMut(&str),
) -> Checked {
  let mut going = CheckGoing::start(root, plan, log, say);

  let (heavy, reading): (Vec<&Step>, Vec<&Step>) = plan.steps.iter().partition(|step| runs_the_tree(step));

  going.run(reading, run, say);

  if !going.faulted() {
    going.run(heavy, run, say);
  }

  going.finish(run, say)
}

/// Whether a step runs some of the tree, so a check over several checkouts leaves it for after every
/// checkout's steps that read it alone (`docs/checks.md`, 「The change check over several checkouts」). A step
/// the Cargo workspace check covers runs nothing at all, and says so wherever it falls.
fn runs_the_tree(step: &Step) -> bool {
  step.step.left_out.is_none() && step.step.heavy
}

/// One checkout's check as it goes: its heading said and its log begun afresh, its steps run in groups, and its
/// end read. The steps that read the tree alone run in one group and those that run part of it in another,
/// which starts only where the first failed nothing; a set of checkouts runs the second group's Cargo steps
/// beside the rest, with the other checkouts' first groups in between. Within a group a failing step stops
/// none after it unless it raises the stop of its set, and every line is said as it is made.
pub struct CheckGoing<'a> {
  plan: &'a CheckPlan,
  root: PathBuf,
  log: PathBuf,
  lines: Vec<String>,
  written: String,
  failed: Vec<String>,
  // The address of the run on GitHub Actions' runners each step that failed there ran in.
  there: HashMap<String, String>,
  // The steps not run for want of a program.
  unrun: Vec<String>,
  // Whether a step running test files came to an end, whose log the `log` verb then reads.
  tested: bool,
  waited_seconds: f64,
  times: Vec<StepTime>,
  // The tests Cargo said ran long, each with the longest it said.
  long: BTreeMap<String, u64>,
  gone: usize,
  // The stop of the set this checkout is one of: none for a check of one checkout.
  set_stop: Option<Stop>,
  // The signals a failed step raises the moment its failure stands.
  raises: Vec<Stop>,
  // Whether the stop left a step of its plan without a result.
  cut: bool,
  // Told each step as it opens and ends, and the long tests under it; none where no run is kept.
  progress: Option<Arc<Progress>>,
}

impl<'a> CheckGoing<'a> {
  /// The check begun: its heading said, and its log begun afresh, so what stands in it is this run's own.
  pub fn start(root: &Path, plan: &'a CheckPlan, log: &Path, say: &mut dyn FnMut(&str)) -> Self {
    let words = &SUITE.check;
    let tests = plan.touched.tests.len() + plan.touched.project_tests.values().map(Vec::len).sum::<usize>();
    let mut going = Self {
      plan,
      root: root.to_path_buf(),
      log: log.to_path_buf(),
      lines: Vec::new(),
      written: String::new(),
      failed: Vec::new(),
      there: HashMap::new(),
      unrun: Vec::new(),
      tested: false,
      waited_seconds: 0.0,
      times: Vec::new(),
      long: BTreeMap::new(),
      gone: 0,
      set_stop: None,
      raises: Vec::new(),
      cut: false,
      progress: None,
    };

    let left = (!plan.left.is_empty()).then(|| {
      fill_shown(&words.left_browser, &[("count", &plan.left.len()), ("files", &plan.left.join(", "))])
    });

    going.said(
      say,
      fill_shown(
        &words.heading,
        &[
          ("changed", &plan.changed.len()),
          ("from", &plan.from),
          ("tests", &tests),
          ("tested", &plan.touched.tested_crates.len()),
          ("checked", &plan.touched.checked_crates.len()),
          ("projects", &plan.touched.projects.len()),
          ("tools", &plan.touched.tools.len()),
        ],
      ),
    );
    if let Some(left) = left {
      going.said(say, left);
    }

    let _ = std::fs::write(&going.log, &going.written);
    going
  }

  /// The steps given, in the order they come, each run to its end through `run` and its output appended to
  /// the log, a step the Cargo workspace check covers not run and said as passed in one line.
  pub fn run<'steps>(
    &mut self,
    steps: impl IntoIterator<Item = &'steps Step>,
    run: &dyn Fn(&Path, &Step) -> TimedRun,
    say: &mut dyn FnMut(&str),
  ) {
    for step in steps {
      if self.over() {
        break;
      }

      if !self.opens(step, say) {
        continue;
      }

      let ran = match &self.plan.refused {
        // What refused the change is its step's result: a second reading could answer otherwise and pass it.
        Some(said) => Attempt::failed(said),
        None => {
          let (root, plan) = (self.root.clone(), self.plan);
          let step_heard = self.hearing(step);

          attempt(&root, plan, &step_heard, run, &mut |first| self.failed_once(step, first, say))
        }
      };

      self.record(step, ran, say);
    }
  }

  /// The steps given as `run` runs them, but the workspace's lints and crates' tests beside every other step,
  /// each of the two in the order given; each step is written down and said whole as it ends.
  pub fn run_beside<'steps>(
    &mut self,
    steps: impl IntoIterator<Item = &'steps Step>,
    run: &(dyn Fn(&Path, &Step) -> TimedRun + Sync),
    say: &mut (dyn FnMut(&str) + Send),
  ) {
    let (cargo, rest): (Vec<&Step>, Vec<&Step>) =
      steps.into_iter().partition(|step| step.builds_the_workspace());

    if cargo.is_empty() || rest.is_empty() {
      self.run(cargo.into_iter().chain(rest), &|root, step| run(root, step), &mut |line| say(line));
      return;
    }

    let (root, plan) = (self.root.clone(), self.plan);
    let progress = self.progress.clone();
    let going = Mutex::new((self, say));
    let strand = |steps: Vec<&Step>| {
      for step in steps {
        {
          let (check, say) = &mut *held(&going);

          if check.over() {
            break;
          }

          if !check.opens(step, &mut |line| say(line)) {
            continue;
          }
        }

        let ran = attempt(&root, plan, &hearing(progress.as_ref(), step), run, &mut |first| {
          let (check, say) = &mut *held(&going);

          check.failed_once(step, first, &mut |line| say(line));
        });
        let (check, say) = &mut *held(&going);

        check.record(step, ran, &mut |line| say(line));
      }
    };

    std::thread::scope(|scope| {
      scope.spawn(|| strand(cargo));
      strand(rest);
    });
  }

  // The step handed what hears its long tests.
  fn hearing(&self, step: &Step) -> Step {
    hearing(self.progress.as_ref(), step)
  }

  // Whether a step of this checkout has failed.
  fn faulted(&self) -> bool {
    !self.failed.is_empty()
  }

  // Whether no further step starts: the set's stop is raised, or a step was ended by it.
  fn over(&mut self) -> bool {
    if self.set_stop.as_ref().is_some_and(Stop::raised) {
      self.cut = true;
    }

    self.cut
  }

  // A step come to: whether it is to be run, one the Cargo workspace check covers said as passed instead.
  fn opens(&mut self, step: &Step, say: &mut dyn FnMut(&str)) -> bool {
    self.gone += 1;

    let Some(LeftOut::Covered(by)) = step.step.left_out else {
      if let Some(progress) = &self.progress {
        progress.opened(&step.name);
      }

      return true;
    };
    let left_out = fill_shown(&SUITE.check.left_out, &[("name", &step.name), ("by", &by.name())]);

    self.written.push_str(&format!("{left_out}\n"));
    let _ = std::fs::write(&self.log, &self.written);
    self.said(say, left_out);
    false
  }

  // A first run that failed, written to the log and said before the second run starts.
  fn failed_once(&mut self, step: &Step, first: &FirstFailure, say: &mut dyn FnMut(&str)) {
    self.written.push_str(first.account);
    let _ = std::fs::write(&self.log, &self.written);

    let ran = format!("{:.0}", first.ran_seconds.max(0.0));

    self.said(
      say,
      fill_shown(&SUITE.check.first_failed, &[("name", &step.name), ("ran", &ran), ("what", &first.what)]),
    );

    for line in what_failed(first.output) {
      self.said(say, line);
    }
  }

  // What a step came to, written to the log and said.
  fn record(&mut self, step: &Step, ran: Attempt, say: &mut dyn FnMut(&str)) {
    let words = &SUITE.check;
    let Attempt { done, flaky } = ran;

    if let Some(progress) = &self.progress {
      progress.closed(&step.name, done.code, done.waited_seconds, done.ran_seconds);
    }

    self.tested |= step.tests;

    if let Some((what, second)) = flaky {
      self.said(say, fill_shown(&words.flaky, &[("name", &step.name), ("what", &what)]));
      self.record_flaky(step, &second);
    }

    self.waited_seconds += done.waited_seconds.max(0.0);

    let logged = fill_shown(
      &words.logged,
      &[("name", &step.name), ("command", &step.step.command.join(" ")), ("code", &done.code)],
    );

    self.written.push_str(&format!("{logged}\n{}\n", done.output));
    let _ = std::fs::write(&self.log, &self.written);

    if done.stopped {
      self.cut = true;
      self.said(say, fill_shown(&words.stopped, &[("name", &step.name)]));
      return;
    }

    let unprovided = step.step.unprovided(&done);
    let outcome = match done.code {
      0 => &words.ok,
      _ if unprovided => &words.not_run,
      _ => &words.failed,
    };

    let line = fill_shown(
      &words.step,
      &[
        ("outcome", outcome),
        ("name", &step.name),
        ("code", &done.code),
        ("ran", &format!("{:.0}", done.ran_seconds.max(0.0))),
        ("waited", &format!("{:.0}", done.waited_seconds.max(0.0))),
      ],
    );
    let line = match failed_there(&done.output) {
      Some(url) if done.code != 0 && !unprovided => step_there(&line, url),
      _ => line,
    };

    self.said(say, line);

    if unprovided {
      self.unrun.push(step.name.clone());

      for line in last_lines(&done.output) {
        self.said(say, line);
      }

      return;
    }

    if done.code == 0 {
      self.timed(step, &done);

      let skipped = tally_of_log(&LANGUAGES, &done.output).map_or(0, |tally| tally.skip);

      if skipped > 0 {
        self.said(say, fill_shown(&words.skipped, &[("count", &skipped)]));
      }
    }

    if done.code != 0 {
      self.failed.push(step.name.clone());

      if let Some(url) = failed_there(&done.output) {
        self.there.insert(step.name.clone(), url.to_owned());
      }

      self.raises.iter().for_each(Stop::raise);

      // The test files' failures are the log verb's to name; every other step's are read out of its own output.
      if !step.tests {
        for line in what_failed(&done.output) {
          self.said(say, line);
        }
      }
    }
  }

  /// The check ended: where test files ran the `log` verb's reading of the log, the notices of what the change
  /// grew past a measure, a failing check's log kept apart from the next run, and the log's own line, each
  /// said; what the check came to.
  pub fn finish(&mut self, run: &dyn Fn(&Path, &Step) -> TimedRun, say: &mut dyn FnMut(&str)) -> Checked {
    let words = &SUITE.check;

    // A checkout stopped with no failure of its own has no failed test to name.
    let cut_clean = self.cut && self.failed.is_empty();

    if !cut_clean && self.tested {
      let reading = Step {
        name: "log".to_owned(),
        step: plain(".", testbed_line(&["log", &self.log.to_string_lossy()]), vec![]),
        tests: false,
        again: Again::Never,
        once_more: false,
      };
      let read = run(&self.root, &reading);

      for line in read.output.lines().map(str::to_owned) {
        self.said(say, line);
      }
    }

    self.notices(say);

    // The next run of the checkout writes the log afresh, so a failing one is kept apart until another fails.
    if !self.failed.is_empty() {
      let kept = kept_log(&self.log);

      if std::fs::copy(&self.log, &kept).is_ok() {
        self.said(say, fill_shown(&words.kept, &[("path", &local_path(&kept).display())]));
      }
    }

    let mut failed = std::mem::take(&mut self.failed);

    // Steps beside one another end in any order; they are named in the plan's.
    failed.sort_by_key(|name| self.plan.steps.iter().position(|step| step.name == *name));

    for name in &mut failed {
      if let Some(url) = self.there.get(name) {
        *name = step_there(name, url);
      }
    }

    let mut unrun = std::mem::take(&mut self.unrun);

    unrun.sort_by_key(|name| self.plan.steps.iter().position(|step| step.name == *name));

    self.said(say, fill_shown(&words.log, &[("path", &local_path(&self.log).display())]));

    Checked {
      lines: std::mem::take(&mut self.lines),
      waited_seconds: self.waited_seconds,
      code: match (failed.is_empty(), unrun.is_empty()) {
        (false, _) => 1,
        (true, false) => NOT_RUN_EXIT_CODE,
        (true, true) => 0,
      },
      failed,
      unrun,
      times: std::mem::take(&mut self.times),
    }
  }

  // What a passed step's tests took: the runners' own times, or the step's run where they counted tests and
  // said no time; a step that counted none is no test step.
  fn timed(&mut self, step: &Step, done: &TimedRun) {
    for line in done.output.lines() {
      for progress in LANGUAGES.iter().filter_map(|language| language.test_progress(line)) {
        if let TestProgress::Running { test, seconds } = progress {
          let longest = self.long.entry(test).or_default();

          *longest = seconds.max(*longest);
        }
      }
    }

    let said = LANGUAGES
      .iter()
      .filter_map(|language| language.test_seconds(&done.output))
      .reduce(|sum, one| sum + one);
    let Some(seconds) = said.or_else(|| tally_of_log(&LANGUAGES, &done.output).map(|_| done.ran_seconds))
    else {
      return;
    };
    let took = Duration::try_from_secs_f64(seconds).unwrap_or_default();
    let name = if step.name.starts_with(CARGO_TESTS) { CARGO_TESTS } else { &step.name };

    match self.times.iter_mut().find(|one| one.step == name) {
      Some(one) => one.took += took,
      None => self.times.push(StepTime {
        step: name.to_owned(),
        took,
      }),
    }
  }

  // The test time's notice: every step passed, the steps together past the measure, and those timed before
  // grown past the share the policy allows.
  fn time_notices(&self) -> Vec<String> {
    let measures = &*MEASURES;
    let limit = Duration::from_secs(measures.numbers.test_seconds);
    let total: Duration = self.times.iter().map(|one| one.took).sum();
    let (now, before) = self
      .times
      .iter()
      .filter_map(|one| self.plan.earlier.get(&one.step).map(|before| (one.took, *before)))
      .fold((Duration::ZERO, Duration::ZERO), |sum, one| (sum.0 + one.0, sum.1 + one.1));
    let grew =
      now.as_secs_f64() * 100.0 > before.as_secs_f64() * (100 + measures.numbers.grown_percent) as f64;

    if !self.failed.is_empty()
      || !self.unrun.is_empty()
      || self.cut
      || self.gone < self.plan.steps.len()
      || total <= limit
      || before.is_zero()
      || !grew
    {
      return Vec::new();
    }

    let minutes = |took: Duration| format!("{:.1}", took.as_secs_f64() / 60.0);
    let words = &measures.words;
    let mut lines = vec![fill_shown(
      &words.long_tests,
      &[
        ("total", &minutes(total)),
        ("limit", &minutes(limit)),
        ("now", &minutes(now)),
        ("before", &minutes(before)),
      ],
    )];
    let mut slowest: Vec<&StepTime> = self.times.iter().collect();

    slowest.sort_by_key(|one| std::cmp::Reverse(one.took));
    lines.extend(
      slowest
        .iter()
        .take(measures.numbers.slow_steps)
        .map(|one| fill_shown(&words.slow_step, &[("name", &one.step), ("minutes", &minutes(one.took))])),
    );

    let mut long: Vec<(&String, &u64)> = self.long.iter().collect();

    long.sort_by_key(|one| std::cmp::Reverse(*one.1));

    if !long.is_empty() {
      let named: Vec<&str> =
        long.iter().take(measures.numbers.slow_steps).map(|one| one.0.as_str()).collect();

      lines.push(fill_marks(&words.slow_tests, &[("tests", &named.join(&words.slow_tests_joiner))]));
    }

    lines
  }

  // Said and logged, and nothing of the verdict: a measure is no limit.
  fn notices(&mut self, say: &mut dyn FnMut(&str)) {
    let measures = &*MEASURES;
    let limit = measures.numbers.file_lines;
    let grown = &self.plan.grown;
    let mut lines: Vec<String> = grown
      .iter()
      .take(measures.numbers.file_notices)
      .map(|one| {
        fill_shown(
          &measures.words.grown_file,
          &[("path", &one.path), ("lines", &one.lines), ("before", &one.before), ("limit", &limit)],
        )
      })
      .collect();
    let more = grown.len().saturating_sub(measures.numbers.file_notices);

    if more > 0 {
      lines.push(fill_shown(&measures.words.more_files, &[("count", &more), ("limit", &limit)]));
    }

    lines.extend(self.time_notices());

    if lines.is_empty() {
      return;
    }

    for line in lines {
      self.written.push_str(&format!("{line}\n"));
      self.said(say, line);
    }

    let _ = std::fs::write(&self.log, &self.written);
  }

  fn said(&mut self, say: &mut dyn FnMut(&str), line: String) {
    say(&line);
    self.lines.push(line);
  }
}

/// One checkout of a change check over several checkouts: its repository, its plan, the log its own check
/// writes, and the words its test run is kept under.
pub struct SetMember {
  pub repo: Repository,
  pub plan: CheckPlan,
  pub log: PathBuf,
  pub command: String,
}

/// What a change check over several checkouts came to: the code it ends with, the steps' waits added up, and
/// the lines naming each failed repository and its failed steps.
#[derive(Clone, Debug, PartialEq)]
pub struct SetChecked {
  pub code: u8,
  pub waited_seconds: f64,
  pub lines: Vec<String>,
  /// What each checkout's passed test steps took, in the order the checkouts were given.
  pub times: Vec<Vec<StepTime>>,
}

/// The signals of a set of checkouts.
#[derive(Clone, Debug, Default)]
pub struct SetStops {
  /// Ends the set: every step under way, and every step and checkout not yet started.
  pub set: Stop,
  /// Raised once a step's failure stands, however many checkouts the set has.
  pub failed: Stop,
}

/// Every checkout's check run through `run` (docs/checks.md, 「The change check over several checkouts」):
/// first every checkout's steps that read the tree alone, in the order given, then the steps that run part of
/// it, one checkout to a worker up to the machine's wide seats, each checkout's lines handed to `say` as they
/// are made, opened with its repository's name. A checkout whose reading failed runs no step of the tree.
/// Each checkout begun is kept as one test run through the witness
/// `witness_of` gives it, its counts those its own log adds up to, and each checkout's log is appended to the
/// set's `log` as the checkout ends. `run` is handed `stops.set`, which the first failing step of a set of
/// several checkouts raises: every step under way ends, no further step or checkout starts, a checkout cut so
/// ends not run, and one that never started is kept nowhere. Whoever else holds `stops.set` stops the set the
/// same way, and the first failing step of any set raises `stops.failed`. The last
/// lines name each failed repository and its failed steps, keep the set's log apart where any failed, and name
/// the set's log.
pub fn run_set(
  members: &[SetMember],
  log: &Path,
  env: &Env,
  stops: &SetStops,
  run: &(dyn Fn(&Path, &Step, &Stop) -> TimedRun + Sync),
  witness_of: &(dyn Fn(&Repository) -> Box<dyn RunWitness + Send + Sync> + Sync),
  say: &mut (dyn FnMut(&str) + Send),
) -> SetChecked {
  let shared = SetShared::new(log, members.len(), stops.clone(), say);
  let stoppable = |root: &Path, step: &Step| run(root, step, &stops.set);
  // What reads a checkout's log once its steps are over runs whether or not the set was stopped.
  let unstopped = |root: &Path, step: &Step| run(root, step, &Stop::default());

  let _ = std::fs::write(log, "");

  // Every checkout's reading comes first: a fault in it ends the set while a build of any of them is still
  // words in a plan and nothing has run.
  let mut parked: Vec<SetGoing> = Vec::new();

  for (at, member) in members.iter().enumerate() {
    if shared.stop.raised() {
      shared.leave_unrun();
      break;
    }

    let mut check = SetGoing::begin(at, member, &shared, witness_of, env, log);

    check.going.run(
      member.plan.steps.iter().filter(|step| !runs_the_tree(step)),
      &stoppable,
      &mut |line| shared.tell(&check.repository, line),
    );

    if !member.plan.steps.iter().any(runs_the_tree) {
      check.close_out(&shared, &unstopped);
    } else if shared.stop.raised() || check.going.faulted() {
      check.cut_short();
      check.close_out(&shared, &unstopped);
    } else {
      parked.push(check);
    }
  }

  if parked.is_empty() {
    return shared.end();
  }

  // The checkouts that owe a run of the tree go to workers, as many as the wide lane has seats, each taking the
  // next checkout in the order given and every heavy command under it waiting for its own seat.
  let waiting = parked.len();
  let queue = Mutex::new(parked.into_iter());
  let workers = Lane::Wide.seats(env).max(1).min(waiting);

  std::thread::scope(|scope| {
    for _ in 0..workers {
      scope.spawn(|| {
        loop {
          if shared.stop.raised() {
            break;
          }

          let Some(mut check) = held(&queue).next() else { break };

          check.going.run_beside(
            check.member.plan.steps.iter().filter(|step| runs_the_tree(step)),
            &stoppable,
            &mut |line| shared.tell(&check.repository, line),
          );
          check.close_out(&shared, &unstopped);
        }
      });
    }
  });

  // A checkout the stop never let start ends not run, the lines of its reading and its own log standing for
  // all that came of it.
  while let Some(mut check) = held(&queue).next() {
    check.cut_short();
    check.close_out(&shared, &unstopped);
  }

  shared.end()
}

/// One checkout of a set as its check goes: its member, the place it was given, the name every line of its
/// check opens with, its own check as far as it has gone, and the test run it is kept as.
struct SetGoing<'a> {
  member: &'a SetMember,
  at: usize,
  repository: String,
  going: CheckGoing<'a>,
  witness: Arc<dyn RunWitness + Send + Sync>,
  begun: Option<i64>,
}

impl<'a> SetGoing<'a> {
  /// The checkout begun: its test run written, and its heading said under its repository's name.
  fn begin(
    at: usize,
    member: &'a SetMember,
    shared: &SetShared<'_>,
    witness_of: &(dyn Fn(&Repository) -> Box<dyn RunWitness + Send + Sync> + Sync),
    env: &Env,
    log: &Path,
  ) -> Self {
    let repository = member.repo.name();
    let witness: Arc<dyn RunWitness + Send + Sync> = Arc::from(witness_of(&member.repo));
    let begun = witness.began(&RunBegun {
      command: &member.command,
      checkout: &member.repo.root,
      log,
      started_at: now_ms(),
      env,
      whole: false,
    });
    let named = repository.clone();
    let mut going = CheckGoing::start(&member.repo.root, &member.plan, &member.log, &mut |line| {
      shared.tell(&named, line)
    });

    going.progress = begun.map(|id| {
      let witness = Arc::clone(&witness);

      Progress::new(move |steps, long_tests| witness.progressed(id, steps, long_tests))
    });
    going.set_stop = Some(shared.stop.clone());
    going.raises = vec![shared.failure.clone()];

    // A failed step of one checkout ends a set of several.
    if shared.members > 1 {
      going.raises.push(shared.stop.clone());
    }

    SetGoing {
      member,
      at,
      repository,
      going,
      witness,
      begun,
    }
  }

  // Stopped before its own steps that run the tree came to it.
  fn cut_short(&mut self) {
    self.going.cut = true;
  }

  /// The checkout ended: its last lines said and its log read to its end, its own log appended to the set's,
  /// and its test run ended with the counts that log adds up to. Where the set's stop cut its steps, it ends
  /// not run; a failed step of its own ends it failed.
  fn close_out(&mut self, shared: &SetShared<'_>, run: &dyn Fn(&Path, &Step) -> TimedRun) {
    let checked = self.going.finish(run, &mut |line| shared.tell(&self.repository, line));
    let own = std::fs::read_to_string(&self.member.log).unwrap_or_default();

    shared.ended(self.at, &self.repository, &self.member.repo.root, &own, &checked);

    let unrun = self.going.cut || !checked.unrun.is_empty();

    if unrun {
      shared.leave_unrun();
    }

    let Some(id) = self.begun else { return };
    let tally = tally_of_log(&LANGUAGES, &standing_text(&own)).unwrap_or_default();

    self.witness.ended(
      id,
      &RunEnded {
        verdict: match (unrun, checked.failed.is_empty()) {
          (false, true) => RunVerdict::Passed,
          (true, true) => RunVerdict::NotRun,
          (_, false) => RunVerdict::Failed,
        },
        passed: tally.pass,
        failed: tally.fail,
        skipped: tally.skip,
        ended_at: now_ms(),
      },
    );
  }
}

/// What a set's checkouts hold in common: where a line goes, the one log every checkout's own is appended to
/// as it ends, the waits added up, the line each failed repository is named on at the place it was given, the
/// set's stop, and whether that left anything unrun.
struct SetShared<'a> {
  say: Mutex<&'a mut (dyn FnMut(&str) + Send)>,
  written: Mutex<String>,
  log: PathBuf,
  waited: Mutex<f64>,
  failed: Mutex<Vec<Option<String>>>,
  // The line each repository with a step not run for want of a program is named on.
  unprovided: Mutex<Vec<Option<String>>>,
  times: Mutex<Vec<Vec<StepTime>>>,
  members: usize,
  stop: Stop,
  // Raised once a step's failure stands.
  failure: Stop,
  unrun: AtomicBool,
}

impl<'a> SetShared<'a> {
  fn new(log: &Path, members: usize, stops: SetStops, say: &'a mut (dyn FnMut(&str) + Send)) -> Self {
    Self {
      say: Mutex::new(say),
      written: Mutex::new(String::new()),
      log: log.to_path_buf(),
      waited: Mutex::new(0.0),
      failed: Mutex::new((0..members).map(|_| None).collect()),
      unprovided: Mutex::new((0..members).map(|_| None).collect()),
      times: Mutex::new(vec![Vec::new(); members]),
      members,
      stop: stops.set,
      failure: stops.failed,
      unrun: AtomicBool::new(false),
    }
  }

  /// One checkout's line, opened with its repository's name and said as it comes.
  fn tell(&self, repository: &str, line: &str) {
    (held(&self.say))(&fill_shown(&SUITE.check.set_line, &[("repository", &repository), ("line", &line)]));
  }

  /// A checkout ended: its log appended to the set's, its waits added to the set's, and its failed steps named
  /// at the place it was given.
  fn ended(&self, at: usize, repository: &str, checkout: &Path, own: &str, checked: &Checked) {
    {
      let mut written = held(&self.written);

      written.push_str(&format!(
        "{}\n{own}",
        fill_shown(
          &SUITE.check.set_logged,
          &[("repository", &repository), ("checkout", &checkout.display())]
        )
      ));
      let _ = std::fs::write(&self.log, &*written);
    }

    *held(&self.waited) += checked.waited_seconds;
    held(&self.times)[at] = checked.times.clone();

    let words = &SUITE.check;
    let named = |line: &str, steps: &[String]| {
      let marks: [(&str, &dyn std::fmt::Display); 2] =
        [("repository", &repository), ("steps", &steps.join(&words.set_steps_joiner))];

      (!steps.is_empty()).then(|| fill_shown(line, &marks))
    };

    held(&self.failed)[at] = named(&words.set_failed, &checked.failed);
    held(&self.unprovided)[at] = named(&words.set_unrun, &checked.unrun);
  }

  fn leave_unrun(&self) {
    self.unrun.store(true, Ordering::Relaxed);
  }

  /// The set's own last lines: one for each failed repository, in the order its checkouts were given, then the
  /// set's log kept apart where any failed, and last the set's log.
  fn end(self) -> SetChecked {
    let words = &SUITE.check;
    let log = self.log;
    let waited_seconds = *held(&self.waited);
    let mut lines: Vec<String> = held(&self.failed).drain(..).flatten().collect();
    let any_failed = !lines.is_empty();

    if any_failed {
      let kept = kept_log(&log);

      if std::fs::copy(&log, &kept).is_ok() {
        lines.push(fill_shown(&words.kept, &[("path", &local_path(&kept).display())]));
      }
    }

    lines.extend(held(&self.unprovided).drain(..).flatten());
    lines.push(fill_shown(&words.log, &[("path", &local_path(&log).display())]));

    for line in &lines {
      (held(&self.say))(line);
    }

    let times = std::mem::take(&mut *held(&self.times));

    // A set stopped from outside with nothing failed has not passed.
    let code = match (any_failed, self.unrun.load(Ordering::Relaxed)) {
      (true, _) => 1,
      (false, true) => NOT_RUN_EXIT_CODE,
      (false, false) => 0,
    };

    SetChecked {
      code,
      waited_seconds,
      lines,
      times,
    }
  }
}

// A lock held for as long as one line is said or one log appended: a thread that ends on a fault of its own
// never leaves the set's lines, its log or its seats behind.
fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// The address of the run on GitHub Actions' runners a step's output says it failed in.
fn failed_there(output: &str) -> Option<&str> {
  let opening = RUNNERS.words.failed_there.split('{').next().unwrap_or_default();

  output
    .lines()
    .rev()
    .find(|line| line.starts_with(opening))?
    .rsplit_once(": ")
    .map(|(_, url)| url)
}

// A failed step's line, or its name, saying it ran there.
fn step_there(failed: &str, url: &str) -> String {
  fill_shown(&RUNNERS.words.step_there, &[("failed", &failed), ("url", &url)])
}

// What a failing step's output says failed, as the lines under its step line: its totals where a language
// reads them, then the first lines of what the languages name, each failed test with its panic and each
// compiler error; or, where none names anything, its last lines. The lines past the policy's number are counted
// as left to the log.
fn what_failed(output: &str) -> Vec<String> {
  let words = &SUITE.check;
  let most = SUITE.numbers.check_shown_lines;
  let named: Vec<String> = failures_of_log(&LANGUAGES, output)
    .iter()
    .flat_map(|one| one.split('\n').map(str::to_owned).collect::<Vec<_>>())
    .collect();
  let mut lines: Vec<String> = tally_of_log(&LANGUAGES, output)
    .map(|tally| {
      fill_shown(&words.totals, &[("pass", &tally.pass), ("fail", &tally.fail), ("skip", &tally.skip)])
    })
    .into_iter()
    .collect();
  let indented = |line: &String| format!("  {line}");

  if named.is_empty() {
    lines.extend(last_lines(output));
  } else {
    lines.extend(named.iter().take(most).map(indented));

    if named.len() > most {
      lines.push(fill_shown(&words.more, &[("count", &(named.len() - most))]));
    }
  }

  lines
}

// The last lines of a step's output, indented, after the count of those before them where any are.
fn last_lines(output: &str) -> Vec<String> {
  let all: Vec<&str> = output.trim_end().lines().collect();
  let earlier = all.len().saturating_sub(SUITE.numbers.check_shown_lines);
  let counted = (earlier > 0).then(|| fill_shown(&SUITE.check.earlier, &[("count", &earlier)]));

  counted
    .into_iter()
    .chain(all[earlier..].iter().map(|line| format!("  {line}")))
    .collect()
}

/// Where a failing check's log is kept apart from the next run's: beside it, named as it is with the policy's
/// mark before its extension.
pub fn kept_log(log: &Path) -> PathBuf {
  let mark = &SUITE.check.kept_mark;
  let stem = log.file_stem().map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
  let name = match log.extension() {
    Some(extension) => format!("{stem}.{mark}.{}", extension.to_string_lossy()),
    None => format!("{stem}.{mark}"),
  };

  log.with_file_name(name)
}

/// A step run through `run` while `say` is handed a line saying it still runs every `every` (docs/checks.md,
/// 「The change check」), from a thread of its own that ends with the step.
pub fn run_standing(
  step: &Step,
  every: Duration,
  say: &(dyn Fn(&str) + Sync),
  run: impl FnOnce() -> TimedRun,
) -> TimedRun {
  let started = Instant::now();
  let (ran, ended) = mpsc::channel::<()>();

  std::thread::scope(|scope| {
    scope.spawn(move || {
      while let Err(RecvTimeoutError::Timeout) = ended.recv_timeout(every) {
        let seconds = started.elapsed().as_secs();

        let words = if step.once_more { &SUITE.check.standing_again } else { &SUITE.check.standing };

        say(&fill_shown(words, &[("name", &step.name), ("seconds", &seconds)]));
      }
    });

    let done = run();

    drop(ran);
    done
  })
}

/// The variable naming the suite's own database server, whose address is each machine's own.
pub const DATABASE_VARIABLE: &str = "BMO_TEST_POSTGRES";

// A Cargo build the Cargo verb places by itself, which a `step` around it would hold a second seat for.
fn places_itself(step: &CheckStep) -> bool {
  step.heavy && step.command.starts_with(&cargo_verb_line(&[] as &[&str]))
}

/// A static check's step as the `step` verb of `testbed`, told its work may be placed though a unit started it,
/// one naming no lane in the narrow one; the testbed's own quick checks run here.
pub fn spawn_placed_step(testbed: &Path, root: &Path, step: &CheckStep) -> TimedRun {
  let mut env = step.env.clone();

  env.push((PLACED_VARIABLE.to_owned(), PLACED_HERE.to_owned()));

  if step.id == DeployStep::Quick.name() || places_itself(step) {
    return spawn_step(
      root,
      &CheckStep {
        env,
        ..step.clone()
      },
    );
  }

  let line: Vec<String> = std::iter::once(testbed.to_string_lossy().into_owned())
    .chain(step_words(step, &step.id, step.lane.unwrap_or(Lane::Narrow)))
    .collect();
  spawn_step_apart(root, &line, &env, &Stop::default(), step.heard.as_deref())
}

/// The words of the `step` verb, after the binary's, running `command` as the step `name` in `lane`: a database
/// server's address is left out and asked for where it runs.
pub fn step_words(step: &CheckStep, name: &str, lane: Lane) -> Vec<String> {
  let mut words = vec!["step".to_owned(), format!("--name={name}")];

  words.push(format!("--dir={}", step.dir.display()));

  if lane == Lane::Narrow {
    words.push("--narrow".to_owned());
  }

  if step.retry_out_of_memory {
    words.push("--retry-out-of-memory".to_owned());
  }

  for (variable, value) in &step.env {
    match variable.as_str() {
      // The verb reads these off its own environment, and a placed testbed is handed neither as a word.
      AHEAD_VARIABLE | BACK_ON_VARIABLE | NEXT_VARIABLE => {}
      DATABASE_VARIABLE => words.push("--database".to_owned()),
      _ => words.push(format!("--env={variable}={value}")),
    }
  }

  words.extend(step.programs.iter().map(|program| format!("--program={program}")));
  if step.heard.is_some() {
    // As a variable's value, which a testbed that does not know it takes all the same.
    words.push(format!("--env={TELL_VARIABLE}=1"));
  }

  words.push("--".to_owned());
  words.extend(step.command.iter().cloned());
  words
}

/// The step `run_step` runs, one that waits for a lane's turn, the test files and a step naming a lane or a
/// program this machine lacks, run as the `step` verb of the testbed at `testbed`, which waits on the placed
/// machine too where the order names it.
pub fn run_step_apart(testbed: &Path, root: &Path, step: &Step, every_step: bool, stop: &Stop) -> TimedRun {
  // A step that names no lane goes apart, in the narrow one, where every step does, the testbed's own quick
  // checks and the Cargo builds excepted, or this machine lacks a program of it.
  // One of the testbed's own quick checks stays on a machine the order leaves out, and its turn says so.
  if every_step && step.step.id == DeployStep::Quick.name() {
    return run_step_under(root, step, stop, &Race::kept(StaysKind::OwnSteps));
  }

  let every_step = every_step && !places_itself(&step.step);
  let elsewhere =
    || (every_step || !missing_programs(&step.step.programs).is_empty()).then_some(Lane::Narrow);
  let lane = if step.tests { Some(Lane::Wide) } else { step.step.lane.or_else(elsewhere) };
  let Some(lane) = lane else { return run_step(root, step, stop) };
  // The names the turns of these steps are asked under here, which their kept figures stand under.
  let name = if step.tests { step.step.command.join(" ") } else { step.step.id.clone() };
  let line: Vec<String> = std::iter::once(testbed.to_string_lossy().into_owned())
    .chain(step_words(&step.step, &name, lane))
    .collect();

  spawn_step_apart(root, &line, &step.step.env, stop, step.step.heard.as_deref())
}

/// One step run in the checkout at `root`, ended or left unrun once `stop` is raised: the test files in the machine's wide lane, waiting for its turn as
/// every test run does and not run where it never came, every other step as the static check runs it. Every
/// step is watched for silence, since the check says each one still runs for as long as it runs and so
/// leaves no silence for a watcher above it to read.
pub fn run_step(root: &Path, step: &Step, stop: &Stop) -> TimedRun {
  run_step_under(root, step, stop, &Race::default())
}

/// The step `run_step` runs, its turn asked under `race`.
pub fn run_step_under(root: &Path, step: &Step, stop: &Stop, race: &Race) -> TimedRun {
  let mut env = process_env();

  // A step handed the turn its caller holds takes it as its own.
  env.extend(step.step.env.iter().cloned());

  if !step.tests {
    let watched = CheckStep {
      watched: true,
      ..step.step.clone()
    };

    return spawn_step_moving(root, &watched, stop, race);
  }

  let dir = root.join(&step.step.dir);
  let own = match step_environment(&process_env(), root, &step.step.dir, &step.step.env) {
    Ok(own) => own,
    Err(why) => return unread_declaration(&why),
  };
  let ask = TurnAsk {
    command: step.step.command.join(" "),
    invocation: Some(Invocation {
      words: step.step.command.clone(),
      dir: dir.clone(),
      own_build: false,
      stands_built: None,
    }),
    lane: Lane::Wide,
    say: &|line| eprintln!("{line}"),
    path: None,
    env,
    checkout: root.to_string_lossy().into_owned(),
    poll: None,
    notice_seconds: None,
  };
  let turn = take_turn_moving(&ask, stop, race);

  if !turn.had() {
    return TimedRun {
      code: i32::from(NOT_RUN_EXIT_CODE),
      signal: None,
      output: fill_shown(&SUITE.check.no_turn, &[("words", &turn.words())]),
      waited_seconds: turn.waited_seconds(),
      ran_seconds: 0.0,
      stopped: stop.raised(),
      machine: None,
    };
  }

  let mut handed = own;

  handed.extend(turn.held_variable().map(|(name, value)| (name.to_owned(), value)));
  handed.extend(scratch::test_variables(&ask.env));

  let timing = TimeReport::of(&ask.env, &dir, &step.step.command);
  let command = timing.as_ref().map_or(step.step.command.as_slice(), TimeReport::command);
  let heard = step.step.heard.as_deref();
  let mut done = run_fenced(&step.name, command, &dir, &handed, Some(Silence::at(root)), stop, heard);

  if let Some(timing) = timing {
    timing.keep(turn.peak_bytes());
  }

  done.waited_seconds += turn.waited_seconds();
  done
}

/// Where a call's log goes unless it is named: one file per run under the data root's `testbed/`, named by the
/// checkout's folder and its path, so two checkouts of one folder name never share a log, and by when the run
/// started and its process, so a later run never writes over the log an earlier one named.
pub fn default_log(data_root: &Path, root: &Path, started_ms: i64) -> PathBuf {
  let (folder, hash) = checkout_names(root);

  logs_dir(data_root).join(format!(
    "check-{folder}-{hash}-{}-{}.log",
    run_stamp(started_ms),
    std::process::id()
  ))
}

/// What a file kept for one checkout under the data root is named by: the checkout's folder name and the
/// first characters of its path's hash, so two checkouts of one folder name never share one.
pub fn checkout_names(root: &Path) -> (String, String) {
  let folder = root
    .file_name()
    .map_or_else(|| "root".to_owned(), |name| name.to_string_lossy().into_owned());
  let hash = format!("{:x}", Sha256::digest(root.to_string_lossy().as_bytes()));

  (folder, hash[..8].to_owned())
}

/// Where a change check over several checkouts keeps its one log unless it is named: under the data root's
/// `testbed/`, named by the set's checkouts in their order, so another set never shares it, and by when the
/// run started and its process, so a later run never writes over it.
pub fn default_set_log(data_root: &Path, roots: &[PathBuf], started_ms: i64) -> PathBuf {
  let joined = roots
    .iter()
    .map(|root| root.to_string_lossy().into_owned())
    .collect::<Vec<_>>()
    .join("\n");
  let hash = format!("{:x}", Sha256::digest(joined.as_bytes()));

  let stamp = format!("{}-{}", run_stamp(started_ms), std::process::id());

  logs_dir(data_root).join(fill_shown(&SUITE.check.set_log, &[("hash", &&hash[..8]), ("stamp", &stamp)]))
}
