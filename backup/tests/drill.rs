//! The snapshot and the drill over a database of the test server (docs/backup.md, 「How a snapshot runs」
//! and 「The restore drill」): what a snapshot sends where, the manifest's counts the dump's, the drill
//! restoring it and matching every count, and a count that differs failing the drill.

use bmo_testbed_backup::drill::drill;
use bmo_testbed_backup::manifest::Manifest;
use bmo_testbed_backup::outcome::Voice;
use bmo_testbed_backup::pack::digest;
use bmo_testbed_backup::policy::BACKUP;
use bmo_testbed_backup::settings::Plan;
use bmo_testbed_backup::snapshot::{slot_of, snapshot};

use crate::stand::{Database, Ground, server};

// A database of the test's own, with rows in two schemas; dropped when the guard goes.
fn source() -> Database {
  let database = Database::blank();

  database.run(&[
    "CREATE TABLE notes (id serial PRIMARY KEY, body text)",
    "INSERT INTO notes (body) SELECT 'line ' || n FROM generate_series(1, 25) n",
    "CREATE SCHEMA side",
    "CREATE TABLE side.\"Mixed Case\" (id int)",
    "INSERT INTO side.\"Mixed Case\" VALUES (1), (2), (3)",
    "CREATE TABLE empty (id int)",
  ]);

  database
}

fn manifest_at(path: std::path::PathBuf) -> Manifest {
  serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_snapshot_is_sent_whole_and_the_drill_restores_every_count() {
  let source = source();

  let ground = Ground::new();

  ground.file("data/brain/notes.txt", 10);
  ground.file("data/brain/big.bin", 5000);
  ground.file("data/env/app.env", 10);

  let plan = ground.plan(&ground.settings(&format!(
    "folders = [\"data/brain\", \"data/env\"]\ndatabases = [\"{}\"]\nserver = \"{}\"\nlarge_file_bytes = 1000",
    source.name(),
    server()
  )));
  let now = chrono::Local::now();
  let slot = slot_of(now, plan.hourly_slots);
  let day = now.format("%Y-%m-%d").to_string();
  let mut said = Vec::new();
  let outcome = snapshot(&plan, now, &mut |line: &str| said.push(line.to_owned()));

  assert!(outcome.passed(), "{:?} {said:?}", outcome.failed);

  let dump = format!("{}{}", source.name(), BACKUP.names.dump_suffix);
  let expected: Vec<String> = [format!("daily/{day}"), format!("hourly/{slot}")]
    .iter()
    .flat_map(|base| {
      [&dump, &BACKUP.names.data_archive, &BACKUP.names.manifest]
        .map(|file| format!("data-backup/{base}/{file}"))
    })
    .collect();
  let mut expected_sorted = expected.clone();

  expected_sorted.sort();

  assert_eq!(ground.in_bucket(), expected_sorted);
  assert_eq!(ground.on_remote(), expected_sorted);

  let manifest = manifest_at(ground.path("staging/latest").join(&BACKUP.names.manifest));

  assert_eq!(manifest.slot, slot);
  assert_eq!(manifest.databases.len(), 1);
  assert_eq!(manifest.databases[0].tables["public.notes"], 25);
  assert_eq!(manifest.databases[0].tables["side.Mixed Case"], 3);
  assert_eq!(manifest.databases[0].tables["public.empty"], 0);
  // The data folders, their parent and the two small files; the large one is the weekly archive's.
  assert_eq!(manifest.data.as_ref().unwrap().entries, 5);

  let mut said = Vec::new();
  let drilled = drill(&plan, now, &mut |line: &str| said.push(line.to_owned()));

  assert!(drilled.passed(), "{:?} {said:?}", drilled.failed);
  assert!(
    said.iter().any(|line| line.starts_with("drill: the newest snapshot is bucket:")),
    "{said:?}"
  );

  // A count in the first destination's manifest that differs from what restores fails the drill.
  let tampered = ground
    .path("s3/bucket")
    .join(format!("data-backup/hourly/{slot}/{}", BACKUP.names.manifest));
  let mut altered = manifest_at(tampered.clone());

  altered.databases[0].tables.insert("public.notes".to_owned(), 24);
  std::fs::write(&tampered, serde_json::to_string(&altered).unwrap()).unwrap();

  let failed = drill(&plan, now, &mut |_: &str| {});

  assert_eq!(failed.failed.len(), 1, "{:?}", failed.failed);
  assert_eq!(failed.failed[0].step, "count");
  assert!(
    failed.failed[0]
      .said
      .contains("public.notes restored 25 rows where the dump counted 24")
  );

  // Neither run leaves the drill's folder, its server's cluster with it.
  assert!(!ground.path("staging").join(&BACKUP.names.drill).exists());
}

// A voice keeping the lines it is told and the failures apart.
#[derive(Default)]
struct Heard {
  lines: Vec<String>,
  failures: Vec<String>,
}

impl Voice for Heard {
  fn line(&mut self, line: &str) {
    self.lines.push(line.to_owned());
  }

  fn failure(&mut self, line: &str) {
    self.failures.push(line.to_owned());
  }
}

#[test]
fn a_drill_with_no_snapshot_anywhere_fails_and_says_it_as_a_failure() {
  let ground = Ground::new();
  let plan = ground.plan(&ground.settings("folders = []\ndatabases = []"));
  let mut heard = Heard::default();
  let outcome = drill(&plan, chrono::Local::now(), &mut heard);

  assert_eq!(outcome.failed.len(), 1, "{:?}", outcome.failed);
  assert_eq!(outcome.failed[0].step, "find");
  assert_eq!(heard.failures, std::slice::from_ref(&BACKUP.words.no_snapshot));
  assert!(!heard.lines.contains(&BACKUP.words.no_snapshot), "{:?}", heard.lines);
}

// A ground whose snapshot of a database of its own stands at both destinations, and its plan.
fn snapshotted() -> (Database, Ground, Plan) {
  let source = source();
  let ground = Ground::new();
  let plan = ground.plan(&ground.settings(&format!(
    "folders = []\ndatabases = [\"{}\"]\nserver = \"{}\"",
    source.name(),
    server()
  )));
  let outcome = snapshot(&plan, chrono::Local::now(), &mut |_: &str| {});

  assert!(outcome.passed(), "{:?}", outcome.failed);
  (source, ground, plan)
}

#[test]
fn a_drill_needs_nothing_of_the_server_the_snapshot_was_taken_from() {
  let (_source, ground, mut plan) = snapshotted();

  plan.server = "postgres:///postgres?host=/nowhere".to_owned();

  let outcome = drill(&plan, chrono::Local::now(), &mut |_: &str| {});

  assert!(outcome.passed(), "{:?}", outcome.failed);
  assert!(!ground.path("staging").join(&BACKUP.names.drill).exists());
}

#[test]
fn a_dump_that_does_not_restore_fails_the_drill_and_leaves_nothing() {
  let (source, ground, plan) = snapshotted();
  let slot = manifest_at(ground.path("staging/latest").join(&BACKUP.names.manifest)).slot;
  let held = ground.path("s3/bucket").join(format!("data-backup/hourly/{slot}"));
  let dump = format!("{}{}", source.name(), BACKUP.names.dump_suffix);
  let mut manifest = manifest_at(held.join(&BACKUP.names.manifest));

  // Garbage the manifest vouches for, so it downloads whole and fails only at the restore.
  std::fs::write(held.join(&dump), "not a dump").unwrap();

  let listed = manifest.files.iter_mut().find(|file| file.name == dump).unwrap();

  (listed.size, listed.sha256) = digest(&held.join(&dump)).unwrap();
  std::fs::write(held.join(&BACKUP.names.manifest), serde_json::to_string(&manifest).unwrap()).unwrap();

  let outcome = drill(&plan, chrono::Local::now(), &mut |_: &str| {});

  assert!(outcome.failed.iter().any(|failed| failed.step == "restore"), "{:?}", outcome.failed);
  assert!(!ground.path("staging").join(&BACKUP.names.drill).exists());
}

#[test]
fn a_download_that_fails_once_is_tried_again() {
  let (_source, ground, plan) = snapshotted();

  // From here the first fetch of each object from the bucket fails.
  ground.fail_first_fetches();

  let outcome = drill(&plan, chrono::Local::now(), &mut |_: &str| {});

  assert!(outcome.passed(), "{:?}", outcome.failed);
  assert!(ground.path("failed-fetches").read_dir().unwrap().count() > 1);
}
