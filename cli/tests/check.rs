//! The `check` verb (docs/boundary.md, 「The verbs」; docs/checks.md): its words, a quick check run alone only
//! where the declaration enables it, and the dashes of a markdown file shown and written only on asking.

use std::path::Path;
use std::process::Command;

use bmo_testbed_cli::check::{checked_part, dashes};
use bmo_testbed_cli::words::CheckPart;
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::turn::Env;

use crate::close_bench::{
  home, main_copy, passed, pushed_elsewhere, read, reading_job, reading_job_running,
};
use crate::stand::{NO_SERVER, Ran, checkout, git, install, ran, testbed, without_server};

fn words(given: &[&str]) -> Vec<String> {
  given.iter().map(|one| (*one).to_owned()).collect()
}

// "reads files or a commit and a log, and refuses both together or a flag it does not read"
#[test]
fn files_and_a_commit_together_and_a_flag_it_does_not_read_are_refused() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  for given in [
    &["check", "--since", "abc", "a.ts"][..],
    &["check", "--fast"],
    &["check", "quick", "--every"],
    &["check", "korean", "--settle", "--kinds"],
    &["check", "dashes"],
  ] {
    let refused = ran(&mut testbed(&repo, dir.path(), given));

    assert_eq!(refused.code, 2, "{given:?}: {}", refused.err);
  }
}

// "a part the declaration does not enable is refused, and quick runs only what it enables"
#[test]
fn a_part_the_declaration_does_not_enable_is_refused() {
  let dir = tempfile::tempdir().unwrap();

  checkout(dir.path(), "testbed = 0\n\n[check]\nquick = [\"layout\"]\n");

  let repo = Repository::read(dir.path()).unwrap();
  let refused = checked_part(CheckPart::Dependencies, &repo, &Env::new(), dir.path());
  let quick = checked_part(
    CheckPart::Quick {
      all: false,
      since: None,
      language: false,
    },
    &repo,
    &Env::new(),
    dir.path(),
  );

  assert_eq!(refused.code, 2);
  assert!(refused.err[0].contains("dependencies"), "{:?}", refused.err);
  assert!(quick.out[0].contains("layout"), "{:?}", quick.out);
  assert!(quick.out.iter().all(|line| !line.contains("dependencies")));
}

// "dashes shows the lines it would change and writes them only with --write"
#[test]
fn dashes_shows_the_lines_it_would_change_and_writes_them_only_with_write() {
  let dir = tempfile::tempdir().unwrap();
  let before = "- A rule \u{2014} its reason\n  wrapped \u{2014} over two lines.\n";

  std::fs::write(dir.path().join("doc.md"), before).unwrap();

  let shown = dashes(&words(&["doc.md"]), dir.path(), false);

  assert_eq!(shown.code, 1);
  assert!(shown.out.iter().any(|line| line.contains("1+ - A rule, its reason")), "{:?}", shown.out);
  assert_eq!(std::fs::read_to_string(dir.path().join("doc.md")).unwrap(), before);

  let written = dashes(&words(&["doc.md"]), dir.path(), true);

  assert_eq!(written.code, 0);
  assert_eq!(
    std::fs::read_to_string(dir.path().join("doc.md")).unwrap(),
    "- A rule, its reason\n  wrapped, over two lines.\n"
  );
  assert_eq!(dashes(&words(&["doc.md"]), dir.path(), false).out, ["no dash to change"]);
  assert_eq!(dashes(&words(&["gone.md"]), dir.path(), false).err, ["no such file: gone.md"]);
}

// "shared-versions --report says a line for each checkout of the registry and how many differ, and ends 1
// where any does"
#[test]
fn shared_versions_report_says_a_line_for_each_checkout_and_how_many_differ() {
  let dir = tempfile::tempdir().unwrap();
  let base = dir.path().join("base");
  let unit = dir.path().join("unit");

  checkout(&base, "testbed = 0\nname = \"shared-base\"\n");
  std::fs::write(base.join("shared-versions.toml"), "[dependencies]\nrt = \"1.4.0\"\n").unwrap();
  git(&base, &["add", "."]);
  git(&base, &["commit", "-q", "-m", "shared versions"]);
  checkout(
    &unit,
    "testbed = 0\nname = \"unit\"\n\n[check]\nquick = [\"shared-versions\"]\n\n[check.shared_versions]\nrepository = \"shared-base\"\n",
  );
  std::fs::write(
    unit.join("Cargo.toml"),
    "[package]\nname = \"unit\"\n\n[dependencies]\nrt = \"1.3.0\"\n",
  )
  .unwrap();
  std::fs::create_dir_all(dir.path().join("data/testbed")).unwrap();
  std::fs::write(
    dir.path().join("data/testbed/checkouts.toml"),
    "checkouts = [\"../../base\", \"../../unit\"]\n",
  )
  .unwrap();

  let repo = Repository::read(&unit).unwrap();
  let env =
    Env::from([("BMO_DATA_DIR".to_owned(), dir.path().join("data").to_string_lossy().into_owned())]);
  let said = checked_part(CheckPart::SharedVersions { report: true }, &repo, &env, &unit);

  assert_eq!(said.code, 1, "{said:?}");
  assert_eq!(
    said.out,
    [
      "shared-base: holds to the shared versions (0 entries)",
      "unit: 1 to fix: lines rt",
      "1 of 2 checkouts differ from shared-versions.toml",
    ]
  );
}

// A checkout of its own declaration, committed on main, then a branch whose commit changes `src/change.txt`;
// the commit main stood on is answered.
fn set_checkout(dir: &std::path::Path, declaration: &str) -> String {
  checkout(dir, declaration);
  std::fs::create_dir_all(dir.join("src")).unwrap();
  std::fs::write(dir.join("src/change.txt"), "before\n").unwrap();
  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "base"]);

  let base = git(dir, &["rev-parse", "HEAD"]);

  git(dir, &["switch", "-q", "-c", "work/1"]);
  std::fs::write(dir.join("src/change.txt"), "after\n").unwrap();
  std::fs::write(dir.join("src/more.txt"), "more\n").unwrap();
  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "the branch's own"]);
  base
}

// "each checkout is planned by its own declaration and its own since, every line names its repository, the last
// lines name each failed repository and its failed steps, and each repository is one test run of kind check"
#[test]
fn a_set_plans_each_checkout_by_its_own_declaration_and_since_and_names_what_failed() {
  use bmo_testbed_client::{TestRunKind, TestRunState, TestRunsQuery};

  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("work/alpha");
  let beta = dir.join("base/beta");
  let data = dir.join("data");
  let mark = dir.join("alpha-ran");
  let alpha_base = set_checkout(
    &alpha,
    &format!(
      "testbed = 0\nname = \"alpha\"\n\n[[check.step]]\nid = \"alpha-step\"\ncommand = \"sh -c 'touch {}'\"\n",
      mark.display()
    ),
  );
  // Fails only once alpha's step has run, since a failure stops every step still to run.
  let beta_base = set_checkout(
    &beta,
    &format!(
      "testbed = 0\nname = \"beta\"\n\n[[check.step]]\nid = \"beta-step\"\ncommand = \"sh -c 'i=0; while [ ! \
       -e {} ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done; sleep 0.5; exit 4'\"\n",
      mark.display()
    ),
  );
  // Beta's change is read since its branch's first commit, so only the file a later commit changed is changed,
  // where its merge base with main would read two.
  let beta_since = git(&beta, &["rev-parse", "HEAD"]);

  std::fs::write(beta.join("src/change.txt"), "later\n").unwrap();
  git(&beta, &["commit", "-q", "-am", "a later one"]);

  let since_word = format!("../../base/beta@{beta_since}");
  let done = ran(
    testbed(&alpha, &data, &["check", "--checkout", ".", "--checkout", &since_word])
      .env("BMO_TESTBED_PLACED", "1"),
  );
  let lines: Vec<&str> = done.out.lines().collect();

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(
    done
      .err
      .contains("check: 2 checkout(s): their reading steps first, then their heavy steps up to"),
    "{}",
    done.err
  );
  assert!(lines.contains(&&*format!("alpha: check: 2 path(s) changed (since {alpha_base}); 0 test file(s), 0 crate(s) tested, 0 checked, 0 project check(s), 0 tool check(s)")), "{}", done.out);
  assert!(lines.contains(&&*format!("beta: check: 1 path(s) changed (since {beta_since}); 0 test file(s), 0 crate(s) tested, 0 checked, 0 project check(s), 0 tool check(s)")), "{}", done.out);
  assert_ne!(beta_since, beta_base);
  assert!(lines.iter().any(|line| line.starts_with("alpha: ok alpha-step")), "{}", done.out);
  assert!(
    lines.iter().any(|line| line.starts_with("beta: FAILED beta-step · exit 4")),
    "{}",
    done.out
  );
  assert!(lines.contains(&"check FAILED: beta: beta-step"), "{}", done.out);
  assert!(!lines.iter().any(|line| line.starts_with("check FAILED: alpha")), "{}", done.out);
  assert!(lines.last().unwrap().starts_with("log: "), "{}", done.out);

  let runs = bmo_testbed_record::Record::open(&data)
    .unwrap()
    .test_runs(&TestRunsQuery::default())
    .unwrap()
    .items;
  let of = |name: &str| runs.iter().find(|run| run.repository_name.as_deref() == Some(name)).unwrap();

  assert_eq!(runs.len(), 2, "{runs:?}");
  assert!(
    runs.iter().all(|run| run.kind == TestRunKind::Check && run.whole == Some(false)),
    "{runs:?}"
  );
  assert_eq!(of("alpha").checkout, alpha.to_string_lossy());
  assert_eq!(of("alpha").commit.as_deref(), Some(&*git(&alpha, &["rev-parse", "HEAD"])));
  assert_eq!(of("alpha").state, TestRunState::Passed);
  assert_eq!(of("beta").checkout, beta.to_string_lossy());
  assert_eq!(of("beta").commit.as_deref(), Some(&*git(&beta, &["rev-parse", "HEAD"])));
  assert_eq!(of("beta").state, TestRunState::Failed);

  // Each run carries the checkouts the set saw, by repository name and the commits each stood on, so a later
  // close can tell what a pass was read against.
  let seen = |name: &str| -> Vec<(String, String, String)> {
    of(name)
      .set
      .clone()
      .unwrap_or_default()
      .into_iter()
      .map(|one| (one.repository, one.head, one.since))
      .collect()
  };
  let expected = vec![
    ("alpha".to_owned(), git(&alpha, &["rev-parse", "HEAD"]), alpha_base.clone()),
    ("beta".to_owned(), git(&beta, &["rev-parse", "HEAD"]), beta_since.clone()),
  ];

  assert_eq!(seen("alpha"), expected, "{:?}", seen("alpha"));
  assert_eq!(seen("beta"), expected, "{:?}", seen("beta"));
}

// A checkout whose personal-data quick check finds a home path faults while it only reads the tree, so the set
// ends before the other checkout runs a step of its own, and the checkout that never started is kept nowhere.
#[test]
fn a_fault_found_reading_the_tree_ends_the_set_before_any_checkout_runs_its_own_steps() {
  use bmo_testbed_client::TestRunsQuery;

  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let faulted = dir.join("work/faulted");
  let building = dir.join("base/building");
  let data = dir.join("data");

  set_checkout(&faulted, "testbed = 0\nname = \"faulted\"\n\n[check]\nquick = [\"personal-data\"]\n");
  // The sample is put together from parts, as the quick check's own tests put their samples together.
  std::fs::write(faulted.join("src/held.txt"), ["/", "home", "/", "somebody", "/work\n"].concat())
    .expect("the file is written");
  git(&faulted, &["add", "."]);
  git(&faulted, &["commit", "-q", "-m", "a line holding a home path"]);
  set_checkout(
    &building,
    "testbed = 0\nname = \"building\"\n\n[[check.step]]\nid = \"slow-step\"\ncommand = \"sh -c 'echo ran'\"\n",
  );

  let done = ran(
    testbed(&faulted, &data, &["check", "--checkout", ".", "--checkout", "../../base/building"])
      .env("BMO_TESTBED_PLACED", "1"),
  );

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(done.out.contains("faulted: FAILED quick checks · exit 1"), "{}\n{}", done.out, done.err);
  assert!(!done.out.contains("building: ok slow-step"), "{}", done.out);
  assert!(!done.out.contains("building: check: 2 path"), "{}", done.out);
  assert!(done.out.contains("check FAILED: faulted: quick checks"), "{}", done.out);

  let runs = bmo_testbed_record::Record::open(&data)
    .unwrap()
    .test_runs(&TestRunsQuery::default())
    .unwrap()
    .items;

  assert_eq!(runs.len(), 1, "{runs:?}");
  assert_eq!(runs[0].repository_name.as_deref(), Some("faulted"));
}

// One checkout's step that runs the tree and another's that reads it: the reading is said first, whatever order
// the checkouts were given in.
#[test]
fn every_checkouts_reading_step_is_said_before_any_checkout_runs_a_step_of_its_own() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let building = dir.join("work/building");
  let reading = dir.join("base/reading");
  let data = dir.join("data");

  set_checkout(
    &building,
    "testbed = 0\nname = \"building\"\n\n[[check.step]]\nid = \"own-step\"\ncommand = \"sh -c 'echo ran'\"\n",
  );
  set_checkout(&reading, "testbed = 0\nname = \"reading\"\n\n[check]\nquick = [\"personal-data\"]\n");

  let done = ran(
    testbed(&building, &data, &["check", "--checkout", ".", "--checkout", "../../base/reading"])
      .env("BMO_TESTBED_PLACED", "1"),
  );
  let lines: Vec<&str> = done.out.lines().collect();
  let said =
    |wanted: &str| lines.iter().position(|line| line.starts_with(wanted)).expect("the line was said");

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(said("reading: ok quick checks") < said("building: ok own-step"), "{}", done.out);
  assert!(said("building: check: ") < said("building: ok own-step"), "{}", done.out);
}

// "a path naming no checkout, two words naming one checkout, a since naming no commit and a since off HEAD's
// history end the call 2 before anything runs, and --checkout is never given with --since or files"
#[test]
fn a_checkout_that_does_not_read_refuses_the_set_before_anything_runs() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");

  checkout(&repo, "testbed = 0\n");
  std::fs::create_dir_all(dir.join("plain")).unwrap();
  git(&repo, &["switch", "-q", "-c", "side"]);
  git(&repo, &["commit", "-q", "--allow-empty", "-m", "off main"]);
  git(&repo, &["switch", "-q", "main"]);

  for (given, said) in [
    (
      &["check", "--checkout", ".", "--checkout", "../plain"][..],
      "../plain names no checkout",
    ),
    (
      &["check", "--checkout", ".", "--checkout", "../repo"],
      "../repo names a checkout another --checkout already names",
    ),
    (
      &["check", "--checkout", ".@no-such-commit"],
      ".@no-such-commit: no-such-commit names no commit",
    ),
    (
      &["check", "--checkout", ".@side"],
      ".@side: side is not an ancestor of the checkout's HEAD",
    ),
    (&["check", "--checkout", ".", "--since", "HEAD"], ""),
    (&["check", "--checkout", ".", "a.ts"], ""),
  ] {
    let refused = ran(testbed(&repo, &dir.join("data"), given).env("BMO_TESTBED_PLACED", "1"));

    assert_eq!(refused.code, 2, "{given:?}: {}", refused.err);
    assert!(refused.err.contains(said), "{given:?}: {}", refused.err);
    assert!(!refused.out.contains("check:"), "{given:?}: {}", refused.out);
  }
}

// "a change check tells of a tailored line it adds and ends as it would have"
#[test]
fn a_tailored_notice_changes_no_exit_code() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n\n[check]\nquick = [\"tailored\"]\n");

  let run = || ran(&mut testbed(&repo, &dir.path().join("data"), &["check"]));
  let before = run();

  std::fs::write(repo.join("added.py"), "if lang == 'xx': pass\n").unwrap();

  let after = run();

  assert!(after.out.contains("notice: tailored: "), "{} {}", after.out, after.err);
  assert_eq!(after.code, before.code, "{} {}", after.out, after.err);
}

// "quick --all is the close's pre-check": the language check runs even where the declaration does not
// enable it and fails a code file holding Hangul; a clean tree with no Cargo workspace passes whole;
// plain quick is unchanged.
#[test]
fn the_pre_check_runs_the_language_check_whole_and_plain_quick_unchanged() {
  let dir = tempfile::tempdir().unwrap();
  let dirty = dir.path().join("dirty");

  checkout(&dirty, "testbed = 0\n\n[check]\nquick = []\n");
  std::fs::write(dirty.join("words.rs"), "// 한글 on a line the ledger does not name\nfn main() {}\n")
    .unwrap();

  let dirty_repo = Repository::read(&dirty).unwrap();
  let over = checked_part(
    CheckPart::Quick {
      all: true,
      since: None,
      language: false,
    },
    &dirty_repo,
    &Env::new(),
    dir.path(),
  );

  assert_eq!(over.code, 1, "{:?}", over.out);
  assert!(over.out.iter().any(|line| line.contains("language: ")), "{:?}", over.out);

  // The plain quick runs only what the declaration enables: nothing here, and not the language check.
  let plain = checked_part(
    CheckPart::Quick {
      all: false,
      since: None,
      language: false,
    },
    &dirty_repo,
    &Env::new(),
    dir.path(),
  );

  assert_eq!(plain.code, 0, "{:?}", plain.out);
  assert!(!plain.out.iter().any(|line| line.contains("language")), "{:?}", plain.out);

  // A whole tree of no Hangul and no Cargo workspace passes, the base named or not.
  let clean = dir.path().join("clean");

  checkout(&clean, "testbed = 0\n\n[check]\nquick = []\n");
  std::fs::write(clean.join("plain.rs"), "fn main() {}\n").unwrap();

  let clean_repo = Repository::read(&clean).unwrap();

  for since in [None, Some("HEAD".to_owned())] {
    let passed = checked_part(
      CheckPart::Quick {
        all: true,
        since,
        language: false,
      },
      &clean_repo,
      &Env::new(),
      dir.path(),
    );

    assert_eq!(passed.code, 0, "{:?}", passed.out);
    assert!(passed.out.iter().any(|line| line.contains("language: ")), "{:?}", passed.out);
  }
}

// "the flag reads": the pre-check words reach the quick part whole.
#[test]
fn the_pre_check_words_read() {
  use bmo_testbed_cli::words::{Verb, read};
  use std::ffi::OsString;

  let given = ["bmo-testbed", "check", "quick", "--all", "--since", "HEAD"]
    .iter()
    .map(OsString::from)
    .collect::<Vec<_>>();
  let words = read(given).expect("the words read");

  match words.verb {
    Verb::Check(args) => match args.part {
      Some(CheckPart::Quick {
        all: true,
        since: Some(since),
        ..
      }) => assert_eq!(since, "HEAD"),
      other => panic!("{other:?}"),
    },
    other => panic!("{other:?}"),
  }
}

// A checkout of `set_checkout`'s whose declaration runs one step and the setup given, which writes what it makes
// under `made/`, a folder git ignores.
fn setup_checkout(dir: &std::path::Path, name: &str, setup: &str) {
  let declaration = format!(
    "testbed = 0\nname = \"{name}\"\n\n[test]\nsetup = [{setup:?}]\n\n[[check.step]]\nid = \"{name}-step\"\ncommand = \"sh -c 'echo {name} ran'\"\n"
  );

  set_checkout(dir, &declaration);
  std::fs::write(dir.join(".gitignore"), "made/\n").unwrap();
  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "ignore what the setup makes"]);
}

// "a change the quick checks refuse is told so before any setup": the check ends 1 naming the fault, where the
// setup alone would have ended it 75, in one checkout and in a set, whose clean checkout is left out.
#[test]
fn a_change_the_quick_checks_refuse_is_said_before_any_setup() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let faulted = dir.join("work/faulted");
  let clean = dir.join("base/clean");
  let data = dir.join("data");

  set_checkout(
    &faulted,
    "testbed = 0\nname = \"faulted\"\n\n[test]\nsetup = [\"exit 4\"]\n\n[check]\nquick = [\"personal-data\"]\n",
  );
  // The sample is put together from parts, as the quick check's own tests put their samples together.
  std::fs::write(faulted.join("src/held.txt"), ["/", "home", "/", "somebody", "/work\n"].concat())
    .expect("the file is written");
  setup_checkout(&clean, "clean", "exit 4");

  for given in [&["check"][..], &["check", "--checkout", ".", "--checkout", "../../base/clean"]] {
    let done = ran(testbed(&faulted, &data, given).env("BMO_TESTBED_PLACED", "1"));

    assert_eq!(done.code, 1, "{given:?}: {}\n{}", done.out, done.err);
    assert!(done.out.contains("FAILED quick checks · exit 1"), "{given:?}: {}", done.out);
    assert!(done.out.contains("src/held.txt:1: "), "{given:?}: {}", done.out);
    assert!(!done.err.contains("setup FAILED"), "{given:?}: {}", done.err);
    assert!(!done.out.contains("clean:"), "{given:?}: {}", done.out);
  }

  let runs = bmo_testbed_record::Record::open(&data)
    .unwrap()
    .test_runs(&bmo_testbed_client::TestRunsQuery::default())
    .unwrap()
    .items;

  assert!(!runs.is_empty());
  assert!(runs.iter().all(|run| run.state == bmo_testbed_client::TestRunState::Failed), "{runs:?}");
}

// A second check of a checkout stands on the pass of the first and names it, `--whole` stands on none, and a
// placed machine narrows only by the ground handed to it.
#[test]
fn a_later_check_stands_on_the_checkout_s_pass_unless_asked_whole_or_placed() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let data = dir.join("data");

  set_checkout(
    &alpha,
    "testbed = 0\nname = \"alpha\"\n\n[[check.step]]\nid = \"alpha-step\"\ncommand = \"sh -c 'echo alpha ran'\"\n",
  );

  let head = git(&alpha, &["rev-parse", "HEAD"]);
  let check = |more: &[&str], placed: bool| {
    let mut command = testbed(&alpha, &data, &[&["check", "--checkout", "."][..], more].concat());

    if placed {
      command.env("BMO_TESTBED_PLACED", "1");
    }

    let done = ran(&mut command);

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    done.out
  };
  let stepped = |out: &str| out.contains("ok alpha-step");
  let over = format!("over the pass on {head}");

  assert!(stepped(&check(&[], false)));

  let second = check(&[], false);

  assert!(second.contains(&over) && !stepped(&second), "{second}");

  for out in [check(&["--whole"], false), check(&[], true)] {
    assert!(!out.contains(&over) && stepped(&out), "{out}");
  }

  let handed = r#"[{"commit":"handed","paths":[],"left":[],"moved":"nothing","rebased":false}]"#;
  let placed = check(&["--ground", handed], true);

  assert!(placed.contains("over the pass on handed") && !stepped(&placed), "{placed}");

  // A pass under another toolchain is nothing to stand on, and a pass under this one is.
  let other = dir.join("cargo-home");

  std::fs::create_dir_all(other.join("bin")).unwrap();
  std::os::unix::fs::symlink("/bin/echo", other.join("bin").join("rustc")).unwrap();

  let under_other = || {
    let done = ran(testbed(&alpha, &data, &["check", "--checkout", "."]).env("CARGO_HOME", &other));

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    done.out
  };

  assert!(stepped(&under_other()));
  assert!(!stepped(&under_other()));
}

// A checkout that passed is not checked again for a commit that moved only path packages' lines of a lock, on
// its own main or in a repository it reads; a moved source file of a crate it builds is checked.
#[test]
fn a_lock_only_commit_after_a_pass_runs_nothing_again() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let base = dir.join("base");
  let data = dir.join("data");
  let write = |at: &std::path::Path, path: &str, text: &str| {
    std::fs::create_dir_all(at.join(path).parent().unwrap()).unwrap();
    std::fs::write(at.join(path), text).unwrap();
  };
  let commit = |at: &std::path::Path| {
    git(at, &["add", "-A"]);
    git(at, &["commit", "-q", "-m", "a change"]);
  };
  let manifest = |name: &str, more: &str| {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{more}")
  };
  let lock = |version: &str| {
    format!(
      "version = 4\n\n[[package]]\nname = \"alpha\"\nversion = \"0.1.0\"\ndependencies = [\"base\"]\n\n\
       [[package]]\nname = \"base\"\nversion = \"{version}\"\n"
    )
  };

  write(&base, "testbed.toml", "testbed = 0\nname = \"base\"\n");
  write(&base, "Cargo.toml", &manifest("base", ""));
  write(&base, "src/lib.rs", "");
  write(
    &base,
    "Cargo.lock",
    "version = 4\n\n[[package]]\nname = \"base\"\nversion = \"0.1.0\"\n",
  );
  git(&base, &["init", "-q", "-b", "main"]);
  commit(&base);

  write(
    &alpha,
    "testbed.toml",
    "testbed = 0\nname = \"alpha\"\n\n[[check.step]]\nid = \"alpha-step\"\ncommand = \"sh -c 'echo alpha ran'\"\n",
  );
  write(&alpha, "Cargo.toml", "[workspace]\nmembers = [\"app\"]\nresolver = \"2\"\n");
  write(
    &alpha,
    "app/Cargo.toml",
    &manifest("alpha", "\n[dependencies]\nbase = { path = \"../../base\" }\n"),
  );
  write(&alpha, "app/src/lib.rs", "");
  write(&alpha, "Cargo.lock", &lock("0.1.0"));
  git(&alpha, &["init", "-q", "-b", "main"]);
  commit(&alpha);
  git(&alpha, &["switch", "-q", "-c", "work/1"]);
  write(&alpha, "note.md", "a note\n");
  commit(&alpha);

  let check = || {
    let done = ran(&mut testbed(&alpha, &data, &["check", "--checkout", "."]));

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    done.out
  };
  let stepped = |out: &str| out.contains("ok alpha-step");

  assert!(stepped(&check()));

  git(&alpha, &["switch", "-q", "main"]);
  write(&alpha, "Cargo.lock", &lock("0.2.0"));
  commit(&alpha);
  git(&alpha, &["switch", "-q", "work/1"]);
  git(&alpha, &["rebase", "-q", "main"]);

  let own = check();

  assert!(own.contains("over the pass on") && !stepped(&own), "{own}");

  write(
    &base,
    "Cargo.lock",
    "version = 4\n\n[[package]]\nname = \"base\"\nversion = \"0.2.0\"\n",
  );
  commit(&base);

  let theirs = check();

  assert!(!stepped(&theirs), "{theirs}");

  write(&base, "src/lib.rs", "// moved\n");
  commit(&base);

  let source = check();

  assert!(stepped(&source), "{source}");
}

// A set's check reads every line's language though its declaration enables none, and what it leaves out of
// the browser files is kept on its run.
#[test]
fn a_set_s_check_runs_the_language_check_and_records_the_browser_files_it_left() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let data = dir.join("data");

  set_checkout(
    &alpha,
    "testbed = 0\nname = \"alpha\"\n\n[test]\nlanguages = [\"bun\"]\nbrowser = [\"screen.test.ts\"]\n",
  );
  std::fs::write(alpha.join("screen.test.ts"), "console.log(0);\n").unwrap();
  git(&alpha, &["add", "."]);
  git(&alpha, &["commit", "-q", "-m", "a screen"]);

  let check = || ran(&mut testbed(&alpha, &data, &["check", "--checkout", ".", "--leave-browser"]));
  let passed = check();

  assert_eq!(passed.code, 0, "{}\n{}", passed.out, passed.err);
  assert!(
    passed.out.contains("left for a later check: 1 browser file(s): screen.test.ts"),
    "{}",
    passed.out
  );

  let run = bmo_testbed_record::Record::open(&data)
    .unwrap()
    .last_passed_check("alpha", &alpha.to_string_lossy())
    .unwrap()
    .expect("the pass");

  assert_eq!(run.left, Some(vec!["screen.test.ts".to_owned()]));

  std::fs::write(alpha.join("words.rs"), "// 한글 on a line no ledger allows\nfn main() {}\n").unwrap();
  git(&alpha, &["add", "."]);
  git(&alpha, &["commit", "-q", "-m", "a line that is not English"]);

  let faulted = check();

  assert_eq!(faulted.code, 1, "{}\n{}", faulted.out, faulted.err);
}

// "a checkout is set up before its first step, and a ready one runs nothing", the working tree left clean
#[test]
fn the_change_check_sets_a_fresh_checkout_up_once() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let data = dir.join("data");
  let counted = dir.join("setup-count");

  setup_checkout(
    &alpha,
    "alpha",
    &format!("echo run >> '{}' && mkdir -p made && echo made > made/out", counted.display()),
  );

  let check = || ran(testbed(&alpha, &data, &["check"]).env("BMO_TESTBED_PLACED", "1"));
  let first = check();
  let again = check();

  assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
  assert_eq!(first.out.lines().next(), Some("setup: 1 step(s) run, the checkout is ready"));
  assert!(first.out.lines().any(|line| line.starts_with("ok alpha-step")), "{}", first.out);
  assert_eq!(again.code, 0, "{}\n{}", again.out, again.err);
  assert!(!again.out.contains("setup:"), "{}", again.out);
  assert_eq!(std::fs::read_to_string(&counted).unwrap(), "run\n");
  assert_eq!(git(&alpha, &["status", "--porcelain"]), "");
}

// "the log a check names stands once it ended, and a later run of the checkout writes a log of its own, so it never
// writes over the log an earlier run named"
#[test]
fn the_log_a_check_names_stands_after_it_and_a_later_run_leaves_it() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let data = dir.join("data");

  set_checkout(
    &alpha,
    "testbed = 0\nname = \"alpha\"\n\n[[check.step]]\nid = \"alpha-step\"\ncommand = \"sh -c 'echo alpha ran'\"\n",
  );

  let check = || ran(testbed(&alpha, &data, &["check"]).env("BMO_TESTBED_PLACED", "1"));
  let named = |done: &crate::stand::Ran| {
    let last = done.out.lines().last().unwrap_or_default();

    std::path::PathBuf::from(
      last.strip_prefix("log: ").unwrap_or_else(|| panic!("{}\n{}", done.out, done.err)),
    )
  };
  let first = check();
  let first_log = named(&first);
  let first_text = std::fs::read_to_string(&first_log).unwrap();
  let again = check();
  let again_log = named(&again);

  assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
  assert!(first_log.starts_with(data.join("testbed")), "{first_log:?}");
  assert!(again_log.is_file(), "{again_log:?}");
  assert_ne!(first_log, again_log);
  assert_eq!(std::fs::read_to_string(&first_log).unwrap(), first_text);
}

// "a failed setup is no failed test": nothing runs and no test run is kept, the check ends 75 naming the line
// and how it ended, under the repository's name in a set, and a `--json` command run carries 75
#[test]
fn a_failed_setup_ends_the_check_not_run_naming_the_line() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let beta = dir.join("beta");
  let data = dir.join("data");

  setup_checkout(&beta, "beta", "echo frozen lockfile changed; exit 4");

  let alone = ran(testbed(&beta, &data, &["check", "--json"]).env("BMO_TESTBED_PLACED", "1"));
  let answer: serde_json::Value = serde_json::from_str(alone.out.trim()).unwrap();

  assert_eq!(alone.code, 75, "{}\n{}", alone.out, alone.err);
  assert_eq!(answer["exitCode"], 75, "{}", alone.out);
  assert!(
    alone
      .err
      .contains("setup FAILED, nothing was tested: `echo frozen lockfile changed; exit 4` exit 4"),
    "{}",
    alone.err
  );
  assert!(alone.err.contains("\n  frozen lockfile changed"), "{}", alone.err);
  assert!(!alone.err.contains("beta-step"), "{}", alone.err);

  let set = ran(testbed(&beta, &data, &["check", "--checkout", "."]).env("BMO_TESTBED_PLACED", "1"));
  let runs = bmo_testbed_record::Record::open(&data)
    .unwrap()
    .test_runs(&bmo_testbed_client::TestRunsQuery::default())
    .unwrap()
    .items;

  assert_eq!(set.code, 75, "{}\n{}", set.out, set.err);
  assert!(set.err.contains("beta: setup FAILED, nothing was tested:"), "{}", set.err);
  assert!(!set.out.contains("beta-step"), "{}", set.out);
  assert!(runs.is_empty(), "{runs:?}");
}

// "`setup` makes the checkout it stands in ready by its declared setup, as a change check would, and runs nothing
// while the mark matches": a worktree made for a job is installed before its first turn
#[test]
fn the_setup_verb_readies_a_checkout_once_and_shares_the_check_s_mark() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let gamma = dir.join("gamma");
  let data = dir.join("data");
  let counted = dir.join("setup-count");

  setup_checkout(
    &gamma,
    "gamma",
    &format!("echo run >> '{}' && mkdir -p made && echo made > made/out", counted.display()),
  );

  let first = ran(&mut testbed(&gamma, &data, &["setup"]));
  let again = ran(&mut testbed(&gamma, &data, &["setup"]));
  let check = ran(testbed(&gamma, &data, &["check"]).env("BMO_TESTBED_PLACED", "1"));

  assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
  assert_eq!(first.out.lines().last(), Some("setup: 1 step(s) run, the checkout is ready"));
  assert_eq!(again.code, 0, "{}\n{}", again.out, again.err);
  assert_eq!(again.out.trim(), "setup: the checkout is ready, nothing ran");
  assert_eq!(check.code, 0, "{}\n{}", check.out, check.err);
  assert!(!check.out.contains("setup:"), "{}", check.out);
  assert_eq!(std::fs::read_to_string(&counted).unwrap(), "run\n");
}

// "a project's locked packages are installed by the checkout's setup, with no step declared": the change check,
// `setup` and `placed --setup` make the same list, so one's mark readies the others
#[test]
fn a_project_s_locked_packages_are_installed_wherever_a_checkout_is_set_up() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let epsilon = dir.join("epsilon");
  let data = dir.join("data");
  let installed = dir.join("installed");
  let bin = dir.join("bin");

  std::fs::create_dir_all(&bin).unwrap();
  install(
    &format!(
      "#!/bin/sh\n[ \"$1\" = install ] || exit 0\necho \"$PWD $*\" >> '{}'\nmkdir -p node_modules\n",
      installed.display()
    ),
    &bin.join("bun"),
  );
  set_checkout(
    &epsilon,
    "testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n\n[projects]\npaths = [\"client\"]\n",
  );
  std::fs::create_dir_all(epsilon.join("client")).unwrap();
  std::fs::write(epsilon.join("client/package.json"), "{\"scripts\": {\"check\": \"true\"}}\n").unwrap();
  std::fs::write(epsilon.join("client/bun.lock"), "{}\n").unwrap();
  std::fs::write(epsilon.join(".gitignore"), "node_modules/\n").unwrap();
  git(&epsilon, &["add", "."]);
  git(&epsilon, &["commit", "-q", "-m", "a project"]);

  let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
  let run =
    |args: &[&str]| ran(testbed(&epsilon, &data, args).env("PATH", &path).env("BMO_TESTBED_PLACED", "1"));
  let line = format!("{} install --frozen-lockfile\n", epsilon.join("client").display());

  let checked = run(&["check"]);

  assert_eq!(checked.code, 0, "{}\n{}", checked.out, checked.err);
  assert_eq!(checked.out.lines().next(), Some("setup: 1 step(s) run, the checkout is ready"));
  assert_eq!(std::fs::read_to_string(&installed).unwrap(), line);

  let ready = run(&["setup"]);

  assert_eq!(ready.out.trim(), "setup: the checkout is ready, nothing ran", "{}", ready.err);

  let placed = run(&["placed", "--setup", "--", "true"]);

  assert_eq!(placed.code, 0, "{}\n{}", placed.out, placed.err);
  assert_eq!(std::fs::read_to_string(&installed).unwrap(), line.repeat(2));
}

// "a setup that fails ends 75 with the line and how it ended"
#[test]
fn the_setup_verb_ends_not_run_on_a_failing_line() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let delta = dir.join("delta");
  let data = dir.join("data");

  setup_checkout(&delta, "delta", "echo no lockfile; exit 3");

  let failed = ran(&mut testbed(&delta, &data, &["setup"]));

  assert_eq!(failed.code, 75, "{}\n{}", failed.out, failed.err);
  assert!(failed.err.contains("`echo no lockfile; exit 3` exit 3"), "{}", failed.err);
}

// "a passed check's test times are kept on its commit, and held to those of commits its base holds alone", by
// the check of one checkout and of several
#[test]
fn a_passed_check_keeps_its_times_and_holds_them_to_the_base_s_commits_alone() {
  use bmo_testbed_record::{Record, TestTime};

  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let data = dir.join("data");
  let base = set_checkout(
    &alpha,
    "testbed = 0\nname = \"alpha\"\n\n[[check.step]]\nid = \"tests\"\ncommand = \"sh -c 'echo \\\"test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 600.00s\\\"'\"\n",
  );
  let head = git(&alpha, &["rev-parse", "HEAD"]);

  git(&alpha, &["switch", "-q", "-c", "side", &base]);
  git(&alpha, &["commit", "-q", "--allow-empty", "-m", "never merged"]);

  let side = git(&alpha, &["rev-parse", "HEAD"]);

  git(&alpha, &["switch", "-q", "work/1"]);

  let time = |commit: &str, seconds: f64| TestTime {
    repository: "alpha".to_owned(),
    commit: commit.to_owned(),
    step: "tests".to_owned(),
    seconds,
    at: bmo_testbed_core::queue::now_ms(),
  };

  Record::open(&data)
    .unwrap()
    .write_test_times(&[time(&base, 120.0), time(&side, 900.0)])
    .unwrap();

  for given in [&["check"][..], &["check", "--checkout", "."]] {
    let done = ran(testbed(&alpha, &data, given).env("BMO_TESTBED_PLACED", "1"));

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    assert!(done.out.contains("against 2.0 min"), "{given:?}: {}", done.out);
  }

  let kept = Record::open(&data).unwrap().test_times("alpha").unwrap();
  let of_head: Vec<f64> = kept.iter().filter(|one| one.commit == head).map(|one| one.seconds).collect();

  assert_eq!(of_head, [600.0, 600.0]);
}

// "a narrowed check, one that leaves browser files out, or one that runs nothing keeps no test time and is held
// to none"
#[test]
fn a_check_narrowed_by_a_pass_keeps_no_time_and_is_held_to_none() {
  use bmo_testbed_record::Record;

  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let data = dir.join("data");
  let base = set_checkout(
    &alpha,
    "testbed = 0\nname = \"alpha\"\n\n[[check.step]]\nid = \"tests\"\ncommand = \"sh -c 'echo \\\"test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 600.00s\\\"'\"\n\n[[check.step]]\nid = \"docs\"\ncommand = \"true\"\nwhen = [\"docs/**\"]\n",
  );
  let checked = || {
    let since = format!(".@{base}");
    let done = ran(&mut testbed(&alpha, &data, &["check", "--checkout", &since]));

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    done.out
  };
  let commit = |path: &str| {
    std::fs::create_dir_all(alpha.join(path).parent().unwrap()).unwrap();
    std::fs::write(alpha.join(path), "words\n").unwrap();
    git(&alpha, &["add", "."]);
    git(&alpha, &["commit", "-q", "-m", path]);
  };
  let kept = || Record::open(&data).unwrap().test_times("alpha").unwrap().len();

  commit("docs/page.md");
  checked();
  assert_eq!(kept(), 1);

  // Nothing moved since the pass: nothing runs.
  checked();
  // The documents did not move, so their step is left to the pass.
  commit("notes.txt");

  let narrowed = checked();

  assert!(narrowed.contains("over the pass on"), "{narrowed}");
  assert!(narrowed.contains("ok tests") && !narrowed.contains("ok docs"), "{narrowed}");
  assert!(!narrowed.contains("against"), "{narrowed}");
  assert_eq!(kept(), 1);
}

// A library beside the checkout that the build reads by a path counts as moved once a file of it does.
#[test]
fn a_moved_sibling_library_owes_the_steps_again() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let (alpha, beta) = (dir.join("alpha"), dir.join("beta"));
  let data = dir.join("data");
  let manifest = |name: &str, more: &str| {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{more}")
  };

  set_checkout(&beta, "testbed = 0\nname = \"beta\"\n");
  set_checkout(
    &alpha,
    "testbed = 0\nname = \"alpha\"\n\n[[check.step]]\nid = \"alpha-step\"\ncommand = \"true\"\n",
  );

  for (root, name, more) in [
    (&beta, "beta", ""),
    (&alpha, "alpha", "\n[dependencies]\nbeta = { path = \"../beta\" }\n"),
  ] {
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), "").unwrap();
    std::fs::write(root.join("Cargo.toml"), manifest(name, more)).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "a package"]);
  }

  let checked = || {
    let done = ran(&mut testbed(&alpha, &data, &["check", "--checkout", ".@HEAD"]));

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    done.out
  };

  assert!(checked().contains("ok alpha-step"));

  let still = checked();

  assert!(!still.contains("ok alpha-step"), "{still}");

  std::fs::write(beta.join("src/lib.rs"), "// moved\n").unwrap();
  git(&beta, &["commit", "-qam", "moved"]);

  let moved = checked();

  assert!(moved.contains("ok alpha-step"), "{moved}");

  // Changes and untracked files left in the sibling are told by their content: the same ones keep the pass, and
  // a changed one owes the steps.
  std::fs::create_dir_all(beta.join("package/dist")).unwrap();

  for (file, text) in [
    ("package/dist/built", "one"),
    ("package/dist/built", "two"),
    ("src/lib.rs", "pub fn one() {}\n"),
    ("src/lib.rs", "pub fn two() {}\n"),
  ] {
    std::fs::write(beta.join(file), text).unwrap();

    let changed = checked();

    assert!(changed.contains("ok alpha-step"), "{file} {text}: {changed}");

    let left = checked();

    assert!(!left.contains("ok alpha-step"), "{file} {text}: {left}");
  }
}

// "a consumer the change breaks fails the check, names the file and line, and leaves no pass standing"
#[test]
fn a_change_that_breaks_a_consumer_fails_the_check_and_is_no_pass() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let base = crate::consumers::machine(&dir);

  crate::consumers::changed(&dir, "used/src/lib.rs", crate::consumers::WIDER);

  let done = crate::consumers::checked(&dir, &base);
  let passed = ran(&mut testbed(&dir.join("shared"), &dir.join("data"), &["passed", "--check"]));

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);

  let failed = done
    .out
    .lines()
    .find(|line| line.starts_with("check FAILED: app: does not build against shared "));
  let failed = failed.unwrap_or_else(|| panic!("{}\n{}", done.out, done.err));

  assert!(failed.contains("src/lib.rs:2:5"), "{failed}");
  assert!(done.out.contains("consumers: front not built"), "{}", done.out);
  assert_ne!(passed.code, 0, "{}", passed.out);
}

// "a crate no other repository reads brings no consumer check"
#[test]
fn a_change_of_a_crate_nobody_reads_lays_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let base = crate::consumers::machine(&dir);

  crate::consumers::changed(&dir, "unused/src/lib.rs", "pub fn added() {}\n");

  let done = crate::consumers::checked(&dir, &base);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!dir.join("data/testbed/consumers").exists());
}

#[test]
fn the_rules_and_names_parts_run_alone() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(
    &repo,
    "testbed = 0\n[check]\nquick = [\"rules\", \"names\"]\n[[check.rule]]\nid = \"no-marker\"\nfiles = [\"*.txt\"]\nline = \"FIXME\"\nwhy = \"mend it\"\n",
  );
  std::fs::write(repo.join("held.txt"), "one\nFIXME\n").unwrap();

  let rules = ran(&mut testbed(&repo, dir.path(), &["check", "rules"]));
  let names = ran(testbed(&repo, dir.path(), &["check", "names"]).env_remove("BMO_NAMES_LIST"));

  assert_eq!(rules.code, 1, "{}", rules.err);
  assert!(rules.out.contains("held.txt:2: no-marker: mend it"), "{}", rules.out);
  assert_eq!(names.code, 0, "{}", names.err);
  assert!(names.out.contains("the names were not checked"), "{}", names.out);
}

// "the change check says the copy a change adds that another repository holds, and ends as it would without"
#[test]
fn the_change_check_says_an_added_copy_and_ends_as_it_would_without() {
  let dir = tempfile::tempdir().unwrap();
  let (own, other) = (dir.path().join("own"), dir.path().join("other"));
  let code: String = (0..10).map(|line| format!("let value_{line} = read_value({line});\n")).collect();

  checkout(&own, "testbed = 0\nname = \"own\"\n");
  checkout(&other, "testbed = 0\nname = \"other\"\n");
  std::fs::write(other.join("held.rs"), &code).unwrap();
  git(&other, &["add", "."]);
  git(&other, &["commit", "-q", "-m", "held"]);
  std::fs::write(dir.path().join("checkouts.toml"), "checkouts = [\"own\", \"other\"]\n").unwrap();
  std::fs::write(own.join("added.rs"), &code).unwrap();

  let run = |registry: &str| {
    ran(testbed(&own, dir.path(), &["check"]).env("BMO_TESTBED_CHECKOUTS", dir.path().join(registry)))
  };
  let (told, untold) = (run("checkouts.toml"), run("none.toml"));

  assert!(told.out.contains("notice: own: added.rs:1-10"), "{}{}", told.out, told.err);
  assert_eq!(told.code, untold.code, "{}{}", told.out, told.err);
}

#[test]
fn a_check_whose_tests_are_handed_a_server_that_does_not_stand_runs_no_step() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n\n[test.database]\n");
  std::fs::write(
    repo.join("probe.test.ts"),
    "import { test } from \"bun:test\";\nawait Bun.write(\"ran\", \"\");\ntest(\"one\", () => {});\n",
  )
  .unwrap();

  let mut command = testbed(&repo, dir.path(), &["check", "probe.test.ts"]);
  let done = ran(without_server(&mut command, dir.path()).env("BMO_TESTBED_PLACED", "1"));

  assert_eq!(done.code, 75, "{}\n{}", done.out, done.err);
  assert!(done.err.contains(NO_SERVER), "{}", done.err);
  assert!(!repo.join("ran").exists(), "{}", done.out);
}

#[test]
fn a_check_of_a_repository_declaring_no_database_goes_on_without_a_server() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");
  std::fs::create_dir_all(repo.join("src")).unwrap();
  std::fs::write(
    repo.join("Cargo.toml"),
    "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
  )
  .unwrap();
  std::fs::write(repo.join("src/lib.rs"), "#[test]\nfn one() {}\n").unwrap();

  let mut command = testbed(&repo, dir.path(), &["check", "src/lib.rs"]);
  let done = ran(without_server(&mut command, dir.path()).env("BMO_TESTBED_PLACED", "1"));

  assert!(done.err.contains(NO_SERVER), "{}\n{}", done.out, done.err);
  assert_ne!(done.code, 75, "{}\n{}", done.out, done.err);
  assert!(done.out.contains("cargo test"), "{}\n{}", done.out, done.err);
}

// With no service manager to be had a step stands in one group beside the check, so the kernel must kill it first.
#[test]
fn a_step_with_no_fence_runs_ahead_of_the_check_for_the_memory_killer() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("alpha");

  // The step reads its own score, then that of the testbed process it stands under.
  std::fs::write(
    dir.path().join("score.sh"),
    "cat /proc/self/oom_score_adj > step\np=$$\nwhile [ \"$p\" -gt 1 ] && [ \"$(cat /proc/$p/comm)\" != bmo-testbed ]; do\n  p=$(sed -n 's/^PPid:[[:space:]]*//p' /proc/$p/status)\ndone\ncat /proc/$p/oom_score_adj > above\n",
  )
  .unwrap();
  set_checkout(
    &repo,
    "testbed = 0\nname = \"alpha\"\n\n[[check.step]]\nid = \"score\"\ncommand = \"sh ../score.sh\"\n",
  );

  let done = ran(&mut testbed(&repo, &dir.path().join("data"), &["check", "--checkout", "."]));
  let read = |path: &std::path::Path| std::fs::read_to_string(path).unwrap();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(read(&repo.join("step")), "1000\n");
  assert_eq!(read(&repo.join("above")), read(std::path::Path::new("/proc/self/oom_score_adj")));
}

// A Rust function of `lines` counted lines.
fn long_function(name: &str, lines: usize) -> String {
  let body: String = (0..lines - 2).map(|at| format!("  let v{at} = {at};\n")).collect();

  format!("fn {name}() {{\n{body}}}\n")
}

#[test]
fn a_function_added_past_the_limit_fails_the_check_and_the_pre_check_and_no_static_check() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");
  std::fs::write(repo.join("stood.rs"), long_function("stood", 160)).unwrap();
  git(&repo, &["add", "-A"]);
  git(&repo, &["commit", "-qm", "stood"]);

  let run = |given: &[&str]| ran(&mut testbed(&repo, &dir.path().join("data"), given));
  let passed = run(&["check", "quick", "--all", "--since", "HEAD"]);

  assert_eq!(passed.code, 0, "{} {}", passed.out, passed.err);

  std::fs::write(repo.join("added.rs"), long_function("added", 151)).unwrap();

  for given in [
    &["check"][..],
    &["check", "--checkout", "."],
    &["check", "quick", "--all", "--since", "HEAD"],
  ] {
    let refused = run(given);

    assert_eq!(refused.code, 1, "{given:?}: {} {}", refused.out, refused.err);
    assert!(
      refused.out.contains("added.rs:1: added holds 151 lines"),
      "{given:?}: {} {}",
      refused.out,
      refused.err
    );
    assert!(!refused.out.contains("stood holds"), "{given:?}: {}", refused.out);
  }

  let gate = run(&["check", "static", "--since", "HEAD"]);

  assert_eq!(gate.code, 0, "{} {}", gate.out, gate.err);
}

// An ordinary check in the job's checkout, its home the test's.
fn checking(home: &Path, at: &Path) -> Command {
  let mut command = testbed(at, home, &["check"]);

  command.env("HOME", home);
  command
}

// A commit landed on the remote's main as a merge of this machine lands it: git here knows it at once.
fn landed(home: &Path, name: &str, word: &str) {
  pushed_elsewhere(home, name, word);
  git(&home.join("repos").join(name), &["fetch", "-q", "origin"]);
}

// `landed` under a commit dated past any base a branch of the test has, however fast the test ran.
fn landed_later(home: &Path, name: &str, word: &str) {
  pushed_elsewhere(home, name, word);

  let pusher = home.join("pushers").join(name);
  let dated = Command::new("git")
    .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
    .args(["commit", "-q", "--amend", "--no-edit"])
    .env("GIT_COMMITTER_DATE", "2099-01-01T00:00:00Z")
    .current_dir(&pusher)
    .status()
    .unwrap();

  assert!(dated.success());
  git(&pusher, &["push", "-q", "--force", "origin", "HEAD:main"]);
  git(&home.join("repos").join(name), &["fetch", "-q", "origin"]);
}

#[test]
fn an_ordinary_check_reads_the_main_this_machine_knows_of_a_copy_behind_it_and_tells_its_steps() {
  let (_dir, home) = home();
  let lib = main_copy(&home, "lib");

  landed(&home, "lib", "remote\n");

  let script = "cat ../lib/word > $HOME/words; printf %s $BMO_TESTBED_MAINS_CURRENT > $HOME/told";
  let (at, _) = reading_job_running(&home, &["lib"], script);

  passed(&ran(&mut checking(&home, &at)));
  assert_eq!(read(&home.join("words")), "remote\n");
  assert_eq!(read(&home.join("told")), "1");

  // A testbed a check's step starts moves nothing under that check.
  landed(&home, "lib", "later\n");
  passed(&ran(checking(&home, &at).env("BMO_TESTBED_MAINS_CURRENT", "1")));
  assert_eq!(read(&lib.join("word")), "remote\n");
}

#[test]
fn a_set_of_several_checkouts_that_cannot_ask_a_remote_says_so_and_goes_on() {
  let (_dir, home) = home();

  main_copy(&home, "lib");

  let (at, _) = reading_job(&home, &["lib"]);
  let gone = home.join("remotes/gone.git");

  git(&home.join("repos/lib"), &["remote", "set-url", "origin", &gone.to_string_lossy()]);
  checkout(&home.join("jobs/a/other"), "testbed = 0\nname = \"other\"\n");

  let mut set = testbed(&at, &home, &["check", "--checkout", ".@HEAD", "--checkout", "../other@HEAD"]);
  let done = ran(set.env("HOME", &home));

  passed(&done);
  assert!(done.err.contains("lib") && done.err.contains("gone.git"), "{}", done.err);
}

// A program of `name` standing first on PATH that writes its words down and runs `then`.
fn stood_in(bin: &Path, name: &str, then: &str) {
  let at = bin.join(name);

  std::fs::create_dir_all(bin).unwrap();
  std::fs::write(&at, format!("#!/bin/sh\necho \"{name} $*\" >> \"$HOME/calls\"\n{then}\n")).unwrap();
  std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

#[test]
fn an_ordinary_run_asks_no_remote_and_learns_what_it_reads_only_once_where_a_copy_calls_for_it() {
  let (_dir, home) = home();

  main_copy(&home, "lib");

  let (at, _) = reading_job(&home, &["lib"]);

  std::fs::write(at.join("Cargo.toml"), "[workspace]\n").unwrap();

  let real = Command::new("sh").args(["-c", "command -v git"]).output().unwrap();
  let real = String::from_utf8(real.stdout).unwrap();
  let bin = home.join("bin");

  stood_in(&bin, "git", &format!("exec {} \"$@\"", real.trim()));
  stood_in(&bin, "cargo", "case $1 in metadata) echo '{\"packages\":[]}' ;; esac");

  let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
  let run = || {
    std::fs::write(home.join("calls"), "").unwrap();

    let mut command = testbed(&at, &home, &["cargo", "test"]);

    // The testbed runs the Cargo home's own cargo where it has one, so the test's home holds none.
    command.env("HOME", &home).env("PATH", &path).env("CARGO_HOME", home.join("cargo-home"));

    let done = ran(&mut command);
    let calls = read(&home.join("calls"));

    assert_eq!(done.code, 0, "{}\n{}\nCALLS\n{calls}", done.out, done.err);
    calls
  };
  let asked_remote = |calls: &str| {
    calls.lines().any(|line| {
      line.starts_with("git ") && line.split(' ').any(|word| ["ls-remote", "fetch"].contains(&word))
    })
  };
  let learnt = |calls: &str| calls.lines().any(|line| line.starts_with("cargo metadata"));
  let still = run();

  assert!(!asked_remote(&still) && !learnt(&still), "{still}");

  // The branch falls behind its main while the copy moves past its base, so what it reads is to be told.
  let app = home.join("repos/app");

  std::fs::write(app.join("more"), "").unwrap();
  git(&app, &["add", "-A"]);
  git(&app, &["commit", "-q", "-m", "more"]);
  landed_later(&home, "lib", "remote\n");

  let first = run();
  let second = run();

  assert!(!asked_remote(&first) && !asked_remote(&second), "{first}\n{second}");
  assert!(learnt(&first) && !learnt(&second), "{first}\n{second}");

  // The sibling's link pointed at another checkout is another reading, though its files say the same.
  let other = home.join("jobs/other-lib");
  let link = home.join("jobs/a/lib");

  git(
    &home,
    &["clone", "-q", &home.join("mains/lib").to_string_lossy(), &other.to_string_lossy()],
  );
  std::fs::remove_file(&link).unwrap();
  std::os::unix::fs::symlink(&other, &link).unwrap();

  let repointed = run();

  assert!(learnt(&repointed), "{repointed}");
}

#[test]
fn a_failed_check_runs_once_more_only_where_a_copy_it_reads_moved_under_it() {
  let (_dir, home) = home();

  main_copy(&home, "lib");

  // Fails the first time, having moved the copy it reads.
  let script = "echo run >> $HOME/runs; test -e $HOME/moved && exit 0; touch $HOME/moved; \
                git -C ../lib -c user.name=T -c user.email=t@example.com commit -q --allow-empty -m on; exit 1";
  let (at, _) = reading_job_running(&home, &["lib"], script);
  let done = ran(&mut checking(&home, &at));

  passed(&done);
  assert_eq!(read(&home.join("runs")), "run\nrun\n");
  assert!(done.err.contains("lib moved while this ran"), "{}", done.err);

  // With the step's mark there and nothing moving, a failure is the answer at once.
  std::fs::remove_file(home.join("runs")).unwrap();
  std::fs::write(home.join("fail"), "").unwrap();
  std::fs::write(at.join("testbed.toml"), read(&at.join("testbed.toml")).replace("exit 0", "exit 1"))
    .unwrap();

  let done = ran(&mut checking(&home, &at));

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert_eq!(read(&home.join("runs")), "run\n");
}

#[test]
fn a_branch_behind_its_main_is_told_as_the_run_starts_and_again_where_it_fails() {
  let (_dir, home) = home();

  main_copy(&home, "lib");

  let (at, _) = reading_job_running(&home, &["lib"], "test ! -e $HOME/fail");

  // The branch's main moves on, and the copy it reads holds a commit made after the branch's base.
  let app = home.join("repos/app");

  std::fs::write(app.join("more"), "").unwrap();
  git(&app, &["add", "-A"]);
  git(&app, &["commit", "-q", "-m", "more"]);
  landed_later(&home, "lib", "remote\n");

  let started = "app is 1 commit(s) behind main";
  let ended = "rebase app onto main";
  let done = ran(&mut checking(&home, &at));

  passed(&done);
  assert!(done.err.contains(started) && !done.err.contains(ended), "{}", done.err);

  std::fs::write(home.join("fail"), "").unwrap();

  let done = ran(&mut checking(&home, &at));

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(done.err.contains(started), "{}", done.err);
  let ends_told = |done: &Ran| done.err.trim_end().lines().last().is_some_and(|line| line.contains(ended));

  assert!(ends_told(&done), "{}", done.err);

  let since = git(&at, &["merge-base", "HEAD", "main"]);
  let mut set = testbed(&at, &home, &["check", "--checkout", &format!(".@{since}")]);
  let done = ran(set.env("HOME", &home));

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(ends_told(&done), "{}", done.err);
}

#[test]
fn a_copy_another_run_moved_is_set_up_again_before_a_run_reads_it() {
  let (_dir, home) = home();
  let lib = main_copy(&home, "lib");
  let setup = |word: &str| {
    format!("testbed = 0\nname = \"lib\"\n\n[test]\nsetup = [\"echo {word} >> $HOME/setups\"]\n")
  };

  pushed_declaration(&home, "lib", &setup("one"));
  git(&home.join("repos/lib"), &["fetch", "-q", "origin"]);

  let (at, _) = reading_job(&home, &["lib"]);

  passed(&ran(&mut checking(&home, &at)));
  assert_eq!(read(&home.join("setups")), "one\n");

  pushed_declaration(&home, "lib", &setup("two"));
  git(&home.join("repos/lib"), &["fetch", "-q", "origin"]);
  git(&lib, &["checkout", "-q", "--detach", "origin/main"]);
  passed(&ran(&mut checking(&home, &at)));
  assert_eq!(read(&home.join("setups")), "one\ntwo\n");
}

// A declaration onto the remote's main of `name` from a clone the base never hears of.
fn pushed_declaration(home: &Path, name: &str, declaration: &str) {
  pushed_elsewhere(home, name, declaration);

  let pusher = home.join("pushers").join(name);

  std::fs::write(pusher.join("testbed.toml"), declaration).unwrap();
  git(&pusher, &["commit", "-q", "-am", "declare"]);
  git(&pusher, &["push", "-q", "origin", "HEAD:main"]);
}
