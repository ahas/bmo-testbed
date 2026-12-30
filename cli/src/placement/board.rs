//! What the threads of one racing run have seen of their machines, so the run goes to the best of those with room
//! and to a second one only once the first has had its head start.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bmo_testbed_core::placement::Fill;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::Race;

use super::choice::{Choice, Missed, Reason, worth_going};
use super::survey::Answers;
use super::{Answered, Ordered};

#[derive(Clone, Copy)]
enum State {
  Asking,
  Room(Fill),
  Going(Instant),
  Resting(Instant),
}

// A machine not named stands idle.
type States = BTreeMap<usize, State>;

// A machine holding the run's build: what the build takes from nothing, and why the run has not gone there.
#[derive(Clone, Copy)]
struct Holder {
  seconds: u64,
  missed: Option<Missed>,
}

pub(super) struct Board {
  order: Vec<Ordered>,
  even: bool,
  states: Mutex<States>,
  // As the first choice heard them; none where the run makes no build or nothing was asked.
  holders: Mutex<BTreeMap<usize, Holder>>,
  changed: Condvar,
}

impl Board {
  pub(super) fn new(order: &[Ordered], even: bool) -> Self {
    Self {
      order: order.to_vec(),
      even,
      states: Mutex::default(),
      holders: Mutex::default(),
      changed: Condvar::new(),
    }
  }

  /// Keeps which of the machines that answered the first choice hold the run's build.
  pub(super) fn learns(&self, answers: &Answers) {
    let heard = answers.iter().filter_map(|(at, answer)| {
      let (Answered::Free(fill) | Answered::Full(fill)) = answer else { return None };
      let missed = (!fill.free()).then_some(Missed::Full);

      worth_going(fill).map(|seconds| (*at, Holder { seconds, missed }))
    });

    self.holders().extend(heard);
  }

  /// Says how the machine at `at`, where it holds the run's build, answered a look or a send: why the run did
  /// not go there, or none where it has room.
  pub(super) fn found(&self, at: usize, missed: Option<Missed>) {
    if let Some(holder) = self.holders().get_mut(&at) {
      holder.missed = missed;
    }
  }

  /// Why a waiting run moves to the machine at `at`, with the holders of its build it passes.
  pub(super) fn choice(&self, at: usize) -> Choice {
    let holders = self.holders();
    let why = match holders.get(&at) {
      Some(holder) => Reason::Built(holder.seconds),
      None if self.even => Reason::LeastFull,
      None => Reason::Order,
    };

    Choice {
      place: Ordered::Placed(at),
      why,
      missed: holders
        .iter()
        .filter(|(other, _)| **other != at)
        .filter_map(|(other, holder)| holder.missed.map(|missed| (Ordered::Placed(*other), missed)))
        .collect(),
    }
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

  // A holder of the run's build before a machine holding none; else the order's earlier machine, or with an even
  // placement the less full one, the earlier where two stand alike.
  fn stands_before(&self, one: (usize, Fill), other: (usize, Fill)) -> bool {
    let holds = |at: usize| self.holders().contains_key(&at);

    if holds(one.0) != holds(other.0) {
      return holds(one.0);
    }

    let rank = |at: usize| self.order.iter().position(|ordered| *ordered == Ordered::Placed(at));

    if self.even {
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

  fn holders(&self) -> MutexGuard<'_, BTreeMap<usize, Holder>> {
    self.holders.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn states(&self) -> MutexGuard<'_, States> {
    self.states.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

fn going(states: &States, at: usize, head_start: Duration) -> bool {
  states.iter().any(|(other, state)| {
    *other != at && matches!(state, State::Going(since) if since.elapsed() < head_start)
  })
}
