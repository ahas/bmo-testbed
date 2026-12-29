//! The absolute paths a command names: those inside its checkout travel to another machine, written again
//! there, and any other keeps the command here.

use bmo_testbed_cli::placement::named_paths::{Bound, bound, rewritten, spellings};

use super::*;

// A checkout under a home, git ignoring its `target` folder and `local.env`.
fn ground(dir: &Path) -> PathBuf {
  let repo = dir.join("repo");

  checkout(&repo, "testbed = 0\n");
  std::fs::write(repo.join(".gitignore"), "target/\nlocal.env\n").unwrap();
  std::fs::create_dir_all(repo.join("target/debug")).unwrap();
  std::fs::write(repo.join("target/debug/made"), "built").unwrap();
  std::fs::write(repo.join("local.env"), "KEY=1").unwrap();
  repo
}

fn words(line: &[&str], repo: &Path, home: &Path) -> Vec<String> {
  line
    .iter()
    .map(|word| word.replace("ROOT", &repo.to_string_lossy()).replace("HOME", &home.to_string_lossy()))
    .collect()
}

fn judged(line: &[&str], repo: &Path, home: &Path) -> Option<Bound> {
  bound(&words(line, repo, home), repo, Some(&home.to_string_lossy()))
}

#[test]
fn a_command_naming_paths_inside_its_checkout_travels() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = ground(&dir);

  for line in [
    &["cargo", "check", "--manifest-path", "ROOT/Cargo.toml"][..],
    &["cargo", "check", "--target-dir=ROOT/target"],
    &["cargo", "test", "--config", "build.target-dir=\"ROOT/target\""],
    &["sh", "-c", "cd sub && cat 'ROOT/testbed.toml' >/dev/null 2>ROOT/err"],
    &["PATH=ROOT/bin:ROOT/tools", "-LROOT/lib"],
    &["cat", "../beside", "local.env"],
  ] {
    assert_eq!(judged(line, &repo, &dir), None, "{line:?}");
  }
}

#[test]
fn a_command_naming_what_only_this_machine_holds_stays() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = ground(&dir);

  for line in [
    &["cargo", "test", "--manifest-path", "/elsewhere/Cargo.toml"][..],
    &["cargo", "check", "--target-dir=/elsewhere/target"],
    &["cat", "HOME/notes"],
    &["cat", "ROOT-2/x"],
    &["cat", "ROOT/../x"],
    &["cat", "ROOT/local.env"],
    &["ROOT/target/debug/made"],
    &["PATH=ROOT/bin:/opt/bin"],
    &["--remap=file://ROOT/x"],
    &["sh", "-c", "test -e /srv/none >/dev/null"],
    &["sh", "-c", "cat ROOT/testbed.toml /srv/none"],
  ] {
    assert!(matches!(judged(line, &repo, &dir), Some(Bound::Path(_))), "{line:?}");
  }

  assert_eq!(judged(&["sh", "-c", "echo 'open"], &repo, &dir), Some(Bound::Unread));
}

#[test]
fn a_link_to_the_checkout_spells_it_and_a_name_beginning_alike_is_left() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = ground(&dir);
  let link = dir.join("link");

  std::os::unix::fs::symlink(&repo, &link).unwrap();

  let line = words(&["--a=HOME/link/x", "ROOT", "ROOT-2/x", "/backupROOT/x"], &repo, &dir);
  let spelled = spellings(&line, &repo);
  let there: Vec<String> = line.iter().map(|word| rewritten(word, &spelled, "/bench")).collect();

  assert_eq!(spelled, [link.to_string_lossy().into_owned(), repo.to_string_lossy().into_owned()]);
  assert_eq!(there[..2], ["--a=/bench/x", "/bench"]);
  assert_eq!(there[2..], line[2..]);
}
