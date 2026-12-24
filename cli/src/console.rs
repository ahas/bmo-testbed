//! `test console` (docs/boundary.md, 「`test console`」): the one browser-console verb. The console the
//! repository's declaration keeps is brought up, waited into answering ready, the files given are run
//! through the same path `test suite` takes, the tally and the absolute paths of both logs are printed,
//! and the console is taken down again unless it was left standing. Every failure names the stage that
//! failed and prints the console log's path.

use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bmo_testbed_core::declaration::{Console as Declared, Repository};
use bmo_testbed_core::policy::console::CONSOLE;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::run::log_name;
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root, local_path};
use bmo_testbed_suite::log::tally_of;
use bmo_testbed_suite::run::{SuiteAsk, run_saying};

use crate::own::{called_from, run_own};
use crate::recorded::suite_record;
use crate::words::{BINARY, ConsoleArgs};

/// Where the console log of one call stands: under the data root's `testbed/`, in the file shape every
/// other run's log keeps.
fn console_log() -> PathBuf {
  data_root().join("testbed").join(log_name(now_ms(), "console"))
}

/// Every line of the call, said at once: written to the console log and printed. Held in a lock because
/// the suite run hands its lines from more than one thread.
struct Log {
  path: PathBuf,
  held: std::fs::File,
}

impl Log {
  fn make(path: &Path) -> Result<Self, String> {
    if let Some(dir) = path.parent() {
      std::fs::create_dir_all(dir).map_err(|why| format!("{}: {why}", dir.display()))?;
    }

    std::fs::File::create(path)
      .map(|held| Self {
        path: path.to_path_buf(),
        held,
      })
      .map_err(|why| format!("{}: {why}", path.display()))
  }

  fn say(&mut self, line: &str) {
    let _ = writeln!(self.held, "{line}");
    let _ = self.held.flush();
    println!("{line}");
  }

  /// The lines of a stage command's own output: kept in the log, and passed on.
  fn kept(&mut self, text: &str) {
    for line in text.lines() {
      let _ = writeln!(self.held, "{line}");
    }

    let _ = self.held.flush();

    if !text.is_empty() {
      print!("{text}");
    }
  }

  /// The one line naming the stage that failed and this call's console log, absolute.
  fn failed(&self, stage: &str) -> String {
    fill_marks(
      &CONSOLE.lines.failed,
      &[("stage", stage), ("log", &local_path(&self.path).to_string_lossy())],
    )
  }
}

fn say(said: &Mutex<Log>, line: &str) {
  if let Ok(mut log) = said.lock() {
    log.say(line);
  }
}

/// How the console answers ready: a URL it answers with a status below 400, or a loopback port whose
/// connection it accepts.
enum Ready {
  Url(String),
  Port(u16),
}

fn ready_of(declared: &Declared) -> Ready {
  match (&declared.ready_url, declared.ready_port) {
    (Some(url), _) => Ready::Url(url.clone()),
    (None, Some(port)) => Ready::Port(port),
    (None, None) => Ready::Port(0),
  }
}

impl Ready {
  /// One read of the ready read: a URL is answered below an error status, a port admits a connection,
  /// each within the policy's bound for one read. A read that does not answer at all is a console not
  /// standing.
  fn answers(&self) -> bool {
    match self {
      Self::Url(url) => {
        let client = bmo_app_transport::apply(
          reqwest::Client::builder().timeout(Duration::from_secs(CONSOLE.numbers.ask_seconds)),
          url,
        )
        .build();

        match client {
          Ok(client) => {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();

            runtime
              .map(|runtime| {
                runtime.block_on(async {
                  client.get(url).send().await.is_ok_and(|answer| answer.status().as_u16() < 400)
                })
              })
              .unwrap_or(false)
          }
          Err(_) => false,
        }
      }
      Self::Port(port) => {
        let address = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, *port));

        TcpStream::connect_timeout(&address, Duration::from_secs(CONSOLE.numbers.ask_seconds)).is_ok()
      }
    }
  }

  fn words(&self) -> String {
    match self {
      Self::Url(url) => url.clone(),
      Self::Port(port) => format!("port {port}"),
    }
  }
}

/// A declared stage command, run through `sh` from the repository's root, its output kept in the console
/// log; whether it ended 0.
fn stage(root: &Path, command: &str, said: &Mutex<Log>) -> bool {
  say(said, &format!("$ {command}"));

  let done = Command::new("sh")
    .arg("-c")
    .arg(command)
    .current_dir(root)
    .stdin(Stdio::null())
    .output();

  match done {
    Ok(done) => {
      if let Ok(mut log) = said.lock() {
        log.kept(&String::from_utf8_lossy(&done.stdout));
        log.kept(&String::from_utf8_lossy(&done.stderr));
      }

      done.status.success()
    }
    Err(why) => {
      if let Ok(mut log) = said.lock() {
        log.kept(&format!("{why}\n"));
      }

      false
    }
  }
}

/// The wait for the console to answer ready, probed on the policy's fixed interval between reads;
/// whether it answered within the bound.
fn wait_ready(ready: &Ready, bound: Duration, said: &Mutex<Log>) -> bool {
  say(said, &fill_shown(&CONSOLE.lines.waiting, &[("seconds", &bound.as_secs())]));
  let began = Instant::now();
  let every = Duration::from_millis(CONSOLE.numbers.poll_ms);

  loop {
    if ready.answers() {
      say(said, &CONSOLE.lines.ready);

      return true;
    }

    if began.elapsed() >= bound {
      return false;
    }

    std::thread::sleep(every);
  }
}

/// Bringing the console up and into answering ready: the up command, then the wait, then — where a
/// console brought up does not answer within the bound — the half-start rule of the document: taken down
/// and brought up once more, once, before the call gives up. Whether the console answers now.
fn bring_up(root: &Path, declared: &Declared, ready: &Ready, bound: Duration, said: &Mutex<Log>) -> bool {
  let up = declared.up.as_deref().unwrap_or_default();
  let down = declared.down.as_deref().unwrap_or_default();

  say(said, &CONSOLE.lines.up);

  if !stage(root, up, said) {
    return false;
  }

  if wait_ready(ready, bound, said) {
    return true;
  }

  say(said, &fill_shown(&CONSOLE.lines.half_start, &[("seconds", &bound.as_secs())]));

  if !stage(root, down, said) {
    return false;
  }

  say(said, &CONSOLE.lines.up);

  stage(root, up, said) && wait_ready(ready, bound, said)
}

/// The console taken down where the verb was not asked to leave it standing; 0, or 1 where the taking
/// down failed, its stage named.
fn take_down(root: &Path, declared: &Declared, args: &ConsoleArgs, said: &Mutex<Log>) -> u8 {
  if declared.stands_elsewhere() {
    return 0;
  }

  if args.keep {
    say(said, &CONSOLE.lines.kept);

    return 0;
  }

  say(said, &CONSOLE.lines.down);

  if stage(root, declared.down.as_deref().unwrap_or_default(), said) {
    say(said, &CONSOLE.lines.down_done);

    return 0;
  }

  let line = with_log(said, |log| log.failed("down"));
  say(said, &line);

  1
}

fn with_log(said: &Mutex<Log>, read: impl FnOnce(&Log) -> String) -> String {
  said.lock().map(|log| read(&log)).unwrap_or_default()
}

/// The call ended on a failed stage: the stage named beside the console log, and 1.
fn stage_failed(stage: &str, said: &Mutex<Log>) -> u8 {
  let line = with_log(said, |log| log.failed(stage));
  say(said, &line);

  1
}

/// `test console`: the code the call ends with.
pub fn console(args: ConsoleArgs) -> u8 {
  run_own(|code| fill_shown(&VERBS.own.unchecked, &[("code", &code)]));

  let base = called_from();
  let dir = args.checkout.as_ref().map_or_else(|| base.clone(), |named| base.join(named));
  let repo = match Repository::read(&dir) {
    Ok(repo) => repo,
    Err(refusal) => {
      eprintln!("{refusal}");

      return REFUSED_EXIT_CODE;
    }
  };

  let Some(declared) = &repo.declaration.console else {
    eprintln!("{}", CONSOLE.lines.no_declaration);

    return REFUSED_EXIT_CODE;
  };

  if args.restart && declared.stands_elsewhere() {
    eprintln!("{}", CONSOLE.lines.restart_elsewhere);

    return REFUSED_EXIT_CODE;
  }

  let log = console_log();

  let said = match Log::make(&log) {
    Ok(log) => Mutex::new(log),
    Err(why) => {
      eprintln!("console: the console log could not be written: {why}");

      return 1;
    }
  };

  let code = run_call(&repo, declared, &args, &said);
  drop(said);

  println!("{}", fill_shown(&CONSOLE.lines.console_log, &[("path", &local_path(&log).display())]));

  code
}

// The call itself, between the console log's opening and its naming; the code it ends with. The run and
// the console stages, in order; every failure names the stage that failed.
fn run_call(repo: &Repository, declared: &Declared, args: &ConsoleArgs, said: &Mutex<Log>) -> u8 {
  let root = &repo.root;
  let bound = Duration::from_secs(args.timeout.unwrap_or(CONSOLE.numbers.ready_seconds));
  let ready = ready_of(declared);

  say(said, &fill_shown(&CONSOLE.lines.probing, &[("read", &ready.words())]));

  if declared.stands_elsewhere() {
    say(said, &CONSOLE.lines.elsewhere);

    if !ready.answers() {
      return stage_failed("ready", said);
    }

    say(said, &CONSOLE.lines.ready);
  } else if args.restart {
    say(said, &CONSOLE.lines.restart);
    let down = declared.down.as_deref().unwrap_or_default();
    let up = declared.up.as_deref().unwrap_or_default();
    let restarted = match &declared.restart {
      Some(command) => stage(root, command, said),
      None => stage(root, down, said) && stage(root, up, said),
    };

    if !restarted {
      take_down(root, declared, args, said);

      return stage_failed("restart", said);
    }

    if !wait_ready(&ready, bound, said) {
      take_down(root, declared, args, said);

      return stage_failed("ready", said);
    }
  } else if ready.answers() {
    say(said, &CONSOLE.lines.ready);
  } else if !bring_up(root, declared, &ready, bound, said) {
    take_down(root, declared, args, said);

    return stage_failed("ready", said);
  }

  // The files run through the suite's own path: the machine's queue, the repository's own runners, the
  // browser tally and the run's log, with the given paths picking the files.
  let command: Vec<String> = std::iter::once(BINARY.to_owned()).chain(std::env::args().skip(1)).collect();
  let ask = SuiteAsk {
    since: None,
    picked: args.files.clone(),
    extra: Vec::new(),
    record: Some(suite_record(&data_root(), repo, command.join(" "))),
    again: false,
    race: Default::default(),
  };
  let ended = run_saying(repo, &ask, &|line| {
    for part in line.lines() {
      say(said, part);
    }
  });

  if let Some(run_log) = &ended.log {
    if let Ok(text) = std::fs::read_to_string(run_log) {
      let tally = tally_of(&text);

      say(
        said,
        &fill_shown(
          &CONSOLE.lines.tally,
          &[("passed", &tally.pass), ("failed", &tally.fail), ("skipped", &tally.skip)],
        ),
      );
    }

    say(said, &fill_shown(&CONSOLE.lines.run_log, &[("path", &local_path(run_log).display())]));
  }

  let down_code = take_down(root, declared, args, said);

  if ended.code != 0 {
    let line = with_log(said, |log| log.failed("run"));
    say(said, &line);

    return ended.code;
  }

  down_code
}
