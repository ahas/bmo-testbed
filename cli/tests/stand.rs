//! What the binary's tests stand on: the binary run in a directory of the test's own, its lanes, logs and
//! close line there, standing for no harness, inside no turn and placed nowhere unless the test names an
//! endpoint; and a git checkout made for a test.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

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
    .env_remove("BMO_TESTBED_COMPILE_CACHE_WAIT_MS")
    // The memory gate off, so the memory of the machine running the tests never holds a command back.
    .env("BMO_TESTBED_SEAT_FREE_GB", "0")
    .env("BMO_DATA_DIR", data)
    // A runtime directory holding no socket of the service manager's, as a test home's is.
    .env("XDG_RUNTIME_DIR", data)
    .env_remove("DBUS_SESSION_BUS_ADDRESS")
    .env_remove("CLAUDE_PID")
    .env_remove("BMO_TESTBED_SCOPE")
    .env_remove("BMO_TESTBED_SERVICE")
    .env_remove("BMO_TESTBED_TOKEN")
    .env_remove("BMO_TESTBED_HELD")
    .env_remove("BMO_TESTBED_GO")
    .env_remove("BMO_TESTBED_FRONT")
    .env_remove("BMO_TESTBED_NEXT")
    .env_remove("BMO_TESTBED_PLACEMENT")
    .env_remove("BMO_TESTBED_PLACED")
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

/// A started run waited out.
pub fn finished(run: Child) -> Ran {
  let done = run.wait_with_output().expect("the binary ends");

  Ran {
    code: done.status.code().unwrap_or(-1),
    out: String::from_utf8_lossy(&done.stdout).into_owned(),
    err: String::from_utf8_lossy(&done.stderr).into_owned(),
  }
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
