//! A close's bench sent to the runners: what stands in it goes up, read by the filter, as commits of the
//! repositories it was laid from, which stay as they were.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use bmo_testbed_cli::deploy::RunnersGate;
use bmo_testbed_cli::placement::runners::{Screen, snapshot_laid, trees, with_shared};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_deploy::deployment::{AheadAsk, Gate, Passed};
use serde_json::{Value, json};

use super::runners_stand::{Stand, Ways, stand};
use super::*;

// A check of the stand's checkout closed with the sibling `lib` laid beside its bench.
struct Closed {
  stand: Stand,
  source: PathBuf,
  lib: PathBuf,
  lib_remote: PathBuf,
  bench: PathBuf,
  lib_bench: PathBuf,
}

fn write(at: &Path, path: &str, text: &str) {
  let file = at.join(path);

  std::fs::create_dir_all(file.parent().unwrap()).unwrap();
  std::fs::write(file, text).unwrap();
}

fn read_as(repository: &Path, remote: &Path, name: &str) {
  let url = format!("https://github.com/one/{name}.git");

  git(repository, &["config", &format!("url.{}.insteadOf", remote.display()), &url]);
}

// The bench laid by a real close of the checkout, `lib` published under the name `named`, the path `reads` of it
// declared a sibling tree and the checkouts `set` closed beside it.
fn closed(named: &str, reads: &str, set: &[&str]) -> Closed {
  closed_over(named, reads, set, |_, _, _| String::new())
}

// `closed` over what `prepare` wrote in `lib`'s seed and the checkout, its answer added to the checkout's
// declaration.
fn closed_over(
  named: &str,
  reads: &str,
  set: &[&str],
  prepare: fn(&Path, &Path, &Path) -> String,
) -> Closed {
  let mut stand = stand(Ways::Ends(0));
  let root = stand.root.clone();
  let (seed, lib, lib_remote) = (root.join("lib-seed"), root.join("lib"), root.join("lib.git"));

  checkout(&seed, "testbed = 0\n");
  write(&seed, ".gitignore", "*.log\n");
  write(&seed, "sub/word", "published\n");
  write(&seed, "word", "published\n");

  let more = prepare(&root, &seed, &stand.work);

  git(&seed, &["add", "."]);
  git(&seed, &["commit", "-q", "-m", "words"]);
  git(&root, &["clone", "-q", "--bare", "lib-seed", "lib.git"]);
  git(&root, &["clone", "-q", "lib.git", "lib"]);
  git(&lib, &["remote", "set-url", "origin", &format!("https://github.com/one/{named}.git")]);
  read_as(&lib, &lib_remote, named);
  std::os::unix::fs::symlink(lib.join("sub"), root.join("linked")).unwrap();

  let declared = format!(
    "testbed = 0\n\n[test]\nsibling_trees = [\"../{reads}\"]\n\n[[check.step]]\nid = \"at\"\n\
     command = \"sh -c 'pwd >> $HOME/pwd'\"\n{more}"
  );

  write(&stand.work, "testbed.toml", &declared);
  git(&stand.work, &["add", "."]);
  git(&stand.work, &["commit", "-q", "-m", "a sibling"]);
  git(&stand.work, &["push", "-q", "origin", "main"]);
  write(&stand.work, "open.txt", "open\n");
  write(&lib, "sub/word", "edited\n");

  let mut args = vec!["check", "--checkout", "."];

  args.extend(set.iter().flat_map(|one| ["--checkout", one]));

  let done = ran(testbed(&stand.work, &root, &args).env("HOME", &root).env("BMO_TESTBED_NEXT", "1"));

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);

  let pwd = std::fs::read_to_string(root.join("pwd")).unwrap();
  let bench = PathBuf::from(pwd.lines().next().unwrap());
  let lib_bench = bench.parent().unwrap().join("lib");

  // Read here in place of GitHub, as the checkout itself is.
  read_as(&bench, &stand.remote, "open");

  let source = stand.work.clone();

  stand.work = bench.clone();

  Closed {
    stand,
    source,
    lib,
    lib_remote,
    bench,
    lib_bench,
  }
}

// Each repository of the pushed plan by its folder's name, with its commit.
fn pushed(closed: &Closed, folder: &str) -> String {
  let plan: Value =
    serde_json::from_str(&git(&closed.stand.remote, &["show", "bmo-bench:plan.json"])).unwrap();

  plan["repositories"]
    .as_array()
    .unwrap()
    .iter()
    .find(|one| Path::new(one["at"].as_str().unwrap()).ends_with(folder))
    .and_then(|one| one["commit"].as_str())
    .unwrap_or_else(|| panic!("{folder} in {plan}"))
    .to_owned()
}

fn files(repository: &Path, commit: &str) -> String {
  git(repository, &["ls-tree", "-r", "--name-only", commit])
}

fn holds(repository: &Path, commit: &str, path: &str) -> String {
  git(repository, &["show", &format!("{commit}:{path}")])
}

fn state(repository: &Path) -> (String, Vec<u8>, String) {
  (
    git(repository, &["for-each-ref"]) + &git(repository, &["rev-parse", "--symbolic-full-name", "HEAD"]),
    std::fs::read(repository.join(".git/index")).unwrap(),
    git(repository, &["status", "--porcelain"])
      + &std::fs::read_to_string(repository.join("sub/word")).unwrap(),
  )
}

fn sent(closed: &Closed) {
  assert_eq!(closed.stand.run(|| closed.stand.told()), (Some(0), 0));
}

fn kept_here(closed: &Closed) {
  let heard = || closed.stand.told_within(Duration::from_millis(500));

  assert_eq!(closed.stand.run(heard), (None, 1));
  assert_eq!(closed.stand.bench(), "");
  assert_eq!(git(&closed.lib_remote, &["for-each-ref", "refs/bmo-bench"]), "");
}

// "what stands in the bench goes up: its open files and what was written over it, without what is ignored, though
// the repository it was laid from has moved on and is left as it was"
#[test]
fn a_bench_and_the_copy_beside_it_go_up_as_they_stand() {
  let closed = closed("lib", "lib", &[]);

  write(&closed.lib_bench, "laid-over", "over\n");
  write(&closed.lib_bench, "built.log", "a build\n");
  write(&closed.lib, "word", "moved on\n");

  let before = state(&closed.lib);

  sent(&closed);

  let (main, lib) = (pushed(&closed, "work"), pushed(&closed, "lib"));

  assert_eq!(holds(&closed.bench, &main, "open.txt"), "open");
  assert_eq!(files(&closed.lib, &lib), ".gitignore\nlaid-over\nsub/word\ntestbed.toml\nword");
  assert_eq!(holds(&closed.lib, &lib, "sub/word"), "edited");
  assert_eq!(holds(&closed.lib, &lib, "word"), "published");
  assert_eq!(state(&closed.lib), before);
}

// "a copy of some folders of a repository goes up with every other path as its HEAD holds it, and what its
// ignore files above them name stays out"
#[test]
fn a_partly_laid_repository_goes_up_with_the_rest_as_committed() {
  let closed = closed("lib", "lib/sub", &[]);

  write(&closed.lib_bench, "sub/built.log", "a build\n");
  write(&closed.lib, "word", "staged\n");
  git(&closed.lib, &["add", "word"]);

  let before = state(&closed.lib);

  sent(&closed);

  let lib = pushed(&closed, "lib");

  assert_eq!(files(&closed.lib, &lib), ".gitignore\nsub/word\ntestbed.toml\nword");
  assert_eq!(holds(&closed.lib, &lib, "sub/word"), "edited");
  assert_eq!(holds(&closed.lib, &lib, "word"), "published");
  assert_eq!(state(&closed.lib), before);
}

// "a sibling closed in the same set has a bench of its own as well, which names no remote either"
#[test]
fn the_bench_of_a_second_checkout_of_the_set_is_the_repository_it_was_laid_from() {
  let closed = closed("lib", "lib", &["../lib"]);
  let own = closed.stand.root.join(".local/share/bmo/close-bench/lib/1/lib");
  let placed = trees(&own, &closed.stand.root).unwrap();

  assert_eq!(placed[0].origin, "https://github.com/one/lib.git");
}

#[test]
fn a_secret_in_the_copy_beside_the_bench_keeps_the_run_here() {
  let closed = closed("lib", "lib", &[]);

  write(&closed.lib_bench, "key", &format!("token = \"ghp_{}\"\n", "a1B2c3D4e5F6".repeat(3)));

  // Read by the filter itself, since a run taken here first would push nothing either way.
  let tree = trees(&closed.bench, &closed.stand.root).unwrap().remove(1);
  let made = snapshot_laid(&tree.top, &tree.origin, tree.laid.as_ref().unwrap()).unwrap();
  let found = Screen::reading(None).unwrap().clear(made, &tree.allowed, None, &[]).unwrap_err();

  assert!(!found.is_empty() && found.iter().all(|one| one.starts_with("key")), "{found:?}");
  kept_here(&closed);
}

#[test]
fn a_private_sibling_of_a_bench_keeps_the_run_here() {
  let closed = closed("private", "lib", &[]);
  let asked = || closed.stand.hub.asked.load(Ordering::SeqCst) > 0;
  let heard = || {
    until("the hub is asked", asked, Duration::from_secs(30));
    closed.stand.told_within(Duration::from_millis(500));
  };

  assert_eq!(closed.stand.run(heard), (None, 1));
  assert_eq!(closed.stand.bench(), "");
  assert_eq!(git(&closed.lib_remote, &["for-each-ref", "refs/bmo-bench"]), "");
}

// "a link into a repository is copied under a name its folders there do not end with"
#[test]
fn the_copy_of_a_link_into_a_repository_keeps_the_run_here() {
  let closed = closed("lib", "linked", &[]);

  assert!(trees(&closed.bench, &closed.stand.root).is_err());
  kept_here(&closed);
}

fn package(at: &Path, name: &str, depends: &str) {
  let text =
    format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\n");

  write(at, "Cargo.toml", &(text + depends));
  write(at, "src/lib.rs", "//! A fixture.\n");
}

// The checkout builds on one member of `lib`'s workspace, whose other member names `chat`, standing beside `lib`
// alone, and takes its shared versions from `shared-base`.
fn a_workspace_used_in_part(root: &Path, seed: &Path, work: &Path) -> String {
  let shared = root.join("shared");

  write(seed, "Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"3\"\n");
  package(&seed.join("a"), "a", "");
  package(&seed.join("b"), "b", "chat = { path = \"../../chat\" }\n");
  package(&root.join("chat"), "chat", "");
  package(work, "work", "a = { path = \"../lib/a\" }\n\n[workspace]\n");
  checkout(&shared, "testbed = 0\nname = \"shared-base\"\n");
  write(&shared, "shared-versions.toml", "[snapshot]\n");
  git(&shared, &["add", "."]);
  git(&shared, &["commit", "-q", "-m", "pin"]);
  git(root, &["clone", "-q", "--bare", "shared", "shared.git"]);
  git(&shared, &["remote", "add", "origin", "https://github.com/one/shared.git"]);
  read_as(&shared, &root.join("shared.git"), "shared");

  let registered = format!("checkouts = [{:?}, {:?}]\n", work.to_string_lossy(), shared.to_string_lossy());

  write(root, "testbed/checkouts.toml", &registered);
  "\n[check.shared_versions]\nrepository = \"shared-base\"\n".to_owned()
}

// A run inside a close's bench is handed its checkouts, the copy holding the shared versions among them, which is
// no repository: it goes up as laid, though the shared repository's main has moved since.
#[test]
fn a_bench_s_shared_versions_go_up_as_they_were_laid() {
  let mut closed = closed_over("lib", "lib", &[], a_workspace_used_in_part);
  let root = closed.stand.root.clone();
  let (shared, listed) = (root.join("shared"), root.join("handed.toml"));
  let record: Value =
    serde_json::from_slice(&std::fs::read(closed.bench.join(".git/testbed-laid.json")).unwrap()).unwrap();
  let copy = record.as_array().unwrap().iter().find(|one| one["shared"] == true).unwrap();

  write(&shared, "shared-versions.toml", "[snapshot]\nrt = \"2.0.0\"\n");
  git(&shared, &["commit", "-q", "-a", "-m", "moved"]);
  write(&root, "handed.toml", &format!("checkouts = [{}, {:?}]\n", copy["at"], closed.bench));
  closed.stand.handed = vec![
    ("BMO_TESTBED_PLACED".to_owned(), "here".to_owned()),
    ("BMO_TESTBED_CHECKOUTS".to_owned(), listed.to_string_lossy().into_owned()),
  ];

  sent(&closed);
  assert_eq!(holds(&shared, &pushed(&closed, "shared-base"), "shared-versions.toml"), "[snapshot]");
}

// Each tree a run from the checkout sends to the runners, as its place under their bench and its repository.
fn placed_at(checkout: &Path, home: &Path) -> Vec<(String, String)> {
  let mut placed: Vec<(String, String)> =
    trees(checkout, home).unwrap().into_iter().map(|tree| (tree.at, tree.origin)).collect();

  placed.sort();
  placed
}

#[test]
fn a_bench_goes_to_the_runners_with_what_its_checkout_would_though_a_copied_workspace_names_more() {
  let closed = closed_over("lib", "lib", &[], a_workspace_used_in_part);
  let root = &closed.stand.root;

  assert!(!closed.lib_bench.parent().unwrap().join("chat").exists());
  assert_eq!(placed_at(&closed.bench, root), placed_at(&closed.source, root));
  sent(&closed);
}

#[test]
fn a_bench_is_taken_to_another_machine_though_a_copied_workspace_names_more() {
  let closed = closed_over("lib", "lib", &[], a_workspace_used_in_part);
  let (root, ssh) = (closed.stand.root.clone(), closed.stand.root.join("ssh"));
  let (started, release) = (root.join("started"), root.join("release"));

  install(
    &SSH.replace("exec sh -c", "export BMO_TESTBED_LOCK=\"$BMO_DATA_DIR/far.lock\"; exec sh -c"),
    &ssh,
  );
  settle(&root, &ssh, "stand");

  let file = root.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();
  let order = format!("balance = \"order\"\norder = [\"machine-2\", \"{}\"]\n", LANES.placed.here);

  std::fs::write(&file, text + &order).unwrap();
  write(&closed.lib_bench, "built.log", "a build\n");

  let run = |line: &str| {
    let mut command = testbed(&closed.bench, &root, &["run", "--adapter", "plain", "--", "sh", "-c", line]);

    command.env("HOME", &root);
    command
  };
  let holding = run(&format!(
    "test -f ../lib/a/Cargo.toml && test ! -e ../lib/built.log && : > {}; while [ ! -e {} ]; do sleep 0.02; done",
    started.display(),
    release.display()
  ))
  .spawn()
  .expect("the binary starts");

  until("the first run there", || started.exists(), PATIENCE);

  // A second run from the bench at the same state shares what the first one laid there.
  let second = ran(&mut run("true"));

  std::fs::write(&release, "").unwrap();

  let first = finished(holding);
  let busy = fill_marks(&LANES.placed.bench_busy, &[("machine", "machine-2")]);

  assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
  assert_eq!(second.code, 0, "{}\n{}", second.out, second.err);
  assert!(!second.err.contains(&busy), "{}", second.err);
  assert!(second.err.contains("machine-2"), "{}", second.err);
  std::fs::remove_dir_all(&closed.lib_bench).unwrap();
  // A run its past runs show as short stays here unasked.
  std::fs::remove_dir_all(root.join("testbed/turn-runs")).unwrap();

  let refused = ran(&mut run("true"));
  let named = closed.lib_bench.to_str().unwrap();

  assert!(refused.err.lines().any(|line| line.contains(named)), "{}", refused.err);
}

#[test]
fn a_folder_a_bench_lacks_keeps_the_run_here_and_is_named_in_one_line() {
  let closed = closed_over("lib", "lib", &[], a_workspace_used_in_part);
  let refused = || {
    let said = trees(&closed.bench, &closed.stand.root).unwrap_err();

    assert!(!said.contains('\n'), "{said}");
    said
  };
  let manifest = std::fs::read_to_string(closed.bench.join("Cargo.toml")).unwrap();

  // Named by the bench's own manifest and never laid.
  package(&closed.bench, "work", "gone = { path = \"../gone\" }\n\n[workspace]\n");
  assert!(refused().contains("gone"));
  write(&closed.bench, "Cargo.toml", &manifest);
  std::fs::remove_dir_all(&closed.lib_bench).unwrap();
  assert!(refused().contains(closed.lib_bench.to_str().unwrap()));
  kept_here(&closed);
}

// A command run from the bench on the placed machine alone.
fn run_there(closed: &Closed, line: &str) -> Ran {
  let (root, ssh) = (&closed.stand.root, closed.stand.root.join("ssh"));

  install(SSH, &ssh);
  settle_there(root, &ssh);
  on_machine(&closed.bench, root, &["run", "--adapter", "plain", "--", "sh", "-c", line])
}

#[test]
fn a_partly_copied_repository_goes_to_another_machine_without_what_it_ignores_above_the_folder() {
  let closed = closed("lib", "lib/sub", &[]);

  write(&closed.lib_bench, "sub/built.log", "a build\n");

  let done = run_there(&closed, "test -f ../lib/sub/word && test ! -e ../lib/sub/built.log");

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
}

#[test]
fn the_copy_of_a_link_into_a_repository_keeps_a_run_off_another_machine() {
  let closed = closed("lib", "linked", &[]);
  let refused = run_there(&closed, "true");

  assert_eq!(refused.code, i32::from(NOT_RUN_EXIT_CODE), "{}\n{}", refused.out, refused.err);
}

// The repositories of the newest plan pushed to the runners, the checkout's own left out.
fn planned(stand: &Stand) -> BTreeSet<String> {
  stand.hub.plan()["repositories"]
    .as_array()
    .unwrap()
    .iter()
    .skip(1)
    .map(|one| one["url"].as_str().unwrap().rsplit('/').next().unwrap().replace(".git", ""))
    .collect()
}

#[test]
fn shared_versions_no_manifest_names_go_to_the_runners_at_their_main_branch_s_commit() {
  let stand = stand(Ways::Ends(0));
  let base = stand.shares_versions("");
  let head = git(&base, &["rev-parse", "HEAD"]);

  write(&base, "shared-versions.toml", "[snapshot]\nhalf = \"1\"\n");

  assert_eq!(stand.run(|| stand.told()), (Some(0), 0));

  let plan = stand.hub.plan();
  let shared = json!({"url": "https://github.com/one/base.git", "commit": head, "at": "shared/base"});

  assert!(plan["repositories"].as_array().unwrap().contains(&shared), "{plan}");
}

#[test]
fn shared_versions_going_as_a_sibling_go_once_and_keep_the_run_here_where_they_differ_from_main() {
  let stand = stand(Ways::Running);
  let base = stand.shares_versions("[test]\nsibling_trees = [\"../base\"]\n");
  let declaration = Repository::read(&stand.work).unwrap().declaration;
  let going = || {
    let mut placed = trees(&stand.work, &stand.root).unwrap();

    with_shared(&mut placed, &declaration, &stand.env()).map(|_| placed)
  };
  let placed: Vec<String> = going().unwrap().into_iter().map(|tree| tree.at).collect();

  assert_eq!(placed, ["work", "base"]);

  write(&base, "shared-versions.toml", "[snapshot]\nhalf = \"1\"\n");

  let held = going().unwrap_err();

  assert!(held.contains("base"), "{held}");
}

// The runners' two ways and the placed machine read the same repositories outside the checkout: one a manifest
// names, one the tests read as a sibling and the shared versions'.
#[test]
fn every_way_a_check_is_sent_takes_the_same_repositories() {
  let stand = stand(Ways::Ends(0));
  let root = stand.root.clone();
  let manifest = "[package]\nname = \"lib\"\nversion = \"0.1.0\"\n";
  let lib = stand.publish("lib", &[("Cargo.toml", manifest), ("src/lib.rs", "")]);
  let data = stand.publish("data", &[("held", "held\n")]);

  write(
    &stand.work,
    "Cargo.toml",
    "[package]\nname = \"work\"\nversion = \"0.1.0\"\n\n[dependencies]\nlib = { path = \"../lib\" }\n",
  );
  write(&stand.work, "src/lib.rs", "");
  git(&stand.work, &["add", "."]);

  let base = stand.shares_versions("[test]\nsibling_trees = [\"../data\"]\n");
  let every: BTreeSet<String> = ["base", "data", "lib"].map(str::to_owned).into();

  assert_eq!(stand.run(|| stand.told()), (Some(0), 0));
  assert_eq!(planned(&stand), every, "a run sent to the runners");

  stand.listen_again();

  let gate = RunnersGate {
    inner: &Passed,
    runners: stand.runners(),
    env: stand.env(),
    repository: "sample".to_owned(),
    deploys_runners: false,
    first: false,
  };
  let commit = git(&stand.work, &["rev-parse", "HEAD"]);
  let declaration = Repository::read(&stand.work).unwrap().declaration;
  let ahead = gate
    .ahead(&AheadAsk {
      root: &stand.work,
      commit: &commit,
      since: None,
      suite: false,
      declaration: &declaration,
    })
    .unwrap();

  stand.told();
  until("the runners judged it", || ahead.outcome().is_some(), PATIENCE);
  assert_eq!(planned(&stand), every, "a gate on the runners");

  // The far machine reaches no remote here.
  for one in [&stand.work, &lib, &data, &base] {
    git(one, &["remote", "remove", "origin"]);
  }

  let ssh = root.join("ssh");

  install(
    &SSH.replace("exec sh -c", "export BMO_TESTBED_LOCK=\"$BMO_DATA_DIR/far.lock\"; exec sh -c"),
    &ssh,
  );
  settle(&root, &ssh, "stand");

  let file = root.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();
  let order = format!("balance = \"order\"\norder = [\"machine-2\", \"{}\"]\n", LANES.placed.here);

  std::fs::write(&file, text + &order).unwrap();

  let line = "cat \"$BMO_TESTBED_CHECKOUTS\" > \"$HOME/listed\"";
  let done = ran(
    testbed(&stand.work, &root, &["run", "--adapter", "plain", "--", "sh", "-c", line]).env("HOME", &root),
  );
  let listed = std::fs::read_to_string(root.join("listed")).unwrap_or_default();
  let there: BTreeSet<String> =
    every.iter().filter(|name| listed.contains(&format!("/{name}\""))).cloned().collect();

  assert_eq!((done.code, there), (0, every), "a run on a placed machine\n{listed}\n{}", done.err);
}
