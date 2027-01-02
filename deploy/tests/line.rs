//! The deployment line's first and cancel marks (docs/deploy.md, 「The deployment line」): a deployment marked
//! first goes ahead of every one waiting, never ahead of the one holding the line, those marked first in the order
//! they were marked; a waiting one is raised to first, or cancelled, by its unit; and every first mark names who
//! made it and why where the line's tickets are listed.

use crate::stand::PATIENCE;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::{LockWait, now_ms, take_lock};
use bmo_testbed_deploy::line::{
  CANCEL_MARKS, CancelMark, DeployLine, DeployTicket, FIRST_MARKS, FirstMark, MarkAsk, RootTurn, Standing,
  WaitsFor, cancel_left, cancel_taken, cancel_waiting, mark_passed, passed_by, passed_taken, raise_first,
  served, standing, status_lines, waiting_ticket, waiting_tickets,
};

// A line under the folder given, looking and saying where it stands every few milliseconds.
fn line_in(dir: &Path) -> DeployLine {
  DeployLine {
    lock: dir.join("locks/deploy-line.lock"),
    bound: Duration::from_secs(3600),
    say_every: Duration::from_millis(5),
    poll: Some(Duration::from_millis(5)),
    seats: 1,
    own_seat: true,
  }
}

// The ticket of a deployment named `name`, in the unit of its name, marked first where a mark is given.
fn ticket(name: &str, first: Option<FirstMark>) -> DeployTicket {
  DeployTicket {
    first,
    ..DeployTicket::asked("app", name, Some(&format!("bmo-deploy-{name}")))
  }
}

// The words of each ticket, in the order given.
fn words(tickets: &[DeployTicket]) -> Vec<&str> {
  tickets.iter().map(|ticket| ticket.commit.as_deref().unwrap_or_default()).collect()
}

// A deployment standing in the line on a thread of the scope: each line it says sent on the channel returned,
// and its name sent on `taken` once its turn comes, the line let go at once.
fn waiter<'scope>(
  scope: &'scope std::thread::Scope<'scope, '_>,
  line: &'scope DeployLine,
  ticket: DeployTicket,
  taken: Sender<String>,
) -> Receiver<String> {
  let (told, heard) = channel();

  scope.spawn(move || {
    let say = |said: &str| {
      let _ = told.send(said.to_owned());
    };
    let held = line.take(&ticket, &say);

    let _ = taken.send(ticket.commit.clone().unwrap_or_default());
    drop(held);
  });
  heard
}

// Until the waiter says a line holding the fixed words of the policy line given, or `PATIENCE` has passed.
fn until_said(heard: &Receiver<String>, line: &str) {
  let words = line.split('{').next().unwrap_or_default();
  let given_up = Instant::now() + PATIENCE;
  let found =
    std::iter::from_fn(|| heard.recv_timeout(given_up.saturating_duration_since(Instant::now())).ok())
      .any(|said| said.contains(words));

  assert!(found, "the waiter said {words:?}");
}

// Until the waiter says one line holding every one of the parts given, or `PATIENCE` has passed.
fn until_said_all(heard: &Receiver<String>, parts: &[&str]) {
  let given_up = Instant::now() + PATIENCE;
  let found =
    std::iter::from_fn(|| heard.recv_timeout(given_up.saturating_duration_since(Instant::now())).ok())
      .any(|said| parts.iter().all(|part| said.contains(part)));

  assert!(found, "the waiter said {parts:?} on one line");
}

// A raise of the waiting deployment named, marked at the moment given, which the line takes.
fn raise_at(line: &DeployLine, name: &str, why: &str, at: i64) {
  let raised = raise_first(&MarkAsk {
    line: &line.lock,
    unit: &format!("bmo-deploy-{name}"),
    mark: FirstMark {
      by: "chat".to_owned(),
      why: why.to_owned(),
      at,
    },
    running: &|_| true,
    recorded: &|_| Ok(false),
  });

  assert!(raised.is_ok(), "{raised:?}");
}

// The line as it stands once it holds what `holds` asks for, looked at every few milliseconds: a waiter moves
// its own ticket just after it says so.
fn standing_until(lock: &Path, holds: impl Fn(&Standing) -> bool) -> Standing {
  let given_up = Instant::now() + PATIENCE;

  loop {
    let now = standing(lock);

    if holds(&now) {
      return now;
    }

    assert!(Instant::now() < given_up, "waited in vain for the line to stand as asked");
    std::thread::sleep(Duration::from_millis(5));
  }
}

// The names the deployments' turns came in, as many as asked.
fn turns(taken: &Receiver<String>, count: usize) -> Vec<String> {
  (0..count)
    .map(|_| taken.recv_timeout(PATIENCE).expect("a deployment takes its turn"))
    .collect()
}

// "goes ahead of every deployment waiting in the line, never ahead of the one holding it"; "Deployments
// marked first stand among themselves in the order they were marked"
#[test]
fn deployments_marked_first_go_ahead_of_those_waiting_in_the_order_marked_and_never_ahead_of_the_holder() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let holder = line.take(&ticket("holder", None), &|_| {}).unwrap();
  let (taken_by, taken) = channel();

  std::thread::scope(|scope| {
    let plain = waiter(scope, &line, ticket("plain", None), taken_by.clone());

    until_said(&plain, &DEPLOY.run.line_waiting);

    let one = waiter(
      scope,
      &line,
      ticket("one", Some(FirstMark::now("ops", "the paint fix"))),
      taken_by.clone(),
    );

    until_said(&one, &DEPLOY.run.line_waiting);

    let two = waiter(
      scope,
      &line,
      ticket("two", Some(FirstMark::now("ops", "the queue fix"))),
      taken_by.clone(),
    );

    until_said(&two, &DEPLOY.run.line_waiting);

    let now = standing(&line.lock);

    assert_eq!(now.holder().and_then(|holder| holder.commit.as_deref()), Some("holder"));
    assert_eq!(words(&now.waiting), ["one", "two", "plain"]);
    assert!(taken.try_recv().is_err(), "nobody takes the line while its holder holds it");

    drop(holder);

    assert_eq!(turns(&taken, 3), ["one", "two", "plain"]);
  });
}

// "A deployment already waiting is raised to first ... moves itself ahead at once, marked first in the order
// of the raise"; "its waiting lines name them, and `status` shows them beside its ticket"
#[test]
fn a_raise_moves_a_waiting_deployment_after_those_marked_before_it_and_its_ticket_names_who_and_why() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let holder = line.take(&ticket("holder", None), &|_| {}).unwrap();
  let (taken_by, taken) = channel();

  std::thread::scope(|scope| {
    let early = waiter(scope, &line, ticket("early", None), taken_by.clone());

    until_said(&early, &DEPLOY.run.line_waiting);

    let late = waiter(scope, &line, ticket("late", None), taken_by.clone());

    until_said(&late, &DEPLOY.run.line_waiting);

    let marked = waiter(
      scope,
      &line,
      ticket("marked", Some(FirstMark::now("ops", "the queue fix"))),
      taken_by.clone(),
    );

    until_said(&marked, &DEPLOY.run.line_waiting);

    let raised = raise_first(&MarkAsk {
      line: &line.lock,
      unit: "bmo-deploy-late",
      mark: FirstMark::now("chat", "the paint fix is urgent"),
      running: &|_| true,
      recorded: &|_| Ok(false),
    });

    assert!(raised.as_ref().is_ok_and(|said| said.contains("bmo-deploy-late")), "{raised:?}");
    until_said(&late, &DEPLOY.run.first_raised);

    let now = standing_until(&line.lock, |now| {
      now
        .waiting
        .iter()
        .any(|ticket| ticket.first.as_ref().is_some_and(|first| first.by == "chat"))
    });
    let listed = status_lines(&line.lock, now_ms()).join("\n");
    let shown = serde_json::to_value(&now).unwrap();

    assert_eq!(words(&now.waiting), ["marked", "late", "early"], "{shown}");
    assert!(
      listed.contains("app late (bmo-deploy-late), first by chat: the paint fix is urgent"),
      "{listed}"
    );
    assert!(listed.contains("holding it: app holder"), "{listed}");
    assert_eq!(shown["waiting"][1]["first"]["by"], "chat");
    assert_eq!(shown["waiting"][1]["first"]["why"], "the paint fix is urgent");
    assert!(shown["waiting"][1]["askedAt"].is_i64(), "{shown}");
    assert!(!dir.path().join("locks").join(FIRST_MARKS).join("bmo-deploy-late.json").exists());

    drop(holder);

    assert_eq!(turns(&taken, 3), ["marked", "late", "early"]);
  });
}

// A line of three seats, as where several machines build: a raise moves a waiting deployment ahead of every
// unmarked one, those raised going in the order raised, and no holder is cut.
#[test]
fn on_a_line_of_several_seats_the_raised_take_the_next_seats_in_the_order_raised() {
  let dir = tempfile::tempdir().unwrap();
  let line = DeployLine {
    seats: 3,
    ..line_in(dir.path())
  };
  let (taken_by, taken) = channel();

  std::thread::scope(|scope| {
    let mut holders: Vec<_> = ["one", "two", "three"]
      .iter()
      .map(|name| line.take(&ticket(name, None), &|_| {}).unwrap())
      .collect();
    let held = words(&standing(&line.lock).holders).join(" ");
    let [early, late, last] = ["early", "late", "last"].map(|name| {
      let heard = waiter(scope, &line, ticket(name, None), taken_by.clone());

      until_said(&heard, &DEPLOY.run.line_waiting);
      heard
    });
    let at = now_ms();

    raise_at(&line, "last", "the paint fix", at);
    raise_at(&line, "late", "the queue fix", at + 1);

    for (heard, ahead, why) in [(&last, "3 ahead", "the paint fix"), (&late, "4 ahead", "the queue fix")] {
      let marks = [("by", "chat"), ("why", why)];

      until_said_all(heard, &[&fill_marks(&DEPLOY.run.first_raised, &marks)]);
      until_said_all(heard, &[ahead, &fill_marks(&DEPLOY.run.line_first, &marks)]);
    }

    until_said_all(&early, &["5 ahead"]);

    let now = standing(&line.lock);
    let listed = status_lines(&line.lock, now_ms()).join("\n");
    let place = |part: &str| listed.find(part).unwrap_or_else(|| panic!("{part} is listed: {listed}"));

    assert_eq!(words(&now.waiting), ["last", "late", "early"]);
    assert_eq!(words(&now.holders).join(" "), held);
    assert!(
      place("app last (bmo-deploy-last), first by chat: the paint fix")
        < place("app late (bmo-deploy-late), first by chat: the queue fix")
    );
    assert!(place("app late (") < place("app early ("), "{listed}");

    for name in ["last", "late"] {
      let mark = dir.path().join("locks").join(FIRST_MARKS).join(format!("bmo-deploy-{name}.json"));

      assert!(!mark.exists(), "{name}'s mark is taken as it is read");
    }

    drop(holders.pop());

    assert_eq!(turns(&taken, 3), ["last", "late", "early"]);
    drop(holders);
  });
}

// "marked first in the order of the raise": a mark read later but made earlier stands ahead.
#[test]
fn a_raise_made_earlier_and_read_later_stands_ahead() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let holder = line.take(&ticket("holder", None), &|_| {}).unwrap();
  let (taken_by, taken) = channel();

  std::thread::scope(|scope| {
    for name in ["early", "late"] {
      until_said(&waiter(scope, &line, ticket(name, None), taken_by.clone()), &DEPLOY.run.line_waiting);
    }

    let at = now_ms();

    raise_at(&line, "early", "the paint fix", at);
    standing_until(&line.lock, |now| now.waiting.iter().any(|ticket| ticket.first.is_some()));
    raise_at(&line, "late", "the queue fix", at - 1);
    standing_until(&line.lock, |now| words(&now.waiting) == ["late", "early"]);

    drop(holder);

    assert_eq!(turns(&taken, 2), ["late", "early"]);
  });
}

// "A raise is refused, with nothing left behind, for a unit that is not a running deployment unit, one the
// testbed's record already holds ..., the one holding the line, and one already marked first"
#[test]
fn a_raise_of_the_holder_of_one_marked_first_or_of_one_not_waiting_is_refused_and_leaves_no_mark() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let holder = line.take(&ticket("holder", None), &|_| {}).unwrap();
  let (taken_by, taken) = channel();
  let said = &DEPLOY.run;

  std::thread::scope(|scope| {
    let marked =
      waiter(scope, &line, ticket("marked", Some(FirstMark::now("ops", "the queue fix"))), taken_by);

    until_said(&marked, &said.line_waiting);

    let running = |unit: &str| unit != "bmo-deploy-gone";
    let recorded = |unit: &str| Ok(unit == "bmo-deploy-past");
    let raise = |unit: &str| {
      raise_first(&MarkAsk {
        line: &line.lock,
        unit,
        mark: FirstMark::now("chat", "the paint fix"),
        running: &running,
        recorded: &recorded,
      })
      .unwrap_err()
    };

    for (unit, refusal) in [
      ("bmo-deploy-holder", &said.raise_holding),
      ("bmo-deploy-marked", &said.raise_already),
      ("bmo-deploy-gone", &said.raise_not_running),
      ("bmo-deploy-past", &said.raise_past),
      ("../bmo-deploy-gone", &said.raise_unit),
    ] {
      assert_eq!(raise(unit), refusal.replace("{unit}", unit));
    }

    let marks = dir.path().join("locks").join(FIRST_MARKS);

    assert!(
      std::fs::read_dir(&marks).map_or(true, |mut left| left.next().is_none()),
      "no mark is left"
    );

    drop(holder);

    assert_eq!(turns(&taken, 1), ["marked"]);
  });
}

// "A ticket a testbed of an earlier revision stood carries its `words` and `pid` alone": a line held under an
// earlier revision's words is listed with that holder, and a deployment marked first still waits for it.
#[test]
fn a_line_held_under_an_earlier_revisions_words_names_that_holder_and_a_first_one_waits_for_it() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let earlier = take_lock(
    &line.lock,
    0.0,
    LockWait {
      holder: "app 0123456789ab (bmo-deploy-1)".to_owned(),
      ..LockWait::default()
    },
  )
  .unwrap();
  let (taken_by, taken) = channel();

  std::thread::scope(|scope| {
    let first =
      waiter(scope, &line, ticket("first", Some(FirstMark::now("ops", "the paint fix"))), taken_by);

    until_said(&first, &DEPLOY.run.line_waiting);

    let now = standing(&line.lock);

    assert_eq!(
      now.holder().map(|holder| holder.words.as_str()),
      Some("app 0123456789ab (bmo-deploy-1)")
    );
    assert_eq!(now.holder().and_then(|holder| holder.repository.as_deref()), None);
    assert_eq!(words(&now.waiting), ["first"]);
    assert!(taken.try_recv().is_err(), "nobody takes the line while the earlier holder holds it");

    drop(earlier);

    assert_eq!(turns(&taken, 1), ["first"]);
  });
}

// "Every ticket's words name the machine's mark for the process standing it": a ticket whose number the
// machine has since given another process is nobody's place in the line, is left out as the line is read,
// and is taken away (docs/testbed.md, 「A holder that dies lets go」).
#[test]
fn a_ticket_whose_number_the_machine_has_taken_up_again_is_taken_out_of_the_line() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let queue = line.lock.with_file_name("deploy-line.lock.queue");
  let name = format!("{}-000001-{}", "0".repeat(15), std::process::id());

  std::fs::create_dir_all(&queue).unwrap();

  // The name carries this test's own number, so a process stands under it; the words name another's mark.
  let words = r#"{"words":"app 0123456789ab","process_start":"another boot of the machine 1"}"#;

  std::fs::write(queue.join(&name), format!("{words}\n")).unwrap();

  let now = standing(&line.lock);

  assert!(now.holders.is_empty(), "the line holds nobody it cannot name a standing process for");
  assert!(now.waiting.is_empty());
  assert!(!queue.join(&name).exists(), "the ticket is taken away as the line is read");
}

// A deploy root's turn under the folder given, named `name`, enrolled beside the line and looked at every few
// milliseconds.
fn root_in(dir: &Path, line: &DeployLine, name: &str) -> RootTurn {
  let turn = RootTurn {
    lock: dir.join(name).join("deploy-run.lock"),
    say_every: Duration::from_millis(5),
    poll: Some(Duration::from_millis(5)),
  };

  line.enrol(&turn.lock);
  turn
}

// A deployment on a thread of the scope, as a deploy run stands: it takes its deploy root's turn, then its turn of
// the line, says its name on `taken` once it holds the line, lets the line go when told, and lets its deploy root's
// turn go when told again, as a run lets the line go after its build and its deploy root's turn at its end.
fn deployment<'scope>(
  scope: &'scope std::thread::Scope<'scope, '_>,
  turn: &'scope RootTurn,
  line: &'scope DeployLine,
  name: &str,
  taken: Sender<String>,
) -> Sender<()> {
  let (tell, told) = channel::<()>();
  let stood = ticket(name, None);

  scope.spawn(move || {
    let root = turn.take(&stood, &|_| {});
    let held = line.take(&stood, &|_| {});

    let _ = taken.send(stood.commit.clone().unwrap_or_default());
    let _ = told.recv();
    drop(held);
    let _ = told.recv();
    drop(root);
  });
  tell
}

// Whether the deployment named stands under a lock, holding it or waiting for it.
fn stands(lock: &Path, name: &str) -> bool {
  let now = standing(lock);

  now
    .holders
    .iter()
    .chain(&now.waiting)
    .any(|ticket| ticket.commit.as_deref() == Some(name))
}

// The names of the deployments the line will serve, those waiting for their deploy root's turn marked `root:`.
fn served_names(lock: &Path) -> Vec<String> {
  served(lock)
    .waiting
    .iter()
    .map(|waiting| {
      let name = waiting.ticket.commit.clone().unwrap_or_default();

      match waiting.waits_for {
        WaitsFor::Line => name,
        WaitsFor::Root => format!("root:{name}"),
      }
    })
    .collect()
}

// What the scene of three deploy roots saw: the order `status` reads before and after the raises, its lines, and
// the order the line was then taken in.
struct Followed {
  unmarked: Vec<String>,
  marked: Vec<String>,
  listed: String,
  taken_in: Vec<String>,
}

// "A deployment lets the line go at the end of its build and its deploy root's turn only at its own end, so the
// line passes to the next one waiting there before that deploy root's next waiting deployment reaches it"; "marked
// first, by `--first` or by a raise not yet read, ahead of every unmarked one"; "The deploy roots are found through
// the line": the order `status` reads is the order the line is then taken in.
// The deployments named are raised first in the order given.
fn followed_line(raised: &[&str]) -> Followed {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let (x, y, z) = (
    root_in(dir.path(), &line, "x"),
    root_in(dir.path(), &line, "y"),
    root_in(dir.path(), &line, "z"),
  );
  let (taken_by, taken) = channel();
  let given_up = Instant::now() + PATIENCE;

  std::thread::scope(|scope| {
    let mut told = std::collections::HashMap::new();

    // x1 holds the line and x's turn; y1 and z1 hold their deploy roots' turns and wait in the line; x2, x3 and y2
    // wait for their deploy roots' turns.
    told.insert("x1", deployment(scope, &x, &line, "x1", taken_by.clone()));
    assert_eq!(turns(&taken, 1), ["x1"]);
    told.insert("y1", deployment(scope, &y, &line, "y1", taken_by.clone()));
    standing_until(&line.lock, |now| now.waiting.len() == 1);
    told.insert("z1", deployment(scope, &z, &line, "z1", taken_by.clone()));
    standing_until(&line.lock, |now| now.waiting.len() == 2);

    for (turn, name, ahead) in [(&x, "x2", 0), (&x, "x3", 1), (&y, "y2", 0)] {
      told.insert(name, deployment(scope, turn, &line, name, taken_by.clone()));
      standing_until(&turn.lock, |now| now.waiting.len() > ahead);
    }

    let unmarked = served_names(&line.lock);
    let at = now_ms();

    for (after, name) in (0..).zip(raised) {
      raise_at(&line, name, "the paint fix", at + after);
    }

    // Those already in the line move themselves there; one before it is read from its mark.
    standing_until(&line.lock, |now| {
      raised.iter().all(|name| {
        now
          .waiting
          .iter()
          .all(|ticket| ticket.commit.as_deref() != Some(name) || ticket.first.is_some())
      })
    });

    let marked = served_names(&line.lock);
    let listed = status_lines(&line.lock, now_ms()).join("\n");

    // The line followed: its holder lets it go, the next one takes it, then the holder ends and its deploy root's
    // next one stands in the line before the line moves again.
    let roots = [["x1", "x2", "x3"].as_slice(), ["y1", "y2"].as_slice(), ["z1"].as_slice()];
    let mut holding = "x1".to_owned();
    let mut taken_in = Vec::new();

    for _ in 0..5 {
      let _ = told[holding.as_str()].send(());
      let next = turns(&taken, 1).remove(0);
      let _ = told[holding.as_str()].send(());

      if let Some(after) =
        roots.iter().find_map(|queue| queue.iter().skip_while(|name| **name != holding).nth(1))
      {
        while !stands(&line.lock, after) {
          assert!(Instant::now() < given_up, "waited in vain for the next to stand in the line");
          std::thread::sleep(Duration::from_millis(5));
        }
      }

      taken_in.push(next.clone());
      holding = next;
    }

    // Every deployment let go, whatever was taken, so none is left waiting.
    for tell in told.values() {
      let _ = tell.send(());
      let _ = tell.send(());
    }

    Followed {
      unmarked,
      marked,
      listed,
      taken_in,
    }
  })
}

#[test]
fn the_line_is_taken_in_the_order_status_reads_those_waiting_for_their_deploy_roots_turn_included() {
  let seen = followed_line(&["x2"]);

  assert_eq!(seen.unmarked, ["y1", "z1", "root:x2", "root:y2", "root:x3"]);
  assert_eq!(seen.marked, ["y1", "root:x2", "z1", "root:y2", "root:x3"]);
  assert_eq!(seen.taken_in, ["y1", "x2", "z1", "y2", "x3"]);
  assert!(
    seen
      .listed
      .lines()
      .any(|line| line.contains("app x3 (bmo-deploy-x3)") && line.ends_with(&LANES.status.for_root)),
    "{}",
    seen.listed
  );
}

// One raised while it waits for its deploy root's turn stands ahead of those raised after it, in the line by then.
#[test]
fn a_raise_before_the_line_keeps_its_moment_against_later_raises_in_it() {
  let seen = followed_line(&["x2", "y1", "z1"]);

  assert_eq!(seen.marked, ["y1", "root:x2", "z1", "root:y2", "root:x3"]);
  assert_eq!(seen.taken_in, ["y1", "x2", "z1", "y2", "x3"]);
}

// "The cancel leaves a mark for the unit beside the line's lock ... saying who cancelled it, why and when"; "A
// cancel is refused, with nothing left behind, for a name that is no deployment unit, a unit that is not running,
// the one holding the line and one the testbed's record already holds ..., and one cancelled already"
#[test]
fn a_cancel_marks_a_waiting_unit_and_refuses_the_holder_one_begun_one_gone_and_one_cancelled_already() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let holder = line.take(&ticket("holder", None), &|_| {}).unwrap();
  let said = &DEPLOY.run;
  let running = |unit: &str| unit != "bmo-deploy-gone";
  let recorded = |unit: &str| Ok(unit == "bmo-deploy-past");
  let cancel = |unit: &str| {
    cancel_waiting(&MarkAsk {
      line: &line.lock,
      unit,
      mark: CancelMark::now("chat", "the batch is held"),
      running: &running,
      recorded: &recorded,
    })
  };

  for (unit, refusal) in [
    ("bmo-deploy-holder", &said.cancel_holding),
    ("bmo-deploy-gone", &said.cancel_not_running),
    ("bmo-deploy-past", &said.cancel_past),
    ("../bmo-deploy-gone", &said.cancel_unit),
  ] {
    assert_eq!(cancel(unit).unwrap_err(), refusal.replace("{unit}", unit));
  }

  assert!(cancel_left(&line.lock, "bmo-deploy-waiting").is_none());

  let done = cancel("bmo-deploy-waiting").unwrap();
  let left = cancel_left(&line.lock, "bmo-deploy-waiting").unwrap();

  assert!(done.contains("bmo-deploy-waiting cancelled by chat: the batch is held"), "{done}");
  assert_eq!((left.by.as_str(), left.why.as_str()), ("chat", "the batch is held"));
  assert_eq!(
    cancel("bmo-deploy-waiting").unwrap_err(),
    said.cancel_already.replace("{unit}", "bmo-deploy-waiting")
  );

  let marks: Vec<_> = std::fs::read_dir(dir.path().join("locks").join(CANCEL_MARKS))
    .unwrap()
    .flatten()
    .collect();

  assert_eq!(marks.len(), 1, "only the waiting unit's mark is left");

  cancel_taken(&line.lock, "bmo-deploy-waiting");
  assert!(cancel_left(&line.lock, "bmo-deploy-waiting").is_none());
  drop(holder);
}

// "and one whose commit another running deployment has already taken, which carries it ..."; a taker that has ended
// carries it no longer, so the cancel goes through
#[test]
fn a_cancel_of_a_deployment_begun_or_carried_by_a_running_one_is_refused_and_one_carried_by_a_gone_one_is_left()
 {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let said = &DEPLOY.run;
  let running = |unit: &str| unit != "bmo-deploy-gone";
  let cancel = |unit: &str| {
    cancel_waiting(&MarkAsk {
      line: &line.lock,
      unit,
      mark: CancelMark::now("chat", "the batch is held"),
      running: &running,
      recorded: &|_| Ok(false),
    })
  };

  mark_passed(&line.lock, "bmo-deploy-begun", "bmo-deploy-begun");
  mark_passed(&line.lock, "bmo-deploy-taken", "bmo-deploy-taker");
  mark_passed(&line.lock, "bmo-deploy-orphan", "bmo-deploy-gone");

  assert_eq!(
    cancel("bmo-deploy-begun").unwrap_err(),
    said.cancel_past.replace("{unit}", "bmo-deploy-begun")
  );
  assert_eq!(
    cancel("bmo-deploy-taken").unwrap_err(),
    fill_marks(&said.cancel_carried, &[("unit", "bmo-deploy-taken"), ("by", "bmo-deploy-taker")])
  );
  assert!(cancel("bmo-deploy-orphan").is_ok());
  assert!(passed_by(&line.lock, "bmo-deploy-orphan").is_none());
  assert!(cancel_left(&line.lock, "bmo-deploy-taken").is_none(), "a refused cancel leaves no mark");

  passed_taken(&line.lock, "bmo-deploy-taken");
  assert!(passed_by(&line.lock, "bmo-deploy-taken").is_none());
}

/// a line of two seats, one for each machine that builds: two deployments hold it at once, the first on the first
/// seat, whose gate goes where the placement sends it, the second on the further seat, whose gate runs here; a
/// third waits until one lets go, and takes the seat let go
#[test]
fn a_line_of_two_seats_holds_two_deployments_at_once_and_a_third_takes_the_seat_let_go() {
  let dir = tempfile::tempdir().unwrap();
  let line = DeployLine {
    seats: 2,
    ..line_in(dir.path())
  };
  let first = line.take(&ticket("a1", None), &|_| {}).unwrap();
  let second = line.take(&ticket("b2", None), &|_| {}).unwrap();

  assert!(!first.here, "the first seat's gate goes where the placement sends it");
  assert!(second.here, "the further seat's gate runs on this machine");

  let (taken, heard) = channel();

  std::thread::scope(|scope| {
    let line = &line;

    scope.spawn(move || {
      let third = line.take(&ticket("c3", None), &|_| {}).unwrap();
      let _ = taken.send(third.here);
    });

    assert!(
      heard.recv_timeout(Duration::from_millis(200)).is_err(),
      "a third waits while both seats are held"
    );
    drop(second);
    assert_eq!(heard.recv_timeout(PATIENCE), Ok(true), "the third takes the further seat let go");
  });
  drop(first);
}

/// a line with no seat of this machine's: neither holder's gate and build run here, nor the third's once a seat is
/// let go
#[test]
fn a_line_without_this_machine_s_seat_sends_every_holder_elsewhere() {
  let dir = tempfile::tempdir().unwrap();
  let line = DeployLine {
    seats: 2,
    own_seat: false,
    ..line_in(dir.path())
  };
  let first = line.take(&ticket("a1", None), &|_| {}).unwrap();
  let second = line.take(&ticket("b2", None), &|_| {}).unwrap();

  assert_eq!((first.here, second.here), (false, false));

  let (taken, heard) = channel();

  std::thread::scope(|scope| {
    let line = &line;

    scope.spawn(move || {
      let third = line.take(&ticket("c3", None), &|_| {}).unwrap();
      let _ = taken.send(third.here);
    });

    assert!(
      heard.recv_timeout(Duration::from_millis(200)).is_err(),
      "a third waits while both seats are held"
    );
    drop(second);
    assert_eq!(heard.recv_timeout(PATIENCE), Ok(false));
  });
  drop(first);
}

/// "the first to ask ... one seat for each placed machine, then this machine's own": of three seats the first two
/// are the machines' numbers and the last is this machine's
#[test]
fn a_line_of_three_seats_gives_two_machines_their_numbers_and_this_machine_the_last() {
  let dir = tempfile::tempdir().unwrap();
  let line = DeployLine {
    seats: 3,
    ..line_in(dir.path())
  };
  let held: Vec<_> = ["a1", "b2", "c3"].map(|name| line.take(&ticket(name, None), &|_| {}).unwrap()).into();
  let seats: Vec<_> = held.iter().map(|seat| (seat.seat, seat.here)).collect();

  assert_eq!(seats, [(0, false), (1, false), (2, true)]);
}

/// "`status` ... a `holding it:` line for each seat held": a line of two seats held by two deployments at once
/// names both as its holders, the one that stood first first, and lists only the third as waiting; neither holder
/// can be cancelled or have its commit taken as a waiting one's
#[test]
fn both_holders_of_a_line_of_two_seats_stand_as_holders_and_none_of_them_as_waiting() {
  let dir = tempfile::tempdir().unwrap();
  let line = DeployLine {
    seats: 2,
    ..line_in(dir.path())
  };
  let first = line.take(&ticket("a1", None), &|_| {}).unwrap();
  let second = line.take(&ticket("b2", None), &|_| {}).unwrap();

  std::thread::scope(|scope| {
    let line = &line;
    let third = scope.spawn(move || line.take(&ticket("c3", None), &|_| {}).is_some());
    let now = standing_until(&line.lock, |now| now.waiting.len() == 1);

    assert_eq!(words(&now.holders), ["a1", "b2"]);
    assert_eq!(words(&now.waiting), ["c3"]);

    let line_served = served(&line.lock);

    assert_eq!(words(&line_served.holders), ["a1", "b2"]);
    assert_eq!(line_served.holder.as_ref().and_then(|holder| holder.commit.as_deref()), Some("a1"));
    assert_eq!(served_names(&line.lock), ["c3"]);

    let said = &LANES.status;
    let listed = status_lines(&line.lock, now_ms());
    let heading = said.holding.split('{').next().unwrap_or_default();
    let holding: Vec<&String> = listed.iter().filter(|said_line| said_line.starts_with(heading)).collect();

    assert_eq!(listed.first(), Some(&said.deploy_line));
    assert_eq!(holding.len(), 2, "a holding line for each seat held: {listed:?}");
    assert!(
      holding[0].contains("bmo-deploy-a1") && holding[1].contains("bmo-deploy-b2"),
      "{listed:?}"
    );
    assert!(!listed.contains(&fill_marks(&said.holding, &[("who", &said.nobody)])));

    let refused = cancel_waiting(&MarkAsk {
      line: &line.lock,
      unit: "bmo-deploy-b2",
      mark: CancelMark::now("ops", "not wanted"),
      running: &|_| true,
      recorded: &|_| Ok(false),
    });

    assert_eq!(refused, Err(fill_marks(&DEPLOY.run.cancel_holding, &[("unit", "bmo-deploy-b2")])));
    assert_eq!(words(&waiting_tickets(&line.lock, "app")), ["c3"]);

    drop(second);
    assert!(third.join().unwrap(), "the third takes the seat let go");
  });
  drop(first);
}

// "the repository named is its own whichever of its two names, with and without a leading `bmo-`, either
// side carries": a waiting ticket stood under one name is found by a lookup naming the other
#[test]
fn a_waiting_ticket_is_found_under_either_name_of_its_repository() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let holder = line.take(&ticket("holder", None), &|_| {}).unwrap();
  let (taken_by, taken) = channel();

  std::thread::scope(|scope| {
    waiter(scope, &line, ticket("c1", None), taken_by);
    standing_until(&line.lock, |now| now.waiting.len() == 1);

    assert_eq!(words(&waiting_tickets(&line.lock, "bmo-app")), ["c1"]);
    assert_eq!(words(&waiting_tickets(&line.lock, "app")), ["c1"]);
    assert!(waiting_tickets(&line.lock, "other").is_empty(), "another repository's ticket is none");
    assert!(waiting_ticket(&[&line.lock], "bmo-app", "c1").is_some());
    assert!(waiting_ticket(&[&line.lock], "app", "c1").is_some());
    assert!(waiting_ticket(&[&line.lock], "other", "c1").is_none());

    drop(holder);
    assert_eq!(turns(&taken, 1), ["c1"], "the waiting one goes on once the line is free");
  });
}

#[test]
fn a_requested_deployment_goes_ahead_of_a_follow_up_waiting_before_it() {
  let dir = tempfile::tempdir().unwrap();
  let line = line_in(dir.path());
  let holder = line.take(&ticket("holder", None), &|_| {}).unwrap();
  let (taken_by, taken) = channel();

  std::thread::scope(|scope| {
    let follow_up = DeployTicket {
      follow: true,
      ..ticket("follow-up", None)
    };
    let follows = waiter(scope, &line, follow_up, taken_by.clone());

    until_said(&follows, &DEPLOY.run.line_waiting);

    let asked = waiter(scope, &line, ticket("asked", None), taken_by.clone());

    until_said(&asked, &DEPLOY.run.line_waiting);
    assert_eq!(words(&standing(&line.lock).waiting), ["asked", "follow-up"]);

    drop(holder);

    assert_eq!(turns(&taken, 2), ["asked", "follow-up"]);
  });
}
