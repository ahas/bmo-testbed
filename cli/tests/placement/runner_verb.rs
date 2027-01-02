//! One job of a plan as a runner runs it (docs/boundary.md, 「`runner`」).

use std::path::Path;

use bmo_testbed_cli::runner::{JobResult, Plan, PlanJob, PlanRepository, PlanTestbed, PlanTools};

use crate::stand::{Ran, checkout, ended, git, testbed, with_toolchain};

fn words(given: &[&str]) -> Vec<String> {
  given.iter().map(|word| (*word).to_owned()).collect()
}

fn committed(dir: &Path) -> String {
  let done = std::process::Command::new("git")
    .arg("-C")
    .arg(dir)
    .args(["rev-parse", "HEAD"])
    .output()
    .unwrap();

  String::from_utf8(done.stdout).unwrap().trim().to_owned()
}

fn repository(dir: &Path, declared: &str, file: &str, holds: &str) -> (String, String) {
  checkout(dir, declared);
  std::fs::write(dir.join(file), holds).unwrap();
  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "word"]);
  (format!("file://{}", dir.display()), committed(dir))
}

// The job of a plan of two repositories whose command stands in one and reads the other, run by the binary
// with a home of its own.
fn job(dir: &Path, script: &str, programs: &[&str]) -> (Ran, JobResult, String) {
  job_declaring(dir, "testbed = 0\n", script, programs)
}

fn job_declaring(dir: &Path, declared: &str, script: &str, programs: &[&str]) -> (Ran, JobResult, String) {
  job_of(dir, declared, &["sh", "-c", script], programs)
}

fn job_of(dir: &Path, declared: &str, command: &[&str], programs: &[&str]) -> (Ran, JobResult, String) {
  let (main_url, main_commit) = repository(&dir.join("main"), declared, "own", "own\n");
  let (side_url, side_commit) = repository(&dir.join("side"), "testbed = 0\n", "word", "beside\n");
  let placed = |url: String, commit: String, at: &str| PlanRepository {
    url,
    commit,
    at: at.to_owned(),
  };
  let plan = Plan {
    testbed: PlanTestbed {
      commit: "0".repeat(40),
      release: "https://example.org/bmo-testbed".to_owned(),
    },
    repositories: vec![
      placed(main_url, main_commit, "services/main"),
      placed(side_url, side_commit, "base/side"),
    ],
    main: "services/main".to_owned(),
    cache: "key".to_owned(),
    tools: PlanTools {
      rust: "1.0.0".to_owned(),
      bun: "1.0.0".to_owned(),
    },
    programs: words(programs),
    browsers: Vec::new(),
    jobs: vec![PlanJob {
      command: words(command),
      share: Some("2/3".to_owned()),
      dir: None,
    }],
    keep: Vec::new(),
    holds: false,
  };
  run_plan(dir, &plan)
}

// The plan's one job run by the binary with a home and a Cargo home of its own, both empty at first.
fn run_plan(dir: &Path, plan: &Plan) -> (Ran, JobResult, String) {
  let home = dir.join("home");

  std::fs::create_dir_all(&home).unwrap();
  std::fs::write(dir.join("plan.json"), serde_json::to_string(plan).unwrap()).unwrap();

  let mut command = testbed(dir, &dir.join("data"), &["runner", "--plan", "plan.json", "--job", "0"]);

  with_toolchain(&mut command)
    .env("CARGO_HOME", dir.join("cargo-home"))
    .args(["--out", "out"])
    .env("HOME", &home)
    .env("PATH", format!("{}:{}", dir.join("bin").display(), std::env::var("PATH").unwrap()))
    .env("CI", "true")
    .env("GITHUB_ACTIONS", "true")
    .env("GITHUB_TOKEN", "withheld-value")
    .env("ACTIONS_RUNTIME_TOKEN", "withheld-value");
  std::os::unix::process::CommandExt::process_group(&mut command, 0);

  let done = ended(command.spawn().unwrap());
  let result = std::fs::read_to_string(dir.join("out/result.json")).unwrap();
  let output = std::fs::read_to_string(dir.join("out/output.log")).unwrap();

  (done, serde_json::from_str(&result).unwrap(), output)
}

#[test]
fn a_job_runs_beside_its_siblings_and_its_output_holds_no_secret() {
  let dir = tempfile::tempdir().unwrap();
  // Put together here, so this file holds no run of the shape.
  let token = format!("ghp_{}", "a1B2".repeat(9));
  let script = format!(
    "cat ../../base/side/word; echo {token} >&2; echo \"held [$GITHUB_TOKEN$ACTIONS_RUNTIME_TOKEN$GITHUB_ACTIONS$CI] share $BMO_TESTBED_SHARE seats $BMO_TESTBED_SEATS\"; exit 3"
  );

  let (done, result, output) = job(dir.path(), &script, &[]);

  assert_eq!(done.code, 3, "{}\n{output}", done.err);
  assert_eq!(
    (result.ran, result.code, result.share.as_deref()),
    (true, Some(3), Some("2/3")),
    "{output}"
  );
  assert_eq!(result.commits.len(), 2);
  assert!(output.contains("beside\n"), "{output}");
  assert!(output.contains("held [] share 2/3 seats 1"), "{output}");
  assert!(!output.contains(&token), "{output}");
  assert!(!done.out.contains("beside") && !done.err.contains(&token), "{}\n{}", done.out, done.err);
}

#[test]
fn a_runner_lacking_a_program_is_unfit_and_runs_nothing() {
  let dir = tempfile::tempdir().unwrap();

  let (done, result, output) = job(dir.path(), "echo ran", &["no-such-program-5909"]);

  assert_eq!(done.code, 75, "{}", done.err);
  assert_eq!((result.ran, result.code), (false, None));
  assert!(result.why.unwrap().contains("no-such-program-5909"));
  assert_eq!(output, "");
}

// "a setup line calling a program the runner has not is a lacking program, named"
#[test]
fn a_setup_that_finds_no_program_is_a_lacking_program() {
  let dir = tempfile::tempdir().unwrap();
  let declared = "testbed = 0\n[test]\nsetup = [\"no-such-program-5909 --version\"]\n";

  let (done, result, output) = job_declaring(dir.path(), declared, "echo ran", &[]);

  assert_eq!(done.code, 75, "{}\n{output}", done.err);
  assert_eq!((result.ran, result.lacks_program), (false, true), "{output}");
  assert!(result.why.unwrap().contains("no-such-program-5909"), "{output}");
}

#[test]
fn a_failed_command_names_the_programs_it_could_not_find_on_the_runner() {
  let dir = tempfile::tempdir().unwrap();
  // The second line names a program the runner has, the third reads a file that does not stand.
  let script = "sh -c no-such-program-5964; echo 'sh: 1: git: not found'; cat no-such-file; exit 1";

  let (done, result, output) = job(dir.path(), script, &[]);

  assert_eq!((done.code, result.ran, result.code), (1, true, Some(1)), "{output}");
  assert_eq!(result.unfound, ["no-such-program-5964"], "{output}");
}

#[test]
fn a_failed_command_names_the_libraries_it_could_not_open_on_the_runner() {
  let dir = tempfile::tempdir().unwrap();
  // The second library is one the runner's loader cache holds.
  let script = "for one in libno-such-6002.so.1 libc.so.6; do \
    echo \"$one: cannot open shared object file: No such file or directory\"; done; exit 1";

  let (done, result, output) = job(dir.path(), script, &[]);

  assert_eq!((done.code, result.ran, result.code), (1, true, Some(1)), "{output}");
  assert_eq!(result.unfound_libraries, ["libno-such-6002.so.1"], "{output}");
}

#[test]
fn a_command_that_could_not_start_its_browser_did_not_run_and_says_why() {
  // Each as Playwright prints it: after the call that failed, and inside the frame it draws.
  let said = [
    (
      "error: browserType.launch: Executable doesn't exist at /none/headless_shell",
      "Executable doesn't exist at /none/headless_shell",
    ),
    (
      "\u{2551} Host system is missing dependencies to run browsers.    \u{2551}",
      "Host system is missing dependencies to run browsers.",
    ),
  ];

  for (line, reason) in said {
    let dir = tempfile::tempdir().unwrap();
    let script = format!("cat <<'SAID'\n{line}\nSAID\nexit 1");

    let (done, result, output) = job(dir.path(), &script, &[]);
    let why = result.why.unwrap_or_default();

    assert_eq!(done.code, 75, "{}\n{output}", done.err);
    assert_eq!((result.ran, result.lacks_program, result.code), (false, true, None), "{output}");
    assert!(why.ends_with(reason), "{why}");
  }
}

#[test]
fn a_setup_that_failed_is_named_and_what_it_wrote_is_kept() {
  let dir = tempfile::tempdir().unwrap();
  // The word is put together by the shell, so the line quoting the command does not hold it.
  let declared = "testbed = 0\n[test]\nsetup = [\"printf 'bro%s\\\\n' ken >&2; exit 4\"]\n";

  let (done, result, output) = job_declaring(dir.path(), declared, "echo ran", &[]);
  let why = result.why.unwrap();

  assert_eq!(done.code, 75, "{}\n{output}", done.err);
  assert_eq!((result.ran, result.lacks_program), (false, false), "{output}");
  assert!(why.contains("setup FAILED") && why.contains("ken >&2; exit 4"), "{why}");
  assert!(output.contains("broken"), "{output}");
  assert!(
    !done.out.contains("broken") && !done.err.contains("broken"),
    "{}\n{}",
    done.out,
    done.err
  );
}

#[test]
fn a_check_not_handed_its_shared_versions_did_not_run_and_names_them() {
  let dir = tempfile::tempdir().unwrap();
  let declared = "testbed = 0\n[check]\nquick = [\"shared-versions\"]\n\n[check.shared_versions]\nrepository = \"left-out\"\n";
  let command = [env!("CARGO_BIN_EXE_bmo-testbed"), "check", "static", "--json"];

  let (done, result, output) = job_of(dir.path(), declared, &command, &[]);
  let why = result.why.unwrap_or_default();

  assert_eq!(done.code, 75, "{}\n{output}", done.err);
  assert_eq!((result.ran, result.lacks_program), (false, false), "{output}");
  assert!(why.contains("left-out"), "{why}\n{output}");
}

// Stand-ins for `dpkg-query` and `systemctl`: one package of one enabled service, whose state `state` holds.
fn service_of(dir: &Path, state: &str) {
  use std::os::unix::fs::PermissionsExt as _;

  let bin = dir.join("bin");

  std::fs::create_dir_all(&bin).unwrap();
  std::fs::write(dir.join("state"), state).unwrap();

  let units = "/usr/lib/systemd/system/sample.service\\n/usr/lib/systemd/system/sample@.service\\n";
  let shown = format!(
    "printf 'Type=notify\\nUnitFileState=enabled\\nActiveState=%s\\n' \"$(cat '{}')\"",
    dir.join("state").display()
  );

  for (name, script) in [("dpkg-query", format!("printf '{units}'")), ("systemctl", shown)] {
    std::fs::write(bin.join(name), format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
  }
}

const SERVED: &str = "testbed = 0\n[test]\npackages = [\"sample\"]\n";

#[test]
fn a_declared_package_s_service_that_is_down_runs_nothing_and_is_named() {
  let dir = tempfile::tempdir().unwrap();
  service_of(dir.path(), "failed");

  let (done, result, output) = job_declaring(dir.path(), SERVED, "echo ran", &[]);
  let why = result.why.unwrap_or_default();

  assert_eq!(done.code, 75, "{}\n{output}", done.err);
  assert_eq!((result.ran, result.code), (false, None));
  assert!(why.contains("sample.service"), "{why}");
  assert_eq!(output, "");
}

#[test]
fn a_service_that_stops_under_a_failing_command_is_named_and_a_standing_one_is_not() {
  let dir = tempfile::tempdir().unwrap();
  service_of(dir.path(), "active");
  let stops = format!("echo inactive > '{}'; exit 1", dir.path().join("state").display());

  let (_, result, output) = job_declaring(dir.path(), SERVED, &stops, &[]);
  let why = result.why.unwrap_or_default();

  assert_eq!((result.ran, result.code), (false, None), "{output}");
  assert!(why.contains("sample.service"), "{why}");

  let other = tempfile::tempdir().unwrap();
  service_of(other.path(), "active");
  let refused = "echo 'connect ECONNREFUSED 127.0.0.1:6379'; exit 1";

  let (_, result, output) = job_declaring(other.path(), SERVED, refused, &[]);

  assert_eq!((result.ran, result.code), (true, Some(1)), "{output}");
  assert_eq!(result.refused.iter().map(|one| one.port).collect::<Vec<_>>(), [Some(6379)], "{output}");
}

// A crate in a git repository of its own, standing in for one fetched over the network.
fn outside_crate(dir: &Path) -> String {
  std::fs::create_dir_all(dir.join("src")).unwrap();
  std::fs::write(dir.join("src/lib.rs"), "").unwrap();
  std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"outside\"\nversion = \"0.1.0\"\n").unwrap();
  git(dir, &["init", "-q", "-b", "main"]);
  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "crate"]);
  format!("git+file://{}", dir.display())
}

// A workspace at `dir` depending on that crate, locked with a Cargo home no job reads.
fn locked_workspace(dir: &Path, name: &str, source: &str, cargo_home: &Path) {
  let url = source.strip_prefix("git+").unwrap();

  std::fs::create_dir_all(dir.join("src")).unwrap();
  std::fs::write(dir.join("src/lib.rs"), "").unwrap();
  std::fs::write(
    dir.join("Cargo.toml"),
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n[dependencies]\noutside = {{ git = \"{url}\" }}\n[workspace]\n"),
  )
  .unwrap();
  lock(dir, cargo_home);
}

fn lock(dir: &Path, cargo_home: &Path) {
  let mut command = std::process::Command::new("cargo");
  let done = with_toolchain(&mut command)
    .args(["generate-lockfile", "--quiet"])
    .env("CARGO_HOME", cargo_home)
    .current_dir(dir)
    .output()
    .unwrap();

  assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

// A job of one repository holding a workspace at its top and one in a folder, both locking the outside crate.
fn locking_job(dir: &Path, command: &[&str], before_run: impl FnOnce()) -> (Ran, JobResult, String) {
  let source = outside_crate(&dir.join("outside"));
  let main = dir.join("main");

  checkout(&main, "testbed = 0\n");
  locked_workspace(&main, "top", &source, &dir.join("locking"));
  locked_workspace(&main.join("inner"), "inner", &source, &dir.join("locking"));
  git(&main, &["add", "."]);
  git(&main, &["commit", "-q", "-m", "locks"]);
  before_run();

  run_plan(dir, &plan_of(&[(&main, "services/main")], command))
}

// A plan of one job over repositories as committed, each placed at its folder; the first is the main one.
fn plan_of(repositories: &[(&Path, &str)], command: &[&str]) -> Plan {
  Plan {
    testbed: PlanTestbed {
      commit: "0".repeat(40),
      release: "https://example.org/bmo-testbed".to_owned(),
    },
    repositories: repositories
      .iter()
      .map(|(dir, at)| PlanRepository {
        url: format!("file://{}", dir.display()),
        commit: committed(dir),
        at: (*at).to_owned(),
      })
      .collect(),
    main: repositories[0].1.to_owned(),
    cache: "key".to_owned(),
    tools: PlanTools {
      rust: "1.0.0".to_owned(),
      bun: "1.0.0".to_owned(),
    },
    programs: Vec::new(),
    browsers: Vec::new(),
    jobs: vec![PlanJob {
      command: words(command),
      share: None,
      dir: None,
    }],
    keep: Vec::new(),
    holds: false,
  }
}

#[test]
fn a_command_building_offline_finds_every_locked_crate() {
  let dir = tempfile::tempdir().unwrap();
  let script = "cargo metadata --offline --locked --format-version 1 >/dev/null && \
    cargo metadata --offline --locked --format-version 1 --manifest-path inner/Cargo.toml >/dev/null && \
    git status --porcelain";

  let (done, result, output) = locking_job(dir.path(), &["sh", "-c", script], || {});

  assert_eq!((done.code, result.ran), (0, true), "{}\n{output}\n{:?}", done.err, result.why);
  assert!(!output.contains("Cargo.lock"), "{output}");
}

#[test]
fn a_locked_crate_that_cannot_be_fetched_leaves_the_runner_unfit() {
  let dir = tempfile::tempdir().unwrap();
  let outside = dir.path().join("outside");

  let (done, result, output) = locking_job(dir.path(), &["echo", "ran"], || {
    std::fs::remove_dir_all(&outside).unwrap();
  });
  let why = result.why.unwrap_or_default();

  assert_eq!(done.code, 75, "{}\n{output}", done.err);
  assert_eq!((result.ran, result.lacks_program, result.code), (false, false, None));
  assert!(why.contains("Cargo.lock"), "{why}");
  assert_eq!(output, "");
}

#[test]
fn a_sibling_whose_version_moved_past_the_lock_is_fetched_for_and_the_lock_put_back() {
  let dir = tempfile::tempdir().unwrap();
  let source = outside_crate(&dir.path().join("outside"));
  let main = dir.path().join("services/main");
  let side = dir.path().join("base/side");
  let sided = |version: &str| {
    let manifest = format!("[package]\nname = \"side\"\nversion = \"{version}\"\n");

    std::fs::write(side.join("Cargo.toml"), manifest).unwrap();
  };

  checkout(&side, "testbed = 0\n");
  std::fs::create_dir_all(side.join("src")).unwrap();
  std::fs::write(side.join("src/lib.rs"), "").unwrap();
  sided("0.1.0");
  checkout(&main, "testbed = 0\n");
  locked_workspace(&main, "top", &source, &dir.path().join("locking"));

  let manifest = std::fs::read_to_string(main.join("Cargo.toml"))
    .unwrap()
    .replace("[workspace]", "side = { path = \"../../base/side\" }\n[workspace]");

  std::fs::write(main.join("Cargo.toml"), manifest).unwrap();
  lock(&main, &dir.path().join("locking"));
  git(&main, &["add", "."]);
  git(&main, &["commit", "-q", "-m", "lock"]);
  sided("0.2.0");
  git(&side, &["add", "."]);
  git(&side, &["commit", "-q", "-m", "moved"]);

  let repositories = [(main.as_path(), "services/main"), (side.as_path(), "base/side")];
  let plan = plan_of(&repositories, &["git", "status", "--porcelain"]);
  let (done, result, output) = run_plan(dir.path(), &plan);

  assert_eq!((done.code, result.ran), (0, true), "{}\n{output}\n{:?}", done.err, result.why);
  assert!(!output.contains("Cargo.lock"), "{output}");
}
