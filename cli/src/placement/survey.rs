//! Every machine asked at once how full its lane stands (docs/boundary.md, 「Placement」), so neither the number
//! of machines nor one slow to answer adds to the time a run takes to be placed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bmo_testbed_core::placement::{Closed, Fill, LOADED_EXIT_CODE, PlaceAsk};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::turn::Lane;

use super::bench::{far_path, quoted, succeeded};
use super::mover::checkout_of;
use super::{BenchFor, LetGo, MachinePlacement, said};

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

/// The build a run would go to a machine for: the checkout it is of, and its kind.
pub(super) struct Wanted<'a> {
  pub checkout: PathBuf,
  pub build: &'a str,
}

impl<'a> Wanted<'a> {
  pub(super) fn of(ask: &PlaceAsk<'a>) -> Option<Self> {
    ask.build.map(|build| Self {
      checkout: checkout_of(&ask.cwd),
      build,
    })
  }
}

impl MachinePlacement {
  /// What the machine's `status --fill answers of the lane; a machine whose testbed does not answer that yet is
  /// read from its `status --free`, a free seat counted as an empty lane and a full one as a full lane, so it
  /// still takes runs until it is brought to the live release. Asked too, in the same call, what the `wanted`
  /// build takes from nothing where the checkout's bench there holds it.
  pub(super) fn answered(&self, lane: Lane, wanted: Option<&Wanted<'_>>) -> Answered {
    let narrow = if lane == Lane::Narrow { " --narrow" } else { "" };
    let built = wanted.map_or_else(String::new, |wanted| {
      let bench = BenchFor::Run.bench_place(&self.settings, &wanted.checkout, &self.home);

      format!(" --built {} --build {}", far_path(&bench), quoted(wanted.build))
    });
    let asked = self.ran_there(&format!("{} status --fill{narrow}{built}", self.settings.testbed));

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
      built_seconds: None,
    };

    match self.asked_lane(lane).closed {
      None => Answered::Free(one_seat(0)),
      Some(Closed::Seats) => Answered::Full(one_seat(1)),
      Some(Closed::Loaded(line)) => Answered::Loaded(line),
    }
  }
}

// The longest a question of any of the machines asked is given.
fn longest_ask(asked: &[(usize, &MachinePlacement)]) -> Duration {
  asked.iter().map(|(_, machine)| machine.ask_within).max().unwrap_or_default()
}

/// The machines asked, each on a thread of its own, until `settled` says no answer still to come can change what
/// follows from those in hand. Where more than one is asked, or the run looks for its build, it is settled too `survey_grace_milliseconds` after
/// the first answer that takes a run, or after the asking where the run is `hurried`, a seat for it standing free
/// elsewhere already, and at the latest after `ask_seconds`, the machines silent by then answered
/// as not reached. The calls still out are let go.
pub(super) fn survey(
  asked: &[(usize, &MachinePlacement)],
  lane: Lane,
  wanted: Option<&Wanted<'_>>,
  hurried: bool,
  settled: impl Fn(&Answers) -> bool,
) -> Answers {
  let mut answers = Answers::new();
  let over = Arc::new(AtomicBool::new(false));
  // A run looking for its build is asked here, with no probe of its own bounding the one machine's answer.
  let timed = asked.len() > 1 || wanted.is_some();
  let deadline = Instant::now() + longest_ask(asked);
  let longest_grace = asked.iter().map(|(_, machine)| machine.grace).max().unwrap_or_default();
  let mut graced = hurried.then(|| Instant::now() + longest_grace);

  if settled(&answers) {
    return answers;
  }

  std::thread::scope(|scope| {
    let (send, heard) = mpsc::channel();

    for (at, machine) in asked {
      let send = send.clone();
      let over = Arc::clone(&over);
      let machine = machine.letting_go(LetGo::when(move || over.load(Ordering::Relaxed)));

      scope.spawn(move || send.send((*at, machine.answered(lane, wanted))));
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
          if let (Answered::Free(_), Some((_, machine))) =
            (&answer, asked.iter().find(|(one, _)| *one == at))
          {
            graced.get_or_insert_with(|| Instant::now() + machine.grace);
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

impl MachinePlacement {
  /// Those of `programs` the `PATH` of the machine's `ssh` shell finds none of, nothing asked where none is
  /// named; what `ssh` said where the machine did not answer, which says nothing of what it has.
  pub fn lacking(&self, programs: &[String]) -> Result<Vec<String>, String> {
    if programs.is_empty() {
      return Ok(Vec::new());
    }

    let line = programs
      .iter()
      .map(|program| {
        let program = quoted(program);

        format!("command -v {program} >/dev/null 2>&1 || echo {program}")
      })
      .collect::<Vec<_>>()
      .join("; ");
    let asked = self.ran_there(&line);

    if !succeeded(&asked) {
      return Err(said(&asked));
    }

    let out = asked.map(|done| String::from_utf8_lossy(&done.stdout).into_owned()).unwrap_or_default();

    Ok(
      programs
        .iter()
        .filter(|program| out.lines().any(|line| line == program.as_str()))
        .cloned()
        .collect(),
    )
  }

  // The line saying the machine takes no run for the programs it lacks.
  pub(crate) fn say_lacking(&self, lacking: &[String]) {
    if self.let_go.raised() {
      return;
    }

    let marks = [("machine", self.settings.label()), ("programs", &lacking.join(", "))];

    eprintln!("{}", fill_marks(&LANES.placed.lacking, &marks));
  }
}

/// What each machine asked answered it lacks of `programs`, all asked at once; one not heard from within
/// `ask_seconds` answers for none, and the calls still out are let go.
pub(super) fn surveyed_lacking(
  asked: &[(usize, &MachinePlacement)],
  programs: &[String],
) -> BTreeMap<usize, Vec<String>> {
  let over = Arc::new(AtomicBool::new(false));
  let deadline = Instant::now() + longest_ask(asked);
  let mut lacking = BTreeMap::new();

  std::thread::scope(|scope| {
    let (send, heard) = mpsc::channel();

    for (at, machine) in asked {
      let send = send.clone();
      let over = Arc::clone(&over);
      let machine = machine.letting_go(LetGo::when(move || over.load(Ordering::Relaxed)));

      scope.spawn(move || send.send((*at, machine.lacking(programs))));
    }

    drop(send);

    while let Ok((at, answer)) = heard.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
      if let Some(programs) = answer.ok().filter(|programs| !programs.is_empty()) {
        lacking.insert(at, programs);
      }
    }

    over.store(true, Ordering::Relaxed);
  });

  lacking
}
