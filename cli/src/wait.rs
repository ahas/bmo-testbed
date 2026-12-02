//! `wait` (docs/boundary.md, 「`wait`」): the one waiting device. A run of this machine's record, a run of
//! the agency service's ledger, a line of a log, or a process of the machine's own is waited out; between
//! reads the verb sleeps on the policy's fixed interval, which is the device working. Where a bound runs
//! out the verb prints one line naming what was still waited on and its last state and ends on the code
//! this machine's queue answers a ran-out wait with, so a caller tells still going from done.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

use bmo_testbed_client::TestRunState;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::wait::WAIT;
use bmo_testbed_core::process::{process_alive, process_state};
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root, local_path};
use bmo_testbed_record::Record;
use serde_json::Value;

use crate::env_file::assigned;
use crate::words::{WaitArgs, WaitWord};

/// The code a run's state answers its waiter with: 0 where it passed, 1 where it ran and failed, and the
/// ran-out code where it never ran or ended with its process gone, which is the answer that same command
/// asked over again takes.
fn end_code(state: &TestRunState) -> u8 {
  match state {
    TestRunState::Passed => 0,
    TestRunState::Failed => 1,
    _ => NOT_RUN_EXIT_CODE,
  }
}

/// A state as the device names it, the kebab-case the record's readers use.
fn state_words(state: &TestRunState) -> &'static str {
  match state {
    TestRunState::Running => "running",
    TestRunState::Passed => "passed",
    TestRunState::Failed => "failed",
    TestRunState::NotRun => "not-run",
    TestRunState::Gone => "gone",
    TestRunState::Killed => "killed",
    TestRunState::Lost => "lost",
  }
}

fn said(what: impl std::fmt::Display) -> u8 {
  eprintln!("{what}");
  REFUSED_EXIT_CODE
}

fn every() -> Duration {
  Duration::from_millis(WAIT.numbers.poll_ms)
}

fn bounded(given: Option<u64>) -> Duration {
  Duration::from_secs(given.unwrap_or(WAIT.numbers.timeout_seconds))
}

/// `wait`: the device, run to its end; the code it ends with.
pub fn wait(args: WaitArgs) -> u8 {
  match args.word {
    WaitWord::Run { id, timeout } => match id.parse::<i64>() {
      Ok(id) => run(id, bounded(timeout)),
      Err(_) => said(fill_marks(&WAIT.lines.no_id, &[("given", id.as_str())])),
    },
    WaitWord::Agent { id, timeout } => match id.parse::<i64>() {
      Ok(id) => agent(id, bounded(timeout)),
      Err(_) => said(fill_marks(&WAIT.lines.no_id, &[("given", id.as_str())])),
    },
    WaitWord::Log {
      file,
      text,
      lines,
      timeout,
    } => log_file(&file, text.as_deref(), lines, bounded(timeout)),
    WaitWord::Process { pid, timeout } => process(pid, bounded(timeout)),
  }
}

/// A run of this machine's record, read the way `status` and the service read it, waited out to the moment
/// it leaves its running state; the end line names its state, counts, the exit code that state answers
/// with, and the absolute path of its log. A row stands in the record once the run's turn has come, so an
/// id the record holds nothing for is waited on as a run that has not begun.
fn run(id: i64, bound: Duration) -> u8 {
  let lines = &WAIT.lines;
  let data = data_root();
  let began = Instant::now();
  let mut last = WAIT.agency.absent.clone();

  loop {
    let record = match Record::open(&data) {
      Ok(record) => record,
      Err(why) => {
        return said(why);
      }
    };

    match record.test_run(id) {
      Ok(Some(one)) => {
        last = state_words(&one.state).to_owned();

        if one.state != TestRunState::Running {
          let code = end_code(&one.state);

          println!(
            "{}",
            fill_marks(
              &lines.run_ended,
              &[
                ("id", &id.to_string()),
                ("state", &last),
                ("passed", &one.passed_count.to_string()),
                ("failed", &one.failed_count.to_string()),
                ("skipped", &one.skipped_count.to_string()),
                ("code", &code.to_string()),
                ("log", &local_path(Path::new(&one.log_path)).to_string_lossy()),
              ],
            )
          );

          return code;
        }
      }
      Ok(None) => {}
      Err(why) => {
        return said(why);
      }
    }

    if began.elapsed() >= bound {
      println!(
        "{}",
        fill_marks(
          &lines.run_still,
          &[
            ("id", &id.to_string()),
            ("state", &last),
            ("timeout", &whole_seconds(bound).to_string())
          ]
        )
      );

      return NOT_RUN_EXIT_CODE;
    }

    std::thread::sleep(every());
  }
}

fn whole_seconds(span: Duration) -> u64 {
  span.as_secs_f64().round() as u64
}

/// Where the agency service is reached: its base address and the bearer token it takes, each named first
/// by the environment and then by the settings file under the data root; the port variable names the
/// service on this machine's loopback. The line naming the refusal says every way the road is named.
struct Agency {
  address: String,
  token: String,
}

impl Agency {
  fn found(env: &Env, data_root: &Path) -> Result<Self, String> {
    let said = &WAIT.agency;
    let file = data_root.join(&said.env_file);
    let named = |variable: &str| {
      env
        .get(variable)
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.trim().to_owned())
        .or_else(|| assigned(&file, variable))
    };
    let address = said.address_variables.iter().find_map(|variable| named(variable)).or_else(|| {
      named(&said.port_variable).map(|port| fill_marks(&said.port_address, &[("port", &port)]))
    });
    let token = said.token_variables.iter().find_map(|variable| named(variable)).or_else(|| {
      let holding = said.token_file_variables.iter().find_map(|variable| named(variable))?;

      std::fs::read_to_string(holding).ok().map(|token| token.trim().to_owned())
    });

    match (address, token) {
      (Some(address), Some(token)) if !token.trim().is_empty() => Ok(Self { address, token }),
      _ => Err(fill_marks(&said.unnamed, &[("file", &file.to_string_lossy())])),
    }
  }

  fn at(&self, id: i64) -> String {
    format!(
      "{}{}",
      self.address.trim_end_matches('/'),
      fill_marks(&WAIT.agency.run_route, &[("id", &id.to_string())])
    )
  }

  /// One ask of the service: the state it answers, with what the run ended as and when where it has; none
  /// where the ledger holds no such run yet; the line of what went wrong where the service was not heard.
  fn asked(&self, id: i64) -> Result<Option<RunAnswer>, String> {
    let client = bmo_app_transport::apply(
      reqwest::Client::builder().timeout(Duration::from_secs(WAIT.numbers.ask_seconds)),
      &self.address,
    )
    .build()
    .map_err(|why| why.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .map_err(|why| why.to_string())?;

    runtime.block_on(async {
      let answer = client
        .get(self.at(id))
        .bearer_auth(&self.token)
        .send()
        .await
        .map_err(|why| why.to_string())?;

      if answer.status().as_u16() == 404 {
        return Ok(None);
      }

      let body: Value = answer
        .error_for_status()
        .map_err(|why| why.to_string())?
        .json()
        .await
        .map_err(|why| why.to_string())?;
      let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_owned);

      Ok(Some(RunAnswer {
        state: text("state").unwrap_or_default(),
        outcome: text("outcome"),
        ended_at: body.get("endedAt").and_then(Value::as_i64),
      }))
    })
  }
}

struct RunAnswer {
  state: String,
  outcome: Option<String>,
  ended_at: Option<i64>,
}

/// A run of the agency ledger, asked over the service's own road until it leaves a going state; the end
/// line names the state, what it ended as and when. A run the ledger does not hold yet is waited on as
/// absent, and a service not heard is waited through.
fn agent(id: i64, bound: Duration) -> u8 {
  let lines = &WAIT.lines;
  let env = process_env();
  let agency = match Agency::found(&env, &data_root()) {
    Ok(agency) => agency,
    Err(why) => return said(why),
  };
  let began = Instant::now();
  let mut last;

  loop {
    match agency.asked(id) {
      Ok(Some(answer)) if !WAIT.agency.going.contains(&answer.state) => {
        println!(
          "{}",
          fill_marks(
            &lines.agent_ended,
            &[
              ("id", &id.to_string()),
              ("state", &answer.state),
              ("outcome", answer.outcome.as_deref().unwrap_or("-")),
              ("ended", &answer.ended_at.map_or_else(|| "-".to_owned(), |at| at.to_string())),
            ],
          )
        );

        return 0;
      }
      Ok(Some(answer)) => last = answer.state,
      Ok(None) => last = WAIT.agency.absent.clone(),
      Err(why) => last = format!("not heard ({why})"),
    }

    if began.elapsed() >= bound {
      println!(
        "{}",
        fill_marks(
          &lines.agent_still,
          &[
            ("id", &id.to_string()),
            ("state", &last),
            ("timeout", &whole_seconds(bound).to_string())
          ]
        )
      );

      return NOT_RUN_EXIT_CODE;
    }

    std::thread::sleep(every());
  }
}

/// Where the reader of a file stands: how far it has read, which file it stands in, and the bytes it
/// last read. Those bytes tell a file written anew under the same name from one that only grew, at
/// every length the new writing leaves it at.
#[derive(Default)]
struct Standing {
  /// The device and number of the file the reader last read, which a file written anew under the same
  /// name differs in; none where no file has been read yet.
  file: Option<(u64, u64)>,
  /// How far the reader has read.
  offset: u64,
  /// The bytes ending where `offset` stands, at most the policy's window, which the reader expects to
  /// find standing there again.
  window: Vec<u8>,
}

impl Standing {
  /// Where the reader stands when the call begins: at the end of what the file holds then, keeping the
  /// bytes before that end, so nothing that stood there before the call answers. A file not written
  /// yet, or not openable, leaves the reader at its top with nothing kept.
  fn at(file: &Path) -> Self {
    let Ok(mut opened) = std::fs::File::open(file) else {
      return Self::default();
    };
    let Ok(held) = opened.metadata() else {
      return Self::default();
    };

    let length = held.len();
    let mut window =
      read_from(&mut opened, length.saturating_sub(WAIT.numbers.window_bytes)).unwrap_or_default();
    // What the writer added between the length and the read is not what the reader stands past.
    window.truncate(window.len().min(length as usize));

    Self {
      file: Some((held.dev(), held.ino())),
      offset: length,
      window,
    }
  }

  /// Back to the file's top, with nothing of what was read kept.
  fn rewound(&mut self) {
    self.offset = 0;
    self.window.clear();
  }

  /// Moving past the whole lines just read, keeping the policy's window of the bytes they end with.
  fn stood_past(&mut self, ended: &[u8]) {
    self.offset += ended.len() as u64;
    self.window.extend_from_slice(ended);
    let front = self.window.len().saturating_sub(WAIT.numbers.window_bytes as usize);
    self.window.drain(..front);
  }
}

/// A file's lines new since the call: a line holding the fixed text, or a number of new lines, whichever
/// comes first. A file not written yet is waited for; a file written anew under the same name — emptied
/// where it stood or replaced by another file, left shorter, the same length or longer — is read again
/// from its top. The text is a fixed string, never a pattern to match.
fn log_file(file: &Path, text: Option<&str>, wanted: Option<u64>, bound: Duration) -> u8 {
  let lines = &WAIT.lines;

  let wanted = match (text, wanted) {
    (None, None) => return said(lines.log_unasked.clone()),
    (None, Some(0)) | (Some(_), Some(0)) => return said(lines.no_lines.clone()),
    (_, count) => count,
  };

  let began = Instant::now();
  let mut standing = Standing::at(file);
  let mut seen: u64 = 0;
  let shown = file.display().to_string();

  loop {
    // A file that stands open for no reader yet is a file not written yet: read nothing of it and wait.
    if let Ok(whole) = new_lines(file, &mut standing) {
      for line in whole {
        seen += 1;

        if text.is_some_and(|asked| line.contains(asked)) {
          println!("{}", fill_marks(&lines.log_seen, &[("file", &shown), ("line", &line)]));

          return 0;
        }

        if wanted.is_some_and(|count| seen >= count) {
          println!("{}", fill_marks(&lines.log_arrived, &[("file", &shown), ("count", &seen.to_string())]));

          return 0;
        }
      }
    }

    if began.elapsed() >= bound {
      let timeout = whole_seconds(bound).to_string();

      println!(
        "{}",
        match text {
          Some(asked) =>
            fill_marks(&lines.log_still, &[("file", &shown), ("text", asked), ("timeout", &timeout)],),
          None => fill_marks(
            &lines.log_lines_still,
            &[
              ("file", &shown),
              ("seen", &seen.to_string()),
              ("timeout", &timeout),
              ("count", &wanted.unwrap_or_default().to_string()),
            ],
          ),
        }
      );

      return NOT_RUN_EXIT_CODE;
    }

    std::thread::sleep(every());
  }
}

/// Everything of the file from `from` to where it ends as the read reaches it.
fn read_from(opened: &mut std::fs::File, from: u64) -> std::io::Result<Vec<u8>> {
  opened.seek(SeekFrom::Start(from))?;
  let mut read = Vec::new();
  opened.read_to_end(&mut read)?;

  Ok(read)
}

/// The whole lines written since the reader stood there, which is moved past them; a last line the
/// writer has not ended is left for the next read. Where the reader stands is tried again first: a file
/// whose device and number differ, one cut short under the read, or one whose kept bytes no longer
/// stand where the reader left them is read again from its top.
fn new_lines(file: &Path, standing: &mut Standing) -> std::io::Result<Vec<String>> {
  let mut opened = std::fs::File::open(file)?;
  let held = opened.metadata()?;
  let known = (held.dev(), held.ino());

  // Another file took the name, this one was cut short under the read, or what the reader left there no
  // longer stands there: at the same length or a longer one, the file was written anew.
  let anew = standing.file != Some(known)
    || held.len() < standing.offset
    || !stands_where_it_stood(&mut opened, standing)?;

  if anew {
    standing.rewound();
  }

  standing.file = Some(known);
  let read = read_from(&mut opened, standing.offset)?;
  let whole = read.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
  let ended = &read[..whole];
  standing.stood_past(ended);

  Ok(
    ended
      .split(|byte| *byte == b'\n')
      .filter(|line| !line.is_empty())
      .map(|line| String::from_utf8_lossy(line).into_owned())
      .collect(),
  )
}

/// Whether the bytes the reader kept still stand where it left them, read back from the file. A read
/// coming up short is not the file the reader left: it was emptied where it stood.
fn stands_where_it_stood(opened: &mut std::fs::File, standing: &Standing) -> std::io::Result<bool> {
  if standing.window.is_empty() {
    return Ok(true);
  }

  let kept = standing.window.len();
  let read = read_from(opened, standing.offset - kept as u64)?;

  Ok(read.len() >= kept && read[..kept] == standing.window[..])
}

/// A process of the machine's own, read out of `/proc` every interval until the kernel says none of that
/// number stands; an ended one nothing has collected is gone already. The line names how long the wait
/// lasted, and where it ran out, the kernel's last letter for the process.
fn process(pid: u32, bound: Duration) -> u8 {
  let lines = &WAIT.lines;
  let pid = i64::from(pid);
  let began = Instant::now();

  loop {
    if !process_alive(pid) {
      println!(
        "{}",
        fill_marks(
          &lines.process_gone,
          &[("pid", &pid.to_string()), ("seconds", &whole_seconds(began.elapsed()).to_string())]
        )
      );

      return 0;
    }

    if began.elapsed() >= bound {
      let state = process_state(pid).map_or_else(|| "?".to_owned(), |state| state.to_string());

      println!(
        "{}",
        fill_marks(
          &lines.process_still,
          &[
            ("pid", &pid.to_string()),
            ("state", &state),
            ("timeout", &whole_seconds(bound).to_string())
          ]
        )
      );

      return NOT_RUN_EXIT_CODE;
    }

    std::thread::sleep(every());
  }
}
