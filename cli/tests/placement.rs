//! A run placed elsewhere (docs/boundary.md, 「Placement」): through the placement endpoint, against a stand-in
//! endpoint the test serves, and on the placed machine the settings name, over a stand-in `ssh` that runs its line
//! on this machine.

mod back;
mod bench;
mod choice;
mod connection;
mod consumers;
mod deploy_bench;
mod disk;
mod endpoint;
mod fleet;
mod gate;
mod held_trees;
mod named_paths;
pub(crate) mod order;
mod outage;
mod placed_verb;
mod release;
mod runner_cache;
mod runner_packages;
mod runner_tools;
mod runner_verb;
mod runners_binary;
mod runners_clean;
mod runners_github;
mod runners_laid;
mod runners_outage;
mod runners_race;
mod runners_seats;
mod runners_snapshot;
pub(crate) mod runners_stand;
mod sets;
mod settings;

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use axum::Router;
use axum::response::sse::{Event, Sse};
use axum::routing::{get, post};
use bmo_testbed_cli::cargo::{placed_disk, prune_machines, prune_placed, watch_placed};
use bmo_testbed_cli::deploy::{PlacedGate, PlacedGates, SuiteGate, brings_testbed};
use bmo_testbed_cli::placement::{
  BenchFor, CACHE_MISSING_DIR, GAP_VARIABLE, LastResort, LetGo, MOVE_PACE_VARIABLE, MachinePlacement,
  MachineSettings, MachineState, Ordered, PlacedMachines, PlacementSettings, PlacementState, ReadyBench,
  ReleaseFailure, STANDING_VARIABLE, reachable_remote,
};
use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::events::Hook;
use bmo_testbed_core::machine_hook::{MACHINE_ENV_FILE, machine_hook};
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
use bmo_testbed_core::turn::{
  BACK_ON_VARIABLE, Env, Lane, NOT_RUN_EXIT_CODE, TestbedTurn, TurnAsk, lock_path, read_queue,
  read_turn_times, take_lane_turn,
};
use bmo_testbed_deploy::deployment::{
  BuildAsk, Gate, GateAsk, GateFault, PROGRAMS_STEP, Passed, none_earlier,
};
use bmo_testbed_suite::crates::checkout_target_name;
use bmo_testbed_suite::prune::{
  HOUR_MS, PLACED_FLOOR_NAME, PLACED_LOW_SENT_MARK_NAME, PLACED_SWEPT_MARK_NAME,
};
use futures_util::StreamExt as _;
use serde_json::{Value, json};
use std::io::{BufRead as _, BufReader};
use std::sync::mpsc::RecvTimeoutError;

use crate::stand::{
  PATIENCE, Ran, ReceiverStand, Running, checkout, finished, git, install, ran, testbed, until,
  with_toolchain,
};

// A stand-in `ssh` that runs the line it is handed on this machine, past its options and its destination,
// the way git and rsync hand it theirs; the far side is a machine no load makes loaded, so the load of the
// machine running the tests decides nothing of where a run goes. A line starting the prune's unit does nothing
// unless `STAND_SYSTEMCTL` says a stand-in `systemctl` stands there.
const SSH: &str = r#"#!/bin/sh
export BMO_TESTBED_LOADED_PERCENT=1000000
case "$*" in *bmo-cargo-prune.service*) [ -n "$STAND_SYSTEMCTL" ] || exit 0 ;; esac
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

// The shell words by which a stand-in reads its input up to the line telling a held run to go.
fn reading_to_go() -> String {
  format!("while read -r said && [ \"$said\" != '{}' ]; do :; done", LANES.placed.go)
}

// Whether the error stream says the run still runs on `machine`, at any of the seconds a test's run lasts.
fn says_still_running(err: &str, machine: &str) -> bool {
  let line = fill_marks(&LANES.placed.still_running, &[("machine", machine)]);
  let (before, after) = line.split_once("{seconds}").unwrap();

  err.lines().any(|said| {
    said.split_once(before).is_some_and(|(_, rest)| {
      let tail = rest.trim_start_matches(|one: char| one.is_ascii_digit());

      tail.len() < rest.len() && tail.starts_with(after)
    })
  })
}

// The run's end, each line of its standard error handed to `on_line` as it comes. A run not ended once `PATIENCE`
// has passed is killed and fails its test on `what` was waited for.
fn heard_out(mut run: std::process::Child, what: &str, mut on_line: impl FnMut(&str)) -> Ran {
  let errors = BufReader::new(run.stderr.take().unwrap());
  let (hear, heard) = std::sync::mpsc::channel();

  std::thread::spawn(move || errors.lines().map_while(Result::ok).try_for_each(|line| hear.send(line)));

  let mut said = String::new();
  let began = std::time::Instant::now();

  loop {
    match heard.recv_timeout(PATIENCE.saturating_sub(began.elapsed())) {
      Ok(line) => {
        on_line(&line);
        said.push_str(&line);
        said.push('\n');
      }
      Err(RecvTimeoutError::Disconnected) => break,
      Err(RecvTimeoutError::Timeout) => {
        let _ = run.kill();
        finished(run);
        panic!("waited in vain for {what}: {said}");
      }
    }
  }

  Ran {
    err: said,
    ..finished(run)
  }
}

// The settings naming this machine as the placed one, reached through the stand-in `ssh`, with the bench
// root and the testbed binary under the directory given; no disk floor, so this disk's fill decides nothing.
fn settle(dir: &Path, ssh: &Path, destination: &str) {
  let env = dir.join("env");

  std::fs::create_dir_all(&env).unwrap();
  std::fs::write(
    env.join("placement.toml"),
    format!(
      "machine = \"machine-2\"\ndestination = \"{destination}\"\nbench = \"{}\"\nssh = [\"{}\"]\ntestbed = \"{}\"\ndisk_free_gigabytes = 0.0\n",
      dir.join("bench").display(),
      ssh.display(),
      env!("CARGO_BIN_EXE_bmo-testbed"),
    ),
  )
  .unwrap();
}

// The settings of `data` leaving this machine out: the stand-in machine alone, with a data root of its own, and
// waited for. Each line sent there is written to `lines` under `data`.
pub(crate) fn leaving_here_out(data: &Path) {
  let ssh = data.join("ssh");
  let far = data.join("far-data");
  let exports = format!(
    "unset BMO_TESTBED_PLACED; printf '%s\\n' \"$*\" >> {lines}\nexport BMO_DATA_DIR={far} XDG_RUNTIME_DIR={far} \
     BMO_TESTBED_LOCK={far}/testbed.lock\nexec sh -c",
    lines = data.join("lines").display(),
    far = far.display(),
  );

  std::fs::create_dir_all(data).unwrap();
  install(&SSH.replace("exec sh -c", &exports), &ssh);
  settle(data, &ssh, "stand");

  let file = data.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();

  std::fs::write(&file, format!("{text}order = [\"machine-2\"]\nlast_resort = \"wait\"\n")).unwrap();
}

// The settings of `settle` naming the placed machine alone in the order, so a run is that machine's, never
// waited for here too.
fn settle_there(dir: &Path, ssh: &Path) {
  settle(dir, ssh, "stand");

  let file = dir.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();

  std::fs::write(&file, format!("{text}order = [\"machine-2\"]\n")).unwrap();
}

// A run of the binary in a checkout under the directory as the account's home, placed by the settings. The
// stand-in machine shares this data root, so the kept turns go first: no run is short for one before it.
fn on_machine(repo: &Path, dir: &Path, args: &[&str]) -> Ran {
  let _ = std::fs::remove_dir_all(dir.join("testbed/turn-runs"));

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
      consumer_bench: dir.join("consumer-bench").to_string_lossy().into_owned(),
      ssh: vec![ssh.to_string_lossy().into_owned()],
      testbed: bin.join("bmo-testbed").to_string_lossy().into_owned(),
      cargo_target: dir.join("cargo-target").to_string_lossy().into_owned(),
      disk_free_gigabytes: Some(0.0),
      disk_paths: Vec::new(),
      after_seconds: None,
      listed: false,
    },
    home: dir.to_path_buf(),
    deploy_tree: live.map(|_| dir.join("deploy")),
    data_root: dir.join("data"),
    hook: Hook {
      command: None,
      time: PATIENCE,
      repository: None,
      root: None,
    },
    pauses: Vec::new(),
    ask_within: PATIENCE,
    grace: PATIENCE,
    beat: Duration::from_secs(LANES.numbers.alive_seconds),
    let_go: LetGo::default(),
  }
}

// The placement of `machine` alone, ahead of this machine, as settings naming it and no order read.
fn alone(machine: &MachinePlacement) -> PlacedMachines {
  placed(vec![machine.clone()])
}

// The placement of these machines in the order given, then this machine, as settings naming them and no order
// read.
fn placed(machines: Vec<MachinePlacement>) -> PlacedMachines {
  let every: Vec<Ordered> = (0..machines.len()).map(Ordered::Placed).collect();

  PlacedMachines {
    order: every.iter().copied().chain([Ordered::Here]).collect(),
    combined_order: every,
    machines,
    balance: bmo_testbed_cli::placement::Balance::Order,
    last_resort: bmo_testbed_cli::placement::LastResort::Local,
    runners: None,
  }
}

// A machine of a `[[machines]]` table named `label`, sharing the data root of `released`.
fn listed(dir: &Path, label: &str) -> MachinePlacement {
  let mut machine = released(dir, None, None);

  machine.settings.machine = Some(label.to_owned());
  machine.settings.listed = true;
  machine
}

const LIVE: &str = "1111111111111111111111111111111111111111";
const FAR: &str = "2222222222222222222222222222222222222222";
// A testbed that runs: it answers its help, as the copied one is asked there.
const RUNS: &str = "#!/bin/sh\nexit 0\n";

// The deployment's gate on the placed machine, bringing the testbed there to a release where `brings` says so.
fn bringing(machine: MachinePlacement, brings: bool) -> PlacedGates<'static> {
  gates(vec![machine], brings)
}

// The deployment's gate on these machines, this one after them in the placement order.
fn gates(machines: Vec<MachinePlacement>, brings: bool) -> PlacedGates<'static> {
  let machines = machines
    .into_iter()
    .map(|machine| PlacedGate {
      machine,
      repository: "repo".to_owned(),
      brings_testbed: brings,
    })
    .collect();

  PlacedGates::new(machines, &Passed, true, true)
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
    time: PATIENCE,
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
  BMO_TESTBED_NEXT BMO_TESTBED_AHEAD BMO_TESTBED_PLACEMENT BMO_TESTBED_PLACED BMO_TESTBED_CHECKOUTS BMO_DEPLOY_UNIT \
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
