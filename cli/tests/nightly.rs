//! The nightly round (docs/suite.md, 「The nightly round」): over a stand-in set, a repository whose head has a
//! passed whole suite is skipped, the rest run, a failed one twice, and one event names every one that did not
//! pass at its first run; when
//! a round is due; and the binary over a registry of real checkouts, whose whole passes the record keeps so
//! `passed --commit` answers them and the next round skips them.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use bmo_testbed_cli::nightly::{
  AT_VARIABLE, Came, Checkout, Failure, Member, NightlyHands, Roster, SET_VARIABLE, SET_WITH_VARIABLE, due,
  due_at, gathers_suite, run_nightly, unit_name,
};
use bmo_testbed_core::events::Event;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::nightly::NIGHTLY;
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE};
use bmo_testbed_deploy::expansion::PinnedHeads;
use bmo_testbed_suite::set::read_set;
use chrono::{NaiveTime, TimeZone};
use serde_json::Value;

use crate::placement::leaving_here_out;
use crate::stand::{Ran, checkout, git, install, ran, testbed, with_toolchain};

fn member(name: &str) -> Member {
  Member {
    name: name.to_owned(),
    root: PathBuf::from(format!("/checkouts/{name}")),
  }
}

fn head_of(name: &str) -> String {
  format!("{name:0<40}")
}

// A stand-in set: each repository's head is its name padded, a record of the commits whose whole suite passed,
// and what each run comes to, in turn, the last one standing for any further run; what was run and told is written down, and a passed run is recorded as the suite
// records it.
struct Set {
  checkouts: Vec<Checkout>,
  heads: Vec<(String, Result<String, String>)>,
  // Heads answered once each, ahead of the standing one.
  passing: RefCell<Vec<(String, String)>>,
  // Main branches that move while the named repository's suite runs.
  merged_during: Vec<(String, String, String)>,
  merged: RefCell<Vec<(String, String)>>,
  ran_at: RefCell<Vec<(String, String, PinnedHeads)>>,
  silent: Vec<String>,
  record: RefCell<Vec<(String, String)>>,
  outcomes: Vec<(String, Came)>,
  ran: RefCell<Vec<String>>,
  told: RefCell<Vec<(String, String, Value)>>,
  said: RefCell<Vec<String>>,
}

impl Set {
  fn of(names: &[&str]) -> Self {
    Self {
      checkouts: names.iter().map(|name| Ok(member(name))).collect(),
      heads: Vec::new(),
      passing: RefCell::new(Vec::new()),
      merged_during: Vec::new(),
      merged: RefCell::new(Vec::new()),
      ran_at: RefCell::new(Vec::new()),
      silent: Vec::new(),
      record: RefCell::new(Vec::new()),
      outcomes: Vec::new(),
      ran: RefCell::new(Vec::new()),
      told: RefCell::new(Vec::new()),
      said: RefCell::new(Vec::new()),
    }
  }

  fn passed_before(self, name: &str) -> Self {
    self.record.borrow_mut().push((name.to_owned(), head_of(name)));
    self
  }

  fn ending(mut self, name: &str, came: Came) -> Self {
    self.outcomes.push((name.to_owned(), came));
    self
  }

  fn told(&self) -> Vec<(String, String, Value)> {
    self.told.borrow().clone()
  }
}

impl NightlyHands for Set {
  fn checkouts(&self) -> Result<Roster, (String, String)> {
    Ok(Roster {
      checkouts: self.checkouts.clone(),
      passed_over: vec![(PathBuf::from("/set/group/worktree"), "a second clone".to_owned())],
    })
  }

  fn gathers(&self, member: &Member, _: &str) -> bool {
    !self.silent.contains(&member.name)
  }

  fn head(&self, member: &Member) -> Result<String, String> {
    let mut passing = self.passing.borrow_mut();

    if let Some(index) = passing.iter().position(|(name, _)| *name == member.name) {
      return Ok(passing.remove(index).1);
    }

    if let Some((_, head)) = self.merged.borrow().iter().find(|(name, _)| *name == member.name) {
      return Ok(head.clone());
    }

    self
      .heads
      .iter()
      .find(|(name, _)| *name == member.name)
      .map_or_else(|| Ok(head_of(&member.name)), |(_, head)| head.clone())
  }

  fn passed(&self, member: &Member, commit: &str) -> Option<i64> {
    let record = self.record.borrow();

    record
      .iter()
      .position(|(name, at)| *name == member.name && at == commit)
      .map(|index| index as i64 + 1)
  }

  fn run(&self, member: &Member, commit: &str, heads: &PinnedHeads) -> Came {
    let earlier = self.ran.borrow().iter().filter(|name| **name == member.name).count();

    self.ran.borrow_mut().push(member.name.clone());
    self.ran_at.borrow_mut().push((member.name.clone(), commit.to_owned(), heads.clone()));

    for (_, other, head) in self.merged_during.iter().filter(|(during, _, _)| *during == member.name) {
      self.merged.borrow_mut().push((other.clone(), head.clone()));
    }

    let listed: Vec<&Came> = self
      .outcomes
      .iter()
      .filter(|(name, _)| *name == member.name)
      .map(|(_, came)| came)
      .collect();
    let came = listed.get(earlier).or(listed.last()).map_or(Came::Passed, |came| (*came).clone());

    if came == Came::Passed {
      self.record.borrow_mut().push((member.name.clone(), commit.to_owned()));
    }

    came
  }

  fn tell(&self, event: Event<'_>) {
    self
      .told
      .borrow_mut()
      .push((event.name.to_owned(), event.summary.clone(), event.detail));
  }

  fn say(&self, line: &str) {
    self.said.borrow_mut().push(line.to_owned());
  }
}

fn broken() -> Came {
  Came::Failed(Failure {
    verdict: "suite: FAILED in 3s: 2 of 4 files passed, 2 failed".to_owned(),
    step: None,
    log: Some("/logs/beta.log".to_owned()),
    units: vec![
      ("server/a.test.ts".to_owned(), Some("@beta/server".to_owned())),
      ("tools/loose.test.ts".to_owned(), None),
    ],
  })
}

// "a repository whose head already has a passed whole suite is skipped, the rest run one at a time, and a round
// that passed says nothing"
#[test]
fn a_repository_already_passed_is_skipped_the_rest_run_and_a_passed_round_says_nothing() {
  let set = Set::of(&["alpha", "beta", "gamma"]).passed_before("beta");

  assert_eq!(run_nightly(&set, false), 0);
  assert_eq!(*set.ran.borrow(), ["alpha", "gamma"]);
  assert!(set.told().is_empty(), "{:?}", set.told());
  assert!(set.said.borrow().iter().any(|line| line.contains("skip") && line.contains("beta")));
}

// "a whole run that passed is the one the record keeps, so the next round skips it"
#[test]
fn a_whole_pass_is_recorded_and_the_next_round_skips_it() {
  let set = Set::of(&["alpha", "beta"]);

  assert_eq!(run_nightly(&set, false), 0);
  assert_eq!(*set.ran.borrow(), ["alpha", "beta"]);

  set.ran.borrow_mut().clear();
  assert_eq!(run_nightly(&set, false), 0);
  assert!(set.ran.borrow().is_empty(), "{:?}", set.ran.borrow());
}

// "every repository is tested at the head read as the round began, though its main moves during the round"
#[test]
fn a_main_that_moves_during_the_round_is_tested_at_the_head_read_as_it_began() {
  let mut set = Set::of(&["alpha", "beta"]);

  set.merged_during.push(("alpha".to_owned(), "beta".to_owned(), head_of("merged")));

  assert_eq!(run_nightly(&set, false), 0);

  let ran_at = set.ran_at.borrow();
  let began: PinnedHeads =
    ["alpha", "beta"].iter().map(|name| (member(name).root, head_of(name))).collect();

  assert_eq!(ran_at[1].1, head_of("beta"));
  assert!(ran_at.iter().all(|(_, _, heads)| *heads == began), "{ran_at:?}");
}

// "heads are read until two reads agree, so a value that changes between the first two is not the one tested"
#[test]
fn a_head_that_changes_between_two_reads_is_tested_once_it_holds() {
  let set = Set::of(&["alpha", "beta"]);

  set.passing.borrow_mut().push(("beta".to_owned(), head_of("half")));

  assert_eq!(run_nightly(&set, false), 0);

  let ran_at = set.ran_at.borrow();

  assert_eq!(ran_at[1].1, head_of("beta"));
  assert_eq!(ran_at[0].2[&member("beta").root], head_of("beta"));
}

// "once the round has ended, one event names every repository that failed or was not run, each with the
// commit, the verdict, the failing units with their packages and the log"
#[test]
fn failures_are_summarised_in_one_event_once_the_round_has_ended() {
  let mut set = Set::of(&["alpha", "beta", "gamma", "delta", "epsilon"])
    .passed_before("alpha")
    .ending("beta", broken())
    .ending("delta", Came::NotRun(NIGHTLY.run.busy.clone()));

  set
    .heads
    .push(("epsilon".to_owned(), Err("the main branch main does not stand".to_owned())));
  set
    .checkouts
    .push(Err((PathBuf::from("/checkouts/zeta"), "no testbed.toml".to_owned())));
  set.checkouts.push(Ok(member("quiet")));
  set.silent.push("quiet".to_owned());

  assert_eq!(run_nightly(&set, false), 1);
  assert_eq!(*set.ran.borrow(), ["beta", "beta", "gamma", "delta"]);

  let told = set.told();

  assert_eq!(told.len(), 1, "{told:?}");

  let (name, summary, detail) = &told[0];

  assert_eq!(name, "nightly-suites-failed");
  assert_eq!(detail["repositories"], 7);
  assert_eq!(detail["passed"], serde_json::json!(["gamma"]));
  assert_eq!(detail["skipped"], serde_json::json!(["alpha"]));

  let failed = detail["failed"].as_array().unwrap();
  let names: Vec<&str> = failed.iter().map(|one| one["repository"].as_str().unwrap()).collect();

  assert_eq!(names, ["beta", "delta", "epsilon", "/checkouts/zeta"]);
  assert_eq!(failed[0]["commit"], head_of("beta"));
  assert_eq!(failed[0]["outcome"], "failed");
  assert_eq!(failed[0]["log"], "/logs/beta.log");
  assert_eq!(
    failed[0]["failures"],
    serde_json::json!([
      { "unit": "server/a.test.ts", "package": "@beta/server" },
      { "unit": "tools/loose.test.ts", "package": null },
    ])
  );
  assert_eq!(failed[1]["outcome"], "not-run");
  assert_eq!(failed[2]["commit"], Value::Null);

  let said = &NIGHTLY.account;

  assert!(summary.contains(&format!("beta at {}", &head_of("beta")[..12])), "{summary}");
  assert!(summary.contains("server/a.test.ts (@beta/server)"), "{summary}");
  assert!(summary.contains(&format!("tools/loose.test.ts ({})", said.outside)), "{summary}");
  assert!(summary.contains("Log: /logs/beta.log"), "{summary}");
  assert!(summary.contains(&NIGHTLY.run.busy), "{summary}");
  assert!(summary.contains("the main branch main does not stand"), "{summary}");
  assert!(!summary.contains("gamma") && !summary.contains("quiet"), "{summary}");

  let said = set.said.borrow();

  // A repository that gathers no suite at its head is passed over, as the folders of the set passed over are.
  assert!(
    said.iter().any(|line| line.contains("quiet") && line.contains("no test languages")),
    "{said:?}"
  );
  assert!(said.iter().any(|line| line.contains("/set/group/worktree")), "{said:?}");
}

// "a failed suite runs a second time; a pass then counts as passed and is told with the first run's failure"
#[test]
fn a_suite_that_passes_its_second_run_passes_the_round_and_is_told() {
  let set = Set::of(&["beta"]).ending("beta", broken()).ending("beta", Came::Passed);

  assert_eq!(run_nightly(&set, false), 0);
  assert_eq!(*set.ran.borrow(), ["beta", "beta"]);

  let told = set.told();

  assert_eq!(told.len(), 1, "{told:?}");

  let (_, summary, detail) = &told[0];

  assert_eq!(detail["passed"], serde_json::json!(["beta"]));
  assert_eq!(detail["failed"].as_array().unwrap().len(), 1);
  assert_eq!(detail["failed"][0]["outcome"], "passed-again");
  assert_eq!(detail["failed"][0]["log"], "/logs/beta.log");
  assert_eq!(detail["failed"][0]["failures"][0]["unit"], "server/a.test.ts");
  assert!(!summary.contains("did not pass"), "{summary}");
}

// "a second run that cannot start leaves the first failure standing"
#[test]
fn a_failure_whose_second_run_cannot_start_stays_failed() {
  let set = Set::of(&["beta"])
    .ending("beta", broken())
    .ending("beta", Came::NotRun(NIGHTLY.run.busy.clone()));

  assert_eq!(run_nightly(&set, false), 1);
  assert_eq!(set.told()[0].2["failed"][0]["outcome"], "failed");
  assert_eq!(set.told()[0].2["failed"][0]["log"], "/logs/beta.log");
}

// "a round where none failed but one was not run ends with 75"
#[test]
fn a_round_where_one_was_not_run_and_none_failed_ends_not_run() {
  let set = Set::of(&["alpha"]).ending("alpha", Came::NotRun(NIGHTLY.run.busy.clone()));

  assert_eq!(run_nightly(&set, false), NOT_RUN_EXIT_CODE);
  assert_eq!(set.told().len(), 1);
}

// "the summary names the policy's number of failing files of a repository and how many more"
#[test]
fn the_summary_names_a_few_failing_files_and_how_many_more() {
  let units: Vec<(String, Option<String>)> =
    (0..NIGHTLY.files_shown + 2).map(|n| (format!("f{n}.test.ts"), None)).collect();
  let set = Set::of(&["alpha"]).ending(
    "alpha",
    Came::Failed(Failure {
      verdict: "suite: FAILED".to_owned(),
      units,
      ..Failure::default()
    }),
  );

  assert_eq!(run_nightly(&set, false), 1);

  let (_, summary, detail) = &set.told()[0];

  assert!(summary.contains(&format!("f{}.test.ts", NIGHTLY.files_shown - 1)), "{summary}");
  assert!(!summary.contains(&format!("f{}.test.ts", NIGHTLY.files_shown)), "{summary}");
  assert!(
    summary.contains(&fill_marks(NIGHTLY.account.more.trim(), &[("count", "2")])),
    "{summary}"
  );
  assert_eq!(detail["failed"][0]["failures"].as_array().unwrap().len(), NIGHTLY.files_shown + 2);
}

// "a dry run says for each repository whether it would run or be skipped, and runs and tells nothing"
#[test]
fn a_dry_run_says_what_it_would_run_and_runs_nothing() {
  let set = Set::of(&["alpha", "beta"]).passed_before("beta").ending("alpha", broken());

  assert_eq!(run_nightly(&set, true), 0);
  assert!(set.ran.borrow().is_empty());
  assert!(set.told().is_empty());

  let said = set.said.borrow();

  assert!(
    said.contains(&fill_marks(
      &NIGHTLY.run.would_run,
      &[("name", "alpha"), ("commit", &head_of("alpha")[..12])]
    )),
    "{said:?}"
  );
  assert!(said.iter().any(|line| line.contains("skip") && line.contains("beta")), "{said:?}");
}

// "a round is due within the window after its time of day, once a night"
#[test]
fn a_round_is_due_within_the_window_after_its_time_once_a_night() {
  let zone = chrono::FixedOffset::east_opt(9 * 3600).unwrap();
  let at = NaiveTime::from_hms_opt(3, 0, 0).unwrap();
  let night = zone.with_ymd_and_hms(2026, 11, 25, 3, 15, 0).unwrap();
  let since = zone.with_ymd_and_hms(2026, 11, 25, 3, 0, 0).unwrap();

  assert_eq!(due(at, &night, None), Ok(since));
  // One that started before tonight's time leaves tonight's due.
  assert_eq!(due(at, &night, Some(since.timestamp_millis() - 1)), Ok(since));
  assert!(due(at, &night, Some(since.timestamp_millis() + 60_000)).is_err());

  let evening = zone.with_ymd_and_hms(2026, 11, 24, 19, 0, 0).unwrap();
  let late = since + chrono::Duration::hours(i64::from(NIGHTLY.window_hours));
  let before = zone.with_ymd_and_hms(2026, 11, 25, 2, 45, 0).unwrap();

  assert!(due(at, &evening, None).is_err());
  assert!(due(at, &late, None).is_err());
  assert!(due(at, &before, None).is_err());
}

// "the time of day is the environment's, else the machine's testbed environment file's, else the policy's"
#[test]
fn the_time_of_day_is_the_environments_the_files_or_the_policys() {
  let dir = tempfile::tempdir().unwrap();
  let policy = NaiveTime::parse_from_str(&NIGHTLY.at, "%H:%M").unwrap();

  assert_eq!(due_at(&Env::new(), dir.path()), (policy, None));

  std::fs::create_dir_all(dir.path().join("env")).unwrap();
  std::fs::write(dir.path().join("env/testbed.env"), format!("{AT_VARIABLE}=\"01:30\"\n")).unwrap();
  assert_eq!(due_at(&Env::new(), dir.path()).0, NaiveTime::from_hms_opt(1, 30, 0).unwrap());

  let named = Env::from([(AT_VARIABLE.to_owned(), "04:10".to_owned())]);

  assert_eq!(due_at(&named, dir.path()).0, NaiveTime::from_hms_opt(4, 10, 0).unwrap());

  let (at, said) = due_at(&Env::from([(AT_VARIABLE.to_owned(), "late".to_owned())]), dir.path());

  assert_eq!(at, policy);
  assert!(said.unwrap().contains("late"));
}

// The binary over a registry of real checkouts.

// A hook that writes each event's name and payload into a file beside it.
fn hook(dir: &Path) -> (String, PathBuf) {
  let told = dir.join("told.jsonl");
  let script = dir.join("hook.sh");

  install(
    &format!("#!/bin/sh\n{{ printf '%s ' \"$1\"; cat; echo; }} >> '{}'\n", told.display()),
    &script,
  );
  (script.display().to_string(), told)
}

fn nightly(dir: &Path, data: &Path, registry: &Path, hook: &str, args: &[&str]) -> Ran {
  let mut command = testbed(dir, data, &[&["nightly"][..], args].concat());

  command
    .env("BMO_TESTBED_CHECKOUTS", registry)
    .env("BMO_TESTBED_EVENT_HOOK", hook)
    .env("BMO_DEPLOY_UNIT", unit_name(1));
  ran(&mut command)
}

// A declaration that gathers a suite, its tests run by bun.
fn bun(name: &str) -> String {
  format!("testbed = 0\nname = \"{name}\"\n\n[test]\nlanguages = [\"bun\"]\n")
}

const FAILING: &str = r#"import { expect, test } from "bun:test";

test("fails", () => {
  expect(1).toBe(2);
});
"#;

// An order without this machine sends a round's suites off it, inside its unit too, and records them here.
#[test]
fn a_round_of_an_order_without_this_machine_records_what_ran_elsewhere() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");
  let passing = dir.path().join("passing");
  let failing = dir.path().join("failing");

  leaving_here_out(&data);
  checkout(&passing, &bun("passing"));
  checkout(&failing, &bun("failing"));
  std::fs::write(failing.join("broken.test.ts"), FAILING).unwrap();
  git(&failing, &["add", "."]);
  git(&failing, &["commit", "-q", "-m", "a failing test"]);

  let registry = dir.path().join("checkouts.toml");

  std::fs::write(
    &registry,
    format!("checkouts = [\"{}\", \"{}\"]\n", passing.display(), failing.display()),
  )
  .unwrap();

  let (hook, _) = hook(dir.path());
  let round = nightly(dir.path(), &data, &registry, &hook, &[]);

  assert_eq!(round.code, 1, "{}", round.err);

  let sent = std::fs::read_to_string(data.join("lines")).unwrap();

  assert!(sent.contains(" suite"), "{sent}");

  let again = nightly(dir.path(), &data, &registry, &hook, &["--dry-run"]);
  let would_run = |name: &str, root: &Path| {
    fill_marks(
      &NIGHTLY.run.would_run,
      &[("name", name), ("commit", &git(root, &["rev-parse", "HEAD"])[..12])],
    )
  };

  assert!(!again.err.contains(&would_run("passing", &passing)), "{}", again.err);
  assert!(again.err.contains(&would_run("failing", &failing)), "{}", again.err);
}

// The daily whole run's static check leaves this machine too, a Cargo build through the Cargo verb alone.
#[test]
fn a_whole_run_of_an_order_without_this_machine_sends_its_static_steps() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");
  let repo = dir.path().join("repo");

  leaving_here_out(&data);
  std::fs::create_dir_all(repo.join("src")).unwrap();
  std::fs::write(
    repo.join("Cargo.toml"),
    "[package]\nname = \"small\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
  )
  .unwrap();
  std::fs::write(
    repo.join("Cargo.lock"),
    "version = 3\n\n[[package]]\nname = \"small\"\nversion = \"0.0.0\"\n",
  )
  .unwrap();
  std::fs::write(repo.join("src/lib.rs"), "//! A small crate.\n").unwrap();
  std::fs::write(repo.join(".gitignore"), "target\n").unwrap();
  checkout(
    &repo,
    "testbed = 0\nname = \"repo\"\n\n[[check.step]]\nid = \"mark\"\ncommand = \"true\"\n",
  );

  let done = ran(with_toolchain(
    testbed(&repo, &data, &["full"])
      .env("BMO_DEPLOY_UNIT", unit_name(1))
      .env("BMO_CARGO_TARGET_DIR", dir.path().join("target")),
  ));
  let sent = std::fs::read_to_string(data.join("lines")).unwrap_or_default();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(sent.contains("--name=mark"), "{sent}\n{}", done.err);
  assert!(sent.contains("--name=cargo format"), "{sent}\n{}", done.err);
  assert!(sent.contains("cargo clippy"), "{sent}");
  assert!(!sent.contains("--name=cargo lint"), "{sent}");
}

// "over the machine's registry, a head already passed is skipped, the rest run in a tree of their own, a whole
// pass is recorded so `passed --commit` answers it, and the failures are told in one event"
#[test]
fn the_round_over_real_checkouts_skips_runs_records_and_tells_once() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");
  let settled = dir.path().join("settled");
  let fresh = dir.path().join("fresh");
  let failing = dir.path().join("failing");

  std::fs::create_dir_all(&data).unwrap();
  checkout(&settled, &bun("settled"));
  checkout(&fresh, &bun("fresh"));
  checkout(&failing, &bun("failing"));
  std::fs::write(failing.join("broken.test.ts"), FAILING).unwrap();
  git(&failing, &["add", "."]);
  git(&failing, &["commit", "-q", "-m", "a failing test"]);

  let before = ran(&mut testbed(&settled, &data, &["suite"]));

  assert_eq!(before.code, 0, "{}", before.err);

  // The person's own checkout carries a change of its own, which the round never runs.
  std::fs::write(fresh.join("testbed.toml"), format!("{}# edited\n", bun("fresh"))).unwrap();

  let registry = dir.path().join("checkouts.toml");

  std::fs::write(
    &registry,
    format!(
      "checkouts = [\"{}\", \"{}\", \"{}\"]\n",
      settled.display(),
      fresh.display(),
      failing.display()
    ),
  )
  .unwrap();

  let (hook, told) = hook(dir.path());
  let dry = nightly(dir.path(), &data, &registry, &hook, &["--dry-run"]);

  assert_eq!(dry.code, 0, "{}", dry.err);
  assert!(dry.err.contains("skip") && dry.err.contains("settled"), "{}", dry.err);
  assert!(!told.exists());

  let round = nightly(dir.path(), &data, &registry, &hook, &[]);

  assert_eq!(round.code, 1, "{}", round.err);

  let fresh_head = git(&fresh, &["rev-parse", "HEAD"]);
  let answered = ran(&mut testbed(&fresh, &data, &["passed", "--commit", &fresh_head]));

  assert_eq!(answered.code, 0, "{}\n{}", answered.out, answered.err);
  assert!(answered.out.contains("tree"), "the pass stands in the round's tree: {}", answered.out);

  let events = std::fs::read_to_string(&told).unwrap();
  let lines: Vec<&str> = events.lines().filter(|line| !line.trim().is_empty()).collect();

  assert_eq!(lines.len(), 1, "{events}");

  let (name, payload) = lines[0].split_once(' ').unwrap();
  let payload: Value = serde_json::from_str(payload).unwrap();

  assert_eq!(name, "nightly-suites-failed");
  assert_eq!(payload["detail"]["skipped"], serde_json::json!(["settled"]));
  assert_eq!(payload["detail"]["passed"], serde_json::json!(["fresh"]));
  assert_eq!(payload["detail"]["failed"][0]["repository"], "failing");
  assert_eq!(payload["detail"]["failed"][0]["failures"][0]["unit"], "broken.test.ts");
  assert!(payload["summary"].as_str().unwrap().contains("broken.test.ts"), "{payload}");

  // The next round skips what passed, and runs again only what did not.
  std::fs::remove_file(&told).unwrap();

  let again = nightly(dir.path(), &data, &registry, &hook, &["--dry-run"]);

  assert!(again.err.contains("skip") && again.err.contains("fresh"), "{}", again.err);
  assert!(
    again.err.contains(&fill_marks(
      &NIGHTLY.run.would_run,
      &[("name", "failing"), ("commit", &git(&failing, &["rev-parse", "HEAD"])[..12])]
    )),
    "{}",
    again.err
  );
}

// "a registry that does not read fails the round, told once"
#[test]
fn a_registry_that_does_not_read_fails_the_round() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");
  let registry = dir.path().join("checkouts.toml");

  std::fs::create_dir_all(&data).unwrap();
  std::fs::write(&registry, "checkouts = 3\n").unwrap();

  let (hook, told) = hook(dir.path());
  let round = nightly(dir.path(), &data, &registry, &hook, &[]);

  assert_eq!(round.code, 2, "{}", round.err);
  assert!(std::fs::read_to_string(&told).unwrap().starts_with("nightly-suites-failed "));
}

// "a declaration gathers a suite where its `[test] languages` names one, as the release's suite gate reads it"
#[test]
fn a_declaration_gathers_a_suite_where_it_names_test_languages() {
  assert!(gathers_suite(&bun("sample")));
  assert!(!gathers_suite("testbed = 0\nname = \"sample\"\n"));
  assert!(!gathers_suite("testbed = 0\n\n[test]\nlanguages = []\n"));
  assert!(!gathers_suite("not toml ["));
}

// A checkout with one commit and the `origin` remote given, which nothing fetches from.
fn cloned(dir: &Path, declaration: Option<&str>, remote: Option<&str>) {
  std::fs::create_dir_all(dir).unwrap();
  git(dir, &["init", "-q", "-b", "main"]);

  if let Some(declaration) = declaration {
    std::fs::write(dir.join("testbed.toml"), declaration).unwrap();
  } else {
    std::fs::write(dir.join("README.md"), "index\n").unwrap();
  }

  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "start"]);

  if let Some(remote) = remote {
    git(dir, &["remote", "add", "origin", remote]);
  }
}

// "the set is read as the release reads it: the index, every repository directly in its group folders and the
// checkouts kept outside it, a linked worktree, a second clone of one remote and a repository with no origin
// passed over; then the registry's checkouts the set did not reach"
#[test]
fn the_round_reads_the_set_as_the_release_does_and_the_registry_beside_it() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");
  let index = dir.path().join("index");
  let nowhere = dir.path().join("remotes");
  let remote = |name: &str| nowhere.join(format!("{name}.git")).display().to_string();

  std::fs::create_dir_all(&data).unwrap();
  cloned(&index, None, Some(&remote("index")));
  // A library of the set, which deploys nothing.
  cloned(&index.join("base/library"), Some(&bun("library")), Some(&remote("library")));
  cloned(&index.join("services/service"), Some(&bun("service")), Some(&remote("service")));
  // A second clone of the service's remote, a linked worktree of it, and a repository with no origin.
  cloned(&index.join("services/service-copy"), Some(&bun("service")), Some(&remote("service")));
  git(
    &index.join("services/service"),
    &["worktree", "add", "-q", "--detach", "../service-tree"],
  );
  cloned(&index.join("tools/loose"), Some(&bun("loose")), None);
  // A repository of the set that gathers no suite.
  cloned(
    &index.join("tools/quiet"),
    Some("testbed = 0\nname = \"quiet\"\n"),
    Some(&remote("quiet")),
  );

  let extra = dir.path().join("outside/extra");

  cloned(&extra, Some(&bun("extra")), Some(&remote("extra")));

  let other = dir.path().join("other");

  cloned(&other, Some(&bun("other")), None);

  let registry = dir.path().join("checkouts.toml");

  std::fs::write(
    &registry,
    format!(
      "checkouts = [\"{}\", \"{}\"]\n",
      index.join("services/service").display(),
      other.display()
    ),
  )
  .unwrap();

  let (hook, told) = hook(dir.path());
  let mut command = testbed(dir.path(), &data, &["nightly", "--dry-run"]);

  command
    .env("BMO_TESTBED_CHECKOUTS", &registry)
    .env("BMO_TESTBED_EVENT_HOOK", &hook)
    .env(SET_VARIABLE, &index)
    .env(SET_WITH_VARIABLE, &extra);

  let done = ran(&mut command);
  let said = &done.err;
  let would = |name: &str, at: &Path| {
    fill_marks(
      &NIGHTLY.run.would_run,
      &[("name", name), ("commit", &git(at, &["rev-parse", "HEAD"])[..12])],
    )
  };
  let over = |path: &Path, why: &str| {
    fill_marks(&NIGHTLY.run.passed_over, &[("path", &path.to_string_lossy()), ("why", why)])
  };

  assert_eq!(done.code, 0, "{said}");
  assert!(said.contains(&fill_marks(&NIGHTLY.run.begins, &[("count", "5")])), "{said}");

  for (name, at) in [
    ("library", index.join("base/library")),
    ("service", index.join("services/service")),
    ("extra", extra.clone()),
    ("other", other.clone()),
  ] {
    assert!(said.contains(&would(name, &at)), "{name}: {said}");
  }

  assert!(said.contains(&over(&index, &NIGHTLY.set.no_declaration)), "{said}");
  assert!(said.contains(&over(&index.join("tools/loose"), &NIGHTLY.set.no_remote)), "{said}");
  assert!(
    said.contains(&over(
      &index.join("services/service-copy"),
      &fill_marks(&NIGHTLY.set.second_clone, &[("remote", &remote("service"))])
    )),
    "{said}"
  );
  assert!(said.contains("quiet") && said.contains("no test languages"), "{said}");
  assert!(!said.contains("service-tree"), "a linked worktree is no candidate: {said}");
  assert!(!told.exists());

  // The set's reading alone, with the remotes a stand-in answers.
  let read = read_set(&index, std::slice::from_ref(&extra), &|checkout: &Path| {
    (!checkout.ends_with("tools/loose"))
      .then(|| checkout.file_name().unwrap().to_string_lossy().into_owned())
  });

  assert!(read.members.iter().any(|(path, _)| *path == extra));
  assert!(read.passed_over.iter().any(|(path, _)| path.ends_with("tools/loose")));
}
