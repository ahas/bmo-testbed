//! The `close-line` and `close-queue` verbs (docs/boundary.md): the close lines of the named checkouts'
//! repositories, stood in all at once by this process. `close-line` holds them until its standard input ends,
//! for a push by hand; `close-queue` speaks with a close that checks while it waits, a JSON object to a line.

use std::io::{BufRead as _, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};

use bmo_testbed_core::close_line::{
  CloseLineAsk, CloseStand, CloseTurn, LineOf, Notice, Onto, close_line_of, look_interval, seconds_since,
  take_close_line,
};
use bmo_testbed_core::policy::close_line::CLOSE_LINE;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::process::process_alive;
use bmo_testbed_core::queue::{now_ms, queue_tickets};
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, harness_pid, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_record::{CloseRecord, Record, say_unwritten};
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

// The ended close written into the record, which changes nothing of the close where it cannot be.
fn record_close(data_root: &Path, ended: serde_json::Value) {
  let written = serde_json::from_value::<CloseRecord>(ended)
    .map_err(|why| why.to_string())
    .and_then(|close| Record::open(data_root)?.write_close(&close, now_ms()));

  if let Err(why) = written {
    say_unwritten(&why);
  }
}

// Where the close is: in its lines, with what it was last told it stands on in each, or stood aside, with the
// tickets that were ahead of it.
enum Place {
  Standing {
    stand: CloseStand,
    told: Vec<Option<Onto>>,
  },
  Aside {
    ahead: Vec<(PathBuf, String)>,
    cleared: bool,
  },
}

struct Queue {
  lines: Vec<LineOf>,
  cwd: PathBuf,
  env: Env,
  place: Place,
  came: i64,
  notice: Notice,
}

impl Queue {
  fn standing(lines: &[LineOf], env: &Env) -> Place {
    Place::Standing {
      stand: CloseStand::stand(lines, env, Some(false)),
      told: vec![None; lines.len()],
    }
  }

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

        if matches!(self.place, Place::Aside { .. }) {
          self.place = Self::standing(&self.lines, &self.env);
          self.came = now_ms();
        }
        if let Place::Standing { stand, .. } = &mut self.place {
          stand.stands(at, commit);
        }
      }
      Heard::Checked(true) => {
        if let Place::Standing { stand, .. } = &mut self.place {
          stand.checked();
          // What the close waits from now on is its turn.
          self.came = now_ms();
        }
      }
      Heard::Aside(true) => {
        if let Place::Standing { stand, .. } = &self.place {
          let ahead = stand.ahead();

          self.came = now_ms();
          self.place = Place::Aside {
            ahead,
            cleared: false,
          };
        }
      }
      Heard::Checked(false) | Heard::Aside(false) => {}
      Heard::Ended(ended) => return Ok(Acted::Ended(ended)),
    }

    Ok(Acted::GoesOn)
  }

  // One look at the lines: what changed is told, what each stands on ahead of the locks being had.
  fn look(&mut self) {
    match &mut self.place {
      Place::Standing { stand, told } => {
        // Had before the lines are read, so what changed under them is told ahead of `held`.
        let held = stand.try_hold();
        let mut unknown = false;

        for (at, last) in told.iter_mut().enumerate() {
          let onto = stand.onto(at);

          unknown |= onto.is_none();

          if let Some(onto) = onto
            && last.as_ref() != Some(&onto)
          {
            tell(&Told::Onto(&onto));
            *last = Some(onto);
          }
        }

        if held {
          tell(&Told::Held(true));
        }

        let waits = unknown || (!stand.checking() && !stand.ahead().is_empty());

        if waits && self.notice.due() {
          eprintln!("{}", stand.waiting_words(self.came));
        }
      }
      Place::Aside { ahead, cleared } => {
        ahead.retain(|(line, name)| queue_tickets(line).iter().any(|ticket| ticket.name == *name));

        if ahead.is_empty() && !*cleared {
          tell(&Told::Clear(true));
          *cleared = true;
        } else if !*cleared && self.notice.due() {
          let words = [("seconds", seconds_since(self.came)), ("ahead", ahead.len().to_string())];
          let words: Vec<(&str, &str)> =
            words.iter().map(|(name, value)| (*name, value.as_str())).collect();

          eprintln!("{}", fill_marks(&CLOSE_LINE.queue.aside, &words));
        }
      }
    }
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
    place: Queue::standing(&lines, &env),
    lines,
    cwd,
    env,
    came: now_ms(),
    notice: Notice::every(None),
  };

  loop {
    if job.is_some_and(|job| !process_alive(job)) {
      eprintln!("{}", words.gone);
      return NOT_RUN_EXIT_CODE;
    }

    queue.look();

    let mut next = match heard.recv_timeout(look_interval()) {
      Ok(line) => Some(line),
      Err(RecvTimeoutError::Timeout) => None,
      Err(RecvTimeoutError::Disconnected) => return 0,
    };

    // Everything already said is acted on before the lines are looked at again.
    while let Some(line) = next {
      match queue.hear(&line) {
        Ok(Acted::GoesOn) => next = heard.try_recv().ok(),
        Ok(Acted::Ended(ended)) => {
          // The lines are left first, so no close waits on the record.
          drop(queue);
          record_close(&data_root(), ended);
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
