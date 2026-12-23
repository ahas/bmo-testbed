//! A run placed elsewhere (docs/boundary.md, 「Placement」): through the placement endpoint, against a stand-in
//! endpoint the test serves, and on the placed machine the settings name, over a stand-in `ssh` that runs its line
//! on this machine.

mod bench;
mod connection;
mod deploy_bench;
mod disk;
mod endpoint;
mod gate;
mod order;
mod outage;
mod placed_verb;
mod release;
mod sets;
mod settings;

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use axum::Router;
use axum::response::sse::{Event, Sse};
use axum::routing::{get, post};
use bmo_testbed_cli::cargo::placed_disk;
use bmo_testbed_cli::deploy::{PlacedGate, brings_testbed};
use bmo_testbed_cli::placement::{
  BenchFor, CACHE_MISSING_DIR, MACHINE_ENV_FILE, MachinePlacement, MachineSettings, MachineState, Ordered,
  PlacementState, ReadyBench, STANDING_VARIABLE, machine_hook, reachable_remote,
};
use bmo_testbed_core::declaration::Declaration;
use bmo_testbed_core::events::Hook;
use bmo_testbed_core::missing::{MACHINE_VARIABLE, missing_line, missing_lines};
use bmo_testbed_core::placement::{
  LOADED_EXIT_CODE, LOADED_VARIABLE, PlaceAsk, PlacedRun, Placement, read_placed,
};
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::process::process_alive;
use bmo_testbed_core::run::begun_log;
use bmo_testbed_core::turn::{Env, Lane, NOT_RUN_EXIT_CODE, TestbedTurn, TurnAsk, lock_path, take_turn};
use bmo_testbed_deploy::deployment::{BuildAsk, Gate, GateAsk, GateFault, Passed, none_earlier};
use bmo_testbed_suite::prune::{HOUR_MS, PLACED_LOW_SENT_MARK_NAME};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::stand::{Ran, ReceiverStand, checkout, git, install, ran, testbed, until};


// A stand-in endpoint: what it was asked, and the address it serves on, which ends with the runtime.
struct Endpoint {
  _runtime: tokio::runtime::Runtime,
  base: String,
  asked: Arc<Mutex<Vec<Value>>>,
}

// An endpoint answering `answer` to every run, `{base}` in it standing for its own address, and serving the
// run's stream as the events given.
fn endpoint(answer: Value, events: Vec<(&'static str, String)>) -> Endpoint {
  endpoint_quiet(answer, events, Duration::ZERO)
}

// An endpoint as `endpoint` is, whose run's stream stays quiet for `quiet` before its events, as a run there
// whose command writes to its log does.
fn endpoint_quiet(answer: Value, events: Vec<(&'static str, String)>, quiet: Duration) -> Endpoint {
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .worker_threads(1)
    .enable_all()
    .build()
    .unwrap();
  let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  let asked = Arc::new(Mutex::new(Vec::new()));
  let answer: Value = serde_json::from_str(&answer.to_string().replace("{base}", &base)).unwrap();
  let keeping = Arc::clone(&asked);
  let app = Router::new()
    .route(
      "/place",
      post(move |axum::Json(body): axum::Json<Value>| {
        keeping.lock().unwrap().push(body);
        let answer = answer.clone();

        async move { axum::Json(answer) }
      }),
    )
    .route(
      "/run",
      get(move || {
        let events = events.clone();

        async move {
          let quiet = futures_util::stream::once(tokio::time::sleep(quiet))
            .filter_map(|()| std::future::ready(None::<Result<Event, Infallible>>));

          Sse::new(
            quiet.chain(futures_util::stream::iter(
              events
                .into_iter()
                .map(|(name, data)| Ok::<_, Infallible>(Event::default().event(name).data(data))),
            )),
          )
        }
      }),
    );

  runtime.spawn(async move { axum::serve(listener, app).await });
  Endpoint {
    _runtime: runtime,
    base,
    asked,
  }
}

// A stand-in `ssh` that runs the line it is handed on this machine, past its options and its destination,
// the way git and rsync hand it theirs; the far side is a machine no load makes loaded, so the load of the
// machine running the tests decides nothing of where a run goes.
const SSH: &str = r#"#!/bin/sh
export BMO_TESTBED_LOADED_PERCENT=1000000
while [ $# -gt 0 ]; do
  case "$1" in
    -o|-p|-i|-l|-F) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
shift
exec sh -c "$*"
"#;

// A run of the binary in a checkout, placed through the endpoint.
fn placed(repo: &Path, data: &Path, endpoint: &str, args: &[&str]) -> Ran {
  ran(testbed(repo, data, args).env("BMO_TESTBED_PLACEMENT", format!("{endpoint}/place")))
}

// Whether the error stream says the run still runs on `machine`, at any of the seconds a test's run lasts.
fn says_still_running(err: &str, machine: &str) -> bool {
  (0..30).any(|seconds| {
    err.contains(&fill_marks(
      &LANES.placed.still_running,
      &[("machine", machine), ("seconds", &seconds.to_string())],
    ))
  })
}

// The settings naming this machine as the placed one, reached through the stand-in `ssh`, with the bench
// root and the testbed binary under the directory given.
fn settle(dir: &Path, ssh: &Path, destination: &str) {
  let env = dir.join("env");

  std::fs::create_dir_all(&env).unwrap();
  std::fs::write(
    env.join("placement.toml"),
    format!(
      "machine = \"machine-2\"\ndestination = \"{destination}\"\nbench = \"{}\"\nssh = [\"{}\"]\ntestbed = \"{}\"\n",
      dir.join("bench").display(),
      ssh.display(),
      env!("CARGO_BIN_EXE_bmo-testbed"),
    ),
  )
  .unwrap();
}

// A run of the binary in a checkout under the directory as the account's home, placed by the settings.
fn on_machine(repo: &Path, dir: &Path, args: &[&str]) -> Ran {
  ran(testbed(repo, dir, args).env("HOME", dir).env_remove("BMO_TESTBED_PLACEMENT"))
}

// The release of a commit under the directory's testbed deploy tree, `deploy-releases/` beside the link `deploy`,
// its `bin/built-from` naming the commit and no testbed in it.
fn release_of(dir: &Path, commit: &str) -> PathBuf {
  let release = dir.join("deploy-releases").join(&commit[..12]);

  std::fs::create_dir_all(release.join("bin")).unwrap();
  std::fs::write(release.join("bin/built-from"), format!("{commit}\n")).unwrap();
  release
}

// The directory's testbed deploy tree moved onto the release of a commit, made where it does not stand.
fn go_live(dir: &Path, commit: &str) -> PathBuf {
  let release = release_of(dir, commit);
  let link = dir.join("deploy");
  let _ = std::fs::remove_file(&link);

  std::os::unix::fs::symlink(Path::new("deploy-releases").join(&commit[..12]), &link).unwrap();
  release
}

// The placed machine reached through the stand-in `ssh`, its testbed under the directory given with the commit
// `far` beside it where one is named, and the directory's testbed deploy tree live on the release of `live` where
// one is named, with no testbed in it; a run waits for it not at all.
fn released(dir: &Path, far: Option<&str>, live: Option<&str>) -> MachinePlacement {
  let ssh = dir.join("ssh");
  let bin = dir.join("far/bin");

  install(SSH, &ssh);
  std::fs::create_dir_all(&bin).unwrap();

  if let Some(far) = far {
    std::fs::write(bin.join("built-from"), format!("{far}\n")).unwrap();
  }

  if let Some(live) = live {
    go_live(dir, live);
  }

  MachinePlacement {
    settings: MachineSettings {
      destination: Some("stand".to_owned()),
      machine: Some("machine-2".to_owned()),
      bench: dir.join("bench").to_string_lossy().into_owned(),
      deploy_bench: dir.join("deploy-bench").to_string_lossy().into_owned(),
      close_bench: "~/close-bench".to_owned(),
      ssh: vec![ssh.to_string_lossy().into_owned()],
      testbed: bin.join("bmo-testbed").to_string_lossy().into_owned(),
      cargo_target: dir.join("cargo-target").to_string_lossy().into_owned(),
      disk_free_gigabytes: None,
      disk_paths: Vec::new(),
      order: None,
      combined_order: None,
      balance: None,
    },
    home: dir.to_path_buf(),
    deploy_tree: live.map(|_| dir.join("deploy")),
    data_root: dir.join("data"),
    hook: Hook {
      command: None,
      time: Duration::from_secs(60),
      repository: None,
      root: None,
    },
    pauses: Vec::new(),
  }
}

const LIVE: &str = "1111111111111111111111111111111111111111";
const FAR: &str = "2222222222222222222222222222222222222222";
// A testbed that runs: it answers its help, as the copied one is asked there.
const RUNS: &str = "#!/bin/sh\nexit 0\n";

// The deployment's gate on the placed machine, bringing the testbed there to a release where `brings` says so.
fn bringing(machine: MachinePlacement, brings: bool) -> PlacedGate<'static> {
  PlacedGate {
    machine,
    repository: "repo".to_owned(),
    here: &Passed,
    checked: true,
    brings_testbed: brings,
  }
}

// One package committed onto a repository that already stands, its manifest naming the dependency given
// by a path.
fn package_on(dir: &Path, name: &str, dependency: Option<&str>) {
  std::fs::create_dir_all(dir.join("src")).unwrap();

  let depends = dependency
    .map_or_else(String::new, |path| format!("\n[dependencies]\nbase = {{ path = \"{path}\" }}\n"));

  std::fs::write(
    dir.join("Cargo.toml"),
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{depends}"),
  )
  .unwrap();
  std::fs::write(dir.join("src/lib.rs"), "").unwrap();
  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "package"]);
}

// The events the hook was handed, in order: their names, and the payload of the last.
fn sent(dir: &Path) -> (String, Value) {
  let payloads = std::fs::read_to_string(dir.join("payloads")).unwrap();
  let payload = serde_json::from_str(payloads.trim().lines().last().unwrap()).unwrap();

  (std::fs::read_to_string(dir.join("events")).unwrap(), payload)
}

// A turn held in one lane of the seats a lock names, in a machine of one wide seat.
// A run's environment naming `dir` as its data root, which a run reads its lane settings under.
fn data_env(dir: &Path) -> Env {
  Env::from([("BMO_DATA_DIR".to_owned(), dir.to_string_lossy().into_owned())])
}

// A hook that writes down the name and the payload of each event it is handed.
fn writing_hook(dir: &Path) -> Hook {
  let script = dir.join("hook");

  install(
    &format!(
      "#!/bin/sh\necho \"$1\" >> '{names}'\ncat >> '{payloads}'\necho >> '{payloads}'\n",
      names = dir.join("events").display(),
      payloads = dir.join("payloads").display(),
    ),
    &script,
  );
  Hook {
    command: Some(script.to_string_lossy().into_owned()),
    time: std::time::Duration::from_secs(60),
    repository: None,
    root: None,
  }
}

// A stand-in `ssh` that runs its line on this machine as `SSH` does, in a home and a data root of the far
// machine's own under the directory given, standing for no harness and inside no turn; the first `drops` lines
// running the `placed` verb end as a connection that broke does, with `ssh`'s own 255.
fn dropping_ssh(dir: &Path, drops: usize) -> String {
  let far = dir.join("far-home");

  format!(
    r#"#!/bin/sh
while [ $# -gt 0 ]; do
  case "$1" in
    -o|-p|-i|-l|-F) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
shift
case "$*" in
  *" placed "*)
    n=$(( $(cat {count} 2>/dev/null || echo 0) + 1 ))
    echo $n > {count}
    if [ $n -le {drops} ]; then echo 'client_loop: send disconnect: Broken pipe' >&2; exit 255; fi ;;
esac
mkdir -p {far}/data
export HOME={far} BMO_DATA_DIR={far}/data BMO_TESTBED_LOCK={far}/data/testbed.lock XDG_RUNTIME_DIR={far}/data \
  BMO_TESTBED_LOADED_PERCENT=1000000
unset CLAUDE_PID BMO_TESTBED_SCOPE BMO_TESTBED_SERVICE BMO_TESTBED_TOKEN BMO_TESTBED_HELD BMO_TESTBED_FRONT \
  BMO_TESTBED_NEXT BMO_TESTBED_PLACEMENT BMO_TESTBED_PLACED BMO_TESTBED_CHECKOUTS BMO_DEPLOY_UNIT \
  DBUS_SESSION_BUS_ADDRESS
exec sh -c "$*"
"#,
    count = dir.join("placed-lines").display(),
    far = far.display(),
  )
}

// The stand-in `ssh` with every `placed` line written down, one a line, and ended there; `status --free`
// answers with `free`, the code for a reason the machine gives, so a run that may fall to this machine would.
fn set_ssh(dir: &Path, free: &str, placed_end: u8) -> (PathBuf, PathBuf) {
  let ssh = dir.join("ssh");
  let lines = dir.join("placed-lines");

  install(
    &SSH.replacen(
      "shift\nexec",
      &format!(
        "shift\ncase \"$*\" in *\" placed \"*) echo \"$*\" >> {}; exit {placed_end} ;; *\"status --free\"*) {free} ;; esac\nexec",
        lines.display()
      ),
      1,
    ),
    &ssh,
  );
  (ssh, lines)
}
