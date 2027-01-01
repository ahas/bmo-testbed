//! bun's own test runner. One test file is a touched test a harness runs while it writes, light enough to run
//! where it stands; a run over several files, a directory or a name that may match many is a suite. A
//! browser file is the browser language's.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use jsonc_parser::ParseOptions;
use regex::Regex;
use serde_json::Value;

use super::{
  AtOnce, Language, NamedTests, ReportedFile, Tally, TestProgress, Widened, names_flag, names_option,
  pattern, program_words, sum_of,
};

pub struct Bun;

// The options of `bun test` that take a value as the next word.
const VALUED: [&str; 11] = [
  "-t",
  "--test-name-pattern",
  "--timeout",
  "--preload",
  "--rerun-each",
  "--seed",
  "--reporter",
  "--reporter-outfile",
  "--coverage-dir",
  "--max-concurrency",
  "--shard",
];

// The options under which a file's run is not the whole file once: they choose some of its tests, repeat or
// split them, slow them down, never end, or run from another folder.
const PARTIAL: [&str; 9] = [
  "--test-name-pattern",
  "--rerun-each",
  "--shard",
  "--coverage",
  "--watch",
  "--hot",
  "--only",
  "--changed",
  "--cwd",
];

// The words of a `bun test` after `test`; none for any other command.
fn test_words(command: &[String]) -> Option<Vec<String>> {
  let (program, mut args) = program_words(command)?;

  (program == "bun" && args.first().map(String::as_str) == Some("test")).then(|| args.split_off(1))
}

// bun reads `-t` with its value joined to it too.
fn partial(words: &[String]) -> bool {
  names_option(words, &PARTIAL) || words.iter().any(|word| word.starts_with("-t"))
}

/// The paths a `bun test` names, past its options and their values.
pub(crate) fn test_paths(args: &[String]) -> Vec<&String> {
  let mut paths = vec![];
  let mut at = 0;

  while at < args.len() {
    if VALUED.contains(&args[at].as_str()) {
      at += 2;
      continue;
    }

    if !args[at].starts_with('-') {
      paths.push(&args[at]);
    }

    at += 1;
  }

  paths
}

static TEST_FILE: LazyLock<Regex> = LazyLock::new(|| pattern(r"[._](test|spec)\.[cm]?[jt]sx?$"));
static BROWSER_PATH: LazyLock<Regex> = LazyLock::new(|| pattern(r"(^|/)browser/"));
static PASS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*([\d,]+) pass$"));
static FAIL: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*([\d,]+) fail$"));
static SKIP: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*([\d,]+) (?:skip|todo)$"));
static TOOK: LazyLock<Regex> =
  LazyLock::new(|| pattern(r"^Ran [\d,]+ tests? across [\d,]+ files?\. .*\[([\d.]+)(ms|s)\]\s*$"));
static RESULT_TIMED: LazyLock<Regex> =
  LazyLock::new(|| pattern(r"^\((?:pass|fail)\) (.+?) \[([\d.]+)(ms|s)\]$"));
static FAILED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\(fail\) (.+?)(?: \[[\d.]+m?s\])?$"));
// The heading bun writes above what one test file said, and its count of errors outside any test.
static FILE_HEADING: LazyLock<Regex> =
  LazyLock::new(|| pattern(r"^(\S+[._](?:test|spec)\.[cm]?[jt]sx?):$"));
static ERRORS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*([\d,]+) errors?$"));

/// Whether a path is a browser test's, which drives a browser and is the browser language's.
pub(crate) fn browser_path(path: &str) -> bool {
  BROWSER_PATH.is_match(path)
}

impl Language for Bun {
  fn runs_tests(&self, _: &Path, words: &[String]) -> bool {
    test_words(words).is_some()
  }

  fn name(&self) -> &'static str {
    "bun"
  }

  fn claims(&self, program: &str, args: &[String]) -> bool {
    if program != "bun" || args.first().map(String::as_str) != Some("test") {
      return false;
    }

    let paths = test_paths(&args[1..]);

    !(paths.len() == 1 && TEST_FILE.is_match(paths[0])) && !paths.iter().any(|path| browser_path(path))
  }

  // One named file is light, so unclaimed, and a test run all the same.
  fn is_test_run(&self, program: &str, args: &[String]) -> bool {
    program == "bun" && args.first().map(String::as_str) == Some("test")
  }

  fn widen(&self, command: &[String], width: usize) -> Widened {
    // `--parallel` given with no number takes one; a number already named stands.
    Widened {
      command: command
        .iter()
        .map(|word| if word == "--parallel" { format!("--parallel={width}") } else { word.clone() })
        .collect(),
      env: BTreeMap::from([("BMO_TEST_PARALLEL".to_owned(), width.to_string())]),
    }
  }

  fn tally(&self, log: &str) -> Option<Tally> {
    let (pass, fail, skip) = (sum_of(log, &PASS), sum_of(log, &FAIL), sum_of(log, &SKIP));

    (pass.is_some() || fail.is_some() || skip.is_some()).then(|| Tally {
      pass: pass.unwrap_or(0),
      fail: fail.unwrap_or(0),
      skip: skip.unwrap_or(0),
    })
  }

  fn test_progress(&self, line: &str) -> Option<TestProgress> {
    let found = RESULT_TIMED.captures(line.trim_end())?;
    let took = found[2].parse::<f64>().ok()?;
    let seconds = if &found[3] == "ms" { took / 1000.0 } else { took };

    Some(TestProgress::Ended {
      test: found[1].to_owned(),
      seconds: Some(seconds as u64),
    })
  }

  fn test_seconds(&self, output: &str) -> Option<f64> {
    output
      .split('\n')
      .filter_map(|line| {
        let found = TOOK.captures(line)?;
        let took = found[1].parse::<f64>().ok()?;

        Some(if &found[2] == "ms" { took / 1000.0 } else { took })
      })
      .reduce(|sum, one| sum + one)
  }

  fn failures(&self, log: &str) -> Vec<String> {
    log
      .split('\n')
      .filter_map(|line| FAILED.captures(line).map(|found| found[1].to_owned()))
      .collect()
  }

  // Each `(fail)` line given to the file heading above it. A file that failed to load, or an error thrown
  // between tests, counts among the failures or the errors with no `(fail)` line of its own, so where the
  // lines given a file fall short of bun's own counts no file is named.
  fn failed_files(&self, output: &str) -> Vec<String> {
    let mut under: Option<&str> = None;
    let mut given = 0u64;
    let mut files: Vec<String> = Vec::new();

    for line in output.split('\n').map(str::trim_end) {
      if let Some(heading) = FILE_HEADING.captures(line) {
        under = heading.get(1).map(|file| file.as_str());
      } else if FAILED.is_match(line)
        && let Some(file) = under
      {
        given += 1;

        if !files.iter().any(|one| one == file) {
          files.push(file.to_owned());
        }
      }
    }

    let counted = sum_of(output, &FAIL).unwrap_or(0);
    let errors = sum_of(output, &ERRORS).unwrap_or(0);

    if given == counted && errors == 0 { files } else { Vec::new() }
  }

  fn narrows_tests(&self, command: &[String], dir: &Path) -> bool {
    test_words(command).is_some_and(|words| test_paths(&words).iter().any(|path| dir.join(path).is_file()))
  }

  fn named_tests(&self, command: &[String], dir: &Path) -> Option<NamedTests> {
    let words = test_words(command).filter(|words| !partial(words))?;
    let mut files: Vec<String> = Vec::new();

    for path in test_paths(&words) {
      if !dir.join(path).is_file() {
        return None;
      }

      if !files.contains(path) {
        files.push(path.clone());
      }
    }

    let at_once = words.iter().fold(AtOnce::One, |at_once, word| match word.strip_prefix("--parallel") {
      Some("") => AtOnce::Unnamed,
      Some(value) => value
        .strip_prefix('=')
        .and_then(|count| count.parse().ok())
        .map_or(at_once, AtOnce::Named),
      None => at_once,
    });

    (!files.is_empty()).then_some(NamedTests { files, at_once })
  }

  fn times_whole_files(&self, command: &[String]) -> bool {
    test_words(command).is_some_and(|words| !partial(&words))
  }

  fn timed_command(&self, command: &[String], report: &Path) -> Option<Vec<String>> {
    let words = test_words(command)?;

    if !self.times_whole_files(command) || names_option(&words, &["--reporter", "--reporter-outfile"]) {
      return None;
    }

    let mut timed = command.to_vec();
    let after_test = command.len() - words.len();

    timed.splice(
      after_test..after_test,
      ["--reporter=junit".to_owned(), format!("--reporter-outfile={}", report.display())],
    );
    Some(timed)
  }

  // The outermost suite of each file holds its whole time, its loading included.
  fn reported_files(&self, report: &str) -> Vec<ReportedFile> {
    let Ok(document) = roxmltree::Document::parse(report) else { return Vec::new() };

    document
      .root_element()
      .children()
      .filter(|node| node.has_tag_name("testsuite"))
      .filter_map(|suite| {
        let count = |name: &str| suite.attribute(name).and_then(|value| value.parse::<u64>().ok());
        let whole = count("failures") == Some(0) && count("skipped")? < count("tests")?;

        Some(ReportedFile {
          file: suite.attribute("file")?.to_owned(),
          seconds: suite.attribute("time").and_then(|time| time.parse().ok()).filter(|_| whole),
        })
      })
      .collect()
  }

  fn test_naming(&self) -> &'static [&'static str] {
    &["*.test.ts", "**/*.test.ts"]
  }

  fn configuration_file(&self) -> Option<&'static str> {
    Some("bunfig.toml")
  }

  // Several files run side by side in bun's own pool. Bun ends a test at a limit of its own unless told
  // otherwise, so it is handed `--timeout 0`, which lifts that limit, unless the words name a limit themselves.
  // bun reads a word as a file only where it is written as a path, and any other word as a filter it matches
  // within every test file's path, so a file handed by a bare name would run every file whose path holds it.
  fn test_command(&self, files: &[String], words: &[String]) -> Option<Vec<String>> {
    let mut command = vec!["bun".to_owned(), "test".to_owned()];

    if files.len() > 1 {
      command.push("--parallel".to_owned());
    }

    command.extend(words.iter().cloned());

    if !names_flag(words, "--timeout") {
      command.extend(["--timeout".to_owned(), "0".to_owned()]);
    }

    command.extend(files.iter().map(|file| {
      if file.starts_with('/') || file.starts_with("./") || file.starts_with("../") {
        file.clone()
      } else {
        format!("./{file}")
      }
    }));
    Some(command)
  }

  // Unasked, bun runs its files one after another in one process.
  fn own_test_command(&self, files: &[String], words: &[String]) -> Option<Vec<String>> {
    let mut command = self.test_command(files, words)?;

    command.retain(|word| word != "--parallel");
    Some(command)
  }

  // Bun takes its per-test limit in milliseconds.
  fn per_test_limit(&self, words: &[String], seconds: u64) -> Vec<String> {
    if names_flag(words, "--timeout") {
      return Vec::new();
    }

    vec![format!("--timeout={}", seconds.saturating_mul(1000))]
  }

  fn limit_variable(&self) -> Option<&'static str> {
    Some("BUN_OPTIONS")
  }

  fn script_command(&self, script: &str) -> Option<Vec<String>> {
    Some(vec!["bun".to_owned(), "run".to_owned(), script.to_owned()])
  }

  fn home_tool_directory(&self) -> Option<&'static str> {
    Some(".bun/bin")
  }

  fn toolchain_command(&self) -> Option<&'static [&'static str]> {
    Some(&["bun", "--version"])
  }

  fn root_configuration(&self) -> &'static [&'static str] {
    &["package.json", "bun.lock", "bunfig.toml", "tsconfig.json"]
  }

  fn lockfile(&self) -> Option<&'static str> {
    Some("bun.lock")
  }

  // Each entry of `packages` opens with `name@version`, the file being JSON with trailing commas.
  fn locked_versions(&self, lockfile: &str, package: &str) -> Vec<String> {
    let Ok(lock) = jsonc_parser::parse_to_serde_value::<Value>(lockfile, &ParseOptions::default()) else {
      return Vec::new();
    };

    lock["packages"]
      .as_object()
      .into_iter()
      .flat_map(|packages| packages.values())
      .filter_map(|entry| entry[0].as_str()?.rsplit_once('@'))
      .filter(|(name, version)| *name == package && semver::Version::parse(version).is_ok())
      .map(|(_, version)| version.to_owned())
      .collect()
  }

  fn install_inputs(&self) -> &'static [&'static str] {
    &["package.json", "bun.lock", "bunfig.toml"]
  }

  fn install_command(&self) -> Option<&'static [&'static str]> {
    Some(&["bun", "install", "--frozen-lockfile"])
  }
}
