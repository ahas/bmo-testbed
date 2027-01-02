//! The nouns the binary declares to `bmo` (docs/boundary.md, 「The nouns `bmo` serves」): what `nouns`
//! prints, and each noun's words reaching the verb it names.

use std::ffi::OsString;

use bmo_testbed_cli::words::{
  CancelArgs, CargoArgs, CargoWord, ChangeWords, DeployArgs, DeployFlags, DeployWord, HistoryArgs,
  HistoryWord, PruneArgs, SuiteArgs, TestArgs, TestWord, Verb, read,
};

use crate::stand::{ran, testbed};

fn read_words(given: &[&str]) -> Verb {
  let words = ["bmo-testbed"].iter().chain(given).map(OsString::from);

  read(words).map(|words| words.verb).unwrap_or_else(|why| panic!("{given:?}: {why}"))
}

#[test]
fn the_nouns_are_printed_one_a_line() {
  let dir = tempfile::tempdir().unwrap();
  let printed = ran(&mut testbed(dir.path(), dir.path(), &["nouns"]));

  assert_eq!(printed.code, 0, "{}", printed.err);
  assert_eq!(
    printed.out.lines().collect::<Vec<_>>(),
    [
      "wait",
      "test suite",
      "test console",
      "test count",
      "test log",
      "test delete-log",
      "test template",
      "test full",
      "check",
      "imports",
      "cargo",
      "cargo prune",
      "deploy commit",
      "deploy backups",
      "deploy history",
      "deploy cancel",
      "deploy sources",
      "deploy follow",
      "backup snapshot",
      "backup media",
      "backup drill",
      "backup prune",
      "dedupe",
      "install",
      "upgrade",
      "extension",
      "remove",
    ]
  );
}

#[test]
fn every_noun_hands_its_words_to_the_verb_it_names() {
  let dir = tempfile::tempdir().unwrap();

  for (noun, verb) in [
    (&["wait"][..], "wait"),
    (&["test", "suite"], "suite"),
    (&["test", "console"], "test console"),
    (&["test", "count"], "count"),
    (&["test", "log"], "log"),
    (&["test", "template"], "template"),
    (&["test", "full"], "full"),
    (&["check"], "check"),
    (&["imports"], "imports"),
    (&["cargo"], "cargo"),
    (&["cargo", "prune"], "prune"),
    (&["deploy", "commit"], "deploy"),
    (&["deploy", "backups"], "backups"),
    (&["deploy", "history"], "deploy history"),
    (&["deploy", "cancel"], "deploy cancel"),
    (&["backup", "snapshot"], "backup"),
    (&["backup", "media"], "backup"),
    (&["backup", "drill"], "backup"),
    (&["backup", "prune"], "backup"),
    (&["dedupe"], "dedupe"),
    (&["install"], "install"),
    (&["upgrade"], "upgrade"),
    (&["extension"], "extension"),
    (&["remove"], "remove"),
  ] {
    let words: Vec<&str> = noun.iter().copied().chain(["--help"]).collect();
    let usage = ran(&mut testbed(dir.path(), dir.path(), &words));

    assert_eq!(usage.code, 0, "{noun:?}: {}", usage.err);
    assert!(usage.out.starts_with(&format!("usage: bmo-testbed {verb}")), "{noun:?}: {}", usage.out);
  }
}

#[test]
fn the_compound_nouns_read_as_the_verbs_they_name() {
  assert!(matches!(
    read_words(&["test", "suite", "--since", "HEAD"]),
    Verb::Test(TestArgs {
      word: TestWord::Suite(SuiteArgs { since: Some(_), .. })
    })
  ));

  match read_words(&["cargo", "prune", "--all"]) {
    Verb::Cargo(CargoArgs {
      word: Some(CargoWord::Prune(PruneArgs { all: true, .. })),
      ..
    }) => {}
    other => panic!("{other:?}"),
  }

  match read_words(&["cargo", "build", "--release"]) {
    Verb::Cargo(CargoArgs {
      word: None, words, ..
    }) => assert_eq!(words, ["build", "--release"]),
    other => panic!("{other:?}"),
  }

  match read_words(&["deploy", "commit", "--dry-run"]) {
    Verb::Deploy(DeployArgs {
      word: Some(DeployWord::Commit(DeployFlags { dry_run: true, .. })),
      ..
    }) => {}
    other => panic!("{other:?}"),
  }

  match read_words(&["deploy", "backups"]) {
    Verb::Deploy(DeployArgs {
      word: Some(DeployWord::Backups),
      ..
    }) => {}
    other => panic!("{other:?}"),
  }

  match read_words(&["deploy", "cancel", "bmo-deploy-7", "--why", "The batch is held"]) {
    Verb::Deploy(DeployArgs {
      word: Some(DeployWord::Cancel(CancelArgs {
        unit,
        why,
        by: None,
      })),
      ..
    }) => assert_eq!((unit.as_str(), why.as_str()), ("bmo-deploy-7", "The batch is held")),
    other => panic!("{other:?}"),
  }

  // A change of the history reads whatever it is handed, so its refusal is said whatever was asked.
  for (asked, set) in [("set", true), ("remove", false)] {
    match read_words(&["deploy", "history", asked, "7", "--state", "live"]) {
      Verb::Deploy(DeployArgs {
        word: Some(DeployWord::History(HistoryArgs {
          word: Some(word), ..
        })),
        ..
      }) => {
        let ChangeWords { words } = match word {
          HistoryWord::Set(words) if set => words,
          HistoryWord::Remove(words) if !set => words,
          other => panic!("{asked}: {other:?}"),
        };

        assert_eq!(words, ["7", "--state", "live"]);
      }
      other => panic!("{asked}: {other:?}"),
    }
  }
}
