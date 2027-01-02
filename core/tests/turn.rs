//! The machine's turn (docs/testbed.md, 「The turn」): the queue hands a lock out in the order its takers
//! asked, the front ahead of everyone and the next behind the front, a waiter waiting until the lock is let
//! go, and a command inside a turn its caller holds running at once; a lane's seats handed out from its one
//! queue, a deployment's own seat beside them, and a command beside a running one only while memory is spare.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bmo_testbed_core::ahead::tell;
use bmo_testbed_core::events::EVENT_HOOK_VARIABLE;
use bmo_testbed_core::file_runs::{FileRecords, FileSeconds};
use bmo_testbed_core::memory_gate::PeakRecord;
use bmo_testbed_core::memory_gate::TestsTook;
use bmo_testbed_core::memory_held::{HELD_DIR, HELD_EVENT};
use bmo_testbed_core::placement::{LOADED_VARIABLE, PlaceAsk, lane_fill, takes_short_run};
use bmo_testbed_core::places::Places;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::{TIED_VARIABLE, TiedMark, own_process_mark};
use bmo_testbed_core::queue::{
  HeldSeats, LockWait, Raised, Rank, SeatWait, Spare, WaitOn, now_ms, queue_tickets, take_lock, take_seats,
  try_flock,
};
use bmo_testbed_core::short_run::{BuiltAsk, Invocation};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::test_runs::TestRunRecord;
use bmo_testbed_core::turn::{
  AwayWait, Env, FRONT_VARIABLE, GO_VARIABLE, HELD_VARIABLE, Lane, NEXT_VARIABLE, OVERRUN_VARIABLE,
  PlaceReason, PlaceWait, Race, SEAT_FREE_VARIABLE, SEATS_VARIABLE, Seats, Side, TestbedTurn, TurnAsk,
  TurnEntry, WaitReason, away_lock_path, front_seat_path, lane_seats_held, lane_width, lock_path,
  over_lock_path, own_lock_path, read_lane, read_queue, seat_paths, short_lock_path, take_lane_turn,
  take_turn, take_turn_moving, take_turn_until,
};
use bmo_testbed_core::turn_runs::{TurnRun, TurnRuns};

use crate::leftovers::gone_placed;
use crate::stand::{PATIENCE, TakenDown, gone_harness, until};

fn lock_in(dir: &Path) -> PathBuf {
  dir.join("testbed.lock")
}

fn waiting<'a>(rank: Rank, name: &str) -> LockWait<'a> {
  LockWait {
    holder: name.to_owned(),
    rank,
    poll: Some(Duration::from_millis(5)),
    ..LockWait::default()
  }
}

#[test]
fn a_lane_s_lock_stands_in_the_temporary_directory_and_the_narrow_lane_s_beside_it() {
  let named = Env::from([("BMO_TESTBED_LOCK".to_owned(), "/x/bmo-testbed.lock".to_owned())]);

  assert_eq!(lock_path(&named, Lane::Wide), PathBuf::from("/x/bmo-testbed.lock"));
  assert_eq!(lock_path(&named, Lane::Narrow), PathBuf::from("/x/bmo-testbed-narrow.lock"));
  assert_eq!(lock_path(&Env::new(), Lane::Wide), PathBuf::from("/tmp/bmo-testbed.lock"));
}

#[test]
fn a_taker_gets_the_lock_only_once_nobody_holds_it_and_lets_it_go_with_its_ticket() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let held = take_lock(&lock, 1.0, waiting(Rank::Ordinary, "first")).expect("a free lock is had");

  assert_eq!(
    queue_tickets(&lock).iter().map(|one| one.holder.as_str()).collect::<Vec<_>>(),
    ["first"]
  );
  assert!(take_lock(&lock, 0.05, waiting(Rank::Ordinary, "second")).is_none());

  drop(held);

  assert!(queue_tickets(&lock).is_empty());
  assert!(take_lock(&lock, 0.05, waiting(Rank::Ordinary, "second")).is_some());
}

#[test]
fn a_ticket_at_the_front_stands_ahead_of_every_ordinary_one_and_a_next_one_between_them() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  // Read before the holder stands its own ticket, so every ticket stood by hand sorts ahead of that one.
  let asked = now_ms();
  let held = take_lock(&lock, 1.0, waiting(Rank::Ordinary, "holder")).unwrap();
  let queue = lock.with_extension("lock.queue");

  // Tickets stood by hand for processes that live as long as this one, in the order the ranks put them.
  // Each name carries a moment of its own, a few milliseconds apart, as the takers asked in turn: a
  // ticket stood before its process began is read as one whose process has gone.
  for (mark, holder, moment) in
    [("", "ordinary", asked - 1), ("0.", "next", asked - 2), ("0-", "front", asked - 3)]
  {
    let name = format!("{mark}{moment:015}-000001-{}", std::process::id());

    std::fs::write(queue.join(name), holder).unwrap();
  }

  let order: Vec<String> = queue_tickets(&lock).into_iter().map(|one| one.holder).collect();

  assert_eq!(order[..3], ["front", "next", "ordinary"]);
  drop(held);
}

#[test]
fn a_waiter_waits_until_the_holder_lets_go_however_long_that_takes() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let held = take_lock(&lock, 1.0, waiting(Rank::Ordinary, "holder")).unwrap();
  let waiter = {
    let lock = lock.clone();

    std::thread::spawn(move || {
      let mut wait_on = |_: Option<&str>| -> Option<i64> { Some(now_ms() + 10) };

      take_lock(
        &lock,
        0.01,
        LockWait {
          wait_on: Some(&mut wait_on),
          ..waiting(Rank::Ordinary, "waiter")
        },
      )
      .is_some()
    })
  };

  until("the waiter's ticket", || queue_tickets(&lock).iter().any(|one| one.holder == "waiter"));
  std::thread::sleep(Duration::from_millis(200));

  assert!(!waiter.is_finished());
  assert!(queue_tickets(&lock).iter().any(|one| one.holder == "waiter"));

  drop(held);

  assert!(waiter.join().unwrap());
}

// A turn asked at `lock` in `env`, its data root the lock's folder where `env` names none.
fn ask(lock: &Path, mut env: Env) -> TurnAsk<'static> {
  env
    .entry("BMO_DATA_DIR".to_owned())
    .or_insert_with(|| lock.parent().unwrap().to_string_lossy().into_owned());

  TurnAsk {
    command: "a check".to_owned(),
    invocation: None,
    lane: Lane::Wide,
    say: &|_| {},
    path: Some(lock.to_path_buf()),
    env,
    checkout: "/checkout".to_owned(),
    poll: Some(Duration::from_millis(5)),
    notice_seconds: Some(0.05),
  }
}

#[test]
fn a_turn_held_writes_its_record_and_a_command_under_it_runs_inside() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = Env::from([("BMO_TESTBED_SCOPE".to_owned(), "/scopes/scope-3/".to_owned())]);
  let turn = take_turn(&ask(&lock, env));
  let (name, pid) = turn.held_variable().expect("an own turn hands its children its mark");
  let holder = read_queue(&lock).holder().cloned().expect("the holder writes its record");

  assert_eq!(name, HELD_VARIABLE);
  assert_eq!(
    (holder.scope.as_deref(), holder.command.as_str()),
    (Some("/scopes/scope-3/"), "a check")
  );
  assert!(matches!(
    take_turn(&ask(&lock, Env::from([(HELD_VARIABLE.to_owned(), pid)]))),
    TestbedTurn::Inside { .. }
  ));

  drop(turn);

  assert!(read_queue(&lock).holder().is_none());
}

#[test]
fn a_turn_not_had_because_its_harness_went_away_says_who_holds_it() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let one_seat = (SEATS_VARIABLE.to_owned(), "1".to_owned());
  let first = take_turn(&ask(
    &lock,
    Env::from([("BMO_TESTBED_SCOPE".to_owned(), "place-3".to_owned()), one_seat.clone()]),
  ));
  // With the policy's own notice, a harness gone at the asking is not waited a notice for.
  let second = take_turn(&TurnAsk {
    notice_seconds: None,
    ..ask(&lock, Env::from([("CLAUDE_PID".to_owned(), gone_harness()), one_seat]))
  });
  let holder = TurnEntry {
    scope: Some("place-3".to_owned()),
    checkout: "/checkout".to_owned(),
    command: "a check".to_owned(),
    ..TurnEntry::default()
  };

  assert!(first.had());
  assert!(!second.had());
  assert!(
    second
      .words()
      .contains(&fill_marks(&LANES.waiting.held_by, &[("who", &holder.words())]))
  );
}

// A turn of the one seat for a tied run waiting for `go`, asked on a thread of its own.
fn tied_turn(lock: &Path, tied: String, go: Option<&Path>, stop: &Stop) -> JoinHandle<TestbedTurn> {
  let mut env = seated(1, 0);

  env.insert(TIED_VARIABLE.to_owned(), tied);

  if let Some(go) = go {
    env.insert(GO_VARIABLE.to_owned(), go.to_string_lossy().into_owned());
  }

  let (lock, stop) = (lock.to_path_buf(), stop.clone());

  std::thread::spawn(move || take_turn_until(&ask(&lock, env), &stop))
}

// Whether the turn was given up by itself, the stop raised where it was not so that the thread ends.
fn gave_up(turn: JoinHandle<TestbedTurn>, stop: &Stop) -> bool {
  let began = Instant::now();

  while !turn.is_finished() && began.elapsed() < PATIENCE {
    std::thread::sleep(Duration::from_millis(5));
  }

  let by_itself = turn.is_finished();

  stop.raise();
  !turn.join().unwrap().had() && by_itself
}

#[test]
fn a_turn_held_for_a_go_is_given_up_once_its_placed_run_is_gone() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let go = dir.path().join("go");
  let stop = Stop::default();
  let turn = tied_turn(&lock, gone_placed(dir.path()), Some(&go), &stop);

  assert!(gave_up(turn, &stop));
  assert!(read_queue(&lock).holders.is_empty());
}

#[test]
fn a_turn_in_line_is_given_up_once_its_placed_run_is_gone() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let held = take_turn(&ask(&lock, seated(1, 0)));
  let stop = Stop::default();
  let turn = tied_turn(&lock, gone_placed(dir.path()), None, &stop);

  assert!(held.had());
  assert!(gave_up(turn, &stop));
  assert!(read_queue(&lock).waiting.is_empty());
}

#[test]
fn a_turn_held_for_a_go_waits_while_its_placed_run_stands() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let go = dir.path().join("go");
  let standing = TiedMark::of(i64::from(std::process::id()), dir.path()).unwrap();
  let turn = tied_turn(&lock, standing.words(), Some(&go), &Stop::default());

  until("the seat is taken", || !read_queue(&lock).holders.is_empty());
  a_while();
  assert!(!turn.is_finished());

  std::fs::write(&go, "").unwrap();

  assert!(turn.join().unwrap().had());
}

// "the narrow lane runs beside it on a quarter of the width": the machine's width over the policy's
// divisor, never less than one
#[test]
fn the_narrow_lane_s_width_is_the_machine_s_over_the_policy_s_divisor_and_never_less_than_one() {
  let env = Env::new();
  let divisor = LANES.numbers.narrow_divisor;

  assert_eq!(lane_width(Lane::Wide, &env, 32), 32);
  assert_eq!(lane_width(Lane::Narrow, &env, 32), 32 / divisor);
  assert_eq!(lane_width(Lane::Narrow, &env, 1), 1);
}

// The variables of a wide lane of `seats` seats whose memory gate asks for `free` gigabytes.
fn seated(seats: usize, free: u64) -> Env {
  Env::from([
    (SEATS_VARIABLE.to_owned(), seats.to_string()),
    (SEAT_FREE_VARIABLE.to_owned(), free.to_string()),
  ])
}

// A turn asked for on a thread of its own, answered once it is had.
fn aside(lock: &Path, env: Env) -> JoinHandle<TestbedTurn> {
  let lock = lock.to_path_buf();

  std::thread::spawn(move || take_turn(&ask(&lock, env)))
}

// Long enough for a waiter that could take a seat to have taken it.
fn a_while() {
  std::thread::sleep(Duration::from_millis(200));
}

// "a command takes one seat": with two seats, two takers hold one each at once, each on half the width, and a
// third waits until one lets go
#[test]
fn two_takers_hold_a_seat_each_at_once_and_a_third_waits_until_one_lets_go() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let first = take_turn(&ask(&lock, seated(2, 0)));
  let second = take_turn(&ask(&lock, seated(2, 0)));

  assert!(first.had() && second.had());
  assert_eq!(read_queue(&lock).holders.len(), 2);
  assert_eq!((first.width(24), second.width(24)), (12, 12));

  let third = aside(&lock, seated(2, 0));

  a_while();
  assert!(!third.is_finished());

  drop(first);

  assert!(third.join().unwrap().had());
  drop(second);
}

fn spare() -> Spare {
  Spare::Start
}

fn seat_wait<'a>(holder: &str, wait_on: Option<WaitOn<'a>>) -> SeatWait<'a> {
  SeatWait {
    lock: LockWait {
      holder: holder.to_owned(),
      wait_on,
      poll: Some(Duration::from_millis(5)),
      ..LockWait::default()
    },
    seats: None,
    deployment_seat: None,
    front: false,
    spare: &spare,
    looked: None,
    gate: None,
  }
}

// "only the first ticket not yet seated may take a seat": a seated ticket stands ahead of nobody, and the
// unseated ones behind it take the seats as they free in the order they asked
#[test]
fn a_seated_ticket_stands_ahead_of_nobody_and_the_unseated_ones_keep_their_order() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let seats = seat_paths(&lock, 2);
  let first = take_seats(&seats, 1.0, seat_wait("first", None)).expect("a free seat is had");
  let second = take_seats(&seats, 0.05, seat_wait("second", None)).expect("a seated ticket blocks nobody");
  let (told, taken) = mpsc::channel::<String>();
  let waiter = |name: &'static str| {
    let (seats, told) = (seats.clone(), told.clone());

    std::thread::spawn(move || {
      let mut wait_on = |_: Option<&str>| -> Option<i64> { Some(now_ms() + 10) };
      let held = take_seats(&seats, 0.01, seat_wait(name, Some(&mut wait_on)));

      told.send(name.to_owned()).unwrap();
      held
    })
  };
  let third = waiter("third");

  until("the third ticket", || queue_tickets(&lock).len() == 3);

  let fourth = waiter("fourth");

  until("the fourth ticket", || queue_tickets(&lock).len() == 4);
  assert_eq!(
    queue_tickets(&lock).iter().map(|one| one.seated).collect::<Vec<_>>(),
    [true, true, false, false]
  );

  drop(first);

  assert_eq!(taken.recv_timeout(PATIENCE).unwrap(), "third");
  a_while();
  assert!(taken.try_recv().is_err(), "the fourth waits while both seats are held");

  drop(second);

  assert_eq!(taken.recv_timeout(PATIENCE).unwrap(), "fourth");
  assert!(third.join().unwrap().is_some() && fourth.join().unwrap().is_some());
}

// A waiter of a lane's seats moved to the front takes the first seat let go, the holders keeping theirs
#[test]
fn a_seat_waiter_raised_to_the_front_takes_the_first_seat_let_go() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let seats = seat_paths(&lock, 2);
  let first = take_seats(&seats, 1.0, seat_wait("first", None)).expect("a free seat is had");
  let second = take_seats(&seats, 1.0, seat_wait("second", None)).expect("a free seat is had");
  let marked = Arc::new(AtomicBool::new(false));
  let (told, taken) = mpsc::channel::<&str>();
  let waiter = |name: &'static str| {
    let (seats, told, marked) = (seats.clone(), told.clone(), marked.clone());

    std::thread::spawn(move || {
      let mut wait_on = |_: Option<&str>| -> Option<i64> { Some(now_ms() + 10) };
      let mut raise = || {
        (name == "fourth" && marked.load(Ordering::SeqCst)).then(|| Raised {
          holder: "fourth raised".to_owned(),
          at: now_ms(),
        })
      };
      let mut wait = seat_wait(name, Some(&mut wait_on));

      wait.lock.raise = Some(&mut raise);

      let held = take_seats(&seats, 0.01, wait);

      told.send(name).unwrap();
      held
    })
  };
  let third = waiter("third");

  until("the third ticket", || queue_tickets(&lock).len() == 3);

  let fourth = waiter("fourth");

  until("the fourth ticket", || queue_tickets(&lock).len() == 4);
  marked.store(true, Ordering::SeqCst);
  until("the fourth at the front", || {
    queue_tickets(&lock)
      .first()
      .is_some_and(|one| one.front && one.holder == "fourth raised")
  });
  assert_eq!(
    queue_tickets(&lock).iter().map(|one| one.seated).collect::<Vec<_>>(),
    [false, true, true, false],
    "the holders keep their seats"
  );

  drop(first);

  assert_eq!(taken.recv_timeout(PATIENCE).unwrap(), "fourth");

  // The third takes the seat the fourth lets go.
  let fourth = fourth.join().unwrap();

  assert!(fourth.is_some());
  drop(fourth);
  assert_eq!(taken.recv_timeout(PATIENCE).unwrap(), "third");
  assert!(third.join().unwrap().is_some());
  drop(second);
}

// A wide lane of `seats` seats, as `seated` names it, for a caller at the front.
fn at_front(seats: usize, free: u64) -> Env {
  let mut env = seated(seats, free);

  env.insert(FRONT_VARIABLE.to_owned(), "1".to_owned());
  env
}

// "it takes the lane's deployment's seat first, which no other caller takes ... Where another deployment holds
// it, it takes the next of the lane's own seats that frees, ahead of everyone"
#[test]
fn a_deployment_runs_at_once_in_its_own_seat_and_a_second_takes_the_next_seat_ahead_of_everyone() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let first = take_turn(&ask(&lock, seated(2, 0)));
  let second = take_turn(&ask(&lock, seated(2, 0)));
  let behind = aside(&lock, seated(2, 0));

  until("the ordinary ticket", || queue_tickets(&lock).len() == 3);

  let deployment = take_turn(&ask(&lock, at_front(2, 0)));

  assert!(deployment.had(), "every seat of the lane held and a ticket waiting, it runs at once");
  assert_eq!(deployment.width(24), 12, "one seat's share");
  assert_eq!(read_queue(&lock).holders.len(), 3, "beside both seats' holders");

  let other = aside(&lock, at_front(2, 0));

  until("the second deployment's ticket", || {
    queue_tickets(&lock).iter().filter(|one| one.front).count() == 2
  });
  a_while();
  assert!(
    !other.is_finished() && !behind.is_finished(),
    "its seat held, the second waits for a lane's seat"
  );

  drop(first);

  let other = other.join().unwrap();

  assert!(other.had());
  a_while();
  assert!(!behind.is_finished(), "the ordinary ticket asked first still waits behind the front");

  drop(second);

  assert!(behind.join().unwrap().had());
  drop((deployment, other));
}

// "a command that finds that number holding any seat of its lane takes the turn as its own": the deployment's
// seat among them, so a deployment's step runs its builds inside the seat it took
#[test]
fn a_command_under_a_deployment_s_seat_runs_inside_it() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let deployment = take_turn(&ask(&lock, at_front(2, 0)));
  let (_, pid) = deployment.held_variable().unwrap();
  let mut under = seated(2, 0);

  under.insert(HELD_VARIABLE.to_owned(), pid);

  assert!(matches!(
    take_turn(&ask(&lock, under)),
    TestbedTurn::Inside {
      seats: Seats { held: 1, of: 2 }
    }
  ));
}

// "a deployment is never kept out for memory"
#[test]
fn short_of_memory_a_deployment_runs_at_once() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let lone = take_turn(&ask(&lock, seated(2, 1_000_000)));
  let deployment = aside(&lock, at_front(2, 1_000_000));

  until("the deployment's turn", || deployment.is_finished());

  assert!(deployment.join().unwrap().had());
  drop(lone);
}

// A turn asked for in one of the two lanes standing at `env`'s lock.
fn in_lane(lock: &Path, lane: Lane, env: Env) -> TestbedTurn {
  take_turn(&TurnAsk {
    lane,
    path: None,
    ..ask(lock, env)
  })
}

// A turn asked for in one of the two lanes, on a thread of its own.
fn aside_in(lock: &Path, lane: Lane, env: Env) -> JoinHandle<TestbedTurn> {
  let lock = lock.to_path_buf();

  std::thread::spawn(move || in_lane(&lock, lane, env))
}

// "a command starts beside a running one, in either lane, only while the machine has the memory for it"
#[test]
fn short_of_memory_the_narrow_lane_waits_while_the_wide_lane_is_held() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut short = seated(1, 1_000_000);

  short.insert("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned());

  let wide = in_lane(&lock, Lane::Wide, short.clone());
  let narrow = aside_in(&lock, Lane::Narrow, short);

  a_while();
  assert!(!narrow.is_finished(), "the narrow lane's free seat waits for memory");

  drop(wide);

  assert!(narrow.join().unwrap().had());
}

// "It starts where no seat of either lane is held, so a lone command always runs."
#[test]
fn short_of_memory_a_seat_is_taken_only_where_no_seat_is_held() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let short = seated(2, 1_000_000);
  let lone = take_turn(&ask(&lock, short.clone()));

  assert!(lone.had(), "a lone command always runs");

  let next = aside(&lock, short);

  a_while();
  assert!(!next.is_finished(), "the free seat waits for memory");

  drop(lone);

  assert!(next.join().unwrap().had());
}

// "a command that finds that number holding any seat of its lane takes the turn as its own, in the holder's
// seats", however full the line is: here a taker waits for the lane's one seat it holds
#[test]
fn a_command_inside_a_held_seat_runs_at_once_on_its_holder_s_share() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let holder = take_turn(&ask(&lock, seated(1, 0)));
  let waiter = aside(&lock, seated(1, 0));

  until("the waiter's ticket", || queue_tickets(&lock).len() == 2);

  let (_, pid) = holder.held_variable().unwrap();
  let mut under = seated(1, 0);

  under.insert(HELD_VARIABLE.to_owned(), pid);

  let inside = take_turn(&ask(&lock, under));

  assert!(matches!(
    inside,
    TestbedTurn::Inside {
      seats: Seats { held: 1, of: 1 }
    }
  ));
  assert_eq!(inside.width(24), 24);

  drop(holder);
  assert!(waiter.join().unwrap().had());
}

const HOLD: &str = "BMO_TESTBED_TURN_TEST_HOLD";

// The stand-in a run of this binary plays where the test that started it names a lock: it holds the lane's
// one seat until it is killed. Every other run passes over it.
#[test]
fn seat_holder_stand_in() {
  let Ok(lock) = std::env::var(HOLD) else { return };

  let held = take_turn(&ask(Path::new(&lock), seated(1, 0)));

  assert!(held.had());
  std::thread::sleep(Duration::from_secs(600));
  drop(held);
}

fn holding_process(lock: &Path, tied: Option<&str>) -> TakenDown {
  TakenDown(
    Command::new(std::env::current_exe().unwrap())
      .args(["--exact", "turn::seat_holder_stand_in", "--nocapture", "--test-threads", "1"])
      .env(HOLD, lock)
      .envs(tied.map(|tied| (TIED_VARIABLE, tied)))
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .spawn()
      .unwrap(),
  )
}

// "a holder process that dies lets its seats go with it ... and the next in line takes it"
#[test]
fn a_seat_whose_holder_dies_is_taken_by_the_next() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut holding = holding_process(&lock, None);
  let pid = i64::from(holding.0.id());

  until("the stand-in's seat", || read_queue(&lock).holder().is_some_and(|one| one.pid == pid));

  let next = aside(&lock, seated(1, 0));

  a_while();
  assert!(!next.is_finished());

  holding.0.kill().unwrap();
  holding.0.wait().unwrap();

  assert!(next.join().unwrap().had());
}

#[test]
fn a_waiter_ends_what_a_gone_placed_left_holding_the_seat_and_takes_it() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut left = holding_process(&lock, Some(&gone_placed(dir.path())));
  let pid = i64::from(left.0.id());

  until("the stand-in's seat", || read_queue(&lock).holder().is_some_and(|one| one.pid == pid));

  let next = aside(&lock, seated(1, 0));

  until("the seat is taken", || next.is_finished());

  // The stand-in lets the seat go by itself only long after the wait above has failed.
  assert!(left.0.try_wait().unwrap().is_some(), "what held the seat was ended");
  assert!(next.join().unwrap().had());
}

// "a command that finds that number holding a seat of either lane takes the turn as its own"
#[test]
fn a_command_under_a_narrow_seat_runs_at_once_in_a_full_wide_lane() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut holding = holding_process(&lock, None);
  let pid = i64::from(holding.0.id());

  until("the stand-in's wide seat", || {
    read_queue(&lock).holder().is_some_and(|one| one.pid == pid)
  });

  let mut env = seated(1, 0);

  env.insert("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned());

  let narrow = in_lane(&lock, Lane::Narrow, env.clone());
  let (name, held) = narrow.held_variable().unwrap();

  env.insert(name.to_owned(), held);

  let wide = aside_in(&lock, Lane::Wide, env);

  until("the turn inside", || wide.is_finished());
  holding.0.kill().unwrap();
  holding.0.wait().unwrap();

  assert!(matches!(
    wide.join().unwrap(),
    TestbedTurn::Inside {
      seats: Seats { held: 1, of: 1 }
    }
  ));
}

const HOUR_MS: i64 = 60 * 60 * 1000;

// An entry standing on `pid`, asked at the moment given and carrying the machine's mark given for it.
fn entry_on(pid: i64, asked: i64, process_start: Option<String>) -> TurnEntry {
  TurnEntry {
    pid,
    asked,
    process_start,
    ..TurnEntry::default()
  }
}

// A seat's holder record, as its holder would have written it.
fn stand_holder(lock: &Path, holder: &TurnEntry) -> PathBuf {
  let record = PathBuf::from(format!("{}.holder", lock.display()));

  std::fs::write(&record, serde_json::to_string(holder).unwrap()).unwrap();
  record
}

// A ticket in a lane's queue, under a name of the moment, its place and its process, with the words it
// stands on.
fn stand_ticket(lock: &Path, moment: i64, place: u32, pid: i64, words: &str) -> PathBuf {
  let queue = PathBuf::from(format!("{}.queue", lock.display()));

  std::fs::create_dir_all(&queue).unwrap();

  let ticket = queue.join(format!("{moment:015}-{place:06}-{pid}"));

  std::fs::write(&ticket, words).unwrap();
  ticket
}

// An entry's words, as the testbed stands them under its ticket.
fn entry_words(entry: &TurnEntry) -> String {
  serde_json::to_string(entry).unwrap()
}

// "an entry that carries the machine's mark for its process is nobody's once a later process holds the
// number"
#[test]
fn a_holder_record_of_a_number_taken_up_by_a_later_process_is_taken_away() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let me = i64::from(std::process::id());
  let gone = stand_holder(&lock, &entry_on(me, now_ms(), Some("another boot of the machine 1".to_owned())));

  assert!(read_queue(&lock).holders.is_empty());
  assert!(!gone.exists(), "the seat's record of a process that has gone is taken away");

  // The same number with the mark of the process standing behind it is the seat's holder, and stays.
  let held = stand_holder(&lock, &entry_on(me, now_ms(), own_process_mark()));

  assert_eq!(read_queue(&lock).holders.iter().map(|one| one.pid).collect::<Vec<_>>(), vec![me]);
  assert!(held.exists());
}

// "a number taken up by a later process never hands its turn, its seat or its line to that process"
#[test]
fn a_number_taken_up_by_a_later_process_does_not_hand_its_held_turn_to_it() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let me = i64::from(std::process::id());
  let env =
    Env::from([(HELD_VARIABLE.to_owned(), me.to_string()), (SEATS_VARIABLE.to_owned(), "1".to_owned())]);

  // The seat's holder died and the machine gave its number to this process: the record stood long before
  // this process began, and carries no mark to tell them apart.
  stand_holder(&lock, &entry_on(me, now_ms() - HOUR_MS, None));

  let own = take_turn(&ask(&lock, env.clone()));

  assert!(
    !matches!(own, TestbedTurn::Inside { .. }),
    "a stranger to the turn runs as one standing inside it"
  );
  drop(own);
  assert!(read_queue(&lock).holders.is_empty());

  // The seat's own holder, told by its mark, is the turn this process stands in.
  stand_holder(&lock, &entry_on(me, now_ms(), own_process_mark()));

  assert!(matches!(take_turn(&ask(&lock, env)), TestbedTurn::Inside { .. }));
}

// "It gives way where the first unseated ticket of the other lane asked ahead of it and that lane has a seat
// free"
#[test]
fn a_command_gives_way_to_the_other_lane_s_earlier_waiter_only_while_that_lane_has_a_seat_free() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let me = i64::from(std::process::id());
  let asked = now_ms();
  let entry = entry_on(me, asked, own_process_mark());
  let mut env = seated(1, 4);

  env.insert("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned());
  stand_ticket(&lock, asked, 1, me, &entry_words(&entry));

  let narrow = aside_in(&lock, Lane::Narrow, env);

  a_while();
  assert!(!narrow.is_finished(), "the wide lane's waiter asked first and has a seat free");

  stand_holder(&lock, &entry);

  assert!(narrow.join().unwrap().had());
}

// "whoever reads a lane takes the tickets of gone processes away as it reads them"
#[test]
fn a_ticket_whose_process_is_gone_is_taken_out_of_the_line() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let me = i64::from(std::process::id());
  let now = now_ms();

  // A ticket whose words name another process's mark, and one whose plain words carry no mark while the
  // process behind its number began an hour after it was stood: neither stands a waiter.
  let marked =
    stand_ticket(&lock, now, 1, me, &entry_words(&entry_on(me, now, Some("another boot 1".to_owned()))));
  let plain = stand_ticket(&lock, now - HOUR_MS, 2, me, "a taker outside the testbed");

  assert!(queue_tickets(&lock).is_empty());
  assert!(read_queue(&lock).waiting.is_empty());
  assert!(!marked.exists(), "a ticket whose process is gone is taken out of the line");
  assert!(
    !plain.exists(),
    "a ticket whose number began after it was stood is taken out of the line"
  );

  // This process stands behind both ways of naming it, so both waiters keep their place.
  let named = stand_ticket(&lock, now, 3, me, &entry_words(&entry_on(me, now, own_process_mark())));
  let living = stand_ticket(&lock, now, 4, me, "a taker outside the testbed");

  assert_eq!(queue_tickets(&lock).len(), 2);
  assert_eq!(read_queue(&lock).waiting.len(), 2);
  assert!(named.exists() && living.exists());
}

// A raised stop ends a wait for a turn however far off the next notice is, and the waiter leaves the line.
#[test]
fn a_waiter_whose_stop_is_raised_gives_the_turn_up_and_leaves_the_line() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let holder = take_turn(&ask(&lock, seated(1, 0)));
  let stop = Stop::default();
  let waiter = {
    let (lock, stop) = (lock.clone(), stop.clone());

    std::thread::spawn(move || {
      take_turn_until(
        &TurnAsk {
          notice_seconds: None,
          ..ask(&lock, seated(1, 0))
        },
        &stop,
      )
    })
  };

  until("the waiter to stand in line", || queue_tickets(&lock).len() == 2);
  stop.raise();
  until("the waiter to give up", || waiter.is_finished());

  assert!(!waiter.join().unwrap().had());
  assert_eq!(queue_tickets(&lock).len(), 1);
  assert!(holder.had());
}

// The variables of a turn over the machine's own lines, standing at `lock`, its records in the lock's folder.
fn machine(lock: &Path, seats: usize) -> Env {
  let mut env = seated(seats, 0);

  env.insert("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned());
  env.insert("BMO_DATA_DIR".to_owned(), lock.parent().unwrap().to_string_lossy().into_owned());
  env
}

fn repository(dir: &Path) -> String {
  let root = dir.join("sample");

  std::fs::create_dir_all(&root).unwrap();
  std::fs::write(root.join("testbed.toml"), "testbed = 0\nname = \"sample\"\n").unwrap();
  root.to_string_lossy().into_owned()
}

// One kept turn of `command`, which ran for `seconds`, and its peak where one is named.
fn kept(env: &Env, checkout: &str, command: &str, seconds: u64, peak: Option<u64>) {
  TurnRuns::of(env, checkout, command).unwrap().keep(TurnRun {
    waited_seconds: 0.0,
    ran_seconds: seconds as f64,
    short: false,
    ended: now_ms(),
    ..TurnRun::default()
  });

  if let Some(peak) = peak {
    PeakRecord::of(env, checkout, command).unwrap().keep(peak);
  }
}

// A turn of `command` over the machine's own lines.
fn of_command(lock: &Path, env: Env, checkout: &str, command: &str) -> TurnAsk<'static> {
  TurnAsk {
    command: command.to_owned(),
    invocation: None,
    checkout: checkout.to_owned(),
    path: None,
    ..ask(lock, env)
  }
}

// A turn of `command` over the machine's own lines, asked for on a thread of its own.
fn command_aside(lock: &Path, env: &Env, checkout: &str, command: &'static str) -> JoinHandle<TestbedTurn> {
  let (lock, env, checkout) = (lock.to_path_buf(), env.clone(), checkout.to_owned());

  std::thread::spawn(move || take_turn(&of_command(&lock, env, &checkout, command)))
}

// A turn of the build of the checkout's own binary over the machine's own lines, asked for on its own thread.
fn own_build_aside(lock: &Path, env: &Env, checkout: &str) -> JoinHandle<TestbedTurn> {
  let (lock, env, checkout) = (lock.to_path_buf(), env.clone(), checkout.to_owned());

  std::thread::spawn(move || {
    take_turn(&TurnAsk {
      invocation: Some(Invocation {
        words: vec!["cargo".to_owned(), "build".to_owned()],
        dir: PathBuf::from(&checkout),
        own_build: true,
        stands_built: None,
      }),
      ..of_command(&lock, env, &checkout, "cargo own-build")
    })
  })
}

#[test]
fn own_builds_have_seats_of_their_own_while_the_wide_lane_is_full_and_waited_for() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());
  let wide = take_turn(&ask(&lock, env.clone()));
  let waiter = aside(&lock, env.clone());

  until("the waiter's ticket", || queue_tickets(&lock).len() == 2);

  let builds = [own_build_aside(&lock, &env, &checkout), own_build_aside(&lock, &env, &checkout)];

  until("both own builds' turns", || builds.iter().all(JoinHandle::is_finished));

  let builds = builds.map(|build| build.join().unwrap());
  let third = own_build_aside(&lock, &env, &checkout);

  until("the third's ticket", || queue_tickets(&own_lock_path(&env)).len() == 3);
  a_while();

  assert!(!third.is_finished(), "two seats");
  assert!(read_queue(&short_lock_path(&env)).holders.is_empty());

  let lane = read_lane(&env, Lane::Wide);

  // The waiters are this process's, which holds a seat, so the lane leaves them out.
  assert_eq!(lane.holders.len(), 3, "the wide holder and both own builds");

  drop(builds);
  assert!(third.join().unwrap().had());
  drop(wide);
  assert!(waiter.join().unwrap().had());
}

#[test]
fn a_short_command_has_a_seat_at_once_while_the_wide_lane_is_full_and_waited_for() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 2);
  let checkout = repository(dir.path());

  kept(&env, &checkout, "quick", LANES.short_runs.seconds, None);

  let first = take_turn(&ask(&lock, env.clone()));
  let second = take_turn(&ask(&lock, env.clone()));
  let waiter = aside(&lock, env.clone());

  until("the waiter's ticket", || queue_tickets(&lock).len() == 3);

  let quick = command_aside(&lock, &env, &checkout, "quick");

  until("the short command's turn", || quick.is_finished());

  let quick = quick.join().unwrap();
  let holders = read_queue(&short_lock_path(&env)).holders;

  assert_eq!(
    holders.iter().map(|one| (one.command.as_str(), one.short)).collect::<Vec<_>>(),
    [("quick", true)]
  );
  assert_eq!(quick.width(24), 12, "one seat's share of the lane it asked for");
  drop((quick, first));
  assert!(waiter.join().unwrap().had());
  drop(second);
}

// A turn of `bun test` over `files` of the checkout, a command never run before.
fn of_files(lock: &Path, env: &Env, checkout: &str, words: &[&str]) -> TurnAsk<'static> {
  let words: Vec<String> = ["bun", "test"].iter().chain(words).map(|word| (*word).to_owned()).collect();

  TurnAsk {
    invocation: Some(Invocation {
      words: words.clone(),
      dir: PathBuf::from(checkout),
      own_build: false,
      stands_built: None,
    }),
    ..of_command(lock, env.clone(), checkout, &words.join(" "))
  }
}

// A turn of `cargo test` with `args`, its turn under the name every one of them shares.
fn of_cargo_test(
  lock: &Path,
  env: &Env,
  checkout: &str,
  args: &[&str],
  stands_built: fn(&Path, &[String]) -> bool,
) -> TurnAsk<'static> {
  TurnAsk {
    invocation: Some(Invocation {
      words: ["cargo", "test"].iter().chain(args).map(|word| (*word).to_owned()).collect(),
      dir: PathBuf::from(checkout),
      own_build: false,
      stands_built: Some(BuiltAsk::new(stands_built)),
    }),
    ..of_command(lock, env.clone(), checkout, "cargo test")
  }
}

fn kept_tests(env: &Env, checkout: &str, args: &[&str], seconds: f64) {
  let args: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();

  TestRunRecord::of(env, Path::new(checkout), &args).unwrap().keep(TestsTook {
    seconds,
    bytes: Some(100),
  });
}

#[test]
fn a_cargo_test_is_short_by_its_own_words_and_only_with_nothing_left_to_compile() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut env = machine(&lock, 1);
  let checkout = repository(dir.path());

  env.insert(LOADED_VARIABLE.to_owned(), "1000000".to_owned());
  kept_tests(&env, &checkout, &["test", "-p", "sample"], 4.0);
  kept_tests(&env, &checkout, &["test"], LANES.short_runs.test_seconds as f64 + 1.0);

  let full = take_turn(&ask(&lock, env.clone()));
  let waiter = aside(&lock, env.clone());

  until("the waiter's ticket", || queue_tickets(&lock).len() == 2);

  let takes = |args: &[&str], built: fn(&Path, &[String]) -> bool| {
    let asked = of_cargo_test(&lock, &env, &checkout, args, built);

    takes_short_run(&PlaceAsk {
      asked: Instant::now(),
      command: &asked.invocation.as_ref().unwrap().words,
      adapter: None,
      lane: Lane::Wide,
      programs: &[],
      cwd: PathBuf::from(&checkout),
      env: &env,
      turn: Some(&asked.command),
      invocation: asked.invocation.as_ref(),
      begun: None,
      build: None,
    })
  };

  assert!(takes(&["-p", "sample"], |_, _| true), "its words ran short");
  assert!(takes(&["a_name"], |_, _| true), "never run and naming a test");
  assert!(takes(&["--no-run"], |_, _| true), "runs no test");
  assert!(!takes(&["-p", "other"], |_, _| true), "never run and whole");
  assert!(!takes(&["-p", "sample"], |_, _| false), "left to compile");
  assert!(!takes(&[], |_, _| panic!("a long run is not asked about")));

  let turn = take_turn(&of_cargo_test(&lock, &env, &checkout, &["-p", "sample"], |_, _| true));
  let holders = read_queue(&short_lock_path(&env)).holders;

  assert_eq!(
    holders.iter().map(|one| (one.short, one.expected_bytes)).collect::<Vec<_>>(),
    [(true, Some(100))]
  );
  drop(turn);

  let mut overrunning = env.clone();

  overrunning.insert(OVERRUN_VARIABLE.to_owned(), "0".to_owned());

  let past = take_turn(&of_cargo_test(&lock, &overrunning, &checkout, &["a_name"], |_, _| true));

  until("it to leave the short seat", || {
    read_queue(&over_lock_path(&env)).holders.len() == 1
      && read_queue(&short_lock_path(&env)).holders.is_empty()
  });
  drop(past);

  // The name's own runs were all short, which says nothing of words seen to run long.
  kept(&env, &checkout, "cargo test", 1, None);
  assert!(!takes(&[], |_, _| true));

  drop(full);
  assert!(waiter.join().unwrap().had());
}

#[test]
fn a_run_asks_whether_it_stands_built_once_for_its_place_and_its_turn() {
  static ASKED: AtomicUsize = AtomicUsize::new(0);

  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut env = machine(&lock, 1);
  let checkout = repository(dir.path());

  env.insert(LOADED_VARIABLE.to_owned(), "1000000".to_owned());

  let asked = of_cargo_test(&lock, &env, &checkout, &["a_name"], |_, _| {
    ASKED.fetch_add(1, Ordering::Relaxed);
    true
  });

  assert!(takes_short_run(&PlaceAsk {
    asked: Instant::now(),
    command: &asked.invocation.as_ref().unwrap().words,
    adapter: None,
    lane: Lane::Wide,
    programs: &[],
    cwd: PathBuf::from(&checkout),
    env: &env,
    turn: Some(&asked.command),
    invocation: asked.invocation.as_ref(),
    begun: None,
    build: None,
  }));
  assert!(take_turn(&asked).had());
  assert_eq!(ASKED.load(Ordering::Relaxed), 1);
}

#[test]
fn a_cargo_test_is_not_asked_about_while_no_short_seat_would_take_it() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut env = machine(&lock, 1);
  let checkout = repository(dir.path());

  env.insert(LOADED_VARIABLE.to_owned(), "0".to_owned());

  let asked = of_cargo_test(&lock, &env, &checkout, &["a_name"], |_, _| panic!("asked"));

  assert!(!takes_short_run(&PlaceAsk {
    asked: Instant::now(),
    command: &asked.invocation.as_ref().unwrap().words,
    adapter: None,
    lane: Lane::Wide,
    programs: &[],
    cwd: PathBuf::from(&checkout),
    env: &env,
    turn: Some(&asked.command),
    invocation: asked.invocation.as_ref(),
    begun: None,
    build: None,
  }));
}

// One kept run of each file alone, its seconds and its peak.
fn known_files(env: &Env, checkout: &str, files: &[(&str, f64, u64)]) {
  let records = FileRecords::of(env, Path::new(checkout)).unwrap();

  for (file, seconds, bytes) in files {
    std::fs::write(Path::new(checkout).join(file), "").unwrap();

    let one = FileSeconds {
      file: (*file).to_owned(),
      seconds: *seconds,
    };

    records.keep(&[one], Some(*bytes), true);
  }
}

#[test]
fn a_command_never_run_is_short_by_the_files_it_names() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut env = machine(&lock, 1);
  let checkout = repository(dir.path());

  env.insert(LOADED_VARIABLE.to_owned(), "1000000".to_owned());
  // Usually 14 and 15 seconds: together within a short test's time, the one slow run aside.
  known_files(
    &env,
    &checkout,
    &[("a.test.ts", 14.0, 100), ("b.test.ts", 15.0, 200), ("a.test.ts", 45.0, 100)],
  );

  let full = take_turn(&ask(&lock, env.clone()));
  let waiter = aside(&lock, env.clone());

  until("the waiter's ticket", || queue_tickets(&lock).len() == 2);

  let new = of_files(&lock, &env, &checkout, &["a.test.ts", "./b.test.ts"]);

  assert!(takes_short_run(&PlaceAsk {
    asked: Instant::now(),
    command: &new.invocation.as_ref().unwrap().words,
    adapter: None,
    lane: Lane::Wide,
    programs: &[],
    cwd: PathBuf::from(&checkout),
    env: &env,
    turn: Some(&new.command),
    invocation: new.invocation.as_ref(),
    begun: None,
    build: None,
  }));

  let turn = take_turn(&new);
  let holders = read_queue(&short_lock_path(&env)).holders;

  assert_eq!(
    holders.iter().map(|one| (one.short, one.expected_bytes)).collect::<Vec<_>>(),
    [(true, Some(200))]
  );
  drop((turn, full));
  assert!(waiter.join().unwrap().had());
}

#[test]
fn files_unknown_long_or_large_together_and_a_command_s_own_long_run_stand_in_the_wide_lane() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());
  let half = LANES.short_runs.gigabytes << 29;

  known_files(
    &env,
    &checkout,
    &[("a.test.ts", 16.0, half + 1), ("b.test.ts", 16.0, half + 1), ("c.test.ts", 1.0, 100)],
  );
  std::fs::write(Path::new(&checkout).join("new.test.ts"), "").unwrap();
  kept(&env, &checkout, "bun test c.test.ts", LANES.short_runs.test_seconds + 1, None);

  let stands_short = |words: &[&str]| {
    let turn = take_turn(&of_files(&lock, &env, &checkout, words));

    assert!(turn.had());
    !read_queue(&short_lock_path(&env)).holders.is_empty()
  };

  assert!(stands_short(&["a.test.ts"]));
  assert!(
    !stands_short(&["a.test.ts", "new.test.ts"]),
    "a new file counts as long as those beside it"
  );
  assert!(!stands_short(&["a.test.ts", "b.test.ts"]), "too long one after another");
  assert!(!stands_short(&["--parallel=2", "a.test.ts", "b.test.ts"]), "too large side by side");
  assert!(!stands_short(&["c.test.ts"]), "its own kept run was long");
}

#[test]
fn a_file_never_run_counts_as_long_and_no_larger_than_the_files_of_its_folder() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());
  let large = LANES.short_runs.gigabytes << 30;

  for folder in ["quick", "slow", "bare"] {
    std::fs::create_dir(Path::new(&checkout).join(folder)).unwrap();
    std::fs::write(Path::new(&checkout).join(folder).join("new.test.ts"), "").unwrap();
  }

  known_files(
    &env,
    &checkout,
    &[
      ("quick/a.test.ts", 2.0, 100),
      ("quick/b.test.ts", 3.0, 100),
      ("slow/a.test.ts", 2.0, 100),
      ("slow/b.test.ts", LANES.short_runs.test_seconds as f64 + 1.0, 100),
      ("large.test.ts", 1.0, large + 1),
    ],
  );

  let stands_short = |words: &[&str]| {
    let turn = take_turn(&of_files(&lock, &env, &checkout, words));

    assert!(turn.had());
    !read_queue(&short_lock_path(&env)).holders.is_empty()
  };

  assert!(stands_short(&["quick/a.test.ts", "quick/new.test.ts"]));
  assert!(!stands_short(&["slow/new.test.ts"]), "beside long files");
  assert!(!stands_short(&["bare/new.test.ts"]), "beside no file that has run");
  assert!(!stands_short(&["large.test.ts", "quick/new.test.ts"]), "the known memory still counts");
}

#[test]
fn a_command_running_test_files_is_short_by_its_usual_time() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());

  for file in ["a.test.ts", "b.test.ts"] {
    std::fs::write(Path::new(&checkout).join(file), "").unwrap();
  }

  for (command, seconds) in [
    ("bun test a.test.ts", [12, 45].as_slice()),
    ("bun test b.test.ts", &[45, 12, 45]),
    ("bun run slow", &[12]),
  ] {
    for one in seconds {
      kept(&env, &checkout, command, *one, None);
    }
  }

  let stands_short = |turn: TestbedTurn| {
    assert!(turn.had());
    !read_queue(&short_lock_path(&env)).holders.is_empty()
  };

  assert!(stands_short(take_turn(&of_files(&lock, &env, &checkout, &["a.test.ts"]))));
  assert!(
    !stands_short(take_turn(&of_files(&lock, &env, &checkout, &["b.test.ts"]))),
    "usually long"
  );
  assert!(!stands_short(take_turn(&of_command(&lock, env.clone(), &checkout, "bun run slow"))));
}

#[test]
fn short_commands_past_their_time_free_the_short_seats_and_count_against_the_wide_lane() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 2);
  let checkout = repository(dir.path());
  let mut overrunning = env.clone();

  overrunning.insert(OVERRUN_VARIABLE.to_owned(), "0".to_owned());
  kept(&env, &checkout, "quick", 1, None);

  let moved = over_lock_path(&env);
  let first = take_turn(&of_command(&lock, overrunning.clone(), &checkout, "quick"));
  let second = take_turn(&of_command(&lock, overrunning, &checkout, "quick"));

  until("both to move", || {
    read_queue(&moved).holders.len() == 2 && read_queue(&short_lock_path(&env)).holders.is_empty()
  });
  assert!(read_lane(&env, Lane::Wide).holders.iter().all(|one| one.over
    && !one.short
    && one.expected_bytes == Some(LANES.numbers.seat_free_gigabytes << 30)));

  let mut nested = env.clone();

  nested.insert(HELD_VARIABLE.to_owned(), std::process::id().to_string());
  assert!(matches!(
    take_turn(&of_command(&lock, nested, &checkout, "nested")),
    TestbedTurn::Inside { .. }
  ));

  let next = command_aside(&lock, &env, &checkout, "quick");

  until("the next short command's turn", || next.is_finished());
  assert_eq!(read_queue(&short_lock_path(&env)).holders.len(), 1);

  let wide = take_turn(&of_command(&lock, env.clone(), &checkout, "wide"));
  let mut front = env.clone();

  front.insert(FRONT_VARIABLE.to_owned(), "1".to_owned());

  let deployment = command_aside(&lock, &front, &checkout, "deployment");

  until("the deployment's turn", || deployment.is_finished());

  let waiter = command_aside(&lock, &env, &checkout, "waiting");

  a_while();
  assert!(!waiter.is_finished(), "two moved commands take both wide seats from a third");

  drop(first);
  a_while();
  assert!(!waiter.is_finished(), "one wide command and one moved come to the two seats");

  drop(second);
  until("the waiter's turn", || waiter.is_finished());
  assert!(queue_tickets(&moved).is_empty() && read_queue(&moved).holders.is_empty());
  drop((wide, next.join(), deployment.join(), waiter.join()));
}

#[test]
fn a_test_takes_its_checkout_s_place_and_goes_ahead_of_what_asked_since_one_alone() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());

  for file in ["one.test.ts", "two.test.ts"] {
    std::fs::write(Path::new(&checkout).join(file), "").unwrap();
  }

  let holder = take_turn(&of_command(&lock, env.clone(), &checkout, "holder"));
  let later = command_aside(&lock, &env, &checkout, "later");

  until("the later command's ticket", || queue_tickets(&lock).len() == 2);

  let stood = now_ms() - 30_000;

  Places::of(&env, &checkout).unwrap().ran(stood, 0.0, 1.0, now_ms());

  let asked_at = Instant::now();
  let tests = ["one.test.ts", "two.test.ts"].map(|file| {
    let (lock, env, checkout) = (lock.clone(), env.clone(), checkout.clone());

    std::thread::spawn(move || take_turn(&of_files(&lock, &env, &checkout, &[file])))
  });

  until("both tests' tickets", || queue_tickets(&lock).len() == 4);

  // One process stands every ticket here, so they are read themselves rather than the line's readers.
  let waiting: Vec<TurnEntry> = queue_tickets(&lock)
    .iter()
    .filter(|ticket| !ticket.seated)
    .map(|ticket| serde_json::from_str(&ticket.holder).unwrap())
    .collect();

  assert_eq!(waiting.iter().filter(|one| one.asked == stood).count(), 1);
  assert_eq!(waiting[0].asked, stood, "the test from the place stands ahead of the command");
  assert!(waiting[0].came.is_some_and(|came| came > stood), "its ticket says when it really came");
  drop(holder);
  until("the placed test's turn", || tests.iter().any(JoinHandle::is_finished));
  assert!(!later.is_finished());

  let [first, second] = tests;
  let (first, second) = if first.is_finished() { (first, second) } else { (second, first) };
  let first = first.join().unwrap();

  // Counted from the place, the wait would be the place's thirty seconds longer than this test has seen.
  // The wait is read off a clock of whole milliseconds, so it may run one over.
  assert!(
    first.waited_seconds() <= asked_at.elapsed().as_secs_f64() + 0.001,
    "the wait is counted from the asking"
  );
  drop(first);
  drop(later.join().unwrap());
  drop(second.join().unwrap());
}

// The waiting tickets of the line at `lock` as their entries, in the order they stand.
fn waiting_entries(lock: &Path) -> Vec<TurnEntry> {
  queue_tickets(lock)
    .iter()
    .filter(|ticket| !ticket.seated)
    .map(|ticket| serde_json::from_str(&ticket.holder).unwrap())
    .collect()
}

#[test]
fn a_run_told_to_go_ahead_passes_what_asked_lately_but_not_what_has_waited_longer() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());
  let other = dir.path().to_string_lossy().into_owned();
  let holder = take_turn(&of_command(&lock, env.clone(), &other, "holder"));
  // Longer ago than the head start, as a run waiting that long stands.
  let long_ago = now_ms() - i64::try_from(LANES.numbers.ahead_minutes + 1).unwrap() * 60_000;
  let old = TurnEntry {
    command: "old".to_owned(),
    ..entry_on(i64::from(std::process::id()), long_ago, own_process_mark())
  };

  let old_ticket = stand_ticket(&lock, long_ago, 1, old.pid, &entry_words(&old));

  let later = command_aside(&lock, &env, &other, "later");

  until("the later command's ticket", || waiting_entries(&lock).len() == 2);
  tell(&env, &[PathBuf::from(&checkout)], now_ms()).unwrap();

  let listed = command_aside(&lock, &env, &checkout, "listed");

  until("the listed command's ticket", || waiting_entries(&lock).len() == 3);

  let waiting = waiting_entries(&lock);
  let order: Vec<&str> = waiting.iter().map(|one| one.command.as_str()).collect();

  assert_eq!(order, ["old", "listed", "later"]);
  assert!(
    waiting[1].came.is_some_and(|came| came > waiting[1].asked),
    "it says when it really came"
  );

  let mut next = env.clone();

  next.insert(NEXT_VARIABLE.to_owned(), "1".to_owned());

  let next = command_aside(&lock, &next, &checkout, "next");

  until("the next command's ticket", || waiting_entries(&lock).len() == 4);
  assert_eq!(waiting_entries(&lock)[0].command, "next");
  assert_eq!(waiting_entries(&lock)[0].came, None, "a close keeps the moment it asked");

  let asked = now_ms();
  let away = AwayWait::stand(&env, Lane::Wide, &checkout, "away", asked);
  let stood = &waiting_entries(&away_lock_path(&env, Lane::Wide))[0];

  assert!(stood.asked < asked && stood.came == Some(asked), "a wait for another machine too");

  drop(away);
  std::fs::remove_file(old_ticket).unwrap();
  drop(holder);

  // In the order they are served, as each holds the one seat until dropped.
  for waiter in [next, listed, later] {
    drop(waiter.join().unwrap());
  }
}

#[test]
fn a_head_start_is_not_kept_as_the_checkout_s_place() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());

  std::fs::write(Path::new(&checkout).join("one.test.ts"), "").unwrap();
  tell(&env, &[PathBuf::from(&checkout)], now_ms()).unwrap();

  let before = now_ms();

  drop(take_turn(&of_files(&lock, &env, &checkout, &["one.test.ts"])));

  let place = Places::of(&env, &checkout)
    .unwrap()
    .take(now_ms())
    .expect("a short test keeps its place");

  assert!(place.stood >= before);
}

#[test]
fn a_place_is_kept_only_while_its_turns_are_short_and_taken_once_and_soon() {
  let dir = tempfile::tempdir().unwrap();
  let env = machine(&lock_in(dir.path()), 1);
  let checkout = repository(dir.path());
  let places = Places::of(&env, &checkout).unwrap();
  let numbers = &LANES.short_runs;
  let run = numbers.place_run_seconds as f64;
  let total = numbers.place_total_seconds as f64;
  let now = now_ms();

  places.ran(7, 0.0, run + 1.0, now);
  assert_eq!(places.take(now), None, "a long turn");
  places.ran(7, total, 1.0, now);
  assert_eq!(places.take(now), None, "a long sum");
  places.ran(7, 0.0, 1.0, now);
  assert_eq!(places.take(now + numbers.place_seconds as i64 * 1000 + 1), None, "too late");
  places.ran(7, 2.0, 1.0, now);
  assert_eq!(places.take(now).map(|place| (place.stood, place.ran_seconds)), Some((7, 3.0)));
  assert_eq!(places.take(now), None, "taken already");

  // A command that is no test leaves the place where it is.
  places.ran(7, 0.0, 1.0, now);

  let turn = take_turn(&of_command(&lock_in(dir.path()), env.clone(), &checkout, "no test"));

  assert!(turn.had());
  assert!(places.take(now_ms()).is_some());
}

#[test]
fn a_command_not_shown_to_be_short_and_a_lane_s_own_turn_stand_in_the_wide_lane() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());
  let gigabytes = LANES.short_runs.gigabytes << 30;

  kept(&env, &checkout, "slow", LANES.short_runs.seconds + 1, None);
  kept(&env, &checkout, "large", 1, Some(gigabytes + 1));
  kept(&env, &checkout, "held", 1, Some(gigabytes));

  let stands_wide = |turn: TestbedTurn, command: &str| {
    let holders = read_queue(&lock).holders;

    assert!(turn.had());
    assert_eq!(
      holders.iter().map(|one| (one.command.as_str(), one.short)).collect::<Vec<_>>(),
      [(command, false)]
    );
  };

  for command in ["new", "slow", "large"] {
    stands_wide(take_turn(&of_command(&lock, env.clone(), &checkout, command)), command);
  }

  stands_wide(take_lane_turn(&of_command(&lock, env.clone(), &checkout, "held")), "held");
}

#[test]
fn a_type_check_counts_as_short_up_to_its_own_seconds_and_no_other_command_does() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = machine(&lock, 1);
  let checkout = repository(dir.path());
  let between = LANES.short_runs.type_check_seconds;
  let gigabytes = LANES.short_runs.gigabytes << 30;

  assert!(between > LANES.short_runs.seconds);
  kept(&env, &checkout, "bun run typecheck", between, None);
  kept(&env, &checkout, "bun run test", between, None);
  kept(&env, &checkout, "bunx tsc", between, Some(gigabytes + 1));
  kept(&env, &checkout, "npx vue-tsc", between + 1, None);

  let full = take_turn(&ask(&lock, env.clone()));
  let short = command_aside(&lock, &env, &checkout, "bun run typecheck");

  until("the type check's turn", || short.is_finished());
  assert_eq!(
    read_queue(&short_lock_path(&env))
      .holders
      .iter()
      .map(|one| one.command.as_str())
      .collect::<Vec<_>>(),
    ["bun run typecheck"]
  );
  drop((short.join().unwrap(), full));

  for command in ["bun run test", "bunx tsc", "npx vue-tsc"] {
    let turn = take_turn(&of_command(&lock, env.clone(), &checkout, command));

    assert_eq!(
      read_queue(&lock)
        .holders
        .iter()
        .map(|one| (one.command.as_str(), one.short))
        .collect::<Vec<_>>(),
      [(command, false)]
    );
    drop(turn);
  }
}

#[test]
fn a_command_started_inside_a_short_seat_runs_at_once_in_a_full_wide_lane() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut env = machine(&lock, 1);
  let checkout = repository(dir.path());

  kept(&env, &checkout, "quick", 1, None);

  let mut holding = holding_process(&lock, None);
  let pid = i64::from(holding.0.id());

  until("the stand-in's wide seat", || {
    read_queue(&lock).holder().is_some_and(|one| one.pid == pid)
  });

  let quick = take_turn(&of_command(&lock, env.clone(), &checkout, "quick"));
  let (name, held) = quick.held_variable().unwrap();

  env.insert(name.to_owned(), held);

  let under = command_aside(&lock, &env, &checkout, "new");

  until("the turn inside", || under.is_finished());
  holding.0.kill().unwrap();
  holding.0.wait().unwrap();

  assert!(matches!(
    under.join().unwrap(),
    TestbedTurn::Inside {
      seats: Seats { held: 1, of: 1 }
    }
  ));
}

// A taker of `seats` on a thread of its own, told what `spare` answers, kept waiting until it has its seat.
fn judged(
  seats: &[PathBuf],
  name: &'static str,
  gate: Option<PathBuf>,
  spare: impl Fn() -> Spare + Send + 'static,
) -> JoinHandle<HeldSeats> {
  let seats = seats.to_vec();

  std::thread::spawn(move || {
    let mut wait_on = |_: Option<&str>| -> Option<i64> { Some(now_ms() + 10) };
    let wait = seat_wait(name, Some(&mut wait_on));

    take_seats(
      &seats,
      0.01,
      SeatWait {
        spare: &spare,
        looked: None,
        gate: gate.as_deref(),
        ..wait
      },
    )
    .expect("a wait that goes on ends with a seat")
  })
}

// A waiter's answer that is short of memory until `room` is raised.
fn once_there_is_room(room: &Arc<AtomicBool>) -> impl Fn() -> Spare + Send + 'static {
  let room = Arc::clone(room);

  move || if room.load(Ordering::SeqCst) { Spare::Start } else { Spare::Short }
}

// The ticket standing under `holder`, and its words.
fn ticket_of(lock: &Path, holder: &str) -> Option<(PathBuf, String)> {
  std::fs::read_dir(format!("{}.queue", lock.display()))
    .ok()?
    .flatten()
    .find_map(|entry| {
      let words = std::fs::read_to_string(entry.path()).ok()?;

      (words.lines().next() == Some(holder)).then(|| (entry.path(), words))
    })
}

fn marked_short(lock: &Path, holder: &str) -> bool {
  ticket_of(lock, holder).is_some_and(|(_, words)| words.contains("\nblocked "))
}

// A ticket's first moment short of memory moved past the time it may be passed for.
fn age_past_passing(lock: &Path, holder: &str) {
  let (ticket, _) = ticket_of(lock, holder).expect("the ticket stands");
  let then = now_ms() - (LANES.memory_gate.pass_seconds as i64 + 1) * 1000;

  std::fs::write(ticket, format!("{holder}\nblocked {then}")).unwrap();
}

// "A waiter short of memory ... stands ahead of nobody either ... past that it keeps them waiting again"
#[test]
fn a_waiter_short_of_memory_is_passed_for_a_while_and_then_starts_before_those_behind_it() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let seats = seat_paths(&lock, 2);
  let first = take_seats(&seats, 1.0, seat_wait("first", None)).unwrap();
  let room = Arc::new(AtomicBool::new(false));
  let large = judged(&seats, "large", None, once_there_is_room(&room));

  until("the large waiter to be short", || marked_short(&lock, "large"));

  let small = judged(&seats, "small", None, spare);

  until("the small waiter's seat", || small.is_finished());
  drop(small.join().unwrap());
  age_past_passing(&lock, "large");

  let later = judged(&seats, "later", None, spare);

  a_while();
  assert!(!later.is_finished() && !large.is_finished(), "nobody passes it any longer");

  room.store(true, Ordering::SeqCst);
  until("the large waiter's seat", || large.is_finished());

  let large = large.join().unwrap();

  a_while();
  assert!(!later.is_finished(), "the one free seat went to the large waiter");
  assert_eq!(
    queue_tickets(&lock).iter().map(|one| one.seated).collect::<Vec<_>>(),
    [true, true, false],
    "a ticket that was short reads as seated once it is"
  );

  drop(first);
  drop((large, later.join().unwrap()));
}

// "from the judgement until its ticket is marked seated it holds the gate's lock ... a deployment never takes it"
#[test]
fn no_second_waiter_is_judged_until_the_first_one_judged_is_marked_seated() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let other = dir.path().join("other.lock");
  let gate = dir.path().join("gate.lock");
  let (asked, judging) = mpsc::channel::<()>();
  let (let_go, held) = mpsc::channel::<()>();
  let first = judged(&seat_paths(&lock, 1), "first", Some(gate.clone()), move || {
    asked.send(()).unwrap();
    held.recv().unwrap();
    Spare::Start
  });

  judging.recv_timeout(PATIENCE).unwrap();

  let asked_of_second = Arc::new(AtomicBool::new(false));
  let second = {
    let (asked, lock) = (Arc::clone(&asked_of_second), lock.clone());

    judged(&seat_paths(&other, 1), "second", Some(gate), move || {
      asked.store(true, Ordering::SeqCst);

      // The memory holds one of the two.
      if queue_tickets(&lock).iter().any(|one| one.seated) {
        Spare::Wait
      } else {
        Spare::Start
      }
    })
  };
  let deployment = judged(&seat_paths(&dir.path().join("front.lock"), 1), "front", None, spare);

  until("the deployment's seat", || deployment.is_finished());
  a_while();
  assert!(!asked_of_second.load(Ordering::SeqCst));

  let_go.send(()).unwrap();

  let first = first.join().unwrap();

  until("the second to be judged", || asked_of_second.load(Ordering::SeqCst));
  a_while();
  assert!(!second.is_finished(), "judged after the first was marked seated, it finds no room");

  drop(first);
  drop((second.join().unwrap(), deployment.join().unwrap()));
}

// "that may not be passed for want of memory": the other lane's waiter short of memory holds nobody back for a
// while, and a deployment is held back by none
#[test]
fn the_other_lane_is_kept_waiting_by_a_waiter_short_of_memory_only_once_it_may_not_be_passed() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let me = i64::from(std::process::id());
  let asked = now_ms();
  let words = entry_words(&entry_on(me, asked, own_process_mark()));
  let mut env = seated(1, 4);
  let mut front = at_front(1, 4);

  for env in [&mut env, &mut front] {
    env.insert("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned());
  }

  let large = stand_ticket(&lock, asked, 1, me, &format!("{words}\nblocked 0"));
  let narrow = aside_in(&lock, Lane::Narrow, env);

  a_while();
  assert!(!narrow.is_finished(), "a waiter long short of memory keeps its turn");
  assert!(in_lane(&lock, Lane::Narrow, front).had(), "a deployment never gives way");

  std::fs::write(large, format!("{words}\nblocked {}", now_ms())).unwrap();
  until("the narrow lane's turn", || narrow.is_finished());

  assert!(narrow.join().unwrap().had());
}

#[test]
fn a_race_claimed_from_every_side_at_once_goes_to_one() {
  for _ in 0..100 {
    let race = Race::default();
    let start = Arc::new(std::sync::Barrier::new(3));
    let claims = [Side::Here, Side::There(0), Side::There(1)].map(|side| {
      let (race, start) = (race.clone(), Arc::clone(&start));

      std::thread::spawn(move || {
        start.wait();
        race.claim(side)
      })
    });
    let won = claims.map(|claim| claim.join().unwrap());

    assert_eq!(won.iter().filter(|won| **won).count(), 1);
  }
}

#[test]
fn a_race_for_one_place_there_claimed_by_many_at_once_is_had_once() {
  for _ in 0..100 {
    let race = Race::default();
    let start = Arc::new(std::sync::Barrier::new(3));
    let claims = [(); 3].map(|()| {
      let (race, start) = (race.clone(), Arc::clone(&start));

      std::thread::spawn(move || {
        start.wait();
        race.claim(Side::There(0))
      })
    });
    let won = claims.map(|claim| claim.join().unwrap());

    assert_eq!(won.iter().filter(|won| **won).count(), 1);
  }
}

#[test]
fn a_race_settled_here_is_had_by_every_claim_for_here() {
  let race = Race::default();

  assert!(race.claim(Side::Here));
  assert!(race.claim(Side::Here));
  assert!(!race.claim(Side::There(0)));
}

#[test]
fn a_waiter_whose_run_went_to_the_other_side_leaves_no_seat_and_no_ticket() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let holder = take_turn(&ask(&lock, seated(1, 0)));
  let race = Race::default();
  let waiter = {
    let (lock, race) = (lock.clone(), race.clone());

    std::thread::spawn(move || take_turn_moving(&ask(&lock, seated(1, 0)), &Stop::default(), &race))
  };

  until("the waiter to stand in line", || queue_tickets(&lock).len() == 2);
  assert!(race.claim(Side::There(0)));
  until("the waiter to leave", || waiter.is_finished());

  let moved = waiter.join().unwrap();

  assert!(matches!(moved, TestbedTurn::Moved { .. }) && !moved.had());
  assert_eq!(queue_tickets(&lock).len(), 1);
  drop(holder);

  // A seat free as the run is already there is let go at once, with nothing left of its taker.
  let late = take_turn_moving(&ask(&lock, seated(1, 0)), &Stop::default(), &race);

  assert!(matches!(late, TestbedTurn::Moved { .. }));
  assert!(queue_tickets(&lock).is_empty());
  assert!(read_queue(&lock).holders.is_empty());
  assert!(take_turn(&ask(&lock, seated(1, 0))).had());
}

#[test]
fn a_lane_tells_no_bound_on_memory_only_while_no_command_holds_a_seat() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut env = machine(&lock, 2);

  env.insert(SEAT_FREE_VARIABLE.to_owned(), "1".to_owned());
  env.insert(LOADED_VARIABLE.to_owned(), "1000000".to_owned());

  let memory = || lane_fill(&env, Lane::Wide).and_then(|fill| fill.memory).expect("a figure is told");

  assert_eq!(memory(), u64::MAX);

  let holder = take_turn(&of_command(&lock, env.clone(), "/checkout", "a check"));

  assert!(holder.had());
  assert!(memory() < u64::MAX);
}

// Why each ticket waiting in the lane says it waits, in the order they stand. Every taker here is this process,
// so the tickets are read themselves.
fn reasons(lock: &Path) -> Vec<(String, Option<WaitReason>)> {
  queue_tickets(lock)
    .into_iter()
    .filter(|ticket| !ticket.seated)
    .map(|ticket| serde_json::from_str::<TurnEntry>(&ticket.holder).unwrap())
    .map(|entry| (entry.command, entry.why))
    .collect()
}

fn named(lock: &Path, env: Env, command: &str) -> JoinHandle<TestbedTurn> {
  let (lock, command) = (lock.to_path_buf(), command.to_owned());

  std::thread::spawn(move || {
    take_turn(&TurnAsk {
      command,
      invocation: None,
      ..ask(&lock, env)
    })
  })
}

// "why it waits is written on its ticket": behind where one ahead may not be passed, else every seat held
#[test]
fn a_waiter_with_no_seat_says_the_seats_are_held_and_the_next_that_it_waits_behind() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let holder = take_turn(&ask(&lock, seated(1, 0)));
  let first = named(&lock, seated(1, 0), "first");

  until("the first waiter's reason", || matches!(reasons(&lock).first(), Some((_, Some(_)))));

  let second = named(&lock, seated(1, 0), "second");

  until("the second waiter's reason", || matches!(reasons(&lock).get(1), Some((_, Some(_)))));
  assert_eq!(
    reasons(&lock),
    [
      ("first".to_owned(), Some(WaitReason::Full)),
      ("second".to_owned(), Some(WaitReason::Behind))
    ]
  );

  drop(holder);
  drop(first.join().unwrap());
  drop(second.join().unwrap());
}

// The name of the ticket marked short of memory, and the mark.
fn short_mark(lock: &Path) -> Option<(PathBuf, String)> {
  std::fs::read_dir(format!("{}.queue", lock.display()))
    .ok()?
    .flatten()
    .find_map(|entry| {
      let words = std::fs::read_to_string(entry.path()).ok()?;
      let mark = words.lines().find(|line| line.starts_with("blocked "))?;

      Some((entry.path(), mark.to_owned()))
    })
}

// "the ticket is written again where the kind of its reason changes", keeping its place and the moment it was
// first short
#[test]
fn a_reason_written_again_keeps_the_ticket_s_place_and_the_moment_it_was_first_short() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let holder = take_turn(&ask(&lock, seated(2, 0)));
  let large = named(&lock, seated(2, 1 << 30), "large");
  let memory = |lock: &Path| match reasons(lock).first() {
    Some((
      _,
      Some(WaitReason::Memory {
        needed, available, ..
      }),
    )) => needed > available,
    _ => false,
  };

  until("the memory reason", || memory(&lock));

  let first_short = short_mark(&lock).expect("it is marked short");
  let other = take_turn(&ask(&lock, seated(2, 0)));

  until("every seat held", || {
    matches!(reasons(&lock).first(), Some((_, Some(WaitReason::Full))))
  });
  drop(other);
  until("the memory reason again", || memory(&lock));
  assert_eq!(short_mark(&lock), Some(first_short));

  drop(holder);
  drop(large.join().unwrap());
}

#[test]
fn a_line_stalled_for_memory_is_told_with_what_holds_it_unless_a_waiter_started() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let events = dir.path().join("events");
  let mark = dir.path().join(HELD_DIR).join("since");
  let hook = format!("sh -c 'cat >> {0}; echo >> {0}'", events.display());
  let asked = |command: &'static str, free: u64| {
    let (lock, mut env) = (lock.clone(), seated(2, free));

    env.insert(EVENT_HOOK_VARIABLE.to_owned(), hook.clone());
    move || {
      take_turn(&TurnAsk {
        command: command.to_owned(),
        ..ask(&lock, env)
      })
    }
  };
  let stalled_long = || {
    let span = LANES.memory_gate.held_tell_seconds as i64 * 1000;

    std::fs::create_dir_all(mark.parent().unwrap()).unwrap();
    std::fs::write(&mark, (now_ms() - span - 1000).to_string()).unwrap();
  };
  let told = || std::fs::read_to_string(&events).unwrap_or_default();

  stalled_long();

  let holder = asked("holder", 1)();

  assert!(holder.had() && !mark.exists(), "a waiter that starts ends the stall");

  let first = std::thread::spawn(asked("first", 1_000_000));

  until("the stall's mark", || mark.exists());
  a_while();
  assert_eq!(told(), "");

  stalled_long();
  until("the stall to be told", || told().ends_with('\n'));
  a_while();

  let said = told();
  let event: serde_json::Value = serde_json::from_str(said.trim()).expect("told once");
  let largest = event["detail"]["groups"][0]["unit"].as_str().unwrap();

  assert_eq!(event["event"], HELD_EVENT);
  assert_eq!(event["detail"]["waiting"], 1);
  assert!(event["summary"].as_str().unwrap().contains(largest), "{said}");

  drop(holder);
  assert!(first.join().unwrap().had());
}

#[test]
fn a_short_command_s_start_and_move_leave_a_stall_standing() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let mut env = machine(&lock, 2);
  let checkout = repository(dir.path());
  let mark = dir.path().join(HELD_DIR).join("since");

  env.insert(OVERRUN_VARIABLE.to_owned(), "0".to_owned());
  kept(&env, &checkout, "quick", 1, None);
  std::fs::create_dir_all(mark.parent().unwrap()).unwrap();
  std::fs::write(&mark, now_ms().to_string()).unwrap();

  let turn = take_turn(&of_command(&lock, env.clone(), &checkout, "quick"));

  until("it to move", || read_queue(&over_lock_path(&env)).holders.len() == 1);
  assert!(turn.had() && mark.exists());
}

// The data root's lane settings at `dir` written as `text`, whole in one step.
fn lane_settings(dir: &Path, text: &str) {
  std::fs::create_dir_all(dir.join("env")).unwrap();
  std::fs::write(dir.join("env/lanes.toml.new"), text).unwrap();
  std::fs::rename(dir.join("env/lanes.toml.new"), dir.join("env/lanes.toml")).unwrap();
}

// The variables of the machine's own lines at `lock`, the wide lane's seats named by the lane settings alone.
fn by_settings(lock: &Path) -> Env {
  let mut env = machine(lock, 1);

  env.remove(SEATS_VARIABLE);
  env
}

// "a seat held past that number counts against it": lowered to one seat with only the third held, the next
// run, one at the front with the deployment's seat held among them, starts once the third lets go
#[test]
fn a_seat_held_past_a_lowered_number_keeps_the_next_run_waiting() {
  for front in [false, true] {
    let dir = tempfile::tempdir().unwrap();
    let lock = lock_in(dir.path());
    let seats = seat_paths(&lock, 3);
    let deployment = front_seat_path(&lock);
    let [first, second, third] =
      ["first", "second", "third"].map(|name| take_seats(&seats, 1.0, seat_wait(name, None)).unwrap());

    drop((first, second));

    let _deploying = try_flock(&deployment).expect("the deployment's seat is free");
    let next = std::thread::spawn(move || {
      let mut wait_on = |_: Option<&str>| -> Option<i64> { Some(now_ms() + 10) };
      let wait = seat_wait("next", Some(&mut wait_on));

      take_seats(
        &seats,
        0.01,
        SeatWait {
          seats: Some(&|| 1),
          deployment_seat: Some(&deployment),
          front,
          ..wait
        },
      )
      .and_then(|held| held.ordinal())
    });

    a_while();
    assert!(!next.is_finished(), "one seat of one is held, though not the first");

    drop(third);

    assert_eq!(next.join().unwrap(), Some(0));
  }
}

#[test]
fn a_raised_number_lets_the_waiting_runs_in_at_once_in_the_order_asked() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  lane_settings(dir.path(), "seats = 1\n");

  let first = take_turn(&ask(&lock, by_settings(&lock)));
  let second = named(&lock, by_settings(&lock), "second");

  until("the second's ticket", || queue_tickets(&lock).len() == 2);

  let third = named(&lock, by_settings(&lock), "third");

  until("the third's ticket", || queue_tickets(&lock).len() == 3);
  lane_settings(dir.path(), "seats = 3\n");
  until("both waiters", || second.is_finished() && third.is_finished());

  let (second, third) = (second.join().unwrap(), third.join().unwrap());
  let holders: Vec<String> = read_queue(&lock).holders.into_iter().map(|one| one.command).collect();

  assert_eq!(holders, ["a check", "second", "third"]);
  assert_eq!((second.width(24), third.width(24)), (8, 8));
  drop(first);
}

#[test]
fn a_lowered_number_leaves_the_running_runs_and_holds_the_waiting_one_to_it() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = by_settings(&lock);
  let turn = |env: Env| take_lane_turn(&of_command(&lock, env, "/checkout", "a check"));

  lane_settings(dir.path(), "seats = 3\n");

  let [first, second, third] = [(); 3].map(|()| turn(env.clone()));
  let waiter = command_aside(&lock, &env, "/checkout", "a later check");

  until("the waiter's ticket", || queue_tickets(&lock).len() == 4);
  lane_settings(dir.path(), "seats = 1\n");
  a_while();
  assert_eq!(read_queue(&lock).holders.len(), 3, "every run started goes on");

  drop((first, second));
  a_while();
  assert!(!waiter.is_finished(), "the third seat's run is the one the lane has");

  let (_, pid) = third.held_variable().unwrap();
  let mut under = env.clone();

  under.insert(HELD_VARIABLE.to_owned(), pid);

  let child = command_aside(&lock, &under, "/checkout", "its command");

  until("the command under the third seat", || child.is_finished());
  assert!(matches!(child.join().unwrap(), TestbedTurn::Inside { .. }));

  drop(third);

  assert_eq!(waiter.join().unwrap().width(24), 24);
}

#[test]
fn settings_that_stop_reading_keep_a_waiter_waiting_on_the_numbers_last_read() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  lane_settings(dir.path(), "seats = 1\n");

  let first = take_turn(&ask(&lock, by_settings(&lock)));
  let second = aside(&lock, by_settings(&lock));

  until("the waiter's ticket", || queue_tickets(&lock).len() == 2);
  lane_settings(dir.path(), "seats = \n");
  a_while();
  assert!(!second.is_finished(), "the policy's seats are not taken up");

  lane_settings(dir.path(), "seats = 2\n");

  assert!(second.join().unwrap().had());
  drop(first);
}

#[test]
fn a_run_waiting_off_this_machine_stands_in_its_lane_s_line_with_its_reasons_and_holds_no_seat() {
  let dir = tempfile::tempdir().unwrap();
  let lock = lock_in(dir.path());
  let env = Env::from([("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned())]);
  let mut ended = std::process::Command::new("true").spawn().unwrap();
  let gone = i64::from(ended.id());

  ended.wait().unwrap();
  stand_ticket(&away_lock_path(&env, Lane::Wide), 1, 1, gone, "a run of a process now gone");

  let waiting = AwayWait::stand(&env, Lane::Wide, "/checkout", "a check", now_ms());

  waiting.note("machine-2", PlaceReason::Unreached);
  waiting.note("machine-3", PlaceReason::Full);
  waiting.note("machine-2", PlaceReason::Loaded);

  let line = read_lane(&env, Lane::Wide);
  let kept = |place: &str, why| PlaceWait {
    place: place.to_owned(),
    why,
  };

  assert_eq!(line.holders, []);
  assert_eq!(line.waiting.len(), 1, "{:?}", line.waiting);
  assert_eq!(line.waiting[0].command, "a check");
  assert_eq!(
    line.waiting[0].places,
    [kept("machine-2", PlaceReason::Loaded), kept("machine-3", PlaceReason::Full)]
  );
  assert_eq!(lane_seats_held(&lock), 0);
  assert_eq!(read_queue(&lock).waiting, [], "it stands in no line of this machine's seats");

  drop(waiting);
  assert_eq!(read_lane(&env, Lane::Wide).waiting, []);
}
