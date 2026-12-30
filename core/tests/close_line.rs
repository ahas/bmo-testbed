//! The repository's close line (docs/testbed.md, 「The close line」), and the testbed's next place its
//! closes stand in (「Next after the front」). The first test stands in for several harnesses at once:
//! this test binary runs itself again as each close and each job running heavy commands by hand, all on one
//! testbed lock of one seat and one close line of the test's own. Who went before whom is read from what the
//! stand-ins write while they hold a turn, never from a clock.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use bmo_testbed_core::close_line::{
  CloseLine, CloseLineAsk, CloseStand, LineOf, WideStretch, close_line_checkouts, read_close_line,
  take_close_line,
};
use bmo_testbed_core::close_order::Why;
use bmo_testbed_core::policy::close_line::CLOSE_LINE;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::process::own_process_mark;
use bmo_testbed_core::queue::{now_ms, queue_tickets};
use bmo_testbed_core::turn::{
  Env, FRONT_VARIABLE, Lane, NEXT_VARIABLE, SEAT_FREE_VARIABLE, SEATS_VARIABLE, TurnAsk, read_queue,
  take_lane_turn, take_turn,
};
use serde_json::{Value, json};

use crate::stand::until;

const ROLE: &str = "BMO_CLOSE_LINE_ROLE";
const SETTING: &str = "BMO_CLOSE_LINE_SETTING";
const POLL: Duration = Duration::from_millis(10);

fn quiet(_: &str) {}

fn sleep_ms(ms: u64) {
  std::thread::sleep(Duration::from_millis(ms));
}

// A process a test started, taken down with the test however it ends.
struct Reaped(Option<Child>);

impl Drop for Reaped {
  fn drop(&mut self) {
    if let Some(child) = &mut self.0 {
      let _ = child.kill();
      let _ = child.wait();
    }
  }
}

// A stand-in's environment: `more`, with the data root the folder the test's line stands in, a lane of one seat,
// so every turn waits for the one before it, and the memory gate off, so the order asked alone settles who runs,
// whatever memory the machine has.
fn rooted<const N: usize>(setting: &Value, more: [(String, String); N]) -> Env {
  let line = PathBuf::from(setting["line"].as_str().unwrap());
  let mut env = Env::from(more);

  env.insert("BMO_DATA_DIR".to_owned(), line.parent().unwrap().to_string_lossy().into_owned());
  env.insert(SEATS_VARIABLE.to_owned(), "1".to_owned());
  env.insert(SEAT_FREE_VARIABLE.to_owned(), "0".to_owned());
  env
}

fn line_at(lock: PathBuf, checkout: &str) -> Vec<LineOf> {
  vec![LineOf {
    lock,
    repository: "shop".to_owned(),
    checkout: checkout.to_owned(),
  }]
}

// One close: it stands in the line, reads main, holds the wide lane through each part of its check standing
// next, reads main again and moves it one on, and prints what it read as one line. While it holds the line it
// adds its name to the order file and keeps a marker no other close may find.
fn close(setting: &Value) -> Value {
  let turn = take_close_line(&CloseLineAsk {
    lines: line_at(PathBuf::from(setting["line"].as_str().unwrap()), ""),
    env: rooted(setting, []),
    say: &quiet,
    notice_seconds: None,
    poll: Some(POLL),
    watch: false,
  })
  .expect("a close whose harness lives is had its turn");
  let marker = PathBuf::from(setting["marker"].as_str().unwrap());

  std::fs::File::create_new(&marker).expect("no other close holds the line");

  let mut order = std::fs::OpenOptions::new()
    .append(true)
    .create(true)
    .open(setting["order"].as_str().unwrap())
    .unwrap();

  writeln!(order, "{}", setting["name"].as_str().unwrap()).unwrap();

  let main = PathBuf::from(setting["main"].as_str().unwrap());
  let read_main = || std::fs::read_to_string(&main).unwrap().trim().parse::<i64>().unwrap();
  let base = read_main();
  let next = rooted(
    setting,
    [
      ("BMO_TESTBED_LOCK".to_owned(), setting["testbed"].as_str().unwrap().to_owned()),
      (NEXT_VARIABLE.to_owned(), "1".to_owned()),
    ],
  );
  let mut stretch = WideStretch::new(next, String::new(), &quiet);

  for step in setting["steps"].as_array().unwrap() {
    assert!(stretch.ready());
    sleep_ms(step["holdMs"].as_u64().unwrap());
    stretch.release();
    sleep_ms(step["gapMs"].as_u64().unwrap());
  }

  let before = read_main();

  std::fs::write(&main, (before + 1).to_string()).unwrap();
  std::fs::remove_file(&marker).unwrap();
  drop(turn);
  json!({ "base": base, "before": before })
}

// One job running heavy commands by hand: ordinary turns one after another until the stop file stands, each
// kept until a close stands next behind it or the stop file does. It answers with every ticket it saw standing
// next as it let go.
fn hand(setting: &Value) -> Value {
  let stop = PathBuf::from(setting["stop"].as_str().unwrap());
  let testbed = PathBuf::from(setting["testbed"].as_str().unwrap());
  let env = rooted(
    setting,
    [("BMO_TESTBED_LOCK".to_owned(), setting["testbed"].as_str().unwrap().to_owned())],
  );
  let mut seen = Vec::new();

  while !stop.exists() {
    let held = take_lane_turn(&TurnAsk {
      command: format!("{} by hand", setting["name"].as_str().unwrap()),
      invocation: None,
      lane: Lane::Wide,
      say: &quiet,
      path: None,
      env: env.clone(),
      checkout: String::new(),
      poll: Some(POLL),
      notice_seconds: None,
    });

    if held.held_variable().is_none() {
      continue;
    }

    until("a close standing next or the word to stop", || {
      let waiting: Vec<String> = queue_tickets(&testbed)
        .into_iter()
        .filter(|ticket| ticket.next && !ticket.seated)
        .map(|ticket| ticket.name)
        .collect();
      let done = !waiting.is_empty() || stop.exists();

      seen.extend(waiting);
      done
    });
    drop(held);
  }

  json!({ "seen": seen })
}

// The stand-in a run of this binary plays where the test that started it names a role, its answer on a line
// of its own; every other run passes over it.
#[test]
fn close_line_stand_in() {
  let (Ok(role), Ok(setting)) = (std::env::var(ROLE), std::env::var(SETTING)) else {
    return;
  };
  let setting: Value = serde_json::from_str(&setting).unwrap();
  let said = if role == "close" { close(&setting) } else { hand(&setting) };

  println!("stand-in: {said}");
}

fn start(role: &str, setting: &Value) -> Reaped {
  let child = Command::new(std::env::current_exe().unwrap())
    .args(["--exact", "close_line::close_line_stand_in", "--nocapture", "--test-threads", "1"])
    .env(ROLE, role)
    .env(SETTING, setting.to_string())
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();

  Reaped(Some(child))
}

fn answer(mut stand_in: Reaped) -> Value {
  let done = stand_in.0.take().unwrap().wait_with_output().unwrap();

  assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));

  let text = String::from_utf8_lossy(&done.stdout).into_owned();
  // The test runner writes its own word on the same line ahead of the answer.
  let line = text
    .lines()
    .find_map(|line| line.find("stand-in: ").map(|at| &line[at + "stand-in: ".len()..]))
    .expect("the stand-in answered");

  serde_json::from_str(line).unwrap()
}

// "takes five closes at once in the order they asked, each on the main the one before it landed, each
// step behind one command at most": five harnesses closing at once beside two harnesses running heavy commands by
// hand, where no close may lose its place in the line to the runs by hand.
#[test]
fn takes_five_closes_at_once_in_the_order_they_asked() {
  let dir = tempfile::tempdir().unwrap();
  let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
  let shared = json!({ "line": at("close.lock"), "testbed": at("testbed.lock"), "main": at("main"), "stop": at("stop"), "order": at("order"), "marker": at("in-line") });
  let with = |more: Value| {
    let mut setting = shared.clone();

    setting.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    setting
  };
  // The two parts of a close's check, with the lane let go between them.
  let steps = json!([{ "holdMs": 40, "gapMs": 20 }, { "holdMs": 80, "gapMs": 0 }]);
  let names = ["w2", "w4", "w5", "w6", "w7"];

  std::fs::write(at("main"), "0").unwrap();

  let hands: Vec<Reaped> = ["w5", "w7"]
    .map(|name| start("hand", &with(json!({ "name": name }))))
    .into_iter()
    .collect();
  let testbed = PathBuf::from(at("testbed.lock"));

  until("a command by hand in the lane's seat", || {
    queue_tickets(&testbed).iter().any(|one| one.seated)
  });

  let line = PathBuf::from(at("close.lock"));
  let mut closes: Vec<Reaped> = Vec::new();

  // Each close stands in the line before the next is started, so the order they asked is the order here.
  for name in names {
    closes.push(start("close", &with(json!({ "name": name, "steps": steps }))));
    until("the close just started to stand in the line", || {
      standing(&line, &mut closes) >= closes.len()
    });
  }

  let closed: Vec<Value> = closes.into_iter().map(answer).collect();

  std::fs::write(at("stop"), "").unwrap();

  let seen: Vec<String> = hands
    .into_iter()
    .flat_map(|hand| answer(hand)["seen"].as_array().unwrap().clone())
    .map(|name| name.as_str().unwrap().to_owned())
    .collect();

  assert_eq!(std::fs::read_to_string(at("order")).unwrap().lines().collect::<Vec<_>>(), names);

  // Main never moved under a close, so none checked again: each landed on what the one before it landed.
  for (at, one) in closed.iter().enumerate() {
    assert_eq!((one["base"].as_i64(), one["before"].as_i64()), (Some(at as i64), Some(at as i64)));
  }

  // The hand runs went on beside, and each step of a close waited for at most the one command holding the lane:
  // no ticket standing next was still waiting when a second command by hand let go.
  assert!(!seen.is_empty());
  assert_eq!(seen.iter().collect::<HashSet<_>>().len(), seen.len(), "{seen:?}");
}

// How many of the closes stand in the line or have already ended. The ended are counted first, so none that
// leaves the line meanwhile is counted twice.
fn standing(line: &Path, closes: &mut [Reaped]) -> usize {
  let ended = closes
    .iter_mut()
    .filter_map(|close| close.0.as_mut().and_then(|child| child.try_wait().ok().flatten()))
    .count();

  queue_tickets(line).len() + ended
}

// "holds the wide lane through a part of the check, and lets a deployment still waiting at the front, its own
// seat held by another deployment, in before the next": in a lane of one seat
#[test]
fn holds_the_wide_lane_and_lets_a_deployment_at_the_front_in_before_the_next() {
  let dir = tempfile::tempdir().unwrap();
  let lock = dir.path().join("testbed.lock");
  let env = Env::from([
    ("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned()),
    (SEATS_VARIABLE.to_owned(), "1".to_owned()),
    (SEAT_FREE_VARIABLE.to_owned(), "0".to_owned()),
    (NEXT_VARIABLE.to_owned(), "1".to_owned()),
    ("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned()),
  ]);
  let said = std::sync::Mutex::new(Vec::<String>::new());
  let keep = |line: &str| said.lock().unwrap().push(line.to_owned());
  let mut stretch = WideStretch::new(env, String::new(), &keep).on(lock.clone(), POLL);

  assert!(stretch.ready());

  let holder = read_queue(&lock).holder().cloned().unwrap();

  assert_eq!((holder.command.as_str(), holder.next), (CLOSE_LINE.stretch.command.as_str(), true));

  let order = std::sync::Mutex::new(Vec::<&str>::new());
  let front = Env::from([
    ("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned()),
    (SEATS_VARIABLE.to_owned(), "1".to_owned()),
    (FRONT_VARIABLE.to_owned(), "1".to_owned()),
    ("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned()),
  ]);
  let in_its_seat = take_turn(&TurnAsk {
    command: "another deployment's check".to_owned(),
    invocation: None,
    lane: Lane::Wide,
    say: &quiet,
    path: Some(lock.clone()),
    env: front.clone(),
    checkout: String::new(),
    poll: Some(POLL),
    notice_seconds: None,
  });

  assert!(in_its_seat.had());

  std::thread::scope(|scope| {
    // Owned here, so a failure lets both go before the scope waits for the deployment.
    let mut stretch = stretch;
    let in_its_seat = in_its_seat;
    let deployment = scope.spawn(|| {
      let turn = take_turn(&TurnAsk {
        command: "the deployment's check".to_owned(),
        invocation: None,
        lane: Lane::Wide,
        say: &quiet,
        path: Some(lock.clone()),
        env: front.clone(),
        checkout: String::new(),
        poll: Some(POLL),
        notice_seconds: None,
      });

      order.lock().unwrap().push("deployment");
      sleep_ms(30);
      drop(turn);
    });

    until("the deployment to stand at the front", || {
      queue_tickets(&lock).iter().any(|one| one.front && !one.seated)
    });
    assert!(stretch.ready());
    order.lock().unwrap().push("close");
    deployment.join().unwrap();
    stretch.release();
    drop(in_its_seat);
  });

  assert_eq!(*order.lock().unwrap(), ["deployment", "close"]);
  assert!(said.lock().unwrap().contains(&CLOSE_LINE.stretch.front_first));

  assert_eq!(read_queue(&lock).holder(), None);
  assert!(queue_tickets(&lock).is_empty());
}

// "leaves the line once its harness is gone, saying where it stood while it waited"
#[test]
fn leaves_the_line_once_its_harness_is_gone() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("close.lock");
  let holder = take_close_line(&CloseLineAsk {
    lines: line_at(path.clone(), "/checkout"),
    env: Env::from([("BMO_TESTBED_SCOPE".to_owned(), "place-4".to_owned())]),
    say: &quiet,
    notice_seconds: None,
    poll: Some(POLL),
    watch: false,
  })
  .unwrap();
  let job = Command::new("sleep").arg("600").stdin(Stdio::null()).spawn().unwrap();
  let harness_pid = job.id().to_string();
  let job = Reaped(Some(job));
  let lines = std::sync::Mutex::new(Vec::<String>::new());
  let keep = |line: &str| lines.lock().unwrap().push(line.to_owned());
  let held_by =
    fill_marks(&CLOSE_LINE.line.blocked, &[("who", "place-4 · /checkout"), ("why", Why::Held.words())]);

  std::thread::scope(|scope| {
    // Owned here, so a failure ends the harness before the scope waits for the close standing on it.
    let job = job;
    let waiting = scope.spawn(|| {
      take_close_line(&CloseLineAsk {
        lines: line_at(path.clone(), ""),
        env: Env::from([("CLAUDE_PID".to_owned(), harness_pid.clone())]),
        say: &keep,
        notice_seconds: Some(0.05),
        poll: Some(POLL),
        watch: false,
      })
      .is_none()
    });

    until("the waiting close to say where it stands twice", || lines.lock().unwrap().len() >= 2);
    assert!(lines.lock().unwrap()[0].ends_with(&held_by));
    drop(job);

    assert!(waiting.join().unwrap());
  });

  assert_eq!(queue_tickets(&path).len(), 1);
  drop(holder);
  assert_eq!(read_close_line(&path), CloseLine::default());
}

// The lines of one close, each a repository's lock under `dir`, its checkout named after the close.
fn lines(dir: &Path, close: &str, repositories: &[&str]) -> Vec<LineOf> {
  repositories
    .iter()
    .map(|repository| LineOf {
      lock: dir.join(format!("{repository}.lock")),
      repository: (*repository).to_owned(),
      checkout: format!("{close}/{repository}"),
    })
    .collect()
}

fn order_in(line: &Path) -> Vec<String> {
  read_close_line(line).checking.into_iter().map(|entry| entry.checkout).collect()
}

// "a close standing in a line is found by the prune", a checking one among them, before any lock was taken.
#[test]
fn a_checking_close_is_among_the_close_line_checkouts() {
  let data = tempfile::tempdir().unwrap();
  let locks = data.path().join("locks");

  std::fs::create_dir(&locks).unwrap();

  let _stand = CloseStand::stand(&lines(&locks, "first", &["shop"]), &Env::new(), Some(false));

  assert_eq!(close_line_checkouts(data.path()), ["first/shop"]);
}

// "A close stands in the lines of all its repositories at once": closes sharing repositories, standing at the
// same moment, are in one order in every line they share.
#[test]
fn closes_standing_at_once_are_in_one_order_in_every_line() {
  for _ in 0..20 {
    let dir = tempfile::tempdir().unwrap();
    let barrier = std::sync::Barrier::new(2);
    let stand = |close: &str, repositories: &[&str]| {
      let lines = lines(dir.path(), close, repositories);

      barrier.wait();
      CloseStand::stand(&lines, &Env::new(), Some(false))
    };
    let _stands = std::thread::scope(|scope| {
      let first = scope.spawn(|| stand("first", &["shop", "ledger"]));
      let second = scope.spawn(|| stand("second", &["ledger", "shop"]));

      (first.join().unwrap(), second.join().unwrap())
    });
    let closes = |repository: &str| -> Vec<String> {
      order_in(&dir.path().join(format!("{repository}.lock")))
        .iter()
        .map(|checkout| checkout.split('/').next().unwrap().to_owned())
        .collect()
    };

    assert_eq!(closes("shop"), closes("ledger"));
  }
}

// "Each stands on the commit of the close just ahead of it": nothing is said until that close has a commit; one
// that gives up leaves the commit before it, and one that lands leaves the remote's main.
#[test]
fn a_close_stands_on_the_commit_just_ahead_of_it() {
  let dir = tempfile::tempdir().unwrap();
  let stand =
    |close: &str| CloseStand::stand(&lines(dir.path(), close, &["shop"]), &Env::new(), Some(false));
  let mut first = stand("first");
  let mut second = stand("second");
  let mut third = stand("third");
  let onto = |close: &mut CloseStand| close.onto(0).map(|onto| (onto.commit, onto.from));

  assert_eq!(onto(&mut first), Some((None, None)));
  assert_eq!(onto(&mut third), None);

  first.stands(0, "a".to_owned());
  second.stands(0, "b".to_owned());

  let on = |commit: &str, from: &str| Some((Some(commit.to_owned()), Some(format!("{from}/shop"))));

  assert_eq!(onto(&mut third), on("b", "second"));
  drop(second);
  assert_eq!(onto(&mut third), on("a", "first"));

  first.checked();
  assert!(first.try_hold());
  drop(first);
  assert_eq!(onto(&mut third), Some((None, None)));
}

// "an entry that carries the machine's mark for its process is nobody's once a later process holds the
// number"
#[test]
fn a_close_line_record_of_a_number_taken_up_by_a_later_process_is_taken_away() {
  let dir = tempfile::tempdir().unwrap();
  let line = dir.path().join("close.lock");
  let record = dir.path().join("close.lock.holder");
  let me = i64::from(std::process::id());
  let gone =
    json!({ "checkout": "/checkout", "asked": now_ms(), "pid": me, "process_start": "another boot 1" });

  std::fs::write(&record, gone.to_string()).unwrap();

  assert_eq!(read_close_line(&line), CloseLine::default());
  assert!(!record.exists(), "the line's record of a process that has gone is taken away");

  // The same number with the mark of the close standing behind it is the line's holder.
  let held =
    json!({ "checkout": "/checkout", "asked": now_ms(), "pid": me, "process_start": own_process_mark() });

  std::fs::write(&record, held.to_string()).unwrap();

  assert_eq!(read_close_line(&line).holder.map(|holder| holder.pid), Some(me));
  assert!(record.exists());
}

// A stand whose check passed over a commit in every one of its lines.
fn passed_check(dir: &Path, close: &str, repositories: &[&str]) -> CloseStand {
  let mut stand = CloseStand::stand(&lines(dir, close, repositories), &Env::new(), Some(false));

  for at in 0..repositories.len() {
    stand.onto(at);
    stand.stands(at, close.to_owned());
  }
  stand.checked();
  stand
}

#[test]
fn a_close_of_many_repositories_is_passed_only_as_often_as_the_line_allows() {
  let dir = tempfile::tempdir().unwrap();
  let mut many =
    CloseStand::stand(&lines(dir.path(), "many", &["shop", "ledger"]), &Env::new(), Some(false));

  for at in 0..CLOSE_LINE.numbers.pass_limit {
    let mut one = passed_check(dir.path(), &format!("one{at}"), &["shop"]);

    assert!(one.try_hold(), "the close {at} passes the one still checking");
  }

  let mut late = passed_check(dir.path(), "late", &["shop"]);

  assert!(!late.try_hold());

  many.stands(0, "a".to_owned());
  many.stands(1, "b".to_owned());
  many.checked();
  assert!(many.try_hold());
  drop(many);
  assert!(late.try_hold());
}

#[test]
fn a_pass_is_marked_through_a_reword_and_told_once_the_passer_has_left() {
  let dir = tempfile::tempdir().unwrap();
  let mut many =
    CloseStand::stand(&lines(dir.path(), "many", &["shop", "ledger"]), &Env::new(), Some(false));
  let mut one = passed_check(dir.path(), "one", &["shop"]);

  assert!(one.try_hold());
  many.stands(0, "a".to_owned());
  many.stands(1, "b".to_owned());

  for repository in ["shop", "ledger"] {
    let ticket = &queue_tickets(&dir.path().join(format!("{repository}.lock")))[0];

    assert_eq!(ticket.passed.len(), 1, "{repository}");
  }
  assert_eq!(many.onto(0).map(|onto| onto.passed), Some(0));
  drop(one);
  assert_eq!(many.onto(0).map(|onto| onto.passed), Some(1));
}

#[test]
fn a_passed_close_names_the_passer_holding_its_line() {
  let dir = tempfile::tempdir().unwrap();
  let mut many =
    CloseStand::stand(&lines(dir.path(), "many", &["shop", "ledger"]), &Env::new(), Some(false));
  let mut one = passed_check(dir.path(), "one", &["shop"]);

  assert!(one.try_hold());
  many.stands(0, "a".to_owned());
  many.stands(1, "b".to_owned());
  many.checked();
  assert!(!many.try_hold());

  let blocked = many.blocked().expect("the holder is named");

  assert_eq!((blocked.why, blocked.entry.checkout.as_str()), (Why::Held, "one/shop"));
  assert_eq!(blocked.repositories, ["shop"]);
}
