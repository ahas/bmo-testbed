//! Node.js and the package managers: a package script that tests, checks or builds, under npm, pnpm, yarn
//! or bun; `node --test`; Vitest and Jest, and the front-end tools that check types or build, run directly or
//! through a package manager's runner. A package script's own runners are read by every language at once, so
//! this reads only Node's, Vitest's and Jest's summaries.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use super::{FrontEnd, Language, Tally, Widened, names_flag, names_option, pattern, sum_of};

pub struct Node;

const MANAGERS: [&str; 4] = ["npm", "pnpm", "yarn", "bun"];
const LAUNCHERS: [&str; 3] = ["npx", "bunx", "pnpx"];
const RUNNERS: [&str; 2] = ["vitest", "jest"];
// The options of a manager that take the word after them.
const VALUED: [&str; 8] = ["-C", "--dir", "--prefix", "--filter", "-F", "--cwd", "-w", "--workspace"];
const PACKAGE_OPTIONS: [&str; 2] = ["-p", "--package"];
// The options of a manager that name the folder it runs in, and those that leave the folder to the workspace.
const FOLDER_OPTIONS: [&str; 4] = ["--cwd", "-C", "--dir", "--prefix"];
const ELSEWHERE_OPTIONS: [&str; 7] =
  ["--filter", "-F", "--workspace", "-w", "--workspaces", "-r", "--recursive"];
// The options under which `tsc` only says something or writes its configuration.
const TSC_ASKING: [&str; 6] = ["--version", "-v", "--help", "-h", "--init", "--showConfig"];

// A package script that is a run of tests or a check, by its name: `test`, `check:hub`, `test-e2e`.
static HEAVY_SCRIPT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(test|check)([:\-_].*)?$"));
// A package script that checks types or builds, by its name: `typecheck`, `check:types`, `build:web`.
static TYPE_CHECK_SCRIPT: LazyLock<Regex> =
  LazyLock::new(|| pattern(r"^(typecheck|type-check|check:types)([:\-_].*)?$"));
static BUILD_SCRIPT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(build|bundle)([:\-_].*)?$"));

// node --test's closing comments, Vitest's and Jest's tests line, each a count.
static NODE_PASS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^# pass (\d+)$"));
static NODE_FAIL: LazyLock<Regex> = LazyLock::new(|| pattern(r"^# fail (\d+)$"));
static NODE_SKIP: LazyLock<Regex> = LazyLock::new(|| pattern(r"^# skipped (\d+)$"));
static VITEST_PASS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*Tests\s+.*?(\d+) passed"));
static VITEST_FAIL: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*Tests\s+(\d+) failed"));
static VITEST_SKIP: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*Tests\s+.*?(\d+) skipped"));
static JEST_PASS: LazyLock<Regex> = LazyLock::new(|| pattern(r"^Tests:\s+.*?(\d+) passed"));
static JEST_FAIL: LazyLock<Regex> = LazyLock::new(|| pattern(r"^Tests:\s+(\d+) failed"));
static JEST_SKIP: LazyLock<Regex> = LazyLock::new(|| pattern(r"^Tests:\s+.*?(\d+) skipped"));
static SAID: LazyLock<Regex> = LazyLock::new(|| {
  pattern(r"(?m)^(# (pass|fail) \d+|\s*Tests\s+.*\d+ (passed|failed)|Tests:\s+.*\d+ (passed|failed))")
});

// What failed: Vitest's, Jest's and TAP's lines.
static VITEST_FAILED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*(?:FAIL|×)\s+(.+)$"));
static JEST_FAILED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*● (.+)$"));
static TAP_FAILED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^not ok \d+ - (.+)$"));

// The words left once a manager's options are passed: `-C dir`, `--prefix dir`, `--filter pkg`.
fn past_options(args: &[String]) -> Vec<&str> {
  let mut rest = vec![];
  let mut at = 0;

  while at < args.len() {
    if VALUED.contains(&args[at].as_str()) {
      at += 2;
      continue;
    }

    if !args[at].starts_with('-') {
      rest.push(args[at].as_str());
    }

    at += 1;
  }

  rest
}

// The first word past the options, each of those `valued` with its value, and the words after it as written.
fn first_word<'a>(args: &'a [String], valued: &[&str]) -> Option<(&'a str, &'a [String])> {
  let mut at = 0;

  while let Some(word) = args.get(at) {
    if !word.starts_with('-') {
      return Some((word, &args[at + 1..]));
    }

    at += if valued.contains(&word.as_str()) { 2 } else { 1 };
  }

  None
}

// A type check or a front-end build a command starts, and whether it goes on watching.
struct FrontCall {
  kind: FrontEnd,
  watches: bool,
}

// The call of `kind` handed `words`, `watch_options` naming what keeps it watching among them.
fn call(kind: FrontEnd, words: &[String], watch_options: &[&str]) -> FrontCall {
  FrontCall {
    kind,
    watches: watch_options.iter().any(|option| names_flag(words, option)),
  }
}

// A front-end tool by the name it is started by, a version after `@` left off.
fn tool_call(word: &str, words: &[String]) -> Option<FrontCall> {
  let tool = word.split_once('@').map_or(word, |(name, _)| name);
  let subcommand = || first_word(words, &VALUED).map(|(word, _)| word);
  let kind = match tool {
    "tsc" | "vue-tsc" => {
      (!words.iter().any(|word| TSC_ASKING.contains(&word.as_str()))).then_some(FrontEnd::TypeCheck)
    }
    "nuxi" | "nuxt" => match subcommand()? {
      "typecheck" => Some(FrontEnd::TypeCheck),
      "build" | "generate" | "analyze" => Some(FrontEnd::Build),
      _ => None,
    },
    "astro" => match subcommand()? {
      "check" => Some(FrontEnd::TypeCheck),
      "build" => Some(FrontEnd::Build),
      _ => None,
    },
    "vite" => (subcommand()? == "build").then_some(FrontEnd::Build),
    _ => None,
  }?;

  Some(call(kind, words, &["--watch", "-w"]))
}

// The tool a launcher, or a manager's `exec`, `dlx` or `x`, is handed.
fn launched(args: &[String]) -> Option<FrontCall> {
  let (tool, words) = first_word(args, &[&VALUED[..], &PACKAGE_OPTIONS[..]].concat())?;

  tool_call(tool, words)
}

// The options `manager` takes with their value: only npm's `-w` takes one, pnpm's being a bare flag.
fn valued_by(manager: &str) -> Vec<&'static str> {
  VALUED.into_iter().filter(|option| manager == "npm" || *option != "-w").collect()
}

// Whether the words a manager hands a script keep it watching. npm's `-w` names a workspace up to `--` and is
// the script's own after it.
fn keeps_watching(manager: &str, words: &[String]) -> bool {
  let own = if manager == "npm" {
    words.iter().position(|word| word == "--").map_or(&[][..], |at| &words[at..])
  } else {
    words
  };

  names_flag(words, "--watch") || names_flag(own, "-w")
}

// The folders a manager's options name, in order; none where they leave the folder to the workspace.
fn folders_named(options: &[String]) -> Option<Vec<String>> {
  let mut folders = vec![];
  let mut words = options.iter();

  while let Some(word) = words.next() {
    let (option, joined) =
      word.split_once('=').map_or((word.as_str(), None), |(one, value)| (one, Some(value)));

    if ELSEWHERE_OPTIONS.contains(&option) {
      return None;
    }

    if FOLDER_OPTIONS.contains(&option) {
      folders.extend(joined.map(str::to_owned).or_else(|| words.next().cloned()));
    }
  }

  Some(folders)
}

/// A package script a command runs whose name says nothing of what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptCall {
  pub name: String,
  /// The folders the manager's options name, each from the one before; none where the command does not say
  /// which folder the script runs in.
  pub folders: Option<Vec<String>>,
}

/// The package script a manager's command runs, where no name rule reads it and it does not go on watching.
pub fn package_script(program: &str, args: &[String]) -> Option<ScriptCall> {
  if !MANAGERS.contains(&program) {
    return None;
  }

  let valued = valued_by(program);
  let (head, after) = first_word(args, &valued)?;
  let (name, words) = match (program, head) {
    (_, "run" | "run-script") => first_word(after, &valued)?,
    ("npm", _) | ("bun", "build" | "test" | "x") | (_, "exec" | "dlx") => return None,
    _ => (head, after),
  };
  let named = [&HEAVY_SCRIPT, &TYPE_CHECK_SCRIPT, &BUILD_SCRIPT]
    .iter()
    .any(|rule| rule.is_match(name));

  if named || names_flag(args, "--watch") || keeps_watching(program, words) {
    return None;
  }

  // npm reads its own options on either side of the script's name, up to `--`; the others before it alone.
  let options = if program == "npm" {
    args.split(|word| word == "--").next().unwrap_or_default()
  } else {
    &args[..args.len() - words.len() - 1]
  };

  Some(ScriptCall {
    name: name.to_owned(),
    folders: folders_named(options),
  })
}

// A package script whose name says it checks types or builds.
fn script_call(program: &str, name: &str, words: &[String]) -> Option<FrontCall> {
  let kind = if TYPE_CHECK_SCRIPT.is_match(name) {
    FrontEnd::TypeCheck
  } else if BUILD_SCRIPT.is_match(name) {
    FrontEnd::Build
  } else {
    return None;
  };
  Some(FrontCall {
    kind,
    watches: keeps_watching(program, words),
  })
}

// What a package manager starts: a script of the package, or a tool installed in it. `bun build` is bun's own.
fn managed(program: &str, args: &[String]) -> Option<FrontCall> {
  let valued = valued_by(program);
  let (head, after) = first_word(args, &valued)?;
  let named = |name: &str, words: &[String]| {
    let tool = if program == "npm" { None } else { tool_call(name, words) };

    tool.or_else(|| script_call(program, name, words))
  };

  match (program, head) {
    (_, "run" | "run-script") => {
      let (name, words) = first_word(after, &valued)?;

      named(name, words)
    }
    ("bun", "x") => launched(after),
    ("npm" | "pnpm" | "yarn", "exec" | "dlx") => launched(after),
    ("npm", _) | ("bun", "build") => None,
    _ => named(head, after),
  }
}

fn front_call(program: &str, args: &[String]) -> Option<FrontCall> {
  let found = if LAUNCHERS.contains(&program) {
    launched(args)
  } else if MANAGERS.contains(&program) {
    managed(program, args)
  } else {
    tool_call(program, args)
  }?;

  // `--watch` may stand on the manager's side too, as in `bun --watch run build`.
  Some(FrontCall {
    watches: found.watches || names_flag(args, "--watch"),
    ..found
  })
}

// Whether a launcher or `pnpm exec` starts Vitest or Jest.
fn launches_runner(program: &str, words: &[&str]) -> bool {
  let runner = |word: Option<&&str>| word.is_some_and(|word| RUNNERS.contains(word));

  if LAUNCHERS.contains(&program) {
    return runner(words.first());
  }

  if (program == "pnpm" || program == "yarn") && matches!(words.first(), Some(&"exec" | &"dlx")) {
    return runner(words.get(1));
  }

  program == "yarn" && runner(words.first())
}

fn summed(log: &str, patterns: [&Regex; 3]) -> u64 {
  patterns.iter().map(|one| sum_of(log, one).unwrap_or(0)).sum()
}

impl Language for Node {
  fn name(&self) -> &'static str {
    "node"
  }

  fn claims(&self, program: &str, args: &[String]) -> bool {
    if program == "node" {
      return args.iter().any(|arg| arg == "--test");
    }

    if RUNNERS.contains(&program) {
      return true;
    }

    if let Some(front) = front_call(program, args) {
      return !front.watches;
    }

    let words = past_options(args);

    if launches_runner(program, &words) {
      return true;
    }

    if !MANAGERS.contains(&program) {
      return false;
    }

    match words.first() {
      Some(&"test" | &"t") => program != "bun",
      Some(&"run" | &"run-script") => HEAVY_SCRIPT.is_match(words.get(1).unwrap_or(&"")),
      // yarn and pnpm run a script named as the first word.
      first => (program == "yarn" || program == "pnpm") && HEAVY_SCRIPT.is_match(first.unwrap_or(&"")),
    }
  }

  fn front_end(&self, program: &str, args: &[String]) -> Option<FrontEnd> {
    front_call(program, args).filter(|front| !front.watches).map(|front| front.kind)
  }

  fn widen(&self, command: &[String], width: usize) -> Widened {
    let env = BTreeMap::from([
      ("BMO_TEST_PARALLEL".to_owned(), width.to_string()),
      ("CARGO_BUILD_JOBS".to_owned(), width.to_string()),
    ]);
    let names: Vec<&str> = command.iter().map(|word| word.rsplit('/').next().unwrap_or(word)).collect();
    let mut widened = command.to_vec();

    if names.contains(&"node")
      && command.iter().any(|word| word == "--test")
      && !names_option(command, &["--test-concurrency"])
    {
      widened.push(format!("--test-concurrency={width}"));
    } else if names.iter().any(|name| RUNNERS.contains(name))
      && !names_option(command, &["--maxWorkers", "--max-workers"])
    {
      widened.push(format!("--maxWorkers={width}"));
    }

    Widened {
      command: widened,
      env,
    }
  }

  fn tally(&self, log: &str) -> Option<Tally> {
    SAID.is_match(log).then(|| Tally {
      pass: summed(log, [&NODE_PASS, &VITEST_PASS, &JEST_PASS]),
      fail: summed(log, [&NODE_FAIL, &VITEST_FAIL, &JEST_FAIL]),
      skip: summed(log, [&NODE_SKIP, &VITEST_SKIP, &JEST_SKIP]),
    })
  }

  fn failures(&self, log: &str) -> Vec<String> {
    log
      .split('\n')
      .filter_map(|line| {
        [&VITEST_FAILED, &JEST_FAILED, &TAP_FAILED]
          .iter()
          .find_map(|one| one.captures(line))
          .map(|found| found[1].trim().to_owned())
      })
      .collect()
  }

  fn test_naming(&self) -> &'static [&'static str] {
    &[
      "*.test.js",
      "**/*.test.js",
      "*.test.mjs",
      "**/*.test.mjs",
      "*.test.cjs",
      "**/*.test.cjs",
    ]
  }

  // `node --test` sets no per-test limit of its own, so a test runs until it ends.
  fn test_command(&self, files: &[String], words: &[String]) -> Option<Vec<String>> {
    let mut command = vec!["node".to_owned(), "--test".to_owned()];

    command.extend(words.iter().cloned());
    command.extend(files.iter().cloned());
    Some(command)
  }

  fn script_command(&self, script: &str) -> Option<Vec<String>> {
    Some(vec!["npm".to_owned(), "run".to_owned(), script.to_owned()])
  }

  fn toolchain_command(&self) -> Option<&'static [&'static str]> {
    Some(&["node", "--version"])
  }

  fn root_configuration(&self) -> &'static [&'static str] {
    &["package.json", "package-lock.json", "tsconfig.json"]
  }

  fn lockfile(&self) -> Option<&'static str> {
    Some("package-lock.json")
  }

  // Each key of `packages` is the folder a package is installed in.
  fn locked_versions(&self, lockfile: &str, package: &str) -> Vec<String> {
    let Ok(lock) = serde_json::from_str::<serde_json::Value>(lockfile) else {
      return Vec::new();
    };
    let installed = format!("node_modules/{package}");

    lock["packages"]
      .as_object()
      .into_iter()
      .flatten()
      .filter(|(folder, _)| **folder == installed || folder.ends_with(&format!("/{installed}")))
      .filter_map(|(_, entry)| entry["version"].as_str())
      .filter(|version| semver::Version::parse(version).is_ok())
      .map(str::to_owned)
      .collect()
  }

  fn install_inputs(&self) -> &'static [&'static str] {
    &["package.json", "package-lock.json"]
  }

  fn install_command(&self) -> Option<&'static [&'static str]> {
    Some(&["npm", "ci"])
  }
}
