//! What a run passes over, and what it does not read twice.

use std::time::{Duration, SystemTime};

use crate::stand::{Ground, body, ino, later, names, set, set_modified};

fn shared(one: &std::path::Path, other: &std::path::Path) -> bool {
  ino(one) == ino(other)
}

#[test]
fn a_file_under_the_smallest_size_is_left_alone() {
  let ground = Ground::new();
  let one = ground.file("a", &[1; 4095]);
  let other = ground.file("b", &[1; 4095]);

  ground.run(&ground.everything());

  assert!(!shared(&one, &other));
}

#[test]
fn a_file_of_no_set_or_of_an_excluded_folder_is_left_alone() {
  let ground = Ground::new();
  let kept = ground.file("kept/a", &body(1));
  let outside = ground.file("outside/a", &body(1));
  let excluded = ground.file("kept/avatars/a", &body(1));

  ground.run(&ground.plan(vec![set(&["kept/**"], 2, false)], &["avatars"]));

  assert!(!shared(&kept, &outside));
  assert!(!shared(&kept, &excluded));
}

#[test]
fn a_file_waits_out_the_longest_rest_of_its_names() {
  let ground = Ground::new();
  let one = ground.file("quick/a", &body(1));
  let other = ground.file("quick/b", &body(1));

  std::fs::create_dir(ground.root.join("slow")).unwrap();
  std::fs::hard_link(&other, ground.root.join("slow/b")).unwrap();

  let plan = ground.plan(vec![set(&["quick/**"], 2, false), set(&["slow/**"], 2880, false)], &[]);

  ground.run_at(&plan, SystemTime::now(), false);
  assert!(!shared(&one, &other));

  ground.run(&plan);
  assert!(!shared(&one, &other));

  ground.run_at(&plan, SystemTime::now() + Duration::from_secs(2881 * 60), false);
  assert!(shared(&one, &other));
}

#[test]
fn a_file_modified_long_after_its_birth_is_left_alone() {
  let ground = Ground::new();
  let one = ground.file("a", &body(1));
  let other = ground.file("b", &body(1));

  set_modified(&other, SystemTime::now() + Duration::from_secs(700));
  ground.run_at(&ground.everything(), later(), false);

  assert!(!shared(&one, &other));
}

#[test]
fn an_inode_with_a_name_the_survey_did_not_see_is_left_alone() {
  let ground = Ground::new();
  let one = ground.file("a", &body(1));
  let other = ground.file("b", &body(1));

  std::fs::hard_link(&one, ground.dir.path().join("elsewhere-a")).unwrap();
  std::fs::hard_link(&other, ground.dir.path().join("elsewhere-b")).unwrap();
  ground.run(&ground.everything());

  assert!(!shared(&one, &other));
  assert_eq!(names(&one), 2);
}

#[test]
fn a_second_run_reads_no_unchanged_file_again() {
  let ground = Ground::new();
  let plan = ground.everything();

  ground.file("a", &body(1));
  ground.file("b", &body(2));
  ground.file("alone", &[3; 5000]);

  assert_eq!(ground.run(&plan).hashed, 2);
  assert_eq!(ground.run(&plan).hashed, 0);
}
