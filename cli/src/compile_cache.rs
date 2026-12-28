//! `compile-cache` (docs/boundary.md, 「`compile-cache`」; docs/deploy.md, 「The compile cache」): the compile
//! cache's server probed by storing a compile and finding it again, restarted behind the gate where it cannot,
//! and told of once where that does not bring it back. A timer runs it.

use std::collections::HashMap;
use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use bmo_testbed_backup::outcome::Voice as _;
use bmo_testbed_core::events::Event;
use bmo_testbed_core::machine_hook::machine_hook;
use bmo_testbed_core::policy::compile_cache::COMPILE_CACHE;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::queue::{LockWait, take_lock};
use bmo_testbed_core::turn::{NOT_RUN_EXIT_CODE, process_env};
use bmo_testbed_core::verb::data_root;
use bmo_testbed_suite::cargo::CACHE_PROGRAM;
use bmo_testbed_suite::compile_cache::{GATE_DIR_NAME, close_gate};
use bmo_testbed_suite::crates::{account_home, cargo_target_root, on_path};
use serde::Deserialize;

use crate::backup::{Printed, output_is_journal};

/// The variable capping every wait of this verb, in milliseconds, so a test waits out no real bound.
pub const WAIT_VARIABLE: &str = "BMO_TESTBED_COMPILE_CACHE_WAIT_MS";

/// The file under the data root holding what stays broken; while it stands the event is not sent again.
pub const BROKEN_FILE: &str = "testbed/compile-cache-broken";

const LOCK_NAME: &str = "compile-cache.lock";
const SCRATCH_DIR: &str = "testbed/compile-cache-probe";
// The variable naming the server's folder, taken from the client so that no answer of its own passes for one.
const STORE_VARIABLE: &str = "SCCACHE_DIR";

/// 0 where the cache is healthy, was revived or is not on this machine, 1 where it stays broken, 75 where
/// another run holds the lock.
pub fn compile_cache() -> u8 {
  let words = &COMPILE_CACHE.words;
  let env = process_env();
  let root = data_root();
  let mut say = Printed {
    journal: output_is_journal(env.get("JOURNAL_STREAM").map(String::as_str)),
  };
  let Some(program) = on_path(CACHE_PROGRAM) else {
    say.line(&fill_marks(&words.no_program, &[("program", CACHE_PROGRAM)]));
    return 0;
  };
  let wait = LockWait {
    holder: words.holder.clone(),
    ..LockWait::default()
  };
  let _ = std::fs::create_dir_all(root.join("locks"));
  let Some(_held) = take_lock(&root.join("locks").join(LOCK_NAME), 0.0, wait) else {
    eprintln!("{}", words.locked);
    return NOT_RUN_EXIT_CODE;
  };
  let server = Server {
    program,
    store: account_home().join(&COMPILE_CACHE.store_dir),
    gate: cargo_target_root().join(GATE_DIR_NAME),
    scratch: root.join(SCRATCH_DIR),
    cap: env.get(WAIT_VARIABLE).and_then(|named| named.parse().ok()).map(Duration::from_millis),
  };
  let _ = std::fs::create_dir_all(server.scratch.join("out"));
  let told = root.join(BROKEN_FILE);

  let said = match server.tend() {
    Ok(revived) => {
      let _ = std::fs::remove_file(&told);

      match revived {
        Some(why) => say.line(&fill_marks(&words.revived, &[("why", &why)])),
        None => say.line(&words.healthy),
      }

      return 0;
    }
    Err(said) => said,
  };
  let first = !told.exists();

  say.failure(&fill_marks(&words.broken, &[("said", &said)]));
  let _ = std::fs::create_dir_all(root.join("testbed"));
  let _ = std::fs::write(&told, &said);

  if first {
    machine_hook(&root, &env).send(&Event {
      name: "compile-cache-broken",
      commit: None,
      summary: fill_marks(&words.summary, &[("said", &said)]),
      detail: serde_json::json!({ "said": said }),
    });
  }

  1
}

// What a check found: a fault a restart is made for at once, or one it is made for only when seen twice.
enum Fault {
  Now(String),
  IfAgain(String),
}

impl Fault {
  fn why(self) -> String {
    match self {
      Self::Now(why) | Self::IfAgain(why) => why,
    }
  }
}

#[derive(Deserialize)]
struct Answer {
  cache_location: String,
  // Null where no server stands and the client answers from its own settings. The cache's size is null on a
  // server that has stored nothing yet, so it tells no such thing.
  effective_cache_mode: Option<String>,
  stats: Counts,
}

#[derive(Deserialize)]
struct Counts {
  cache_writes: u64,
  cache_hits: Hits,
}

#[derive(Deserialize)]
struct Hits {
  counts: HashMap<String, u64>,
}

impl Answer {
  fn hits(&self) -> u64 {
    self.stats.cache_hits.counts.values().sum()
  }
}

struct Server {
  program: PathBuf,
  store: PathBuf,
  gate: PathBuf,
  scratch: PathBuf,
  cap: Option<Duration>,
}

impl Server {
  // None where the cache is healthy, what was wrong where a restart mended it, and what is wrong otherwise.
  fn tend(&self) -> Result<Option<String>, String> {
    let fault = match self.check() {
      Ok(()) => return Ok(None),
      Err(Fault::Now(why)) => why,
      Err(Fault::IfAgain(_)) => {
        std::thread::sleep(self.bound(COMPILE_CACHE.retry_seconds));

        match self.check() {
          Ok(()) => return Ok(None),
          Err(again) => again.why(),
        }
      }
    };

    match self.revive() {
      Ok(()) => Ok(Some(fault)),
      Err(why) => Err(format!("{fault}; {why}")),
    }
  }

  fn check(&self) -> Result<(), Fault> {
    let words = &COMPILE_CACHE.words;
    let unit = &COMPILE_CACHE.server_unit;

    // Asked first: a client run with no server standing may start one of its own on the cache's port.
    if self.systemctl(&["is-active", "--quiet", unit]).is_err() {
      return Err(Fault::Now(fill_marks(&words.inactive, &[("unit", unit)])));
    }

    let answer = self.answer().map_err(Fault::IfAgain)?;

    if answer.effective_cache_mode.is_none() {
      return Err(Fault::IfAgain(words.no_server.clone()));
    }

    if !self.holds_the_store(&answer) {
      return Err(Fault::Now(fill_marks(&words.elsewhere, &[("location", &answer.cache_location)])));
    }

    self.probe(&answer).map_err(Fault::IfAgain)
  }

  // A compile no earlier one matches is stored, then compiled again and found.
  fn probe(&self, before: &Answer) -> Result<(), String> {
    let words = &COMPILE_CACHE.words;
    let source = self.scratch.join("probe.rs");
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let text = format!("pub fn probe_{}_{nanos}() {{}}\n", std::process::id());

    std::fs::write(&source, text).map_err(|why| why.to_string())?;

    let compile = || {
      let mut command = Command::new(&self.program);

      command
        .args(["rustc", "--crate-name", "compile_cache_probe", "--crate-type", "lib"])
        .args(["--emit=dep-info,metadata,link", "--out-dir"])
        .arg(self.scratch.join("out"))
        .arg(&source);
      self
        .ran(&mut command, COMPILE_CACHE.compile_seconds)
        .map_err(|why| fill_marks(&words.compile_failed, &[("why", &why)]))
    };

    compile()?;

    let stored = self.until(COMPILE_CACHE.written_seconds, || {
      Ok(self.answer()?.stats.cache_writes > before.stats.cache_writes)
    })?;

    if !stored {
      return Err(words.not_stored.clone());
    }

    // Again until found: another build's write can be the one counted above, before this one's has landed.
    let found = self.until(COMPILE_CACHE.written_seconds, || {
      let hits = self.answer()?.hits();

      compile()?;
      Ok(self.answer()?.hits() > hits)
    })?;

    if found { Ok(()) } else { Err(words.not_found.clone()) }
  }

  // The server restarted with the cache closed to builds, and checked again before it is opened to them.
  fn revive(&self) -> Result<(), String> {
    let words = &COMPILE_CACHE.words;
    let unit = &COMPILE_CACHE.server_unit;
    let drain = self.bound(COMPILE_CACHE.drain_seconds);
    let _closed = close_gate(&self.gate, drain)
      .ok_or_else(|| fill_shown(&words.busy, &[("seconds", &drain.as_secs())]))?;

    self.systemctl(&["stop", unit])?;
    // A server some client started on its own outlives the unit's stop; where none stands this fails.
    let _ = self.ran(self.client().arg("--stop-server"), COMPILE_CACHE.answer_seconds);
    self.systemctl(&["start", unit])?;

    let up = self.until(COMPILE_CACHE.start_seconds, || {
      Ok(
        self
          .answer()
          .is_ok_and(|answer| answer.effective_cache_mode.is_some() && self.holds_the_store(&answer)),
      )
    })?;

    if !up {
      return Err(words.not_up.clone());
    }

    self.check().map_err(Fault::why)
  }

  fn holds_the_store(&self, answer: &Answer) -> bool {
    // As the server words a folder on disk.
    answer.cache_location == format!("Local disk: {:?}", self.store)
  }

  fn client(&self) -> Command {
    let mut command = Command::new(&self.program);

    command.env_remove(STORE_VARIABLE);
    command
  }

  fn answer(&self) -> Result<Answer, String> {
    let words = &COMPILE_CACHE.words;
    let said = |why: String| fill_marks(&words.no_answer, &[("why", &why)]);
    let mut command = self.client();

    command.args(["--show-stats", "--stats-format", "json"]);

    let out = self.ran(&mut command, COMPILE_CACHE.answer_seconds).map_err(said)?;

    serde_json::from_slice(&out).map_err(|why| said(why.to_string()))
  }

  fn systemctl(&self, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new("systemctl");

    command.arg("--user").args(args);
    self.ran(&mut command, COMPILE_CACHE.control_seconds).map(drop).map_err(|why| {
      let line = format!("systemctl --user {}", args.join(" "));

      fill_marks(&COMPILE_CACHE.words.command_failed, &[("command", &line), ("why", &why)])
    })
  }

  // The command's standard output, its group killed where it has not ended within the bound. Written to files,
  // so a process it leaves behind holds no pipe this run waits on.
  fn ran(&self, command: &mut Command, seconds: u64) -> Result<Vec<u8>, String> {
    let bound = self.bound(seconds);
    let out = self.scratch.join("stdout");
    let err = self.scratch.join("stderr");
    let made = |path: &PathBuf| File::create(path).map_err(|why| why.to_string());
    let mut child = command
      .stdin(Stdio::null())
      .stdout(made(&out)?)
      .stderr(made(&err)?)
      .process_group(0)
      .spawn()
      .map_err(|why| why.to_string())?;
    let deadline = Instant::now() + bound;
    let status = loop {
      if let Some(status) = child.try_wait().map_err(|why| why.to_string())? {
        break status;
      }

      if Instant::now() >= deadline {
        if let Ok(group) = libc::pid_t::try_from(child.id()) {
          // SAFETY: killpg sends a signal to a process group by its number and touches no memory.
          unsafe { libc::killpg(group, libc::SIGKILL) };
        }

        let _ = child.wait();

        return Err(fill_shown(&COMPILE_CACHE.words.overran, &[("seconds", &bound.as_secs())]));
      }

      std::thread::sleep(Duration::from_millis(10));
    };

    if status.success() {
      return std::fs::read(&out).map_err(|why| why.to_string());
    }

    let words = std::fs::read_to_string(&err).unwrap_or_default();
    let last = words.lines().rev().find(|line| !line.trim().is_empty());

    Err(last.map_or_else(|| status.to_string(), str::to_owned))
  }

  // Whether `done` came true within the bound.
  fn until(&self, seconds: u64, mut done: impl FnMut() -> Result<bool, String>) -> Result<bool, String> {
    let deadline = Instant::now() + self.bound(seconds);

    loop {
      if done()? {
        return Ok(true);
      }

      if Instant::now() >= deadline {
        return Ok(false);
      }

      std::thread::sleep(Duration::from_millis(COMPILE_CACHE.poll_milliseconds));
    }
  }

  fn bound(&self, seconds: u64) -> Duration {
    let bound = Duration::from_secs(seconds);

    self.cap.map_or(bound, |cap| bound.min(cap))
  }
}
