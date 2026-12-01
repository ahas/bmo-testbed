//! The `backup` verb (docs/boundary.md, 「The verbs」; docs/backup.md): a data root where no settings
//! stand says so and ends with 0, settings that stand and do not read are refused with exit 2, another
//! run of the same word holding the lock ends with 75, the words read as the word they name, and a failure
//! is written at the journal's error priority only where the output is the journal.

use std::ffi::OsString;

use bmo_testbed_cli::backup::{failure_lines, output_is_journal};
use bmo_testbed_cli::words::{BackupPruneArgs, BackupWord, Verb, read};

use crate::stand::{ran, testbed};

#[test]
fn a_data_root_with_no_settings_says_nothing_is_backed_up_and_ends_well() {
  let dir = tempfile::tempdir().unwrap();

  // Every word ends the same way: a machine with no settings file is set to back up nothing, which is no
  // fault, so the run says it once on standard output and ends at 0.
  for word in ["snapshot", "media", "drill", "prune"] {
    let printed = ran(&mut testbed(dir.path(), dir.path(), &["backup", word]));

    assert_eq!(printed.code, 0, "backup {word}: {}", printed.err);
    assert_eq!(printed.err, "", "backup {word}");
    assert_eq!(printed.out.lines().count(), 1, "backup {word}: {}", printed.out);
    assert!(
      printed.out.starts_with("backup: nothing is backed up"),
      "backup {word}: {}",
      printed.out
    );
    assert!(
      printed.out.contains(&dir.path().join("env/backup.toml").display().to_string()),
      "backup {word}: {}",
      printed.out
    );
  }
}

// The other state of the settings file, told apart from the one above by a test: it stands, and does not
// read.
#[test]
fn settings_that_do_not_read_are_refused() {
  let dir = tempfile::tempdir().unwrap();

  std::fs::create_dir_all(dir.path().join("env")).unwrap();
  std::fs::write(dir.path().join("env/backup.toml"), "root = 3").unwrap();

  let printed = ran(&mut testbed(dir.path(), dir.path(), &["backup", "drill"]));

  assert_eq!(printed.code, 2, "{}", printed.err);
  assert!(printed.err.contains("do not read"), "{}", printed.err);
}

#[test]
fn a_prune_with_nothing_to_remove_says_so() {
  let dir = tempfile::tempdir().unwrap();
  let store = dir.path().join("store");
  let settings = format!(
    "root = \"{root}\"\nfolders = []\ndatabases = []\nstaging = \"{root}/staging\"\n\
     [[destination]]\nname = \"local\"\nkind = \"rclone\"\nremote = \"{store}\"\ncommand = \"true\"\n",
    root = dir.path().display(),
    store = store.display(),
  );

  std::fs::create_dir_all(dir.path().join("env")).unwrap();
  std::fs::write(dir.path().join("env/backup.toml"), settings).unwrap();

  let printed = ran(&mut testbed(dir.path(), dir.path(), &["backup", "prune", "--dry-run"]));

  assert_eq!(printed.code, 0, "{}", printed.err);
  assert_eq!(printed.out.trim(), "nothing to remove");
}

#[test]
fn a_failure_carries_the_error_priority_on_every_line_only_where_the_output_is_the_journal() {
  assert_eq!(failure_lines("pack failed\nno room", true), "<3>pack failed\n<3>no room");
  assert_eq!(failure_lines("pack failed\nno room", false), "pack failed\nno room");
  assert!(!output_is_journal(None));
  assert!(!output_is_journal(Some("not a stream")));
  assert!(!output_is_journal(Some("0:0")));
}

#[test]
fn a_drill_that_fails_ends_with_its_event_and_no_priority_off_the_journal() {
  let dir = tempfile::tempdir().unwrap();
  let settings = format!(
    "root = \"{root}\"\nfolders = []\ndatabases = []\nstaging = \"{root}/staging\"\n\
     [[destination]]\nname = \"local\"\nkind = \"rclone\"\nremote = \"{root}/store\"\ncommand = \"true\"\n",
    root = dir.path().display(),
  );

  std::fs::create_dir_all(dir.path().join("env")).unwrap();
  std::fs::write(dir.path().join("env/backup.toml"), settings).unwrap();

  // No hook of the machine's is sent the failure.
  let printed =
    ran(testbed(dir.path(), dir.path(), &["backup", "drill"]).env_remove("BMO_TESTBED_EVENT_HOOK"));

  assert_eq!(printed.code, 1, "{}", printed.err);
  assert!(!printed.out.contains("<3>"), "{}", printed.out);
  assert!(
    printed
      .out
      .trim_end()
      .ends_with("restore-drill-failed: The restore drill failed: 1 mismatch(es) or step(s)."),
    "{}",
    printed.out
  );
}

#[test]
fn the_words_read_as_the_word_they_name() {
  let words = |given: &[&str]| {
    read(["bmo-testbed"].iter().chain(given).map(OsString::from))
      .map(|words| words.verb)
      .unwrap_or_else(|why| panic!("{given:?}: {why}"))
  };

  assert!(
    matches!(words(&["backup", "snapshot"]), Verb::Backup(args) if matches!(args.word, BackupWord::Snapshot))
  );
  assert!(matches!(
    words(&["backup", "prune", "--dry-run"]),
    Verb::Backup(args) if matches!(args.word, BackupWord::Prune(BackupPruneArgs { dry_run: true }))
  ));
  assert!(read(["bmo-testbed", "backup"].map(OsString::from)).is_err());
}
