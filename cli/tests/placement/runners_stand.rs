//! A checkout, a testbed release and a stand-in GitHub for the runs sent to the runners.

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use std::time::Instant;

use axum::Router;
use axum::extract::{Path as Part, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use bmo_testbed_cli::placement::runners::{RunnerPlacement, Say};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{StaysKind, TURN_TIMES_VARIABLE, take_turn_moving};

use bmo_testbed_cli::placement::LastResort;

use super::*;

/// How the stand-in answers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ways {
  /// Every job reaches its command; the last ends with this code and the others with 0.
  Ends(i32),
  /// A job's result is of another share than it was asked.
  OtherShare,
  /// The run ends with its command's step skipped.
  Skipped,
  /// The jobs never reach their command.
  Preparing,
  /// Every job but the last is at its command; the last prepares until the stand-in is told it is ready.
  OneSlow,
  /// The same, no runner having taken the last.
  OneUnstarted,
  /// The same, the last having failed before its command.
  OneFailed,
  /// The run ends with no result.
  Resultless,
  /// The same, the run called off on GitHub once claimed.
  Dropped,
  /// A runner lacks a program.
  Lacking,
  /// The command fails there, saying it found no program of this name.
  Unfound(&'static str),
  /// The command fails there, saying it could not open a library of this name.
  Unopened(&'static str),
  /// The command fails there, a connection of its refused, to the loopback port named where it names one.
  Refused(Option<u16>),
  /// The same from the setup, so the job ran no command and says only that the setup failed.
  UnopenedSetup(&'static str),
  /// A runner could not run the job.
  Unrun,
  /// The run ends before its jobs reach their command.
  Broken,
  /// The same, GitHub holding no log of the failed job.
  Unlogged,
  /// The same, the run called off on GitHub.
  CalledOff,
  Refusing,
  /// The testbed's binary is not released until `released` says so.
  Unbuilt,
  /// The build of the testbed's binary fails, so none is released.
  Unbuildable,
  /// Every job reaches its command and the run goes on.
  Running,
  /// Every job reaches its command, but not before it has been asked this often.
  Late(usize),
  /// The first run's jobs reach their command only once it is cancelled, so never in time; the next one's do.
  LateOnce,
}

/// The list a runner brings where the plan asks for one.
pub(crate) const HOLDS: &str = r#"{"programs": ["sh"], "commands": [], "packages": ["mold"]}"#;

/// The line a runner's refused connection is told in.
pub(crate) const REFUSED_LINE: &str = "the store: Connection refused";

/// The reason a runner that ran no command gives.
pub(crate) const UNRUN_WHY: &str = "the reason it gave";

pub(crate) struct Hub {
  ways: Ways,
  remote: PathBuf,
  pub asked: AtomicUsize,
  pub cancelled: AtomicUsize,
  pub removed: AtomicUsize,
  pub caches_kept: AtomicUsize,
  pub releases: AtomicUsize,
  /// How often the run's jobs were asked for.
  pub looked: AtomicUsize,
  pub released: AtomicBool,
  /// Whether the job a run of `OneSlow` waits on has reached its command.
  pub readied: AtomicBool,
  /// The release tags asked for, in order.
  pub tags: Mutex<Vec<String>>,
  /// The tags whose release stands whatever `released` says.
  pub standing: Mutex<Vec<String>>,
  /// Told once the stand-in has been asked for the run's jobs, or for its results.
  told: Mutex<Option<mpsc::Sender<()>>>,
}

impl Hub {
  fn tell(&self) {
    if let Some(told) = self.told.lock().unwrap().take() {
      let _ = told.send(());
    }
  }

  pub(crate) fn plan(&self) -> Value {
    let plan = git(&self.remote, &["show", "bmo-bench:plan.json"]);

    serde_json::from_str(&plan).unwrap()
  }
}

async fn repository(State(hub): State<Arc<Hub>>, Part(name): Part<String>) -> Response {
  hub.asked.fetch_add(1, Ordering::SeqCst);

  if hub.ways == Ways::Refusing {
    hub.tell();
    return StatusCode::FORBIDDEN.into_response();
  }

  axum::Json(json!({"full_name": format!("one/{name}"), "private": name == "private"})).into_response()
}

async fn release(State(hub): State<Arc<Hub>>, Part(tag): Part<String>) -> Response {
  hub.tags.lock().unwrap().push(tag.clone());

  let stands = hub.released.load(Ordering::SeqCst) || hub.standing.lock().unwrap().contains(&tag);
  let asked_before = hub.releases.fetch_add(1, Ordering::SeqCst);

  if matches!(hub.ways, Ways::Unbuilt | Ways::Unbuildable) && !stands {
    // Told once, so a test listening again hears what follows the release.
    if asked_before == 0 {
      hub.tell();
    }

    return StatusCode::NOT_FOUND.into_response();
  }

  axum::Json(json!({"assets": [{"name": "bmo-testbed"}]})).into_response()
}

async fn runs(
  State(hub): State<Arc<Hub>>,
  Query(query): Query<std::collections::HashMap<String, String>>,
) -> Response {
  // A cancelled run ends.
  let going = hub.cancelled.load(Ordering::SeqCst) == 0;
  let late = matches!(hub.ways, Ways::Late(looks) if hub.looked.load(Ordering::SeqCst) < looks);
  let waited_on = matches!(
    hub.ways,
    Ways::Preparing | Ways::Running | Ways::LateOnce | Ways::OneSlow | Ways::OneUnstarted | Ways::OneFailed
  );
  let status = if going && (late || waited_on) { "in_progress" } else { "completed" };

  axum::Json(json!({"workflow_runs": [run(&hub, &query["head_sha"], status)]})).into_response()
}

fn run(hub: &Hub, commit: &str, status: &str) -> Value {
  let called_off =
    matches!(hub.ways, Ways::CalledOff | Ways::Dropped) || hub.cancelled.load(Ordering::SeqCst) > 0;
  // A run ends successful whatever its jobs came to, as the workflow asks.
  let conclusion = (status == "completed").then_some(if called_off { "cancelled" } else { "success" });

  json!({"id": 7, "status": status, "conclusion": conclusion, "html_url": "https://example.org/run/7",
    "head_sha": commit, "head_branch": "bmo-bench", "head_repository": {"full_name": "one/open"},
    "event": "push", "path": ".github/workflows/bench.yml"})
}

async fn one_run(State(hub): State<Arc<Hub>>) -> Response {
  if hub.ways == Ways::Running {
    hub.tell();
    return axum::Json(run(&hub, "", "in_progress")).into_response();
  }

  axum::Json(run(&hub, "", "completed")).into_response()
}

async fn builds(
  State(hub): State<Arc<Hub>>,
  Query(query): Query<std::collections::HashMap<String, String>>,
) -> Response {
  let status = if hub.ways == Ways::Unbuildable { "completed" } else { "in_progress" };
  let build = json!({"id": 7, "status": status, "conclusion": (status == "completed").then_some("success"),
    "html_url": "https://example.org/build/7", "head_sha": query["head_sha"], "head_branch": "bmo-bench-binary",
    "head_repository": {"full_name": "one/testbed"}, "event": "push", "path": ".github/workflows/binary.yml"});

  axum::Json(json!({"workflow_runs": [build]})).into_response()
}

async fn build_jobs() -> Response {
  let job = json!({"id": 0, "name": "binary", "status": "completed", "conclusion": "failure",
  "steps": [
    {"name": "tools", "status": "completed", "conclusion": "success"},
    {"name": "build", "status": "completed", "conclusion": "failure"},
  ]});

  axum::Json(json!({"total_count": 1, "jobs": [job]})).into_response()
}

async fn jobs(State(hub): State<Arc<Hub>>) -> Response {
  let count = hub.plan()["jobs"].as_array().unwrap().len();
  let broken = matches!(hub.ways, Ways::Broken | Ways::Unlogged | Ways::CalledOff);
  let looked = hub.looked.fetch_add(1, Ordering::SeqCst);
  let late = matches!(hub.ways, Ways::Late(looks) if looked < looks);
  let stuck = hub.ways == Ways::LateOnce && hub.cancelled.load(Ordering::SeqCst) == 0;
  let step = if broken || late || stuck || hub.ways == Ways::Preparing {
    hub.tell();
    "queued"
  } else {
    "completed"
  };
  let conclusion = (hub.ways == Ways::Skipped).then(|| {
    hub.tell();
    "skipped"
  });
  let packages = if hub.ways == Ways::Preparing { "in_progress" } else { "completed" };
  let jobs: Vec<Value> = (0..count)
    .map(|at| {
      if at + 1 == count
        && let Some(job) = last_job(&hub, at)
      {
        return job;
      }

      json!({"id": at, "name": format!("bench {at}"), "status": "in_progress",
      "conclusion": (broken || hub.ways == Ways::Resultless).then_some("failure"),
      "steps": [
        {"name": "packages", "status": packages, "conclusion": broken.then_some("failure")},
        {"name": "run", "status": step, "conclusion": conclusion},
      ]})
    })
    .collect();

  axum::Json(json!({"total_count": count, "jobs": jobs})).into_response()
}

// The last job of a run only one job of which is not at its command.
fn last_job(hub: &Hub, at: usize) -> Option<Value> {
  let (status, conclusion, steps) = match hub.ways {
    Ways::OneSlow if !hub.readied.load(Ordering::SeqCst) => (
      "in_progress",
      None,
      json!([{"name": "packages", "status": "in_progress"}, {"name": "run", "status": "queued"}]),
    ),
    Ways::OneUnstarted => ("queued", None, json!([])),
    Ways::OneFailed => (
      "completed",
      Some("failure"),
      json!([{"name": "packages", "status": "completed", "conclusion": "failure"},
        {"name": "run", "status": "completed", "conclusion": "skipped"}]),
    ),
    _ => return None,
  };

  Some(
    json!({"id": at, "name": format!("bench {at}"), "status": status, "conclusion": conclusion, "steps": steps}),
  )
}

async fn log(State(hub): State<Arc<Hub>>) -> Response {
  if hub.ways == Ways::Unlogged {
    return StatusCode::NOT_FOUND.into_response();
  }

  // Put together here, so this file holds no run of the shape.
  let token = format!("ghp_{}", "a1B2".repeat(9));
  let lines = [
    "##[group]Run apt-get",
    "env: listed in the group",
    "##[endgroup]",
    &format!("fetched with {token}"),
    "E: Unable to locate package mold",
    "##[error]Process completed with exit code 100.",
  ];

  lines
    .map(|line| format!("2026-01-01T00:00:00.0000000Z {line}\n"))
    .concat()
    .into_response()
}

async fn artifacts(State(hub): State<Arc<Hub>>) -> Response {
  let count = if matches!(hub.ways, Ways::Resultless | Ways::Dropped) {
    0
  } else {
    hub.plan()["jobs"].as_array().unwrap().len()
  };
  let listed: Vec<Value> = (0..count).map(|at| json!({"id": at, "name": format!("result-{at}")})).collect();

  hub.tell();
  axum::Json(json!({"total_count": count, "artifacts": listed})).into_response()
}

async fn archive(State(hub): State<Arc<Hub>>, Part(at): Part<usize>) -> Response {
  let plan = hub.plan();
  let jobs = plan["jobs"].as_array().unwrap();
  let lacking = hub.ways == Ways::Lacking;
  let code = match hub.ways {
    Ways::Ends(code) if at + 1 == jobs.len() => code,
    Ways::Unfound(_) | Ways::Unopened(_) | Ways::Refused(_) => 1,
    _ => 0,
  };
  let share = if hub.ways == Ways::OtherShare { json!("9/9") } else { jobs[at]["share"].clone() };
  let commits: Vec<Value> = plan["repositories"]
    .as_array()
    .unwrap()
    .iter()
    .map(|one| json!([one["at"], one["commit"]]))
    .collect();
  let unrun = lacking || matches!(hub.ways, Ways::Unrun | Ways::UnopenedSetup(_));
  let why = unrun.then_some(UNRUN_WHY);
  let unfound = match hub.ways {
    Ways::Unfound(program) => vec![program],
    _ => Vec::new(),
  };
  let unopened = match hub.ways {
    Ways::Unopened(library) | Ways::UnopenedSetup(library) => vec![library],
    _ => Vec::new(),
  };
  let refused = match hub.ways {
    Ways::Refused(port) => vec![json!({"line": REFUSED_LINE, "port": port})],
    _ => Vec::new(),
  };
  let result = json!({"refused": refused, "ran": !unrun, "lacks_program": lacking, "unfound": unfound, "unfound_libraries": unopened,
    "code": code, "why": why, "share": share,
    "commits": commits, "testbed": plan["testbed"]["commit"], "tools": [], "prepare_seconds": 1.0,
    "run_seconds": 50.0, "lowest_free_bytes": 1,
    "flaky": if at + 1 == jobs.len() { json!([["one_test", "crate/"]]) } else { json!([]) }});
  let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));

  // Each job ran its own share of one unit, and answers the one test of it that ran long.
  let answered = json!({"exitCode": code, "logPath": "", "waitedMs": 0, "spentMs": 0, "testRunId": null,
    "parts": [{"name": "crate/", "millis": 1000 * (at + 1),
      "longTests": [{"name": format!("share::{at}"), "seconds": 100 + at, "runningSince": null}]}]});
  let said = format!("said there\n{answered}\n");
  let mut entries = vec![("result.json", result.to_string()), ("output.log", said)];

  if at == 0 && plan["holds"] == json!(true) {
    entries.push(("holds.json", HOLDS.to_owned()));
  }

  for (name, text) in entries {
    zip.start_file(name, SimpleFileOptions::default()).unwrap();
    zip.write_all(text.as_bytes()).unwrap();
  }

  zip.finish().unwrap().into_inner().into_response()
}

async fn removed(State(hub): State<Arc<Hub>>) -> StatusCode {
  hub.removed.fetch_add(1, Ordering::SeqCst);
  StatusCode::NO_CONTENT
}

// Two caches past a repository's room, whose removal is refused.
async fn caches() -> Response {
  let cache = |id: u64| {
    json!({"id": id, "ref": "refs/heads/bmo-bench", "key": "runner-a",
    "size_in_bytes": 4_000_000_000_u64})
  };

  axum::Json(json!({"actions_caches": [cache(1), cache(2)]})).into_response()
}

async fn kept_cache(State(hub): State<Arc<Hub>>) -> StatusCode {
  hub.caches_kept.fetch_add(1, Ordering::SeqCst);
  StatusCode::FORBIDDEN
}

async fn cancelled(State(hub): State<Arc<Hub>>) -> StatusCode {
  hub.cancelled.fetch_add(1, Ordering::SeqCst);
  StatusCode::ACCEPTED
}

struct Held {
  free: PathBuf,
  child: std::process::Child,
}

impl Drop for Held {
  fn drop(&mut self) {
    std::fs::write(&self.free, "").unwrap();
    let _ = self.child.wait();
  }
}

pub(crate) struct Stand {
  _dir: tempfile::TempDir,
  pub root: PathBuf,
  pub work: PathBuf,
  pub remote: PathBuf,
  pub testbed: PathBuf,
  pub hub: Arc<Hub>,
  told_at: Mutex<mpsc::Receiver<()>>,
  pub api: String,
  /// The names file the runs are screened by.
  pub names: Option<PathBuf>,
  /// What a run is handed beside this machine's own environment.
  pub handed: Vec<(String, String)>,
  /// The lines saying why a run did not go to the runners.
  pub said: Arc<Mutex<Vec<String>>>,
}

pub(crate) fn stand(ways: Ways) -> Stand {
  let dir = tempfile::tempdir().unwrap();
  let root = std::fs::canonicalize(dir.path()).unwrap();
  let seed = root.join("seed");

  checkout(&seed, "testbed = 0\n");
  std::fs::write(seed.join("Cargo.lock"), "version = 4\n").unwrap();
  git(&seed, &["add", "."]);
  git(&seed, &["commit", "-q", "-m", "lock"]);
  git(&root, &["clone", "-q", "--bare", "seed", "remote.git"]);
  git(&root, &["clone", "-q", "--bare", "seed", "testbed.git"]);
  git(&root, &["clone", "-q", "remote.git", "work"]);

  let (remote, testbed, work) = (root.join("remote.git"), root.join("testbed.git"), root.join("work"));
  // The testbed's own release, on a commit of its repository.
  let release = root.join("deploy-releases/aaaaaaaaaaaa");

  git(&root, &["clone", "-q", "testbed.git", "deploy-releases/aaaaaaaaaaaa"]);
  git(&release, &["remote", "set-url", "origin", "https://github.com/one/testbed.git"]);
  std::fs::create_dir_all(release.join("bin")).unwrap();
  std::fs::write(release.join("bin/built-from"), git(&release, &["rev-parse", "HEAD"])).unwrap();
  std::os::unix::fs::symlink("deploy-releases/aaaaaaaaaaaa", root.join("deploy")).unwrap();

  // Both repositories are read and pushed here in place of GitHub.
  git(&work, &["remote", "set-url", "origin", "https://github.com/one/open.git"]);

  for (at, name) in [(&remote, "open"), (&testbed, "testbed")] {
    let key = format!("url.{}.insteadOf", at.display());

    git(&work, &["config", &key, &format!("https://github.com/one/{name}.git")]);
  }

  std::fs::write(root.join("token"), "test-token\n").unwrap();

  let (tell, told) = mpsc::channel();
  let hub = Arc::new(Hub {
    ways,
    remote: remote.clone(),
    asked: AtomicUsize::new(0),
    cancelled: AtomicUsize::new(0),
    removed: AtomicUsize::new(0),
    caches_kept: AtomicUsize::new(0),
    releases: AtomicUsize::new(0),
    looked: AtomicUsize::new(0),
    released: AtomicBool::new(false),
    readied: AtomicBool::new(false),
    tags: Mutex::default(),
    standing: Mutex::default(),
    told: Mutex::new(Some(tell)),
  });
  let api = served(Arc::clone(&hub));

  Stand {
    _dir: dir,
    root,
    work,
    remote,
    testbed,
    hub,
    told_at: Mutex::new(told),
    api,
    names: None,
    handed: Vec::new(),
    said: Arc::default(),
  }
}

fn served(hub: Arc<Hub>) -> String {
  let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
  let api = format!("http://{}", listener.local_addr().unwrap());

  listener.set_nonblocking(true).unwrap();
  std::thread::spawn(move || {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

    runtime.block_on(async move {
      let runs_at = "/repos/one/open/actions/runs";
      let router = Router::new()
        .route("/repos/one/{name}", get(repository))
        .route("/repos/one/testbed/releases/tags/{tag}", get(release))
        .route("/repos/one/testbed/actions/runs", get(builds))
        .route("/repos/one/testbed/actions/runs/7/jobs", get(build_jobs))
        .route("/repos/one/testbed/actions/jobs/{id}/logs", get(log))
        .route(runs_at, get(runs))
        .route(&format!("{runs_at}/7"), get(one_run))
        .route(&format!("{runs_at}/7/jobs"), get(jobs))
        .route("/repos/one/open/actions/jobs/{id}/logs", get(log))
        .route(&format!("{runs_at}/7/artifacts"), get(artifacts))
        .route(&format!("{runs_at}/7/cancel"), post(cancelled))
        .route("/repos/one/open/actions/artifacts/{at}/zip", get(archive))
        .route("/repos/one/open/actions/artifacts/{at}", delete(removed))
        .route("/repos/one/open/actions/caches", get(caches))
        .route("/repos/one/open/actions/caches/{id}", delete(kept_cache))
        .with_state(hub);
      let listener = tokio::net::TcpListener::from_std(listener).unwrap();

      axum::serve(listener, router).await.unwrap();
    });
  });
  api
}

impl Stand {
  pub fn env(&self) -> Env {
    data_env(&self.root)
  }

  /// A repository `name` beside the checkout, holding `files`, published on a remote of its own.
  pub fn publish(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = self.root.join(name);

    checkout(&dir, &format!("testbed = 0\nname = \"{name}\"\n"));

    for (path, text) in files {
      std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
      std::fs::write(dir.join(path), text).unwrap();
    }

    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "files"]);

    let bare = self.root.join(format!("{name}.git"));
    let url = format!("https://github.com/one/{name}.git");

    git(&self.root, &["clone", "-q", "--bare", name, bare.to_str().unwrap()]);
    git(&dir, &["remote", "add", "origin", &url]);
    git(&dir, &["config", &format!("url.{}.insteadOf", bare.display()), &url]);
    dir
  }

  /// `base` published with the shared versions, listed in this machine's registry and named by the declaration
  /// the checkout's pushed commit holds beside `declared`.
  pub fn shares_versions(&self, declared: &str) -> PathBuf {
    let base = self.publish("base", &[("shared-versions.toml", "[snapshot]\n")]);
    let listed = format!("checkouts = [{:?}]\n", base.to_string_lossy());
    let declaration = format!("testbed = 0\n{declared}\n[check.shared_versions]\nrepository = \"base\"\n");

    std::fs::create_dir_all(self.root.join("testbed")).unwrap();
    std::fs::write(self.root.join("testbed/checkouts.toml"), listed).unwrap();
    std::fs::write(self.work.join("testbed.toml"), declaration).unwrap();
    git(&self.work, &["commit", "-q", "-a", "-m", "shared versions"]);
    git(&self.work, &["push", "-q", "origin", "HEAD:main"]);
    base
  }

  pub fn runners(&self) -> RunnerPlacement {
    RunnerPlacement {
      concurrent: 4,
      after: Duration::from_millis(1),
      look: Duration::from_millis(20),
      release_look: Duration::from_millis(20),
      start_limit: Duration::from_secs(60),
      lead: Duration::from_secs(60),
      preparing: Duration::from_secs(60),
      names_file: self.names.clone(),
      token_file: Some(self.root.join("token")),
      data_root: self.root.clone(),
      home: self.root.clone(),
      deploy_tree: Some(self.root.join("deploy")),
      api: self.api.clone(),
      hook: writing_hook(&self.root),
      say: Say(Arc::new({
        let said = Arc::clone(&self.said);

        move |line| said.lock().unwrap().push(line.to_owned())
      })),
    }
  }

  /// One run whose seat here another holds until `free` says so, or the stand-in has been asked what settles
  /// it: what it ended with elsewhere, and how often it ran here.
  pub fn run(&self, free: impl FnOnce() + Send) -> (Option<u8>, usize) {
    self.run_of(&["sh", "-c", "exit 0"], free)
  }

  pub fn run_of(&self, words: &[&str], free: impl FnOnce() + Send) -> (Option<u8>, usize) {
    self.run_over(&self.placed(vec![Ordered::Here, Ordered::Runners], LastResort::Local), words, free)
  }

  pub fn placed(&self, order: Vec<Ordered>, last_resort: LastResort) -> PlacedMachines {
    PlacedMachines {
      machines: Vec::new(),
      order,
      combined_order: Vec::new(),
      balance: bmo_testbed_cli::placement::Balance::Order,
      last_resort,
      runners: Some(self.runners()),
    }
  }

  pub fn run_over(
    &self,
    placement: &PlacedMachines,
    words: &[&str],
    free: impl FnOnce() + Send,
  ) -> (Option<u8>, usize) {
    let lock = self.root.join("testbed.lock");
    let held = self.held(&lock);
    let mut env = data_env(&self.root);

    for (name, value) in [
      ("BMO_TESTBED_LOCK", lock.to_str().unwrap()),
      ("BMO_TESTBED_SEATS", "1"),
      ("BMO_TESTBED_SEAT_FREE_GB", "0"),
    ] {
      env.insert(name.to_owned(), value.to_owned());
    }

    env.extend(self.handed.iter().cloned());
    env.insert(MOVE_PACE_VARIABLE.to_owned(), "20".to_owned());
    env.insert(TURN_TIMES_VARIABLE.to_owned(), self.root.join("times").to_string_lossy().into_owned());

    let command: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let ask = PlaceAsk {
      asked: Instant::now(),
      command: &command,
      adapter: Some("plain"),
      lane: Lane::Wide,
      programs: &[],
      cwd: self.work.clone(),
      env: &env,
      turn: Some("a check"),
      invocation: None,
      begun: None,
      build: None,
    };
    let mut ran = 0;
    // An order without this machine runs one here only as the last resort, which its turn says.
    let stays = placement.leaves_here_out().then_some(StaysKind::NoPlace);

    let ended = std::thread::scope(|scope| {
      scope.spawn(move || {
        free();
        drop(held);
      });
      placement.place_moving(&ask, &mut |race| {
        assert_eq!(race.stays(), stays);

        let turn = TurnAsk {
          command: "a check".to_owned(),
          invocation: None,
          lane: Lane::Wide,
          say: &|_| {},
          path: None,
          env: env.clone(),
          checkout: self.work.to_string_lossy().into_owned(),
          poll: Some(Duration::from_millis(10)),
          notice_seconds: None,
        };

        if take_turn_moving(&turn, &Stop::default(), race).had() {
          ran += 1;
        }
      })
    });

    // A run with a short past is taken for a short command and never sent.
    let _ = std::fs::remove_dir_all(self.root.join("testbed/turn-runs"));

    (ended.map(|ended| ended.code), ran)
  }

  // The one seat here held by a process of its own, since a line never shows a waiter its own holder's.
  fn held(&self, lock: &Path) -> Held {
    let free = self.root.join("free");
    let _ = std::fs::remove_file(&free);
    // With no past of its own the holder is never taken for a short command, which holds another line.
    let _ = std::fs::remove_dir_all(self.root.join("holder"));
    let line = format!("until [ -e '{}' ]; do sleep 0.02; done", free.display());
    let mut command = testbed(
      &self.work,
      &self.root.join("holder"),
      &["run", "--adapter", "plain", "--", "sh", "-c", &line],
    );
    let child = command
      .env("BMO_TESTBED_LOCK", lock)
      .env("BMO_TESTBED_SEATS", "1")
      .env("HOME", &self.root)
      .spawn()
      .unwrap();

    until("the seat is held", || !read_queue(lock).holders.is_empty(), Duration::from_secs(60));
    Held { free, child }
  }

  /// Once the run's waiters have said `line`, the job they wait on reaches its command.
  pub fn ready_once_said(&self, line: &str) {
    let said = || self.said.lock().unwrap().iter().any(|one| one == line);

    until("the wait is said", said, Duration::from_secs(60));
    self.hub.readied.store(true, Ordering::SeqCst);
  }

  // The next run is told of anew.
  pub fn listen_again(&self) {
    let (tell, told) = mpsc::channel();

    *self.hub.told.lock().unwrap() = Some(tell);
    *self.told_at.lock().unwrap() = told;
  }

  pub fn told(&self) {
    self.told_at.lock().unwrap().recv_timeout(Duration::from_secs(60)).unwrap();
  }

  pub fn told_within(&self, bound: Duration) {
    let _ = self.told_at.lock().unwrap().recv_timeout(bound);
  }

  pub fn bench(&self) -> String {
    git(&self.remote, &["for-each-ref", "--format=%(objectname)", "refs/heads/bmo-bench"])
  }

  pub fn events(&self) -> String {
    std::fs::read_to_string(self.root.join("events")).unwrap_or_default()
  }
}

pub(crate) fn built(stand: &Stand) -> String {
  git(
    &stand.testbed,
    &["for-each-ref", "--format=%(objectname)", "refs/heads/bmo-bench-binary"],
  )
}

// The testbed's tree at a release to come, a sibling beside it, and the commit it stands on.
pub(crate) fn to_come(stand: &Stand) -> (PathBuf, String) {
  let sibling = stand.root.join("sib");
  let tree = stand.root.join("build");

  checkout(&sibling, "testbed = 0\n");
  git(&sibling, &["remote", "add", "origin", "https://github.com/one/sib.git"]);
  git(&stand.root, &["clone", "-q", "testbed.git", "build"]);
  std::fs::write(tree.join("testbed.toml"), "testbed = 0\n[test]\nsibling_trees = [\"../sib\"]\n").unwrap();
  git(&tree, &["commit", "-q", "-a", "-m", "sibling"]);
  as_github(stand, &tree);

  let commit = git(&tree, &["rev-parse", "HEAD"]);

  (tree, commit)
}

pub(crate) fn as_github(stand: &Stand, tree: &Path) {
  let github = "https://github.com/one/testbed.git";

  git(tree, &["remote", "set-url", "origin", github]);
  git(tree, &["config", &format!("url.{}.insteadOf", stand.testbed.display()), github]);
}

// Taken away, so another push would be seen.
pub(crate) fn unpush(stand: &Stand) {
  git(&stand.testbed, &["update-ref", "-d", "refs/heads/bmo-bench-binary"]);
}
