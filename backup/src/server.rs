//! The drill's own PostgreSQL server (docs/backup.md, 「The restore drill」): a cluster made in the drill's
//! folder, answering on a socket there and nowhere else, and stopped when the value holding it goes.

use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use bmo_testbed_core::policy::fill_shown;
use sqlx::postgres::PgConnectOptions;

use crate::destination::{quoted, ran};
use crate::policy::BACKUP;

/// A running server, its programs' folder and the socket it answers on.
pub struct DrillServer {
  child: Child,
  bin: PathBuf,
  socket: PathBuf,
}

fn exited(what: &str, code: Option<i32>, said: &str) -> String {
  fill_shown(
    &BACKUP.words.exited,
    &[("what", &what), ("code", &code.unwrap_or(-1)), ("said", &quoted(said))],
  )
}

impl DrillServer {
  /// A cluster made under `dir` by the installed PostgreSQL programs and started, once it answers.
  pub fn start(dir: &Path) -> Result<Self, String> {
    let names = &BACKUP.names;
    let bin = {
      let mut command = Command::new("pg_config");

      command.arg("--bindir");
      PathBuf::from(ran(command, "pg_config", &[])?.trim())
    };
    let data = dir.join(&names.drill_server);
    let socket = dir.join(&names.drill_socket);
    let log = dir.join(&names.drill_log);

    let mut initdb = Command::new(bin.join("initdb"));

    initdb
      .arg("-D")
      .arg(&data)
      .arg(format!("--username={}", names.drill_user))
      .args(["--encoding=UTF8", "--locale=C.UTF-8", "--auth-local=trust", "--auth-host=reject"])
      .args(["--no-sync", "--no-instructions"]);
    ran(initdb, "initdb", &[])?;
    std::fs::DirBuilder::new()
      .mode(0o700)
      .create(&socket)
      .map_err(|why| format!("{}: {why}", socket.display()))?;

    let said = std::fs::File::create(&log).map_err(|why| format!("{}: {why}", log.display()))?;
    let also_said = said.try_clone().map_err(|why| format!("{}: {why}", log.display()))?;
    let mut command = Command::new(bin.join("postgres"));

    command
      .arg("-D")
      .arg(&data)
      .arg("-k")
      .arg(&socket)
      .args(["-p", &BACKUP.numbers.server_port.to_string(), "-c", "listen_addresses="]);

    for (name, value) in &BACKUP.server_settings {
      command.args(["-c", &format!("{name}={value}")]);
    }

    let child = command
      .stdin(Stdio::null())
      .stdout(said)
      .stderr(also_said)
      .spawn()
      .map_err(|why| fill_shown(&BACKUP.words.unstarted, &[("what", &"postgres"), ("why", &why)]))?;
    let mut server = Self { child, bin, socket };

    server.wait_until_it_answers(&log)?;
    Ok(server)
  }

  // Asked until it answers, however long it takes, or until it has ended.
  fn wait_until_it_answers(&mut self, log: &Path) -> Result<(), String> {
    loop {
      let ready = self
        .client("pg_isready")
        .args(["--quiet", "--dbname=postgres"])
        .stdin(Stdio::null())
        .status()
        .map_err(|why| fill_shown(&BACKUP.words.unstarted, &[("what", &"pg_isready"), ("why", &why)]))?;

      if ready.success() {
        return Ok(());
      }

      if let Some(status) = self.child.try_wait().map_err(|why| why.to_string())? {
        return Err(exited("postgres", status.code(), &std::fs::read_to_string(log).unwrap_or_default()));
      }

      std::thread::sleep(Duration::from_millis(BACKUP.numbers.server_start_poll_milliseconds));
    }
  }

  /// One of the server's own client programs, aimed at it.
  pub fn client(&self, program: &str) -> Command {
    let mut command = Command::new(self.bin.join(program));

    command
      .arg(format!("--host={}", self.socket.display()))
      .arg(format!("--port={}", BACKUP.numbers.server_port))
      .arg(format!("--username={}", BACKUP.names.drill_user));
    command
  }

  /// How a connection reaches one of its databases.
  pub fn database(&self, name: &str) -> PgConnectOptions {
    PgConnectOptions::new()
      .socket(&self.socket)
      .port(BACKUP.numbers.server_port)
      .username(&BACKUP.names.drill_user)
      .database(name)
  }
}

impl Drop for DrillServer {
  // An immediate shutdown, which ends the server's own processes too; nothing in the cluster is kept.
  fn drop(&mut self) {
    if let (Ok(None), Ok(pid)) = (self.child.try_wait(), libc::pid_t::try_from(self.child.id())) {
      // SAFETY: the child is not reaped yet, so the pid is still its own.
      unsafe { libc::kill(pid, libc::SIGQUIT) };
    }

    let _ = self.child.wait();
  }
}
