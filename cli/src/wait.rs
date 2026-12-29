//! `wait` (docs/boundary.md, 「`wait`」): the one waiting device. A run of this machine's record, a run of
//! the agency service's ledger, a line of a log, or a process of the machine's own is waited out; the
//! state waited for is checked before the wait, and what stands in its end already — a line the file
//! holds, a process the kernel has let go — answers at once. Between reads the verb sleeps on the
//! policy's fixed interval, which is the device working. Where a bound runs out the verb prints one line
//! naming what was still waited on and its last state and ends on the code this machine's queue answers a
//! ran-out wait with, so a caller tells still going from done.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use bmo_testbed_client::TestRunState;
use bmo_testbed_core::env_file::assigned;
use bmo_testbed_core::identity::{own_key, refuses_credential};
use bmo_testbed_core::logs::shown_log;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::wait::WAIT;
use bmo_testbed_core::process::{process_alive, process_state, written_by_another};
use bmo_testbed_core::run::begun_log;
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_record::Record;
use serde_json::Value;

use crate::words::{WaitArgs, WaitWord};

/// The code of a log wait whose writer ended without what was waited for.
pub const WRITER_GONE_EXIT_CODE: u8 = 3;

/// Over the policy's pace of looking for a log's writer, in milliseconds.
const WRITER_CHECK_VARIABLE: &str = "BMO_TESTBED_WAIT_WRITER_MS";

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
pub(crate) fn state_words(state: &TestRunState) -> &'static str {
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
                ("log", &shown_log(&one.log_path)),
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

/// Where the agency service is reached: its base address, named first by the environment and then by the
/// settings file under the data root, the port variable naming the service on this machine's loopback; and
/// the testbed's own identity key, which it takes as its bearer, and the old token a service not yet taking keys
/// still answers, where one is named. The line naming the refusal says every way the road is named.
struct Agency {
  address: String,
  key: String,
  old_token: Option<String>,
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
    let Some(address) = address else {
      return Err(fill_marks(&said.unnamed, &[("file", &file.to_string_lossy())]));
    };
    let key = own_key(data_root).map_err(|why| fill_marks(&said.no_key, &[("why", &why)]))?;
    let old_token = said
      .token_variables
      .iter()
      .find_map(|variable| named(variable))
      .or_else(|| {
        let holding = said.token_file_variables.iter().find_map(|variable| named(variable))?;

        std::fs::read_to_string(holding).ok().map(|token| token.trim().to_owned())
      })
      .filter(|token| !token.is_empty());

    Ok(Self {
      address,
      key,
      old_token,
    })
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
      let mut answer = client
        .get(self.at(id))
        .bearer_auth(&self.key)
        .send()
        .await
        .map_err(|why| why.to_string())?;

      // A service that refuses the key is asked once more under the old token, where one is named; its answer
      // then stands.
      if let (true, Some(old)) = (refuses_credential(answer.status().as_u16()), &self.old_token) {
        answer = client.get(self.at(id)).bearer_auth(old).send().await.map_err(|why| why.to_string())?;
      }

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

/// When the kernel says a file last changed, to the nanosecond. No caller may set it, so a writing
/// leaves it other than it was even where it leaves the length and the bytes the same.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
  pub seconds: i64,
  pub nanoseconds: i64,
}

/// One look at a file: how long it stood, and the stamp of its last change.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Look {
  pub length: u64,
  pub changed: Stamp,
}

impl Look {
  fn of(held: &std::fs::Metadata) -> Self {
    Self {
      length: held.len(),
      changed: Stamp {
        seconds: held.ctime(),
        nanoseconds: held.ctime_nsec(),
      },
    }
  }
}

/// A file left at the length of the last look under another change stamp, held for one look more before
/// it is told written anew: a writing in progress shows its new stamp before its new length, and a file
/// that only grew must never be read from its top.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Held(Option<Look>);

impl Held {
  /// What this look says next to the look before it: whether the file was emptied where it stood and
  /// filled again to the same length with the same bytes, and what the following look holds for that
  /// judgement. A length that moves at all is growth or a cut short, and lets the holding go.
  pub fn judged(self, before: Look, now: Look) -> (bool, Self) {
    if self.0 == Some(now) {
      return (true, Self::default());
    }

    if now.length == before.length && now.changed != before.changed {
      return (false, Self(Some(now)));
    }

    (false, Self::default())
  }
}

/// The file the reader stands in: its device and number, and the moment it was made where the file
/// system gives one. A file made again under the same name differs in its number, or in that moment
/// where the number comes back to it; where the file system gives no moment, the number, the bytes the
/// reader kept and the holding of each look carry the judgement.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Known {
  device: u64,
  number: u64,
  made: Option<SystemTime>,
}

impl Known {
  fn of(held: &std::fs::Metadata) -> Self {
    Self {
      device: held.dev(),
      number: held.ino(),
      made: held.created().ok(),
    }
  }
}

/// Where the reader of a file stands: how far it has read, which file it stands in, the bytes it last
/// read, and what its last look held. These tell a file written anew under the same name from one that
/// only grew, whatever the new writing leaves its length at and whatever it leaves its bytes at.
#[derive(Default)]
struct Standing {
  /// The file the reader last read; none where no file has been read yet.
  file: Option<Known>,
  /// How far the reader has read.
  offset: u64,
  /// The bytes ending where `offset` stands, at most the policy's window, which the reader expects to
  /// find standing there again.
  window: Vec<u8>,
  /// The file as the last look found it, and what that look held for this one.
  look: Option<Look>,
  held: Held,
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
      file: Some(Known::of(&held)),
      offset: length,
      window,
      look: Some(Look::of(&held)),
      held: Held::default(),
    }
  }

  /// Judging this look against the one before it: whether the file is told written anew where it stood,
  /// and what the next look holds. A first look judges nothing.
  fn judged(&self, now: Look) -> (bool, Held) {
    match self.look {
      Some(before) => self.held.judged(before, now),
      None => (false, Held::default()),
    }
  }

  /// Back to the file's top, with nothing of what was read or held kept.
  fn rewound(&mut self) {
    self.offset = 0;
    self.window.clear();
    self.held = Held::default();
  }

  /// Moving past the whole lines just read, keeping the policy's window of the bytes they end with.
  fn stood_past(&mut self, ended: &[u8]) {
    self.offset += ended.len() as u64;
    self.window.extend_from_slice(ended);
    let front = self.window.len().saturating_sub(WAIT.numbers.window_bytes as usize);
    self.window.drain(..front);
  }
}

/// A file the log form reads, and where its reader stands in it.
struct Followed {
  file: PathBuf,
  standing: Standing,
}

// The log a line names as a run's own, followed from where `stand` puts its reader unless it already is.
fn follow(followed: &mut Vec<Followed>, line: &str, stand: fn(&Path) -> Standing) {
  if let Some(log) = begun_log(line)
    && followed.iter().all(|one| one.file != log)
  {
    let standing = stand(&log);

    followed.push(Followed {
      file: log,
      standing,
    });
  }
}

/// The watch on the processes writing what the log form follows.
struct Writers {
  every: Duration,
  looked: Option<Instant>,
  seen: bool,
  misses: u32,
}

impl Writers {
  fn new() -> Self {
    let every = process_env()
      .get(WRITER_CHECK_VARIABLE)
      .and_then(|given| given.parse().ok())
      .unwrap_or(WAIT.numbers.writer_check_ms);

    Self {
      every: Duration::from_millis(every),
      looked: None,
      seen: false,
      misses: 0,
    }
  }

  /// Whether a writer once seen has now been missed the policy's number of looks in a row; a look is
  /// taken only once its pace has passed.
  fn gone(&mut self, followed: &[Followed]) -> bool {
    if self.looked.is_none_or(|at| at.elapsed() >= self.every) {
      self.looked = Some(Instant::now());
      let files: Vec<PathBuf> = followed.iter().map(|one| one.file.clone()).collect();

      if written_by_another(&files) {
        self.seen = true;
        self.misses = 0;
      } else if self.seen {
        self.misses += 1;
      }
    }

    self.misses >= WAIT.numbers.writer_misses
  }
}

/// A file's lines new since the call: a line holding the fixed text, or a number of new lines, whichever
/// comes first. The state waited for is checked before the wait: a line the file already holds answers
/// at once, in the shape a line that arrives answers, and the bound never comes into it. A file not
/// written yet is waited for; a file written anew under the same name — emptied where it stood or made
/// again under that name, left shorter, the same length or longer, and however much of its bytes the new
/// writing leaves as they were — is read again from its top. The text is a fixed string, never a pattern
/// to match. A line naming the log a run writes adds that log to what is read, under the same rules; one
/// named after the call began is read from its top. Once every process seen writing what is followed is
/// gone, the files are read once more, a last line left unended with them, and the wait ends.
fn log_file(file: &Path, text: Option<&str>, wanted: Option<u64>, bound: Duration) -> u8 {
  let lines = &WAIT.lines;

  let wanted = match (text, wanted) {
    (None, None) => return said(lines.log_unasked.clone()),
    (None, Some(0)) | (Some(_), Some(0)) => return said(lines.no_lines.clone()),
    (_, count) => count,
  };

  let began = Instant::now();
  let mut followed = vec![Followed {
    file: file.to_path_buf(),
    standing: Standing::at(file),
  }];
  let mut seen: u64 = 0;
  let shown = file.display().to_string();
  let answered = |holder: &Path, line: &str| {
    println!(
      "{}",
      fill_marks(&lines.log_seen, &[("file", &holder.display().to_string()), ("line", line)])
    );

    0
  };

  // The wait's own state, checked before the wait: a line a file already holds answers at once. Each
  // reader stands before its file is read here, so no line can fall between the two reads.
  let mut at = 0;
  while at < followed.len() {
    let holder = followed[at].file.clone();

    for line in held_lines(&holder) {
      if text.is_some_and(|asked| line.contains(asked)) {
        return answered(&holder, &line);
      }

      follow(&mut followed, &line, Standing::at);
    }

    at += 1;
  }

  let mut writers = Writers::new();

  loop {
    // Looked before the read, so the read below holds everything a gone writer wrote.
    let gone = writers.gone(&followed);

    // By index, so a log named in this pass is read in it too.
    let mut at = 0;
    while at < followed.len() {
      let one = &mut followed[at];

      // A file that stands open for no reader yet is a file not written yet: read nothing of it and wait.
      if let Ok(whole) = new_lines(&one.file, &mut one.standing) {
        for line in whole {
          seen += 1;

          if text.is_some_and(|asked| line.contains(asked)) {
            return answered(&followed[at].file, &line);
          }

          if wanted.is_some_and(|count| seen >= count) {
            println!(
              "{}",
              fill_marks(&lines.log_arrived, &[("file", &shown), ("count", &seen.to_string())])
            );

            return 0;
          }

          follow(&mut followed, &line, |_| Standing::default());
        }
      }

      at += 1;
    }

    if gone {
      // A last line its writer never ended is read by no pass above.
      if let Some(asked) = text {
        for one in &followed {
          if let Some(line) = unended_line(&one.file).filter(|line| line.contains(asked)) {
            return answered(&one.file, &line);
          }
        }
      }

      println!(
        "{}",
        match text {
          Some(asked) => fill_marks(&lines.log_writer_gone, &[("file", &shown), ("text", asked)]),
          None => fill_marks(
            &lines.log_lines_writer_gone,
            &[
              ("file", &shown),
              ("seen", &seen.to_string()),
              ("count", &wanted.unwrap_or_default().to_string()),
            ],
          ),
        }
      );

      return WRITER_GONE_EXIT_CODE;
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

/// The whole lines the file holds now, none where it cannot be read. They are the file's own ended lines,
/// split as the wait's reads split them, so a line answers the first check as it answers a read.
fn held_lines(file: &Path) -> Vec<String> {
  std::fs::File::open(file)
    .and_then(|mut opened| read_from(&mut opened, 0))
    .map(|read| ended_lines(&read[..ended_length(&read)]))
    .unwrap_or_default()
}

// What stands past the file's last line end, none where it ends on one or cannot be read.
fn unended_line(file: &Path) -> Option<String> {
  let read = std::fs::read(file).ok()?;
  let tail = &read[ended_length(&read)..];

  (!tail.is_empty()).then(|| String::from_utf8_lossy(tail).into_owned())
}

// How much of what was read ends in a line's end.
fn ended_length(read: &[u8]) -> usize {
  read.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1)
}

fn ended_lines(ended: &[u8]) -> Vec<String> {
  ended
    .split(|byte| *byte == b'\n')
    .filter(|line| !line.is_empty())
    .map(|line| String::from_utf8_lossy(line).into_owned())
    .collect()
}

/// The whole lines written since the reader stood there, which is moved past them; a last line the
/// writer has not ended is left for the next read. Where the reader stands is tried again first: a file
/// whose device, number or making differs, one cut short under the read, one whose kept bytes no longer
/// stand where the reader left them, or one held since its last look at the same length under another
/// change stamp and found so again, is read again from its top.
fn new_lines(file: &Path, standing: &mut Standing) -> std::io::Result<Vec<String>> {
  let mut opened = std::fs::File::open(file)?;
  let held = opened.metadata()?;
  let known = Known::of(&held);
  let now = Look::of(&held);

  // Another file took the name, or this one was cut short under the read.
  let mut anew = standing.file != Some(known) || now.length < standing.offset;

  if !anew {
    // What the reader left standing there is the next thing to try.
    anew = !stands_where_it_stood(&mut opened, standing)?;
  }

  if !anew {
    // Left at the length of the last look under another change stamp: this look has to find it so
    // again before the file is told emptied where it stood and filled to the same length.
    let (found, holding) = standing.judged(now);
    standing.held = holding;
    anew = found;
  }

  if anew {
    standing.rewound();
  }

  standing.file = Some(known);
  standing.look = Some(now);
  let read = read_from(&mut opened, standing.offset)?;
  let ended = &read[..ended_length(&read)];
  standing.stood_past(ended);

  Ok(ended_lines(ended))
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
/// number stands; an ended one nothing has collected is gone already, and one gone when the call begins
/// answers at once, before any bound is counted. The line names how long the wait lasted, and where it
/// ran out, the kernel's last letter for the process.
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
