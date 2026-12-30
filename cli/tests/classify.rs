//! The `classify` verb (docs/boundary.md, 「The verbs」; docs/testbed.md, 「A shell hook sends a harness's heavy
//! command to it」): a heavy command found wherever the shell puts it and answered with the line that runs
//! it in the testbed, and a light one, a run of the testbed and a command taking the turn itself let
//! through.

use std::path::Path;

use bmo_testbed_cli::classify::{Heavy, TakesTurn, heavy_command, instead};
use bmo_testbed_core::languages::LANGUAGES;
use bmo_testbed_core::missing::MACHINE_VARIABLE;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::turn::Lane;

use crate::placement::order::holding;
use crate::stand::{ran, testbed};

fn heavy(line: &str) -> Option<Heavy> {
  heavy_in(Path::new("/nonexistent"), line)
}

fn heavy_in(folder: &Path, line: &str) -> Option<Heavy> {
  heavy_command(line, &LANGUAGES, &[TakesTurn::read("tool cargo").unwrap()], Some(folder))
}

fn manifest(folder: &Path, scripts: serde_json::Value) {
  std::fs::create_dir_all(folder).unwrap();
  std::fs::write(folder.join("package.json"), serde_json::json!({ "scripts": scripts }).to_string())
    .unwrap();
}

fn words_of(line: &str) -> Option<String> {
  heavy(line).map(|heavy| heavy.command.join(" "))
}

// "text run as a command is read as a command too", as deep as the policy names and no deeper
#[test]
fn text_run_as_a_command_is_read_as_deep_as_the_policy_names() {
  // Each level handed to `eval` in single quotes, a quote inside it closed, escaped and opened again.
  let nested = |depth: usize| {
    (0..depth).fold("cargo build".to_owned(), |line, _| format!("eval '{}'", line.replace('\'', r"'\''")))
  };
  let most = VERBS.classify.depth_most;

  assert_eq!(words_of(&nested(most)).as_deref(), Some("cargo build"));
  assert_eq!(words_of(&nested(most + 1)), None);
}

// "is refused with the line that runs it there, wherever the shell puts it"
#[test]
fn a_heavy_command_is_found_wherever_the_shell_puts_it() {
  assert_eq!(words_of("cd hub && cargo test --offline").as_deref(), Some("cargo test --offline"));
  assert_eq!(
    words_of("RUST_LOG=1 timeout 500 cargo clippy --workspace").as_deref(),
    Some("cargo clippy --workspace")
  );
  assert_eq!(words_of("bash -c 'npm test'").as_deref(), Some("npm test"));
  assert_eq!(words_of("echo $(bun run build)").as_deref(), Some("bun run build"));
  assert_eq!(
    words_of("cargo fmt --all --check && bunx tsc --noEmit").as_deref(),
    Some("bunx tsc --noEmit")
  );
  assert_eq!(words_of("eval 'cargo build'").as_deref(), Some("cargo build"));
  assert_eq!(words_of("T='cargo test'; $T -p core").as_deref(), Some("cargo test -p core"));
  assert_eq!(words_of("export C=cargo; \"$C\" check").as_deref(), Some("cargo check"));
  assert_eq!(heavy("cargo nextest run").map(|heavy| heavy.language), Some("cargo"));
}

// "is let through once run through the testbed, and a light command is never refused"
#[test]
fn a_light_command_a_run_of_the_testbed_and_one_taking_the_turn_itself_are_let_through() {
  for line in [
    "bmo-testbed run -- cargo test",
    "/deploy/bin/bmo-testbed run --narrow -- cargo test",
    "bun test --parallel server/a.test.ts",
    "bun test --parallel server/sample.test.ts > /tmp/sample.log 2>&1",
    "cargo fmt --all --check",
    "bun scripts/cargo.ts clippy --workspace",
    "tool cargo test -p core",
    "/deploy/bin/tool --quiet cargo test",
    "cat <<'EOF'\ncargo test\nEOF",
    "echo 'open",
  ] {
    assert_eq!(heavy(line), None, "{line}");
  }

  // A command opening some other way is read as any other, and what it hands a shell with it.
  assert!(heavy("tool other; sh -c 'cargo test'").is_some());
}

// "the line to run instead is the testbed's own run, the command's words quoted as the shell reads them"
#[test]
fn the_line_to_run_instead_is_the_testbeds_own_run_of_the_same_words() {
  let line = instead(&Heavy {
    language: "cargo",
    command: ["cargo", "test", "--", "a b"].map(str::to_owned).to_vec(),
    holds: vec![None],
  });

  assert!(line.ends_with(" run -- cargo test -- 'a b'"), "{line}");
  assert_eq!(shlex::split(&line).unwrap()[1..], ["run", "--", "cargo", "test", "--", "a b"]);
}

// "answers light with 0, heavy with 1 and the line instead, and the same as JSON"
#[test]
fn the_binary_answers_thin_or_as_json_with_its_code() {
  let dir = tempfile::tempdir().unwrap();
  let classify =
    |words: &[&str]| ran(&mut testbed(dir.path(), dir.path(), &[&["classify"][..], words].concat()));
  let light = classify(&["ls -la"]);
  let thin = classify(&["cd x && cargo test"]);
  let json = classify(&["--json", "cargo test"]);
  let read: serde_json::Value = serde_json::from_str(&json.out).unwrap();
  let taken = classify(&["--takes-turn", "tool cargo", "tool cargo test"]);

  assert_eq!((light.code, light.out.as_str()), (0, "light\n"));
  assert_eq!(thin.code, 1);
  assert!(
    thin.out.starts_with("heavy cargo\n") && thin.out.trim_end().ends_with(" run -- cargo test"),
    "{}",
    thin.out
  );
  assert_eq!(json.code, 1);
  assert_eq!(read["heavy"], true);
  assert_eq!(read["language"], "cargo");
  assert_eq!(read["command"], serde_json::json!(["cargo", "test"]));
  assert!(read["instead"].as_str().unwrap().ends_with(" run -- cargo test"));
  assert_eq!(taken.code, 0);
  assert_eq!(classify(&["--takes-turn", "'open", "ls"]).code, 2);
  assert_eq!(classify(&[]).code, 2);
}

#[test]
fn a_package_script_the_names_say_nothing_of_is_read_by_its_text_in_the_folder_it_runs_in() {
  let dir = tempfile::tempdir().unwrap();
  let root = std::fs::canonicalize(dir.path()).unwrap();

  manifest(
    &root,
    serde_json::json!({
      "module": "vite build", "generate": "nuxi generate", "again": "bun run module",
      "test": "bun test", "build": "nuxi build",
    }),
  );
  manifest(
    &root.join("client"),
    serde_json::json!({ "generate": "openapi-typescript api.json", "dev": "nuxi dev", "site": "astro build" }),
  );
  std::fs::create_dir_all(root.join("src")).unwrap();

  let found = |line: &str| heavy_in(&root, line).map(|heavy| heavy.command.join(" "));

  for (line, command) in [
    ("bun run module", "bun run module"),
    ("npm run generate", "npm run generate"),
    ("bun run again", "bun run again"),
    ("bun --cwd client run site", "bun --cwd client run site"),
    ("bun run --cwd=client site", "bun run --cwd=client site"),
    ("cd src && yarn module", "yarn module"),
    ("cd client && bun run generate; cd .. && bun run generate", "bun run generate"),
    ("(cd client && bun run dev); bun run module", "bun run module"),
    ("cd client && cd .. && echo $(pnpm module)", "pnpm module"),
    ("npm run generate --prefix . ", "npm run generate --prefix ."),
  ] {
    assert_eq!(found(line).as_deref(), Some(command), "{line}");
  }

  for line in [
    "cd client && bun run generate",
    "bun --cwd client run generate",
    "bun run --cwd=client generate",
    "npm --prefix client run generate",
    "bun run dev --cwd client",
    "cd client && bun run dev",
    "cd - && bun run module",
    "cd \"$SOMEWHERE\" && bun run module",
    "pnpm --filter web run module",
    "bun run module --watch",
    "npm run module -- -w",
    "bun test a.test.ts",
    "bun build index.ts",
    "bun run build --watch",
    "bun run missing",
  ] {
    assert_eq!(found(line), None, "{line}");
  }
}

#[test]
fn the_line_to_run_instead_names_the_narrow_lane_where_all_it_holds_are_front_end_commands() {
  let dir = tempfile::tempdir().unwrap();

  manifest(
    dir.path(),
    serde_json::json!({ "module": "vue-tsc && vite build", "all": "vite build && cargo build" }),
  );

  let narrow = |line: &str| instead(&heavy_in(dir.path(), line).unwrap()).contains(" run --narrow -- ");

  for line in [
    "bun run typecheck",
    "bun run build",
    "bun run module",
    "bun run typecheck && cargo test",
  ] {
    assert!(narrow(line), "{line}");
  }

  for line in ["cargo test", "bun run test", "bun run all"] {
    assert!(!narrow(line), "{line}");
  }
}

// A Cargo verb's run that would wait on this machine is told why, through whatever filters its output; a line that
// would not wait, may go elsewhere or keeps itself here is told nothing.
#[test]
fn a_cargo_run_that_would_wait_here_is_told_why_before_it_runs() {
  let dir = tempfile::tempdir().unwrap();
  let stays = |line: &str| {
    let mut command = testbed(dir.path(), dir.path(), &["classify", "--json", line]);

    command
      .env("BMO_TESTBED_PLACEMENT", "http://127.0.0.1:9")
      .env("BMO_TESTBED_SEATS", "1")
      .env_remove(MACHINE_VARIABLE);

    let done = ran(&mut command);
    let read: serde_json::Value = serde_json::from_str(&done.out).expect(&done.err);

    read["stays"].as_str().map(str::to_owned)
  };
  let told = fill_marks(
    &LANES.placed.stays_build_compile_only,
    &[("command", "bmo-testbed cargo --compile-only test --no-run -p 'a b'")],
  );
  let waiting = "bmo-testbed cargo test --no-run -p 'a b' 2>&1 | grep error";

  assert_eq!(stays(waiting), None, "a seat stands free");

  let _held = holding(&dir.path().join("testbed.lock"), Lane::Wide);

  for line in [
    waiting,
    "bmo cargo test --no-run -p 'a b'",
    "bmo testbed cargo test --no-run -p 'a b'",
    "cd . && timeout 90 sh -c \"bmo-testbed cargo test --no-run -p 'a b' | tail -5\"",
  ] {
    assert_eq!(stays(line).as_deref(), Some(told.as_str()), "{line}");
  }

  for line in [
    "bmo-testbed cargo --compile-only test --no-run",
    "bmo-testbed cargo check",
    "bmo-testbed cargo fmt",
    "bmo-testbed cargo prune",
    "bmo-testbed run -- cargo build",
    "cargo build",
    "BMO_TESTBED_PLACED=1 bmo-testbed cargo build",
    "export BMO_TESTBED_PLACED=1; sh -c 'bmo-testbed cargo build'",
    "env BMO_TESTBED_PLACED=1 bmo-testbed cargo build",
  ] {
    assert_eq!(stays(line), None, "{line}");
  }
}
