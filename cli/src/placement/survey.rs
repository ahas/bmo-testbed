//! Every machine asked at once how full its lane stands (docs/boundary.md, 「Placement」), so neither the number
//! of machines nor one slow to answer adds to the time a run takes to be placed.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bmo_testbed_core::placement::{Closed, Fill, LOADED_EXIT_CODE};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::turn::Lane;

use super::{LetGo, MachinePlacement, said};

/// What a machine answered of a lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answered {
  /// A seat of it stands free.
  Free(Fill),
  /// Every seat of it is held or waited for.
  Full(Fill),
  /// The machine takes no run for its load, with the line it gave.
  Loaded(String),
  /// It was not reached, with what `ssh` said.
  Unreached(String),
}

/// The answers by the machine's place in the settings. One asked and missing had not answered when the survey was
/// settled.
pub(super) type Answers = BTreeMap<usize, Answered>;

impl MachinePlacement {
  /// What the machine's `status --fill` answers of the lane; a machine whose testbed does not answer that yet is
  /// read from its `status --free`, a free seat counted as an empty lane and a full one as a full lane, so it
  /// still takes runs until it is brought to the live release.
  pub(super) fn answered(&self, lane: Lane) -> Answered {
    let narrow = if lane == Lane::Narrow { " --narrow" } else { "" };
    let asked = self.ran_there(&format!("{} status --fill{narrow}", self.settings.testbed));

    match &asked {
      // 255 is `ssh`'s own.
      Err(_) => return Answered::Unreached(said(&asked)),
      Ok(done) if done.status.code() == Some(255) => return Answered::Unreached(said(&asked)),
      Ok(done) if done.status.code() == Some(i32::from(LOADED_EXIT_CODE)) => {
        return Answered::Loaded(String::from_utf8_lossy(&done.stdout).trim().to_owned());
      }
      Ok(done) if done.status.success() => {
        if let Some(fill) = Fill::read(&String::from_utf8_lossy(&done.stdout)) {
          return if fill.free() { Answered::Free(fill) } else { Answered::Full(fill) };
        }
      }
      Ok(_) => {}
    }

    let one_seat = |taken| Fill {
      taken,
      seats: 1,
      memory: None,
    };

    match self.asked_lane(lane).closed {
      None => Answered::Free(one_seat(0)),
      Some(Closed::Seats) => Answered::Full(one_seat(1)),
      Some(Closed::Loaded(line)) => Answered::Loaded(line),
    }
  }
}

/// The machines asked, each on a thread of its own, until `settled` says no answer still to come can change what
/// follows from those in hand. Where more than one is asked, it is settled too `survey_grace_milliseconds` after
/// the first answer that takes a run, and at the latest after `ask_seconds`, the machines silent by then answered
/// as not reached. The calls still out are let go.
pub(super) fn survey(
  asked: &[(usize, &MachinePlacement)],
  lane: Lane,
  settled: impl Fn(&Answers) -> bool,
) -> Answers {
  let mut answers = Answers::new();
  let over = Arc::new(AtomicBool::new(false));
  let timed = asked.len() > 1;
  let deadline = Instant::now() + Duration::from_secs(LANES.connection.ask_seconds);
  let grace = Duration::from_millis(LANES.connection.survey_grace_milliseconds);
  let mut graced: Option<Instant> = None;

  if settled(&answers) {
    return answers;
  }

  std::thread::scope(|scope| {
    let (send, heard) = mpsc::channel();

    for (at, machine) in asked {
      let send = send.clone();
      let over = Arc::clone(&over);
      let machine = machine.letting_go(LetGo::when(move || over.load(Ordering::Relaxed)));

      scope.spawn(move || send.send((*at, machine.answered(lane))));
    }

    drop(send);

    while !settled(&answers) {
      let until = graced.map_or(deadline, |graced| graced.min(deadline));
      let next = if timed {
        heard.recv_timeout(until.saturating_duration_since(Instant::now()))
      } else {
        heard.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
      };

      match next {
        Ok((at, answer)) => {
          if matches!(answer, Answered::Free(_)) {
            graced.get_or_insert_with(|| Instant::now() + grace);
          }

          answers.insert(at, answer);
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
          if until == deadline {
            for (at, _) in asked {
              answers
                .entry(*at)
                .or_insert_with(|| Answered::Unreached(LANES.placed.no_answer.clone()));
            }
          }

          break;
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => break,
      }
    }

    over.store(true, Ordering::Relaxed);
  });

  answers
}
