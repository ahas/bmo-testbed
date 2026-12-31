//! The benches a close's check runs in on this machine (docs/boundary.md, 「The close's benches」): one path a
//! repository whatever checkout closes, the trees it reads laid beside it, and the run recorded under the
//! closing checkout.

use std::io::{BufRead as _, BufReader, Read as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::process::process_alive;
use bmo_testbed_core::queue::try_flock;
use bmo_testbed_core::turn::SEATS_VARIABLE;
use bmo_testbed_suite::crates::{CLOSE_MARK_NAME, checkout_target_name};

use crate::consumers::{WIDER, changed, machine};
use crate::stand::{Ran, Running, checkout, finished, git, ran, testbed, with_toolchain};

pub(crate) fn commit(at: &Path) {
  git(at, &["add", "-A"]);
  git(at, &["commit", "-q", "-m", "a change"]);
}

pub(crate) fn write(at: &Path, path: &str, text: &str) {
  let file = at.join(path);

  std::fs::create_dir_all(file.parent().unwrap()).unwrap();
  std::fs::write(file, text).unwrap();
}

// The repository's main checkout under `repos/`, and the base commit a job's change is read from.
pub(crate) fn repository(home: &Path, name: &str, declaration: &str) -> String {
  let main = home.join("repos").join(name);

  checkout(&main, declaration);
  write(&main, "word", "before\n");
  commit(&main);
  git(&main, &["rev-parse", "HEAD"])
}

// A job's work tree of the repository under `jobs/<job>/`, with a change of its own.
fn job(home: &Path, job: &str, name: &str) -> PathBuf {
  let at = home.join("jobs").join(job).join(name);

  git(
    &home.join("repos").join(name),
    &["worktree", "add", "-q", "-b", &format!("work/{job}"), &at.to_string_lossy()],
  );
  write(&at, "work.txt", "after\n");
  commit(&at);
  at
}

fn closing(home: &Path, at: &Path, base: &str) -> Command {
  let mut command = testbed(at, home, &["check", "--checkout", &format!(".@{base}")]);

  command.env("HOME", home).env("BMO_TESTBED_NEXT", "1");
  command
}

pub(crate) fn passed(done: &Ran) {
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
}

pub(crate) fn read(at: &Path) -> String {
  std::fs::read_to_string(at).unwrap()
}

pub(crate) fn home() -> (tempfile::TempDir, PathBuf) {
  let dir = tempfile::tempdir().unwrap();
  let home = std::fs::canonicalize(dir.path()).unwrap();

  (dir, home)
}

fn slots(home: &Path) -> PathBuf {
  home.join(".local/share/bmo/close-bench")
}

#[test]
fn two_checkouts_of_a_repository_close_at_one_path_with_their_own_siblings_beside_it() {
  let (_dir, home) = home();
  let base = repository(
    &home,
    "app",
    "testbed = 0\nname = \"app\"\n\n[test]\nsibling_trees = [\"../lib\"]\n\n[[check.step]]\nid = \"at\"\n\
     command = \"sh -c 'pwd >> $HOME/pwds && cat ../lib/word >> $HOME/words'\"\n",
  );

  // A repository whose main checkout has gone leaves a slot the next close takes away.
  let gone = slots(&home).join("gone/1/repos/gone");

  checkout(&gone, "testbed = 0\n");

  for one in ["a", "b"] {
    let at = job(&home, one, "app");

    write(&home, &format!("jobs/{one}/lib/word"), &format!("beside {one}\n"));
    git(&home.join("jobs").join(one).join("lib"), &["init", "-q"]);
    // A folder the closing testbed was handed its words from must not lead the run back to the checkout.
    passed(&ran(closing(&home, &at, &base).env("BMO_TESTBED_CALLED_FROM", &at)));
  }

  let bench = slots(&home).join("app/1/repos/app");

  assert_eq!(read(&home.join("pwds")), format!("{}\n", bench.display()).repeat(2));
  assert_eq!(read(&home.join("words")), "beside a\nbeside b\n");
  assert!(!slots(&home).join("gone/1").exists());
  assert!(bench.join("testbed.toml").is_file());

  // A check that is no close's stays where it stands.
  let at = home.join("jobs/a/app");
  let mut ordinary = closing(&home, &at, &base);

  ordinary.env_remove("BMO_TESTBED_NEXT").args(["--whole"]);
  passed(&ran(&mut ordinary));
  assert!(read(&home.join("pwds")).ends_with(&format!("{}\n", at.display())));
}

#[test]
fn a_linked_sibling_and_the_tree_its_manifest_names_are_laid_where_the_build_reads_them() {
  let (_dir, home) = home();
  let package = |name: &str, needs: Option<&str>| {
    let at = home.join("repos").join(name);
    let needs = needs.map_or_else(String::new, |other| {
      format!("\n[dependencies]\n{other} = {{ path = \"../{other}\" }}\n")
    });

    write(
      &at,
      "Cargo.toml",
      &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{needs}"),
    );
    write(&at, "src/lib.rs", "//! A package.\n");
  };

  package("third", None);
  package("lib", Some("third"));
  package("app", Some("lib"));

  let locked =
    |name: &str, needs: &str| format!("\n[[package]]\nname = \"{name}\"\nversion = \"0.1.0\"\n{needs}");

  write(
    &home.join("repos/app"),
    "Cargo.lock",
    &format!(
      "version = 4\n{}{}{}",
      locked("app", "dependencies = [\"lib\"]\n"),
      locked("lib", "dependencies = [\"third\"]\n"),
      locked("third", ""),
    ),
  );

  for name in ["third", "lib"] {
    checkout(&home.join("repos").join(name), "testbed = 0\n");
  }

  let base = repository(&home, "app", "testbed = 0\nname = \"app\"\n");
  let at = job(&home, "a", "app");

  for name in ["lib", "third"] {
    std::os::unix::fs::symlink(home.join("repos").join(name), home.join("jobs/a").join(name)).unwrap();
  }

  let builds = home.join("builds");
  let built = |checkout: &Path| builds.join("checkouts").join(checkout_target_name(checkout));

  passed(&ran(closing(&home, &at, &base).env("BMO_CARGO_TARGET_DIR", &builds)));

  for name in ["lib", "third"] {
    assert!(slots(&home).join("app/1/repos").join(name).join("Cargo.toml").is_file(), "{name}");
  }

  // The bench's builds are marked for the prune as a close bench's, and an ordinary check's are not.
  assert!(built(&slots(&home).join("app/1/repos/app")).join(CLOSE_MARK_NAME).is_file());

  write(&at, "src/lib.rs", "//! A changed package.\n");

  let mut ordinary = testbed(&at, &home, &["check", "--checkout", "."]);

  passed(&ran(ordinary.env("HOME", &home).env("BMO_CARGO_TARGET_DIR", &builds)));
  assert!(built(&at).is_dir(), "the ordinary check built");
  assert!(!built(&at).join(CLOSE_MARK_NAME).exists());
}

#[test]
fn a_close_of_two_repositories_checks_each_in_its_own_slot_beside_the_job_s_copies() {
  let (_dir, home) = home();
  let declared = |name: &str, siblings: &str, more: &str| {
    format!(
      "testbed = 0\nname = \"{name}\"\n\n[test]\nsibling_trees = [{siblings}]\n\n\
       [[check.step]]\nid = \"at\"\ncommand = \"sh -c 'pwd > $HOME/pwd-{name}{more}'\"\n"
    )
  };
  let other = repository(&home, "other", &declared("other", "\"../lib\"", ""));
  let app = repository(
    &home,
    "app",
    &declared("app", "\"../lib\", \"../other\"", " && cp ../other/work.txt $HOME/seen"),
  );
  let at = job(&home, "a", "app");
  let beside = job(&home, "a", "other");

  write(&home, "jobs/a/lib/word", "lib\n");
  git(&home.join("jobs/a/lib"), &["init", "-q"]);
  write(&beside, "work.txt", "only the job's\n");
  commit(&beside);

  let mut command = testbed(
    &at,
    &home,
    &["check", "--checkout", &format!(".@{app}"), "--checkout", &format!("../other@{other}")],
  );

  passed(&ran(command.env("HOME", &home).env("BMO_TESTBED_NEXT", "1")));

  for name in ["app", "other"] {
    let bench = slots(&home).join(name).join("1/repos").join(name);

    assert_eq!(read(&home.join(format!("pwd-{name}"))), format!("{}\n", bench.display()));
  }

  assert_eq!(read(&home.join("seen")), "only the job's\n");

  for checkout in [&at, &beside] {
    passed(&ran(testbed(checkout, &home, &["passed", "--check"]).env("HOME", &home)));
  }
}

#[test]
fn an_edit_of_a_sibling_during_a_close_changes_nothing_and_the_pass_is_the_checkouts() {
  let (_dir, home) = home();
  let base = repository(
    &home,
    "app",
    "testbed = 0\nname = \"app\"\n\n[test]\nsibling_trees = [\"../lib\"]\n\n\
     [[check.step]]\nid = \"edit\"\ncommand = \"sh -c 'echo after > $HOME/jobs/a/lib/word'\"\n\n\
     [[check.step]]\nid = \"read\"\ncommand = \"sh -c 'grep -qx before ../lib/word'\"\n",
  );
  let at = job(&home, "a", "app");

  write(&home, "jobs/a/lib/word", "before\n");
  git(&home.join("jobs/a/lib"), &["init", "-q"]);
  passed(&ran(&mut closing(&home, &at, &base)));
  assert_eq!(read(&home.join("jobs/a/lib/word")), "after\n");

  passed(&ran(testbed(&at, &home, &["passed", "--check"]).env("HOME", &home)));
}

#[test]
fn a_tree_that_would_be_laid_outside_its_slot_is_refused_and_nothing_is_written() {
  let (_dir, home) = home();
  let base = repository(
    &home,
    "app",
    "testbed = 0\nname = \"app\"\n\n[test]\nsibling_trees = [\"../../../outside\"]\n",
  );
  let at = job(&home, "a", "app");

  write(&home, "outside/word", "theirs\n");

  let done = ran(&mut closing(&home, &at, &base));

  assert_eq!(done.code, 75, "{}\n{}", done.out, done.err);
  assert!(done.err.contains("outside the slot"), "{}", done.err);
  assert!(!slots(&home).join("app/outside").exists());
  assert!(!slots(&home).join("app/1").exists());
}

#[test]
fn the_shared_repository_closing_itself_is_checked_as_the_job_holds_it_and_known_once() {
  let (_dir, home) = home();
  let base = repository(
    &home,
    "shared",
    "testbed = 0\nname = \"shared-base\"\n\n[check]\nquick = [\"shared-versions\"]\n\n\
     [check.shared_versions]\nrepository = \"shared-base\"\n\n\
     [[check.step]]\nid = \"seen\"\ncommand = \"sh -c 'cat work.txt > $HOME/seen'\"\n",
  );
  let main = home.join("repos/shared");

  write(&main, "shared-versions.toml", "[snapshot]\nrt = \"1.0.0\"\n");
  commit(&main);
  write(
    &home,
    "testbed/checkouts.toml",
    &format!("checkouts = [{:?}]\n", main.to_string_lossy()),
  );

  let at = job(&home, "a", "shared");

  passed(&ran(&mut closing(&home, &at, &base)));
  assert_eq!(read(&home.join("seen")), "after\n");

  // A consumer whose job reads a copy of the shared repository beside it knows that repository once too.
  let consumer = repository(
    &home,
    "app",
    "testbed = 0\nname = \"app\"\n\n[test]\nsibling_trees = [\"../shared\"]\n\n[check]\n\
     quick = [\"shared-versions\"]\n\n[check.shared_versions]\nrepository = \"shared-base\"\n",
  );
  let beside = job(&home, "b", "app");

  git(
    &main,
    &["worktree", "add", "-q", "--detach", &home.join("jobs/b/shared").to_string_lossy()],
  );
  passed(&ran(&mut closing(&home, &beside, &consumer)));
}

#[test]
fn a_move_of_a_pin_and_its_use_close_in_one_set_and_the_use_alone_does_not() {
  let (_dir, home) = home();
  let pin = |version: &str| {
    format!(
      "[packages.pkg]\nversion = \"{version}\"\nfile = \"pkg-{version}.tgz\"\nsha256 = \"{}\"\n",
      "0".repeat(64)
    )
  };
  let uses = |version: &str| format!("{{\"dependencies\": {{\"pkg\": \"{version}\"}}}}\n");
  let committed = |name: &str, path: &str, text: &str| {
    let main = home.join("repos").join(name);

    write(&main, path, text);
    commit(&main);
    git(&main, &["rev-parse", "HEAD"])
  };

  repository(&home, "shared", "testbed = 0\nname = \"shared-base\"\n");

  let shared = committed("shared", "shared-versions.toml", &pin("1.0.0"));

  repository(
    &home,
    "app",
    "testbed = 0\nname = \"app\"\n\n[check]\nquick = [\"shared-versions\"]\n\n\
     [check.shared_versions]\nrepository = \"shared-base\"\n",
  );

  let app = committed("app", "package.json", &uses("1.0.0"));

  write(
    &home,
    "testbed/checkouts.toml",
    &format!("checkouts = [{:?}]\n", home.join("repos/shared").to_string_lossy()),
  );

  let moving = job(&home, "a", "shared");

  write(&moving, "shared-versions.toml", &pin("1.1.0"));
  commit(&moving);

  let using = job(&home, "a", "app");

  write(&using, "package.json", &uses("1.1.0"));
  commit(&using);

  let alone = ran(&mut closing(&home, &using, &app));

  assert_eq!(alone.code, 1, "{}\n{}", alone.out, alone.err);
  assert!(
    alone.out.contains("package.json: dependencies pkg = 1.1.0"),
    "{}\n{}",
    alone.out,
    alone.err
  );

  let mut together = closing(&home, &using, &app);

  together.args(["--checkout", &format!("../shared@{shared}")]);
  passed(&ran(&mut together));
}

#[test]
fn a_close_waits_and_says_so_while_every_slot_of_its_repository_is_held() {
  let (_dir, home) = home();
  let base = repository(&home, "app", "testbed = 0\nname = \"app\"\n");
  let at = job(&home, "a", "app");
  let locks = home.join("testbed/close-bench-locks/this machine/app");

  std::fs::create_dir_all(&locks).unwrap();

  let held = [try_flock(&locks.join("1")).unwrap(), try_flock(&locks.join("2")).unwrap()];
  let mut run = closing(&home, &at, &base).spawn().map(Running).unwrap();
  let mut errors = BufReader::new(run.stderr.take().unwrap());
  let mut line = String::new();

  while !line.contains("waiting for a close bench of app") {
    line.clear();
    assert_ne!(errors.read_line(&mut line).unwrap(), 0, "the run ended without waiting");
  }

  drop(held);

  let mut rest = String::new();

  errors.read_to_string(&mut rest).unwrap();
  assert_eq!(finished(run).code, 0, "{rest}");
}

#[test]
fn a_consumer_that_does_not_build_ends_the_step_under_way_in_the_close_bench() {
  let (_held, dir) = home();
  let data = dir.join("data");
  let long = dir.join("long");
  let base = machine(&dir);

  changed(
    &dir,
    "testbed.toml",
    &format!(
      "testbed = 0\nname = \"shared\"\n\n[[check.step]]\nid = \"own-step\"\n\
       command = \"sh -c 'sleep 600 & echo $! > {}; wait'\"\n",
      long.display()
    ),
  );
  write(
    &dir,
    "app/build.rs",
    &format!(
      "fn main() {{\n    for _ in 0..4800 {{\n        if std::fs::read_to_string({long:?}).is_ok_and(|pid| !pid.is_empty()) {{\n            return;\n        }}\n        std::thread::sleep(std::time::Duration::from_millis(50));\n    }}\n    panic!(\"the step never started its process\");\n}}\n"
    ),
  );
  commit(&dir.join("app"));
  changed(&dir, "used/src/lib.rs", WIDER);

  let done = ran(with_toolchain(
    testbed(&dir.join("shared"), &data, &["check", "--checkout", &format!(".@{base}")])
      .env("HOME", &dir)
      .env("BMO_TESTBED_NEXT", "1")
      .env("BMO_CARGO_TARGET_DIR", dir.join("target"))
      .env(SEATS_VARIABLE, "4"),
  ));

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(done.out.contains(&SUITE.check.set_ended), "{}", done.out);
  assert!(slots(&dir).join("shared/1").exists(), "the set ran outside the close bench");
  assert!(done.out.contains("check FAILED: app: does not build against shared "), "{}", done.out);
  assert!(!done.out.contains("check FAILED: shared"), "{}", done.out);
  assert!(!process_alive(std::fs::read_to_string(&long).unwrap().trim().parse().unwrap()));
}

// A close's check in its bench is followed under the closing checkout while it runs: the step looks, from
// inside, at what `runs` answers for that checkout, and no line of the following reaches the caller.
#[test]
fn a_close_in_its_bench_shows_its_running_step_under_the_closing_checkout() {
  let (_dir, home) = home();
  let at = home.join("jobs/a/app");
  let script = format!(
    "echo 'test a::slow has been running for over 60 seconds'\n\
     for i in $(seq 200); do\n\
     '{bin}' runs --checkout '{at}' --json > \"$HOME/seen\"\n\
     grep -q '\"state\":\"running\",\"exitCode\"' \"$HOME/seen\" && grep -q 'a::slow' \"$HOME/seen\" && exit 0\n\
     sleep 0.05\n\
     done\n\
     exit 1\n",
    bin = env!("CARGO_BIN_EXE_bmo-testbed"),
    at = at.display(),
  );

  write(&home, "look.sh", &script);

  let base = repository(
    &home,
    "app",
    "testbed = 0\nname = \"app\"\n\n[[check.step]]\nid = \"at\"\ncommand = \"sh $HOME/look.sh\"\n",
  );

  job(&home, "a", "app");

  let done = ran(&mut closing(&home, &at, &base));

  passed(&done);
  assert!(
    !format!("{}{}", done.out, done.err).contains("testbed-heard"),
    "{}\n{}",
    done.out,
    done.err
  );

  let after = ran(&mut testbed(&at, &home, &["runs", "--checkout", "."]));

  assert!(
    after.out.contains("check passed") && after.out.contains("step at: ended"),
    "{}",
    after.out
  );
  assert!(!after.out.contains(" running "), "{}", after.out);
}

// The repository's main checkout with a remote of its own, and a marked main copy of it under `mains/`.
pub(crate) fn main_copy(home: &Path, name: &str) -> PathBuf {
  let base = home.join("repos").join(name);
  let remote = home.join("remotes").join(format!("{name}.git"));
  let copy = home.join("mains").join(name);

  repository(home, name, &format!("testbed = 0\nname = \"{name}\"\n"));
  std::fs::create_dir_all(&remote).unwrap();
  git(&remote, &["init", "-q", "--bare", "-b", "main"]);
  git(&base, &["remote", "add", "origin", &remote.to_string_lossy()]);
  git(&base, &["push", "-q", "-u", "origin", "HEAD:main"]);
  git(&base, &["worktree", "add", "-q", "--detach", &copy.to_string_lossy()]);
  std::fs::write(base.join(".git/worktrees").join(name).join("bmo-main-copy"), "").unwrap();
  copy
}

// A commit onto the remote's main from a clone the base never hears of.
pub(crate) fn pushed_elsewhere(home: &Path, name: &str, word: &str) {
  let pusher = home.join("pushers").join(name);

  if !pusher.exists() {
    std::fs::create_dir_all(home.join("pushers")).unwrap();
    git(
      &home.join("pushers"),
      &["clone", "-q", &home.join("remotes").join(format!("{name}.git")).to_string_lossy(), name],
    );
  }

  write(&pusher, "word", word);
  commit(&pusher);
  git(&pusher, &["push", "-q", "origin", "HEAD:main"]);
}

// A job of `app`, which reads the `neighbours` beside it through links to their main copies, the registry
// naming them.
pub(crate) fn reading_job(home: &Path, neighbours: &[&str]) -> (PathBuf, String) {
  let read: Vec<String> = neighbours.iter().map(|name| format!("../{name}/word")).collect();

  reading_job_running(home, neighbours, &format!("cat {} > $HOME/words", read.join(" ")))
}

// `reading_job` whose one step runs `script`, which holds no quote of either kind but the double one escaped.
pub(crate) fn reading_job_running(home: &Path, neighbours: &[&str], script: &str) -> (PathBuf, String) {
  let siblings: Vec<String> = neighbours.iter().map(|name| format!("\"../{name}\"")).collect();
  let base = repository(
    home,
    "app",
    &format!(
      "testbed = 0\nname = \"app\"\n\n[test]\nsibling_trees = [{}]\n\n[[check.step]]\nid = \"at\"\n\
       command = \"sh -c '{script}'\"\n",
      siblings.join(", ")
    ),
  );
  let at = job(home, "a", "app");

  for name in neighbours {
    std::os::unix::fs::symlink(home.join("mains").join(name), home.join("jobs/a").join(name)).unwrap();
  }

  let registry: Vec<String> = neighbours.iter().map(|name| format!("\"../repos/{name}\"")).collect();

  write(home, "testbed/checkouts.toml", &format!("checkouts = [{}]\n", registry.join(", ")));
  (at, base)
}

pub(crate) fn head(at: &Path) -> String {
  git(at, &["rev-parse", "HEAD"])
}

#[test]
fn a_close_reads_the_remote_main_of_a_marked_copy_behind_it_and_moves_no_other_neighbour() {
  let (_dir, home) = home();
  let lib = main_copy(&home, "lib");

  main_copy(&home, "other");
  std::fs::remove_file(home.join("repos/other/.git/worktrees/other/bmo-main-copy")).unwrap();
  pushed_elsewhere(&home, "lib", "remote\n");
  pushed_elsewhere(&home, "other", "remote\n");

  let (at, base) = reading_job(&home, &["lib", "other"]);
  // The set's own close holds the line of a repository whose copy it reads, which it does not wait for.
  let held = job(&home, "b", "lib");
  let since = head(&home.join("repos/lib"));
  let mut line = testbed(&at, &home, &["close-line", &held.to_string_lossy()]);
  let mut holder = line.env("HOME", &home).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
  let mut said = String::new();

  BufReader::new(holder.stdout.take().unwrap()).read_line(&mut said).unwrap();

  let mut command = closing(&home, &at, &base);
  let done = ran(command.args(["--checkout", &format!("{}@{since}", held.display())]));

  drop(holder.stdin.take());
  holder.wait().unwrap();
  passed(&done);
  assert!(!done.err.contains("still held"), "{}", done.err);
  assert_eq!(read(&home.join("words")), "remote\nbefore\n");
  assert_eq!(read(&lib.join("word")), "remote\n");
  assert_eq!(read(&home.join("mains/other/word")), "before\n");
}

#[test]
fn a_close_that_cannot_ask_a_remote_it_reads_ends_not_run_with_the_reason_and_moves_nothing() {
  let (_dir, home) = home();
  let lib = main_copy(&home, "lib");
  let other = main_copy(&home, "other");

  pushed_elsewhere(&home, "other", "remote\n");

  let gone = home.join("remotes/gone.git");

  git(&home.join("repos/lib"), &["remote", "set-url", "origin", &gone.to_string_lossy()]);

  let (at, base) = reading_job(&home, &["lib", "other"]);
  let before = [head(&lib), head(&other)];
  let done = ran(&mut closing(&home, &at, &base));
  let last = done.err.lines().last().unwrap_or_default();

  assert_eq!(done.code, 75, "{}\n{}", done.out, done.err);
  assert!(last.contains("main copy of lib") && last.contains("gone.git"), "{}", done.err);
  assert_eq!([head(&lib), head(&other)], before);
  assert!(!home.join("words").exists());
}

#[test]
fn a_copy_stands_still_while_its_bench_is_laid_though_its_remote_moves() {
  let (_dir, home) = home();
  let lib = main_copy(&home, "lib");

  pushed_elsewhere(&home, "lib", "remote\n");

  let (at, base) = reading_job(&home, &["lib"]);
  // Git runs this as the laying pushes the checkout into its bench: the remote moves then, and whether the
  // copy could be moved is written down.
  let mark = home.join("repos/lib/.git/worktrees/lib/bmo-main-copy");
  let hook = home.join("repos/app/.git/hooks/pre-push");

  pushed_elsewhere(&home, "lib", "remote\n\n");
  write(
    &home,
    "repos/app/.git/hooks/pre-push",
    &format!(
      "#!/bin/sh\nunset GIT_DIR\nflock -n -x {mark} true; echo $? >> $HOME/movable\n\
       cd $HOME/pushers/lib && echo moved > word &&\n\
       git -c user.name=tester -c user.email=tester@example.com commit -qam moved && git push -q origin HEAD:main\n\
       exit 0\n",
      mark = mark.display()
    ),
  );
  std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

  passed(&ran(&mut closing(&home, &at, &base)));
  assert!(read(&home.join("movable")).lines().all(|code| code == "1"));
  assert_eq!(read(&home.join("words")), "remote\n\n");
  assert_eq!(read(&lib.join("word")), "remote\n\n");

  std::fs::remove_file(&hook).unwrap();
  passed(&ran(&mut closing(&home, &at, &base)));
  assert_eq!(read(&home.join("words")), "moved\n");
}

// A close of `app` started while every slot of its repository is held, so its benches are laid only once they
// are let go: `meanwhile` runs between, and how the close then ends.
fn closing_behind_held_slots(
  home: &Path,
  at: &Path,
  base: &str,
  meanwhile: impl FnOnce(),
) -> (i32, String) {
  let locks = home.join("testbed/close-bench-locks/this machine/app");

  std::fs::create_dir_all(&locks).unwrap();

  let held = [try_flock(&locks.join("1")).unwrap(), try_flock(&locks.join("2")).unwrap()];
  let mut run = closing(home, at, base).spawn().map(Running).unwrap();
  let mut errors = BufReader::new(run.stderr.take().unwrap());
  let mut line = String::new();

  while !line.contains("waiting for a close bench of app") {
    line.clear();
    assert_ne!(errors.read_line(&mut line).unwrap(), 0, "the run ended without waiting");
  }

  meanwhile();
  drop(held);

  let mut rest = String::new();

  errors.read_to_string(&mut rest).unwrap();
  (finished(run).code, rest)
}

#[test]
fn a_close_that_waited_for_its_bench_reads_the_main_of_the_moment_its_bench_is_laid() {
  let (_dir, home) = home();

  main_copy(&home, "lib");

  let (at, base) = reading_job(&home, &["lib"]);
  let (code, said) = closing_behind_held_slots(&home, &at, &base, || {
    pushed_elsewhere(&home, "lib", "merged while it waited\n");
  });

  assert_eq!(code, 0, "{said}");
  assert_eq!(read(&home.join("words")), "merged while it waited\n");
}

#[test]
fn a_close_whose_remote_is_gone_by_the_time_its_bench_is_laid_runs_nothing_and_says_why_last() {
  let (_dir, home) = home();

  main_copy(&home, "lib");

  let (at, base) = reading_job(&home, &["lib"]);
  let gone = home.join("remotes/gone.git");
  let (code, said) = closing_behind_held_slots(&home, &at, &base, || {
    git(&home.join("repos/lib"), &["remote", "set-url", "origin", &gone.to_string_lossy()]);
  });
  let last = said.lines().last().unwrap_or_default();

  assert_eq!(code, 75, "{said}");
  assert!(last.contains("main copy of lib") && last.contains("gone.git"), "{said}");
  assert!(!home.join("words").exists());
}
