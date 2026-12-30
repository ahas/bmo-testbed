//! A close's bench sent to the runners: what stands in it goes up, read by the filter, as commits of the
//! repositories it was laid from, which stay as they were.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use bmo_testbed_cli::placement::runners::{Screen, snapshot_laid, trees};
use serde_json::Value;

use super::runners_stand::{Stand, Ways, stand};
use super::*;

// A check of the stand's checkout closed with the sibling `lib` laid beside its bench.
struct Closed {
  stand: Stand,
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
  let mut stand = stand(Ways::Ends(0));
  let root = stand.root.clone();
  let (seed, lib, lib_remote) = (root.join("lib-seed"), root.join("lib"), root.join("lib.git"));

  checkout(&seed, "testbed = 0\n");
  write(&seed, ".gitignore", "*.log\n");
  write(&seed, "sub/word", "published\n");
  write(&seed, "word", "published\n");
  git(&seed, &["add", "."]);
  git(&seed, &["commit", "-q", "-m", "words"]);
  git(&root, &["clone", "-q", "--bare", "lib-seed", "lib.git"]);
  git(&root, &["clone", "-q", "lib.git", "lib"]);
  git(&lib, &["remote", "set-url", "origin", &format!("https://github.com/one/{named}.git")]);
  read_as(&lib, &lib_remote, named);
  std::os::unix::fs::symlink(lib.join("sub"), root.join("linked")).unwrap();

  let declared = format!(
    "testbed = 0\n\n[test]\nsibling_trees = [\"../{reads}\"]\n\n[[check.step]]\nid = \"at\"\n\
     command = \"sh -c 'pwd >> $HOME/pwd'\"\n"
  );

  write(&stand.work, "testbed.toml", &declared);
  git(&stand.work, &["commit", "-q", "-a", "-m", "a sibling"]);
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
  stand.work = bench.clone();

  Closed {
    stand,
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

  kept_here(&closed);
  assert!(closed.stand.hub.asked.load(Ordering::SeqCst) > 0);
}

// "a link into a repository is copied under a name its folders there do not end with"
#[test]
fn the_copy_of_a_link_into_a_repository_keeps_the_run_here() {
  let closed = closed("lib", "linked", &[]);

  assert!(trees(&closed.bench, &closed.stand.root).is_err());
  kept_here(&closed);
}
