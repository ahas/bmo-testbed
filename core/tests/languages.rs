//! The languages a command is run and read by (docs/testbed.md, 「Languages」): what each claims, how it
//! widens a command, what it reads out of a log, and how it names, runs and checks what the suite hands it.

use std::collections::BTreeMap;
use std::path::Path;

use bmo_testbed_core::languages::{
  AtOnce, Browser, Bun, Cargo, FrontEnd, LANGUAGES, Language, NamedTests, Node, PLAIN, Tally, TestClock,
  TestProgress, cargo_compile_only, cargo_named_component, cargo_placeable, failures_of_log, language_for,
  limit_variables, named_tests_of, program_words, run_folder, tally_of_log, test_run_of, timed_command_of,
};
use bmo_testbed_core::policy::lanes::LANES;

use crate::stand::words;

fn claims(language: &dyn Language, program: &str, args: &[&str]) -> bool {
  language.claims(program, &words(args))
}

fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
  pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
}

fn lines(text: &[&str]) -> String {
  text.join("\n")
}

fn tally(pass: u64, fail: u64, skip: u64) -> Option<Tally> {
  Some(Tally { pass, fail, skip })
}

// "a language is named once in the list of members beside it": the one list every reader asks.
#[test]
fn every_language_is_one_member_of_the_one_list_in_the_order_of_their_names() {
  assert_eq!(LANGUAGES.map(|one| one.name()), ["browser", "bun", "cargo", "node"]);
}

// "run a command by the first that claims it, the one named, or the plain one"
#[test]
fn a_command_runs_by_the_first_language_that_claims_it_the_one_named_or_the_plain_one() {
  let name = |command: &[&str], named: Option<&str>| {
    language_for(&LANGUAGES, &words(command), named).map(|one| one.name())
  };

  assert_eq!(name(&["env", "RUST_LOG=1", "cargo", "test"], None), Ok("cargo"));
  assert_eq!(name(&["make", "all"], None), Ok(PLAIN.name()));
  assert_eq!(name(&["make", "check"], Some("cargo")), Ok("cargo"));
  assert_eq!(name(&["make"], Some("cobol")), Err(vec!["browser", "bun", "cargo", "node", "plain"]));
}

// "read a command's program past assignments and env"
#[test]
fn a_command_s_program_is_read_past_assignments_and_env() {
  assert_eq!(
    program_words(&words(&["FOO=1", "/usr/bin/env", "/usr/local/bin/cargo", "build"])),
    Some(("cargo".to_owned(), words(&["build"])))
  );
  assert_eq!(program_words(&words(&["FOO=1"])), None);
}

// A package script prints whatever its runners print, Cargo's results beside bun's.
// "read one log together, every language's summary summed"
#[test]
fn one_log_is_read_together_every_language_s_summary_summed() {
  let log = lines(&[
    " 3 pass",
    " 1 fail",
    "(fail) adds",
    "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
  ]);

  assert_eq!(tally_of_log(&LANGUAGES, &log), tally(5, 1, 0));
  assert_eq!(failures_of_log(&LANGUAGES, &log), ["adds"]);
  assert_eq!(tally_of_log(&LANGUAGES, "built"), None);
}

// "claims Playwright's runner and a bun test over a browser file"
#[test]
fn browser_claims_playwright_s_runner_and_a_bun_test_over_a_browser_file() {
  assert!(claims(&Browser, "npx", &["playwright", "test"]));
  assert!(claims(&Browser, "pnpm", &["exec", "playwright", "test", "e2e/"]));
  assert!(claims(&Browser, "bun", &["test", "client/browser/live.test.ts"]));
  assert!(!claims(&Browser, "npx", &["playwright", "install"]));
  assert!(!claims(&Browser, "bun", &["test", "server/a.test.ts"]));
}

// "hands Playwright a quarter of the width, at least one, unless the command names its own"
#[test]
fn browser_hands_playwright_a_quarter_of_the_width_unless_the_command_names_its_own() {
  let widened = |command: &[&str], width: usize| Browser.widen(&words(command), width).command;

  assert_eq!(
    widened(&["npx", "playwright", "test"], 24),
    words(&["npx", "playwright", "test", "--workers=6"])
  );
  assert_eq!(
    widened(&["npx", "playwright", "test"], 2),
    words(&["npx", "playwright", "test", "--workers=1"])
  );
  assert_eq!(
    widened(&["npx", "playwright", "test", "--workers=2"], 24),
    words(&["npx", "playwright", "test", "--workers=2"])
  );
  assert_eq!(
    widened(&["bun", "test", "client/browser/a.test.ts"], 24),
    words(&["bun", "test", "client/browser/a.test.ts"])
  );
}

// "reads Playwright's closing counts and its failed tests"
#[test]
fn browser_reads_playwright_s_closing_counts_and_its_failed_tests() {
  let log = lines(&[
    "  1) [chromium] › login.spec.ts:3:1 › signs in",
    "",
    "  1 failed",
    "  2 skipped",
    "  9 passed (12.3s)",
  ]);

  assert_eq!(Browser.tally(&log), tally(9, 1, 2));
  assert_eq!(Browser.failures(&log), ["[chromium] › login.spec.ts:3:1 › signs in"]);
}

// "claims a run over several files, a directory or a name, never one test file or a browser file"
#[test]
fn bun_claims_a_run_over_several_files_never_one_test_file_or_a_browser_file() {
  assert!(claims(&Bun, "bun", &["test"]));
  assert!(claims(&Bun, "bun", &["test", "--parallel", "a.test.ts", "b.test.ts"]));
  assert!(!claims(&Bun, "bun", &["test", "--timeout", "9000", "a.test.ts"]));
  assert!(claims(&Bun, "bun", &["test", "testbed/testbed/"]));
  assert!(claims(&Bun, "bun", &["test", "suite-run"]));
  assert!(!claims(&Bun, "bun", &["test", "client/browser/x.test.ts", "a.test.ts"]));
  assert!(!claims(&Bun, "bun", &["run", "test"]));
  assert!(!claims(&Bun, "node", &["test"]));
}

// "hands its parallel workers the width, leaving a number already named"
#[test]
fn bun_hands_its_parallel_workers_the_width_leaving_a_number_already_named() {
  let widened = Bun.widen(&words(&["bun", "test", "--parallel", "a", "b"]), 24);

  assert_eq!(widened.command, words(&["bun", "test", "--parallel=24", "a", "b"]));
  assert_eq!(widened.env, env(&[("BMO_TEST_PARALLEL", "24")]));
  assert_eq!(
    Bun.widen(&words(&["bun", "test", "--parallel=4"]), 24).command,
    words(&["bun", "test", "--parallel=4"])
  );
}

// "sums every summary block and names the failed tests"
#[test]
fn bun_sums_every_summary_block_and_names_the_failed_tests() {
  let log = lines(&[
    "(fail) one > two [1.20ms]",
    " 3 pass",
    " 1 skip",
    " 1 fail",
    "",
    " 1,002 pass",
    " 0 fail",
  ]);

  assert_eq!(Bun.tally(&log), tally(1005, 1, 1));
  assert_eq!(Bun.failures(&log), ["one > two"]);
  assert_eq!(Bun.tally("nothing here"), None);
}

// "claims what compiles, past a toolchain and the options before it, and nothing that only reads"
#[test]
fn cargo_claims_what_compiles_and_nothing_that_only_reads() {
  assert!(claims(&Cargo, "cargo", &["test", "--workspace"]));
  assert!(claims(&Cargo, "cargo", &["+nightly", "--locked", "clippy"]));
  assert!(claims(&Cargo, "cargo", &["b"]));
  assert!(!claims(&Cargo, "cargo", &["fmt", "--check"]));
  assert!(!claims(&Cargo, "cargo", &["metadata"]));
  assert!(!claims(&Cargo, "cargo", &["run"]));
}

// "the toolchain a Cargo command names with its leading `+`, and the component of that toolchain its subcommand
// runs that a toolchain may be installed without: formatting's rustfmt"
#[test]
fn cargo_names_the_component_a_command_on_a_named_toolchain_runs() {
  let named = |args: &[&str]| {
    cargo_named_component(&words(args)).map(|(toolchain, component)| (toolchain.to_owned(), component))
  };

  assert_eq!(named(&["+nightly", "fmt", "--check"]), Some(("nightly".to_owned(), "rustfmt")));
  assert_eq!(named(&["fmt", "--check"]), None);
  assert_eq!(named(&["+nightly", "test"]), None);
  assert_eq!(named(&["+", "fmt"]), None);
}

// "it reads Rust's test harness saying a test has been running for over a number of seconds, and a test's
// `ok`, `FAILED` or `ignored` result line"
#[test]
fn cargo_reads_a_test_still_running_and_a_test_s_result_out_of_the_harness_s_lines() {
  assert_eq!(
    Cargo.test_progress("test server::job_resume::retries has been running for over 60 seconds\n"),
    Some(TestProgress::Running {
      test: "server::job_resume::retries".to_owned(),
      seconds: 60
    })
  );

  for result in ["ok", "FAILED", "ignored", "ignored, needs a browser"] {
    assert_eq!(
      Cargo.test_progress(&format!("test server::job_resume::retries ... {result}")),
      Some(TestProgress::Ended {
        test: "server::job_resume::retries".to_owned(),
        seconds: None
      })
    );
  }

  assert_eq!(Cargo.test_progress("running 12 tests"), None);
  assert_eq!(Bun.test_progress("test a has been running for over 60 seconds"), None);
}

// "it hands a per-test limit as `--timeout` in milliseconds", "a caller that names a limit in its words keeps
// its own", "a browser file keeps no limit of bun's"
#[test]
fn bun_is_handed_the_per_test_limit_unless_the_words_name_one_and_a_browser_file_never() {
  assert_eq!(Bun.per_test_limit(&words(&["--bail"]), 120), words(&["--timeout=120000"]));
  assert!(Bun.per_test_limit(&words(&["--timeout", "5000"]), 120).is_empty());
  assert!(Browser.per_test_limit(&[], 120).is_empty());
  assert!(Cargo.per_test_limit(&[], 120).is_empty());
}

// "a variable a runner reads its limit from is handed to every command, the caller's own words kept"
#[test]
fn the_limit_variable_keeps_the_caller_s_words_and_is_left_where_they_name_a_limit() {
  let handed = |own: &[(&str, &str)]| limit_variables(&env(own).into_iter().collect(), 120);
  let limit = |value: &str| vec![("BUN_OPTIONS".to_owned(), value.to_owned())];

  assert_eq!(handed(&[]), limit("--timeout=120000"));
  assert_eq!(handed(&[("BUN_OPTIONS", "")]), limit("--timeout=120000"));
  assert_eq!(handed(&[("BUN_OPTIONS", "--smol")]), limit("--smol --timeout=120000"));
  assert!(handed(&[("BUN_OPTIONS", "--timeout=5000")]).is_empty());
  assert!(handed(&[("BUN_OPTIONS", "--smol --timeout 5000")]).is_empty());
  // Words added after an open quote would be read as part of it.
  assert!(handed(&[("BUN_OPTIONS", "--title 'open")]).is_empty());
}

// "hands Cargo the width as its jobs, unless the command names its own"
#[test]
fn cargo_is_handed_the_width_as_its_jobs_unless_the_command_names_its_own() {
  let widened = Cargo.widen(&words(&["cargo", "build"]), 24);

  assert_eq!(widened.command, words(&["cargo", "build"]));
  assert_eq!(widened.env, env(&[("CARGO_BUILD_JOBS", "24")]));
  assert!(Cargo.widen(&words(&["cargo", "build", "-j", "2"]), 24).env.is_empty());
  assert!(Cargo.widen(&words(&["cargo", "build", "--jobs=2"]), 24).env.is_empty());
}

// "sums every test binary's result, and names failed tests and compiler errors with their place"
#[test]
fn cargo_sums_every_test_binary_and_names_failed_tests_and_compiler_errors_with_their_place() {
  let log = lines(&[
    "test result: ok. 4 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out",
    "test parse::reads_lines ... FAILED",
    "test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out",
    "error[E0308]: mismatched types",
    "  --> crates/a/src/lib.rs:3:5",
    "error: could not compile `a` due to 1 previous error",
    "error: expect(received).toBe(expected)",
  ]);

  assert_eq!(Cargo.tally(&log), tally(6, 1, 1));
  assert_eq!(
    Cargo.failures(&log),
    ["parse::reads_lines", "error[E0308]: mismatched types (crates/a/src/lib.rs:3:5)"]
  );
  assert_eq!(Cargo.tally("   Compiling a v0.1.0"), None);
}

// "names each failed test with the lines of its own section from the panic, or from the section's first line
// where nothing panicked, to the first blank line or note, at most as many as the policy names"
#[test]
fn cargo_names_each_failed_test_with_the_lines_its_panic_left_in_its_own_section() {
  let most = LANES.numbers.panic_lines;
  let long: Vec<String> = (1..=most + 2).map(|at| format!("line {at}")).collect();
  let mut text = vec![
    "test parse::reads_lines ... FAILED",
    "test parse::writes ... ok",
    "test parse::returns ... FAILED",
    "test parse::long ... FAILED",
    "",
    "failures:",
    "",
    "---- parse::reads_lines stdout ----",
    "printed before the panic",
    "thread 'parse::reads_lines' panicked at a/src/lib.rs:3:5:",
    "assertion `left == right` failed",
    "  left: 1",
    "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
    "",
    "---- parse::returns stdout ----",
    "Error: no such file",
    "",
    "---- parse::long stdout ----",
  ];

  text.extend(long.iter().map(String::as_str));
  text.extend([
    "",
    "failures:",
    "    parse::reads_lines",
    "",
    "test result: FAILED. 1 passed; 3 failed;",
  ]);

  let shown: Vec<String> = long.iter().take(most).map(|line| format!("    {line}")).collect();

  assert_eq!(
    Cargo.failures(&lines(&text)),
    [
      "parse::reads_lines\n    thread 'parse::reads_lines' panicked at a/src/lib.rs:3:5:\n    assertion `left == right` failed\n      left: 1".to_owned(),
      "parse::returns\n    Error: no such file".to_owned(),
      std::iter::once("parse::long".to_owned()).chain(shown).collect::<Vec<_>>().join("\n"),
    ]
  );
}

// "claims package scripts that test, check or build, node --test, Vitest and Jest"
#[test]
fn node_claims_package_scripts_that_test_check_or_build_node_test_vitest_and_jest() {
  assert!(claims(&Node, "npm", &["test"]));
  assert!(claims(&Node, "npm", &["--prefix", "web", "run", "build"]));
  assert!(claims(&Node, "pnpm", &["-C", "client", "test:unit"]));
  assert!(claims(&Node, "yarn", &["check"]));
  assert!(claims(&Node, "bun", &["run", "check:hub"]));
  assert!(claims(&Node, "node", &["--test", "test/"]));
  assert!(claims(&Node, "npx", &["vitest", "run"]));
  assert!(claims(&Node, "pnpm", &["exec", "jest"]));
  assert!(claims(&Node, "jest", &[]));
}

// "leaves light scripts and bun's own test runner alone"
#[test]
fn node_leaves_light_scripts_and_bun_s_own_test_runner_alone() {
  assert!(!claims(&Node, "npm", &["run", "lint"]));
  assert!(!claims(&Node, "npm", &["install"]));
  assert!(!claims(&Node, "bun", &["test"]));
  assert!(!claims(&Node, "node", &["server.js"]));
}

#[test]
fn node_claims_type_checks_and_front_end_builds_and_says_which_each_is() {
  let read = |line: &str| {
    let command = words(&line.split(' ').collect::<Vec<_>>());
    let (program, args) = program_words(&command).unwrap();

    assert_eq!(Node.claims(&program, &args), Node.front_end(&program, &args).is_some(), "{line}");
    Node.front_end(&program, &args)
  };

  for line in [
    "tsc --noEmit -p tsconfig.json",
    "npx -p typescript tsc",
    "bunx vue-tsc@2 --noEmit",
    "nuxi typecheck",
    "pnpm exec nuxt typecheck",
    "astro check",
    "bun x tsc",
    "bun run typecheck",
    "bun typecheck",
    "npm --prefix web run type-check",
    "yarn check:types",
    "pnpm -C client typecheck:web",
    "pnpm -w typecheck",
  ] {
    assert_eq!(read(line), Some(FrontEnd::TypeCheck), "{line}");
  }

  for line in [
    "vite build",
    "bunx --bun vite build",
    "nuxi generate",
    "yarn dlx nuxi analyze",
    "npm exec -- nuxt build",
    "astro build",
    "bun run vite build",
    "bun run bundle",
    "bun build:web",
    "pnpm build",
    "npm run build -w web",
  ] {
    assert_eq!(read(line), Some(FrontEnd::Build), "{line}");
  }

  for line in [
    "vite",
    "npx vite preview",
    "nuxi dev",
    "nuxi prepare",
    "bun run dev",
    "bun build index.ts",
    "tsc --version",
    "npx tsc --init",
    "tsc --showConfig",
    "tsc --help",
    "tsc --watch",
    "vue-tsc -w",
    "vite build --watch",
    "bun run build --watch",
    "yarn typecheck -w",
    "npm run typecheck -- -w",
    "bun --watch run build",
  ] {
    assert_eq!(read(line), None, "{line}");
  }

  for script in ["test:unit", "check", "check:hub"] {
    let args = words(&["run", script]);

    assert!(Node.claims("bun", &args) && Node.front_end("bun", &args).is_none(), "{script}");
  }
}

// "hands each runner the width its own way, leaving a number already named"
#[test]
fn node_hands_each_runner_the_width_its_own_way_leaving_a_number_already_named() {
  let handed = env(&[("BMO_TEST_PARALLEL", "24"), ("CARGO_BUILD_JOBS", "24")]);
  let node = Node.widen(&words(&["node", "--test"]), 24);
  let npm = Node.widen(&words(&["npm", "test"]), 24);

  assert_eq!(node.command, words(&["node", "--test", "--test-concurrency=24"]));
  assert_eq!(node.env, handed);
  assert_eq!(
    Node.widen(&words(&["npx", "vitest", "run"]), 24).command,
    words(&["npx", "vitest", "run", "--maxWorkers=24"])
  );
  assert_eq!(
    Node.widen(&words(&["npx", "jest", "--maxWorkers=2"]), 24).command,
    words(&["npx", "jest", "--maxWorkers=2"])
  );
  assert_eq!(npm.command, words(&["npm", "test"]));
  assert_eq!(npm.env, handed);
}

// "reads node's, Vitest's and Jest's summaries and failures"
#[test]
fn node_reads_node_s_vitest_s_and_jest_s_summaries_and_failures() {
  assert_eq!(
    Node.tally(&lines(&["# pass 5", "# fail 1", "# skipped 2", "not ok 3 - reads a line"])),
    tally(5, 1, 2)
  );
  assert_eq!(Node.tally("      Tests  2 failed | 7 passed (9)"), tally(7, 2, 0));
  assert_eq!(Node.tally("Tests:       1 failed, 5 passed, 6 total"), tally(5, 1, 0));
  assert_eq!(
    Node.failures(&lines(&["not ok 3 - reads a line", " FAIL  src/a.test.ts > adds", "  ● sums > two"])),
    ["reads a line", "src/a.test.ts > adds", "sums > two"]
  );
  assert_eq!(Node.tally("built in 3s"), None);
}

// "a file language names its test files, runs them with no per-test limit of its runner's own standing unless
// the caller names one, and runs a project's script"
#[test]
fn a_file_language_names_runs_and_checks_its_own() {
  let one = words(&["a.test.ts"]);
  let two = words(&["a.test.ts", "b.test.ts"]);

  assert_eq!(Bun.test_naming(), ["*.test.ts", "**/*.test.ts"]);
  assert_eq!(
    Bun.test_command(&one, &words(&["--bail"])),
    Some(words(&["bun", "test", "--bail", "--timeout", "0", "./a.test.ts"]))
  );
  assert_eq!(
    Bun.test_command(&one, &words(&["--timeout=5000"])),
    Some(words(&["bun", "test", "--timeout=5000", "./a.test.ts"]))
  );
  assert_eq!(
    Bun.test_command(&two, &[]),
    Some(words(&["bun", "test", "--parallel", "--timeout", "0", "./a.test.ts", "./b.test.ts"]))
  );
  assert_eq!(
    Bun.own_test_command(&two, &[]),
    Some(words(&["bun", "test", "--timeout", "0", "./a.test.ts", "./b.test.ts"]))
  );
  assert_eq!(Bun.script_command("check"), Some(words(&["bun", "run", "check"])));

  let js = words(&["a.test.mjs"]);

  assert!(Node.test_naming().contains(&"**/*.test.mjs"));
  assert_eq!(Node.test_command(&js, &[]), Some(words(&["node", "--test", "a.test.mjs"])));
  assert_eq!(
    Node.test_command(&js, &words(&["--test-timeout", "100"])),
    Some(words(&["node", "--test", "--test-timeout", "100", "a.test.mjs"]))
  );
  assert_eq!(Node.script_command("check"), Some(words(&["npm", "run", "check"])));

  // A browser file is a bun file, its files declared rather than named; Cargo and the plain language run none.
  assert_eq!(Browser.test_command(&one, &[]), Bun.test_command(&one, &[]));
  assert!(Browser.test_naming().is_empty() && Browser.script_command("check").is_none());

  for language in [&Cargo as &dyn Language, PLAIN] {
    assert!(language.test_naming().is_empty(), "{}", language.name());
    assert_eq!(language.test_command(&one, &[]), None, "{}", language.name());
    assert_eq!(language.script_command("check"), None, "{}", language.name());
  }
}

// "bun hands each file as a path, since any other word is a filter it matches within every file's path"
#[test]
fn bun_hands_each_file_as_a_path_and_leaves_one_already_written_as_one() {
  assert_eq!(
    Bun.test_command(&words(&["unit/a.test.ts", "./b.test.ts", "../c.test.ts", "/abs/d.test.ts"]), &[]),
    Some(words(&[
      "bun",
      "test",
      "--parallel",
      "--timeout",
      "0",
      "./unit/a.test.ts",
      "./b.test.ts",
      "../c.test.ts",
      "/abs/d.test.ts"
    ]))
  );
}

// "a test file runs from the nearest folder at or above it inside the repository holding its language's
// configuration, else from the root"
#[test]
fn a_test_file_runs_from_the_nearest_folder_holding_its_configuration_else_the_root() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path().join("repo");

  for folder in ["tests/ts", "tests/ts/deep/own", "tests/rs"] {
    std::fs::create_dir_all(root.join(folder)).unwrap();
  }

  std::fs::write(root.join("tests/ts/bunfig.toml"), "").unwrap();
  std::fs::write(root.join("tests/ts/deep/own/bunfig.toml"), "").unwrap();
  // Above the repository, which no file of it runs from.
  std::fs::write(dir.path().join("bunfig.toml"), "").unwrap();

  let folder = |language: &dyn Language, file: &str| run_folder(language, &root, file);

  assert_eq!(folder(&Bun, "tests/ts/a.test.ts"), Path::new("tests/ts"));
  assert_eq!(folder(&Bun, "tests/ts/deep/b.test.ts"), Path::new("tests/ts"));
  assert_eq!(folder(&Bun, "tests/ts/deep/own/c.test.ts"), Path::new("tests/ts/deep/own"));
  assert_eq!(folder(&Browser, "tests/ts/browser/d.test.ts"), Path::new("tests/ts"));
  assert_eq!(folder(&Bun, "tests/rs/e.test.ts"), Path::new(""));
  assert_eq!(folder(&Bun, "../f.test.ts"), Path::new(""));
  assert_eq!(folder(&Node, "tests/ts/g.test.mjs"), Path::new(""));

  // The root's own configuration is the root.
  std::fs::write(root.join("bunfig.toml"), "").unwrap();
  assert_eq!(folder(&Bun, "tests/rs/e.test.ts"), Path::new(""));
}

#[test]
fn a_cargo_command_that_tests_checks_or_lints_may_run_elsewhere() {
  for line in [
    &["test", "-p", "core"][..],
    &["+stable", "check", "--workspace", "--all-targets"],
    &["--locked", "clippy", "--", "-D", "warnings"],
    &["nextest", "run"],
  ] {
    assert!(cargo_placeable(&words(line)), "{line:?}");
  }
}

#[test]
fn a_cargo_command_whose_product_is_read_here_stays() {
  for line in [
    &["build", "--release"][..],
    &["run", "--bin", "tool"],
    &["test", "--no-run"],
    &["fmt", "--check"],
    &[],
  ] {
    assert!(!cargo_placeable(&words(line)), "{line:?}");
  }
}

#[test]
fn compile_only_is_taken_where_the_diagnostics_are_the_whole_product() {
  for line in [
    &["check"][..],
    &["+stable", "clippy", "--", "-D", "warnings"],
    &["--locked", "build", "--release"],
    &["d"],
    &["test", "-p", "core", "--no-run"],
    &["bench", "--no-run"],
    &["nextest", "run", "--no-run"],
  ] {
    assert!(cargo_compile_only(&words(line)), "{line:?}");
  }

  for line in [
    &["test"][..],
    &["test", "--", "--no-run"],
    &["bench"],
    &["nextest", "run"],
    &["run", "--bin", "tool"],
    &["fmt"],
    &["prune"],
    &[],
  ] {
    assert!(!cargo_compile_only(&words(line)), "{line:?}");
  }
}

// "the test files that held a failed test ... none where no file can be given every failure": bun names the
// files above its `(fail)` lines only where they account for every failure and error its counts give.
#[test]
fn bun_names_the_failed_files_only_where_they_account_for_every_failure() {
  let two_files = lines(&[
    "tests/a.test.ts:",
    "(fail) fails here [0.12ms]",
    "",
    "tests/c.test.ts:",
    "(fail) c fails [0.02ms]",
    "(fail) c fails again [0.02ms]",
    "",
    " 2 pass",
    " 3 fail",
  ]);
  let load_error = lines(&[
    "tests/a.test.ts:",
    "(fail) fails here [0.11ms]",
    "tests/d.test.ts:",
    "# Unhandled error between tests",
    "error: load breaks",
    " 2 pass",
    " 2 fail",
    " 1 error",
  ]);

  assert_eq!(Bun.failed_files(&two_files), ["tests/a.test.ts", "tests/c.test.ts"]);
  assert!(Bun.failed_files(&load_error).is_empty());
  assert!(Bun.failed_files(" 4 pass\n").is_empty());
  assert!(Cargo.failed_files(&two_files).is_empty());
}

// "the tests that result names as failed, none where no result stands, with the words that run only those
// tests": Cargo reads the harness's result and hands the names after `--exact`.
#[test]
fn cargo_names_the_failed_tests_of_its_result_and_runs_them_by_exact_name() {
  let ended = lines(&[
    "running 3 tests",
    "test store::holds ... ok",
    "test store::waits ... FAILED",
    "test store::retries ... FAILED",
    "",
    "failures:",
    "    store::waits",
    "    store::retries",
    "",
    "test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s",
  ]);
  let cut = lines(&["running 3 tests", "test store::holds ... ok"]);
  let passed = "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n";

  assert_eq!(Cargo.failed_tests(&ended), Some(words(&["store::waits", "store::retries"])));
  assert_eq!(Cargo.failed_tests(&cut), None);
  assert_eq!(Cargo.failed_tests(passed), Some(Vec::new()));
  assert_eq!(
    Cargo.exact_tests(&words(&["store::waits", "store::retries"])),
    Some(words(&["--exact", "store::waits", "store::retries"]))
  );
  assert_eq!(Bun.failed_tests(&ended), None);
  assert_eq!(Bun.exact_tests(&words(&["a"])), None);
}

// "the seconds its runner says its tests took, summed over every time it printed"
#[test]
fn the_runners_own_times_are_summed_and_an_output_naming_none_has_none() {
  let cargo = lines(&[
    "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.50s",
    "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 200.25s",
  ]);
  let bun = lines(&[
    "Ran 12 tests across 1 file. [500.00ms]",
    " 2 pass",
    "Ran 2 tests across 2 files. [3.00s]",
  ]);

  assert_eq!(Cargo.test_seconds(&cargo), Some(201.75));
  assert_eq!(Bun.test_seconds(&bun), Some(3.5));
  assert_eq!(Cargo.test_seconds(&bun), None);
  assert_eq!(Bun.test_seconds(&cargo), None);
  assert_eq!(Node.test_seconds(&bun), None);
}

#[test]
fn a_time_report_gives_each_whole_file_its_outermost_suite_s_seconds() {
  let report = r#"<testsuites time="9">
    <testsuite name="a.test.ts" file="a.test.ts" tests="2" failures="0" skipped="1" time="1.5">
      <testsuite name="in" file="a.test.ts" tests="2" failures="0" skipped="1" time="0.2"/>
    </testsuite>
    <testsuite file="sub/skipped.test.ts" tests="2" failures="0" skipped="2" time="0.1"/>
    <testsuite file="failed.test.ts" tests="1" failures="1" skipped="0" time="0.1"/>
  </testsuites>"#;
  let read: Vec<(String, Option<f64>)> =
    Bun.reported_files(report).into_iter().map(|one| (one.file, one.seconds)).collect();

  assert_eq!(
    read,
    [
      ("a.test.ts".to_owned(), Some(1.5)),
      ("sub/skipped.test.ts".to_owned(), None),
      ("failed.test.ts".to_owned(), None)
    ]
  );
  assert!(Bun.reported_files("<testsuites").is_empty());
}

#[test]
fn only_a_run_of_whole_files_that_exist_is_known_by_its_files() {
  let dir = tempfile::tempdir().unwrap();

  std::fs::create_dir_all(dir.path().join("tests/browser")).unwrap();

  for file in ["a.test.ts", "tests/browser/b.test.ts"] {
    std::fs::write(dir.path().join(file), "").unwrap();
  }

  let named = |command: &[&str]| named_tests_of(&LANGUAGES, &words(command), dir.path());

  assert_eq!(
    named(&["env", "A=1", "bun", "test", "--timeout", "0", "a.test.ts", "tests/browser/b.test.ts"]),
    Some(NamedTests {
      files: words(&["a.test.ts", "tests/browser/b.test.ts"]),
      at_once: AtOnce::One,
    })
  );
  assert_eq!(named(&["bun", "test", "--parallel=3", "a.test.ts"]).unwrap().at_once, AtOnce::Named(3));

  for unknown in [
    &["bun", "test"][..],
    &["bun", "test", "tests"],
    &["bun", "test", "a.test.ts", "gone.test.ts"],
    &["bun", "test", "-t", "adds", "a.test.ts"],
    &["bun", "test", "--test-name-pattern=adds", "a.test.ts"],
    &["bun", "test", "--rerun-each", "3", "a.test.ts"],
    &["bun", "test", "--shard=1/2", "a.test.ts"],
    &["bun", "test", "--coverage", "a.test.ts"],
    &["bun", "test", "--watch", "a.test.ts"],
    &["bun", "run", "test"],
  ] {
    assert_eq!(named(unknown), None, "{unknown:?}");
  }
}

#[test]
fn a_time_report_is_asked_for_only_where_the_caller_chose_none_and_the_files_run_whole() {
  let asked = |command: &[&str]| {
    timed_command_of(&LANGUAGES, &words(command), Path::new("/r.xml")).map(|(_, command)| command)
  };

  assert_eq!(
    asked(&["bun", "test", "--parallel", "tests"]),
    Some(words(&[
      "bun",
      "test",
      "--reporter=junit",
      "--reporter-outfile=/r.xml",
      "--parallel",
      "tests"
    ]))
  );
  assert_eq!(asked(&["bun", "test", "--reporter=dots", "a.test.ts"]), None);
  assert_eq!(asked(&["bun", "test", "-t", "adds", "a.test.ts"]), None);
  assert_eq!(asked(&["cargo", "test"]), None);
}

#[test]
fn a_run_of_named_test_files_or_a_filtered_cargo_test_runs_chosen_tests() {
  let dir = tempfile::tempdir().unwrap();

  std::fs::write(dir.path().join("a.test.ts"), "").unwrap();

  let narrows =
    |command: &[&str]| LANGUAGES.iter().any(|one| one.narrows_tests(&words(command), dir.path()));

  for chosen in [
    &["bun", "test", "-t", "adds", "a.test.ts"][..],
    &["cargo", "test", "adds"],
    &["cargo", "test", "-p", "core", "--test", "main", "--", "turn::"],
  ] {
    assert!(narrows(chosen), "{chosen:?}");
  }

  for whole in [
    &["bun", "test"][..],
    &["cargo", "test", "-p", "core", "--test", "main", "--", "--test-threads", "4"],
    &["cargo", "build", "adds"],
  ] {
    assert!(!narrows(whole), "{whole:?}");
  }
}

#[test]
fn a_built_test_binary_and_a_bun_test_are_read_as_tests_running() {
  let runs = |program: &str, command: &[&str]| {
    LANGUAGES
      .iter()
      .any(|language| language.runs_tests(Path::new(program), &words(command)))
  };
  let test_binary = "/build/target/debug/deps/memory_gate-0123456789abcdef";

  assert!(runs(test_binary, &[test_binary]));
  assert!(runs("/tools/bin/bun", &["bun", "test", "one.test.ts"]));

  for (program, command) in [
    (
      "/build/target/debug/build/sample-0123456789abcdef/build-script-build",
      "build-script-build",
    ),
    ("/toolchains/stable/bin/rustc", "rustc"),
    ("/build/target/debug/sample", "sample"),
  ] {
    assert!(!runs(program, &[command]), "{program}");
  }

  assert!(!runs("/tools/bin/bun", &["bun", "run", "check"]));
}

#[test]
fn a_test_run_is_told_from_a_build_and_a_check() {
  let runs = |line: &str| test_run_of(&LANGUAGES, &line.split(' ').map(str::to_owned).collect::<Vec<_>>());

  for line in [
    "cargo test",
    "cargo +nightly t -p one",
    "bun test",
    "bun test one.test.ts",
    "npm run test",
  ] {
    assert!(runs(line), "{line}");
  }

  for line in ["cargo build", "cargo clippy", "npm run build", "npm run typecheck", "sh -c true"] {
    assert!(!runs(line), "{line}");
  }
}

// Bun says each test's time on its result line; only one past the policy's seconds is kept as long, and a
// Cargo test first heard of as still running keeps being timed until its result.
#[test]
fn a_long_test_is_read_off_the_runners_lines() {
  let mut clock = TestClock::default();

  assert_eq!(clock.read("(pass) quick one [12.50ms]"), None);

  let long = clock.read("(fail) slow one [42.10s]").expect("a long test");

  assert_eq!((long.name.as_str(), long.seconds, long.since), ("slow one", 42, None));

  let running = clock.read("test a::slow has been running for over 60 seconds").expect("still running");

  assert!(running.since.is_some() && running.seconds >= 60);

  let ended = clock.read("test a::slow ... ok").expect("its end");

  assert!(ended.since.is_none() && ended.seconds >= 60);
}
