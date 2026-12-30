//! The restore drill (docs/backup.md, 「The restore drill」): the newest snapshot any destination holds,
//! downloaded and held to its manifest, each dump restored into a server of the drill's own and its rows
//! counted against the manifest's, and the data archive read through and counted.

use std::path::Path;
use std::time::Instant;

use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_deploy::remove::remove_tree;
use chrono::{DateTime, Local};

use crate::destination::Store;
use crate::dump::restore_and_count;
use crate::manifest::{DatabaseEntry, Manifest, Tables};
use crate::outcome::Outcome;
use crate::pack::{digest, entries};
use crate::policy::BACKUP;
use crate::server::DrillServer;
use crate::settings::{Plan, Set};
use crate::snapshot::{Say, fresh, seconds_since};

/// The newest snapshot: the destination holding it, the key it stands under, and its manifest.
pub struct Newest {
  pub destination: usize,
  pub base: String,
  pub manifest: Manifest,
}

// An object downloaded, asked again where that fails, as over a connection cut while the run stood still.
fn fetch(store: &dyn Store, key: &str, local: &Path) -> Result<(), String> {
  let mut got = store.get(key, local);

  for _ in 1..BACKUP.numbers.download_tries {
    if got.is_ok() {
      break;
    }

    got = store.get(key, local);
  }

  got
}

/// Every destination's hourly manifests read, the newest kept, the first destination in order winning a
/// tie; each destination that cannot be read is failed and passed over.
pub fn newest(plan: &Plan, dir: &Path, say: Say<'_>, outcome: &mut Outcome) -> Option<Newest> {
  let names = &BACKUP.names;
  let mut found: Option<Newest> = None;

  for (index, destination) in plan.destinations.iter().enumerate() {
    if !destination.takes(Set::Hourly) {
      continue;
    }

    let listed = match destination.store.list(&format!("{}/", plan.key(&[&names.hourly]))) {
      Ok(listed) => listed,
      Err(why) => {
        say.failure(&why);
        outcome.fail("list", &destination.name, why);
        continue;
      }
    };

    for object in listed {
      let Some(base) = object.key.strip_suffix(&format!("/{}", names.manifest)) else {
        continue;
      };
      let local = dir.join(format!("{index}-{}", base.replace('/', "-")));
      let read = fetch(destination.store.as_ref(), &object.key, &local).and_then(|()| {
        let text = std::fs::read_to_string(&local).map_err(|why| why.to_string())?;

        serde_json::from_str::<Manifest>(&text).map_err(|why| why.to_string())
      });

      match read {
        Ok(manifest)
          if found.as_ref().is_none_or(|newest| manifest.taken_ms > newest.manifest.taken_ms) =>
        {
          found = Some(Newest {
            destination: index,
            base: base.to_owned(),
            manifest,
          });
        }
        Ok(_) => {}
        Err(why) => {
          let line = fill_shown(&BACKUP.words.manifest_unread, &[("key", &object.key), ("why", &why)]);

          say.failure(&line);
          outcome.fail("manifest", &destination.name, line);
        }
      }
    }
  }

  found
}

/// Where the restored rows differ from the manifest's: each table missing, extra or counted otherwise.
pub fn differences(database: &str, expected: &Tables, restored: &Tables) -> Vec<String> {
  let words = &BACKUP.words;
  let mut differ = Vec::new();

  for (table, rows) in expected {
    match restored.get(table) {
      None => differ.push(fill_shown(&words.table_missing, &[("database", &database), ("table", table)])),
      Some(back) if back != rows => differ.push(fill_shown(
        &words.count_mismatch,
        &[("database", &database), ("table", table), ("expected", rows), ("restored", back)],
      )),
      Some(_) => {}
    }
  }

  for table in restored.keys().filter(|table| !expected.contains_key(*table)) {
    differ.push(fill_shown(&words.table_extra, &[("database", &database), ("table", table)]));
  }

  differ
}

/// The drill, run once: 0 failures where everything matched.
pub fn drill(plan: &Plan, now: DateTime<Local>, say: Say<'_>) -> Outcome {
  let words = &BACKUP.words;
  let started = Instant::now();
  let mut outcome = Outcome::default();
  let dir = plan.staging.join(&BACKUP.names.drill);

  if let Err(why) = fresh(plan, &dir) {
    say.failure(&why);
    outcome.fail("stage", &dir.display().to_string(), why);
    return outcome;
  }

  let Some(newest) = newest(plan, &dir, say, &mut outcome) else {
    say.failure(&words.no_snapshot);
    outcome.fail("find", "", words.no_snapshot.clone());
    let _ = remove_tree(&dir, &plan.root);
    return outcome;
  };
  let destination = &plan.destinations[newest.destination];
  let manifest = &newest.manifest;
  let age_ms = now.timestamp_millis() - manifest.taken_ms;
  let most_ms = i64::try_from(plan.drill_max_age_hours.saturating_mul(3_600_000)).unwrap_or(i64::MAX);

  say.line(&fill_shown(
    &words.drill_from,
    &[
      ("destination", &destination.name),
      ("key", &newest.base),
      ("taken_at", &manifest.taken_at),
    ],
  ));

  if age_ms > most_ms {
    let line = fill_shown(
      &words.too_old,
      &[("taken_at", &manifest.taken_at), ("hours", &plan.drill_max_age_hours)],
    );

    say.failure(&line);
    outcome.fail("age", &newest.base, line);
  }

  let mut whole = Vec::new();

  for file in &manifest.files {
    let local = dir.join(&file.name);
    let key = format!("{}/{}", newest.base, file.name);
    let read = fetch(destination.store.as_ref(), &key, &local).and_then(|()| digest(&local));

    match read {
      Ok((size, sha256)) if size == file.size && sha256 == file.sha256 => whole.push(file.name.clone()),
      Ok(_) => {
        let line = fill_shown(&words.sha_mismatch, &[("file", &file.name)]);

        say.failure(&line);
        outcome.fail("download", &file.name, line);
      }
      Err(why) => {
        say.failure(&why);
        outcome.fail("download", &file.name, why);
      }
    }
  }

  let restorable: Vec<&DatabaseEntry> =
    manifest.databases.iter().filter(|database| whole.contains(&database.file)).collect();

  if !restorable.is_empty() {
    restore_databases(&restorable, &dir, say, &mut outcome);
  }

  if let Some(data) = manifest.data.as_ref().filter(|data| whole.contains(&data.file)) {
    match entries(&dir.join(&data.file)) {
      Ok(count) if count == data.entries => {
        say.line(&fill_shown(&words.drill_data, &[("file", &data.file), ("entries", &count)]));
      }
      Ok(count) => {
        let line = fill_shown(
          &words.entries_mismatch,
          &[("file", &data.file), ("expected", &data.entries), ("read", &count)],
        );

        say.failure(&line);
        outcome.fail("data", &data.file, line);
      }
      Err(why) => {
        say.failure(&why);
        outcome.fail("data", &data.file, why);
      }
    }
  }

  if let Err(why) = remove_tree(&dir, &plan.root) {
    outcome.fail("remove", &dir.display().to_string(), why);
  }

  let verdict = if outcome.passed() { &words.drill_passed } else { &words.drill_failed };

  say.line(&fill_shown(
    verdict,
    &[("failed", &outcome.failed.len()), ("seconds", &seconds_since(started))],
  ));
  outcome
}

// Each dump restored on a server started for the drill, which is stopped as this returns.
fn restore_databases(databases: &[&DatabaseEntry], dir: &Path, say: Say<'_>, outcome: &mut Outcome) {
  let words = &BACKUP.words;
  let started = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .map_err(|why| why.to_string())
    .and_then(|runtime| DrillServer::start(dir).map(|server| (runtime, server)));
  let (runtime, server) = match started {
    Ok(started) => started,
    Err(why) => {
      say.failure(&why);
      outcome.fail("server", &dir.display().to_string(), why);
      return;
    }
  };

  for (index, database) in databases.iter().enumerate() {
    let restoring = Instant::now();
    let restored_as = format!("{}_{index}", BACKUP.names.drill);

    match runtime.block_on(restore_and_count(&server, &restored_as, &dir.join(&database.file))) {
      Ok(restored) => {
        if let Some(complaint) = restored.complaint {
          say.failure(&complaint);
          outcome.fail("restore", &database.name, complaint);
        }

        for line in differences(&database.name, &database.tables, &restored.tables) {
          say.failure(&line);
          outcome.fail("count", &database.name, line);
        }

        say.line(&fill_shown(
          &words.drill_database,
          &[
            ("database", &database.name),
            ("tables", &restored.tables.len()),
            ("rows", &restored.tables.values().sum::<i64>()),
            ("seconds", &seconds_since(restoring)),
          ],
        ));
      }
      Err(why) => {
        say.failure(&why);
        outcome.fail("restore", &database.name, why);
      }
    }
  }
}
