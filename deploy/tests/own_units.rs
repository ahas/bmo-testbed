//! This repository's own units (docs/deploy.md, 「The Cargo build directory」, 「The unit links」 and 「The
//! slices」; docs/backup.md; docs/dedupe.md; 「The compile cache」; docs/suite.md, 「The nightly round」): its declaration reaches them, its deployment
//! keeps the prune's, the trim's, the placed machines' watch's, the compile cache check's, the data backup's, the dedupe's and the nightly round's timers
//! with their services by their marks, each service runs its verb of the binary its own deploy tree holds,
//! every slice a unit runs in is one it ships, linked by its mark, and the placed machine is laid the prune's,
//! the trim's and the compile cache check's timers, their services, the cache's server and their slice and nothing else.

use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::languages::LANGUAGES;
use bmo_testbed_core::policy::compile_cache::COMPILE_CACHE;
use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::deployment::DeployPlaces;
use bmo_testbed_deploy::tree::{
  PlacedUnits, UnitMark, marked_units, placed_units, timer_service, unit_program,
};
use bmo_testbed_deploy::unit::{BACKUP_SLICE, DEPLOY_SLICE};

fn root() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn unit_files() -> Vec<String> {
  let mut found: Vec<String> = std::fs::read_dir(root().join("units"))
    .unwrap()
    .flatten()
    .map(|entry| format!("units/{}", entry.file_name().to_string_lossy()))
    .collect();

  found.sort();
  found
}

#[test]
fn the_repositorys_deployment_keeps_its_timed_services_and_their_timers() {
  let repo = Repository::read(&root()).unwrap();
  let files = unit_files();
  let read = |path: &str| std::fs::read_to_string(root().join(path)).unwrap_or_default();
  let globs: Vec<glob::Pattern> = repo
    .declaration
    .deploy
    .units
    .clone()
    .unwrap()
    .iter()
    .map(|one| glob::Pattern::new(one).unwrap())
    .collect();
  let timers = [
    ("units/bmo-cargo-prune.timer", "bmo-cargo-prune.service", " prune --when-due"),
    ("units/bmo-compile-cache.timer", "bmo-compile-cache.service", " compile-cache"),
    ("units/bmo-data-backup-drill.timer", "bmo-data-backup-drill.service", " backup drill"),
    ("units/bmo-data-backup-media.timer", "bmo-data-backup-media.service", " backup media"),
    ("units/bmo-data-backup.timer", "bmo-data-backup.service", " backup snapshot"),
    ("units/bmo-dedupe.timer", "bmo-dedupe.service", " dedupe"),
    ("units/bmo-deploy-follow-daily.timer", "bmo-deploy-follow-daily.service", " deploy follow --daily"),
    ("units/bmo-deploy-follow.timer", "bmo-deploy-follow.service", " deploy follow"),
    ("units/bmo-disk-trim.timer", "bmo-disk-trim.service", " prune --trim"),
    ("units/bmo-nightly-suites.timer", "bmo-nightly-suites.service", " nightly --when-due"),
    ("units/bmo-placed-prune.timer", "bmo-placed-prune.service", " prune --placed"),
  ];

  assert_eq!(
    files,
    [
      "units/bmo-backup.slice",
      "units/bmo-cargo-prune.service",
      "units/bmo-cargo-prune.timer",
      "units/bmo-check.slice",
      "units/bmo-compile-cache.service",
      "units/bmo-compile-cache.timer",
      "units/bmo-data-backup-drill.service",
      "units/bmo-data-backup-drill.timer",
      "units/bmo-data-backup-media.service",
      "units/bmo-data-backup-media.timer",
      "units/bmo-data-backup.service",
      "units/bmo-data-backup.timer",
      "units/bmo-dedupe.service",
      "units/bmo-dedupe.timer",
      "units/bmo-deploy.slice",
      "units/bmo-deploy-follow-daily.service",
      "units/bmo-deploy-follow-daily.timer",
      "units/bmo-deploy-follow.service",
      "units/bmo-deploy-follow.timer",
      "units/bmo-disk-trim.service",
      "units/bmo-disk-trim.timer",
      "units/bmo-nightly-suites.service",
      "units/bmo-nightly-suites.timer",
      "units/bmo-placed-prune.service",
      "units/bmo-placed-prune.timer",
      "units/bmo-suite.slice",
      "units/bmo-upkeep.slice",
      "units/sccache.service",
    ]
  );
  assert!(files.iter().all(|file| globs.iter().any(|glob| glob.matches(file))), "{files:?}");
  assert_eq!(
    marked_units(&files, &read, ".timer", UnitMark::Timer),
    timers.map(|(timer, _, _)| timer)
  );
  assert!(marked_units(&files, &read, ".timer", UnitMark::Retire).is_empty());

  let places = DeployPlaces::of(&repo, &Env::from([("HOME".to_owned(), "/account".to_owned())])).unwrap();

  for (timer, service, verb) in timers {
    assert_eq!(timer_service(timer.trim_start_matches("units/")), service);

    let unit = read(&format!("units/{service}"));
    let program = unit_program(&unit).unwrap().replace("%h", "/account");
    let started = unit.lines().find(|line| line.starts_with("ExecStart=")).unwrap();

    assert_eq!(PathBuf::from(program), places.deploy_dir.join("bin/bmo-testbed"));
    assert!(started.ends_with(verb), "{started}");
  }

  assert!(repo.declaration.build.binaries.unwrap().contains(&"bmo-testbed".to_owned()));
}

#[test]
fn every_slice_a_unit_runs_in_is_one_the_repository_ships_and_links() {
  let files = unit_files();
  let read = |path: &str| std::fs::read_to_string(root().join(path)).unwrap_or_default();
  let slices: Vec<String> = files.iter().filter(|file| file.ends_with(".slice")).cloned().collect();
  let shipped = |slice: &str| slices.contains(&format!("units/{slice}"));

  assert_eq!(marked_units(&files, &read, ".slice", UnitMark::Link), slices);
  assert!(
    slices
      .iter()
      .all(|slice| read(slice).lines().any(|line| line.starts_with("Description=")))
  );
  assert!(shipped(DEPLOY_SLICE) && shipped(BACKUP_SLICE), "{slices:?}");

  for (service, slice) in [
    ("bmo-cargo-prune.service", "bmo-upkeep.slice"),
    ("bmo-compile-cache.service", "bmo-upkeep.slice"),
    ("sccache.service", "bmo-upkeep.slice"),
    ("bmo-data-backup-drill.service", BACKUP_SLICE),
    ("bmo-data-backup-media.service", BACKUP_SLICE),
    ("bmo-data-backup.service", BACKUP_SLICE),
    ("bmo-dedupe.service", "bmo-upkeep.slice"),
    ("bmo-deploy-follow-daily.service", "bmo-upkeep.slice"),
    ("bmo-deploy-follow.service", "bmo-upkeep.slice"),
    ("bmo-disk-trim.service", "bmo-upkeep.slice"),
    ("bmo-placed-prune.service", "bmo-upkeep.slice"),
    ("bmo-nightly-suites.service", "bmo-suite.slice"),
  ] {
    let unit = read(&format!("units/{service}"));

    assert!(unit.lines().any(|line| line == format!("Slice={slice}")), "{service}");
    assert!(shipped(slice), "{slice}");
  }
}

// "every deployment of the testbed lays them on the placed machine and starts the timer there"
#[test]
fn the_placed_machine_is_laid_the_prune_the_trim_and_the_compile_cache_with_their_slice_alone() {
  let files = unit_files();
  let read = |path: &str| std::fs::read_to_string(root().join(path)).unwrap_or_default();
  let placed = placed_units(&files, &read);

  assert_eq!(
    placed,
    PlacedUnits {
      laid: [
        "units/bmo-cargo-prune.timer",
        "units/bmo-cargo-prune.service",
        "units/bmo-compile-cache.timer",
        "units/bmo-compile-cache.service",
        "units/bmo-disk-trim.timer",
        "units/bmo-deploy-follow-daily.service",
      "units/bmo-deploy-follow-daily.timer",
      "units/bmo-deploy-follow.service",
      "units/bmo-deploy-follow.timer",
      "units/bmo-disk-trim.service",
        "units/sccache.service",
        "units/bmo-upkeep.slice",
      ]
      .map(str::to_owned)
      .to_vec(),
      timers: ["bmo-cargo-prune.timer", "bmo-compile-cache.timer", "bmo-disk-trim.timer"]
        .map(str::to_owned)
        .to_vec(),
    }
  );

  // A timer laid there is the file kept here, so its schedule is this machine's.
  let kept = marked_units(&files, &read, ".timer", UnitMark::Timer);

  assert!(
    [&placed.laid[0], &placed.laid[2], &placed.laid[4]]
      .iter()
      .all(|timer| kept.contains(timer))
  );

  // The verb takes a server keeping any other folder for a broken one.
  let store = format!("Environment=SCCACHE_DIR=%h/{}", COMPILE_CACHE.store_dir);

  assert!(read("units/sccache.service").lines().any(|line| line == store), "{store}");
}

// "every service unit carries the account's tool directories on its PATH, each language naming where its own
// runner stands under the home" (docs/deploy.md, 「The unit links」; docs/testbed.md, 「Languages」): the round's
// unit finds bun and cargo, and no unit loses a language's tools.
#[test]
fn every_service_unit_names_each_language_s_tool_directory_on_its_path() {
  let read = |path: &str| std::fs::read_to_string(root().join(path)).unwrap_or_default();
  let services: Vec<String> = unit_files().into_iter().filter(|file| file.ends_with(".service")).collect();

  assert!(!services.is_empty());

  for file in services {
    let unit = read(&file);
    let path = unit
      .lines()
      .find_map(|line| line.strip_prefix("Environment=PATH="))
      .unwrap_or_else(|| panic!("{file} names no PATH"));
    let entries: Vec<&str> = path.split(':').collect();

    for language in LANGUAGES {
      if let Some(directory) = language.home_tool_directory() {
        let named = format!("%h/{directory}");

        assert!(
          entries.contains(&named.as_str()),
          "{file}: {} names no {named}: {path}",
          language.name()
        );
      }
    }
  }
}
