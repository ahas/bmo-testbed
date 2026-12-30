//! The commands a deployment runs on this machine, its steps and the service hands.

use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use bmo_testbed_core::memory::RunEnd;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::silence::{Output, Silence, Watch};
use bmo_testbed_core::step_fence::{StepFence, Stepped, over_ceiling_line, start_in};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  FRONT_VARIABLE, Lane, NOT_RUN_EXIT_CODE, Race, StaysKind, TurnAsk, process_env, take_turn_moving,
};
use serde_json::Value;

use super::{Laying, iso};
use crate::console::{ConsoleHands, MachineConsole};
use crate::release::{LiveProcess, live_processes};
use crate::rollback::ServiceHands;
use crate::run::{Ran, run_quiet, words};
use crate::tree::binary_restarts;
use crate::unit::last_chars;

/// A step of the run's own or a declared one: its id, its words, where it runs, and the lane whose turn it
/// takes. It runs until it ends, or, holding a lane's turn, until it writes nothing for the silence limit.
#[derive(Debug, Clone)]
pub struct StepAsk {
  pub id: String,
  pub command: Vec<String>,
  pub cwd: PathBuf,
  pub lane: Option<Lane>,
  /// The variables the step is handed beside the process's own.
  pub env: Vec<(String, String)>,
  /// Whether the step builds, which runs it in a fence of its own.
  pub build: bool,
  /// Why its turn says it runs here, under a placement order leaving this machine out.
  pub stays: Option<StaysKind>,
}

/// What a step came to: its code, 75 where its turn did not come; how long it waited and ran; and the start of
/// what it said.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRan {
  pub code: i64,
  pub waited_seconds: f64,
  pub ran_seconds: f64,
  pub said: String,
}

/// What the run does outside its own trees: commands run to their end, the service manager's among them;
/// heavy steps; its lines; the moment; and the live processes a prune spares.
pub trait DeployHands {
  /// A command run to its end in a directory, its output gathered.
  fn run(&self, line: &[String], cwd: &Path) -> Ran;
  /// A step run to its end, in its lane's turn where it names one, ended as hung there once it falls silent.
  fn step(&self, ask: &StepAsk) -> StepRan;
  fn say(&self, line: &str);
  fn now_ms(&self) -> i64;
  /// The live processes of this account; none where they could not be read.
  fn live_processes(&self) -> Option<Vec<LiveProcess>>;
  /// What the console probe asks through: the machine's own unless a test stands one in.
  fn console(&self) -> &dyn ConsoleHands {
    &MachineConsole
  }
}

/// The hands of the machine the run stands on.
pub struct Machine;

// A child's output read to its end on a thread of its own, written on as it comes and counted into `heard`.
fn gathered(
  mut from: impl std::io::Read + Send + 'static,
  heard: Arc<AtomicU64>,
) -> std::thread::JoinHandle<Vec<u8>> {
  std::thread::spawn(move || {
    let mut all = Vec::new();
    let mut chunk = [0u8; 16 * 1024];

    while let Ok(read) = from.read(&mut chunk) {
      if read == 0 {
        break;
      }

      heard.fetch_add(read as u64, Ordering::Relaxed);
      let _ = std::io::Write::write_all(&mut std::io::stderr(), &chunk[..read]);
      all.extend_from_slice(&chunk[..read]);
    }

    all
  })
}

impl DeployHands for Machine {
  fn run(&self, line: &[String], cwd: &Path) -> Ran {
    run_quiet(line, Some(cwd))
  }

  fn step(&self, ask: &StepAsk) -> StepRan {
    let mut env = process_env();

    // A deployment stands at the front of every lane's line (docs/testbed.md, 「The front of the line」).
    env.insert(FRONT_VARIABLE.to_owned(), "1".to_owned());

    let say = |line: &str| eprintln!("{line}");
    let turn = ask.lane.map(|lane| {
      let asked = TurnAsk {
        command: ask.id.clone(),
        invocation: None,
        lane,
        say: &say,
        path: None,
        env: env.clone(),
        checkout: ask.cwd.to_string_lossy().into_owned(),
        poll: None,
        notice_seconds: None,
      };

      take_turn_moving(&asked, &Stop::default(), &ask.stays.map_or_else(Race::default, Race::kept))
    });
    let waited_seconds = turn.as_ref().map_or(0.0, |turn| turn.waited_seconds());

    if let Some(turn) = turn.as_ref().filter(|turn| !turn.had()) {
      return StepRan {
        code: i64::from(NOT_RUN_EXIT_CODE),
        waited_seconds,
        ran_seconds: 0.0,
        said: turn.words(),
      };
    }

    let started = Instant::now();
    let heard = Arc::new(AtomicU64::new(0));
    // A step holding a lane's turn is watched for silence; one that holds none runs until it ends.
    let output = if turn.is_some() {
      Output::Read(Arc::clone(&heard))
    } else {
      Output::Files(Vec::new())
    };
    let watch = Watch::new(output, Silence::at(&ask.cwd));
    let mut command = crate::run::command(&ask.command, Some(&ask.cwd));

    command
      .envs(ask.env.iter().map(|(key, value)| (key, value)))
      .envs(turn.as_ref().and_then(|turn| turn.held_variable()))
      .envs(watch.variable())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .process_group(0);

    let fence = ask.build.then(|| StepFence::open_for(&ask.id)).flatten();
    let step = ask.build.then(|| Stepped {
      name: &ask.id,
      fence: fence.as_ref(),
    });
    let mut child = match start_in(&mut command, step) {
      Ok(child) => child,
      Err(why) => {
        return StepRan {
          code: 127,
          waited_seconds,
          ran_seconds: 0.0,
          said: why.to_string(),
        };
      }
    };
    let out = gathered(child.stdout.take().expect("the output is piped"), Arc::clone(&heard));
    let err = gathered(child.stderr.take().expect("the errors are piped"), heard);
    // The step is waited for until it ends, however long that takes while it writes.
    let waited = watch.wait(&mut child, &ask.command.join(" "));
    let said = format!(
      "{}{}",
      String::from_utf8_lossy(&out.join().unwrap_or_default()),
      String::from_utf8_lossy(&err.join().unwrap_or_default())
    );

    // What a step said is quoted from its end, since a command says why it failed last. A step ended as hung
    // says so first, ahead of all it had written before it fell silent.
    let quoted = last_chars(said.trim(), DEPLOY.numbers.quoted_chars);

    let code = waited.code().map_or(1, i64::from);

    if let Some(hung) = &waited.hung {
      eprintln!("{hung}");
    }

    // A build that met its fence's ceiling says so ahead of what it wrote.
    let over = fence
      .as_ref()
      .filter(|_| code != 0)
      .and_then(|fence| over_ceiling_line(fence, &ask.id, &RunEnd::from(&waited).words()));
    let said = over.into_iter().chain(waited.hung).chain([quoted]).collect::<Vec<_>>().join("\n");

    StepRan {
      code,
      waited_seconds,
      ran_seconds: started.elapsed().as_secs_f64(),
      said,
    }
  }

  fn say(&self, line: &str) {
    println!("{line}");
  }

  fn now_ms(&self) -> i64 {
    bmo_testbed_core::queue::now_ms()
  }

  fn live_processes(&self) -> Option<Vec<LiveProcess>> {
    live_processes(Path::new("/proc"))
  }
}

pub(super) fn now_ms() -> i64 {
  bmo_testbed_core::queue::now_ms()
}

// Git's NUL-separated listing as paths; none where git refused.
pub(super) fn listed(ran: Ran) -> Vec<String> {
  if !ran.ok {
    return Vec::new();
  }

  ran.out.split('\0').filter(|path| !path.is_empty()).map(str::to_owned).collect()
}

// A path the declaration names under the data root.
pub(super) fn under_data(data_root: &Path, path: &Path) -> PathBuf {
  if path.is_absolute() { path.to_path_buf() } else { data_root.join(path) }
}

// The units of a commit's tracked files the declaration's globs reach, every one where it names none: its
// services, timers and slices.
pub fn unit_files(tracked: &[String], globs: Option<&[String]>) -> Vec<String> {
  let patterns: Vec<glob::Pattern> = globs
    .unwrap_or_default()
    .iter()
    .filter_map(|one| glob::Pattern::new(one).ok())
    .collect();

  tracked
    .iter()
    .filter(|path| [".service", ".timer", ".slice"].iter().any(|suffix| path.ends_with(suffix)))
    .filter(|path| globs.is_none() || patterns.iter().any(|pattern| pattern.matches(path)))
    .cloned()
    .collect()
}

/// The binary targets of a Cargo workspace, read off what `cargo metadata` prints, each once in name order.
pub fn workspace_binaries(metadata: &str) -> Result<Vec<String>, String> {
  let read: Value = serde_json::from_str(metadata).map_err(|why| why.to_string())?;
  let mut found: Vec<String> = read["packages"]
    .as_array()
    .into_iter()
    .flatten()
    .flat_map(|package| package["targets"].as_array().into_iter().flatten())
    .filter(|target| target["kind"].as_array().is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin")))
    .filter_map(|target| target["name"].as_str().map(str::to_owned))
    .collect();

  found.sort();
  found.dedup();
  Ok(found)
}

/// The Cargo release build of every package in the workspace, at the profile and target directory the
/// declaration names.
pub fn release_build(profile: &str, target: &Path) -> Vec<String> {
  let mut command =
    words(["cargo", "build", "--workspace", "--locked", "--profile", profile, "--target-dir"]);

  command.push(target.to_string_lossy().into_owned());
  command
}

// The services, through the run's hands.
pub(super) struct Services<'a> {
  pub(super) run: &'a Laying<'a>,
  pub(super) bot: String,
  /// The binaries whose bytes differ between the failed release and the one rolled back to.
  pub(super) differing: Vec<String>,
  pub(super) bound: Vec<(String, String)>,
}

impl ServiceHands for Services<'_> {
  fn stop(&self) -> bool {
    self.run.systemctl(&["stop", &self.bot]).ok
  }

  fn restart(&self) -> bool {
    self.run.systemctl(&["daemon-reload"]);

    // The units restarted onto a file written now are restarted back onto the release left standing.
    let due = if self.run.wrote.get() {
      self.bound.iter().map(|(unit, _)| unit.clone()).collect()
    } else {
      binary_restarts(&self.bound, &self.differing, &[])
    };

    for unit in due {
      self.run.systemctl(&["restart", &unit]);
    }

    self.run.systemctl(&["reset-failed", &self.bot]);
    self.run.systemctl(&["restart", &self.bot]).ok
  }

  async fn answers(&self) -> bool {
    self.run.came_up(&self.bot).await.is_none()
  }

  fn say(&self, line: &str) {
    self.run.hands.say(line);
  }

  fn now_iso(&self) -> String {
    iso(self.run.hands.now_ms())
  }
}
