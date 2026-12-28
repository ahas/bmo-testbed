//! A test file's kept runs (docs/testbed.md, 「The lanes」): read by every checkout of its repository, its time
//! the longest of the last ones and its memory what it took alone where it was ever measured alone.

use std::path::Path;

use bmo_testbed_core::file_runs::{FileRecords, FileSeconds, KnownFile};
use bmo_testbed_core::turn::Env;

fn checkout(dir: &Path, name: &str) -> FileRecords {
  let root = dir.join(name);

  std::fs::create_dir_all(&root).unwrap();
  std::fs::write(root.join("testbed.toml"), "testbed = 0\nname = \"sample\"\n").unwrap();

  for file in ["a.test.ts", "b.test.ts"] {
    std::fs::write(root.join(file), "").unwrap();
  }

  let env = Env::from([("BMO_DATA_DIR".to_owned(), dir.to_string_lossy().into_owned())]);

  FileRecords::of(&env, &root).unwrap()
}

fn one(file: &str, seconds: f64) -> [FileSeconds; 1] {
  [FileSeconds {
    file: file.to_owned(),
    seconds,
  }]
}

#[test]
fn another_checkout_reads_the_longest_of_the_last_three_times_and_the_memory_the_file_took_alone() {
  let dir = tempfile::tempdir().unwrap();
  let records = checkout(dir.path(), "one");

  records.keep(&one("a.test.ts", 30.0), Some(900), true);
  records.keep(&one("a.test.ts", 2.0), Some(300), true);
  records.keep(&one("./a.test.ts", 4.0), Some(100), true);
  records.keep(&one("a.test.ts", 3.0), Some(200), true);
  // A peak shared with other files says nothing over what the file took alone.
  records.keep(&one("a.test.ts", 1.0), Some(5000), false);

  assert_eq!(
    checkout(dir.path(), "two").known("a.test.ts"),
    Some(KnownFile {
      seconds: 4.0,
      bytes: Some(300),
    })
  );
}

#[test]
fn a_file_never_alone_takes_the_smallest_peak_it_shared_and_one_never_measured_none() {
  let dir = tempfile::tempdir().unwrap();
  let records = checkout(dir.path(), "one");

  records.keep(&one("a.test.ts", 1.0), Some(700), false);
  records.keep(&one("a.test.ts", 1.0), Some(500), false);
  records.keep(&one("b.test.ts", 1.0), None, true);

  assert_eq!(records.known("a.test.ts").unwrap().bytes, Some(500));
  assert_eq!(records.known("b.test.ts").unwrap().bytes, None);
  assert_eq!(records.known("c.test.ts"), None);
}
