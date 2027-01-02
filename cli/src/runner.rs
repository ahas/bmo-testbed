//! The `runner` verb (docs/boundary.md, 「`runner`」): one job of a plan run on a GitHub Actions runner. The
//! plan's repositories are placed under the bench at their commits, the job's command runs there through
//! `placed`, and its output, with every secret shape taken out, and what it came to are written to a folder.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bmo_testbed_client::CommandRun;
use bmo_testbed_core::declaration::Declaration;
use bmo_testbed_core::missing::{
  RefusedLine, missing_lines, refused_connections, unfound_libraries, unfound_programs, unstarted_browser,
};
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::turn::NOT_RUN_EXIT_CODE;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;
use bmo_testbed_suite::crates::{library_here, on_path};
use bmo_testbed_suite::once_more::flaky_record_path;
use bmo_testbed_suite::own_binary::running_testbed;
use bmo_testbed_suite::prune::disk_free_bytes;
use bmo_testbed_suite::share::SHARE_VARIABLE;
use serde::{Deserialize, Serialize};

use crate::data_root;
use crate::runner_crates::fetch_locked;
use crate::runner_services::served;
use crate::words::RunnerArgs;

pub(crate) const OUTPUT_NAME: &str = "output.log";
pub(crate) const RESULT_NAME: &str = "result.json";

/// What one push asks of the runners.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
  /// The testbed the runners run: its commit, and where its binary is downloaded.
  pub testbed: PlanTestbed,
  /// Every repository placed under the bench.
  pub repositories: Vec<PlanRepository>,
  /// The `at` of the repository each command runs in.
  pub main: String,
  /// The key of the dependency cache.
  pub cache: String,
  pub tools: PlanTools,
  /// Programs a job needs on the runner.
  #[serde(default)]
  pub programs: Vec<String>,
  /// Whether the first job brings back the list of what a runner has or can install.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub holds: bool,
  /// The versions of the browser package the commit's lockfiles lock, whose browsers a job is prepared with.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub browsers: Vec<String>,
  pub jobs: Vec<PlanJob>,
  /// Release tags a build of the testbed's binary leaves standing.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub keep: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanTestbed {
  pub commit: String,
  pub release: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRepository {
  pub url: String,
  pub commit: String,
  /// The folder under the bench it is placed at.
  pub at: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanTools {
  pub rust: String,
  pub bun: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanJob {
  pub command: Vec<String>,
  /// `<index>/<count>` where the command's tests are split over jobs.
  #[serde(default)]
  pub share: Option<String>,
  /// The folder of the main repository the command runs in, from its top.
  #[serde(default)]
  pub dir: Option<String>,
}

/// What a job came to, as `result.json` holds it.
#[derive(Debug, Serialize, Deserialize)]
pub struct JobResult {
  /// Whether the command ran to its own end; a runner unfit for it says why instead.
  pub ran: bool,
  /// The runner is unfit for want of a program, which holds for every run of this repository.
  #[serde(default)]
  pub lacks_program: bool,
  /// The programs a failed command said it could not find that are on no `PATH` of the runner. Whether that is
  /// the runner's want is for the sending machine to say, which knows what it has itself.
  #[serde(default)]
  pub unfound: Vec<String>,
  /// The shared libraries a failed command said it could not open that the runner's loader cache does not hold,
  /// read by the sending machine as `unfound` is.
  #[serde(default)]
  pub unfound_libraries: Vec<String>,
  /// The lines of a failed command's output saying a connection was refused, read by the sending machine too.
  #[serde(default)]
  pub refused: Vec<RefusedLine>,
  pub code: Option<i32>,
  pub why: Option<String>,
  pub share: Option<String>,
  /// Each placed folder and its commit.
  pub commits: Vec<(String, String)>,
  pub testbed: String,
  pub tools: Vec<(String, String)>,
  pub prepare_seconds: f64,
  pub run_seconds: f64,
  pub lowest_free_bytes: u64,
  /// Each test that passed only when run once more, with its unit.
  #[serde(default)]
  pub flaky: Vec<(String, String)>,
}

/// `runner`: the command's code, 75 where the runner could not run it, 2 where the plan does not read.
pub fn runner(args: &RunnerArgs) -> u8 {
  let said = &RUNNERS.words;
  let plan = match read_plan(&args.plan) {
    Ok(plan) => plan,
    Err(why) => {
      eprintln!("{}", fill_shown(&said.unread_plan, &[("path", &args.plan.display()), ("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };
  let Some(job) = plan.jobs.get(args.job) else {
    eprintln!("{}", fill_shown(&said.no_job, &[("job", &args.job)]));
    return REFUSED_EXIT_CODE;
  };
  let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) else {
    eprintln!("{}", said.no_home);
    return REFUSED_EXIT_CODE;
  };
  let bench = PathBuf::from(home).join(&RUNNERS.runner.bench);

  if let Some(outside) = plan.repositories.iter().find(|one| !stays_inside(&one.at)) {
    eprintln!("{}", fill_shown(&said.outside, &[("at", &outside.at)]));
    return REFUSED_EXIT_CODE;
  }

  if let Err(why) = std::fs::create_dir_all(&bench).and_then(|()| std::fs::create_dir_all(&args.out)) {
    eprintln!("{}", fill_shown(&said.unwritten, &[("path", &args.out.display()), ("why", &why)]));
    return REFUSED_EXIT_CODE;
  }

  let began = Instant::now();
  let lacks_program = plan.programs.iter().any(|program| on_path(program).is_none());
  let declaration = bench.join(&plan.main).join("testbed.toml");
  let unfit = fitness(&plan, &bench)
    .and_then(|()| place(&plan, &bench))
    .and_then(|()| fetch_locked(&bench.join(&plan.main)))
    .and_then(|()| served(&declaration));
  let mut result = JobResult {
    ran: false,
    lacks_program,
    unfound: Vec::new(),
    unfound_libraries: Vec::new(),
    refused: Vec::new(),
    code: None,
    why: unfit.err(),
    share: job.share.clone(),
    commits: plan.repositories.iter().map(|one| (one.at.clone(), one.commit.clone())).collect(),
    testbed: plan.testbed.commit.clone(),
    tools: versions(),
    prepare_seconds: began.elapsed().as_secs_f64(),
    run_seconds: 0.0,
    lowest_free_bytes: disk_free_bytes(&bench),
    flaky: Vec::new(),
  };
  let mut output = String::new();

  if result.why.is_none() {
    let started = Instant::now();
    let ended = run_job(&plan, job, &bench);

    result.run_seconds = started.elapsed().as_secs_f64();

    match ended {
      Ok(ended) => {
        output = redacted(&ended.output);
        result.lowest_free_bytes = result.lowest_free_bytes.min(ended.lowest_free_bytes);
        judge(&mut result, ended.code, &output, &declaration);
      }
      Err(why) => result.why = Some(fill_shown(&said.unstarted, &[("why", &why)])),
    }

    result.flaky = flaky_in(&flaky_record_path(&data_root()));
  }

  // A reason may quote what git or the system said.
  result.why = result.why.map(|why| redacted(&why));

  let written = std::fs::write(args.out.join(OUTPUT_NAME), &output).and_then(|()| {
    let text = serde_json::to_string_pretty(&result).map_err(std::io::Error::other)?;

    std::fs::write(args.out.join(RESULT_NAME), text)
  });

  if let Err(why) = written {
    eprintln!("{}", fill_shown(&said.unwritten, &[("path", &args.out.display()), ("why", &why)]));
    return NOT_RUN_EXIT_CODE;
  }

  result.code.map_or(NOT_RUN_EXIT_CODE, |code| u8::try_from(code).unwrap_or(1))
}

// What the command's end says of the runner and, where it says nothing against it, its code.
fn judge(result: &mut JobResult, code: i32, output: &str, declaration: &Path) {
  let said = &RUNNERS.words;

  if code != 0 {
    result.unfound = unfound_programs(output);
    result.unfound.retain(|program| on_path(program).is_none());
    result.unfound_libraries = unfound_libraries(output);
    result.unfound_libraries.retain(|library| !library_here(library));
    result.refused = refused_connections(output);

    // A service may have stopped under the command.
    if let Err(why) = served(declaration) {
      result.why = Some(why);
      return;
    }
  }

  // A browser the tests open and the runner cannot start says nothing of the code.
  if let Some(line) = (code != 0).then(|| unstarted_browser(output)).flatten() {
    result.lacks_program = true;
    result.why = Some(fill_shown(&said.no_browser, &[("line", &line)]));
    return;
  }

  // A command or a setup that found no program ends so, naming it on a line of its own.
  let missing = [i32::from(NOT_RUN_EXIT_CODE), 127]
    .contains(&code)
    .then(|| {
      let lines: Vec<&str> = output.lines().map(str::trim_start).collect();

      missing_lines(&lines.join("\n")).into_iter().next()
    })
    .flatten();

  if let Some(line) = missing {
    result.lacks_program = true;
    result.why = Some(line);
  } else if code == i32::from(NOT_RUN_EXIT_CODE) {
    // `placed` names what failed on an unindented line, with what that step wrote indented under it; a
    // `--json` run's last line is its result, which says no reason.
    let failed = output.lines().rev().find(|line| {
      !line.is_empty()
        && !line.starts_with(char::is_whitespace)
        && serde_json::from_str::<CommandRun>(line).is_err()
    });

    result.why = Some(failed.map_or_else(|| said.not_run.clone(), str::to_owned));
  } else {
    result.ran = true;
    result.code = Some(code);
  }
}

/// The tests a flaky record names, as `(test, unit)`, redacted.
pub fn flaky_in(record: &Path) -> Vec<(String, String)> {
  let text = std::fs::read_to_string(record).unwrap_or_default();

  text
    .lines()
    .filter_map(|line| serde_json::from_str::<FlakyLine>(line).ok())
    .flat_map(|line| line.tests)
    .map(|one| (redacted(&one.test), redacted(&one.file)))
    .collect()
}

#[derive(Deserialize)]
struct FlakyLine {
  tests: Vec<FlakyTest>,
}

#[derive(Deserialize)]
struct FlakyTest {
  file: String,
  test: String,
}

pub(crate) fn read_plan(path: &Path) -> Result<Plan, String> {
  let text = std::fs::read_to_string(path).map_err(|why| why.to_string())?;

  serde_json::from_str(&text).map_err(|why| why.to_string())
}

/// The repository's declaration as the pushed commit carries it; a commit without the file takes every
/// default.
pub(crate) fn read_declaration(path: &Path) -> Result<Declaration, String> {
  match std::fs::read_to_string(path) {
    Ok(text) => Declaration::parse(&path.display().to_string(), &text).map_err(|refusal| refusal.0),
    Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(Declaration::default()),
    Err(why) => Err(format!("{}: {why}", path.display())),
  }
}

fn stays_inside(at: &str) -> bool {
  !at.is_empty() && Path::new(at).components().all(|part| matches!(part, Component::Normal(_)))
}

pub(crate) fn redacted(text: &str) -> String {
  bmo_secret_shapes::redact(text, bmo_secret_shapes::MARKER).text.into_owned()
}

fn fitness(plan: &Plan, bench: &Path) -> Result<(), String> {
  let said = &RUNNERS.words;

  if let Some(program) = plan.programs.iter().find(|program| on_path(program).is_none()) {
    return Err(fill_shown(&said.no_program, &[("program", program)]));
  }

  let free = disk_free_bytes(bench);

  if free < RUNNERS.runner.free_disk_gigabytes * 1_000_000_000 {
    return Err(fill_shown(&said.no_disk, &[("free", &free)]));
  }

  Ok(())
}

fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
  let done = Command::new("git")
    .arg("-C")
    .arg(dir)
    .args(args)
    .stdin(Stdio::null())
    .output()
    .map_err(|why| why.to_string())?;

  if done.status.success() {
    Ok(())
  } else {
    Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
  }
}

// Each repository with its whole history and no blob but what its checkout reads, its main branch beside the
// commit, since checks compare with it.
fn place(plan: &Plan, bench: &Path) -> Result<(), String> {
  for one in &plan.repositories {
    let dir = bench.join(&one.at);
    let placed = std::fs::create_dir_all(&dir)
      .map_err(|why| why.to_string())
      .and_then(|()| git(&dir, &["init", "--quiet"]))
      .and_then(|()| git(&dir, &["remote", "add", "origin", &one.url]))
      .and_then(|()| {
        git(
          &dir,
          &[
            "fetch",
            "--quiet",
            "--filter=blob:none",
            "origin",
            "+refs/heads/main:refs/remotes/origin/main",
            &one.commit,
          ],
        )
      })
      .and_then(|()| git(&dir, &["checkout", "--quiet", "--detach", &one.commit]));

    placed.map_err(|why| {
      fill_shown(&RUNNERS.words.unplaced, &[("url", &one.url), ("commit", &one.commit), ("why", &why)])
    })?;
  }

  Ok(())
}

fn versions() -> Vec<(String, String)> {
  ["rustc", "bun"]
    .iter()
    .filter_map(|program| {
      let done = Command::new(program).arg("--version").stdin(Stdio::null()).output().ok()?;

      done
        .status
        .success()
        .then(|| ((*program).to_owned(), String::from_utf8_lossy(&done.stdout).trim().to_owned()))
    })
    .collect()
}

struct Ended {
  code: i32,
  output: String,
  lowest_free_bytes: u64,
}

fn withheld(name: &str) -> bool {
  let numbers = &RUNNERS.runner;

  numbers.withheld.iter().any(|one| one == name)
    || numbers.withheld_prefixes.iter().any(|prefix| name.starts_with(prefix.as_str()))
}

// The command as `placed` runs it, both its outputs on one pipe so they keep their order.
fn run_job(plan: &Plan, job: &PlanJob, bench: &Path) -> std::io::Result<Ended> {
  let checkouts: Vec<PathBuf> = plan.repositories.iter().map(|one| bench.join(&one.at)).collect();
  let mut command = Command::new(running_testbed());

  command.args(["placed", "--setup"]);

  for checkout in &checkouts {
    command.arg("--checkout").arg(checkout);
  }

  if let Some(dir) = &job.dir {
    command.args(["--dir", dir]);
  }

  command.arg("--").args(&job.command).current_dir(bench.join(&plan.main));

  for (name, _) in std::env::vars_os() {
    if withheld(&name.to_string_lossy()) {
      command.env_remove(name);
    }
  }

  command.envs(&RUNNERS.runner.set);

  match &job.share {
    Some(share) => command.env(SHARE_VARIABLE, share),
    None => command.env_remove(SHARE_VARIABLE),
  };

  let (mut reader, writer) = std::io::pipe()?;

  command.stdin(Stdio::null()).stdout(writer.try_clone()?).stderr(writer);

  let mut child = command.spawn()?;

  // The command holds the pipe's writing ends until it goes, and the reading ends only once none is held.
  drop(command);

  let (done, finished) = mpsc::channel::<()>();
  let watched = bench.to_path_buf();
  let look = Duration::from_secs(RUNNERS.runner.disk_look_seconds);
  let disk = std::thread::spawn(move || {
    let mut lowest = disk_free_bytes(&watched);

    while finished.recv_timeout(look) == Err(mpsc::RecvTimeoutError::Timeout) {
      lowest = lowest.min(disk_free_bytes(&watched));
    }

    lowest
  });
  let mut bytes = Vec::new();
  let read = reader.read_to_end(&mut bytes);
  let status = child.wait()?;

  drop(done);
  read?;

  Ok(Ended {
    code: status
      .code()
      .unwrap_or_else(|| 128 + std::os::unix::process::ExitStatusExt::signal(&status).unwrap_or(0)),
    output: String::from_utf8_lossy(&bytes).into_owned(),
    lowest_free_bytes: disk.join().unwrap_or(0),
  })
}
