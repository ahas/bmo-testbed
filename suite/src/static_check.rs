//! The static check that goes before every run of selected tests, and where such a run begins
//! (docs/checks.md, 「The static check」 and 「Which tests a change runs」). The change check and a
//! deployment's static check each ask here, so the two cannot check differently.

use std::collections::{BTreeSet, HashMap};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use bmo_testbed_core::declaration::{self, Refusal, Repository, glob_matches};
use bmo_testbed_core::file_runs::TimeReport;
use bmo_testbed_core::languages::TestClock;
use bmo_testbed_core::memory::{MachineHands, MemoryLimits, RunEnd, run_in_turn};
use bmo_testbed_core::missing::{
  machine_name, missing_line, missing_lines, not_read_lines, push_line, unstarted_line,
};
use bmo_testbed_core::policy::deploy_steps::DeployStep;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::measures::MEASURES;
use bmo_testbed_core::policy::static_check::STATIC_CHECK;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::short_run::Invocation;
use bmo_testbed_core::silence::{Output, Silence, Watch};
use bmo_testbed_core::step_fence::{StepFence, Stepped, over_ceiling_line, start_in};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  Lane, NOT_RUN_EXIT_CODE, Race, TURN_TIMES_VARIABLE, TestbedTurn, process_env, read_turn_times,
  times_words,
};
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;
use bmo_testbed_core::witness::{LongSeen, Progress, marker_of};

use crate::cargo::cargo_verb_line;
use crate::crates::{CrateDeclaration, missing_programs, workspace_crates};
use crate::own_binary::testbed_line;
use crate::project_build::step_environment;
use crate::quick::empty_line;
use crate::selection::{ChangedPaths, Layout, changed_paths, reach, reached_crates};

/// One command of the check, run in a directory of the tree being checked, with `env` over the caller's: in
/// the lane it names, run again after an out-of-memory kill where it asks to be, or at once where it names
/// none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckStep {
  pub id: String,
  pub dir: PathBuf,
  pub command: Vec<String>,
  pub env: Vec<(String, String)>,
  pub lane: Option<Lane>,
  /// Whether running the command means running some of the tree: compiling, linting, building or testing. A
  /// check over several checkouts runs every step that reads the tree alone before any step that runs part of
  /// it, so a reading fault ends the set before a build starts (`docs/checks.md`, 「The change check over
  /// several checkouts」). The step's own maker says which it is.
  pub heavy: bool,
  pub retry_out_of_memory: bool,
  /// Whether a step run where it stands, in no lane, is watched for silence and ended as hung where it
  /// writes nothing for the limit; a step in a lane always is.
  pub watched: bool,
  /// Why the step is not run, said in its one line; none where it runs.
  pub left_out: Option<LeftOut>,
  /// The programs the machine running it needs on its PATH; the step is not started where one is missing.
  pub programs: Vec<String>,
  /// Told the long tests the command's output names, while it runs.
  pub heard: Option<Arc<Progress>>,
}

/// Why a step is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
  /// It only repeats this step of the Cargo workspace check, which runs: counted as passed.
  Covered(DeployStep),
  /// The deployment's build runs it next.
  Built,
  /// No changed path matches its `when`.
  Unreached,
  /// No changed path marks a crate of the Cargo workspace.
  NoCrate,
}

impl CheckStep {
  // A step of the testbed's own at the root, run where it stands: the verbs it runs take their own turns.
  fn own(step: DeployStep, heavy: bool, command: Vec<String>) -> Self {
    Self {
      id: step.name().to_owned(),
      dir: PathBuf::from("."),
      command,
      env: Vec::new(),
      lane: None,
      heavy,
      retry_out_of_memory: false,
      watched: false,
      left_out: None,
      programs: Vec::new(),
      heard: None,
    }
  }

  /// Whether `done` is the step not run for want of a program it names or of an input the machine was not
  /// handed, which says nothing of the code.
  pub fn unprovided(&self, done: &TimedRun) -> bool {
    done.code == i32::from(NOT_RUN_EXIT_CODE)
      && (!self.programs.is_empty() && !missing_lines(&done.output).is_empty()
        || !not_read_lines(&done.output).is_empty())
  }

  /// A step the repository declares, its command one line run through `sh` in the directory it names. What it
  /// runs is the repository's own command, so its weight is the declaration's to say: a step is heavy unless
  /// it names no lane and says it reads the tree alone.
  pub fn declared(step: &declaration::CheckStep) -> Self {
    Self {
      id: step.id.clone(),
      dir: step.dir.clone().unwrap_or_else(|| PathBuf::from(".")),
      command: vec!["sh".to_owned(), "-c".to_owned(), step.command.clone()],
      env: Vec::new(),
      lane: step.lane,
      heavy: step.lane.is_some() || !step.reads_only,
      retry_out_of_memory: step.retry_out_of_memory,
      watched: false,
      left_out: None,
      programs: step.programs.clone(),
      heard: None,
    }
  }
}

/// The quick checks the repository enables, read in about a second, by the running `bmo-testbed`'s `check
/// quick`. They run none of the tree, so they are the first steps of a check over several checkouts.
pub fn quick_check() -> CheckStep {
  CheckStep::own(DeployStep::Quick, false, testbed_line(&["check", "quick"]))
}

/// The quick checks with the language check among them, declared or not.
pub fn quick_check_with_language() -> CheckStep {
  CheckStep::own(DeployStep::Quick, false, testbed_line(&["check", "quick", "--language"]))
}

/// The packages of a Cargo workspace its formatting and lints judge, the repository's own and none of a
/// sibling repository's, and the targets of theirs the lints and type checks compile (docs/checks.md,
/// 「The static check」).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnPackages {
  /// The members inside the root, by name, where a member stands outside it; none where the whole workspace is
  /// judged: every member stands inside the root, or Cargo cannot read the workspace.
  pub named: Option<Vec<String>>,
  /// Cargo's words naming the targets.
  pub targets: Vec<String>,
}

// Every target Cargo knows, which builds a library or binary as a test even where it declares it has none.
const ALL_TARGETS: &str = "--all-targets";

impl OwnPackages {
  /// The packages of the workspace at `root`, as Cargo reads its members.
  pub fn of(root: &Path) -> Self {
    workspace_crates(root).map_or_else(
      |_| Self {
        named: None,
        targets: vec![ALL_TARGETS.to_owned()],
      },
      |crates| Self::among(&crates),
    )
  }

  /// The packages among a workspace's crates, a crate outside the root named by its whole path.
  pub fn among(crates: &[CrateDeclaration]) -> Self {
    let own: Vec<&CrateDeclaration> =
      crates.iter().filter(|one| !Path::new(&one.dir).is_absolute()).collect();

    Self {
      named: (own.len() < crates.len()).then(|| own.iter().map(|one| one.name.clone()).collect()),
      targets: target_words(&own),
    }
  }

  // Cargo's words selecting them, `whole` the words for the whole workspace.
  pub fn args(&self, whole: &[&str]) -> Vec<String> {
    match &self.named {
      None => whole.iter().map(|&word| word.to_owned()).collect(),
      Some(names) => names.iter().flat_map(|name| ["-p".to_owned(), name.clone()]).collect(),
    }
  }

  /// Whether there is anything of the repository's own to judge.
  pub fn any(&self) -> bool {
    self.named.as_ref().is_none_or(|names| !names.is_empty())
  }
}

// The words naming every target of the packages, a bench by its name: `--benches` and `--all-targets` also
// build each library and binary as a test, one declaring `test = false` included. Naming a bench that requires
// features is an error where they are off, so such a workspace keeps `--all-targets`.
fn target_words(own: &[&CrateDeclaration]) -> Vec<String> {
  let benches = || own.iter().flat_map(|one| &one.benches);

  if benches().any(|one| one.requires_features) {
    return vec![ALL_TARGETS.to_owned()];
  }

  // `--lib` is an error where no package selected has a library.
  let library = own.iter().any(|one| one.library).then_some("--lib");
  let named: BTreeSet<&str> = benches().map(|one| one.name.as_str()).collect();

  library
    .into_iter()
    .chain(["--bins", "--tests", "--examples"])
    .chain(named.into_iter().flat_map(|name| ["--bench", name]))
    .map(str::to_owned)
    .collect()
}

/// The formatting of the repository's own packages, through the Cargo verb, which runs it at once since it
/// compiles nothing, on the toolchain the declaration names for it where it names one. No path dependency is
/// followed, so a sibling repository's files are never read. It runs none of the tree, so it is a reading step.
pub fn cargo_format(own: &OwnPackages, toolchain: Option<&str>) -> CheckStep {
  let args: Vec<String> = toolchain
    .map(|name| format!("+{name}"))
    .into_iter()
    .chain(["fmt", "--check"].into_iter().map(str::to_owned))
    .chain(own.args(&[]))
    .collect();

  CheckStep::own(DeployStep::CargoFormat, false, cargo_verb_line(&args))
}

/// The lints of the repository's own packages, which check every crate as they lint it, through the Cargo
/// verb, which runs them in the wide lane and again after an out-of-memory kill. A path dependency is
/// compiled as a dependency, and its warnings are never denied. The step itself is watched for silence, so
/// a verb that stops writing, its turn's notices included, is ended as hung rather than left to a bare code.
pub fn cargo_lint(own: &OwnPackages) -> CheckStep {
  let args: Vec<String> = std::iter::once("clippy".to_owned())
    .chain(own.args(&["--workspace"]))
    .chain(own.targets.iter().cloned())
    .chain(["--locked", "--", "-D", "warnings"].into_iter().map(str::to_owned))
    .collect();

  CheckStep {
    watched: true,
    ..CheckStep::own(DeployStep::CargoLint, true, cargo_verb_line(&args))
  }
}

// The words of a Cargo formatting check the workspace's formatting covers, `--check` among them and needed
// before `--` or alone after it. They mirror what `cargo_format` judges, so the two change together.
const FORMAT_COVERS: [&str; 4] = ["--check", "--all", "-q", "--quiet"];

// The words of a Cargo lint or type check the workspace's lints cover. They mirror what `cargo_lint` judges:
// `--all-targets` adds to the targets it names only test builds of targets declaring they have no tests.
const LINT_COVERS: [&str; 8] = [
  "--all",
  "--workspace",
  "--all-targets",
  "--locked",
  "--offline",
  "--frozen",
  "-q",
  "--quiet",
];

// The lint words after `--` the workspace's lints cover: every warning denied.
const DENIED_WARNINGS: [&[&str]; 2] = [&["-D", "warnings"], &["-Dwarnings"]];

/// The Cargo workspace check's own step a declared step only repeats: a Cargo command at the root, split the
/// way the shell splits it, checking the formatting, the lints or the types with no word the workspace check
/// does not already judge (docs/checks.md, 「The static check」). None where the step judges anything more,
/// and then it runs as declared.
pub fn covered_by(step: &declaration::CheckStep) -> Option<DeployStep> {
  let at_root = step
    .dir
    .as_deref()
    .is_none_or(|dir| dir.components().all(|part| part == Component::CurDir));
  let words = shlex::split(&step.command).filter(|_| at_root)?;
  let words: Vec<&str> = words.iter().map(String::as_str).collect();
  let (subcommand, rest) = match words.as_slice() {
    ["cargo", subcommand, rest @ ..] | ["bmo-testbed", "cargo", subcommand, rest @ ..] => {
      (*subcommand, rest)
    }
    _ => return None,
  };
  let (args, after) = match rest.iter().position(|&word| word == "--") {
    Some(at) => (&rest[..at], Some(&rest[at + 1..])),
    None => (rest, None),
  };
  let only = |allowed: &[&str]| args.iter().all(|word| allowed.contains(word));

  match (subcommand, after) {
    ("fmt", None) if args.contains(&"--check") && only(&FORMAT_COVERS) => Some(DeployStep::CargoFormat),
    ("fmt", Some(["--check"])) if only(&FORMAT_COVERS) => Some(DeployStep::CargoFormat),
    ("clippy", Some(lints)) if DENIED_WARNINGS.contains(&lints) && only(&LINT_COVERS) => {
      Some(DeployStep::CargoLint)
    }
    ("clippy" | "check", None) if only(&LINT_COVERS) => Some(DeployStep::CargoLint),
    _ => None,
  }
}

// What a change from `since` changed; none where every path is reached: a run with no range, or a range the
// checkout cannot read.
fn changed_since(root: &Path, since: Option<&str>) -> Option<Vec<String>> {
  match since {
    Some(since) => match changed_paths(root, since) {
      Ok(ChangedPaths::Paths(paths)) => Some(paths),
      _ => None,
    },
    None => None,
  }
}

/// Whether a change of `changed` marks any crate of the Cargo workspace. A checkout with no workspace marks
/// none; every path changed, and a workspace that cannot be read, mark them all.
pub fn cargo_selected(repo: &Repository, changed: Option<&[String]>) -> bool {
  if !repo.root.join("Cargo.toml").exists() {
    return false;
  }

  let Some(changed) = changed else { return true };

  match workspace_crates(&repo.root) {
    Ok(crates) => {
      let layout = Layout::of_parts(repo, crates);
      let reach = reach(&repo.root, &layout, changed);

      reach.unknown.is_some() || !reached_crates(&layout, &reach).is_empty()
    }
    Err(_) => true,
  }
}

/// Whether a declared step's `when` globs reach a change of `changed`: a step declaring none is reached by
/// every change, and every path changed reaches every step.
pub fn step_reached(step: &declaration::CheckStep, changed: Option<&[String]>) -> bool {
  let (Some(when), Some(changed)) = (&step.when, changed) else { return true };

  when.iter().any(|glob| changed.iter().any(|path| glob_matches(glob, path)))
}

// Every step of the check for a change of `changed`, one left out saying why: the quick checks, the declared
// steps, then the Cargo workspace's formatting and lints, each owed where a second set of paths, where one is
// named, reaches it too.
fn every_step(repo: &Repository, changed: Option<&[String]>, within: Option<&[String]>) -> Vec<CheckStep> {
  let check = &repo.declaration.check;
  let own = repo
    .root
    .join("Cargo.toml")
    .exists()
    .then(|| OwnPackages::of(&repo.root))
    .filter(OwnPackages::any);
  let selected = own.is_some() && cargo_selected(repo, changed) && cargo_selected(repo, within);
  let owed = !check.quick.is_empty() || repo.declaration.artifact.is_some() || empty_line::owed(&repo.root);
  let quick = owed.then(quick_check);
  let declared = check.steps.iter().map(|step| {
    let reached = step_reached(step, changed) && step_reached(step, within);
    let covered = covered_by(step).filter(|_| selected).map(LeftOut::Covered);

    CheckStep {
      left_out: if reached { covered } else { Some(LeftOut::Unreached) },
      ..CheckStep::declared(step)
    }
  });
  let mut steps: Vec<CheckStep> = quick.into_iter().chain(declared).collect();

  if let Some(own) = own {
    let toolchain = check.format_toolchain.as_deref();
    let left_out = (!selected).then_some(LeftOut::NoCrate);

    steps
      .extend([cargo_format(&own, toolchain), cargo_lint(&own)].map(|step| CheckStep { left_out, ..step }));
  }

  steps
}

/// The steps of a change from `since`: the repository's own, then the formatting and lints of the Cargo
/// workspace's own packages, each step not owed saying why it is left out (docs/checks.md, 「The static
/// check」).
pub fn check_steps(repo: &Repository, since: Option<&str>) -> Vec<CheckStep> {
  every_step(repo, changed_since(&repo.root, since).as_deref(), None)
}

/// The steps of `check_steps` in a deployment's gate: a declared step the deployment's build runs next, under
/// the same id in the same folder, is left out.
pub fn deploying_steps(repo: &Repository, since: Option<&str>) -> Vec<CheckStep> {
  let folder = |dir: &Option<PathBuf>| dir.clone().unwrap_or_else(|| PathBuf::from("."));
  let built = |step: &CheckStep| {
    repo.declaration.check.steps.iter().any(|declared| declared.id == step.id)
      && repo
        .declaration
        .build
        .steps
        .iter()
        .any(|build| build.id == step.id && folder(&build.dir) == step.dir)
  };

  check_steps(repo, since)
    .into_iter()
    .map(|step| match step.left_out {
      None if built(&step) => CheckStep {
        left_out: Some(LeftOut::Built),
        ..step
      },
      _ => step,
    })
    .collect()
}

/// The steps a change of `changed` owes, every path where none is named, of those a second set of paths reaches
/// too where one is: the change check asks here with the change it read, and lists no step it does not owe.
pub fn static_steps_within(
  repo: &Repository,
  changed: Option<&[String]>,
  within: Option<&[String]>,
) -> Vec<CheckStep> {
  let mut steps = every_step(repo, changed, within);

  steps.retain(|step| matches!(step.left_out, None | Some(LeftOut::Covered(_))));
  steps
}

/// What a command run with its waits read back came to.
#[derive(Clone, Debug, PartialEq)]
pub struct TimedRun {
  pub code: i32,
  /// The signal that ended the command, where one did; its code is then the one a caller ends on, 1.
  pub signal: Option<i32>,
  pub output: String,
  pub waited_seconds: f64,
  pub ran_seconds: f64,
  /// Whether a raised stop kept it from running or ended it, so it came to no result of its own.
  pub stopped: bool,
  /// The placed machine its last command ran on; none where that was this one.
  pub machine: Option<String>,
}

impl TimedRun {
  /// How it ended, as a line names it: the signal where one ended it, its exit code otherwise.
  pub fn end_words(&self) -> String {
    RunEnd {
      code: Some(self.code),
      signal: self.signal,
    }
    .words()
  }
}

/// A testbed's `step` verb run at the root, which takes the step's turn and watches its command itself, on
/// whichever machine has a seat for it first: its waits read back as the step's, ended once `stop` is raised.
pub fn spawn_step_apart(
  root: &Path,
  line: &[String],
  env: &[(String, String)],
  stop: &Stop,
  heard: Option<&Progress>,
) -> TimedRun {
  timed(|times| {
    output_of(
      line,
      root,
      env,
      times,
      None,
      Watched {
        silence: None,
        stop,
        heard,
      },
      None,
    )
  })
}

// A run of `run`, handed the file each heavy command under it writes its wait for the machine's turn into,
// answering how it ended and its output: the waits summed are the run's wait, the rest its run.
fn timed(run: impl FnOnce(&Path) -> Outcome) -> TimedRun {
  let times = std::env::temp_dir().join(format!(
    "bmo-testbed-timed-run-{}-{}.jsonl",
    std::process::id(),
    run_number()
  ));
  let started = Instant::now();
  let Outcome {
    end,
    output,
    stopped,
  } = run(&times);
  let seconds = started.elapsed().as_secs_f64();
  let turns = read_turn_times(&times);
  let waited = turns.iter().map(|one| one.waited_seconds).sum::<f64>().min(seconds);
  // A run lost with its connection ran again, so the last line says where it came to its end.
  let machine = turns.into_iter().next_back().and_then(|one| one.machine);

  let _ = std::fs::remove_file(&times);

  TimedRun {
    code: i32::from(end.exit_code()),
    signal: end.signal,
    output,
    waited_seconds: waited,
    ran_seconds: seconds - waited,
    stopped,
    machine,
  }
}

// How one command of a timed run came out.
struct Outcome {
  end: RunEnd,
  output: String,
  stopped: bool,
}

// What a command is ended by before its own end: a silence it is watched for, where it is, and a raised stop.
#[derive(Clone, Copy)]
struct Watched<'a> {
  silence: Option<Silence>,
  stop: &'a Stop,
  // Told the long tests the output names while the command runs.
  heard: Option<&'a Progress>,
}

// One of a running command's output files, read on as it grows.
struct Tail {
  path: PathBuf,
  at: u64,
  partial: Vec<u8>,
  clock: TestClock,
  // The tests a testbed under the command told as still running.
  told: HashMap<String, LongSeen>,
}

impl Tail {
  fn of(path: &Path) -> Self {
    Self {
      path: path.to_path_buf(),
      at: 0,
      partial: Vec::new(),
      clock: TestClock::default(),
      told: HashMap::new(),
    }
  }

  // The tests still open once the command has ended, ended there.
  fn close(&mut self, heard: &Progress) {
    let now = now_ms();
    let told = self.told.drain().map(|(_, test)| LongSeen {
      seconds: test.seconds_at(now),
      since: None,
      ..test
    });

    self.clock.left().into_iter().chain(told).for_each(|test| heard.long(test));
  }

  // Every whole line written since the last read, each long test it names handed on: a test named by a line
  // of the output, or by the line a testbed under the command tells its caller on.
  fn read(&mut self, heard: &Progress) {
    let Ok(mut file) = std::fs::File::open(&self.path) else { return };

    if file.seek(SeekFrom::Start(self.at)).is_err() {
      return;
    }

    self.at += file.read_to_end(&mut self.partial).unwrap_or(0) as u64;

    while let Some(end) = self.partial.iter().position(|byte| *byte == b'\n') {
      let line = String::from_utf8_lossy(&self.partial[..end]).into_owned();

      self.partial.drain(..=end);

      match marker_of(&line) {
        Some(marked) => {
          for test in marked.long_tests {
            if test.since.is_some() {
              self.told.insert(test.name.clone(), test.clone());
            } else {
              self.told.remove(&test.name);
            }

            heard.long(test);
          }
        }
        None => {
          if let Some(test) = self.clock.read(&line) {
            heard.long(test);
          }
        }
      }
    }
  }
}

// What `wait` answers, the files read for `heard` as they grow and once more after it has answered.
fn tailed<T>(files: [&Path; 2], heard: Option<&Progress>, wait: impl FnOnce() -> T) -> T {
  let Some(heard) = heard else { return wait() };
  let every = Duration::from_millis(MEASURES.numbers.heard_poll_ms);
  let (ended, ending) = mpsc::channel::<()>();

  std::thread::scope(|scope| {
    scope.spawn(move || {
      let mut tails = files.map(Tail::of);

      loop {
        let over = !matches!(ending.recv_timeout(every), Err(RecvTimeoutError::Timeout));

        tails.iter_mut().for_each(|tail| tail.read(heard));

        if over {
          tails.iter_mut().for_each(|tail| tail.close(heard));
          break;
        }
      }
    });

    let waited = wait();

    drop(ended);
    waited
  })
}

// A command started with its output taken, `times` the file its heavy commands write their waits into, and
// ended as hung where it is watched for `silence` and writes nothing for it; born inside `fence` where one is
// handed, and said on standard error where it could not move into it. A raised `stop` keeps it from starting,
// or ends it with everything under it.
fn output_of(
  command: &[String],
  cwd: &Path,
  env: &[(String, String)],
  times: &Path,
  held: Option<(&'static str, String)>,
  watched: Watched<'_>,
  step: Option<Stepped<'_>>,
) -> Outcome {
  let Watched {
    silence,
    stop,
    heard,
  } = watched;

  if stop.raised() {
    return Outcome {
      end: RunEnd {
        code: Some(i32::from(NOT_RUN_EXIT_CODE)),
        signal: None,
      },
      output: String::new(),
      stopped: true,
    };
  }

  // The output goes to files of the run's own and never a pipe: a process the command leaves running keeps
  // a pipe open, and a reader of it would wait for that process long after the command ended.
  let said = times.with_extension("out");
  let failed = times.with_extension("err");
  let taken_files = if silence.is_some() { vec![said.clone(), failed.clone()] } else { Vec::new() };
  let watch = Watch::new(Output::Taken(taken_files), silence.unwrap_or_default()).stopped_by(stop);
  let done = std::fs::File::create(&said)
    .and_then(|out| Ok((out, std::fs::File::create(&failed)?)))
    .and_then(|(out, errors)| {
      let mut started = Command::new(&command[0]);

      started
        .args(&command[1..])
        .current_dir(cwd)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .envs(held)
        .envs(watch.variable())
        .env(TURN_TIMES_VARIABLE, times)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(errors);

      start_in(&mut started, step)
    })
    .map(|mut child| tailed([&said, &failed], heard, || watch.wait(&mut child, &command.join(" "))));
  let taken = |path: &Path| String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned();
  let mut output = format!("{}{}", taken(&said), taken(&failed));

  // The lines a testbed under the command told its caller on are no part of what the command said.
  if heard.is_some() {
    output = output.split_inclusive('\n').filter(|line| marker_of(line).is_none()).collect();
  }

  let _ = std::fs::remove_file(&said);
  let _ = std::fs::remove_file(&failed);

  if let Some(hung) = done.as_ref().ok().and_then(|waited| waited.hung.as_ref()) {
    output.push_str(hung);
    output.push('\n');
  }

  match done {
    Ok(waited) => {
      let end = RunEnd::from(&waited);

      if !waited.stopped
        && let Some(line) = missing_line(end.code, &output, &machine_name())
      {
        push_line(&mut output, &line);
      }

      Outcome {
        end,
        output,
        stopped: waited.stopped,
      }
    }
    Err(why) => {
      let mut said = why.to_string();

      if let Some(line) = unstarted_line(&command[0], &why, cwd, &machine_name()) {
        push_line(&mut said, &line);
      }

      Outcome {
        end: RunEnd {
          code: Some(127),
          signal: None,
        },
        output: said,
        stopped: false,
      }
    }
  }
}

/// A command run to its end where it stands with its output taken, ended as hung where it is watched for
/// `silence` and writes nothing for it, each heavy command under it writing its wait for the machine's turn
/// into a file of the run's own.
pub fn run_timed(
  command: &[String],
  cwd: &Path,
  env: &[(String, String)],
  silence: Option<Silence>,
) -> TimedRun {
  let stop = Stop::default();

  timed(|times| {
    output_of(
      command,
      cwd,
      env,
      times,
      None,
      Watched {
        silence,
        stop: &stop,
        heard: None,
      },
      None,
    )
  })
}

/// A step's command run as `run_timed` runs it, in a fence of its own (docs/checks.md, 「The static check」),
/// `name` naming the step in what is said of its fence: where its own ceiling was reached, a line under its
/// output says so; where no fence could be had, a line on standard error says why and it runs where it stands.
pub fn run_fenced(
  name: &str,
  command: &[String],
  cwd: &Path,
  env: &[(String, String)],
  silence: Option<Silence>,
  stop: &Stop,
  heard: Option<&Progress>,
) -> TimedRun {
  let fence = StepFence::open_for(name);
  let mut done = timed(|times| {
    let step = Stepped {
      name,
      fence: fence.as_ref(),
    };

    output_of(
      command,
      cwd,
      env,
      times,
      None,
      Watched {
        silence,
        stop,
        heard,
      },
      Some(step),
    )
  });

  if done.code != 0
    && !done.stopped
    && let Some(line) = fence.as_ref().and_then(|fence| over_ceiling_line(fence, name, &done.end_words()))
  {
    if !(done.output.is_empty() || done.output.ends_with('\n')) {
      done.output.push('\n');
    }

    done.output.push_str(&line);
    done.output.push('\n');
  }

  done
}

// What a step comes to on a machine lacking programs it names: not run, a line for each.
fn unstarted_for_want(step: &str, absent: &[String]) -> TimedRun {
  let machine = machine_name();
  let mut output = String::new();

  for program in absent {
    let said = fill_marks(&STATIC_CHECK.unprovided_said, &[("program", program), ("name", step)]);

    push_line(&mut output, &fill_marks(&LANES.run.missing, &[("machine", &machine), ("said", &said)]));
  }

  TimedRun {
    code: i32::from(NOT_RUN_EXIT_CODE),
    signal: None,
    output,
    waited_seconds: 0.0,
    ran_seconds: 0.0,
    stopped: false,
    machine: None,
  }
}

/// What a step comes to where the declaration saying how it builds cannot be read: not run, with why.
pub(crate) fn unread_declaration(why: &Refusal) -> TimedRun {
  let mut output = String::new();

  push_line(&mut output, &why.0);

  TimedRun {
    code: i32::from(REFUSED_EXIT_CODE),
    signal: None,
    output,
    waited_seconds: 0.0,
    ran_seconds: 0.0,
    stopped: false,
    machine: None,
  }
}

// A name no two runs of this process share.
fn run_number() -> u64 {
  use std::sync::atomic::{AtomicU64, Ordering};

  static RUNS: AtomicU64 = AtomicU64::new(0);

  RUNS.fetch_add(1, Ordering::Relaxed)
}

/// One step done, as a caller writing down where its check stands is told it.
#[derive(Clone, Debug, PartialEq)]
pub struct StepDone {
  pub id: String,
  pub code: i32,
  pub waited_seconds: f64,
  pub ran_seconds: f64,
  /// The tests of it that ran long, the longest first.
  pub long_tests: Vec<LongSeen>,
}

/// A step as the check's lines name it.
pub fn step_words(step: &CheckStep) -> String {
  fill_marks(
    &STATIC_CHECK.step,
    &[
      ("name", &step.id),
      ("command", &step.command.join(" ")),
      ("dir", &step.dir.to_string_lossy()),
    ],
  )
}

/// The step a check's last line names, and that line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fell {
  pub step: String,
  pub line: String,
  /// Whether the step was not run for want of a program or an input, and no other step failed or missed its turn.
  pub unprovided: bool,
}

/// The steps in order, each one's output handed to `write` as it ends with how long it waited for the
/// machine's turn and how long it ran, each told to `told`; a step the Cargo workspace check covers is not
/// run, its one line handed to `write` and told as passed with no wait and no run. Every step runs to its
/// end, a failing one stopping none after it; the answer names the first that failed, else the first that did
/// not get its turn, else the first a program was missing for, and is none where every step passed.
pub fn run_static_check(
  root: &Path,
  steps: &[CheckStep],
  write: &mut dyn FnMut(&str),
  run: &dyn Fn(&Path, &CheckStep) -> TimedRun,
  told: &mut dyn FnMut(&StepDone),
) -> Option<Fell> {
  let said = &*STATIC_CHECK;
  let mut not_run: Option<Fell> = None;
  let mut failed: Option<Fell> = None;
  let mut unprovided: Option<Fell> = None;

  for step in steps {
    if let Some(why) = step.left_out {
      let line = match why {
        LeftOut::Covered(by) => {
          told(&StepDone {
            id: step.id.clone(),
            code: 0,
            waited_seconds: 0.0,
            ran_seconds: 0.0,
            long_tests: Vec::new(),
          });
          fill_marks(&said.left_out, &[("step", &step_words(step)), ("by", by.name())])
        }
        LeftOut::Built => fill_marks(&said.left_built, &[("name", &step.id)]),
        LeftOut::Unreached => fill_marks(&said.left_unreached, &[("name", &step.id)]),
        LeftOut::NoCrate => fill_marks(&said.left_no_crate, &[("name", &step.id)]),
      };

      write(&format!("{line}\n"));
      continue;
    }

    let heard = Progress::of_part(step.heard.as_ref());
    let heard_step = CheckStep {
      heard: Some(Arc::clone(&heard)),
      ..step.clone()
    };
    let started = Instant::now();
    let result = run(root, &heard_step);
    let seconds = started.elapsed().as_secs_f64();
    let waited = result.waited_seconds.min(seconds);

    told(&StepDone {
      id: step.id.clone(),
      code: result.code,
      waited_seconds: waited,
      ran_seconds: seconds - waited,
      long_tests: heard.long_tests(),
    });

    let newline = if result.output.is_empty() || result.output.ends_with('\n') { "" } else { "\n" };
    let end = result.end_words();
    let fell = |line: String, unprovided: bool| Fell {
      step: step.id.clone(),
      line,
      unprovided,
    };

    write(&format!(
      "{}\n{}{newline}",
      fill_marks(
        &said.ended,
        &[
          ("step", &step_words(step)),
          ("end", &end),
          ("times", &times_words(waited, seconds - waited))
        ],
      ),
      result.output
    ));

    if step.unprovided(&result) {
      unprovided.get_or_insert_with(|| {
        let unread = not_read_lines(&result.output).join("; ");
        let missing = missing_lines(&result.output).join("; ");
        let (words, why) =
          if unread.is_empty() { (&said.unprovided, missing) } else { (&said.unread, unread) };
        let marks = [("mark", &*said.not_run), ("step", &step_words(step)), ("missing", &why)];

        fell(fill_marks(words, &marks), true)
      });
    } else if result.code == i32::from(NOT_RUN_EXIT_CODE) {
      not_run.get_or_insert_with(|| {
        let marks = [("mark", &*said.not_run), ("step", &step_words(step))];

        fell(fill_marks(&said.not_had, &marks), false)
      });
    } else if result.code != 0 {
      failed.get_or_insert_with(|| {
        fell(fill_marks(&said.failed, &[("step", &step_words(step)), ("end", &end)]), false)
      });
    }
  }

  failed.or(not_run).or(unprovided)
}

/// A step run in the tree in a fence of its own, its heavy commands' waits read back as the step's wait:
/// where it stands, or in its lane's turn, watched for silence and run again after an out-of-memory kill
/// where it asks to be and its own fence's ceiling was not what it met.
pub fn spawn_step(root: &Path, step: &CheckStep) -> TimedRun {
  spawn_step_until(root, step, &Stop::default())
}

/// The step `spawn_step` runs, ended or left unrun once `stop` is raised, its wait for a turn given up.
pub fn spawn_step_until(root: &Path, step: &CheckStep, stop: &Stop) -> TimedRun {
  spawn_step_moving(root, step, stop, &Race::default())
}

/// The step `spawn_step_until` runs, a lane's turn asked under `race`: not run where it goes to the other side.
pub fn spawn_step_moving(root: &Path, step: &CheckStep, stop: &Stop, race: &Race) -> TimedRun {
  let absent = missing_programs(&step.programs);

  if !absent.is_empty() {
    return unstarted_for_want(&step.id, &absent);
  }

  let cwd = root.join(&step.dir);
  let env = match step_environment(&process_env(), root, &step.dir, &step.env) {
    Ok(env) => env,
    Err(why) => return unread_declaration(&why),
  };
  let Some(lane) = step.lane else {
    let silence = step.watched.then(|| Silence::at(root));

    let timing = TimeReport::of(&process_env(), &cwd, &step.command);
    let command = timing.as_ref().map_or(step.command.as_slice(), TimeReport::command);
    let done = run_fenced(&step.id, command, &cwd, &env, silence, stop, step.heard.as_deref());

    if let Some(timing) = timing {
      timing.keep(None);
    }

    return done;
  };
  let silence = Silence::at(root);
  let fence = StepFence::open_for(&step.id);
  let stepped = Stepped {
    name: &step.id,
    fence: fence.as_ref(),
  };

  timed(|times| {
    let mut output = String::new();
    let mut signal = None;
    let mut stopped = false;
    let mut start = |turn: &TestbedTurn| {
      let held = turn.held_variable();
      let watched = Watched {
        silence: Some(silence),
        stop,
        heard: step.heard.as_deref(),
      };
      let timing = TimeReport::of(&process_env(), &cwd, &step.command);
      let command = timing.as_ref().map_or(step.command.as_slice(), TimeReport::command);
      let done = output_of(command, &cwd, &env, times, held, watched, Some(stepped));

      if let Some(timing) = timing {
        timing.keep(turn.peak_bytes());
      }

      output.push_str(&done.output);
      signal = done.end.signal;
      stopped = done.stopped;
      done.end
    };
    let mut env = process_env();

    env.insert(TURN_TIMES_VARIABLE.to_owned(), times.to_string_lossy().into_owned());

    let limits = MemoryLimits {
      runs: if step.retry_out_of_memory { MemoryLimits::default().runs } else { 1 },
      ..MemoryLimits::default()
    };
    let mut hands =
      MachineHands::new(step.id.clone(), lane, root.to_string_lossy().into_owned(), env, &mut start);

    hands.invocation = Some(Invocation {
      words: step.command.clone(),
      dir: cwd.clone(),
      own_build: false,
      stands_built: None,
    });
    hands.command_fence = fence.as_ref();
    hands.stop = stop.clone();
    hands.race = race.clone();

    let code = run_in_turn(&mut hands, &limits, &mut || {});

    drop(hands);

    // The last run's signal is how the step ended where it failed; a passed step, or one not run, has none.
    let end = RunEnd {
      code: Some(i32::from(code)),
      signal: signal.filter(|_| code != 0 && code != NOT_RUN_EXIT_CODE),
    };

    Outcome {
      end,
      output,
      // A turn given up, or a further run not given, leaves the step without a result too.
      stopped: stopped || (code == NOT_RUN_EXIT_CODE && stop.raised()),
    }
  })
}
