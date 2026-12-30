//! The record (docs/boundary.md, 「The record」): each member written, changed and read back in the shape the
//! client answers, its event written with it, the pages by their cursor, and the window past which events
//! are gone.

use std::path::Path;

use bmo_testbed_client::{
  Deployment, DeploymentState, EventKind, PageQuery, RestartsQuery, SeenCheckout, StepState, TestRun,
  TestRunKind, TestRunState, TestRunsQuery,
};
use bmo_testbed_core::close_order::Why;
use bmo_testbed_core::close_wait::CloseWait;
use bmo_testbed_core::policy::record::RECORD;
use bmo_testbed_core::witness::{LongSeen, StepSeen};
use bmo_testbed_record::{
  CloseOutcome, CloseRecord, CloseRound, ClosedRepository, EventsRead, GateGround, GatePass, Record,
  RoundOnto, RoundOutcome, TestRunEnd, TestTime, record_path,
};

fn test_run(checkout: &str, pid: i64) -> TestRun {
  TestRun {
    id: 0,
    kind: TestRunKind::Command,
    checkout: checkout.to_owned(),
    repository_name: None,
    commit: None,
    whole: None,
    clean: None,
    set: None,
    command: "cargo test".to_owned(),
    scope: Some("scope-1".to_owned()),
    unit_name: None,
    pid,
    state: TestRunState::Passed,
    passed_count: 9,
    failed_count: 9,
    skipped_count: 9,
    log_path: "/logs/one.log".to_owned(),
    started_at: bmo_testbed_core::queue::now_ms(),
    ended_at: Some(1),
    steps: Vec::new(),
    long_tests: Vec::new(),
  }
}

fn deployment(pid: i64, started_at: i64, state: DeploymentState) -> Deployment {
  Deployment {
    id: 0,
    repository_name: Some("repository".to_owned()),
    unit_name: Some("deploy-unit".to_owned()),
    pid,
    commit: Some("abc123".to_owned()),
    state,
    plan: vec![],
    stages: vec![],
    steps: vec![],
    rolled_back: false,
    stopped_for: None,
    reason: None,
    started_at,
    ended_at: None,
    rollback: None,
    urgent: None,
    held: Vec::new(),
    contained_in: None,
  }
}

fn kinds(record: &Record, after: i64) -> Vec<EventKind> {
  match record.events(after, &[], None).unwrap() {
    EventsRead::Page(page) => page.items.iter().map(|event| event.kind).collect(),
    EventsRead::Gone(through) => panic!("events past {through} are gone"),
  }
}

fn own_pid() -> i64 {
  i64::from(std::process::id())
}

// "a log removed since its run is named by no reader": the run read back names no log once its file is gone
#[test]
fn a_test_run_whose_log_was_removed_reads_back_naming_no_log() {
  let dir = tempfile::tempdir().unwrap();
  let log = dir.path().join("one.log");
  let mut record = Record::open(dir.path()).unwrap();

  std::fs::write(&log, "done\n").unwrap();

  let begun = record
    .begin_test_run(&TestRun {
      log_path: log.display().to_string(),
      ..test_run("/checkout", own_pid())
    })
    .unwrap();

  assert_eq!(record.test_run(begun.id).unwrap().unwrap().log_path, log.display().to_string());

  std::fs::remove_file(&log).unwrap();

  assert_eq!(record.test_run(begun.id).unwrap().unwrap().log_path, "");
}

// "a test run is written running with its own id, and ended with its counts, an event for each"
#[test]
fn a_test_run_is_written_running_then_ended_with_an_event_for_each() {
  let dir = tempfile::tempdir().unwrap();
  let log = dir.path().join("one.log");
  let mut record = Record::open(dir.path()).unwrap();

  std::fs::write(&log, "done\n").unwrap();

  let begun = record
    .begin_test_run(&TestRun {
      log_path: log.display().to_string(),
      ..test_run("/checkout", own_pid())
    })
    .unwrap();

  assert!(record_path(dir.path()).is_file());
  assert!(begun.id > 0);
  assert_eq!((begun.state, begun.ended_at), (TestRunState::Running, None));

  let end = TestRunEnd {
    state: TestRunState::Failed,
    passed_count: 3,
    failed_count: 1,
    skipped_count: 2,
    ended_at: begun.started_at + 10,
  };
  let ended = record.end_test_run(begun.id, &end).unwrap().expect("the run stands");

  assert_eq!(record.test_run(begun.id).unwrap(), Some(ended.clone()));
  assert_eq!((ended.passed_count, ended.failed_count, ended.skipped_count), (3, 1, 2));
  assert_eq!(ended.scope.as_deref(), Some("scope-1"));
  assert_eq!(kinds(&record, 0), vec![EventKind::TestRunCreated, EventKind::TestRunEnded]);
  assert_eq!(record.end_test_run(begun.id + 100, &end).unwrap(), None);
}

// "a run still running whose process is gone reads as gone"
#[test]
fn a_running_test_run_whose_process_is_gone_reads_as_gone() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let begun = record.begin_test_run(&test_run("/checkout", i64::from(i32::MAX))).unwrap();

  assert_eq!(record.test_run(begun.id).unwrap().unwrap().state, TestRunState::Gone);
}

// "test runs page newest first, narrowed by checkout, the cursor going on to older ids"
#[test]
fn test_runs_page_newest_first_by_checkout_and_cursor() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let ids: Vec<i64> = ["/a", "/b", "/a", "/a"]
    .iter()
    .map(|checkout| record.begin_test_run(&test_run(checkout, own_pid())).unwrap().id)
    .collect();
  let first = record
    .test_runs(&TestRunsQuery {
      checkout: Some("/a".to_owned()),
      limit: Some(2),
      ..TestRunsQuery::default()
    })
    .unwrap();
  let rest = record
    .test_runs(&TestRunsQuery {
      checkout: Some("/a".to_owned()),
      after: first.items.last().map(|run| run.id),
      limit: Some(2),
    })
    .unwrap();

  assert_eq!(first.items.iter().map(|run| run.id).collect::<Vec<_>>(), vec![ids[3], ids[2]]);
  assert!(first.more);
  assert_eq!(rest.items.iter().map(|run| run.id).collect::<Vec<_>>(), vec![ids[0]]);
  assert!(!rest.more);
}

// "a deployment is made once for its run and written over after, with its lines and restarts"
#[test]
fn a_deployment_is_made_once_then_changed_with_its_lines_and_restarts() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let now = bmo_testbed_core::queue::now_ms();
  let made = record.write_deployment(&deployment(own_pid(), now, DeploymentState::Running)).unwrap();
  let changed = record.write_deployment(&deployment(own_pid(), now, DeploymentState::Live)).unwrap();
  let other = record
    .write_deployment(&deployment(own_pid(), now + 1, DeploymentState::Running))
    .unwrap();

  assert_eq!(made.id, changed.id);
  assert_ne!(made.id, other.id);
  assert_eq!(record.deployment(made.id).unwrap().unwrap().state, DeploymentState::Live);
  assert_eq!(record.deployment_of(own_pid(), now).unwrap(), Some(made.id));
  assert_eq!(
    record
      .deployments(&PageQuery::default())
      .unwrap()
      .items
      .iter()
      .map(|one| one.id)
      .collect::<Vec<_>>(),
    vec![other.id, made.id]
  );

  for line in ["one", "two", "three"] {
    record.add_log_line(made.id, line).unwrap();
  }

  let lines = record
    .log_lines(
      made.id,
      &PageQuery {
        after: None,
        limit: Some(2),
      },
    )
    .unwrap()
    .unwrap();
  let after = record
    .log_lines(
      made.id,
      &PageQuery {
        after: lines.items.last().map(|line| line.id),
        limit: None,
      },
    )
    .unwrap()
    .unwrap();

  assert_eq!(
    lines.items.iter().map(|line| line.text.as_str()).collect::<Vec<_>>(),
    vec!["one", "two"]
  );
  assert_eq!(after.items.iter().map(|line| line.text.as_str()).collect::<Vec<_>>(), vec!["three"]);
  assert_eq!(record.log_lines(other.id + 100, &PageQuery::default()).unwrap(), None);

  record.add_restart("first.service", made.id, "deployment stops it").unwrap();
  record.add_restart("second.service", made.id, "deployment restarts it").unwrap();

  let first = record
    .restarts(&RestartsQuery {
      unit_name: Some("first.service".to_owned()),
      ..RestartsQuery::default()
    })
    .unwrap();

  assert_eq!(first.items.len(), 1);
  assert_eq!(
    (first.items[0].deployment_id, first.items[0].reason.as_str()),
    (made.id, "deployment stops it")
  );
  assert_eq!(
    kinds(&record, 0),
    vec![
      EventKind::DeploymentCreated,
      EventKind::DeploymentChanged,
      EventKind::DeploymentCreated,
      EventKind::RestartCreated,
      EventKind::RestartCreated,
    ]
  );
}

// Every event of the record aged past the window, as if written that long ago.
fn age_events(dir: &Path) {
  let connection = rusqlite::Connection::open(record_path(dir)).unwrap();

  connection.execute("UPDATE events SET at = 0", []).unwrap();
}

// "events narrow by kind, and a resume from before the window is gone"
#[test]
fn events_narrow_by_kind_and_a_resume_past_the_window_is_gone() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let first = record
    .post_event(EventKind::QueueChanged, &serde_json::json!({ "name": "wide" }))
    .unwrap();

  record.begin_test_run(&test_run("/checkout", own_pid())).unwrap();

  let queues = match record.events(0, &[EventKind::QueueChanged], None).unwrap() {
    EventsRead::Page(page) => page.items,
    EventsRead::Gone(_) => panic!("nothing is past the window yet"),
  };

  assert_eq!(queues.len(), 1);
  assert_eq!(queues[0].data, serde_json::json!({ "name": "wide" }));
  assert_eq!(record.window_start().unwrap(), first.id - 1);

  age_events(dir.path());

  let last = record.post_event(EventKind::QueueChanged, &serde_json::json!({})).unwrap();

  assert_eq!(record.last_event_id().unwrap(), last.id);
  assert!(
    matches!(record.events(first.id, &[], None).unwrap(), EventsRead::Gone(through) if through == last.id - 1)
  );
  assert!(
    matches!(record.events(last.id - 1, &[], None).unwrap(), EventsRead::Page(page) if page.items.len() == 1)
  );
}

// A thread that opens its own connection to the record and posts one event there; its handle.
fn posting(dir: &Path) -> std::thread::JoinHandle<()> {
  let path = record_path(dir);

  std::thread::spawn(move || {
    let mut writer = Record::open_file(&path).unwrap();

    writer.post_event(EventKind::QueueChanged, &serde_json::json!({})).unwrap();
  })
}

// "the first event of an empty record is never answered as gone": while one connection posts the first event
// after each clearing, another reads the page and the window's start without pause, and no reading may call a
// held event gone.
#[test]
fn the_first_event_written_to_an_empty_record_is_never_answered_as_gone() {
  let dir = tempfile::tempdir().unwrap();
  let reader = Record::open(dir.path()).unwrap();
  let cleaner = rusqlite::Connection::open(record_path(dir.path())).unwrap();

  for _ in 0..40 {
    cleaner.execute("DELETE FROM events", []).unwrap();

    let last = reader.last_event_id().unwrap();
    let writer = posting(dir.path());

    loop {
      match reader.events(last, &[], None).unwrap() {
        EventsRead::Page(page) => {
          for event in &page.items {
            assert_eq!(event.id, last + 1, "the page holds nothing but the event being written");
          }
        }
        EventsRead::Gone(through) => panic!("the event after {last} answered as gone through {through}"),
      }

      if writer.is_finished() {
        break;
      }
    }

    writer.join().unwrap();

    cleaner.execute("DELETE FROM events", []).unwrap();

    let last = reader.last_event_id().unwrap();
    let writer = posting(dir.path());

    loop {
      assert_eq!(
        reader.window_start().unwrap(),
        last,
        "the window starts after the last event ever written"
      );

      if writer.is_finished() {
        break;
      }
    }

    writer.join().unwrap();
  }
}

// "an event pruned while its page is read is never skipped without notice": while one connection posts the
// event whose write prunes the held one, another reads from before it without pause; the answer is the page
// starting at the held event, or the window past it, never a page that has skipped the held event away.
#[test]
fn an_event_pruned_while_its_page_is_read_is_never_skipped_without_notice() {
  let dir = tempfile::tempdir().unwrap();
  let mut holder = Record::open(dir.path()).unwrap();
  let reader = Record::open(dir.path()).unwrap();

  for _ in 0..40 {
    let held = holder.post_event(EventKind::QueueChanged, &serde_json::json!({})).unwrap();

    age_events(dir.path());

    let writer = posting(dir.path());

    loop {
      match reader.events(held.id - 1, &[], None).unwrap() {
        EventsRead::Page(page) => {
          assert_eq!(
            page.items.first().map(|event| event.id),
            Some(held.id),
            "the page starts at the held event"
          );
        }
        EventsRead::Gone(_) => {}
      }

      if writer.is_finished() {
        break;
      }
    }

    writer.join().unwrap();
  }
}

// An hour in milliseconds.
const HOUR: i64 = 60 * 60 * 1000;

// A run of the repository's suite on a commit, whole or not and from a clean tree or not, begun the given
// milliseconds before now and ended as asked; its id.
fn suite_run(
  record: &mut Record,
  commit: &str,
  whole: Option<bool>,
  clean: Option<bool>,
  ago: i64,
  state: TestRunState,
) -> i64 {
  let begun = record
    .begin_test_run(&TestRun {
      kind: TestRunKind::Suite,
      repository_name: Some("repository".to_owned()),
      commit: Some(commit.to_owned()),
      whole,
      clean,
      started_at: bmo_testbed_core::queue::now_ms() - ago,
      ..test_run("/checkout", own_pid())
    })
    .unwrap();
  let end = TestRunEnd {
    state,
    passed_count: 1,
    failed_count: 0,
    skipped_count: 0,
    ended_at: begun.started_at + 1,
  };

  record.end_test_run(begun.id, &end).unwrap();
  begun.id
}

// A change check over the given checkouts of the repository, begun on the commit from a clean tree as many
// milliseconds ago as asked and ended as asked; its set holds no other checkout.
fn check_run(
  record: &mut Record,
  commit: &str,
  clean: Option<bool>,
  set: Option<Vec<&str>>,
  ago: i64,
  state: TestRunState,
) -> i64 {
  let begun = record
    .begin_test_run(&TestRun {
      kind: TestRunKind::Check,
      repository_name: Some("repository".to_owned()),
      commit: Some(commit.to_owned()),
      whole: Some(false),
      clean,
      set: set.map(|seen| {
        seen
          .into_iter()
          .map(|repository| SeenCheckout {
            repository: repository.to_owned(),
            head: format!("{repository}-head"),
            since: format!("{repository}-base"),
            left: None,
            trees: None,
            outside: None,
            toolchains: None,
          })
          .collect()
      }),
      started_at: bmo_testbed_core::queue::now_ms() - ago,
      ..test_run("/checkout", own_pid())
    })
    .unwrap();

  record
    .end_test_run(
      begun.id,
      &TestRunEnd {
        state,
        passed_count: 1,
        failed_count: 0,
        skipped_count: 0,
        ended_at: begun.started_at + 1,
      },
    )
    .unwrap();
  begun.id
}

// "with --check the newest change check of the repository begun on the commit from a clean tree that recorded
// the checkouts its set saw is answered where it passed; a run written before the record held them is none"
#[test]
fn the_passed_check_is_the_newest_clean_run_of_the_kind_that_recorded_its_set() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let found =
    |record: &Record, commit: &str| record.passed_check("repository", commit).unwrap().map(|run| run.id);

  let passed = check_run(
    &mut record,
    "aaa",
    Some(true),
    Some(vec!["repository", "base"]),
    1_000,
    TestRunState::Passed,
  );

  assert_eq!(found(&record, "aaa"), Some(passed));
  assert_eq!(found(&record, "bbb"), None);
  assert_eq!(found(&record, "ccc"), None);
  assert_eq!(record.passed_check("another", "aaa").unwrap(), None);

  let answered = record.passed_check("repository", "aaa").unwrap().expect("the run");
  let seen: Vec<(String, String, String)> = answered
    .set
    .expect("the checkouts its set saw")
    .into_iter()
    .map(|one| (one.repository, one.head, one.since))
    .collect();

  assert_eq!(
    seen,
    vec![
      ("repository".to_owned(), "repository-head".to_owned(), "repository-base".to_owned()),
      ("base".to_owned(), "base-head".to_owned(), "base-base".to_owned()),
    ]
  );

  // A failed check, one from a dirty tree, and one written before the record held the set leave none standing,
  // and a newer one takes the older out of the answer.
  check_run(&mut record, "aaa", Some(true), Some(vec!["repository"]), 900, TestRunState::Failed);
  assert_eq!(found(&record, "aaa"), None);
  // A check written before the record held the set it saw answers nothing, whatever its state.
  check_run(&mut record, "ddd", Some(true), None, 800, TestRunState::Passed);
  assert_eq!(found(&record, "ddd"), None);
}

// "the checkouts whose check passed since a moment": what the ceiling keeps back, so neither an older pass nor a
// failed or dirty run counts.
#[test]
fn only_checkouts_with_a_clean_pass_since_the_moment_are_passed_lately() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let since =
    |record: &Record, ago: i64| record.passed_checkouts(bmo_testbed_core::queue::now_ms() - ago).unwrap();
  let set = || Some(vec!["repository"]);

  check_run(&mut record, "aaa", Some(true), set(), 1_000, TestRunState::Failed);
  check_run(&mut record, "aaa", Some(false), set(), 1_000, TestRunState::Passed);
  assert!(since(&record, 60_000).is_empty());

  check_run(&mut record, "aaa", Some(true), set(), 600_000, TestRunState::Passed);
  assert!(since(&record, 60_000).is_empty());
  assert_eq!(since(&record, 900_000), ["/checkout"]);
}

// A check that left browser files out is a passed check of its commit, and the checkout's next check reads what
// it left.
#[test]
fn a_check_that_left_browser_files_out_passes_its_commit_and_still_owes_them() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let begun = record
    .begin_test_run(&TestRun {
      kind: TestRunKind::Check,
      repository_name: Some("repository".to_owned()),
      commit: Some("aaa".to_owned()),
      clean: Some(true),
      set: Some(vec![SeenCheckout {
        repository: "repository".to_owned(),
        head: "aaa".to_owned(),
        since: "base".to_owned(),
        left: Some(vec!["screen.test.ts".to_owned()]),
        trees: Some(Vec::new()),
        outside: None,
        toolchains: None,
      }]),
      ..test_run("/checkout", own_pid())
    })
    .unwrap();
  let end = TestRunEnd {
    state: TestRunState::Passed,
    passed_count: 1,
    failed_count: 0,
    skipped_count: 0,
    ended_at: begun.started_at + 1,
  };

  record.end_test_run(begun.id, &end).unwrap();

  assert_eq!(record.passed_check("repository", "aaa").unwrap().map(|run| run.id), Some(begun.id));

  let owed = record.last_passed_check("repository", "/checkout").unwrap().expect("the pass");

  assert_eq!(owed.left, Some(vec!["screen.test.ts".to_owned()]));
}

// A later check of a checkout stands on its last clean pass that recorded the trees it read: a failure since
// hides nothing, and a dirty tree, another checkout or an untold tree gives none.
#[test]
fn a_checkout_s_last_passed_check_is_its_newest_clean_pass_that_told_its_trees() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let mut run =
    |checkout: &str, commit: &str, clean: bool, trees: Option<Vec<String>>, state: TestRunState| {
      let begun = record
        .begin_test_run(&TestRun {
          kind: TestRunKind::Check,
          repository_name: Some("bmo-repository".to_owned()),
          commit: Some(commit.to_owned()),
          clean: Some(clean),
          set: Some(vec![SeenCheckout {
            repository: "bmo-repository".to_owned(),
            head: commit.to_owned(),
            since: "base".to_owned(),
            left: None,
            trees,
            outside: None,
            toolchains: None,
          }]),
          ..test_run(checkout, own_pid())
        })
        .unwrap();

      let end = TestRunEnd {
        state,
        passed_count: 1,
        failed_count: 0,
        skipped_count: 0,
        ended_at: begun.started_at + 1,
      };

      record.end_test_run(begun.id, &end).unwrap();
      record.last_passed_check("repository", "/checkout").unwrap().map(|seen| seen.head)
    };
  let told = || Some(Vec::new());

  assert_eq!(run("/another", "aaa", true, told(), TestRunState::Passed), None);
  assert_eq!(run("/checkout", "bbb", true, told(), TestRunState::Passed).as_deref(), Some("bbb"));
  assert_eq!(run("/checkout", "ccc", true, told(), TestRunState::Failed).as_deref(), Some("bbb"));
  assert_eq!(run("/checkout", "ddd", false, told(), TestRunState::Passed).as_deref(), Some("bbb"));
  assert_eq!(run("/checkout", "eee", true, None, TestRunState::Passed), None);
}

// "the passed suite a deployment takes is the newest whole run of the repository on the commit from a clean
// tree however long ago it began, where it passed; a run whose wholeness or tree is not held is none"
#[test]
fn the_passed_suite_is_the_newest_whole_clean_run_on_the_commit_where_it_passed() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let passed =
    |record: &Record, commit: &str| record.passed_suite("repository", commit).unwrap().map(|run| run.id);

  let first = suite_run(&mut record, "aaa", Some(true), Some(true), 1_000, TestRunState::Passed);

  assert_eq!(passed(&record, "aaa"), Some(first));
  assert_eq!(passed(&record, "bbb"), None);
  assert_eq!(record.passed_suite("another", "aaa").unwrap(), None);

  // Runs that do not count leave the passed one standing.
  suite_run(&mut record, "aaa", Some(false), Some(true), 500, TestRunState::Failed);
  suite_run(&mut record, "aaa", Some(true), Some(false), 500, TestRunState::Failed);
  suite_run(&mut record, "aaa", None, None, 500, TestRunState::Passed);
  assert_eq!(passed(&record, "aaa"), Some(first));

  // A run begun long ago still stands while the record keeps it, while one held without its wholeness or its tree is none.
  let old = suite_run(&mut record, "old", Some(true), Some(true), 20 * 24 * HOUR, TestRunState::Passed);
  suite_run(&mut record, "unknown", None, Some(true), 1_000, TestRunState::Passed);
  suite_run(&mut record, "unknown", Some(true), None, 1_000, TestRunState::Passed);
  assert_eq!(passed(&record, "old"), Some(old));
  assert_eq!(passed(&record, "unknown"), None);

  // A newer whole clean run that failed outweighs the older one that passed.
  suite_run(&mut record, "aaa", Some(true), Some(true), 100, TestRunState::Failed);
  assert_eq!(passed(&record, "aaa"), None);
}

// "the newest whole clean suite run on a commit is answered whatever its state, while only a passed one is the
// passed suite"
#[test]
fn the_last_suite_is_the_newest_whole_clean_run_on_the_commit_whatever_its_state() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let last = |record: &Record, commit: &str| {
    record.last_suite("repository", commit).unwrap().map(|run| (run.id, run.state))
  };

  suite_run(&mut record, "aaa", Some(true), Some(true), 1_000, TestRunState::Passed);
  let failed = suite_run(&mut record, "aaa", Some(true), Some(true), 500, TestRunState::Failed);

  // Runs that are partial, unclean or unknown count for neither question.
  for commit in ["aaa", "bbb"] {
    suite_run(&mut record, commit, Some(false), Some(true), 100, TestRunState::Passed);
    suite_run(&mut record, commit, Some(true), Some(false), 100, TestRunState::Passed);
    suite_run(&mut record, commit, None, None, 100, TestRunState::Passed);
  }

  assert_eq!(last(&record, "aaa"), Some((failed, TestRunState::Failed)));
  assert!(record.passed_suite("repository", "aaa").unwrap().is_none());
  assert_eq!(last(&record, "bbb"), None);
  assert!(record.passed_suite("repository", "bbb").unwrap().is_none());
}

// "A gate's pass ... the repository, the commit, the commit the gate's range began at, the heads of the
// repositories laid beside the tree it judged": a pass is found on exactly its ground and from the moment asked.
#[test]
fn a_gates_pass_is_found_on_exactly_its_ground_and_no_earlier_than_asked() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let at = bmo_testbed_core::queue::now_ms();
  let ground = GateGround {
    repository: "repository".to_owned(),
    commit: "c".repeat(40),
    since: Some("a".repeat(40)),
    heads: vec!["1".repeat(40), "2".repeat(40)],
    toolchains: "cargo: rustc 1.0.0\n".to_owned(),
  };

  record
    .write_gate_pass(&GatePass {
      ground: ground.clone(),
      machine: None,
      at,
    })
    .unwrap();

  let found =
    |ground: &GateGround, since: i64| record.gate_passed(ground, since).unwrap().map(|pass| pass.at);

  assert_eq!(found(&ground, at), Some(at));
  assert_eq!(found(&ground, at + 1), None);
  assert_eq!(
    found(
      &GateGround {
        since: None,
        ..ground.clone()
      },
      0
    ),
    None
  );
  assert_eq!(
    found(
      &GateGround {
        heads: vec!["1".repeat(40)],
        ..ground.clone()
      },
      0
    ),
    None
  );
}

// The newest ended deployment of a commit: one still running is passed over, and another repository's or another
// commit's is none of it.
#[test]
fn the_newest_ended_deployment_of_a_commit_passes_over_one_still_running() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let alive = i64::from(std::process::id());
  // Recent moments, since the record keeps only recent deployments.
  let at = bmo_testbed_core::queue::now_ms();
  let ended = |started_at: i64, state: DeploymentState| Deployment {
    ended_at: Some(started_at + 1),
    ..deployment(alive, started_at, state)
  };

  record.write_deployment(&ended(at + 1, DeploymentState::Live)).unwrap();
  record.write_deployment(&ended(at + 2, DeploymentState::Failed)).unwrap();
  record.write_deployment(&deployment(alive, at + 3, DeploymentState::Running)).unwrap();
  record
    .write_deployment(&Deployment {
      commit: Some("def456".to_owned()),
      ..ended(at + 4, DeploymentState::Live)
    })
    .unwrap();

  let newest = record.newest_ended_deployment("repository", "abc123").unwrap();

  assert_eq!(
    newest.map(|deployment| (deployment.started_at, deployment.state)),
    Some((at + 2, DeploymentState::Failed))
  );
  assert_eq!(record.newest_ended_deployment("another", "abc123").unwrap(), None);
}

// "the two names of one repository, with and without a leading `bmo-`, are one repository's": a run, a gate's
// pass and a deployment written under either name are read by the other.
#[test]
fn a_lookup_finds_rows_written_under_either_name_of_the_repository() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let at = bmo_testbed_core::queue::now_ms();
  let ended = |state: TestRunState, ended_at: i64| TestRunEnd {
    state,
    passed_count: 1,
    failed_count: 0,
    skipped_count: 0,
    ended_at,
  };

  // A suite run written under the bare name is found under the prefixed one.
  let suite = record
    .begin_test_run(&TestRun {
      kind: TestRunKind::Suite,
      repository_name: Some("repository".to_owned()),
      commit: Some("aaa".to_owned()),
      whole: Some(true),
      clean: Some(true),
      started_at: at,
      ..test_run("/checkout", own_pid())
    })
    .unwrap();
  record.end_test_run(suite.id, &ended(TestRunState::Passed, at + 1)).unwrap();

  assert_eq!(record.passed_suite("bmo-repository", "aaa").unwrap().map(|run| run.id), Some(suite.id));

  // A change check written under the prefixed name is found under the bare one.
  let check = record
    .begin_test_run(&TestRun {
      kind: TestRunKind::Check,
      repository_name: Some("bmo-repository".to_owned()),
      commit: Some("bbb".to_owned()),
      whole: Some(false),
      clean: Some(true),
      set: Some(vec![SeenCheckout {
        repository: "bmo-repository".to_owned(),
        head: "head".to_owned(),
        since: "base".to_owned(),
        left: None,
        trees: None,
        outside: None,
        toolchains: None,
      }]),
      started_at: at,
      ..test_run("/checkout", own_pid())
    })
    .unwrap();
  record.end_test_run(check.id, &ended(TestRunState::Passed, at + 1)).unwrap();

  assert_eq!(record.passed_check("repository", "bbb").unwrap().map(|run| run.id), Some(check.id));

  // A gate's pass written under the prefixed name is found on the bare ground.
  let ground = GateGround {
    repository: "bmo-repository".to_owned(),
    commit: "c".repeat(40),
    since: None,
    heads: vec![],
    toolchains: String::new(),
  };
  record
    .write_gate_pass(&GatePass {
      ground: ground.clone(),
      machine: None,
      at,
    })
    .unwrap();
  let asked = GateGround {
    repository: "repository".to_owned(),
    ..ground.clone()
  };

  assert_eq!(record.gate_passed(&asked, at).unwrap().map(|pass| pass.at), Some(at));

  // A deployment running under the bare name is under way for the prefixed one, and one ended under the
  // prefixed name is the newest ended for the bare one.
  record
    .write_deployment(&Deployment {
      repository_name: Some("repository".to_owned()),
      ..deployment(own_pid(), at + 2, DeploymentState::Running)
    })
    .unwrap();
  record
    .write_deployment(&Deployment {
      repository_name: Some("bmo-repository".to_owned()),
      ended_at: Some(at + 3),
      ..deployment(own_pid(), at + 3, DeploymentState::Live)
    })
    .unwrap();

  assert_eq!(
    record
      .deployments_under_way("bmo-repository")
      .unwrap()
      .iter()
      .map(|one| one.started_at)
      .collect::<Vec<_>>(),
    vec![at + 2]
  );
  assert_eq!(
    record
      .newest_ended_deployment("repository", "abc123")
      .unwrap()
      .map(|one| one.started_at),
    Some(at + 3)
  );
}

// "whoever opens the record sets it up holding an exclusive lock on the file `record.sqlite.lock` beside it, one
// opener after another, and every write takes the record's write lock as its transaction begins": a fresh record
// opened by several at once, each writing or reading at once, refuses none of them.
#[test]
fn a_fresh_record_opened_by_several_at_once_refuses_none() {
  for _ in 0..25 {
    let dir = tempfile::tempdir().unwrap();
    let answered: Vec<Result<(), String>> = std::thread::scope(|scope| {
      let openers: Vec<_> = (0..8_i64)
        .map(|at| {
          let path = dir.path();

          scope.spawn(move || {
            let mut record = Record::open(path)?;

            match at % 2 {
              0 => record.post_event(EventKind::QueueChanged, &at).map(|_| ()),
              _ => record.last_event_id().map(|_| ()),
            }
          })
        })
        .collect();

      openers.into_iter().map(|opener| opener.join().unwrap()).collect()
    });

    assert!(answered.iter().all(Result::is_ok), "{answered:?}");
    assert_eq!(kinds(&Record::open(dir.path()).unwrap(), 0).len(), 4);
  }
}

// A number the machine never gave a process, and cannot give one: every pid_max stands below it.
const GONE_PID: i64 = u32::MAX as i64;

// How many times the record ended a run, by its own events.
fn ended_events(record: &Record) -> usize {
  match record.events(0, &[EventKind::TestRunEnded], None).unwrap() {
    EventsRead::Page(page) => page.items.len(),
    EventsRead::Gone(through) => panic!("events past {through} are gone"),
  }
}

// How many times the record changed a deployment, by its own events.
fn changed_events(record: &Record) -> usize {
  match record.events(0, &[EventKind::DeploymentChanged], None).unwrap() {
    EventsRead::Page(page) => page.items.len(),
    EventsRead::Gone(through) => panic!("events past {through} are gone"),
  }
}

// "a run the record holds running whose process is gone is ended as it is written to again, with its own
// end event"
#[test]
fn a_run_whose_process_went_is_ended_killed_with_its_own_end_event() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let gone = record.begin_test_run(&test_run("/gone", GONE_PID)).unwrap();

  // The writing that made the run leaves it standing: what is matched is what stood before.
  assert_eq!(kinds(&record, 0), vec![EventKind::TestRunCreated]);

  let _living = record.begin_test_run(&test_run("/living", own_pid())).unwrap();

  let ended = record.test_run(gone.id).unwrap().expect("the run stands");

  assert_eq!(ended.state, TestRunState::Killed);
  assert!(ended.ended_at.is_some());
  // Its counts are what the row held, and its checkout is where it was read from.
  assert_eq!((ended.passed_count, ended.failed_count, ended.skipped_count), (9, 9, 9));
  assert_eq!((ended.checkout.as_str(), ended.pid), ("/gone", GONE_PID));
  assert_eq!(
    kinds(&record, 0),
    vec![EventKind::TestRunCreated, EventKind::TestRunEnded, EventKind::TestRunCreated]
  );

  // Ended once: every later writing finds the match has nothing left to end.
  record
    .post_event(EventKind::QueueChanged, &serde_json::json!({ "name": "wide" }))
    .unwrap();

  assert_eq!(ended_events(&record), 1);
  assert_eq!(record.test_run(gone.id).unwrap().unwrap().state, TestRunState::Killed);
}

// "a run standing behind a process that is living is never ended by the match, and a run that ends itself
// afterwards is written as it ended"
#[test]
fn a_run_whose_process_stands_is_left_to_end_itself() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let living = record.begin_test_run(&test_run("/living", own_pid())).unwrap();

  record.begin_test_run(&test_run("/another", own_pid())).unwrap();

  assert_eq!(record.test_run(living.id).unwrap().unwrap().state, TestRunState::Running);
  assert_eq!(ended_events(&record), 0);

  let ended = record
    .end_test_run(
      living.id,
      &TestRunEnd {
        state: TestRunState::Passed,
        passed_count: 4,
        failed_count: 0,
        skipped_count: 1,
        ended_at: living.started_at + 5,
      },
    )
    .unwrap()
    .expect("the run stands");

  assert_eq!(
    (ended.state, ended.ended_at, ended.passed_count),
    (TestRunState::Passed, Some(living.started_at + 5), 4)
  );
}

// "a deployment the record holds `running` whose process is gone is ended as it is written to again, with
// its own change event"
#[test]
fn a_deployment_whose_process_went_is_ended_killed_with_its_own_change_event() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let at = bmo_testbed_core::queue::now_ms();
  let gone = record.write_deployment(&deployment(GONE_PID, at, DeploymentState::Running)).unwrap();

  // The writing that made the deployment leaves it standing: what is matched is what stood before.
  assert_eq!(kinds(&record, 0), vec![EventKind::DeploymentCreated]);

  let living = record
    .write_deployment(&deployment(own_pid(), at + 1, DeploymentState::Running))
    .unwrap();

  let ended = record.deployment(gone.id).unwrap().expect("the deployment stands");

  assert_eq!(ended.state, DeploymentState::Killed);
  assert!(ended.ended_at.is_some());
  // Its commit and its unit are what the row held, and the sentence beside its outcome is the record's.
  assert_eq!((ended.commit.as_deref(), ended.pid), (Some("abc123"), GONE_PID));
  assert_eq!(ended.reason.as_deref(), Some(RECORD.lines.deployment_killed.as_str()));
  assert_eq!(
    kinds(&record, 0),
    vec![EventKind::DeploymentCreated, EventKind::DeploymentChanged, EventKind::DeploymentCreated]
  );

  // A deployment the match ended is under way no longer; the one whose process stands is.
  assert_eq!(
    record
      .deployments_under_way("repository")
      .unwrap()
      .iter()
      .map(|one| one.id)
      .collect::<Vec<_>>(),
    vec![living.id]
  );

  // Ended once: every later writing finds the match has nothing left to end.
  record
    .post_event(EventKind::QueueChanged, &serde_json::json!({ "name": "wide" }))
    .unwrap();

  assert_eq!(changed_events(&record), 1);
  assert_eq!(record.deployment(gone.id).unwrap().unwrap().state, DeploymentState::Killed);
}

// "the machine's mark, not its number alone, says whose deployment a row stands for: a number the machine
// has since given another process carries no deployment of the one that held it first"
#[test]
fn a_deployment_whose_number_the_machine_has_taken_up_again_is_nobody_s() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let at = bmo_testbed_core::queue::now_ms();
  let stood = record.write_deployment(&deployment(own_pid(), at, DeploymentState::Running)).unwrap();

  // The process the record was begun for stands under its own number, and carries the deployment.
  assert_eq!(record.deployment(stood.id).unwrap().unwrap().state, DeploymentState::Running);

  drop(record);

  // The number has gone to another process of the same boot: the machine still stands under it, the
  // deployment's process does not.
  let taken_up = rusqlite::Connection::open(record_path(dir.path())).unwrap();

  taken_up
    .execute(
      "UPDATE deployments SET process_start = ?1 WHERE id = ?2",
      rusqlite::params![format!("{} 1", bmo_testbed_core::process::boot_mark()), stood.id],
    )
    .unwrap();
  drop(taken_up);

  let mut record = Record::open(dir.path()).unwrap();

  // Read before the match, the deployment is gone; the line of ones under way holds none of it.
  assert_eq!(record.deployment(stood.id).unwrap().unwrap().state, DeploymentState::Gone);
  assert!(record.deployments_under_way("repository").unwrap().is_empty());

  record.write_deployment(&deployment(own_pid(), at + 1, DeploymentState::Live)).unwrap();

  let ended = record.deployment(stood.id).unwrap().expect("the deployment stands");

  // The machine stood the while, so it saw the deployment's process go.
  assert_eq!(ended.state, DeploymentState::Killed);
  assert_eq!(ended.reason.as_deref(), Some(RECORD.lines.deployment_killed.as_str()));
  assert!(ended.ended_at.is_some_and(|ended| ended >= at));
}

// "a record file that stands short of the shape its readers ask is brought up to it as it is opened"
#[test]
fn a_record_file_short_of_the_mark_columns_is_brought_up_as_it_is_opened() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let begun = record.begin_test_run(&test_run("/checkout", own_pid())).unwrap();
  let stood = record
    .write_deployment(&deployment(own_pid(), bmo_testbed_core::queue::now_ms(), DeploymentState::Running))
    .unwrap();

  drop(record);

  // The shape an earlier revision made: the same tables, with nothing beside the member.
  let earlier = rusqlite::Connection::open(record_path(dir.path())).unwrap();

  earlier.execute("ALTER TABLE test_runs DROP COLUMN process_start", []).unwrap();
  earlier.execute("ALTER TABLE deployments DROP COLUMN process_start", []).unwrap();
  drop(earlier);

  let reopened = Record::open(dir.path()).unwrap();

  // The columns the readers ask for stand again, and what the earlier shape wrote reads as it does now.
  assert_eq!(reopened.test_run(begun.id).unwrap().unwrap().state, TestRunState::Running);
  assert_eq!(reopened.test_runs(&TestRunsQuery::default()).unwrap().items.len(), 1);
  assert_eq!(reopened.deployment(stood.id).unwrap().unwrap().state, DeploymentState::Running);
  assert_eq!(reopened.deployments_under_way("repository").unwrap().len(), 1);
}

// "what a passed change check's test steps took": read back for the repository under either of its names, and
// gone past the days kept
#[test]
fn test_times_are_read_under_either_name_and_go_past_the_days_kept() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let now = bmo_testbed_core::queue::now_ms();
  let time = |repository: &str, at: i64| TestTime {
    repository: repository.to_owned(),
    commit: "c".repeat(40),
    step: "cargo test".to_owned(),
    seconds: 12.5,
    at,
  };
  let past = now - (RECORD.keep_days + 1) * 24 * 60 * 60 * 1000;

  record
    .write_test_times(&[
      time("bmo-sample", now),
      time("sample", now),
      time("sample", past),
      time("other", now),
    ])
    .unwrap();

  let kept = [time("bmo-sample", now), time("sample", now)];

  assert_eq!(record.test_times("sample").unwrap(), kept);
  assert_eq!(record.test_times("bmo-sample").unwrap(), kept);
}

// "A close is recorded and kept as long as the other records": read back as written, newest first from a moment,
// and gone once a write finds it past the policy's days.
#[test]
fn a_close_reads_back_as_written_until_it_is_past_the_days_kept() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let close = CloseRecord {
    outcome: CloseOutcome::Refused,
    repositories: vec![ClosedRepository {
      name: "shop".to_owned(),
      base: Some("a".to_owned()),
      landed: None,
    }],
    rounds: vec![CloseRound {
      onto: RoundOnto::Ahead,
      started_at: 1,
      ended_at: 2,
      outcome: RoundOutcome::Failed,
      spent_ms: Some(5),
      waited_ms: None,
    }],
    waited_ms: 3,
    waits: vec![CloseWait {
      scope: None,
      checkout: "/ahead".to_owned(),
      repositories: vec!["shop".to_owned()],
      why: Why::Held,
      waited_ms: 2,
    }],
  };
  // A close recorded before the waits were kept reads with none.
  let older = r#"{"outcome":"landed","repositories":[],"rounds":[],"waitedMs":0}"#;

  assert!(serde_json::from_str::<CloseRecord>(older).unwrap().waits.is_empty());
  let now = bmo_testbed_core::queue::now_ms();
  let old = now - (RECORD.keep_days + 1) * 24 * HOUR;
  let read = |record: &Record, since: i64| -> Vec<(i64, CloseRecord)> {
    record.closes(since).unwrap().into_iter().map(|one| (one.at, one.close)).collect()
  };

  record.write_close(&close, now - HOUR).unwrap();
  record.write_close(&close, now).unwrap();

  assert_eq!(read(&record, 0), [(now, close.clone()), (now - HOUR, close.clone())]);
  assert_eq!(read(&record, now), [(now, close.clone())]);

  record.write_close(&close, old).unwrap();

  assert_eq!(read(&record, 0).len(), 2);
}

// A running run takes its steps and long tests as they come and answers them by checkout or unit; an ended one
// takes no more, and a run written before the record held them reads with none.
#[test]
fn a_running_run_answers_its_steps_and_long_tests_by_checkout_and_unit() {
  let dir = tempfile::tempdir().unwrap();
  let mut record = Record::open(dir.path()).unwrap();
  let pid = i64::from(std::process::id());
  let now = bmo_testbed_core::queue::now_ms();
  let run = record
    .begin_test_run(&TestRun {
      unit_name: Some("deploy-unit".to_owned()),
      ..test_run("/work/one", pid)
    })
    .unwrap();
  let step = StepSeen {
    name: "lint".to_owned(),
    exit_code: None,
    waited_ms: None,
    spent_ms: None,
    started_at: now,
    ended_at: None,
  };
  let slow = LongSeen {
    name: "a::slow".to_owned(),
    seconds: 60,
    since: Some(now - 90_000),
  };

  record.progress_test_run(run.id, &[step], &[slow]).unwrap();

  let asked = ["/work/one".to_owned()];

  for page in [
    record.test_runs_of(&asked, None, None).unwrap(),
    record.test_runs_of(&[], Some("deploy-unit"), Some(now + 60_000)).unwrap(),
  ] {
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].steps[0].state, StepState::Running);
    assert!(page.items[0].long_tests[0].seconds >= 90);
  }

  assert!(record.test_runs_of(&["/work/two".to_owned()], None, None).unwrap().items.is_empty());

  record
    .end_test_run(
      run.id,
      &TestRunEnd {
        state: TestRunState::Passed,
        passed_count: 1,
        failed_count: 0,
        skipped_count: 0,
        ended_at: now + 1,
      },
    )
    .unwrap();
  record.progress_test_run(run.id, &[], &[]).unwrap();

  let ended = record.test_run(run.id).unwrap().unwrap();

  assert_eq!((ended.steps.len(), ended.long_tests[0].running_since), (1, None));
  assert!(record.test_runs_of(&asked, None, Some(now + 60_000)).unwrap().items.is_empty());

  let mut older = serde_json::to_value(&ended).unwrap();
  let fields = older.as_object_mut().unwrap();

  fields.remove("steps");
  fields.remove("longTests");

  let older: TestRun = serde_json::from_value(older).unwrap();

  assert!(older.steps.is_empty() && older.long_tests.is_empty());
}
