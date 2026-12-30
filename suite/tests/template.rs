//! The suite's template database (docs/suite.md, 「The test database」): only a plain name is written into a
//! statement, a sweep takes only what no run still stands on, and a template is made once by the declared
//! migrate command, with its functions and its note, and dropped with its pool.

use crate::stand::until;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::suite::{SUITE, ServerSetting};
use bmo_testbed_core::process::user_bus;
use bmo_testbed_suite::template::{
  connect, drop_set, execute, is_database_name, make_once, orphaned, pool_held, standing, superseded,
};
use bmo_testbed_suite::test_server::{
  OwnServer, StandWait, cluster_outdated, keep_private, pool_prefix, program_replaced, server_fault,
  settings_query, test_server_up,
};
use sqlx::Connection as _;

use crate::stand::words;

// The server's socket stands in a folder no other account enters, one made wider before among them.
#[test]
fn the_server_s_folder_is_the_account_s_alone() {
  let home = tempfile::tempdir().unwrap();
  let standing = home.path().join("standing");
  let missing = home.path().join("state").join("missing");

  std::fs::create_dir(&standing).unwrap();
  std::fs::set_permissions(&standing, std::fs::Permissions::from_mode(0o775)).unwrap();

  for folder in [standing, missing] {
    keep_private(&folder).unwrap();
    assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
  }
}

#[test]
fn a_server_whose_program_file_was_removed_is_read_as_replaced() {
  let dir = tempfile::tempdir().unwrap();
  let program = dir.path().join("sleep");

  // Copied by a child, so no descriptor of this process holds it open for writing.
  assert!(Command::new("cp").arg("/bin/sleep").arg(&program).status().unwrap().success());

  let mut server = Command::new(&program).arg("600").spawn().unwrap();

  std::fs::write(dir.path().join("postmaster.pid"), format!("{}\n", server.id())).unwrap();

  // A child just forked still runs this process's program.
  let copy = std::fs::canonicalize(&program).unwrap();

  until("the server running the copy", || {
    std::fs::read_link(format!("/proc/{}/exe", server.id())).is_ok_and(|exe| exe == copy)
  });

  let before = program_replaced(dir.path());

  std::fs::remove_file(&program).unwrap();

  let after = program_replaced(dir.path());

  server.kill().unwrap();
  server.wait().unwrap();
  assert!(!before && after, "{before} {after}");
}

// The cluster is thrown away only on two versions that were both read and differ.
#[test]
fn a_cluster_is_outdated_only_where_both_versions_are_read_and_differ() {
  let data = tempfile::tempdir().unwrap();
  let installed = "postgres (PostgreSQL) 18.1 (Ubuntu 18.1-1)\n";
  let marked = data.path().join("PG_VERSION");

  assert!(!cluster_outdated(data.path(), installed));

  std::fs::write(&marked, "17\n").unwrap();
  assert!(cluster_outdated(data.path(), installed));
  assert!(cluster_outdated(data.path(), "postgres (PostgreSQL) 19beta1"));

  for unread in ["", "postgres 18.1", "postgres (PostgreSQL) devel"] {
    assert!(!cluster_outdated(data.path(), unread), "{unread}");
  }

  std::fs::write(&marked, "18\n").unwrap();
  assert!(!cluster_outdated(data.path(), installed));

  std::fs::write(&marked, "unreadable\n").unwrap();
  assert!(!cluster_outdated(data.path(), installed));
}

#[test]
fn only_a_plain_lower_case_name_is_one_the_verb_writes() {
  for name in ["bmo_test_tmpl_ab12", "x", "_x9"] {
    assert!(is_database_name(name), "{name}");
  }

  for name in ["Upper", "9lead", "quote\"d", "a b", ""] {
    assert!(!is_database_name(name), "{name}");
  }
}

#[test]
fn a_sweep_takes_only_a_template_superseded_a_day_ago_whose_pool_nobody_holds() {
  let kept = SUITE.template.superseded_kept_seconds;
  let now = 10 * kept;
  let made = |ago: u64| Some(format!("made {}", now - ago));
  let templates = vec![
    ("bmo_test_tmpl_keep".to_owned(), made(5 * kept)),
    ("bmo_test_tmpl_old".to_owned(), made(kept + 1)),
    ("bmo_test_tmpl_fresh".to_owned(), made(kept)),
    ("bmo_test_tmpl_held".to_owned(), made(5 * kept)),
    ("bmo_test_tmpl_unnoted".to_owned(), None),
    ("bmo_test_tmpl_odd".to_owned(), Some("made yesterday".to_owned())),
  ];
  let held = |prefix: &str| prefix == "bmo_test_held";

  assert_eq!(superseded(&templates, "bmo_test_tmpl_keep", now, held), vec!["bmo_test_tmpl_old"]);
}

#[test]
fn a_sweep_takes_a_scratch_database_once_the_process_named_in_it_is_gone() {
  let databases = words(&[
    "bmo_test_1760000000_41_sample",
    "bmo_test_tmpl_1760000000_42_x",
    "bmo_test_1760000000_43_living",
    "bmo_test_17600_44_short",
    "bmo_test_ab12_s1",
  ]);

  assert_eq!(
    orphaned(&databases, |pid| pid == 43),
    vec!["bmo_test_1760000000_41_sample", "bmo_test_tmpl_1760000000_42_x"]
  );
}

#[test]
fn a_pool_is_held_by_a_claim_whose_process_lives() {
  let dir = tempfile::tempdir().unwrap();
  let claim = |file: &str, pid: &str| std::fs::write(dir.path().join(file), pid).unwrap();

  claim("bmo_test_ab12_s1.claim", "41\n");
  claim("bmo_test_cd34_s2.claim", "42");
  claim("bmo_test_ef56_s1.other", "42");
  claim("bmo_test_gh78_s1.claim", "not a pid");

  let alive = |pid: i64| pid == 42;

  assert!(!pool_held(dir.path(), "bmo_test_ab12", alive));
  assert!(pool_held(dir.path(), "bmo_test_cd34", alive));
  assert!(!pool_held(dir.path(), "bmo_test_ef56", alive));
  assert!(!pool_held(dir.path(), "bmo_test_gh78", alive));
}

// On the suite's test server: a template of the test's own made once by a migrate command that writes one
// table where the variable names it, with its functions and its note, found by a second make, and dropped
// with a clone of its pool.
#[tokio::test]
async fn a_template_is_made_once_by_the_migrate_command_and_dropped_with_its_pool() {
  test_server_up().unwrap();

  let dir = tempfile::tempdir().unwrap();
  let name = format!("bmo_test_tmpl_verb{}", std::process::id());
  let clone = format!("{}_s1", pool_prefix(&name));
  let migrate = "psql -q -X -v ON_ERROR_STOP=1 -c 'CREATE TABLE notes (id bigint GENERATED ALWAYS AS IDENTITY)' \"$BMO_TEST_TEMPLATE_URL\"";
  let mut server = connect("postgres").await.unwrap();

  drop_set(&mut server, &name).await.unwrap();
  make_once(&mut server, &name, migrate, dir.path()).await.unwrap();
  assert!(standing(&mut server, &name).await.unwrap());
  assert!(!standing(&mut server, &format!("{name}_making")).await.unwrap());

  let note: Option<String> =
    sqlx::query_scalar("SELECT shobj_description(oid, 'pg_database') FROM pg_database WHERE datname = $1")
      .bind(&name)
      .fetch_one(&mut server)
      .await
      .unwrap();

  let noted = [(name.clone(), note.clone())];

  assert_eq!(superseded(&noted, "", u64::MAX, |_| false), [name.as_str()], "{note:?}");

  let mut template = connect(&name).await.unwrap();
  let made: Vec<String> = sqlx::query_scalar(
    "SELECT proname::text FROM pg_proc WHERE proname IN ('bmo_test_reset', 'bmo_test_count_on') UNION ALL SELECT tablename::text FROM pg_tables WHERE schemaname = 'public' ORDER BY 1",
  )
  .fetch_all(&mut template)
  .await
  .unwrap();

  template.close().await.unwrap();
  assert_eq!(made, ["bmo_test_count_on", "bmo_test_reset", "notes"]);

  make_once(&mut server, &name, "exit 9", dir.path()).await.unwrap();
  execute(&mut server, &format!("CREATE DATABASE \"{clone}\" TEMPLATE \"{name}\""))
    .await
    .unwrap();
  drop_set(&mut server, &name).await.unwrap();
  assert!(!standing(&mut server, &name).await.unwrap());
  assert!(!standing(&mut server, &clone).await.unwrap());
  server.close().await.unwrap();
}

// "a migrate command that fails leaves nothing standing, and says how it ended"
#[tokio::test]
async fn a_migrate_command_that_fails_leaves_no_template() {
  test_server_up().unwrap();

  let dir = tempfile::tempdir().unwrap();
  let name = format!("bmo_test_tmpl_fails{}", std::process::id());
  let mut server = connect("postgres").await.unwrap();
  let why = make_once(&mut server, &name, "echo broken >&2; exit 4", dir.path()).await.unwrap_err();

  assert!(why.contains("4") && why.contains("broken"), "{why}");
  assert!(!standing(&mut server, &name).await.unwrap());
  assert!(!standing(&mut server, &format!("{name}_making")).await.unwrap());
  server.close().await.unwrap();
}

// "A run that finds another making or starting it waits for that one, however long it takes, saying once a
// minute that it waits": the wait says nothing before a whole minute of it has passed, then once for each
// minute, naming how long it has waited.
#[test]
fn a_wait_for_another_run_standing_the_server_up_is_said_once_a_minute() {
  let began = 1_000_000;
  let mut wait = StandWait::new(began, 60_000);
  let said = |seconds: &str| Some(fill_marks(&SUITE.lines.stand_waiting, &[("seconds", seconds)]));

  assert_eq!(wait.line_at(began + 59_999), None);
  assert_eq!(wait.line_at(began + 60_000), said("60"));
  assert_eq!(wait.line_at(began + 61_000), None);
  assert_eq!(wait.line_at(began + 121_000), said("121"));
}

// "On PostgreSQL 18 or later it does its reads and writes in the backend that asks for them (`io_method` set
// to `sync`) ... A server older than 18 has neither the setting nor the workers, so it is started without
// it."
#[test]
fn the_server_is_handed_io_method_sync_from_postgresql_18_on() {
  let io_method = |major: u32| {
    SUITE
      .server
      .settings_for(major)
      .iter()
      .find(|setting| setting.name == "io_method")
      .map(|setting| setting.value.clone())
  };

  assert_eq!(io_method(17), None);
  assert_eq!(io_method(18), Some("sync".to_owned()));
  assert_eq!(SUITE.server.settings_for(17).len() + 1, SUITE.server.settings_for(18).len());
}

// "A run ... that finds the server answering with settings other than these restarts it": the server answers
// the settings query true only where every setting stands as given, a value holding a quote among them.
#[tokio::test]
async fn the_settings_query_answers_whether_every_setting_stands() {
  test_server_up().unwrap();

  let setting = |name: &str, value: &str| ServerSetting {
    name: name.to_owned(),
    value: value.to_owned(),
    since: None,
  };
  let standing = setting("server_encoding", "UTF8");
  let other = setting("max_connections", "1");
  let quoted = setting("server_encoding", "UTF'8");
  let mut server = connect("postgres").await.unwrap();
  let mut answer = async |settings: &[&ServerSetting]| -> bool {
    let query = settings_query(settings).unwrap();

    sqlx::query_scalar(&query).fetch_one(&mut server).await.unwrap()
  };

  assert!(answer(&[&standing]).await);
  assert!(!answer(&[&standing, &other]).await);
  assert!(!answer(&[&quoted]).await);
  assert_eq!(settings_query(&[]), None);
}

#[test]
fn the_reason_a_server_ended_is_its_last_panic_or_fatal_line() {
  let journal = "LOG:  database system was interrupted\nPANIC:  could not locate a valid checkpoint record\nLOG:  startup process was terminated\n";

  assert_eq!(server_fault(journal), Some("PANIC:  could not locate a valid checkpoint record"));
  assert_eq!(server_fault("LOG:  starting\n"), None);
}

// A server of a test's own in a folder of its own, whose unit is stopped as the test ends.
struct Scratch {
  home: tempfile::TempDir,
  unit: String,
}

impl Scratch {
  fn new(tag: &str) -> Self {
    Self {
      home: tempfile::tempdir().unwrap(),
      unit: format!("bmo-testbed-remake-{}-{tag}", std::process::id()),
    }
  }

  fn server(&self, bin: PathBuf) -> OwnServer {
    OwnServer::new(bin, self.home.path().to_owned(), &self.unit)
  }

  fn stop(&self) {
    let _ = Command::new("systemctl")
      .args(["--user", "stop", &self.unit])
      .envs(user_bus())
      .stderr(Stdio::null())
      .status();
  }
}

impl Drop for Scratch {
  fn drop(&mut self) {
    self.stop();
  }
}

fn postgres_bin() -> PathBuf {
  let said = Command::new("pg_config").arg("--bindir").output().unwrap();

  PathBuf::from(String::from_utf8(said.stdout).unwrap().trim())
}

fn answers(bin: &Path, home: &Path) -> bool {
  Command::new(bin.join("pg_isready"))
    .args(["-q", "-d", "postgres", "-h"])
    .arg(home.join("socket"))
    .status()
    .unwrap()
    .success()
}

#[test]
fn a_cluster_the_server_cannot_start_on_is_made_again() {
  let scratch = Scratch::new("broken");
  let home = scratch.home.path();
  let data = home.join("data");
  let server = scratch.server(postgres_bin());

  server.stand().unwrap();
  scratch.stop();
  std::fs::write(data.join("made_before"), "").unwrap();

  for entry in std::fs::read_dir(data.join("pg_wal")).unwrap().map(Result::unwrap) {
    if entry.file_type().unwrap().is_file() {
      std::fs::remove_file(entry.path()).unwrap();
    }
  }

  server.stand().unwrap();
  assert!(answers(&postgres_bin(), home));
  assert!(!data.join("made_before").exists());
  assert!(!home.join("data.making").exists());
}

// The real programs but for a `postgres` that answers its version and ends on every start, which it counts.
#[test]
fn a_server_that_never_starts_is_tried_twice_and_said_in_one_line() {
  let scratch = Scratch::new("failing");
  let programs = tempfile::tempdir().unwrap();
  let real = postgres_bin();
  let starts = programs.path().join("starts");
  let script = programs.path().join("postgres.sh");

  for program in ["initdb", "pg_isready"] {
    std::os::unix::fs::symlink(real.join(program), programs.path().join(program)).unwrap();
  }

  std::fs::write(
    &script,
    format!(
      "#!/bin/sh\n[ \"$1\" = --version ] && exec '{}' --version\necho start >> '{}'\necho 'FATAL:  never starts' >&2\nexit 1\n",
      real.join("postgres").display(),
      starts.display()
    ),
  )
  .unwrap();
  std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();

  // Copied by a child, so no descriptor of this process holds it open for writing.
  assert!(
    Command::new("cp")
      .arg(&script)
      .arg(programs.path().join("postgres"))
      .status()
      .unwrap()
      .success()
  );

  let why = scratch.server(programs.path().to_owned()).stand().unwrap_err();

  assert_eq!(std::fs::read_to_string(&starts).unwrap().lines().count(), 2, "{why}");
  assert!(why.starts_with(&scratch.unit) && !why.contains('\n'), "{why}");
}
