//! The `close-line` and `close-queue` verbs (docs/boundary.md): the close lines of the named checkouts'
//! repositories, stood in all at once by this process. `close-line` holds them until its standard input ends,
//! for a push by hand; `close-queue` speaks with a close that checks while it waits, a JSON object to a line.

use std::io::{BufRead as _, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};

use bmo_testbed_core::close_line::{
  CloseLineAsk, CloseStand, CloseTurn, LineOf, Notice, Onto, close_line_of, look_interval, take_close_line,
};
use bmo_testbed_core::close_wait::CloseWait;
use bmo_testbed_core::memory_held::Telling;
use bmo_testbed_core::policy::close_line::CLOSE_LINE;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::process::process_alive;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, harness_pid, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_record::{CloseOutcome, CloseRecord, ClosedRepository, Record, say_unwritten};
use serde::{Deserialize, Serialize};

use crate::words::CloseLineArgs;

/// The lines the checkouts named from `cwd` stand in under `data_root`, in their lock files' names' order, each
/// repository's line once. The path that names no checkout of a git repository where one does not.
pub fn lines_to_take(data_root: &Path, cwd: &Path, checkouts: &[String]) -> Result<Vec<LineOf>, String> {
  let mut lines = checkouts
    .iter()
    .map(|given| close_line_of(data_root, &cwd.join(given)).ok_or_else(|| given.clone()))
    .collect::<Result<Vec<_>, _>>()?;

  lines.sort();
  lines.dedup_by(|later, earlier| later.lock == earlier.lock);
  Ok(lines)
}

/// Every line taken at once, waited for however long that takes; none where the harness went away first.
pub fn take_lines(lines: Vec<LineOf>, env: &Env, say: &dyn Fn(&str)) -> Option<CloseTurn> {
  take_close_line(&CloseLineAsk {
    lines,
    env: env.clone(),
    say,
    notice_seconds: None,
    poll: None,
    watch: true,
  })
}

/// The verb: the lines taken, one line said once all are held, then held until standard input ends.
pub fn close_line(args: &CloseLineArgs) -> u8 {
  let words = &CLOSE_LINE.hold;
  let cwd = std::env::current_dir().unwrap_or_default();
  let lines = match lines_to_take(&data_root(), &cwd, &args.checkouts) {
    Ok(lines) => lines,
    Err(path) => {
      eprintln!("{}", fill_marks(&words.not_a_checkout, &[("path", &path)]));
      return REFUSED_EXIT_CODE;
    }
  };
  let checkouts: Vec<String> = lines.iter().map(|line| line.checkout.clone()).collect();
  let say = |line: &str| eprintln!("{line}");
  let Some(_held) = take_lines(lines, &process_env(), &say) else {
    eprintln!("{}", words.gone);
    return NOT_RUN_EXIT_CODE;
  };
  let mut out = std::io::stdout();

  let _ = writeln!(
    out,
    "{}",
    fill_marks(
      &words.held,
      &[("count", &checkouts.len().to_string()), ("checkouts", &checkouts.join(&words.joiner))]
    )
  );
  let _ = out.flush();
  // Held until the consumer closes its end of standard input, or it ends.
  let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
  0
}

// What the close says to the queue.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
enum Heard {
  Stands {
    checkout: String,
    commit: String,
  },
  Checked(bool),
  Aside(bool),
  /// Its outcome, which ends the queue and is recorded.
  Ended(serde_json::Value),
}

// What the queue says to the close.
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Told<'a> {
  Onto(&'a Onto),
  Clear(bool),
  Held(bool),
}

fn tell(told: &Told<'_>) {
  let mut out = std::io::stdout();
  let _ = writeln!(out, "{}", serde_json::to_string(told).unwrap_or_default());
  let _ = out.flush();
}

// What acting on one of the close's lines came to.
enum Acted {
  GoesOn,
  Ended(serde_json::Value),
}

// The close written into the record, which changes nothing of the close where it cannot be.
fn record_close(data_root: &Path, close: Result<CloseRecord, String>) {
  let written = close.and_then(|close| Record::open(data_root)?.write_close(&close, now_ms()));

  if let Err(why) = written {
    say_unwritten(&why);
  }
}

// A close whose queue ended without it saying how it ended.
fn stopped(lines: &[LineOf], waits: Vec<CloseWait>) -> CloseRecord {
  CloseRecord {
    outcome: CloseOutcome::Stopped,
    repositories: lines
      .iter()
      .map(|line| ClosedRepository {
        name: line.repository.clone(),
        base: None,
        landed: None,
      })
      .collect(),
    rounds: Vec::new(),
    waited_ms: waits.iter().map(|wait| wait.waited_ms).sum(),
    waits,
  }
}

struct Queue {
  lines: Vec<LineOf>,
  cwd: PathBuf,
  env: Env,
  stand: CloseStand,
  // What the close was last told it stands on in each line.
  told: Vec<Option<Onto>>,
  notice: Notice,
  // Declared after the stand, so the lines are left before a telling is waited for.
  tellings: Vec<Telling>,
}

impl Queue {
  // One line of the close's, acted on; the words of why where it does not read.
  fn hear(&mut self, line: &str) -> Result<Acted, String> {
    let heard: Heard = serde_json::from_str(line).map_err(|why| why.to_string())?;

    match heard {
      Heard::Stands { checkout, commit } => {
        let named = self.cwd.join(&checkout);
        let at = self
          .lines
          .iter()
          .position(|one| Path::new(&one.checkout) == named)
          .ok_or_else(|| fill_marks(&CLOSE_LINE.queue.unknown_checkout, &[("checkout", &checkout)]))?;

        self.stand.stands(at, commit);
      }
      Heard::Checked(true) => self.stand.checked(),
      Heard::Aside(true) => {
        self.stand.doubt();
        tell(&Told::Clear(true));
        // The close drops what it was told as it hears `clear`, so every line is told anew.
        self.told.fill(None);
      }
      Heard::Checked(false) | Heard::Aside(false) => {}
      Heard::Ended(ended) => return Ok(Acted::Ended(ended)),
    }

    Ok(Acted::GoesOn)
  }

  // One look at the lines: what changed is told, what each stands on ahead of the locks being had.
  fn look(&mut self) {
    // Had before the lines are read, so what changed under them is told ahead of `held`.
    let held = self.stand.try_hold();
    let ontos = self.stand.ontos();
    let unknown = ontos.is_none();

    for (last, onto) in self.told.iter_mut().zip(ontos.into_iter().flatten()) {
      if last.as_ref() != Some(&onto) {
        tell(&Told::Onto(&onto));
        *last = Some(onto);
      }
    }

    if held {
      tell(&Told::Held(true));
    }

    self.stand.note_wait();
    self.tellings.extend(self.stand.tell_held(&data_root(), &self.env));

    let waits = unknown || (!self.stand.checking() && !self.stand.holds());

    if waits && self.notice.due() {
      eprintln!("{}", self.stand.waiting_words());
    }
  }

  // The lines left, then the close recorded as `ended` carried it, or as stopped where none came, with what it
  // waited behind. A telling under way is waited for last: the close kills a verb slow to end.
  fn leave(mut self, ended: Option<serde_json::Value>) {
    self.stand.note_wait();

    let waits = self.stand.waits();
    let Queue {
      stand,
      lines,
      tellings,
      ..
    } = self;

    drop(stand);

    let close = match ended {
      Some(ended) => serde_json::from_value::<CloseRecord>(ended)
        .map(|close| CloseRecord { waits, ..close })
        .map_err(|why| why.to_string()),
      None => Ok(stopped(&lines, waits)),
    };

    record_close(&data_root(), close);
    drop(tellings);
  }
}

/// The verb: stood in every line at once, then heard and looked after until its standard input ends, the close
/// says it has ended, or its harness is gone.
pub fn close_queue(args: &CloseLineArgs) -> u8 {
  let words = &CLOSE_LINE.queue;
  let cwd = std::env::current_dir().unwrap_or_default();
  let lines = match lines_to_take(&data_root(), &cwd, &args.checkouts) {
    Ok(lines) => lines,
    Err(path) => {
      eprintln!("{}", fill_marks(&words.not_a_checkout, &[("path", &path)]));
      return REFUSED_EXIT_CODE;
    }
  };

  // Two checkouts of one repository share its line, where one commit alone stands.
  if let Some(second) = args.checkouts.iter().find(|given| {
    let named = cwd.join(given);

    !lines.iter().any(|line| Path::new(&line.checkout) == named)
  }) {
    eprintln!("{}", fill_marks(&words.same_repository, &[("path", second)]));
    return REFUSED_EXIT_CODE;
  }

  let env = process_env();
  let job = harness_pid(&env);
  let (say, heard) = mpsc::channel();

  std::thread::spawn(move || {
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
      if say.send(line).is_err() {
        break;
      }
    }
  });

  let mut queue = Queue {
    stand: CloseStand::stand(&lines, &env, Some(false)),
    told: vec![None; lines.len()],
    lines,
    cwd,
    env,
    notice: Notice::every(None),
    tellings: Vec::new(),
  };

  loop {
    if job.is_some_and(|job| !process_alive(job)) {
      eprintln!("{}", words.gone);
      queue.leave(None);
      return NOT_RUN_EXIT_CODE;
    }

    queue.look();

    let mut next = match heard.recv_timeout(look_interval()) {
      Ok(line) => Some(line),
      Err(RecvTimeoutError::Timeout) => None,
      Err(RecvTimeoutError::Disconnected) => {
        queue.leave(None);
        return 0;
      }
    };

    // Everything already said is acted on before the lines are looked at again.
    while let Some(line) = next {
      match queue.hear(&line) {
        Ok(Acted::GoesOn) => next = heard.try_recv().ok(),
        Ok(Acted::Ended(ended)) => {
          queue.leave(Some(ended));
          return 0;
        }
        Err(why) => {
          eprintln!("{}", fill_marks(&words.unread, &[("why", &why)]));
          return REFUSED_EXIT_CODE;
        }
      }
    }
  }
}
