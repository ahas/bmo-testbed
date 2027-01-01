//! What one language answers to run in the testbed (docs/testbed.md, 「Languages」). Each language is a
//! module of its own here, a member of [`Language`], named once in [`LANGUAGES`]; the run, its result and
//! the harness guard all ask that list.

use crate::missing::missing_lines;
use crate::policy::measures::MEASURES;
use crate::queue::now_ms;
use crate::turn::Env;
use crate::witness::LongSeen;
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use regex::Regex;

mod browser;
mod bun;
mod cargo;
mod node;

pub use browser::Browser;
pub use bun::Bun;
pub use cargo::{
  Cargo, built_as as cargo_built_as, compile_only as cargo_compile_only, compiles as cargo_compiles,
  named_component as cargo_named_component, placeable as cargo_placeable,
};
pub use node::{Node, ScriptCall, package_script as node_package_script};

/// A front-end command that takes gigabytes: one that checks types, or one that builds what a browser loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontEnd {
  TypeCheck,
  Build,
}

/// What a run's output adds up to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
  pub pass: u64,
  pub fail: u64,
  pub skip: u64,
}

/// A command as it runs holding the machine alone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Widened {
  pub command: Vec<String>,
  /// Laid over the caller's environment for the command.
  pub env: BTreeMap<String, String>,
}

/// The test files a command names, each as the command writes it, and how many of them run at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedTests {
  pub files: Vec<String>,
  pub at_once: AtOnce,
}

/// How many of a command's test files run side by side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtOnce {
  One,
  /// Side by side, the number left to the testbed or the runner.
  Unnamed,
  Named(usize),
}

/// One test file as a runner's time report holds it: its path from the folder the run stands in, and its
/// seconds where the run says how long the whole file takes; none for a file that failed or ran no test.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportedFile {
  pub file: String,
  pub seconds: Option<f64>,
}

/// What a line of a runner's output says of one test while the tests run (docs/suite.md, 「How long a unit
/// and a test may run」).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestProgress {
  /// The test, by its name, is still running and has run for at least these seconds.
  Running { test: String, seconds: u64 },
  /// The test, by its name, has its result, with its seconds where the line says them.
  Ended { test: String, seconds: Option<u64> },
}

/// The long tests read off one stream of a run's output as its lines come.
#[derive(Default)]
pub struct TestClock {
  running: HashMap<String, Instant>,
}

impl TestClock {
  /// Every test still open as its stream ends, ended there: a test whose command was ended says no result.
  pub fn left(&mut self) -> Vec<LongSeen> {
    self
      .running
      .drain()
      .map(|(name, began)| LongSeen {
        name,
        seconds: i64::try_from(began.elapsed().as_secs()).unwrap_or(i64::MAX),
        since: None,
      })
      .collect()
  }

  /// What a line says of a long test: one still running past the runner's own mark, or one that ended past
  /// the policy's seconds, timed from when it was first heard of where its result line says no time.
  pub fn read(&mut self, line: &str) -> Option<LongSeen> {
    match LANGUAGES.iter().find_map(|language| language.test_progress(line))? {
      TestProgress::Running { test, seconds } => {
        let began = Instant::now().checked_sub(Duration::from_secs(seconds)).unwrap_or_else(Instant::now);
        let ran = i64::try_from(self.running.entry(test.clone()).or_insert(began).elapsed().as_secs())
          .unwrap_or(i64::MAX);

        Some(LongSeen {
          name: test,
          seconds: ran,
          since: Some(now_ms() - ran * 1000),
        })
      }
      TestProgress::Ended { test, seconds } => {
        let timed = self.running.remove(&test).map(|began| began.elapsed().as_secs());
        let seconds = i64::try_from(seconds.or(timed)?).ok()?;

        (timed.is_some() || seconds >= MEASURES.numbers.long_test_seconds).then_some(LongSeen {
          name: test,
          seconds,
          since: None,
        })
      }
    }
  }
}

/// One language the testbed runs.
pub trait Language: Sync {
  /// The name the result line shows and `--adapter` forces.
  fn name(&self) -> &'static str;
  /// Whether this language runs the command, read from its program's name and the words after it as the
  /// shell split them. Only a heavy command is claimed: a claimed one is refused outside the testbed and
  /// queued behind every run on the machine.
  fn claims(&self, program: &str, args: &[String]) -> bool;
  /// What the command is where it is a type check or a front-end build, read as `claims` reads it; none for any
  /// other command, and for a language that runs neither.
  fn front_end(&self, _program: &str, _args: &[String]) -> Option<FrontEnd> {
    None
  }
  /// Whether the command runs tests, read as `claims` reads it.
  fn is_test_run(&self, program: &str, args: &[String]) -> bool {
    self.claims(program, args) && self.front_end(program, args).is_none()
  }
  /// The command handed the machine's width through the runner's own handle; a number the command already
  /// names is left as it stands.
  fn widen(&self, command: &[String], width: usize) -> Widened;
  /// The runner's own summary lines in a log, summed over every block it printed; none where none stands
  /// in it.
  fn tally(&self, log: &str) -> Option<Tally>;
  /// What failed, as short lines out of the log, in the order written.
  fn failures(&self, log: &str) -> Vec<String>;
  /// The seconds its runner says its tests took, summed over every time it printed; none where none stands in
  /// the output, and for a language whose runner says none.
  fn test_seconds(&self, _output: &str) -> Option<f64> {
    None
  }
  /// Its own naming of a test file, as git's pathspecs; none for a language that runs no test files.
  fn test_naming(&self) -> &'static [&'static str] {
    &[]
  }
  /// The name of the configuration file its runner reads from the folder it starts in, which decides the
  /// folder its test files run from; none for a language whose runner reads none.
  fn configuration_file(&self) -> Option<&'static str> {
    None
  }
  /// The command that runs these test files, each a path from the folder it runs in, handed the caller's
  /// words, with no per-test limit of the runner's own standing; none for a language that runs no test files.
  fn test_command(&self, _files: &[String], _words: &[String]) -> Option<Vec<String>> {
    None
  }
  /// The command that runs these test files as a package's own script runs them, the runner left to order them as
  /// it does unasked.
  fn own_test_command(&self, files: &[String], words: &[String]) -> Option<Vec<String>> {
    self.test_command(files, words)
  }
  /// The words that hand its runner a per-test limit of `seconds`, laid after the caller's `words`; none where
  /// the runner takes no such limit or the caller's words already name one.
  fn per_test_limit(&self, _words: &[String], _seconds: u64) -> Vec<String> {
    Vec::new()
  }
  /// The environment variable its runner reads the words of a per-test limit from, which reaches every run
  /// under the process handed it; none where the runner reads none.
  fn limit_variable(&self) -> Option<&'static str> {
    None
  }
  /// Whether the command, run from `dir`, runs chosen tests of this language: test files it names, or a test
  /// run with words filtering its tests.
  fn narrows_tests(&self, _command: &[String], _dir: &Path) -> bool {
    false
  }
  /// The test files the command names, run from `dir`; none where the command is not this language's run of
  /// named files, or does not run each of them whole.
  fn named_tests(&self, _command: &[String], _dir: &Path) -> Option<NamedTests> {
    None
  }
  /// Whether the command runs every test of each file it reaches once and unmeasured by anything else, so a
  /// file's time under it is the file's own; false for a command that is not this language's test run.
  fn times_whole_files(&self, _command: &[String]) -> bool {
    false
  }
  /// The command with its runner writing a time report to `report`; none where it times no whole files, or the
  /// caller's words already choose what the runner reports.
  fn timed_command(&self, _command: &[String], _report: &Path) -> Option<Vec<String>> {
    None
  }
  /// The test files a time report holds; none for a report that does not read.
  fn reported_files(&self, _report: &str) -> Vec<ReportedFile> {
    Vec::new()
  }
  /// One line of its runner's output read as a test still running or a test ended; none for any other line,
  /// and for a language whose runner says neither.
  fn test_progress(&self, _line: &str) -> Option<TestProgress> {
    None
  }
  /// Whether a running process, by its program's path and its command's words, is its runner running tests
  /// already built; false for a language whose processes say so of none.
  fn runs_tests(&self, _program: &Path, _words: &[String]) -> bool {
    false
  }
  /// The test files its runner's output names as holding a failed test, each once and as the output writes
  /// it; none where the output holds a failure it gives no file, so that running only the files named would
  /// leave a failure out, and none for a language whose runner names no files.
  fn failed_files(&self, _output: &str) -> Vec<String> {
    Vec::new()
  }
  /// The tests the result its runner ends on names as failed, each once; none where no such result stands
  /// in the output, as where the run was ended before its runner could say, and for a language whose runner
  /// writes none.
  fn failed_tests(&self, _output: &str) -> Option<Vec<String>> {
    None
  }
  /// The words that run only these tests, each matched by its full name; none for a language whose runner
  /// takes no such words.
  fn exact_tests(&self, _tests: &[String]) -> Option<Vec<String>> {
    None
  }
  /// The command that runs a project's package script; none for a language that runs no scripts.
  fn script_command(&self, _script: &str) -> Option<Vec<String>> {
    None
  }
  /// The directory under the account's home where its runner stands, which a unit that runs its suites
  /// puts on `PATH`; none for a runner the system itself holds.
  fn home_tool_directory(&self) -> Option<&'static str> {
    None
  }
  /// The command that says which toolchain the machine runs it with, run in a checkout so a toolchain file
  /// the checkout carries is read; none for a language that brings no toolchain of its own.
  fn toolchain_command(&self) -> Option<&'static [&'static str]> {
    None
  }
  /// The files at the repository's root that every package of its workspace stands on, so a change to one
  /// reaches them all; none for a language with no package workspace.
  fn root_configuration(&self) -> &'static [&'static str] {
    &[]
  }
  /// The name of its lockfile, which beside a package manifest marks a folder as a project of its own; none
  /// for a language with no package workspace.
  fn lockfile(&self) -> Option<&'static str> {
    None
  }
  /// Every registry version of `package` the text of its lockfile locks, at any depth; none for a language with
  /// no lockfile, and for text that does not read.
  fn locked_versions(&self, _lockfile: &str, _package: &str) -> Vec<String> {
    Vec::new()
  }
  /// The names of the tracked files, in whatever folder they stand, that its package installs read, so a
  /// change to one calls for a checkout's setup to run again (docs/checks.md, 「The checkout's setup」); none
  /// for a language that installs no packages.
  fn install_inputs(&self) -> &'static [&'static str] {
    &[]
  }
  /// The command that installs a project's packages exactly as its lockfile holds them, run in the project's
  /// folder; none for a language that installs no packages.
  fn install_command(&self) -> Option<&'static [&'static str]> {
    None
  }
}

/// The variables that hand every runner reading one a per-test limit of `seconds`, laid over `env`, whose own
/// words stand before the limit; a variable already naming a limit, or not reading as shell words, is left.
pub fn limit_variables(env: &Env, seconds: u64) -> Vec<(String, String)> {
  LANGUAGES
    .iter()
    .filter_map(|language| {
      let name = language.limit_variable()?;
      let own = env.get(name).map_or("", String::as_str);
      let limit = language.per_test_limit(&shlex::split(own)?, seconds);
      let words: Vec<&str> = std::iter::once(own)
        .chain(limit.iter().map(String::as_str))
        .filter(|one| !one.is_empty())
        .collect();

      (!limit.is_empty()).then(|| (name.to_owned(), words.join(" ")))
    })
    .collect()
}

/// Whether the words already name a flag, alone or with its value after `=`.
pub fn names_flag(words: &[String], flag: &str) -> bool {
  words.iter().any(|word| word == flag || word.starts_with(&format!("{flag}=")))
}

/// The folder a test file runs from, as a path from the repository's root: the nearest folder at or above
/// the file, inside the root, that holds the language's own configuration file; the root itself, an empty
/// path, where none does, where the language reads none, or where the file's path leaves the root.
pub fn run_folder(language: &dyn Language, root: &Path, file: &str) -> PathBuf {
  let file = Path::new(file);
  let inside = file.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir));

  language
    .configuration_file()
    .filter(|_| inside)
    .and_then(|name| file.ancestors().skip(1).find(|folder| root.join(folder).join(name).is_file()))
    .map_or_else(PathBuf::new, Path::to_path_buf)
}

/// Every language there is, in the order of their names.
pub const LANGUAGES: [&dyn Language; 4] = [&Browser, &Bun, &Cargo, &Node];

/// A command no language claims, started through the testbed by hand: run as it stands, read by its exit
/// code, with the last lines of its output standing for what failed.
pub struct Plain;

// How many of a log's last lines stand for what failed where no language named anything.
const PLAIN_LINES: usize = 40;

impl Language for Plain {
  fn name(&self) -> &'static str {
    "plain"
  }

  fn claims(&self, _: &str, _: &[String]) -> bool {
    false
  }

  fn widen(&self, command: &[String], _: usize) -> Widened {
    Widened {
      command: command.to_vec(),
      env: BTreeMap::new(),
    }
  }

  fn tally(&self, _: &str) -> Option<Tally> {
    None
  }

  fn failures(&self, log: &str) -> Vec<String> {
    let lines: Vec<&str> = log.trim_end().split('\n').collect();

    lines[lines.len().saturating_sub(PLAIN_LINES)..]
      .iter()
      .map(|line| (*line).to_owned())
      .collect()
  }
}

/// The plain language.
pub const PLAIN: &dyn Language = &Plain;

/// A command's program by its name, and the words after it, past leading assignments and `env`.
pub fn program_words(command: &[String]) -> Option<(String, Vec<String>)> {
  let base = |word: &str| {
    Path::new(word)
      .file_name()
      .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
  };
  let assignment = |word: &str| {
    word.split_once('=').is_some_and(|(name, _)| {
      let mut chars = name.chars();

      chars.next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|one| one.is_ascii_alphanumeric() || one == '_')
    })
  };
  let at = command.iter().position(|word| !assignment(word) && base(word) != "env")?;

  Some((base(&command[at]), command[at + 1..].to_vec()))
}

/// What a command is where one of the languages reads it as a type check or a front-end build.
pub fn front_end_of(languages: &[&dyn Language], command: &[String]) -> Option<FrontEnd> {
  let (program, args) = program_words(command)?;

  languages.iter().find_map(|one| one.front_end(&program, &args))
}

/// Whether one of the languages reads the command as a test run.
pub fn test_run_of(languages: &[&dyn Language], command: &[String]) -> bool {
  program_words(command)
    .is_some_and(|(program, args)| languages.iter().any(|one| one.is_test_run(&program, &args)))
}

/// The test files a command names, as the first language that reads it so.
pub fn named_tests_of(languages: &[&dyn Language], command: &[String], dir: &Path) -> Option<NamedTests> {
  languages.iter().find_map(|one| one.named_tests(command, dir))
}

/// The command writing its time report to `report`, with the language that reads the report.
pub fn timed_command_of(
  languages: &[&'static dyn Language],
  command: &[String],
  report: &Path,
) -> Option<(&'static dyn Language, Vec<String>)> {
  languages.iter().find_map(|one| Some((*one, one.timed_command(command, report)?)))
}

/// The language a command is run by: the one named, else the first that claims it, else the plain one. A
/// name no language answers to is refused with the names there are.
pub fn language_for(
  languages: &[&'static dyn Language],
  command: &[String],
  named: Option<&str>,
) -> Result<&'static dyn Language, Vec<&'static str>> {
  let all = || languages.iter().copied().chain(std::iter::once(PLAIN));

  if let Some(named) = named {
    return all()
      .find(|one| one.name() == named)
      .ok_or_else(|| all().map(|one| one.name()).collect());
  }

  Ok(program_words(command).map_or(PLAIN, |(program, args)| {
    languages.iter().copied().find(|one| one.claims(&program, &args)).unwrap_or(PLAIN)
  }))
}

/// What a log adds up to, read by every language at once: a package script's run prints whatever its
/// runners print, Cargo's results beside bun's, so no one language's reading is the whole of it. None
/// where no language found a summary.
pub fn tally_of_log(languages: &[&dyn Language], log: &str) -> Option<Tally> {
  languages.iter().filter_map(|one| one.tally(log)).reduce(|sum, one| Tally {
    pass: sum.pass + one.pass,
    fail: sum.fail + one.fail,
    skip: sum.skip + one.skip,
  })
}

/// What failed: the lines naming a missing command first, then what every language read, each line once.
pub fn failures_of_log(languages: &[&dyn Language], log: &str) -> Vec<String> {
  let mut seen = missing_lines(log);

  for line in languages.iter().flat_map(|one| one.failures(log)) {
    if !seen.contains(&line) {
      seen.push(line);
    }
  }

  seen
}

/// Whether an option of the command's own already names a value, in either of its two spellings.
pub(crate) fn names_option(command: &[String], names: &[&str]) -> bool {
  command
    .iter()
    .any(|word| names.iter().any(|name| word == name || word.starts_with(&format!("{name}="))))
}

/// Every number a pattern's first group finds on a line of the log, summed; none where it finds none.
/// Thousands come with commas in some runners' summaries.
pub(crate) fn sum_of(log: &str, pattern: &Regex) -> Option<u64> {
  log.split('\n').fold(None, |sum, line| match pattern.captures(line) {
    Some(found) => Some(sum.unwrap_or(0) + found[1].replace(',', "").parse::<u64>().unwrap_or(0)),
    None => sum,
  })
}

/// A pattern of a language's own, compiled once.
pub(crate) fn pattern(text: &str) -> Regex {
  Regex::new(text).expect("a language's own pattern")
}
