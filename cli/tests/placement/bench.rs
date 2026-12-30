//! A run on the placed machine: the bench made ready from the remote that machine can reach or empty where it can
//! reach none, the run the testbed's `placed` verb there, settings that do not read leaving the run here, the
//! shared versions laid over their copy as their main branch holds them and a placed check from a copy of the
//! shared repository reading them there, the copy carrying what git sees in the tree, a file a `!` line takes back
//! among them, the copy going by content so a file whose time is older than the bench's last build is built there
//! again, a run from a folder below the checkout's top running in that folder there and one from a folder the
//! bench copy leaves out kept here, and the `placed` verb refusing a folder the bench does not hold.

use super::*;

// "every minute in which no byte of its output came over the connection, the caller says on standard error that
// it still runs there": a run on the machine the settings name whose command there writes to its log and says
// nothing for several of the test's short minutes is said to run on there.
#[test]
fn a_run_on_the_placed_machine_whose_output_does_not_come_back_says_it_still_runs() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  let release = dir.join("release");
  let held = format!("while [ ! -e {} ]; do sleep 0.02; done", release.display());
  let run = testbed(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", &held])
    .env("HOME", &dir)
    .env_remove("BMO_TESTBED_PLACEMENT")
    .env(STANDING_VARIABLE, "50")
    .spawn()
    .expect("the binary starts");
  let done = heard_out(run, "the line saying it still runs there", |heard| {
    if says_still_running(heard, "machine-2") {
      std::fs::write(&release, "").unwrap();
    }
  });

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(says_still_running(&done.err, "machine-2"), "{}", done.err);
}

// "the placed machine the settings name runs the command in a bench there, set up first, and its code and
// output come back"
#[test]
fn a_machine_the_settings_name_runs_the_command_in_a_bench_there() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(
    &repo,
    "testbed = 0\n\n[test]\nsetup = [\"cp \\\"$BMO_TESTBED_CHECKOUTS\\\" set-up.txt\"]\n",
  );
  std::fs::write(repo.join(".gitignore"), "ignored.txt\nset-up.txt\n").unwrap();
  std::fs::write(repo.join("ignored.txt"), "left out").unwrap();
  std::fs::write(repo.join("open.txt"), "not yet committed").unwrap();

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "echo far; exit 3"]);
  let bench = dir.join("bench/repo");
  let running =
    fill_marks(&LANES.placed.running, &[("machine", "machine-2"), ("bench", &bench.to_string_lossy())]);

  assert_eq!(done.code, 3, "{}\n{}", done.out, done.err);
  assert!(done.err.contains(&running), "{}", done.err);
  assert!(done.out.contains("testbed: FAILED"), "{}", done.out);
  assert_eq!(git(&bench, &["rev-parse", "HEAD"]), git(&repo, &["rev-parse", "HEAD"]));
  assert_eq!(std::fs::read_to_string(bench.join("open.txt")).unwrap(), "not yet committed");
  // The declared setup ran in the bench, handed the run's own registry, which names the bench and is taken away
  // as the run ends.
  let registry =
    std::fs::read_to_string(bench.join("set-up.txt")).expect("the declared setup ran in the bench");

  assert!(registry.contains(&format!("\"{}\"", bench.display())), "{registry}");
  assert!(
    std::fs::read_dir(dir.join("testbed")).unwrap().all(|entry| !entry
      .unwrap()
      .file_name()
      .to_string_lossy()
      .starts_with("placed-checkouts-"))
  );
  assert!(!bench.join("ignored.txt").exists());
}

// "a run started in a folder below the checkout's top runs in the same folder of the bench", its setup at the
// bench's top; "a run started in a folder its checkout ignores is never placed, said on a line naming the folder"
#[test]
fn a_run_placed_from_a_folder_runs_in_that_folder_there_and_one_from_an_ignored_folder_stays_here() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n\n[test]\nsetup = [\"pwd > set-up.txt\"]\n");
  // `build/**` ignores what the folder holds and not the folder itself, which git still names as left out.
  std::fs::write(repo.join(".gitignore"), "build/**\nset-up.txt\nwhere.txt\n").unwrap();
  std::fs::create_dir_all(repo.join("studio/client")).unwrap();
  std::fs::create_dir_all(repo.join("build/out")).unwrap();
  std::fs::write(repo.join("build/out/made.o"), "built").unwrap();

  let folder = repo.join("studio/client");
  let done = on_machine(&folder, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "pwd > where.txt"]);
  let bench = dir.join("bench/repo");

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(
    std::fs::read_to_string(bench.join("studio/client/where.txt")).expect("the command ran in the folder"),
    format!("{}\n", bench.join("studio/client").display())
  );
  assert_eq!(
    std::fs::read_to_string(bench.join("set-up.txt")).unwrap(),
    format!("{}\n", bench.display())
  );

  let ignored = repo.join("build");
  let here =
    on_machine(&ignored, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "pwd > where.txt"]);
  let kept = fill_marks(&LANES.placed.ignored_dir, &[("dir", &ignored.to_string_lossy())]);

  assert_eq!(here.code, 0, "{}\n{}", here.out, here.err);
  assert!(here.err.contains(&kept), "{}", here.err);
  assert!(ignored.join("where.txt").exists());
  assert!(!bench.join("build").exists());
}

// A command naming its checkout by an absolute path names the bench there, from whatever folder it moves to.
#[test]
fn a_placed_command_naming_its_checkout_by_an_absolute_path_writes_in_the_bench() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle_there(&dir, &ssh);
  checkout(&repo, "testbed = 0\n");
  std::fs::create_dir_all(repo.join("sub")).unwrap();
  std::fs::write(repo.join("sub/kept"), "").unwrap();

  let line = format!("cd sub && echo x > {}/where.txt", repo.display());
  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", &line]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(dir.join("bench/repo/where.txt").exists(), "{}", done.err);
  assert!(!repo.join("where.txt").exists());
}

// "The copy carries what git itself sees in the tree": an untracked file a `!` line takes back reaches the
// bench, a file deleted here is deleted there, an ignored file the bench already holds stays, and a file git
// ignores by a name holding a wildcard is left out alone.
#[test]
fn a_placed_run_s_copy_carries_what_git_sees_a_file_a_negation_takes_back_among_them() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let bench = dir.join("bench/repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");
  std::fs::write(repo.join(".gitignore"), "out/*\n!out/fresh/\nlogs/\nc\\*.log\n").unwrap();
  git(&repo, &["add", "."]);
  git(&repo, &["commit", "-q", "-m", "ignores"]);
  std::fs::create_dir_all(repo.join("out/fresh")).unwrap();
  std::fs::create_dir_all(repo.join("out/stale")).unwrap();
  std::fs::write(repo.join("out/fresh/taken-back.txt"), "taken back").unwrap();
  std::fs::write(repo.join("out/stale/left.txt"), "left out").unwrap();
  std::fs::write(repo.join("c*.log"), "left out").unwrap();
  std::fs::write(repo.join("cx.log"), "copied").unwrap();
  // What an earlier run left in the bench: an ignored file of its own, and a file no longer here.
  std::fs::create_dir_all(bench.join("logs")).unwrap();
  std::fs::write(bench.join("logs/far.log"), "the bench's own").unwrap();
  std::fs::write(bench.join("gone.txt"), "deleted here").unwrap();

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "true"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(std::fs::read_to_string(bench.join("out/fresh/taken-back.txt")).unwrap(), "taken back");
  assert_eq!(std::fs::read_to_string(bench.join("cx.log")).unwrap(), "copied");
  assert_eq!(std::fs::read_to_string(bench.join("logs/far.log")).unwrap(), "the bench's own");
  assert!(!bench.join("out/stale").exists());
  assert!(!bench.join("c*.log").exists());
  assert!(!bench.join("gone.txt").exists());
}

// A build in the bench that reads its source by modification time, as Cargo does: it compiles `lib.rs` into
// `built` where nothing is built yet or the source is newer than what it built.
const BUILD_BY_TIME: &str =
  r#"if [ ! -e built ] || [ -n "$(find lib.rs -newer built)" ]; then cp lib.rs built; fi"#;

// "The copy goes by content, not by time": a source edited here under a time older than the bench's last
// build is compiled by the next build there, open or committed, and a file whose content the bench already
// holds keeps its time there.
#[test]
fn a_file_copied_over_a_built_bench_under_an_older_time_is_compiled_by_the_next_build() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let bench = dir.join("bench/repo");
  let ssh = dir.join("ssh");
  let build = ["run", "--adapter", "plain", "--", "sh", "-c", BUILD_BY_TIME];
  let modified = |file: &Path| std::fs::metadata(file).unwrap().modified().unwrap();
  let edit_before_the_build = |text: &str| {
    std::fs::write(repo.join("lib.rs"), text).unwrap();
    std::fs::File::options()
      .write(true)
      .open(repo.join("lib.rs"))
      .unwrap()
      .set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
      .unwrap();
  };

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");
  std::fs::write(repo.join(".gitignore"), "built\n").unwrap();
  std::fs::write(repo.join("lib.rs"), "one").unwrap();
  std::fs::write(repo.join("other.rs"), "unchanged").unwrap();
  git(&repo, &["add", "."]);
  git(&repo, &["commit", "-q", "-m", "sources"]);

  let first = on_machine(&repo, &dir, &build);

  assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
  assert_eq!(std::fs::read_to_string(bench.join("built")).unwrap(), "one");
  let unchanged = modified(&bench.join("other.rs"));

  // An open edit whose time here is older than the build there.
  edit_before_the_build("two");
  let open = on_machine(&repo, &dir, &build);

  assert_eq!(open.code, 0, "{}\n{}", open.out, open.err);
  assert_eq!(std::fs::read_to_string(bench.join("built")).unwrap(), "two");

  // The same, committed: the bench's checkout writes it, and the copy of the open files after it leaves it.
  edit_before_the_build("three");
  git(&repo, &["commit", "-q", "-a", "-m", "three"]);
  let committed = on_machine(&repo, &dir, &build);

  assert_eq!(committed.code, 0, "{}\n{}", committed.out, committed.err);
  assert_eq!(std::fs::read_to_string(bench.join("built")).unwrap(), "three");
  assert_eq!(modified(&bench.join("other.rs")), unchanged);
}

// "Where the bench holds no such folder, nothing runs and the verb exits 2 on a line naming it."
#[test]
fn the_placed_verb_refuses_a_folder_the_bench_does_not_hold() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");

  checkout(&repo, "testbed = 0\n");

  let done = ran(&mut testbed(
    &repo,
    &dir,
    &["placed", "--dir", "gone", "--", "sh", "-c", "touch ran.txt"],
  ));
  let refused = fill_marks(&LANES.placed.no_dir, &[("bench", &repo.to_string_lossy()), ("dir", "gone")]);

  assert_eq!(done.code, 2, "{}", done.err);
  assert!(done.err.contains(&refused), "{}", done.err);
  assert!(!repo.join("ran.txt").exists());
}

// "The commit its `--since` names is resolved here and handed over as the commit itself, since a name such as
// `origin/main` names a commit only in this checkout"
#[test]
fn a_placed_change_check_is_handed_the_commit_its_since_names_rather_than_the_name() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let line = dir.join("placed-line");

  // The `placed` line is written down and ends there; every other line runs as `SSH` runs it.
  install(
    &SSH.replacen(
      "shift\nexec",
      &format!(
        "shift\ncase \"$*\" in *\" placed \"*) echo \"$*\" > {}; exit 0 ;; esac\nexec",
        line.display()
      ),
      1,
    ),
    &ssh,
  );
  settle_there(&dir, &ssh);
  checkout(&repo, "testbed = 0\n");
  git(&repo, &["branch", "base"]);

  let base = git(&repo, &["rev-parse", "base"]);
  let done = on_machine(&repo, &dir, &["check", "--since", "base"]);
  let handed = std::fs::read_to_string(&line).expect("the check was placed");

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(handed.contains(&format!(" --since {base}")), "{handed}");
  assert!(!handed.contains(" --since base"), "{handed}");
}

// "a bench whose place stands as a plain folder, a tree an earlier run copied there, is made a repository in it"
#[test]
fn a_bench_whose_place_stands_as_a_copied_folder_is_made_a_repository_there() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let bench = dir.join("bench/repo");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");
  std::fs::create_dir_all(&bench).unwrap();
  std::fs::write(bench.join("copied.txt"), "an earlier run's copy").unwrap();

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 0"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(git(&bench, &["rev-parse", "HEAD"]), git(&repo, &["rev-parse", "HEAD"]));
}

// "the copy of the checkout holding the shared versions leaves their file out, and the caller writes it there
// as that checkout's main branch holds it, whole"
#[test]
fn the_shared_versions_are_laid_over_their_copy_as_their_main_branch_holds_them() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let shared = dir.join("shared");
  let ssh = dir.join("ssh");
  let copy = dir.join("bench/shared");
  let on_main = "[snapshot]\nrt = \"1.0.0\"\n";

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&shared, "testbed = 0\nname = \"shared-base\"\n");
  std::fs::write(shared.join("shared-versions.toml"), on_main).unwrap();
  git(&shared, &["add", "."]);
  git(&shared, &["commit", "-q", "-m", "pin"]);
  git(&shared, &["checkout", "-q", "-b", "release-next"]);
  std::fs::write(shared.join("shared-versions.toml"), "[snapshot]\nrt = \"1.1.0\"\n").unwrap();
  git(&shared, &["commit", "-q", "-am", "pin the next"]);
  std::fs::write(shared.join("shared-versions.toml"), "[snapshot]\nrt = \"1.2.0\"\n").unwrap();
  std::fs::write(shared.join("other.txt"), "copied").unwrap();
  checkout(&repo, "testbed = 0\n\n[check.shared_versions]\nrepository = \"shared-base\"\n");
  std::fs::create_dir_all(dir.join("testbed")).unwrap();
  std::fs::write(
    dir.join("testbed/checkouts.toml"),
    format!("checkouts = [{:?}, {:?}]\n", repo.to_string_lossy(), shared.to_string_lossy()),
  )
  .unwrap();
  // What an earlier copy of the working tree left there.
  std::fs::create_dir_all(&copy).unwrap();
  std::fs::write(copy.join("shared-versions.toml"), "[snapshot]\nrt = \"1.2.0\"\n").unwrap();

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 0"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(std::fs::read_to_string(copy.join("shared-versions.toml")).unwrap(), on_main);
  assert_eq!(std::fs::read_to_string(copy.join("other.txt")).unwrap(), "copied");
  assert!(
    std::fs::read_dir(&copy).unwrap().all(|entry| !entry
      .unwrap()
      .file_name()
      .to_string_lossy()
      .starts_with("shared-versions.toml."))
  );
}

// "each tree the declaration's `[test] sibling_trees` names by a path from the checkout ... a test opening a file
// in a neighbouring checkout reads what it reads here rather than whatever an earlier run left at that place. A
// sibling tree that does not stand here fails the step, naming it."
#[test]
fn a_sibling_tree_the_tests_read_is_laid_over_what_an_earlier_run_left_and_one_absent_is_not_run() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let sibling = dir.join("sibling");
  let ssh = dir.join("ssh");
  let copy = dir.join("bench/sibling");
  let reads = "cmp ../sibling/releases/pinned.tgz ../sibling/releases/expected.tgz";

  install(SSH, &ssh);
  settle_there(&dir, &ssh);
  checkout(&repo, "testbed = 0\n\n[test]\nsibling_trees = [\"../sibling\"]\n");

  let absent = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", reads]);

  assert_eq!(absent.code, i32::from(NOT_RUN_EXIT_CODE), "{}\n{}", absent.out, absent.err);
  assert!(absent.out.contains("../sibling"), "{}", absent.out);

  checkout(&sibling, "testbed = 0\nname = \"sibling-base\"\n");
  std::fs::create_dir_all(sibling.join("releases")).unwrap();
  std::fs::write(sibling.join("releases/pinned.tgz"), "the release").unwrap();
  std::fs::write(sibling.join("releases/expected.tgz"), "the release").unwrap();
  // What an earlier run left at the sibling's place there.
  std::fs::create_dir_all(copy.join("releases")).unwrap();
  std::fs::write(copy.join("releases/pinned.tgz"), "an earlier build").unwrap();

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", reads]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(std::fs::read_to_string(copy.join("releases/pinned.tgz")).unwrap(), "the release");
}

// "a run's copy of an outside tree is a repository without commits": git in a folder of the copy lists what it
// lists here and answers the copy's place as the top, over a copy an earlier run left without a repository, and
// again once it has one.
#[test]
fn a_run_s_copy_of_a_sibling_tree_is_a_repository_git_lists_its_files_in() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let sibling = dir.join("sibling");
  let ssh = dir.join("ssh");
  let copy = dir.join("bench/sibling");
  let reads = format!(
    "cd ../sibling/src && test \"$(git ls-files -co --exclude-standard | sort | tr '\\n' ' ')\" = \
     'tracked untracked ' && test \"$(git rev-parse --show-toplevel)\" = '{}'",
    copy.display()
  );

  install(SSH, &ssh);
  settle_there(&dir, &ssh);
  checkout(&repo, "testbed = 0\n\n[test]\nsibling_trees = [\"../sibling\"]\n");
  checkout(&sibling, "testbed = 0\nname = \"sibling-base\"\n");
  std::fs::create_dir_all(sibling.join("src")).unwrap();
  std::fs::write(sibling.join(".gitignore"), "built\n").unwrap();
  std::fs::write(sibling.join("src/tracked"), "tracked").unwrap();
  git(&sibling, &["add", "."]);
  git(&sibling, &["commit", "-q", "-m", "source"]);
  std::fs::write(sibling.join("src/untracked"), "untracked").unwrap();
  std::fs::write(sibling.join("src/built"), "built here").unwrap();
  std::fs::create_dir_all(copy.join("src")).unwrap();
  std::fs::write(copy.join("src/built"), "built there").unwrap();

  for _ in 0..2 {
    let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", &reads]);

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  }

  assert_eq!(std::fs::read_to_string(copy.join("src/built")).unwrap(), "built there");
}

// "a sibling tree that is a link is laid at the place of the path it is named by": a test reading through the
// link reads there what it reads here.
#[test]
fn a_sibling_tree_that_is_a_link_is_laid_at_the_links_place() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let target = dir.join("elsewhere/sibling");
  let ssh = dir.join("ssh");
  let reads = "cmp ../sibling/releases/pinned.tgz ../sibling/releases/expected.tgz";

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n\n[test]\nsibling_trees = [\"../sibling\"]\n");
  checkout(&target, "testbed = 0\nname = \"sibling-base\"\n");
  std::fs::create_dir_all(target.join("releases")).unwrap();
  std::fs::write(target.join("releases/pinned.tgz"), "the release").unwrap();
  std::fs::write(target.join("releases/expected.tgz"), "the release").unwrap();
  std::os::unix::fs::symlink(&target, dir.join("sibling")).unwrap();

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", reads]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(dir.join("bench/sibling/releases/pinned.tgz").is_file());
}

// "the run knows that repository once, by the copy of the checkout found through this machine's registry ...
// A worker's copy of that repository therefore reads the file as the primary checkout's main branch holds it":
// a placed check run from a worktree of the shared repository, its own file changed and not reading, passes.
#[test]
fn a_placed_check_from_a_copy_of_the_shared_repository_reads_the_primary_checkouts_file() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let shared = dir.join("shared");
  let copy = dir.join("shared-w2");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(
    &shared,
    "testbed = 0\nname = \"shared-base\"\n\n[check]\nquick = [\"shared-versions\"]\n\n[check.shared_versions]\n\
     repository = \"shared-base\"\n",
  );
  std::fs::write(shared.join("shared-versions.toml"), "[snapshot]\nrt = \"1.0.0\"\n").unwrap();
  git(&shared, &["add", "."]);
  git(&shared, &["commit", "-q", "-m", "pin"]);
  git(&shared, &["worktree", "add", "-q", "--detach", &copy.to_string_lossy()]);
  std::fs::write(copy.join("shared-versions.toml"), "[snapshot\n").unwrap();
  std::fs::create_dir_all(dir.join("testbed")).unwrap();
  std::fs::write(
    dir.join("testbed/checkouts.toml"),
    format!("checkouts = [{:?}]\n", shared.to_string_lossy()),
  )
  .unwrap();

  let done = on_machine(
    &copy,
    &dir,
    &[
      "run",
      "--adapter",
      "plain",
      "--",
      env!("CARGO_BIN_EXE_bmo-testbed"),
      "check",
      "shared-versions",
    ],
  );

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
}

// "the run knows that repository once, by the copy of the checkout found through this machine's registry": a
// checkout whose sibling tree is a worker's copy of the shared repository, as a workbench links its own, lays that
// copy and still finds the shared versions in the one copy.
#[test]
fn a_worker_copy_of_the_shared_repository_laid_as_a_sibling_is_no_second_checkout_of_it() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let shared = dir.join("shared");
  let copy = dir.join("shared-w2");
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&shared, "testbed = 0\nname = \"shared-base\"\n");
  std::fs::write(shared.join("shared-versions.toml"), "[snapshot]\nrt = \"1.0.0\"\n").unwrap();
  git(&shared, &["add", "."]);
  git(&shared, &["commit", "-q", "-m", "pin"]);
  git(&shared, &["worktree", "add", "-q", "--detach", &copy.to_string_lossy()]);
  checkout(
    &repo,
    "testbed = 0\n\n[test]\nsibling_trees = [\"../shared-w2\"]\n\n[check]\nquick = [\"shared-versions\"]\n\n\
     [check.shared_versions]\nrepository = \"shared-base\"\n",
  );
  std::fs::create_dir_all(dir.join("testbed")).unwrap();
  std::fs::write(
    dir.join("testbed/checkouts.toml"),
    format!("checkouts = [{:?}, {:?}]\n", repo.to_string_lossy(), shared.to_string_lossy()),
  )
  .unwrap();

  let done = on_machine(
    &repo,
    &dir,
    &[
      "run",
      "--adapter",
      "plain",
      "--",
      env!("CARGO_BIN_EXE_bmo-testbed"),
      "check",
      "shared-versions",
    ],
  );

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(
    dir.join("bench/shared-w2/testbed.toml").is_file(),
    "the worker's copy is laid where the build reads it"
  );
}

// "the run knows that repository once, by the copy of the checkout found through this machine's registry": a
// checkout in a borrowed work tree, whose base folder is a link into the folder holding the shared repository's
// own copy, names that copy by the link's path; the tree is laid at the link's place and the shared versions are
// still found in the one copy.
#[test]
fn the_shared_copy_reached_through_a_link_is_no_second_checkout_of_it() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let shared = dir.join("repos/base/shared");
  let work = dir.join("work");
  let repo = work.join("repo");
  let ssh = dir.join("ssh");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&shared, "testbed = 0\nname = \"shared-base\"\n");
  std::fs::write(shared.join("shared-versions.toml"), "[snapshot]\nrt = \"1.0.0\"\n").unwrap();
  package_on(&shared, "base", None);
  std::fs::create_dir_all(&work).unwrap();
  std::os::unix::fs::symlink(dir.join("repos/base"), work.join("base")).unwrap();
  checkout(
    &repo,
    "testbed = 0\nname = \"consumer\"\n\n[check]\nquick = [\"shared-versions\"]\n\n\
     [check.shared_versions]\nrepository = \"shared-base\"\n",
  );
  package_on(&repo, "consumer", Some("../base/shared"));
  std::fs::create_dir_all(dir.join("testbed")).unwrap();
  std::fs::write(
    dir.join("testbed/checkouts.toml"),
    format!("checkouts = [{:?}, {:?}]\n", repo.to_string_lossy(), shared.to_string_lossy()),
  )
  .unwrap();

  let done = on_machine(
    &repo,
    &dir,
    &[
      "run",
      "--adapter",
      "plain",
      "--",
      env!("CARGO_BIN_EXE_bmo-testbed"),
      "check",
      "shared-versions",
    ],
  );

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(
    dir.join("bench/work/base/shared/Cargo.toml").is_file(),
    "the tree is laid at the link's place, where the build reads it"
  );
}

// "a bench whose checkout's remote the machine there cannot read is made empty and handed the commit"
#[test]
fn a_bench_whose_remote_the_machine_there_cannot_read_is_made_empty_and_handed_the_commit() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let bench = dir.join("bench/repo");

  install(SSH, &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");
  // A path the machine there does not hold, as a support checkout's main checkout is to it.
  git(&repo, &["remote", "add", "origin", &dir.join("elsewhere").to_string_lossy()]);

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 0"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(git(&bench, &["rev-parse", "HEAD"]), git(&repo, &["rev-parse", "HEAD"]));
}

// "a support checkout's reachable remote is the one its main checkout names; a chain that ends on this machine,
// or comes back on itself, names none"
#[test]
fn the_reachable_remote_follows_a_support_checkouts_main_to_the_remote_it_names() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let main = dir.join("main");
  let support = dir.join("support");

  checkout(&main, "testbed = 0\n");
  git(&dir, &["clone", "-q", &main.to_string_lossy(), &support.to_string_lossy()]);
  assert_eq!(reachable_remote(&support), "");

  git(&main, &["remote", "add", "origin", "https://example.com/main.git"]);
  assert_eq!(reachable_remote(&support), "https://example.com/main.git");

  git(&main, &["remote", "set-url", "origin", &format!("file://{}", support.display())]);
  assert_eq!(reachable_remote(&support), "");
}

// "A file that does not read is no placement, said on a line"
#[test]
fn settings_that_do_not_read_leave_the_run_here() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");

  checkout(&repo, "testbed = 0\n");
  std::fs::create_dir_all(dir.join("env")).unwrap();
  std::fs::write(dir.join("env/placement.toml"), "bench = 3\n").unwrap();

  let unsettled = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 5"]);
  let file = dir.join("env/placement.toml");

  assert_eq!(unsettled.code, 5, "{}\n{}", unsettled.out, unsettled.err);
  assert!(
    unsettled
      .err
      .contains(&format!("testbed: the placement settings {} do not read", file.display())),
    "{}",
    unsettled.err
  );
}

// "a shared repository any checkout of the set declares is known once, by the registry's copy": a worker's copy
// that an undeclaring checkout reads, or that is itself sent in the set, is laid and not listed, while a second
// repository registered under the name is still refused.
#[test]
fn a_set_knows_the_shared_repository_by_one_copy_whichever_checkout_declares_it() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let shared = dir.join("shared");
  let copy = dir.join("shared-w2");
  let other = dir.join("other");
  let alpha = dir.join("alpha");
  let beta = dir.join("beta");
  let registry = dir.join("testbed/checkouts.toml");
  let set = ["check", "--checkout", ".", "--checkout", "../beta"];
  let (ssh, lines) = set_ssh(&dir, "exit 1", 0);

  settle(&dir, &ssh, "stand");
  checkout(&shared, "testbed = 0\nname = \"shared-base\"\n");
  std::fs::write(shared.join("shared-versions.toml"), "[snapshot]\nrt = \"1.0.0\"\n").unwrap();
  git(&shared, &["add", "."]);
  git(&shared, &["commit", "-q", "-m", "pin"]);
  git(&shared, &["worktree", "add", "-q", "--detach", &copy.to_string_lossy()]);
  checkout(&alpha, "testbed = 0\n\n[test]\nsibling_trees = [\"../shared-w2\"]\n");
  checkout(&beta, "testbed = 0\n\n[check.shared_versions]\nrepository = \"shared-base\"\n");
  std::fs::create_dir_all(dir.join("testbed")).unwrap();
  std::fs::write(&registry, format!("checkouts = [{:?}]\n", shared.to_string_lossy())).unwrap();

  let done = on_machine(&alpha, &dir, &set);
  let handed = std::fs::read_to_string(&lines).expect("the set was placed");
  let words = shlex::split(handed.lines().last().unwrap()).unwrap();
  let known: Vec<&str> = words
    .windows(2)
    .filter(|pair| pair[0] == "--checkout")
    .map(|pair| pair[1].as_str())
    .collect();
  let there = |name: &str| dir.join("bench").join(name).to_string_lossy().into_owned();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(known.contains(&there("shared").as_str()), "{known:?}");
  assert!(!known.contains(&there("shared-w2").as_str()), "{known:?}");
  assert!(dir.join("bench/shared-w2/testbed.toml").is_file(), "the build reads the worker's copy");

  let with_copy = on_machine(
    &alpha,
    &dir,
    &["check", "--checkout", ".", "--checkout", "../beta", "--checkout", "../shared-w2"],
  );
  let handed = std::fs::read_to_string(&lines).unwrap();
  let words = shlex::split(handed.lines().last().unwrap()).unwrap();
  let known: Vec<&str> = words
    .windows(2)
    .filter(|pair| pair[0] == "--checkout")
    .map(|pair| pair[1].as_str())
    .collect();

  assert_eq!(with_copy.code, 0, "{}\n{}", with_copy.out, with_copy.err);
  assert!(words.iter().any(|word| word.starts_with("../shared-w2@")), "{words:?}");
  assert!(known.contains(&there("shared").as_str()), "{known:?}");
  assert!(!known.contains(&there("shared-w2").as_str()), "{known:?}");

  checkout(&other, "testbed = 0\nname = \"shared-base\"\n");
  std::fs::write(
    &registry,
    format!("checkouts = [{:?}, {:?}]\n", shared.to_string_lossy(), other.to_string_lossy()),
  )
  .unwrap();

  let refused = on_machine(&alpha, &dir, &set);

  assert_ne!(refused.code, 0, "{}\n{}", refused.out, refused.err);
  assert!(refused.out.contains("more than one checkout"), "{}\n{}", refused.out, refused.err);
  assert_eq!(std::fs::read_to_string(&lines).unwrap(), handed, "nothing more was placed");
}

// "a bench a command runs in is not laid over with another state, and one standing at the same state is shared
// without being laid again"
#[test]
fn a_bench_in_use_is_shared_at_the_same_state_and_left_alone_at_another() {
  let keep = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(keep.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let bench = dir.join("bench/repo");
  let release = dir.join("release");
  let started = dir.join("started");

  install(
    &SSH.replace(
      "exec sh -c",
      "export BMO_TESTBED_LOCK=\"$BMO_DATA_DIR/far.lock\" BMO_TESTBED_SEATS=2 BMO_TESTBED_SEAT_FREE_GB=0; \
       exec sh -c",
    ),
    &ssh,
  );
  settle(&dir, &ssh, "stand");

  let file = dir.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();

  std::fs::write(
    &file,
    format!("{text}balance = \"order\"\norder = [\"machine-2\", \"{}\"]\n", LANES.placed.here),
  )
  .unwrap();
  let setups = dir.join("setups");

  checkout(
    &repo,
    &format!("testbed = 0\n\n[test]\nsetup = [\"echo up >> {}\"]\n", setups.display()),
  );

  let run = |line: &str| {
    let mut command = testbed(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", line]);

    // Two seats there, whatever the machine the test runs on has: a run beside the first needs the second.
    command
      .env("HOME", &dir)
      .env("BMO_TESTBED_SEATS", "2")
      .env("BMO_TESTBED_SEAT_FREE_GB", "0");
    command
  };
  let holding = run(&format!(
    ": > {}; while [ ! -e {} ]; do sleep 0.02; done",
    started.display(),
    release.display()
  ))
  .spawn()
  .expect("the binary starts");

  until("the first run there", || started.exists(), PATIENCE);

  std::fs::write(bench.join("testbed.toml"), "testbed = 0\n# as the bench holds it\n").unwrap();

  // Passes in the bench as it was left alone, never in one laid again.
  let same = ran(&mut run("grep -q 'as the bench holds it' testbed.toml"));
  // The run sharing the bench sets nothing up under the one already there.
  let set_up = std::fs::read_to_string(&setups).unwrap().lines().count();

  std::fs::write(repo.join("open.txt"), "another state").unwrap();

  let other = ran(&mut run("test -e open.txt"));
  let held = std::fs::read_to_string(bench.join("testbed.toml")).unwrap();

  std::fs::write(&release, "").unwrap();

  let first = finished(holding);

  assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
  assert_eq!(set_up, 1);
  assert_eq!(same.code, 0, "{}\n{}", same.out, same.err);
  assert!(same.err.contains(&fill_marks(
    &LANES.placed.running,
    &[("machine", "machine-2"), ("bench", &bench.to_string_lossy())]
  )));
  assert_eq!(other.code, 0, "{}\n{}", other.out, other.err);
  assert!(
    other.err.contains(&fill_marks(&LANES.placed.bench_busy, &[("machine", "machine-2")])),
    "{}",
    other.err
  );
  assert!(held.contains("# as the bench holds it") && !bench.join("open.txt").exists());
}
