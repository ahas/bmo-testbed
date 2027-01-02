//! The deploy run a declaration drives (docs/deploy.md, 「What the deploy run does, in order」), over a repository
//! with a remote of its own in temporary directories: the gate and the service manager stand-ins, every other
//! command real.

mod ahead;
mod build_tree;
mod built_ahead;
mod cancelling;
mod connection;
mod earlier_release;
mod failing;
mod following;
mod gate_left_out;
mod going_live;
mod holding;
mod restarting;
mod settings;
mod slow_check;
mod waiting;

use crate::stand::PATIENCE;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use bmo_testbed_client::{
  Deployment, DeploymentRollback, DeploymentState, PageQuery, RestartsQuery, StopCode, TestRun,
  TestRunKind, TestRunState,
};
use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::events::Hook;
use bmo_testbed_core::fence::user_bus_refusal;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::deploy_steps::DeployStep as OwnStep;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::process::user_bus;
use bmo_testbed_core::release_target::RELEASE_TARGET_MARK;
use bmo_testbed_core::slow_library::names_slow_library;
use bmo_testbed_core::step_fence::STEP_MARK;
use bmo_testbed_core::turn::Env;
use bmo_testbed_core::version::platform_day;
use bmo_testbed_deploy::console::{ConsoleHands, MachineConsole};
use bmo_testbed_deploy::deployment::{
  BuildAsk, BuildFallback, BuiltThere, DeployAsk, DeployHands, DeployPlaces, Gate, GateAsk, GateFault,
  GateFooting, GateOutcome, HereWork, LaidUnits, Machine, Passed, StepAsk, StepRan, SuitePassed, deploy,
  gate_ground, major_change, none_earlier, passed_before, release_build, version_major, workspace_binaries,
};
use bmo_testbed_deploy::expansion::{build_target, committed_tree, mirrored};
use bmo_testbed_deploy::line::{
  CancelMark, DeployLine, DeployTicket, FirstMark, MarkAsk, RootTurn, cancel_left as cancel_left_for,
  cancel_waiting, passed_by,
};
use bmo_testbed_deploy::pack::glibc_needed;
use bmo_testbed_deploy::progress::{Outcome, Stage, read_deploy_progress};
use bmo_testbed_deploy::release::{LiveProcess, release_dir};
use bmo_testbed_deploy::run::{Ran, run_quiet};
use bmo_testbed_deploy::tree::{read_deploy_record, short};
use bmo_testbed_record::{GatePass, Record, TestRunEnd};
use serde_json::Value;

use crate::console::Face;
use crate::stand::{must, symlink};

// What a stand-in's placed machine answers a build with, no tree of a source beside it.
fn there(machine: String) -> BuiltThere {
  BuiltThere {
    machine,
    trees: Vec::new(),
  }
}

// The service manager's stand-in, which says every unit runs, and the machine's own hands for the rest.
#[derive(Default)]
struct Hands {
  systemctl: RefCell<Vec<String>>,
  said: RefCell<Vec<String>>,
  /// Whether a restart of the `bot` service is refused.
  refuse_restart: bool,
  /// Whether systemd holds the `bot` service as one that gave up starting.
  gives_up: bool,
  /// What a `show` asking for units by their ids answers: other repositories' units.
  others: String,
  /// The service's console face the probe asks, where the declaration brings a console screen.
  console: Option<Face>,
  /// Where each line said is told as well, for a test reading the run while it runs.
  told: Option<std::sync::mpsc::Sender<String>>,
  /// Whether the release build is stood in for by one that leaves the record of a slow library.
  slow_build: bool,
  /// How many release builds were asked, where the first is stood in for by one that fails on state an
  /// earlier build left.
  left_state_builds: Option<std::cell::Cell<u32>>,
  /// How far the clock the deployment reads has been moved on.
  late_ms: std::sync::Arc<AtomicI64>,
}

impl DeployHands for Hands {
  fn run(&self, line: &[String], cwd: &Path) -> Ran {
    match line[0].as_str() {
      "systemctl" => {
        let asked = line[2..].join(" ");
        let refused = self.refuse_restart && asked.starts_with("restart ");

        self.systemctl.borrow_mut().push(asked.clone());

        Ran {
          ok: !refused,
          code: Some(i32::from(refused)),
          out: if asked.starts_with("show ") && asked.contains(" Id,") {
            self.others.clone()
          } else if asked.starts_with("show ") && self.gives_up {
            "ActiveState=failed\nSubState=failed\nMainPID=0\nNRestarts=0\nExecMainStatus=1".to_owned()
          } else if asked.starts_with("show ") {
            "ActiveState=active\nSubState=running\nMainPID=42\nNRestarts=0\nExecMainStatus=0".to_owned()
          } else {
            String::new()
          },
        }
      }
      "journalctl" | "systemd-run" => {
        self.systemctl.borrow_mut().push(line.join(" "));
        Ran {
          ok: true,
          code: Some(0),
          out: String::new(),
        }
      }
      _ => run_quiet(line, Some(cwd)),
    }
  }

  fn step(&self, ask: &StepAsk) -> StepRan {
    if self.slow_build && ask.id == OwnStep::CargoRelease.name() {
      return slow_build(&Path::new(ask.command.last().unwrap()).join("release"));
    }

    if let Some(asked) = &self.left_state_builds
      && ask.id == OwnStep::CargoRelease.name()
    {
      asked.set(asked.get() + 1);

      return left_state_build(&Path::new(ask.command.last().unwrap()).join("release"), asked.get() == 1);
    }

    Machine.step(ask)
  }

  fn say(&self, line: &str) {
    self.said.borrow_mut().push(line.to_owned());

    if let Some(told) = &self.told {
      let _ = told.send(line.to_owned());
    }
  }

  fn now_ms(&self) -> i64 {
    Machine.now_ms() + self.late_ms.load(Ordering::Relaxed)
  }

  fn live_processes(&self) -> Option<Vec<LiveProcess>> {
    Some(Vec::new())
  }

  fn console(&self) -> &dyn ConsoleHands {
    self
      .console
      .as_ref()
      .map_or(&MachineConsole as &dyn ConsoleHands, |face| face as &dyn ConsoleHands)
  }
}

// What a release build leaves in its profile directory: the `app` binary, and the record of a library whose
// compile took past the limit.
fn slow_build(built: &Path) -> StepRan {
  let unit = built.join(".fingerprint/app-0123456789abcdef");
  let invoked = SystemTime::now();
  let done = invoked + Duration::from_secs(SUITE.slow_library.seconds + 60);

  std::fs::create_dir_all(&unit).unwrap();
  std::fs::write(built.join("app"), "").unwrap();

  for (file, at) in [("invoked.timestamp", invoked), ("lib-app", done)] {
    std::fs::File::create(unit.join(file)).unwrap().set_modified(at).unwrap();
  }

  StepRan {
    code: 0,
    waited_seconds: 0.0,
    ran_seconds: 0.0,
    said: String::new(),
  }
}

// A release build that fails, recording metadata it cannot read, or that leaves the `app` binary.
fn left_state_build(built: &Path, failing: bool) -> StepRan {
  if failing {
    let unit = built.join(".fingerprint/app-0123456789abcdef");
    let said =
      r#"{"level":"error","message":"found invalid metadata files","code":{"code":"E0786"},"spans":[]}"#;

    std::fs::create_dir_all(&unit).unwrap();
    std::fs::write(unit.join("output-lib-app"), said).unwrap();
  } else {
    std::fs::create_dir_all(built).unwrap();
    std::fs::write(built.join("app"), "").unwrap();
  }

  StepRan {
    code: if failing { 101 } else { 0 },
    waited_seconds: 0.0,
    ran_seconds: 0.0,
    said: String::new(),
  }
}

// A gate that passes or fails as it is told.
struct Told(bool);

impl Gate for Told {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: self.0,
      reason: if self.0 { String::new() } else { "the suite failed: a.test.ts".to_owned() },
      flaky: if self.0 { vec![("a test".to_owned(), "a.test.ts".to_owned())] } else { Vec::new() },
      ..GateOutcome::default()
    }
  }
}

// A gate that says it has begun, then passes once it is let go or its letting go is dropped, as a deployment
// holding its turn runs a long gate.
struct HeldGate {
  begun: std::sync::mpsc::Sender<()>,
  go: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

impl Gate for HeldGate {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    let _ = self.begun.send(());
    let _ = self.go.lock().unwrap().recv();

    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }
}

// A held gate, the way to hear it has begun, and the way to let it go.
fn held_gate() -> (HeldGate, std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
  let (begun, has_begun) = std::sync::mpsc::channel();
  let (go, gone) = std::sync::mpsc::channel();

  (
    HeldGate {
      begun,
      go: std::sync::Mutex::new(gone),
    },
    has_begun,
    go,
  )
}

// The first line out of the channel given holding one of the words given. The test fails where the channel
// closes or `PATIENCE` passes first.
fn heard_until(heard: &std::sync::mpsc::Receiver<String>, words: &[&str]) -> String {
  let until = Instant::now() + PATIENCE;

  std::iter::from_fn(|| heard.recv_timeout(until.saturating_duration_since(Instant::now())).ok())
    .find(|line| words.iter().any(|word| line.contains(word)))
    .unwrap_or_else(|| panic!("waited in vain for one of {words:?}"))
}

// A repository with a remote, its declaration deploying a binary its build step makes and a `bot` service,
// with every place under one temporary directory.
struct Scene {
  dir: tempfile::TempDir,
  source: PathBuf,
}

impl Scene {
  fn new() -> Self {
    let scene = Self::empty();

    scene.write(
      "units/app.service",
      "[Service]\nExecStart=%h/live/deploy/bin/app\n\n[Install]\nX-BMO-Deploy=bot\n",
    );
    scene.declare("v1", "true");
    scene.push("first");
    scene
  }

  // A repository with a remote and a data root, nothing in it yet.
  fn empty() -> Self {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("origin.git");
    let source = dir.path().join("source");

    must(&["init", "--quiet", "--bare", "-b", "main", &origin.to_string_lossy()], dir.path());
    must(&["clone", "--quiet", &origin.to_string_lossy(), &source.to_string_lossy()], dir.path());
    std::fs::create_dir_all(dir.path().join("data")).unwrap();

    Self { dir, source }
  }

  fn at(&self, path: &str) -> PathBuf {
    self.dir.path().join(path)
  }

  fn write(&self, path: &str, text: &str) {
    let at = self.source.join(path);

    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
  }

  // The declaration, its build making a binary that says `version`, its health the command given.
  fn declare(&self, version: &str, health: &str) {
    self.write(
      "testbed.toml",
      &format!(
        r#"testbed = 0
name = "sample"

[build]
binaries = ["app"]

[[build.step]]
id = "make-app"
command = "mkdir -p target/release && printf 'echo {version}\n' > target/release/app"

[deploy]
root = "{live}"
data_root = "{data}"
health = "{health}"

[[deploy.step]]
id = "before"
command = "test -f bin/app"
phase = "before-flip"

[[deploy.step]]
id = "after"
command = "touch {after}"
phase = "after-health"

[deploy.backup]
"#,
        live = self.at("live").display(),
        data = self.at("data").display(),
        after = self.at("after-ran").display(),
      ),
    );
  }

  // A repository whose one Cargo workspace names a base library outside it, the library a repository of its
  // own whose main branch holds it, and nothing under the deploy root standing where either tree will read it.
  fn over_an_outside_tree() -> Self {
    let scene = Self::empty();

    scene.write(
      "Cargo.toml",
      "[workspace]\nresolver = \"2\"\nmembers = [\"app\"]\n\n[workspace.dependencies]\nbase-lib = { path = \"../base/text\" }\n",
    );
    scene.write(
      "app/Cargo.toml",
      "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nbase-lib = { workspace = true }\n",
    );
    scene.write("app/src/main.rs", "fn main() {}\n");
    scene.write(
      "units/app.service",
      "[Service]\nExecStart=%h/live/deploy/bin/app\n\n[Install]\nX-BMO-Deploy=bot\n",
    );
    scene.write(
      "testbed.toml",
      &format!(
        r#"testbed = 0
name = "sample"

[deploy]
root = "{live}"
data_root = "{data}"
health = "true"

[deploy.backup]
"#,
        live = scene.at("live").display(),
        data = scene.at("data").display(),
      ),
    );

    let base = scene.at("base/text");

    std::fs::create_dir_all(base.join("src")).unwrap();
    std::fs::write(
      base.join("Cargo.toml"),
      "[package]\nname = \"base-lib\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(base.join("src/lib.rs"), "").unwrap();
    must(&["init", "-q", "-b", "main"], &base);
    must(&["add", "."], &base);
    must(&["commit", "-q", "-m", "library"], &base);

    let lock = std::process::Command::new("cargo")
      .args(["generate-lockfile", "--offline"])
      .current_dir(&scene.source)
      .output()
      .unwrap();

    assert!(lock.status.success(), "{}", String::from_utf8_lossy(&lock.stderr));

    scene.push("first");
    scene
  }

  fn push(&self, message: &str) -> String {
    let git = |args: &[&str]| must(args, &self.source);

    git(&["add", "."]);
    git(&["commit", "--quiet", "-m", message]);
    git(&["push", "--quiet", "origin", "HEAD:main"]);
    git(&["rev-parse", "HEAD"])
  }

  fn env(&self) -> Env {
    Env::from([
      ("HOME".to_owned(), self.at("home").to_string_lossy().into_owned()),
      ("XDG_CONFIG_HOME".to_owned(), self.at("config").to_string_lossy().into_owned()),
    ])
  }

  // The hook writes down each event it is handed, and whether the progress record held the deployment's
  // ending as it ran.
  fn hook(&self) -> Hook {
    let events = self.at("events");
    let endings = self.at("endings");
    let progress = self.at("live/deploy-progress.json");

    Hook {
      command: Some(format!(
        "f() {{ cat >> {0}; echo >> {0}; if grep -q '\"outcome\"' {2}; then echo \"$1 ended\"; else echo \"$1 running\"; fi >> {1}; }}; f",
        events.display(),
        endings.display(),
        progress.display()
      )),
      time: PATIENCE,
      repository: Some("sample".to_owned()),
      root: Some(self.source.clone()),
    }
  }

  // For each event the hook was handed, in order, its name and whether the deployment had ended by then.
  fn endings(&self) -> Vec<String> {
    std::fs::read_to_string(self.at("endings"))
      .unwrap_or_default()
      .lines()
      .map(str::to_owned)
      .collect()
  }

  // The events the hook was handed, in order.
  fn events(&self) -> Vec<Value> {
    std::fs::read_to_string(self.at("events"))
      .unwrap_or_default()
      .lines()
      .filter(|line| !line.trim().is_empty())
      .map(|line| serde_json::from_str(line).unwrap())
      .collect()
  }

  fn names(&self) -> Vec<String> {
    self
      .events()
      .iter()
      .map(|event| event["event"].as_str().unwrap_or_default().to_owned())
      .collect()
  }

  fn run_with(&self, ask: &DeployAsk, gate: &dyn Gate, hands: &Hands, env: &Env) -> u8 {
    let repo = Repository::read(&self.source).unwrap();
    let places = DeployPlaces::of(&repo, env).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

    runtime.block_on(deploy(&repo, &places, ask, env, gate, hands, &self.hook()))
  }

  // A deployment asked from the checkout given rather than the scene's own.
  fn run_from(&self, checkout: &Path, ask: &DeployAsk, gate: &dyn Gate, hands: &Hands) -> u8 {
    let repo = Repository::read(checkout).unwrap();
    let places = DeployPlaces::of(&repo, &self.env()).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

    runtime.block_on(deploy(&repo, &places, ask, &self.env(), gate, hands, &self.hook()))
  }

  // A linked worktree of the scene's checkout at its head, as a job's checkout stands beside the primary one.
  fn job_checkout(&self, name: &str) -> PathBuf {
    let job = self.at(name);

    must(
      &["worktree", "add", "--quiet", "--detach", &job.to_string_lossy(), "HEAD"],
      &self.source,
    );
    job
  }

  fn run(&self, hands: &Hands) -> u8 {
    self.run_with(&DeployAsk::default(), &Told(true), hands, &self.env())
  }

  // A deployment on a clock that moves only while it waits, so its waits cost no time.
  fn run_paused(&self, ask: &DeployAsk, hands: &Hands) -> u8 {
    let repo = Repository::read(&self.source).unwrap();
    let places = DeployPlaces::of(&repo, &self.env()).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .start_paused(true)
      .build()
      .unwrap();

    runtime.block_on(deploy(&repo, &places, ask, &self.env(), &Told(true), hands, &self.hook()))
  }

  // The declaration's `quiet`, the script given, run from the release it is asked in.
  fn declare_quiet_script(&self, body: &str) {
    let script = self.at("quiet.sh");
    // A declaration that already names a quiet has it named afresh.
    let declared = std::fs::read_to_string(self.source.join("testbed.toml"))
      .unwrap()
      .lines()
      .filter(|line| !line.starts_with("quiet = "))
      .map(|line| format!("{line}\n"))
      .collect::<String>();

    std::fs::write(&script, body).unwrap();
    self.write(
      "testbed.toml",
      &declared.replace(
        "\n[[deploy.step]]\nid = \"before\"",
        &format!("quiet = \"sh {}\"\n\n[[deploy.step]]\nid = \"before\"", script.display()),
      ),
    );
  }

  fn run_paused_through(&self, ask: &DeployAsk, gate: &dyn Gate, hands: &Hands) -> u8 {
    let repo = Repository::read(&self.source).unwrap();
    let places = DeployPlaces::of(&repo, &self.env()).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .start_paused(true)
      .build()
      .unwrap();

    runtime.block_on(deploy(&repo, &places, ask, &self.env(), gate, hands, &self.hook()))
  }

  fn deploy_dir(&self) -> PathBuf {
    self.at("live/deploy")
  }

  fn unit_link(&self) -> PathBuf {
    self.at("config/systemd/user/app.service")
  }
}

fn said(hands: &Hands) -> String {
  hands.said.borrow().join("\n")
}

// A gate standing on the footing it is given: it asks for an earlier pass on it and runs nothing where one
// stands, and otherwise passes on it, counting how many times it ran.
struct Footed {
  footing: GateFooting,
  ran: Cell<usize>,
}

impl Footed {
  fn on(toolchains: &str) -> Self {
    Self {
      footing: GateFooting {
        heads: vec!["b".repeat(40), "a".repeat(40)],
        toolchains: toolchains.to_owned(),
        machine: Some("machine-2".to_owned()),
      },
      ran: Cell::new(0),
    }
  }
}

impl Gate for Footed {
  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    if let Some(earlier) = (ask.earlier)(&self.footing) {
      return passed_before(self.footing.clone(), earlier);
    }

    self.ran.set(self.ran.get() + 1);
    GateOutcome {
      passed: true,
      footing: Some(self.footing.clone()),
      ..GateOutcome::default()
    }
  }
}

// The ticket of a deployment that asked earlier, named by its words alone.
// A commit made on top of main and pushed to the branch named, or nowhere, the checkout left back on main.
fn off_main(scene: &Scene, name: &str, branch: Option<&str>) -> String {
  scene.write("note", &format!("{name}\n"));
  must(&["add", "."], &scene.source);
  must(&["commit", "--quiet", "-m", name], &scene.source);
  let commit = must(&["rev-parse", "HEAD"], &scene.source);

  if let Some(branch) = branch {
    must(&["push", "--quiet", "origin", &format!("HEAD:refs/heads/{branch}")], &scene.source);
  }

  must(&["reset", "--quiet", "--hard", "origin/main"], &scene.source);
  commit
}

fn earlier_ticket() -> DeployTicket {
  DeployTicket {
    words: "an earlier deployment".to_owned(),
    ..DeployTicket::default()
  }
}

// The scene's own deployment line, its waits said every few milliseconds, with the bound given.
fn line_of(scene: &Scene, bound: Duration) -> DeployLine {
  DeployLine {
    lock: scene.at("locks/deploy-line.lock"),
    bound,
    say_every: Duration::from_millis(5),
    poll: Some(Duration::from_millis(5)),
    seats: 1,
    own_seat: true,
  }
}

// The fixed words of a policy line, up to its first mark.
fn words_of(line: &str) -> &str {
  line.split('{').next().unwrap_or_default()
}

#[test]
fn a_build_step_runs_in_a_fence_and_another_step_where_the_deployment_stands() {
  if user_bus_refusal(&user_bus()).is_some() {
    return;
  }

  let scene = Scene::new();
  let [built, before] = ["built-group", "before-group"].map(|name| scene.at(name));
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write(
    "testbed.toml",
    &declared
      .replace("mkdir -p", &format!("cat /proc/self/cgroup > {} && mkdir -p", built.display()))
      .replace(
        "test -f bin/app",
        &format!("cat /proc/self/cgroup > {} && test -f bin/app", before.display()),
      ),
  );
  scene.push("record the groups");

  let hands = Hands::default();

  assert_eq!(scene.run(&hands), 0, "{}", said(&hands));

  let own = std::fs::read_to_string("/proc/self/cgroup").unwrap();
  let built = std::fs::read_to_string(built).unwrap();
  let name = built.trim().rsplit('/').next().unwrap();

  assert!(name.starts_with(STEP_MARK) && built != own, "{built}");
  assert_eq!(std::fs::read_to_string(before).unwrap(), own);
}
