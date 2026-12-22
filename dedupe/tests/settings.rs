//! The settings: what a file may say, and which paths its globs take.

use std::path::Path;

use bmo_testbed_dedupe::settings::Plan;

use crate::stand::{Ground, set};

fn read(text: &str) -> Result<Plan, String> {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("dedupe.toml");

  std::fs::write(&path, text).unwrap();

  Plan::read(&path)
}

#[test]
fn a_key_the_testbed_does_not_know_and_a_missing_dry_run_refuse_the_settings() {
  assert!(
    read("root = \"/data\"\ndry_run = true\n[[set]]\nfiles = [\"a/**\"]\nsettle_minutes = 2").is_ok()
  );
  assert!(read("root = \"/data\"\ndry_run = true\nsurprise = 1").is_err());
  assert!(
    read("root = \"/data\"\ndry_run = true\n[[set]]\nfiles = []\nsettle_minutes = 2\nx = 1").is_err()
  );
  assert!(read("root = \"/data\"").is_err());
  assert!(read("root = \"data\"\ndry_run = true").is_err());
}

#[test]
fn a_star_stays_within_a_folder_and_the_first_set_that_matches_takes_a_path() {
  let ground = Ground::new();
  let plan = ground.plan(
    vec![set(&["images/**", "collected/*/*"], 2, false), set(&["collected/**"], 2880, false)],
    &[],
  );
  let set_of = |path: &str| plan.set_of(Path::new(path));

  assert_eq!(set_of("images/room/day/a.jpg"), Some(0));
  assert_eq!(set_of("collected/room/a.pdf"), Some(0));
  assert_eq!(set_of("collected/room/work/a.pdf"), Some(1));
  assert_eq!(set_of("brain/a.md"), None);
}

#[test]
fn an_exclude_with_no_slash_names_files_anywhere_and_one_with_a_slash_a_path() {
  let ground = Ground::new();
  let plan = ground.plan(Vec::new(), &["*.json", "node_modules", "eye/work/audio-*"]);
  let excludes = |path: &str| plan.excludes(Path::new(path));

  assert!(excludes("a/b/c.json"));
  assert!(excludes("a/node_modules"));
  assert!(excludes("eye/work/audio-1"));
  assert!(!excludes("other/audio-1"));
  assert!(!excludes("a/c.jpg"));
}
