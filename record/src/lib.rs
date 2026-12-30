//! The record (docs/boundary.md, 「The record」): one SQLite file under the data root's `testbed/` that every
//! verb writes and the HTTP service reads. It holds the test runs, the deployments with their log lines,
//! the restarts, the gates' passes a deployment reads, the test times a change check reads, the closes,
//! and an event for each change of the members among them, each member kept in the shape the client answers
//! it in. Every write that makes or changes a member writes its event in the same transaction, a running test
//! run's steps and long tests alone excepted, so the stream never tells of a change the collections do not hold. As it is written to, the record is matched to the
//! machine's processes: a test run or a deployment its own process never ended is ended there, with its own
//! event.
//!
//! Each process opens its own connection; SQLite's write-ahead log lets the service read while a verb
//! writes, and a writer meeting another's lock waits the policy's milliseconds for it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_client::{
  Deployment, DeploymentState, Event, EventKind, LogLine, LongTest, Page, PageQuery, Restart,
  RestartsQuery, SeenCheckout, StepState, TestRun, TestRunState, TestRunsQuery, TestStep,
};
use bmo_testbed_core::close_wait::CloseWait;
use bmo_testbed_core::declaration::name_forms;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::record::RECORD;
use bmo_testbed_core::process::{
  ProcessLoss, boot_mark, boot_started_ms, process_loss, process_mark, process_named,
};
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::witness::{LongSeen, StepSeen};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// How long a writer or a reader waits for a lock another one holds. SQLite's busy handler is told a span and
/// counts it in an `int` of milliseconds, so this is the longest it can be told: a writer waits for the holder
/// to let go.
const LOCK_WAIT: Duration = Duration::from_millis(i32::MAX as u64);

const SCHEMA: &str = "
  PRAGMA journal_mode = WAL;
  CREATE TABLE IF NOT EXISTS test_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    checkout TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    process_start TEXT,
    member TEXT NOT NULL
  );
  CREATE INDEX IF NOT EXISTS test_runs_by_checkout ON test_runs (checkout, id);
  CREATE INDEX IF NOT EXISTS test_runs_still_running ON test_runs (json_extract(member, '$.state'))
    WHERE json_extract(member, '$.state') = 'running';
  CREATE TABLE IF NOT EXISTS deployments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pid INTEGER NOT NULL,
    started_at INTEGER NOT NULL,
    process_start TEXT,
    member TEXT NOT NULL
  );
  CREATE INDEX IF NOT EXISTS deployments_by_run ON deployments (pid, started_at);
  CREATE TABLE IF NOT EXISTS log_lines (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    deployment_id INTEGER NOT NULL,
    at INTEGER NOT NULL,
    text TEXT NOT NULL
  );
  CREATE INDEX IF NOT EXISTS log_lines_by_deployment ON log_lines (deployment_id, id);
  CREATE TABLE IF NOT EXISTS restarts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    unit_name TEXT NOT NULL,
    deployment_id INTEGER NOT NULL,
    at INTEGER NOT NULL,
    reason TEXT NOT NULL
  );
  CREATE INDEX IF NOT EXISTS restarts_by_unit ON restarts (unit_name, id);
  CREATE TABLE IF NOT EXISTS gate_passes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    repository TEXT NOT NULL,
    git_commit TEXT NOT NULL,
    range_from TEXT NOT NULL,
    heads TEXT NOT NULL,
    toolchains TEXT NOT NULL,
    machine TEXT NOT NULL,
    at INTEGER NOT NULL
  );
  CREATE INDEX IF NOT EXISTS gate_passes_by_commit ON gate_passes (repository, git_commit, id);
  CREATE TABLE IF NOT EXISTS test_times (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    repository TEXT NOT NULL,
    git_commit TEXT NOT NULL,
    step TEXT NOT NULL,
    seconds REAL NOT NULL,
    at INTEGER NOT NULL
  );
  CREATE INDEX IF NOT EXISTS test_times_by_repository ON test_times (repository);
  CREATE TABLE IF NOT EXISTS closes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    member TEXT NOT NULL
  );
  CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    at INTEGER NOT NULL,
    data TEXT NOT NULL
  );
";

/// One close as it said it ended (docs/boundary.md, 「`close-queue`」).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseRecord {
  pub outcome: CloseOutcome,
  pub repositories: Vec<ClosedRepository>,
  pub rounds: Vec<CloseRound>,
  /// How long it waited in line.
  pub waited_ms: i64,
  /// The closes it waited behind; a close recorded before these were kept has none.
  #[serde(default)]
  pub waits: Vec<CloseWait>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseOutcome {
  Landed,
  Refused,
  /// Its queue ended without it saying how it ended.
  Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedRepository {
  pub name: String,
  /// The commit its work stood on as it ended, none where it stopped without saying, and the commit that
  /// landed, none where it did not.
  pub base: Option<String>,
  pub landed: Option<String>,
}

/// One run of the close's check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseRound {
  pub onto: RoundOnto,
  pub started_at: i64,
  pub ended_at: i64,
  pub outcome: RoundOutcome,
  /// The check's own `spentMs` and `waitedMs`, none where it did not answer.
  pub spent_ms: Option<i64>,
  pub waited_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoundOnto {
  Main,
  Ahead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoundOutcome {
  Passed,
  Failed,
  Voided,
}

/// A close as the record holds it, with when it was written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecordedClose {
  pub at: i64,
  #[serde(flatten)]
  pub close: CloseRecord,
}

/// The record's file under a data root.
pub fn record_path(data_root: &Path) -> PathBuf {
  data_root.join("testbed").join(&RECORD.dir).join(&RECORD.file)
}

// The file whose exclusive lock an opener holds while it sets the record up: the record's own path with
// `.lock` after it.
fn setup_lock_path(record: &Path) -> PathBuf {
  let mut name = record.as_os_str().to_owned();

  name.push(".lock");
  PathBuf::from(name)
}

// A column the shape above asks for that a file an earlier revision made does not hold is added as the
// record is opened, under the lock that sets a fresh one up (docs/boundary.md, 「The record」). SQLite
// takes no parameter for a table or a column name, so both are written into the statement: every call
// names a table and a column of the record's own, never anything a caller gives.
fn add_column(connection: &Connection, table: &str, column: &str, kind: &str) -> Result<(), String> {
  let mut held = connection.prepare(&format!("PRAGMA table_info({table})")).map_err(failed)?;
  let standing = held
    .query_map([], |row| row.get::<_, String>(1))
    .map_err(failed)?
    .flatten()
    .any(|name| name == column);

  if standing {
    return Ok(());
  }

  connection
    .execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"), [])
    .map(|_| ())
    .map_err(failed)
}

/// Says on standard error that the record was not written, and nothing more: a verb never stops over it.
pub fn say_unwritten(why: &str) {
  eprintln!("{}", fill_marks(&RECORD.lines.unwritten, &[("why", why)]));
}

/// A page's limit: the query's, the policy's default where it names none, never past the ceiling.
fn limit_of(asked: Option<i64>) -> i64 {
  asked.unwrap_or(RECORD.default_limit).clamp(1, RECORD.limit_ceiling)
}

fn failed(why: impl std::fmt::Display) -> String {
  why.to_string()
}

fn member_of<T: DeserializeOwned>(text: &str) -> Result<T, String> {
  serde_json::from_str(text).map_err(failed)
}

fn text_of(member: &impl Serialize) -> Result<String, String> {
  serde_json::to_string(member).map_err(failed)
}

/// A test run as it reads now: one still running whose process is gone is gone, until the next writing
/// matches it to the machine and ends it; one whose log no longer stands names no log.
fn test_run_now(mut run: TestRun, process_start: Option<&str>) -> TestRun {
  if run.state == TestRunState::Running {
    time_long_tests(&mut run, now_ms());
  }

  if run.state == TestRunState::Running && !process_named(run.pid, process_start, run.started_at) {
    run.state = TestRunState::Gone;
  }
  // A log removed since the run, by the prune or by `delete-log`, is named by no reader.
  if !run.log_path.is_empty() && !Path::new(&run.log_path).is_file() {
    run.log_path.clear();
  }
  run
}

/// A deployment as it reads now: one still running whose process is gone is gone, until the next writing
/// matches it to the machine and ends it.
fn deployment_now(mut deployment: Deployment, process_start: Option<&str>) -> Deployment {
  if deployment.state == DeploymentState::Running
    && !process_named(deployment.pid, process_start, deployment.started_at)
  {
    deployment.state = DeploymentState::Gone;
  }
  deployment
}

/// A page out of one more row than the limit asked: the rows up to the limit, and whether one stood past.
fn paged<T>(mut items: Vec<T>, limit: i64) -> Page<T> {
  let more = items.len() as i64 > limit;

  items.truncate(limit as usize);
  Page { items, more }
}

/// What a resume of the events asked for.
pub enum EventsRead {
  /// The events after the number, of the kinds named (every kind where none is), up to the limit.
  Page(Page<Event>),
  /// Events after the number asked from have gone past the window; the number is the last of them.
  Gone(i64),
}

/// One connection to the record.
pub struct Record {
  connection: Connection,
}

impl Record {
  /// The record under a data root, made where it does not stand yet.
  pub fn open(data_root: &Path) -> Result<Self, String> {
    Self::open_file(&record_path(data_root))
  }

  /// The record at a file, made where it does not stand yet.
  pub fn open_file(path: &Path) -> Result<Self, String> {
    if let Some(dir) = path.parent() {
      std::fs::create_dir_all(dir).map_err(failed)?;
    }

    let connection = Connection::open(path).map_err(failed)?;

    connection.busy_timeout(LOCK_WAIT).map_err(failed)?;

    // Turning a fresh file into write-ahead-log mode takes it whole, and SQLite answers busy at once, past the
    // busy timeout, to a connection whose wait could deadlock with another doing the same; so the record is set
    // up by one opener at a time, under an exclusive lock on the file beside it, held until the schema stands.
    let setup = std::fs::OpenOptions::new()
      .create(true)
      .truncate(false)
      .write(true)
      .open(setup_lock_path(path))
      .map_err(failed)?;

    setup.lock().map_err(failed)?;
    connection.execute_batch(SCHEMA).map_err(failed)?;
    add_column(&connection, "test_runs", "process_start", "TEXT")?;
    add_column(&connection, "deployments", "process_start", "TEXT")?;
    drop(setup);

    Ok(Self { connection })
  }

  // A write's transaction takes the write lock as it begins, waiting the busy timeout for another writer, so it is
  // never refused at once for having read before it wrote. What stands in the record is matched to the machine's
  // processes first, so a run or a deployment its own process never ended is ended before anything new is
  // written beside it.
  fn writing<T>(&mut self, write: impl FnOnce(&Transaction<'_>) -> Result<T, String>) -> Result<T, String> {
    let transaction = self
      .connection
      .transaction_with_behavior(TransactionBehavior::Immediate)
      .map_err(failed)?;
    let now = now_ms();

    reconcile_runs(&transaction, now)?;
    reconcile_deployments(&transaction, now)?;

    let written = write(&transaction)?;

    prune(&transaction, now)?;
    transaction.commit().map_err(failed)?;

    Ok(written)
  }

  /// A test run begun: written with its own id and as running, with its `test-run.created` event, and beside
  /// it the machine's mark for the process that is to end it.
  pub fn begin_test_run(&mut self, run: &TestRun) -> Result<TestRun, String> {
    self.writing(|transaction| {
      transaction
        .execute(
          "INSERT INTO test_runs (checkout, started_at, process_start, member) VALUES (?1, ?2, ?3, '{}')",
          params![run.checkout, run.started_at, process_mark(run.pid)],
        )
        .map_err(failed)?;

      let begun = TestRun {
        id: transaction.last_insert_rowid(),
        state: TestRunState::Running,
        ended_at: None,
        ..run.clone()
      };

      write_test_run(transaction, &begun)?;
      post(transaction, EventKind::TestRunCreated, &begun)?;
      Ok(begun)
    })
  }

  /// What a running test run has seen of its steps and long tests, written over what stood; no event, and
  /// nothing for a run that has ended.
  pub fn progress_test_run(
    &mut self,
    id: i64,
    steps: &[StepSeen],
    long_tests: &[LongSeen],
  ) -> Result<(), String> {
    self.writing(|transaction| {
      let Some(standing) = read_test_run(transaction, id)? else {
        return Ok(());
      };

      if standing.run.state != TestRunState::Running {
        return Ok(());
      }

      let steps = steps.iter().map(step_member).collect();
      let long_tests = long_tests
        .iter()
        .map(|one| LongTest {
          name: one.name.clone(),
          seconds: one.seconds,
          running_since: one.since,
        })
        .collect();

      write_test_run(
        transaction,
        &TestRun {
          steps,
          long_tests,
          ..standing.run
        },
      )
    })
  }

  /// The test runs of these checkouts and those in this unit, newest first: every one still running, and those
  /// begun at `since` or later, as many as a page holds at most.
  pub fn test_runs_of(
    &self,
    checkouts: &[String],
    unit: Option<&str>,
    since: Option<i64>,
  ) -> Result<Page<TestRun>, String> {
    let limit = limit_of(None);
    let checkouts = text_of(&checkouts)?;
    let mut statement = self
      .connection
      .prepare(
        "SELECT member, process_start FROM test_runs
          WHERE (checkout IN (SELECT value FROM json_each(?1)) OR json_extract(member, '$.unitName') = ?2)
            AND (?3 IS NULL OR started_at >= ?3 OR json_extract(member, '$.state') = 'running')
          ORDER BY (json_extract(member, '$.state') = 'running') DESC, id DESC LIMIT ?4",
      )
      .map_err(failed)?;
    let rows = statement
      .query_map(params![checkouts, unit, since, limit + 1], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
      })
      .map_err(failed)?;
    let mut items = Vec::new();

    for row in rows {
      let (member, process_start) = row.map_err(failed)?;

      items.push(run_row(&member, process_start.as_deref())?.now());
    }

    let more = items.len() > limit as usize;

    items.truncate(limit as usize);
    Ok(Page { items, more })
  }

  /// A test run ended with its state and counts, with its `test-run.ended` event. A run the record no
  /// longer holds is none.
  pub fn end_test_run(&mut self, id: i64, end: &TestRunEnd) -> Result<Option<TestRun>, String> {
    self.writing(|transaction| {
      let Some(standing) = read_test_run(transaction, id)? else {
        return Ok(None);
      };
      let mut ended = TestRun {
        state: end.state,
        passed_count: end.passed_count,
        failed_count: end.failed_count,
        skipped_count: end.skipped_count,
        ended_at: Some(end.ended_at),
        ..standing.run
      };

      time_long_tests(&mut ended, end.ended_at);

      for test in &mut ended.long_tests {
        test.running_since = None;
      }

      write_test_run(transaction, &ended)?;
      post(transaction, EventKind::TestRunEnded, &ended)?;
      Ok(Some(ended))
    })
  }

  /// One test run, as it reads now.
  pub fn test_run(&self, id: i64) -> Result<Option<TestRun>, String> {
    Ok(read_test_run(&self.connection, id)?.map(RunRow::now))
  }

  /// The test runs, newest first, older than the cursor, of one checkout where the query names one.
  pub fn test_runs(&self, query: &TestRunsQuery) -> Result<Page<TestRun>, String> {
    let limit = limit_of(query.limit);
    let mut statement = self
      .connection
      .prepare(
        "SELECT member, process_start FROM test_runs
          WHERE id < ?1 AND (?2 IS NULL OR checkout = ?2) ORDER BY id DESC LIMIT ?3",
      )
      .map_err(failed)?;
    let rows = statement
      .query_map(params![query.after.unwrap_or(i64::MAX), query.checkout, limit + 1], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
      })
      .map_err(failed)?;
    let mut items = Vec::new();

    for row in rows {
      let (member, process_start) = row.map_err(failed)?;
      items.push(run_row(&member, process_start.as_deref())?.now());
    }

    Ok(paged(items, limit))
  }

  /// The run of a repository's whole suite a deployment's gate takes in place of its own (docs/deploy.md,
  /// 「What the deploy run does, in order」): the one `last_suite` answers, where it passed.
  pub fn passed_suite(&self, repository: &str, commit: &str) -> Result<Option<TestRun>, String> {
    let run = self.last_suite(repository, commit)?;

    Ok(run.filter(|run| run.state == TestRunState::Passed))
  }

  /// The newest test run of kind `suite` of the repository, whole, begun on the commit from a clean tree
  /// however long ago, as it reads now, whatever its state. A run whose commit, wholeness or tree the record
  /// does not hold is none of them. The repository is its own whichever of its two names, with and without a
  /// leading `bmo-`, its rows were written under.
  pub fn last_suite(&self, repository: &str, commit: &str) -> Result<Option<TestRun>, String> {
    let (prefixed, bare) = name_forms(repository);
    let member: Option<(String, Option<String>)> = self
      .connection
      .query_row(
        "SELECT member, process_start FROM test_runs
          WHERE json_extract(member, '$.kind') = 'suite'
            AND json_extract(member, '$.repositoryName') IN (?1, ?2)
            AND json_extract(member, '$.commit') = ?3
            AND json_extract(member, '$.whole') = 1
            AND json_extract(member, '$.clean') = 1
          ORDER BY id DESC LIMIT 1",
        params![prefixed, bare, commit],
        |row| Ok((row.get(0)?, row.get(1)?)),
      )
      .optional()
      .map_err(failed)?;
    let Some((member, process_start)) = member else {
      return Ok(None);
    };

    Ok(Some(run_row(&member, process_start.as_deref())?.now()))
  }

  /// The newest run of a change check over several checkouts of one repository begun on the commit from a
  /// clean tree, as it reads now: only one that recorded the checkouts its set saw, since a reader tells a
  /// pass by what the set stood on (docs/boundary.md, 「`passed`」). None where no such run stands, or where
  /// that run did not pass. Browser files the run left out stay owed by the checkout's next check. The repository is its own whichever of its two names its rows were written under.
  pub fn passed_check(&self, repository: &str, commit: &str) -> Result<Option<TestRun>, String> {
    let (prefixed, bare) = name_forms(repository);
    let member: Option<(String, Option<String>)> = self
      .connection
      .query_row(
        "SELECT member, process_start FROM test_runs
          WHERE json_extract(member, '$.kind') = 'check'
            AND json_extract(member, '$.repositoryName') IN (?1, ?2)
            AND json_extract(member, '$.commit') = ?3
            AND json_extract(member, '$.clean') = 1
            AND json_type(member, '$.set') = 'array'
          ORDER BY id DESC LIMIT 1",
        params![prefixed, bare, commit],
        |row| Ok((row.get(0)?, row.get(1)?)),
      )
      .optional()
      .map_err(failed)?;
    let Some((member, process_start)) = member else {
      return Ok(None);
    };
    let run = run_row(&member, process_start.as_deref())?.now();

    Ok((run.state == TestRunState::Passed).then_some(run))
  }

  /// The newest clean run of kind `check` of one checkout of the repository that passed, as the commit it
  /// stood on and what its set saw of it: what a later check of the checkout stands on
  /// (docs/checks.md, 「The change check over several checkouts」). None where no such run stands, or where the
  /// newest one did not record the trees it read.
  pub fn last_passed_check(
    &self,
    repository: &str,
    checkout: &str,
  ) -> Result<Option<SeenCheckout>, String> {
    let (prefixed, bare) = name_forms(repository);
    let member: Option<String> = self
      .connection
      .query_row(
        "SELECT member FROM test_runs
          WHERE checkout = ?3
            AND json_extract(member, '$.kind') = 'check'
            AND json_extract(member, '$.repositoryName') IN (?1, ?2)
            AND json_extract(member, '$.state') = 'passed'
            AND json_extract(member, '$.clean') = 1
            AND json_type(member, '$.set') = 'array'
          ORDER BY id DESC LIMIT 1",
        params![prefixed, bare, checkout],
        |row| row.get(0),
      )
      .optional()
      .map_err(failed)?;
    let Some(member) = member else {
      return Ok(None);
    };
    let run: TestRun = member_of(&member)?;

    Ok(run.set.into_iter().flatten().find(|seen| {
      [&prefixed, &bare].contains(&&seen.repository)
        && Some(&seen.head) == run.commit.as_ref()
        && seen.trees.is_some()
    }))
  }

  /// The checkouts whose run of kind `check`, begun at `since` or later, passed from a clean tree: what a close
  /// stands on while it waits to land.
  pub fn passed_checkouts(&self, since: i64) -> Result<Vec<String>, String> {
    let mut statement = self
      .connection
      .prepare(
        "SELECT DISTINCT checkout FROM test_runs
          WHERE started_at >= ?1
            AND json_extract(member, '$.kind') = 'check'
            AND json_extract(member, '$.state') = 'passed'
            AND json_extract(member, '$.clean') = 1
            AND json_type(member, '$.set') = 'array'",
      )
      .map_err(failed)?;
    let checkouts = statement.query_map(params![since], |row| row.get(0)).map_err(failed)?;

    checkouts.collect::<Result<_, _>>().map_err(failed)
  }

  /// A gate's pass written as it stands (docs/boundary.md, 「The record」); no event tells of it.
  pub fn write_gate_pass(&mut self, pass: &GatePass) -> Result<(), String> {
    self.writing(|transaction| {
      transaction
        .execute(
          "INSERT INTO gate_passes (repository, git_commit, range_from, heads, toolchains, machine, at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
          params![
            pass.ground.repository,
            pass.ground.commit,
            pass.ground.since.as_deref().unwrap_or_default(),
            pass.ground.heads.join("\n"),
            pass.ground.toolchains,
            pass.machine.as_deref().unwrap_or_default(),
            pass.at,
          ],
        )
        .map_err(failed)?;
      Ok(())
    })
  }

  /// A close that ended, written at `at`; no event tells of it.
  pub fn write_close(&mut self, close: &CloseRecord, at: i64) -> Result<(), String> {
    let member = text_of(close)?;

    self.writing(|transaction| {
      transaction
        .execute("INSERT INTO closes (at, member) VALUES (?1, ?2)", params![at, member])
        .map_err(failed)?;
      Ok(())
    })
  }

  /// The closes written since a moment, newest first.
  pub fn closes(&self, since: i64) -> Result<Vec<RecordedClose>, String> {
    let mut statement = self
      .connection
      .prepare("SELECT at, member FROM closes WHERE at >= ?1 ORDER BY at DESC, id DESC")
      .map_err(failed)?;
    let rows = statement
      .query_map(params![since], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
      .map_err(failed)?;

    rows
      .map(|row| {
        let (at, member) = row.map_err(failed)?;

        Ok(RecordedClose {
          at,
          close: member_of(&member)?,
        })
      })
      .collect()
  }

  /// What a passed change check's test steps took, written as they stand; no event tells of them.
  pub fn write_test_times(&mut self, times: &[TestTime]) -> Result<(), String> {
    self.writing(|transaction| {
      for one in times {
        transaction
          .execute(
            "INSERT INTO test_times (repository, git_commit, step, seconds, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![one.repository, one.commit, one.step, one.seconds, one.at],
          )
          .map_err(failed)?;
      }

      Ok(())
    })
  }

  /// Every test time of a repository, in the order written. The repository is its own whichever of its two
  /// names, with and without a leading `bmo-`, its rows were written under.
  pub fn test_times(&self, repository: &str) -> Result<Vec<TestTime>, String> {
    let (prefixed, bare) = name_forms(repository);
    let mut statement = self
      .connection
      .prepare(
        "SELECT repository, git_commit, step, seconds, at FROM test_times
          WHERE repository IN (?1, ?2) ORDER BY id",
      )
      .map_err(failed)?;
    let rows = statement
      .query_map(params![prefixed, bare], |row| {
        Ok(TestTime {
          repository: row.get(0)?,
          commit: row.get(1)?,
          step: row.get(2)?,
          seconds: row.get(3)?,
          at: row.get(4)?,
        })
      })
      .map_err(failed)?;

    rows.collect::<Result<_, _>>().map_err(failed)
  }

  /// The newest gate's pass on exactly the ground given, written no earlier than the moment given; none where
  /// none stands (docs/deploy.md, 「What the deploy run does, in order」, step 3). The ground's repository is
  /// its own whichever of its two names, with and without a leading `bmo-`, the pass was written under.
  pub fn gate_passed(&self, ground: &GateGround, since: i64) -> Result<Option<GatePass>, String> {
    let (prefixed, bare) = name_forms(&ground.repository);
    self
      .connection
      .query_row(
        "SELECT machine, at FROM gate_passes
          WHERE repository IN (?1, ?2) AND git_commit = ?3 AND range_from = ?4 AND heads = ?5
            AND toolchains = ?6 AND at >= ?7
          ORDER BY id DESC LIMIT 1",
        params![
          prefixed,
          bare,
          ground.commit,
          ground.since.as_deref().unwrap_or_default(),
          ground.heads.join("\n"),
          ground.toolchains,
          since,
        ],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
      )
      .optional()
      .map_err(failed)
      .map(|found| {
        found.map(|(machine, at)| GatePass {
          ground: ground.clone(),
          machine: (!machine.is_empty()).then_some(machine),
          at,
        })
      })
  }

  /// The deployment a run began, by the process that began it and when; none where the record holds none.
  pub fn deployment_of(&self, pid: i64, started_at: i64) -> Result<Option<i64>, String> {
    self
      .connection
      .query_row(
        "SELECT id FROM deployments WHERE pid = ?1 AND started_at = ?2 ORDER BY id DESC LIMIT 1",
        params![pid, started_at],
        |row| row.get(0),
      )
      .optional()
      .map_err(failed)
  }

  /// A deployment written as it stands now: made, with its `deployment.created` event and beside it the
  /// machine's mark for the process running it, where no deployment of its run stands yet, or else written
  /// over that one, with a `deployment.changed` event. Its id is the record's own.
  pub fn write_deployment(&mut self, deployment: &Deployment) -> Result<Deployment, String> {
    let standing = self.deployment_of(deployment.pid, deployment.started_at)?;

    self.writing(|transaction| {
      let (id, kind) = match standing {
        Some(id) => (id, EventKind::DeploymentChanged),
        None => {
          transaction
            .execute(
              "INSERT INTO deployments (pid, started_at, process_start, member) VALUES (?1, ?2, ?3, '{}')",
              params![deployment.pid, deployment.started_at, process_mark(deployment.pid)],
            )
            .map_err(failed)?;
          (transaction.last_insert_rowid(), EventKind::DeploymentCreated)
        }
      };
      let written = Deployment {
        id,
        ..deployment.clone()
      };

      write_deployment_member(transaction, &written)?;
      post(transaction, kind, &written)?;
      Ok(written)
    })
  }

  /// One deployment, as it reads now.
  pub fn deployment(&self, id: i64) -> Result<Option<Deployment>, String> {
    let row: Option<(String, Option<String>)> = self
      .connection
      .query_row("SELECT member, process_start FROM deployments WHERE id = ?1", params![id], |row| {
        Ok((row.get(0)?, row.get(1)?))
      })
      .optional()
      .map_err(failed)?;

    row
      .map(|(member, process_start)| {
        deployment_row(&member, process_start.as_deref()).map(DeploymentRow::now)
      })
      .transpose()
  }

  /// The deployments, newest first, older than the cursor.
  pub fn deployments(&self, query: &PageQuery) -> Result<Page<Deployment>, String> {
    let limit = limit_of(query.limit);
    let mut statement = self
      .connection
      .prepare("SELECT member, process_start FROM deployments WHERE id < ?1 ORDER BY id DESC LIMIT ?2")
      .map_err(failed)?;
    let rows = statement
      .query_map(params![query.after.unwrap_or(i64::MAX), limit + 1], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
      })
      .map_err(failed)?;
    let mut items = Vec::new();

    for row in rows {
      let (member, process_start) = row.map_err(failed)?;
      items.push(deployment_row(&member, process_start.as_deref())?.now());
    }

    Ok(paged(items, limit))
  }

  /// The deployments of the repository named still under way: written running, their process standing
  /// behind the mark written with them. The repository is its own whichever of its two names, with and
  /// without a leading `bmo-`, its rows were written under.
  pub fn deployments_under_way(&self, repository: &str) -> Result<Vec<Deployment>, String> {
    let (prefixed, bare) = name_forms(repository);
    let mut statement = self
      .connection
      .prepare(
        "SELECT member, process_start FROM deployments
          WHERE json_extract(member, '$.repositoryName') IN (?1, ?2)
            AND json_extract(member, '$.state') = 'running'
          ORDER BY id",
      )
      .map_err(failed)?;
    let rows = statement
      .query_map(params![prefixed, bare], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
      })
      .map_err(failed)?;
    let mut under_way = Vec::new();

    for row in rows {
      let (member, process_start) = row.map_err(failed)?;
      let deployment = deployment_row(&member, process_start.as_deref())?.now();

      if deployment.state == DeploymentState::Running {
        under_way.push(deployment);
      }
    }

    Ok(under_way)
  }

  /// The newest deployment of the repository and the whole commit given that has ended, as it stands now; none
  /// where every one of them still runs or there is none. The repository is its own whichever of its two
  /// names, with and without a leading `bmo-`, its rows were written under.
  pub fn newest_ended_deployment(
    &self,
    repository: &str,
    commit: &str,
  ) -> Result<Option<Deployment>, String> {
    let (prefixed, bare) = name_forms(repository);
    let mut statement = self
      .connection
      .prepare(
        "SELECT member, process_start FROM deployments
          WHERE json_extract(member, '$.repositoryName') IN (?1, ?2)
            AND json_extract(member, '$.commit') = ?3
          ORDER BY id DESC",
      )
      .map_err(failed)?;
    let rows = statement
      .query_map(params![prefixed, bare, commit], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
      })
      .map_err(failed)?;

    for row in rows {
      let (member, process_start) = row.map_err(failed)?;
      let deployment = deployment_row(&member, process_start.as_deref())?.now();

      if deployment.state != DeploymentState::Running {
        return Ok(Some(deployment));
      }
    }

    Ok(None)
  }

  /// One line a deployment said.
  pub fn add_log_line(&mut self, deployment_id: i64, text: &str) -> Result<LogLine, String> {
    let at = now_ms();

    self.writing(|transaction| {
      transaction
        .execute(
          "INSERT INTO log_lines (deployment_id, at, text) VALUES (?1, ?2, ?3)",
          params![deployment_id, at, text],
        )
        .map_err(failed)?;

      Ok(LogLine {
        id: transaction.last_insert_rowid(),
        at,
        text: text.to_owned(),
      })
    })
  }

  /// A deployment's log lines, oldest first, newer than the cursor; none where the deployment is not held.
  pub fn log_lines(&self, deployment_id: i64, query: &PageQuery) -> Result<Option<Page<LogLine>>, String> {
    if self.deployment(deployment_id)?.is_none() {
      return Ok(None);
    }

    let limit = limit_of(query.limit);
    let mut statement = self
      .connection
      .prepare(
        "SELECT id, at, text FROM log_lines WHERE deployment_id = ?1 AND id > ?2 ORDER BY id LIMIT ?3",
      )
      .map_err(failed)?;
    let rows = statement
      .query_map(params![deployment_id, query.after.unwrap_or(0), limit + 1], |row| {
        Ok(LogLine {
          id: row.get(0)?,
          at: row.get(1)?,
          text: row.get(2)?,
        })
      })
      .map_err(failed)?;
    let items = rows.collect::<Result<Vec<_>, _>>().map_err(failed)?;

    Ok(Some(paged(items, limit)))
  }

  /// Why a deployment stops a unit, with its `restart.created` event.
  pub fn add_restart(
    &mut self,
    unit_name: &str,
    deployment_id: i64,
    reason: &str,
  ) -> Result<Restart, String> {
    let at = now_ms();

    self.writing(|transaction| {
      transaction
        .execute(
          "INSERT INTO restarts (unit_name, deployment_id, at, reason) VALUES (?1, ?2, ?3, ?4)",
          params![unit_name, deployment_id, at, reason],
        )
        .map_err(failed)?;

      let restart = Restart {
        id: transaction.last_insert_rowid(),
        unit_name: unit_name.to_owned(),
        deployment_id,
        reason: reason.to_owned(),
        at,
      };

      post(transaction, EventKind::RestartCreated, &restart)?;
      Ok(restart)
    })
  }

  /// The restarts, newest first, older than the cursor, of one unit where the query names one.
  pub fn restarts(&self, query: &RestartsQuery) -> Result<Page<Restart>, String> {
    let limit = limit_of(query.limit);
    let mut statement = self
      .connection
      .prepare(
        "SELECT id, unit_name, deployment_id, reason, at FROM restarts
          WHERE id < ?1 AND (?2 IS NULL OR unit_name = ?2) ORDER BY id DESC LIMIT ?3",
      )
      .map_err(failed)?;
    let rows = statement
      .query_map(params![query.after.unwrap_or(i64::MAX), query.unit_name, limit + 1], |row| {
        Ok(Restart {
          id: row.get(0)?,
          unit_name: row.get(1)?,
          deployment_id: row.get(2)?,
          reason: row.get(3)?,
          at: row.get(4)?,
        })
      })
      .map_err(failed)?;
    let items = rows.collect::<Result<Vec<_>, _>>().map_err(failed)?;

    Ok(paged(items, limit))
  }

  /// An event of the service's own, its data the member as a `GET` answers it now.
  pub fn post_event(&mut self, kind: EventKind, data: &impl Serialize) -> Result<Event, String> {
    self.writing(|transaction| post(transaction, kind, data))
  }

  /// The number of the last event written, or zero where none ever was.
  pub fn last_event_id(&self) -> Result<i64, String> {
    let last: Option<i64> = self
      .connection
      .query_row("SELECT seq FROM sqlite_sequence WHERE name = 'events'", [], |row| row.get(0))
      .optional()
      .map_err(failed)?;

    Ok(last.unwrap_or(0))
  }

  /// The number the window starts after: every event past it is still held, and none before it. The first
  /// event held and the last one ever written are read in one statement, so a first event committed between
  /// two readings cannot leave a held event answered as gone.
  pub fn window_start(&self) -> Result<i64, String> {
    let start: i64 = self
      .connection
      .query_row(
        "SELECT COALESCE((SELECT MIN(id) - 1 FROM events), (SELECT seq FROM sqlite_sequence WHERE name = 'events'), 0)",
        [],
        |row| row.get(0),
      )
      .map_err(failed)?;

    Ok(start)
  }

  /// The events after a number, oldest first, of the kinds named, every kind where none is; or the last
  /// number past the window, where events after the one asked from have gone.
  pub fn events(&self, after: i64, kinds: &[EventKind], limit: Option<i64>) -> Result<EventsRead, String> {
    // The window's start and the events after it are read in one transaction, so a prune committed between
    // the two readings cannot skip away events the answer never tells of.
    let read = self.connection.unchecked_transaction().map_err(failed)?;

    let past = self.window_start()?;

    if after < past {
      return Ok(EventsRead::Gone(past));
    }

    let limit = limit_of(limit);
    let names: Vec<&str> = kinds.iter().map(|kind| kind.name()).collect();
    let wanted = serde_json::to_string(&names).map_err(failed)?;
    let mut statement = read
      .prepare(
        "SELECT id, kind, at, data FROM events
          WHERE id > ?1 AND (?2 = '[]' OR kind IN (SELECT value FROM json_each(?2))) ORDER BY id LIMIT ?3",
      )
      .map_err(failed)?;
    let rows = statement
      .query_map(params![after, wanted, limit + 1], |row| {
        Ok((
          row.get::<_, i64>(0)?,
          row.get::<_, String>(1)?,
          row.get::<_, i64>(2)?,
          row.get::<_, String>(3)?,
        ))
      })
      .map_err(failed)?;
    let mut items = Vec::new();

    for row in rows {
      let (id, kind, at, data) = row.map_err(failed)?;

      items.push(Event {
        id,
        kind: kind.parse().map_err(failed)?,
        at,
        data: member_of(&data)?,
      });
    }

    Ok(EventsRead::Page(paged(items, limit)))
  }
}

/// What a deployment's gate judged beside the commit (docs/deploy.md, 「What the deploy run does, in order」,
/// step 3): the repository, the commit, the commit its range began at, none where nothing was live, the head of
/// every repository laid beside the tree it judged, in order, and the toolchains its machine answered.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GateGround {
  pub repository: String,
  pub commit: String,
  pub since: Option<String>,
  pub heads: Vec<String>,
  pub toolchains: String,
}

/// A gate's pass: the ground it passed on, the machine it ran on where it is not the deploying one, and when
/// it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatePass {
  pub ground: GateGround,
  pub machine: Option<String>,
  pub at: i64,
}

/// What one test step of a change check took on a commit.
#[derive(Debug, Clone, PartialEq)]
pub struct TestTime {
  pub repository: String,
  pub commit: String,
  pub step: String,
  pub seconds: f64,
  pub at: i64,
}

/// How a test run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestRunEnd {
  pub state: TestRunState,
  pub passed_count: i64,
  pub failed_count: i64,
  pub skipped_count: i64,
  pub ended_at: i64,
}

// A test still running has run since it began.
fn time_long_tests(run: &mut TestRun, now: i64) {
  for test in &mut run.long_tests {
    if let Some(since) = test.running_since {
      test.seconds = test.seconds.max((now - since) / 1000);
    }
  }
}

fn step_member(step: &StepSeen) -> TestStep {
  TestStep {
    name: step.name.clone(),
    state: if step.ended_at.is_some() { StepState::Ended } else { StepState::Running },
    exit_code: step.exit_code,
    waited_ms: step.waited_ms,
    spent_ms: step.spent_ms,
    started_at: Some(step.started_at),
    ended_at: step.ended_at,
  }
}

/// A test run as the record holds it: the member, beside the machine's mark for the process that is to end
/// it, which no route answers.
struct RunRow {
  run: TestRun,
  process_start: Option<String>,
}

impl RunRow {
  // The run as it reads now.
  fn now(self) -> TestRun {
    test_run_now(self.run, self.process_start.as_deref())
  }
}

fn read_test_run(connection: &Connection, id: i64) -> Result<Option<RunRow>, String> {
  let row: Option<(String, Option<String>)> = connection
    .query_row("SELECT member, process_start FROM test_runs WHERE id = ?1", params![id], |row| {
      Ok((row.get(0)?, row.get(1)?))
    })
    .optional()
    .map_err(failed)?;

  row
    .map(|(member, process_start)| run_row(&member, process_start.as_deref()))
    .transpose()
}

// One row read: its member and the mark written beside it.
fn run_row(member: &str, process_start: Option<&str>) -> Result<RunRow, String> {
  Ok(RunRow {
    run: member_of(member)?,
    process_start: process_start.map(str::to_owned),
  })
}

/// A deployment as the record holds it: the member, beside the machine's mark for the process running it,
/// which no route answers.
struct DeploymentRow {
  deployment: Deployment,
  process_start: Option<String>,
}

impl DeploymentRow {
  // The deployment as it reads now.
  fn now(self) -> Deployment {
    deployment_now(self.deployment, self.process_start.as_deref())
  }
}

// One deployment row read: its member and the mark written beside it.
fn deployment_row(member: &str, process_start: Option<&str>) -> Result<DeploymentRow, String> {
  Ok(DeploymentRow {
    deployment: member_of(member)?,
    process_start: process_start.map(str::to_owned),
  })
}

// How a member standing `running` is ended once its process is found gone: `killed` where the machine
// stood the while and so saw its process go, `lost` where the machine has restarted since the row was
// written, so nothing says how it ended (docs/boundary.md, 「The record」). Each member names its own two
// states; what the machine says is `core`'s one rule.
fn run_loss(process_start: Option<&str>, started_at: i64) -> TestRunState {
  match process_loss(process_start, started_at, boot_mark(), boot_started_ms()) {
    ProcessLoss::Killed => TestRunState::Killed,
    ProcessLoss::Lost => TestRunState::Lost,
  }
}

// The state and the sentence beside its outcome for a deployment the record ends the same way.
fn deployment_loss(process_start: Option<&str>, started_at: i64) -> (DeploymentState, String) {
  match process_loss(process_start, started_at, boot_mark(), boot_started_ms()) {
    ProcessLoss::Killed => (DeploymentState::Killed, RECORD.lines.deployment_killed.clone()),
    ProcessLoss::Lost => (DeploymentState::Lost, RECORD.lines.deployment_lost.clone()),
  }
}

// Every run the record holds as `running`, with the mark of the process that was to end it. A row whose
// member does not read is none the match can end, and is passed over.
fn running_rows(transaction: &Transaction<'_>) -> Result<Vec<RunRow>, String> {
  let mut statement = transaction
    .prepare(
      "SELECT member, process_start FROM test_runs WHERE json_extract(member, '$.state') = 'running'",
    )
    .map_err(failed)?;
  let rows = statement
    .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)))
    .map_err(failed)?;
  let mut running = Vec::new();

  for row in rows {
    let (member, process_start) = row.map_err(failed)?;

    if let Ok(row) = run_row(&member, process_start.as_deref()) {
      running.push(row);
    }
  }

  Ok(running)
}

// What stands in the record is matched to the machine's processes (docs/boundary.md, 「The record」): a run
// still held `running` whose process is gone is ended there and then, its counts as its process left them
// and its `endedAt` the moment it was found gone, each with its own `test-run.ended` event. A run whose
// process stands is left to its own end, however long it takes.
fn reconcile_runs(transaction: &Transaction<'_>, now: i64) -> Result<(), String> {
  let gone: Vec<RunRow> = running_rows(transaction)?
    .into_iter()
    .filter(|row| !process_named(row.run.pid, row.process_start.as_deref(), row.run.started_at))
    .collect();

  for row in gone {
    let mut ended = TestRun {
      state: run_loss(row.process_start.as_deref(), row.run.started_at),
      ended_at: Some(now),
      ..row.run
    };

    // A run the machine saw go had its long tests running until now; after a restart nothing says how long.
    if ended.state == TestRunState::Killed {
      time_long_tests(&mut ended, now);
    }

    for test in &mut ended.long_tests {
      test.running_since = None;
    }

    write_test_run(transaction, &ended)?;
    post(transaction, EventKind::TestRunEnded, &ended)?;
  }

  Ok(())
}

// Every deployment the record holds as `running`, with the mark of the process running it. A row whose
// member does not read is none the match can end, and is passed over.
fn running_deployment_rows(transaction: &Transaction<'_>) -> Result<Vec<DeploymentRow>, String> {
  let mut statement = transaction
    .prepare(
      "SELECT member, process_start FROM deployments WHERE json_extract(member, '$.state') = 'running'",
    )
    .map_err(failed)?;
  let rows = statement
    .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)))
    .map_err(failed)?;
  let mut running = Vec::new();

  for row in rows {
    let (member, process_start) = row.map_err(failed)?;

    if let Ok(row) = deployment_row(&member, process_start.as_deref()) {
      running.push(row);
    }
  }

  Ok(running)
}

// As the runs are: a deployment still held `running` whose process is gone is ended there and then, its
// stages and steps as its process left them, its `endedAt` the moment it was found gone and the sentence
// beside its outcome naming what the machine can say of how it went, each with its own `deployment.changed`
// event. One whose process stands is left to its own end, however long that takes, and a deployment that
// ends itself afterwards is written as it ended.
fn reconcile_deployments(transaction: &Transaction<'_>, now: i64) -> Result<(), String> {
  let gone: Vec<DeploymentRow> = running_deployment_rows(transaction)?
    .into_iter()
    .filter(|row| {
      !process_named(row.deployment.pid, row.process_start.as_deref(), row.deployment.started_at)
    })
    .collect();

  for row in gone {
    let (state, reason) = deployment_loss(row.process_start.as_deref(), row.deployment.started_at);
    let ended = Deployment {
      state,
      reason: Some(reason),
      ended_at: Some(now),
      ..row.deployment
    };

    write_deployment_member(transaction, &ended)?;
    post(transaction, EventKind::DeploymentChanged, &ended)?;
  }

  Ok(())
}

fn write_test_run(transaction: &Transaction<'_>, run: &TestRun) -> Result<(), String> {
  transaction
    .execute("UPDATE test_runs SET member = ?1 WHERE id = ?2", params![text_of(run)?, run.id])
    .map_err(failed)?;
  Ok(())
}

fn write_deployment_member(transaction: &Transaction<'_>, deployment: &Deployment) -> Result<(), String> {
  transaction
    .execute(
      "UPDATE deployments SET member = ?1 WHERE id = ?2",
      params![text_of(deployment)?, deployment.id],
    )
    .map_err(failed)?;
  Ok(())
}

fn post(transaction: &Transaction<'_>, kind: EventKind, data: &impl Serialize) -> Result<Event, String> {
  let at = now_ms();
  let data = serde_json::to_value(data).map_err(failed)?;

  transaction
    .execute(
      "INSERT INTO events (kind, at, data) VALUES (?1, ?2, ?3)",
      params![kind.name(), at, text_of(&data)?],
    )
    .map_err(failed)?;

  Ok(Event {
    id: transaction.last_insert_rowid(),
    kind,
    at,
    data,
  })
}

// What has stood past the policy's days goes: test runs and deployments with their log lines and restarts, the
// gates' passes, the test times, the closes, and the events past the window.
fn prune(transaction: &Transaction<'_>, now: i64) -> Result<(), String> {
  let kept_from = now - RECORD.keep_days * DAY_MS;
  let window_from = now - RECORD.event_window_days * DAY_MS;

  transaction
    .execute_batch(&format!(
      "DELETE FROM test_runs WHERE started_at < {kept_from};
       DELETE FROM log_lines WHERE deployment_id IN (SELECT id FROM deployments WHERE started_at < {kept_from});
       DELETE FROM restarts WHERE at < {kept_from};
       DELETE FROM deployments WHERE started_at < {kept_from};
       DELETE FROM gate_passes WHERE at < {kept_from};
       DELETE FROM test_times WHERE at < {kept_from};
       DELETE FROM closes WHERE at < {kept_from};
       DELETE FROM events WHERE at < {window_from};"
    ))
    .map_err(failed)
}
