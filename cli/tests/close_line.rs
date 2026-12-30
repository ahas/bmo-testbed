//! The `close-line` and `close-queue` verbs (docs/boundary.md): what only the running binary shows, the lines
//! held, what a close is told while it checks, and their letting go.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use bmo_testbed_core::close_line::{close_line_path, read_close_line};
use bmo_testbed_core::close_wait::HELD_MS_VARIABLE;
use bmo_testbed_core::policy::close_line::CLOSE_LINE;
use bmo_testbed_core::policy::fill_marks;
use serde_json::{Value, json};

use crate::stand::{PATIENCE, checkout, finished, ran, testbed, until};

// The close line of the repository at `repo`, as the status there names it.
fn close_line_at(repo: &std::path::Path, data: &std::path::Path) -> serde_json::Value {
  let status: serde_json::Value =
    serde_json::from_str(&ran(&mut testbed(repo, data, &["status", "--json"])).out)
      .expect("the status reads");

  status["closeLine"].clone()
}

// "holds every named repository's line, in its lock files' order, until its input ends, and then lets them go"
#[test]
fn every_named_line_is_held_in_lock_order_until_the_input_ends() {
  let dir = tempfile::tempdir().unwrap();
  let (first, second) = (dir.path().join("first"), dir.path().join("second"));

  checkout(&first, "testbed = 0\n");
  checkout(&second, "testbed = 0\n");

  let mut named = [&second, &first];
  named.sort_by_key(|repo| close_line_path(dir.path(), repo));
  let in_order: Vec<String> = named.iter().map(|repo| repo.to_string_lossy().into_owned()).collect();

  let mut holder =
    testbed(dir.path(), dir.path(), &["close-line", "--checkout", "second", "--checkout", "first"])
      .stdin(Stdio::piped())
      .spawn()
      .expect("the verb starts");
  let mut said = String::new();

  BufReader::new(holder.stdout.as_mut().expect("its output"))
    .read_line(&mut said)
    .expect("a line");

  assert_eq!(
    said.trim_end(),
    fill_marks(
      &CLOSE_LINE.hold.held,
      &[("count", "2"), ("checkouts", &in_order.join(&CLOSE_LINE.hold.joiner))]
    )
  );
  for repo in [&first, &second] {
    assert_eq!(
      close_line_at(repo, dir.path())["holder"]["pid"],
      i64::from(holder.id()),
      "{}",
      repo.display()
    );
  }

  drop(holder.stdin.take());
  let ended = finished(holder);

  assert_eq!(ended.code, 0, "{}", ended.err);
  for repo in [&first, &second] {
    assert!(close_line_at(repo, dir.path())["holder"].is_null(), "{}", repo.display());
  }
}

// A `close-queue` over the named checkouts under `dir`, spoken with a line at a time.
pub(crate) struct Queued {
  run: Child,
  heard: Receiver<Value>,
  dir: PathBuf,
}

impl Queued {
  fn start(dir: &Path, checkouts: &[&str]) -> Self {
    Self::on(dir, dir, checkouts)
  }

  /// The verb run in `dir` on the data root `data`.
  pub(crate) fn on(dir: &Path, data: &Path, checkouts: &[&str]) -> Self {
    Self::handed(dir, data, checkouts, &[])
  }

  // The same with these variables set for the verb.
  fn handed(dir: &Path, data: &Path, checkouts: &[&str], variables: &[(&str, &str)]) -> Self {
    let args: Vec<&str> = std::iter::once("close-queue")
      .chain(checkouts.iter().flat_map(|checkout| ["--checkout", checkout]))
      .collect();
    let mut run = testbed(dir, data, &args)
      .envs(variables.iter().copied())
      .stdin(Stdio::piped())
      .spawn()
      .expect("the verb starts");
    let out = BufReader::new(run.stdout.take().expect("its output"));
    let (say, heard) = mpsc::channel();

    std::thread::spawn(move || {
      for line in out.lines().map_while(Result::ok) {
        if say.send(serde_json::from_str(&line).expect("a JSON line")).is_err() {
          break;
        }
      }
    });

    Self {
      run,
      heard,
      dir: dir.to_path_buf(),
    }
  }

  pub(crate) fn say(&mut self, line: Value) {
    writeln!(self.run.stdin.as_mut().expect("its input"), "{line}").expect("written");
  }

  pub(crate) fn stands(&mut self, checkout: &str, commit: &str) {
    let checkout = self.dir.join(checkout);

    self.say(json!({ "stands": { "checkout": checkout, "commit": commit } }));
  }

  // The next line the verb says under `word`, others passed over.
  pub(crate) fn next(&self, word: &str) -> Value {
    loop {
      let line = self.heard.recv_timeout(PATIENCE).expect("the queue answers");

      if let Some(said) = line.get(word) {
        return said.clone();
      }
    }
  }

  // Nothing under `word` within a few of the verb's looks.
  fn says_no(&self, word: &str) {
    let until = Instant::now() + Duration::from_millis(600);

    while let Some(left) = until.checked_duration_since(Instant::now()) {
      if let Ok(line) = self.heard.recv_timeout(left) {
        assert_eq!(line.get(word), None, "{line}");
      }
    }
  }

  // Its process ended where it stands, saying nothing.
  fn kill(mut self) {
    self.run.kill().expect("killed");
    self.run.wait().expect("gone");
  }

  pub(crate) fn end(mut self) {
    self.say(json!({ "ended": {} }));

    let ended = finished(self.run);

    assert_eq!(ended.code, 0, "{}", ended.err);
  }
}

fn repositories(dir: &Path, names: &[&str]) {
  for name in names {
    checkout(&dir.join(name), "testbed = 0\n");
  }
}

// "A close may pass those ahead of it": one of a single repository is held while one of two ahead of it is still
// checking, which is told once that one has left; and the status tells the checking close from the holder.
#[test]
fn a_close_passes_one_of_two_repositories_still_checking() {
  let dir = tempfile::tempdir().unwrap();

  repositories(dir.path(), &["shop", "ledger"]);

  let mut long = Queued::start(dir.path(), &["shop", "ledger"]);

  long.stands("shop", "a1");
  long.stands("ledger", "a2");
  long.next("onto");

  let mut short = Queued::start(dir.path(), &["shop"]);
  let onto = short.next("onto");

  assert_eq!(onto["commit"], Value::Null);
  assert_eq!(onto["alsoHolds"], json!([]));
  short.stands("shop", "b");
  short.say(json!({ "checked": true }));
  assert_eq!(short.next("held"), true);

  let status = close_line_at(&dir.path().join("shop"), dir.path());

  assert_eq!(status["holder"]["pid"], i64::from(short.run.id()), "{status}");
  assert_eq!(status["checking"][0]["pid"], i64::from(long.run.id()), "{status}");

  short.end();
  while long.next("onto")["passed"] != 1 {}
  long.end();
}

// "A close may step aside": told clear at once, it keeps its place, is told anew in every line that it stands on
// main, and passes the close it failed over.
#[test]
fn a_close_stood_aside_is_told_clear_and_stands_on_main() {
  let dir = tempfile::tempdir().unwrap();

  repositories(dir.path(), &["shop", "ledger"]);

  let mut ahead = Queued::start(dir.path(), &["shop", "ledger"]);

  ahead.stands("shop", "a1");
  ahead.stands("ledger", "a2");
  ahead.next("onto");

  let mut behind = Queued::start(dir.path(), &["shop", "ledger"]);

  for _ in 0..2 {
    assert_ne!(behind.next("onto")["commit"], Value::Null);
  }
  behind.stands("shop", "b1");
  behind.stands("ledger", "b2");
  behind.say(json!({ "aside": true }));
  assert_eq!(behind.next("clear"), true);

  let anew = [behind.next("onto"), behind.next("onto")];

  assert!(anew.iter().all(|onto| onto["commit"] == Value::Null), "{anew:?}");
  assert_ne!(anew[0]["checkout"], anew[1]["checkout"]);
  behind.stands("shop", "c1");
  behind.stands("ledger", "c2");
  behind.say(json!({ "checked": true }));
  assert_eq!(behind.next("held"), true);
  behind.end();
  ahead.end();
}

// "A holder that dies lets go": neither a killed close that was passed no further nor one stood on keeps anyone
// waiting.
#[test]
fn a_killed_close_keeps_nobody_waiting() {
  let dir = tempfile::tempdir().unwrap();

  repositories(dir.path(), &["shop", "ledger"]);

  let many = Queued::start(dir.path(), &["shop", "ledger"]);

  many.next("onto");

  let passes = |commit: &str| {
    let mut one = Queued::start(dir.path(), &["shop"]);

    one.next("onto");
    one.stands("shop", commit);
    one.say(json!({ "checked": true }));
    one
  };

  for commit in ["b", "c"] {
    let one = passes(commit);

    assert_eq!(one.next("held"), true);
    one.end();
  }

  let kept_out = passes("d");

  kept_out.says_no("held");

  let mut behind = Queued::start(dir.path(), &["shop"]);

  assert_eq!(behind.next("onto")["commit"], "d");
  behind.stands("shop", "e");
  behind.say(json!({ "checked": true }));

  many.kill();
  assert_eq!(kept_out.next("held"), true);
  behind.says_no("held");
  kept_out.kill();
  while behind.next("onto")["commit"] != Value::Null {}
  assert_eq!(behind.next("held"), true);
  behind.end();
}

// "It undoes `checked` and lets held locks go, the place kept": a holder that stands anew keeps the one behind out
// until it is held again, and one whose input ends without a word leaves its line.
#[test]
fn a_holder_standing_anew_keeps_its_place_until_its_input_ends() {
  let dir = tempfile::tempdir().unwrap();

  repositories(dir.path(), &["shop"]);

  let mut ahead = Queued::start(dir.path(), &["shop"]);

  ahead.stands("shop", "a");
  ahead.say(json!({ "checked": true }));
  assert_eq!(ahead.next("held"), true);

  let mut behind = Queued::start(dir.path(), &["shop"]);

  assert_eq!(behind.next("onto")["commit"], "a");
  behind.stands("shop", "b");
  behind.say(json!({ "checked": true }));
  ahead.stands("shop", "a2");
  behind.says_no("held");
  ahead.say(json!({ "checked": true }));
  assert_eq!(ahead.next("held"), true);

  drop(ahead.run.stdin.take());
  assert_eq!(finished(ahead.run).code, 0);
  while behind.next("onto")["commit"] != Value::Null {}
  assert_eq!(behind.next("held"), true);
  behind.end();
}

// "It stands in every line at once": a push by hand over two repositories and a close over the same two, the
// close asking between, never each hold a line the other waits for, whichever is first once the one ahead ends.
#[test]
fn a_push_by_hand_and_a_close_of_the_same_repositories_both_finish() {
  let dir = tempfile::tempdir().unwrap();

  repositories(dir.path(), &["shop", "ledger"]);

  let mut first = Queued::start(dir.path(), &["ledger"]);

  first.stands("ledger", "a");
  first.next("onto");

  let args = ["close-line", "--checkout", "shop", "--checkout", "ledger"];
  let mut hand = testbed(dir.path(), dir.path(), &args)
    .stdin(Stdio::piped())
    .spawn()
    .expect("the verb starts");

  until_waiting(&dir.path().join("shop"), dir.path(), hand.id());

  let mut close = Queued::start(dir.path(), &["shop", "ledger"]);

  // Told what it stands on, the one ahead among it, before it says where it stands.
  close.next("onto");
  close.next("onto");
  close.stands("shop", "b1");
  close.stands("ledger", "b2");
  close.say(json!({ "checked": true }));
  close.says_no("held");

  let (input, out) = (hand.stdin.take(), hand.stdout.take().expect("its output"));
  let by_hand = std::thread::spawn(move || {
    let mut said = String::new();

    BufReader::new(out).read_line(&mut said).expect("a line");
    drop(input);
    said
  });

  first.end();
  assert_eq!(close.next("held"), true);
  close.end();
  assert!(!by_hand.join().expect("the push by hand was had").is_empty());
  assert_eq!(finished(hand).code, 0);
}

// A bounded wait for a process to stand waiting in the close line of the repository at `repo`.
fn until_waiting(repo: &Path, data: &Path, pid: u32) {
  let lock = close_line_path(data, repo).expect("a close line");
  until(
    "the process stands in the line",
    || read_close_line(&lock).waiting.iter().any(|one| one.pid == i64::from(pid)),
    PATIENCE,
  );
}

// "A close that ended is recorded": an `ended` that reads is listed by `closes` with its totals, one that does not
// is said and changes nothing of the close.
#[test]
fn an_ended_close_is_listed_with_its_totals() {
  let dir = tempfile::tempdir().unwrap();

  repositories(dir.path(), &["shop"]);

  let round = |outcome: &str, ended_at: i64, spent: Value, waited: Value| json!({ "onto": "main", "startedAt": 1000, "endedAt": ended_at, "outcome": outcome, "spentMs": spent, "waitedMs": waited });
  let ended = json!({ "ended": {
    "outcome": "landed",
    "repositories": [{ "name": "shop", "base": "a", "landed": "b" }],
    // No answer, an answer shorter than its round, and one longer than it.
    "rounds": [
      round("voided", 6000, Value::Null, Value::Null),
      round("passed", 13_000, json!(9000), json!(2000)),
      round("passed", 1500, json!(1000), json!(0)),
    ],
    "waitedMs": 4000,
  }});

  for (said, unread) in [(ended, false), (json!({ "ended": { "outcome": "lost" } }), true)] {
    let mut close = Queued::start(dir.path(), &["shop"]);

    close.say(said);

    let done = finished(close.run);

    assert_eq!(done.code, 0, "{}", done.err);
    assert_eq!(done.err.contains("record: not written"), unread, "{}", done.err);
  }

  let listed: Value =
    serde_json::from_str(&ran(&mut testbed(dir.path(), dir.path(), &["closes", "--json"])).out)
      .expect("the closes read");

  assert_eq!(
    listed["totals"],
    json!({ "closes": 1, "checks": 3, "checkedMs": 8000, "seatWaitedMs": 2000, "lineWaitedMs": 4000, "outsideMs": 8000 })
  );
  assert_eq!(listed["closes"][0]["outsideMs"], 8000);
  assert_eq!(listed["closes"][0]["repositories"][0]["landed"], "b");
  assert!(
    read_close_line(&close_line_path(dir.path(), &dir.path().join("shop")).unwrap())
      .checking
      .is_empty()
  );
}

// "What a close waited behind is recorded": one that waited and then landed, and one whose input was cut, each
// name the close they waited for.
#[test]
fn a_close_that_waited_is_recorded_with_what_it_waited_behind() {
  let dir = tempfile::tempdir().unwrap();

  repositories(dir.path(), &["shop"]);

  let scope = [("BMO_TESTBED_SCOPE", "item 1")];
  let mut ahead = Queued::handed(dir.path(), dir.path(), &["shop"], &scope);

  ahead.stands("shop", "a");
  ahead.next("onto");

  let waiting = || {
    let mut behind = Queued::start(dir.path(), &["shop"]);

    behind.next("onto");
    behind.stands("shop", "b");
    behind.say(json!({ "checked": true }));
    behind.says_no("held");
    behind
  };
  let (mut landing, mut cut) = (waiting(), waiting());

  drop(cut.run.stdin.take());
  assert_eq!(finished(cut.run).code, 0);
  drop(ahead.run.stdin.take());
  assert_eq!(finished(ahead.run).code, 0);
  assert_eq!(landing.next("held"), true);
  landing.say(json!({ "ended": { "outcome": "landed", "repositories": [], "rounds": [], "waitedMs": 0 } }));
  assert_eq!(finished(landing.run).code, 0);

  let listed: Value =
    serde_json::from_str(&ran(&mut testbed(dir.path(), dir.path(), &["closes", "--json"])).out)
      .expect("the closes read");
  let of = |outcome: &str| -> Value {
    let closes = listed["closes"].as_array().expect("closes");
    let waited = |close: &&Value| close["outcome"] == outcome && close["waits"] != json!([]);

    closes
      .iter()
      .find(waited)
      .unwrap_or_else(|| panic!("no {outcome} close: {listed}"))
      .clone()
  };

  for outcome in ["landed", "stopped"] {
    let wait = of(outcome)["waits"][0].clone();

    assert_eq!((&wait["scope"], &wait["why"]), (&json!("item 1"), &json!("under")), "{wait}");
    assert!(wait["waitedMs"].as_i64() > Some(0), "{wait}");
  }

  let rows = ran(&mut testbed(dir.path(), dir.path(), &["closes"])).out;

  assert!(rows.contains("item 1 · "), "{rows}");
}

// "A wait that lasts is told once": two closes waiting behind one, each in a line of its own, call the hook
// once between them.
#[test]
fn a_wait_past_its_time_is_told_once_for_the_close_waited_behind() {
  let dir = tempfile::tempdir().unwrap();

  repositories(dir.path(), &["shop", "ledger"]);

  let told = dir.path().join("told");
  // The event's name is handed to the last command, which ignores it.
  let hook = format!("cat >> '{0}'; echo >> '{0}'; true", told.display());
  let variables = [("BMO_TESTBED_EVENT_HOOK", hook.as_str()), (HELD_MS_VARIABLE, "100")];
  let mut ahead = Queued::handed(dir.path(), dir.path(), &["shop", "ledger"], &variables);

  ahead.stands("shop", "a");
  ahead.stands("ledger", "a");
  ahead.next("onto");

  // Passed as often as the line allows, the one ahead is passed no further.
  for _ in 0..CLOSE_LINE.numbers.pass_limit {
    let mut passer = Queued::start(dir.path(), &["shop"]);

    passer.next("onto");
    passer.stands("shop", "c");
    passer.say(json!({ "checked": true }));
    assert_eq!(passer.next("held"), true);
    passer.end();
  }

  // Each holds one of its two repositories alone, so it waits behind it without standing on it.
  let behind: Vec<Queued> = ["shop", "ledger"]
    .into_iter()
    .map(|repository| {
      let mut behind = Queued::handed(dir.path(), dir.path(), &[repository], &variables);

      behind.next("onto");
      behind.stands(repository, "b");
      behind.say(json!({ "checked": true }));
      behind.says_no("held");
      behind
    })
    .collect();

  until("the wait is told", || told.exists(), PATIENCE);
  for mut one in behind {
    drop(one.run.stdin.take());
    assert_eq!(finished(one.run).code, 0);
  }
  ahead.end();

  let listed: Value =
    serde_json::from_str(&ran(&mut testbed(dir.path(), dir.path(), &["closes", "--json"])).out)
      .expect("the closes read");
  let past_its_time = listed["closes"]
    .as_array()
    .expect("closes")
    .iter()
    .filter(|close| close["waits"][0]["waitedMs"].as_i64() >= Some(100))
    .count();

  assert_eq!(past_its_time, 2, "{listed}");

  let payloads = std::fs::read_to_string(&told).expect("told");
  let payloads: Vec<Value> =
    payloads.lines().map(|line| serde_json::from_str(line).expect("a payload")).collect();

  assert_eq!(payloads.len(), 1, "{payloads:?}");
  assert_eq!(payloads[0]["event"], "close-line-held");
}

// "a path naming no checkout of a git repository is refused with 2, the line naming it"
#[test]
fn a_path_naming_no_checkout_is_refused_naming_it() {
  let dir = tempfile::tempdir().unwrap();

  std::fs::create_dir(dir.path().join("plain")).unwrap();

  let refused = ran(&mut testbed(dir.path(), dir.path(), &["close-line", "--checkout", "plain"]));

  assert_eq!(refused.code, 2);
  assert_eq!(
    refused.err.trim_end(),
    fill_marks(&CLOSE_LINE.hold.not_a_checkout, &[("path", "plain")])
  );
  assert!(refused.out.is_empty());
}
