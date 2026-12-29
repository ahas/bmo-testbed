//! `notice` (docs/boundary.md, 「`notice`」): an event, taken as a hook takes it, queued for the owner's supervisor as
//! a quiet instruction naming no room, the receiver found as its own tools find it.

use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use bmo_testbed_core::policy::events::EVENTS;
use bmo_testbed_core::policy::fill_marks;
use serde_json::{Value, json};

use crate::stand::{Ran, ReceiverStand, finished, testbed, written_old_token};

const TOKEN: &str = "stand-token";

// The verb run in `dir` on the data root under it, handed `payload` on standard input and `env` over its own.
fn noticed(dir: &Path, event: &str, payload: &str, env: &[(&str, &str)]) -> Ran {
  let mut command = testbed(dir, &dir.join("data"), &["notice", event]);

  command.envs(env.iter().copied()).stdin(Stdio::piped());

  let mut run = command.spawn().expect("the binary starts");

  run.stdin.take().unwrap().write_all(payload.as_bytes()).unwrap();
  finished(run)
}

fn payload() -> Value {
  json!({
    "version": 1,
    "event": "placed-unreachable",
    "at": "2026-01-01T00:00:00.000Z",
    "repository": null,
    "root": null,
    "commit": null,
    "summary": "machine-2 does not answer",
    "detail": { "machine": "machine-2", "since": "2026-01-01T00:00:00.000Z" },
  })
}

// "Queued as a quiet instruction naming no room ... said as a fact: `code`, `testbed:` and the event's name, with the payload's fields standing beside it. Its `sort` is `notice`, its `kind` and `summary` the code, and its
// `publisher` `testbed`"; the receiver found out of `<data root>/env/receiver.env`, and the environment's
// `RECEIVER_ADDRESS` over it; the testbed's own identity key, never a token the receiver's env file holds, in the
// request's authorization alone
#[test]
fn an_event_is_queued_naming_no_room_at_the_receiver_its_env_file_or_the_environment_names() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let filed = ReceiverStand::answering(201);
  let named = ReceiverStand::answering(201);

  filed.written_under(&dir.join("data"), TOKEN);

  let run = noticed(&dir, "placed-unreachable", &payload().to_string(), &[]);

  assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);
  assert_eq!(
    run.out.trim(),
    fill_marks(&EVENTS.notice.lines.queued, &[("event", "placed-unreachable"), ("id", "1")])
  );
  assert!(!run.out.contains(TOKEN) && !run.err.contains(TOKEN), "{}\n{}", run.out, run.err);

  let [one] = filed.noticed().try_into().unwrap();
  let mut fact = payload();

  fact["code"] = json!("testbed:placed-unreachable");
  assert_eq!(one.authorization, format!("Bearer {TOKEN}"));
  assert_eq!(
    one.body,
    json!({
      "said": { "fact": fact },
      "sort": "notice",
      "kind": "testbed:placed-unreachable",
      "summary": "testbed:placed-unreachable",
      "publisher": "testbed",
    })
  );

  let run = noticed(
    &dir,
    "placed-recovered",
    &payload().to_string(),
    &[("RECEIVER_ADDRESS", &named.address), ("RECEIVER_TOKEN", "other-token")],
  );

  assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);
  assert_eq!(filed.noticed().len(), 1, "the environment's receiver is asked over the file's");

  let [one] = named.noticed().try_into().unwrap();

  assert_eq!(
    one.authorization,
    format!("Bearer {TOKEN}"),
    "a token the environment names is not the first bearer"
  );
  assert_eq!(one.body["kind"], "testbed:placed-recovered");
}

// "Exits 1 where the receiver is not found, does not answer or refuses, as it does where that account has no private
// room: the reason goes on a line, then the event's line as an event with no hook writes it ... Exits 2 where the payload is
// not one JSON object"
#[test]
fn a_notice_not_queued_says_why_and_leaves_the_event_on_standard_error() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let data = dir.join("data");
  let event_line = fill_marks(
    &EVENTS.lines.unhooked,
    &[("event", "placed-unreachable"), ("payload", &payload().to_string())],
  );

  let unfound = noticed(&dir, "placed-unreachable", &payload().to_string(), &[]);

  assert_eq!(unfound.code, 1, "{}", unfound.err);
  assert_eq!(
    unfound.err.lines().collect::<Vec<_>>(),
    [
      fill_marks(
        &EVENTS.notice.lines.unfound,
        &[
          ("event", "placed-unreachable"),
          ("file", &data.join("env/receiver.env").to_string_lossy()),
          ("variable", "RECEIVER_ADDRESS"),
        ],
      ),
      event_line.clone(),
    ]
  );

  let keyless = ReceiverStand::answering(201);

  keyless.written_under(&data, TOKEN);
  std::fs::remove_file(bmo_testbed_core::identity::key_file(&data, "testbed")).unwrap();

  let unkeyed = noticed(&dir, "placed-unreachable", &payload().to_string(), &[]);

  assert_eq!(unkeyed.code, 1, "{}", unkeyed.err);
  assert!(unkeyed.err.contains("identity key of testbed is not at"), "{}", unkeyed.err);
  assert!(keyless.noticed().is_empty(), "nothing is sent without the testbed's key");

  let refusing = ReceiverStand::answering(403);

  refusing.written_under(&data, TOKEN);

  let refused = noticed(&dir, "placed-unreachable", &payload().to_string(), &[]);

  assert_eq!(refused.code, 1, "{}", refused.err);
  assert!(refused.err.contains("the receiver answered 403"), "{}", refused.err);
  assert!(refused.err.contains(&event_line), "{}", refused.err);

  let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
  let unreached = noticed(
    &dir,
    "placed-unreachable",
    &payload().to_string(),
    &[("RECEIVER_ADDRESS", &format!("http://{gone}"))],
  );

  assert_eq!(unreached.code, 1, "{}", unreached.err);
  assert!(unreached.err.contains("did not answer"), "{}", unreached.err);
  assert!(unreached.err.contains(&event_line), "{}", unreached.err);

  let unread = noticed(&dir, "placed-unreachable", "[1, 2]", &[]);

  assert_eq!(unread.code, 2, "{}", unread.err);
  assert_eq!(refusing.noticed().len(), 1, "a payload that does not read is not sent");
}

// The receiver keeps one notice of a kind, so each repository's is a kind of its own.
#[test]
fn an_event_of_a_repository_is_queued_under_a_kind_naming_it() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let receiver = ReceiverStand::answering(201);

  receiver.written_under(&dir.join("data"), TOKEN);

  for repository in ["one", "two"] {
    let mut told = payload();

    told["repository"] = json!(repository);

    let run = noticed(&dir, "placed-unreachable", &told.to_string(), &[]);

    assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);
  }

  let kinds: Vec<Value> = receiver.noticed().into_iter().map(|one| one.body["kind"].clone()).collect();

  assert_eq!(kinds, ["testbed:placed-unreachable:one", "testbed:placed-unreachable:two"]);
}

const KEY: &str = "stand-key";
const OLD: &str = "stand-old-token";

// "The bearer is the testbed's own identity key": a receiver of a release that takes the key answers the first
// request, and an old token the receiver's env file names is not sent
#[test]
fn a_receiver_that_takes_the_key_is_asked_once_under_it_and_never_under_the_old_token() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let data = dir.join("data");
  let receiver = ReceiverStand::admitting(KEY);

  receiver.written_under(&data, KEY);
  written_old_token(&data, OLD);

  let run = noticed(&dir, "placed-unreachable", &payload().to_string(), &[]);

  assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);

  let [one] = receiver.noticed().try_into().unwrap();

  assert_eq!(one.authorization, format!("Bearer {KEY}"));
  assert!(receiver.turned_away().is_empty(), "{:?}", receiver.turned_away());
  assert!(!run.out.contains(KEY) && !run.err.contains(KEY), "{}\n{}", run.out, run.err);
  assert!(!run.out.contains(OLD) && !run.err.contains(OLD), "{}\n{}", run.out, run.err);
}

// A receiver of a release that takes the old token only refuses the key with 401, and the old token the receiver's
// env file or the environment names is asked with once more
#[test]
fn a_receiver_that_refuses_the_key_is_asked_once_more_under_the_old_token() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let data = dir.join("data");
  let filed = ReceiverStand::admitting(OLD);

  filed.written_under(&data, KEY);
  written_old_token(&data, OLD);

  let run = noticed(&dir, "placed-unreachable", &payload().to_string(), &[]);

  assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);
  assert_eq!(
    run.out.trim(),
    fill_marks(&EVENTS.notice.lines.queued, &[("event", "placed-unreachable"), ("id", "1")])
  );

  let [one] = filed.noticed().try_into().unwrap();

  assert_eq!(one.authorization, format!("Bearer {OLD}"));
  assert_eq!(filed.turned_away(), [format!("Bearer {KEY}")], "the key is asked first, and refused");
  assert!(!run.out.contains(KEY) && !run.err.contains(KEY), "{}\n{}", run.out, run.err);
  assert!(!run.out.contains(OLD) && !run.err.contains(OLD), "{}\n{}", run.out, run.err);

  let elsewhere = tempfile::tempdir().unwrap();
  let elsewhere = std::fs::canonicalize(elsewhere.path()).unwrap();
  let named = ReceiverStand::admitting_or(OLD, 403);

  crate::stand::written_key(&elsewhere.join("data"), KEY);

  let run = noticed(
    &elsewhere,
    "placed-recovered",
    &payload().to_string(),
    &[("RECEIVER_ADDRESS", &named.address), ("RECEIVER_TOKEN", OLD)],
  );

  assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);
  assert_eq!(
    named.noticed().len(),
    1,
    "the environment's old token is the one asked with, after a 403 as after a 401"
  );
}

// "Where the receiver is not found, does not answer, refuses": with no old token named the refusal of the key stands,
// and so does the refusal of an old token the receiver does not take, either one asked once
#[test]
fn a_refused_key_stands_where_no_old_token_is_named_or_the_receiver_refuses_it_too() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let data = dir.join("data");
  let unnamed = ReceiverStand::admitting(OLD);

  unnamed.written_under(&data, KEY);

  let run = noticed(&dir, "placed-unreachable", &payload().to_string(), &[]);

  assert_eq!(run.code, 1, "{}\n{}", run.out, run.err);
  assert!(run.err.contains("the receiver answered 401"), "{}", run.err);
  assert!(unnamed.noticed().is_empty(), "nothing is queued behind a refusal");
  assert_eq!(
    unnamed.turned_away(),
    [format!("Bearer {KEY}")],
    "the key is asked once and no other credential"
  );
  assert!(!run.out.contains(KEY) && !run.err.contains(KEY), "{}\n{}", run.out, run.err);

  let elsewhere = tempfile::tempdir().unwrap();
  let elsewhere = std::fs::canonicalize(elsewhere.path()).unwrap();
  let wrong = ReceiverStand::admitting(OLD);

  wrong.written_under(&elsewhere.join("data"), KEY);
  written_old_token(&elsewhere.join("data"), "stand-wrong-token");

  let run = noticed(&elsewhere, "placed-unreachable", &payload().to_string(), &[]);

  assert_eq!(run.code, 1, "{}\n{}", run.out, run.err);
  assert!(run.err.contains("the receiver answered 401"), "{}", run.err);
  assert_eq!(
    wrong.turned_away(),
    [format!("Bearer {KEY}"), "Bearer stand-wrong-token".to_owned()],
    "the key, then the old token once"
  );
  assert!(!run.out.contains(KEY) && !run.err.contains(KEY), "{}\n{}", run.out, run.err);
  assert!(!run.err.contains("stand-wrong-token"), "{}", run.err);
}
