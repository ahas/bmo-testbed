use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bmo_testbed_core::left_state::{
  Ended, MARK_NAME, check, guarded, left_state_failure, names_left_state,
};

fn file(path: PathBuf, text: &str, at: SystemTime) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(&path, text).unwrap();
  std::fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
}

// A finished session of the crate whose `.pre-lto.bc` was written `late` seconds after rustc finished it.
fn session(profile: &Path, krate: &str, name: &str, late: bool) -> PathBuf {
  let dir = profile.join("incremental").join(format!("{krate}-0abc"));
  let finished = SystemTime::now() - Duration::from_secs(600);
  let wrote = if late { finished + Duration::from_secs(60) } else { finished };

  file(dir.join(name).join("work-products.bin"), "", finished);
  file(dir.join(name).join("one.pre-lto.bc"), "", wrote);
  dir
}

fn checked(profile: &Path) -> Vec<String> {
  let mut said = Vec::new();

  check(profile, &mut |line| said.push(line.to_owned()));
  said
}

#[test]
fn only_a_crate_whose_latest_finished_session_was_written_to_is_thrown_away() {
  let dir = tempfile::tempdir().unwrap();
  let profile = dir.path();

  file(profile.join(MARK_NAME), "", SystemTime::now());

  let cut = session(profile, "cut", "s-b000000000-aaaaaaa-finished", true);
  let clean = session(profile, "clean", "s-b000000000-aaaaaaa-finished", false);
  let earlier = session(profile, "earlier", "s-a000000000-aaaaaaa-finished", true);
  let unfinished = session(profile, "unfinished", "s-b000000000-aaaaaaa-working", true);

  session(profile, "earlier", "s-b000000000-bbbbbbb-finished", false);

  let said = checked(profile);

  assert!(!cut.exists() && clean.exists() && earlier.exists() && unfinished.exists());
  assert_eq!(said.len(), 1, "{said:?}");
  assert!(names_left_state(&said[0]) && said[0].contains(" cut,"), "{said:?}");
  assert!(!names_left_state("notice: something else"));
}

#[test]
fn state_from_before_the_check_is_thrown_away_once_and_a_profile_without_such_state_never() {
  let dir = tempfile::tempdir().unwrap();
  let release = dir.path().join("release");
  let debug = dir.path().join("debug");

  for profile in [&release, &debug] {
    file(profile.join("deps/one.rlib"), "", SystemTime::now());
  }

  session(&release, "one", "s-b000000000-aaaaaaa-finished", false);
  std::fs::create_dir_all(debug.join("incremental/one-0abc")).unwrap();

  assert_eq!(checked(&release).len(), 1);
  assert!(!release.join("deps").exists() && !release.join("incremental").exists());
  assert_eq!(checked(&debug), Vec::<String>::new());
  assert!(debug.join("deps").exists());

  session(&release, "one", "s-b000000000-aaaaaaa-finished", false);

  assert_eq!(checked(&release), Vec::<String>::new());
  assert!(release.join("incremental").exists());
}

fn record(profile: &Path, said: &str, at: SystemTime) {
  file(profile.join(".fingerprint/one-0abc/output-lib-one"), said, at);
}

fn link_error(note: &str) -> String {
  serde_json::json!({
    "level": "error",
    "message": "linking with `cc` failed: exit status: 1",
    "code": null,
    "spans": [],
    "children": [{ "level": "note", "message": note }],
  })
  .to_string()
}

#[test]
fn a_failure_is_left_states_only_where_the_compiles_records_say_so() {
  let dir = tempfile::tempdir().unwrap();
  let profile = dir.path().to_path_buf();
  let since = SystemTime::now();
  let why = |said: &str, at: SystemTime| {
    record(&profile, said, at);
    left_state_failure(std::slice::from_ref(&profile), since)
  };
  let left = [
    link_error("mold: error: undefined symbol: anon.0f.1.llvm.2"),
    link_error("rust-lld: error: duplicate symbol: one::two"),
    r#"{"level":"error: internal compiler error","message":"unexpected type","code":null,"spans":[]}"#
      .to_owned(),
    "error: the compiler unexpectedly panicked. this is a bug.".to_owned(),
    r#"{"level":"error","message":"invalid metadata","code":{"code":"E0786"},"spans":[]}"#.to_owned(),
  ];
  let code = [
    r#"{"level":"error","message":"mismatched types","code":{"code":"E0308"},"spans":[{}]}"#.to_owned(),
    link_error("mold: error: undefined symbol: sqlite3_open"),
  ];

  for said in &left {
    assert!(why(said, since).is_some(), "{said}");
  }

  for said in &code {
    assert_eq!(why(said, since), None, "{said}");
  }

  assert_eq!(why(&left[0], since - Duration::from_secs(3600)), None);
}

// The times `guarded` ran a build that ends as `ends` says, in order, and what it answered.
fn ran(profile: &Path, said: &str, ends: &[Ended]) -> (usize, usize) {
  let mut runs = 0;
  let answer = guarded(&[profile.to_path_buf()], &mut |_| {}, &mut |again, _| {
    assert_eq!(again, runs > 0);
    record(profile, said, SystemTime::now());
    runs += 1;
    (runs, ends[runs - 1])
  });

  (runs, answer)
}

#[test]
fn a_build_that_failed_on_left_state_is_run_once_more_and_no_other_is() {
  let dir = tempfile::tempdir().unwrap();
  let profile = dir.path();
  let left = r#"{"level":"error","message":"invalid metadata","code":{"code":"E0786"},"spans":[]}"#;
  let code = r#"{"level":"error","message":"mismatched types","code":{"code":"E0308"},"spans":[{}]}"#;

  assert_eq!(ran(profile, left, &[Ended::Failed, Ended::Passed]), (2, 2));
  assert_eq!(ran(profile, left, &[Ended::Failed, Ended::Failed]), (2, 2));
  assert_eq!(ran(profile, code, &[Ended::Failed]), (1, 1));
  assert_eq!(ran(profile, left, &[Ended::Stopped]), (1, 1));
}
