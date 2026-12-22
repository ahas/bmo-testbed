//! A whole run: what is grouped, how shared files are guarded and given their mode back, and the counts.

use std::time::{Duration, SystemTime};

use bmo_testbed_dedupe::pass::SetCount;

use crate::stand::{Ground, body, ino, later, mode, names, set, set_mode, set_modified};

#[test]
fn a_third_copy_joins_two_already_merged_and_a_lone_name_gets_its_mode_back() {
  let ground = Ground::new();
  let plan = ground.everything();
  let one = ground.file("a", &body(1));
  let two = ground.file("b", &body(1));

  ground.run(&plan);

  let three = ground.file("c", &body(1));

  ground.run(&plan);
  assert_eq!([ino(&two), ino(&three)], [ino(&one), ino(&one)]);
  assert_eq!(mode(&one), 0o444);

  std::fs::remove_file(&two).unwrap();
  std::fs::remove_file(&three).unwrap();
  ground.run(&plan);
  assert_eq!(mode(&one), 0o664);
}

#[test]
fn a_file_already_under_several_names_is_kept_from_being_written() {
  let ground = Ground::new();
  let one = ground.file("a", &body(1));
  let two = ground.root.join("b");

  std::fs::hard_link(&one, &two).unwrap();
  ground.run(&ground.everything());
  assert_eq!(mode(&one), 0o444);

  std::fs::remove_file(&two).unwrap();
  ground.run(&ground.everything());
  assert_eq!(mode(&one), 0o664);
}

#[test]
fn files_read_by_others_than_each_other_are_not_merged() {
  let ground = Ground::new();
  let open = ground.file("a", &body(1));
  let closed = ground.file("b", &body(1));

  set_mode(&closed, 0o600);
  ground.run(&ground.everything());

  assert_ne!(ino(&open), ino(&closed));
  assert_eq!((mode(&open), mode(&closed)), (0o664, 0o600));
}

#[test]
fn files_keeping_their_times_merge_only_with_their_own_time_and_the_rest_join_the_largest_part() {
  let ground = Ground::new();
  let plan = ground.plan(vec![set(&["timed/*"], 2, true), set(&["free/*"], 2, false)], &[]);
  let base = SystemTime::now() - Duration::from_secs(600);
  let timed = |name: &str, ago: u64| {
    let path = ground.file(&format!("timed/{name}"), &body(1));

    set_modified(&path, base - Duration::from_secs(ago));

    path
  };
  let (first, second, other) = (timed("a", 0), timed("b", 0), timed("c", 60));
  let free = ground.file("free/a", &body(1));
  let time = std::fs::metadata(&first).unwrap().modified().unwrap();

  ground.run(&plan);

  assert_eq!([ino(&second), ino(&free)], [ino(&first), ino(&first)]);
  assert_ne!(ino(&other), ino(&first));
  assert_eq!(std::fs::metadata(&free).unwrap().modified().unwrap(), time);
}

#[test]
fn a_dry_run_changes_nothing_and_expects_the_bytes_a_run_comes_to() {
  let ground = Ground::new();
  let plan = ground.plan(vec![set(&["a/*"], 2, false), set(&["b/*"], 2, false)], &[]);
  let one = ground.file("a/1", &body(1));
  let two = ground.file("a/2", &body(1));

  ground.file("b/1", &body(1));
  ground.file("b/2", &body(2));
  std::fs::hard_link(&two, ground.root.join("a/3")).unwrap();

  let dry = ground.run_at(&plan, later(), true);

  assert_ne!(ino(&one), ino(&two));
  assert_eq!((mode(&one), mode(&two), names(&two)), (0o664, 0o664, 2));

  let real = ground.run(&plan);
  let count = |name: &str, files, before, after| SetCount {
    name: name.to_owned(),
    files,
    bytes_before: before,
    bytes_after: after,
  };

  assert_eq!(dry.sets, real.sets);
  // The file with two names is kept, so the other of its set and the copy in the second set go.
  assert_eq!(real.sets, [count("a/*", 3, 16384, 8192), count("b/*", 2, 16384, 8192)]);
}
