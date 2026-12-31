//! What the binary's tests stand on: the binary run in a directory of the test's own, its lanes, logs and
//! close line there, standing for no harness, inside no turn and placed nowhere unless the test names an
//! endpoint; and a git checkout made for a test.

use std::borrow::{Borrow, BorrowMut};
use std::io::Read as _;
use std::ops::{Deref, DerefMut};
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a wait on a condition goes before its test fails, saying what it waited for.
pub const PATIENCE: Duration = Duration::from_secs(240);

/// How a run of the binary ended.
pub struct Ran {
  pub code: i32,
  pub out: String,
  pub err: String,
}

/// The binary as a test starts it: in `dir`, on the test's own lock and data root under `data`.
pub fn testbed(dir: &Path, data: &Path, args: &[&str]) -> Command {
  let mut command = Command::new(env!("CARGO_BIN_EXE_bmo-testbed"));

  command
    .args(args)
    .current_dir(dir)
    .env("BMO_TESTBED_LOCK", data.join("testbed.lock"))
    // A share of the threads no machine's load reaches, so the load of the machine running the tests never
    // makes it loaded; a test of the load names its own.
    .env("BMO_TESTBED_LOADED_PERCENT", "1000000")
    // A stand-in `ssh` refusing for good is tried again without the policy's pauses.
    .env("BMO_TESTBED_PLACED_PAUSE_MS", "1")
    // A stand-in machine is asked and waited for as long as any wait of a test, so a busy machine answers in
    // time; a test of an unanswering one names its own.
    .env("BMO_TESTBED_PLACED_ASK_MS", PATIENCE.as_millis().to_string())
    .env("BMO_TESTBED_PLACED_GRACE_MS", PATIENCE.as_millis().to_string())
    .env_remove("BMO_TESTBED_COMPILE_CACHE_WAIT_MS")
    // The scratch folder of a test run above is that run's, and its library is preloaded into nothing here.
    .env_remove("BMO_TESTBED_SCRATCH")
    .env_remove("BMO_TESTBED_TMPDIR")
    .env_remove("TMPDIR")
    .env_remove("LD_PRELOAD")
    // The memory gate off, so the memory of the machine running the tests never holds a command back.
    .env("BMO_TESTBED_SEAT_FREE_GB", "0")
    .env("BMO_DATA_DIR", data)
    // A runtime directory holding no socket of the service manager's, as a test home's is.
    .env("XDG_RUNTIME_DIR", data)
    .env_remove("DBUS_SESSION_BUS_ADDRESS")
    // The per-test limit a run of these tests hands them is not the one the binary under test hands on.
    .env_remove("BUN_OPTIONS")
    .env_remove("CLAUDE_PID")
    .env_remove("BMO_TESTBED_SCOPE")
    .env_remove("BMO_TESTBED_CALL")
    .env_remove("BMO_TESTBED_SERVICE")
    .env_remove("BMO_TESTBED_TELL_RUNS")
    .env_remove("BMO_TESTBED_TOKEN")
    .env_remove("BMO_TESTBED_HELD")
    .env_remove("BMO_TESTBED_GO")
    .env_remove("BMO_TESTBED_TIED")
    .env_remove("BMO_TESTBED_PLACED_GAP_MS")
    .env_remove("BMO_TESTBED_FRONT")
    .env_remove("BMO_TESTBED_NEXT")
    .env_remove("BMO_TESTBED_AHEAD")
    .env_remove("BMO_TESTBED_BACK_ON")
    .env_remove("BMO_TESTBED_PLACEMENT")
    .env_remove("BMO_TESTBED_PLACED")
    .env_remove("BMO_TESTBED_MACHINE")
    .env_remove("BMO_TESTBED_MAINS_CURRENT")
    .env_remove("BMO_TESTBED_CLOSE_BENCH")
    // The folder a testbed running the tests was called from is that run's, and a binary under test stands
    // in the folder its test gives it.
    .env_remove("BMO_TESTBED_CALLED_FROM")
    .env_remove("BMO_TESTBED_CHECKOUTS")
    .env_remove("BMO_TESTBED_SET_SHARED")
    .env_remove("BMO_DEPLOY_UNIT")
    // An event the binary under test sends reaches no hook and no receiver but one its test names.
    .env_remove("BMO_TESTBED_EVENT_HOOK")
    .env_remove("RECEIVER_ADDRESS")
    // A testbed run under test finds no agency road but the one its test names, and no credential on it
    // but its own key and the old token its test's env file names.
    .env_remove("AGENCY_ADDRESS")
    .env_remove("BMO_AGENCY_URL")
    .env_remove("AGENCY_CONTROL_PORT")
    .env_remove("AGENCY_CONTROL_TOKEN")
    .env_remove("AGENCY_CONTROL_TOKEN_FILE")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
  command
}

/// A started run killed and reaped as it is dropped, so a test that fails leaves none running.
pub struct Running(pub Child);

impl Drop for Running {
  fn drop(&mut self) {
    // Both refuse a run already waited out, which leaves nothing to end.
    let _ = self.0.kill();
    let _ = self.0.wait();
  }
}

impl Deref for Running {
  type Target = Child;

  fn deref(&self) -> &Child {
    &self.0
  }
}

impl DerefMut for Running {
  fn deref_mut(&mut self) -> &mut Child {
    &mut self.0
  }
}

impl Borrow<Child> for Running {
  fn borrow(&self) -> &Child {
    &self.0
  }
}

impl BorrowMut<Child> for Running {
  fn borrow_mut(&mut self) -> &mut Child {
    &mut self.0
  }
}

/// A started run waited out.
pub fn finished(mut started: impl BorrowMut<Child>) -> Ran {
  let run = started.borrow_mut();

  drop(run.stdin.take());

  let out = drained(run.stdout.take());
  let err = drained(run.stderr.take());
  let began = Instant::now();
  let status = loop {
    if let Some(status) = run.try_wait().expect("the binary ends") {
      break status;
    }

    if began.elapsed() >= PATIENCE {
      let _ = run.kill();
      let _ = run.wait();

      panic!(
        "the run never ended:\n{}\n{}",
        String::from_utf8_lossy(&out.0.lock().unwrap()),
        String::from_utf8_lossy(&err.0.lock().unwrap())
      );
    }

    std::thread::sleep(Duration::from_millis(20));
  };
  let said = |(bytes, reader): Drained| {
    reader.join().expect("the output reads");
    String::from_utf8_lossy(&bytes.lock().unwrap()).into_owned()
  };

  Ran {
    code: status.code().unwrap_or(-1),
    out: said(out),
    err: said(err),
  }
}

type Drained = (Arc<Mutex<Vec<u8>>>, JoinHandle<()>);

// The pipe read as it is written, so what was said stands even for a run that is ended.
fn drained(pipe: Option<impl std::io::Read + Send + 'static>) -> Drained {
  let bytes = Arc::new(Mutex::new(Vec::new()));
  let into = Arc::clone(&bytes);
  let reader = std::thread::spawn(move || {
    let Some(mut pipe) = pipe else { return };
    let mut read = [0_u8; 4096];

    while let Ok(length @ 1..) = pipe.read(&mut read) {
      into.lock().unwrap().extend_from_slice(&read[..length]);
    }
  });

  (bytes, reader)
}

/// The number of a process that has ended, as a harness that has gone.
pub fn gone_harness() -> String {
  let mut ended = Command::new("true").spawn().unwrap();
  let pid = ended.id();

  ended.wait().unwrap();
  pid.to_string()
}

/// A run started in a group of its own ended, and what it left in that group taken with it.
pub fn ended(run: Child) -> Ran {
  let group = run.id();
  let done = finished(run);

  // SAFETY: what the run left in its own group goes with it.
  unsafe { libc::kill(-(group as i32), libc::SIGKILL) };
  done
}

/// The binary run to its end.
pub fn ran(command: &mut Command) -> Ran {
  finished(command.spawn().expect("the binary starts"))
}

/// The command given this account's Rust toolchain, which a test moving `HOME` would otherwise lose.
pub fn with_toolchain(command: &mut Command) -> &mut Command {
  for (variable, folder) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
    let held = std::env::var_os(variable)
      .unwrap_or_else(|| Path::new(&std::env::var_os("HOME").unwrap()).join(folder).into_os_string());

    command.env(variable, held);
  }

  command
}

/// The binary left with no test server to stand: a `pg_config` of the test's own, first on `PATH`, says one line
/// and fails before the server's folder is reached.
pub fn without_server<'a>(command: &'a mut Command, dir: &Path) -> &'a mut Command {
  let programs = dir.join("no-server");

  std::fs::create_dir_all(&programs).unwrap();

  // Written by a child, so no descriptor of this process holds it open for writing.
  let written = Command::new("sh")
    .args([
      "-c",
      "printf '#!/bin/sh\\necho \"%s\" >&2\\nexit 1\\n' \"$2\" > \"$1\" && chmod 700 \"$1\"",
      "sh",
    ])
    .arg(programs.join("pg_config"))
    .arg(NO_SERVER)
    .status()
    .unwrap();

  assert!(written.success());

  let path = std::env::var_os("PATH").unwrap_or_default();
  let path = std::env::join_paths(std::iter::once(programs).chain(std::env::split_paths(&path))).unwrap();

  command.env("PATH", path).env_remove("BMO_TEST_POSTGRES")
}

/// What the `pg_config` of `without_server` says.
pub const NO_SERVER: &str = "no PostgreSQL stands here";

/// A git command in a directory, which must succeed; what it printed.
pub fn git(dir: &Path, args: &[&str]) -> String {
  let done = Command::new("git")
    .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
    .args(args)
    .current_dir(dir)
    .stdin(Stdio::null())
    .output()
    .expect("git runs");

  assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
  String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

/// A checkout with one commit, holding the declaration given.
pub fn checkout(dir: &Path, declaration: &str) {
  std::fs::create_dir_all(dir).unwrap();
  git(dir, &["init", "-q", "-b", "main"]);
  std::fs::write(dir.join("testbed.toml"), declaration).unwrap();
  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "start"]);
}

/// An executable put in place by a process of its own: a test of this process forking while the file was
/// written here would hold it open for writing, and running it would then fail as a busy text file.
pub fn install(script: &str, at: &Path) {
  let source = at.with_extension("source");

  std::fs::write(&source, script).unwrap();
  assert!(
    Command::new("install")
      .arg("-m")
      .arg("755")
      .arg(&source)
      .arg(at)
      .status()
      .unwrap()
      .success()
  );
}

/// A bounded wait on a condition.
pub fn until(what: &str, condition: impl Fn() -> bool, within: Duration) {
  let began = Instant::now();

  while !condition() {
    assert!(began.elapsed() < within, "never came: {what}");
    std::thread::sleep(Duration::from_millis(20));
  }
}

/// The closes of a file by those that had it open for reading only, counted from the moment the watch is made.
pub struct ReadCloses {
  events: std::fs::File,
  seen: usize,
}

impl ReadCloses {
  pub fn of(file: &Path) -> Self {
    let path = std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap();
    // SAFETY: the call takes flags and touches no memory of this process.
    let raw = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };

    assert!(raw >= 0, "no inotify: {}", std::io::Error::last_os_error());

    // SAFETY: the descriptor was just opened and nothing else owns it.
    let events = unsafe { std::fs::File::from_raw_fd(raw) };
    // SAFETY: the path is a string ended by a nul that outlives the call.
    let watch =
      unsafe { libc::inotify_add_watch(events.as_raw_fd(), path.as_ptr(), libc::IN_CLOSE_NOWRITE) };

    assert!(watch >= 0, "{}: not watched: {}", file.display(), std::io::Error::last_os_error());

    Self { events, seen: 0 }
  }

  /// Waits until at least `times` closes were seen. The kernel merges equal events nobody has read yet, so the
  /// count may run behind the closes and never ahead of them.
  pub fn until_seen(&mut self, times: usize) {
    let began = Instant::now();
    let mut read = [0_u8; 4096];

    while self.seen < times {
      assert!(began.elapsed() < PATIENCE, "waited in vain for {times} reads, saw {}", self.seen);

      match self.events.read(&mut read) {
        // An event of a watched file carries no name, so each is the bare record.
        Ok(length) => self.seen += length / std::mem::size_of::<libc::inotify_event>(),
        Err(why) if why.kind() == std::io::ErrorKind::WouldBlock => {
          std::thread::sleep(Duration::from_millis(5));
        }
        Err(why) => panic!("inotify not read: {why}"),
      }
    }
  }
}

/// One instruction a stand-in receiver was handed: the authorization it carried and its body.
#[derive(Clone, Debug)]
pub struct Noticed {
  pub authorization: String,
  pub body: serde_json::Value,
}

/// A stand-in receiver: `POST /instructions` answers `status` with the row it would have queued, and it has no other
/// route. What it was handed, and the address it serves on, which ends with the runtime.
pub struct ReceiverStand {
  _runtime: tokio::runtime::Runtime,
  pub address: String,
  noticed: std::sync::Arc<std::sync::Mutex<Vec<Noticed>>>,
  turned_away: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl ReceiverStand {
  pub fn answering(status: u16) -> Self {
    Self::serving(status, None)
  }

  /// A stand that takes the one bearer given and answers every other credential 401, as a receiver of a release
  /// that knows one token only does; the authorizations it turned away are kept.
  pub fn admitting(bearer: &str) -> Self {
    Self::admitting_or(bearer, 401)
  }

  /// The same, answering `refusal` to a credential it does not take.
  pub fn admitting_or(bearer: &str, refusal: u16) -> Self {
    Self::serving(201, Some((format!("Bearer {bearer}"), refusal)))
  }

  fn serving(status: u16, admits: Option<(String, u16)>) -> Self {
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;

    let runtime = tokio::runtime::Builder::new_multi_thread()
      .worker_threads(1)
      .enable_all()
      .build()
      .unwrap();
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let noticed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let keeping = std::sync::Arc::clone(&noticed);
    let turned_away = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let turning = std::sync::Arc::clone(&turned_away);
    let status = StatusCode::from_u16(status).unwrap();
    let app = axum::Router::new().route(
      "/instructions",
      axum::routing::post(move |headers: HeaderMap, axum::Json(body): axum::Json<serde_json::Value>| {
        let refusal = turns_away(&headers, admits.as_ref(), &turning);
        let authorization = headers
          .get("authorization")
          .and_then(|value| value.to_str().ok())
          .unwrap_or_default()
          .to_owned();
        let mut kept = keeping.lock().unwrap();

        if let Some(refusal) = refusal {
          return std::future::ready(refusal);
        }

        kept.push(Noticed {
          authorization,
          body,
        });

        let id = kept.len();

        std::future::ready((status, axum::Json(serde_json::json!({ "id": id }))).into_response())
      }),
    );

    runtime.spawn(async move { axum::serve(listener, app).await });
    Self {
      _runtime: runtime,
      address,
      noticed,
      turned_away,
    }
  }

  /// The authorizations the stand turned away with 401, in order.
  pub fn turned_away(&self) -> Vec<String> {
    self.turned_away.lock().unwrap().clone()
  }

  /// The instructions handed so far, in order.
  pub fn noticed(&self) -> Vec<Noticed> {
    self.noticed.lock().unwrap().clone()
  }

  /// The receiver's own env file written under a data root, naming this stand, and the testbed's identity key
  /// beside it.
  pub fn written_under(&self, data_root: &Path, key: &str) {
    let file = data_root.join("env/receiver.env");

    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, format!("RECEIVER_ADDRESS={}\n", self.address)).unwrap();
    written_key(data_root, key);
  }
}

// The refusal a stand that admits one bearer answers any other with, its authorization kept; none where the request is
// admitted.
fn turns_away(
  headers: &axum::http::HeaderMap,
  admits: Option<&(String, u16)>,
  turned_away: &std::sync::Mutex<Vec<String>>,
) -> Option<axum::response::Response> {
  use axum::response::IntoResponse;

  let (admits, refusal) = admits?;
  let carried = headers.get("authorization").and_then(|value| value.to_str().ok()).unwrap_or_default();

  if carried == admits {
    return None;
  }

  turned_away.lock().unwrap().push(carried.to_owned());

  Some(axum::http::StatusCode::from_u16(*refusal).unwrap().into_response())
}

/// The old token the receiver's env file names, beside its address.
pub fn written_old_token(data_root: &Path, token: &str) {
  use std::io::Write as _;

  let mut file = std::fs::OpenOptions::new()
    .append(true)
    .open(data_root.join("env/receiver.env"))
    .unwrap();

  writeln!(file, "RECEIVER_TOKEN={token}").unwrap();
}

/// The testbed's own identity key written under a data root, where the verbs that call other units find it.
pub fn written_key(data_root: &Path, key: &str) {
  let file = bmo_testbed_core::identity::key_file(data_root, "testbed");

  std::fs::create_dir_all(file.parent().unwrap()).unwrap();
  std::fs::write(file, format!("{key}\n")).unwrap();
}

/// Whether `recorded`, a process's `/proc/self/cgroup`, is a step's fence and not the group this test runs in,
/// which is one too where the test is a check step's.
pub fn in_own_step_fence(recorded: &str) -> bool {
  let name = recorded.trim().rsplit('/').next().unwrap_or_default();

  name.starts_with(bmo_testbed_core::step_fence::STEP_MARK) && recorded != own_group()
}

pub fn own_group() -> String {
  std::fs::read_to_string("/proc/self/cgroup").unwrap()
}
