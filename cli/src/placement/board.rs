//! What the threads of one racing run have seen of their machines, so the run goes to the best of those with room
//! and to a second one only once the first has had its head start.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bmo_testbed_core::expected::Expected;
use bmo_testbed_core::placement::Fill;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{AwayWait, PlaceReason, Race};

use super::choice::{Choice, Reason};
use super::survey::Answers;
use super::{Answered, Balance, Ordered};

#[derive(Clone, Copy)]
enum State {
  Asking,
  Room(Fill),
  Going(Instant),
  Resting(Instant),
}

// A machine not named stands idle.
type States = BTreeMap<usize, State>;

// Why each place last took no run, by where it stands, with its label.
type Heard = BTreeMap<usize, (String, PlaceReason)>;

pub(super) struct Board<'a> {
  // The run's line off this machine, where it stands in one.
  line: Option<&'a Mutex<Option<AwayWait>>>,
  heard: Mutex<Heard>,
  order: Vec<Ordered>,
  balance: Balance,
  // What the run is expected to take on each place, and the label each machine's turns are kept by.
  expected: Option<(Expected, Vec<String>)>,
  states: Mutex<States>,
  // Whether each machine the first choice heard holds the run's build; none where nothing was asked.
  holds: Mutex<BTreeMap<usize, bool>>,
  changed: Condvar,
}

impl<'a> Board<'a> {
  pub(super) fn new(
    order: &[Ordered],
    balance: Balance,
    expected: Option<(Expected, Vec<String>)>,
    line: Option<&'a Mutex<Option<AwayWait>>>,
  ) -> Self {
    Self {
      line,
      heard: Mutex::default(),
      order: order.to_vec(),
      balance,
      expected,
      states: Mutex::default(),
      holds: Mutex::default(),
      changed: Condvar::new(),
    }
  }

  /// Keeps why the place at `at`, `place`, took no run, in the run's line off this machine too where it stands.
  pub(super) fn note(&self, at: usize, place: &str, why: PlaceReason) {
    if let Some(line) = self.line
      && let Some(line) = line.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
    {
      line.note(place, why.clone());
    }

    self.heard().insert(at, (place.to_owned(), why));
  }

  /// Stands the run in its line off this machine where it has none yet, with what was heard before.
  pub(super) fn stand(&self, stood: impl FnOnce() -> AwayWait) {
    let Some(line) = self.line else { return };
    let mut line = line.lock().unwrap_or_else(PoisonError::into_inner);
    let line = line.get_or_insert_with(stood);

    for (place, why) in self.heard().values() {
      line.note(place, why.clone());
    }
  }

  /// Whether every place of `live` has said why it takes no run, and none says one `waits` for.
  pub(super) fn given_up(&self, live: &[usize], waits: impl Fn(&PlaceReason) -> bool) -> bool {
    let heard = self.heard();

    live.iter().all(|at| heard.get(at).is_some_and(|(_, why)| !waits(why)))
  }

  /// Why each place took no run, as one line says it; empty where none has said.
  pub(super) fn reasons(&self) -> String {
    let said: Vec<String> = self
      .heard()
      .values()
      .map(|(place, why)| format!("{place}: {}", why_words(why)))
      .collect();

    said.join("; ")
  }

  /// What the run is expected to take on each place, read once for the run.
  pub(super) fn expected(&self) -> Option<&Expected> {
    self.expected.as_ref().map(|(expected, _)| expected)
  }

  /// Keeps which of the machines that answered the first choice hold the run's build.
  pub(super) fn learns(&self, answers: &Answers) {
    let heard = answers.iter().filter_map(|(at, answer)| {
      let (Answered::Free(fill) | Answered::Full(fill)) = answer else { return None };

      Some((*at, fill.holds))
    });

    self.holds().extend(heard);
  }

  /// Whether the machine at `at` holds the run's build, where it said.
  pub(super) fn holds_build(&self, at: usize) -> Option<bool> {
    self.holds().get(&at).copied()
  }

  /// Why a waiting run moves to the machine at `at`.
  pub(super) fn choice(&self, at: usize) -> Choice {
    let why = match self.seconds(at) {
      Some(seconds) => Reason::Soonest {
        seconds,
        next: self
          .states()
          .iter()
          .filter(|(other, state)| **other != at && matches!(state, State::Room(_)))
          .filter_map(|(other, _)| Some((Ordered::Placed(*other), self.seconds(*other)?)))
          .min_by(|one, other| one.1.total_cmp(&other.1)),
      },
      None if self.balance == Balance::Order => Reason::Order,
      None => Reason::LeastFull,
    };

    Choice {
      place: Ordered::Placed(at),
      why,
    }
  }

  // The seconds the run is expected to take on the machine at `at`, where the kept turns say.
  fn seconds(&self, at: usize) -> Option<f64> {
    let holds = self.holds_build(at).unwrap_or(false);

    self
      .expected
      .as_ref()
      .map(|(expected, labels)| expected.seconds(Some(&labels[at]), holds))
  }

  /// Marks the machine asked, unless the run is on its way there.
  pub(super) fn asking(&self, at: usize) {
    let states = self.states();

    if !matches!(states.get(&at), Some(State::Going(_))) {
      self.set(states, at, State::Asking);
    }
  }

  /// Marks the run on its way to the machine; false where it is already.
  pub(super) fn goes(&self, at: usize) -> bool {
    let states = self.states();

    if matches!(states.get(&at), Some(State::Going(_))) {
      return false;
    }

    self.set(states, at, State::Going(Instant::now()));
    self.heard().remove(&at);
    true
  }

  /// The end of a look that sent nothing; a run on its way there stays marked.
  pub(super) fn looked(&self, at: usize) {
    let mut states = self.states();

    if matches!(states.get(&at), Some(State::Asking | State::Room(_))) {
      states.remove(&at);
      self.changed.notify_all();
    }
  }

  /// The run no longer on its way to the machine.
  pub(super) fn left(&self, at: usize) {
    self.states().remove(&at);
    self.changed.notify_all();
  }

  /// The machine not looked at again before `until`.
  pub(super) fn rests(&self, at: usize, until: Instant) {
    self.set(self.states(), at, State::Resting(until));
  }

  /// Whether the machine at `at` is not to be looked at now: the run is on its way there, it rests, or another
  /// was gone to within `head_start`.
  pub(super) fn holds_back(&self, at: usize, head_start: Duration) -> bool {
    let states = self.states();
    let own = match states.get(&at) {
      Some(State::Going(_)) => true,
      Some(State::Resting(until)) => Instant::now() < *until,
      _ => false,
    };

    own || going(&states, at, head_start)
  }

  /// Whether the run goes to the machine at `at`, which has room: the others being asked are waited for, for
  /// the survey's grace at the longest, and it goes where none with room is better and none was just gone to.
  pub(super) fn claims(
    &self,
    at: usize,
    fill: Fill,
    (head_start, grace): (Duration, Duration),
    race: &Race,
  ) -> bool {
    let until = Instant::now() + grace;
    let mut states = self.states();

    if matches!(states.get(&at), Some(State::Going(_))) {
      return false;
    }

    self.heard().remove(&at);
    states.insert(at, State::Room(fill));
    self.changed.notify_all();

    while race.side().is_none()
      && Instant::now() < until
      && states.values().any(|state| matches!(state, State::Asking))
    {
      states = self
        .changed
        .wait_timeout(states, Stop::look_every())
        .unwrap_or_else(PoisonError::into_inner)
        .0;
    }

    let outdone = states.iter().any(|(other, state)| match state {
      State::Room(theirs) => *other != at && self.stands_before((*other, *theirs), (at, fill)),
      State::Asking | State::Going(_) | State::Resting(_) => false,
    });
    let goes = !outdone && !going(&states, at, head_start) && race.side().is_none();

    if goes {
      self.set(states, at, State::Going(Instant::now()));
    }

    goes
  }

  // The machine the run is expected to end on first; among equals, or with no such word, the order's earlier
  // machine, or the less full one unless the run takes the order's first.
  fn stands_before(&self, one: (usize, Fill), other: (usize, Fill)) -> bool {
    if let (Some(mine), Some(theirs)) = (self.seconds(one.0), self.seconds(other.0))
      && mine != theirs
    {
      return mine < theirs;
    }

    let rank = |at: usize| self.order.iter().position(|ordered| *ordered == Ordered::Placed(at));

    if self.balance != Balance::Order {
      if one.1.less_than(&other.1) {
        return true;
      }

      if other.1.less_than(&one.1) {
        return false;
      }
    }

    rank(one.0) < rank(other.0)
  }

  fn set(&self, mut states: MutexGuard<'_, States>, at: usize, state: State) {
    states.insert(at, state);
    self.changed.notify_all();
  }

  fn heard(&self) -> MutexGuard<'_, Heard> {
    self.heard.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn holds(&self) -> MutexGuard<'_, BTreeMap<usize, bool>> {
    self.holds.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn states(&self) -> MutexGuard<'_, States> {
    self.states.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

pub(super) fn why_words(why: &PlaceReason) -> String {
  let words = &LANES.placed;

  match why {
    PlaceReason::Full => words.why_full.clone(),
    PlaceReason::Loaded => words.why_loaded.clone(),
    PlaceReason::Unreached => words.why_unreached.clone(),
    PlaceReason::DiskLow => words.why_disk_low.clone(),
    PlaceReason::Lacking { programs } => {
      fill_marks(&words.why_lacking, &[("programs", &programs.join(", "))])
    }
    PlaceReason::Resting { .. } => words.why_resting.clone(),
    PlaceReason::Unsendable { why } => fill_marks(&words.why_unsendable, &[("why", why)]),
  }
}

fn going(states: &States, at: usize, head_start: Duration) -> bool {
  states.iter().any(|(other, state)| {
    *other != at && matches!(state, State::Going(since) if since.elapsed() < head_start)
  })
}
