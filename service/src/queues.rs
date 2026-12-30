//! The two lanes as they stand, as the queue page answers them, the runs placed elsewhere from each among
//! them, and the watch that writes a `queue.changed` event where a lane's holders, line or placed runs differ
//! from its last reading.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use bmo_testbed_client::{
  EventKind, LaneName, Page, PageQuery, PlaceRefusal, PlaceWaiting, Queue, QueueEntry, StaysHere,
  WaitingFor,
};
use bmo_testbed_core::placement::{PlacedEntry, read_placed};
use bmo_testbed_core::turn::{
  Env, Lane, PlaceReason, PlaceWait, StaysKind, TurnEntry, WaitReason, lane_width, lock_path,
  machine_threads, read_lane,
};
use bmo_testbed_record::{Record, say_unwritten};

use crate::{Answer, Ground, query};

fn entry_on(entry: &TurnEntry, machine: Option<&str>) -> QueueEntry {
  QueueEntry {
    scope: entry.scope.clone(),
    checkout: entry.checkout.clone(),
    command: entry.command.clone(),
    pid: entry.pid,
    asked_at: entry.came.unwrap_or(entry.asked),
    held_at: entry.since,
    machine: machine.map(str::to_owned),
    kept: false,
    front: entry.front,
    next: entry.next,
    waiting_for: entry.why.filter(|_| entry.since.is_none()).map(waiting_for),
    places: entry.places.iter().map(place_waiting).collect(),
    stays_here: entry.stays.map(stays_here),
  }
}

fn place_waiting(wait: &PlaceWait) -> PlaceWaiting {
  let refusal = match &wait.why {
    PlaceReason::Full => PlaceRefusal::Full,
    PlaceReason::Loaded => PlaceRefusal::Loaded,
    PlaceReason::Unreached => PlaceRefusal::Unreached,
    PlaceReason::DiskLow => PlaceRefusal::DiskLow,
    PlaceReason::Lacking { programs } => PlaceRefusal::Lacking {
      programs: programs.clone(),
    },
    PlaceReason::Resting { until_ms } => PlaceRefusal::Resting {
      until_ms: *until_ms,
    },
    PlaceReason::Unsendable { why } => PlaceRefusal::Unsendable { why: why.clone() },
  };

  PlaceWaiting {
    place: wait.place.clone(),
    refusal,
  }
}

/// A kind of staying here as the answers name it.
pub fn stays_here(kind: StaysKind) -> StaysHere {
  match kind {
    StaysKind::AbsolutePath => StaysHere::AbsolutePath,
    StaysKind::LocalNeed => StaysHere::LocalNeed,
    StaysKind::IgnoredFolder => StaysHere::IgnoredFolder,
    StaysKind::ResultFiles => StaysHere::ResultFiles,
    StaysKind::TestConsole => StaysHere::TestConsole,
    StaysKind::DeployStep => StaysHere::DeployStep,
    StaysKind::OwnSteps => StaysHere::OwnSteps,
    StaysKind::Caller => StaysHere::Caller,
    StaysKind::NoPlace => StaysHere::NoPlace,
  }
}

fn waiting_for(why: WaitReason) -> WaitingFor {
  match why {
    WaitReason::Full => WaitingFor::Full,
    WaitReason::Behind => WaitingFor::Behind,
    WaitReason::Memory {
      needed,
      available,
      remaining,
    } => WaitingFor::Memory {
      needed_bytes: needed,
      available_bytes: available,
      remaining_bytes: remaining,
    },
    WaitReason::Thrashing { percent } => WaitingFor::Thrashing { percent },
  }
}

fn entry(entry: &TurnEntry) -> QueueEntry {
  entry_on(entry, None)
}

fn placed(placed: &PlacedEntry) -> QueueEntry {
  entry_on(&placed.entry, Some(&placed.machine))
}

/// One lane as it stands now.
pub fn queue_of(lane: Lane, env: &Env) -> Queue {
  let lock = lock_path(env, lane);
  let line = read_lane(env, lane);
  let holders: Vec<QueueEntry> = line.holders.iter().map(entry).collect();

  Queue {
    name: match lane {
      Lane::Wide => LaneName::Wide,
      Lane::Narrow => LaneName::Narrow,
    },
    width: lane_width(lane, env, machine_threads()) as i64,
    holder: holders.first().cloned(),
    holders,
    waiting: line.waiting.iter().map(entry).collect(),
    placed: read_placed(&lock).iter().map(placed).collect(),
  }
}

/// Both lanes as they stand now, the wide one first, up to the limit the query names.
pub fn queue_page(env: &Env, asked: &PageQuery) -> Page<Queue> {
  let lanes: Vec<Queue> = Lane::ALL.iter().map(|lane| queue_of(*lane, env)).collect();
  let limit = asked.limit.map_or(lanes.len(), |limit| limit.max(1) as usize);
  let more = lanes.len() > limit;

  Page {
    items: lanes.into_iter().take(limit).collect(),
    more,
  }
}

pub(crate) async fn queues(
  State(ground): State<Arc<Ground>>,
  asked: Result<Query<PageQuery>, QueryRejection>,
) -> Answer<Page<Queue>> {
  let asked = query(asked)?;

  Ok(Json(queue_page(&ground.env, &asked)))
}

/// The lanes as the watch last read them, and the look that writes a `queue.changed` event for each lane that
/// differs from that reading.
pub struct QueueWatch {
  ground: Arc<Ground>,
  last: Vec<Queue>,
}

impl QueueWatch {
  /// A watch whose baseline is the lanes as they stand now, which writes nothing.
  pub fn new(ground: Arc<Ground>) -> Self {
    let last = reading(&ground.env);

    Self { ground, last }
  }

  /// One look: a `queue.changed` event written for each lane whose holders, line or placed runs differ from the
  /// last reading, and this reading taken as the last only once they are written. Where they could not be, why;
  /// the next look writes the change again, as the lanes then stand.
  pub async fn look(&mut self) -> Result<(), String> {
    let now = reading(&self.ground.env);
    let changed: Vec<Queue> = now
      .iter()
      .zip(&self.last)
      .filter(|(now, last)| without_reasons(now) != without_reasons(last))
      .map(|(now, _)| now.clone())
      .collect();

    if !changed.is_empty() {
      let data_root = self.ground.data_root.clone();

      tokio::task::spawn_blocking(move || {
        let mut record = Record::open(&data_root)?;

        changed
          .iter()
          .try_for_each(|queue| record.post_event(EventKind::QueueChanged, queue).map(|_| ()))
      })
      .await
      .map_err(|why| why.to_string())??;
    }

    self.last = now;
    Ok(())
  }
}

// The lane as a change of it is told: why a waiter waits moves with the memory read, and is no change.
fn without_reasons(queue: &Queue) -> Queue {
  let mut lane = queue.clone();

  for waiter in &mut lane.waiting {
    waiter.waiting_for = None;
    waiter.places.clear();
  }

  lane
}

// Both lanes as they stand.
fn reading(env: &Env) -> Vec<Queue> {
  Lane::ALL.iter().map(|lane| queue_of(*lane, env)).collect()
}

/// Reads the lanes every interval for as long as the service runs, and writes a `queue.changed` event for
/// each lane whose holders, line or placed runs differ from its last reading (docs/boundary.md, 「The event
/// stream」). The lanes as they stand when it is called are the baseline, which writes nothing; a look whose
/// events could not be written is said, and the next look writes the change again.
pub fn watch_queues(ground: Arc<Ground>, every: Duration) -> impl Future<Output = ()> {
  let mut watch = QueueWatch::new(ground);

  async move {
    loop {
      tokio::time::sleep(every).await;

      if let Err(why) = watch.look().await {
        say_unwritten(&why);
      }
    }
  }
}
