//! A short command that runs past its time (docs/testbed.md, 「The lanes」): still running, it leaves its short
//! command's seat for a seat of a line of its own, which the wide lane counts among its own.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::policy::lanes::LANES;
use crate::queue::{HeldSeats, holder_record_path, queue_tickets, take_free_seat};
use crate::turn::{
  Env, Lane, TurnEntry, front_seat_path, lane_seats_held, lock_path, over_lock_path, read_holder_record,
  seat_paths,
};

/// The short commands past their time that the wide lane counts among its seats: none while none of its own
/// is held, so it always runs something.
pub(crate) fn moved_into(env: &Env) -> usize {
  if lane_seats_held(&lock_path(env, Lane::Wide)) == 0 {
    return 0;
  }

  moved(env)
}

/// Whether the wide lane starts no more: its running commands, by their seated tickets since a record is
/// written only after the gate is left, and the short ones past their time come to its seats. A deployment in
/// its own seat takes none of them.
pub(crate) fn wide_full(env: &Env) -> bool {
  let lock = lock_path(env, Lane::Wide);
  let deployment = usize::from(read_holder_record(&front_seat_path(&lock)).is_some());
  let running = queue_tickets(&lock)
    .iter()
    .filter(|ticket| ticket.seated)
    .count()
    .saturating_sub(deployment);

  running > 0 && running + moved(env) >= Lane::Wide.seats(env)
}

fn moved(env: &Env) -> usize {
  queue_tickets(&over_lock_path(env)).iter().filter(|ticket| ticket.seated).count()
}

// A seat with the record written beside it, both let go when dropped.
struct Recorded(HeldSeats);

impl Drop for Recorded {
  fn drop(&mut self) {
    forget(self.0.seat());
  }
}

fn forget(seat: &Path) {
  if read_holder_record(seat).is_some_and(|record| record.pid == i64::from(std::process::id())) {
    let _ = std::fs::remove_file(holder_record_path(seat));
  }
}

/// The seat a turn holds, which for a short command a thread of its own moves once its time has passed.
pub(crate) enum Seat {
  Kept(HeldSeats),
  Watched {
    stop: mpsc::Sender<()>,
    mover: JoinHandle<HeldSeats>,
  },
  /// Only while one is taken apart.
  Gone,
}

impl Seat {
  pub(crate) fn kept(held: HeldSeats) -> Self {
    Self::Kept(held)
  }

  /// The seat of a short command's turn, `record` its holder's, moved after `limit`; where no seat of the line
  /// past its time is free it keeps its own and looks again.
  pub(crate) fn watched(held: HeldSeats, env: Env, record: TurnEntry, limit: Duration) -> Self {
    let (stop, stopped) = mpsc::channel::<()>();
    let mover = std::thread::spawn(move || {
      let mut wait = limit;

      while stopped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
        if let Some(over) = take_over_seat(&env, &record) {
          // The short seat goes only once the other stands, so the command is never in neither.
          drop(Recorded(held));
          return over;
        }

        wait = Duration::from_secs(LANES.numbers.watch_seconds);
      }

      held
    });

    Self::Watched { stop, mover }
  }

  /// The mover stopped and the record beside the seat held now taken away, the seat itself kept until this is
  /// dropped.
  pub(crate) fn forget(&mut self) {
    *self = match std::mem::replace(self, Self::Gone) {
      Self::Watched { stop, mover } => {
        drop(stop);
        // A mover that panicked has said so, and let its seat go as it unwound.
        mover.join().map_or(Self::Gone, Self::Kept)
      }
      other => other,
    };

    if let Self::Kept(held) = self {
      forget(held.seat());
    }
  }
}

// A seat of the line past its time, its record beside it; the command counts there as one never measured
// at least, since it is no longer what it was expected to be.
fn take_over_seat(env: &Env, record: &TurnEntry) -> Option<HeldSeats> {
  let floor = LANES.numbers.seat_free_gigabytes << 30;
  let entry = TurnEntry {
    short: false,
    over: true,
    expected_bytes: Some(record.expected_bytes.unwrap_or(0).max(floor)),
    ..record.clone()
  };
  let words = serde_json::to_string(&entry).ok()?;
  let seats: Vec<PathBuf> = seat_paths(&over_lock_path(env), LANES.short_runs.over_seats);
  let held = take_free_seat(&seats, &words)?;
  let _ = std::fs::write(holder_record_path(held.seat()), &words);

  Some(held)
}
