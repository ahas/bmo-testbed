//! The consumers' trees held on the placed machine: handed the commits it lacks and no others.

use bmo_testbed_cli::placement::ConsumerTrees;
use bmo_testbed_deploy::expansion::mirrored;
use bmo_testbed_suite::consumers::Source;

use super::*;

fn committed(repo: &Path, text: &str) -> String {
  std::fs::write(repo.join("file"), text).unwrap();
  git(repo, &["add", "file"]);
  git(repo, &["commit", "--quiet", "-m", text]);
  git(repo, &["rev-parse", "HEAD"])
}

#[test]
fn the_consumers_trees_are_handed_only_the_commits_they_lack() {
  let temp = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(temp.path()).unwrap();
  let repo = dir.join("repos/app");

  std::fs::create_dir_all(&repo).unwrap();
  git(&repo, &["init", "--quiet"]);

  let log = dir.join("ssh.log");
  let stand_in = dir.join("ssh-logged");
  let mut machine = released(&dir, None, None);

  install(
    &format!("#!/bin/sh\necho \"$*\" >> {}\nexec {} \"$@\"\n", log.display(), machine.settings.ssh[0]),
    &stand_in,
  );
  machine.settings.ssh = vec![stand_in.to_string_lossy().into_owned()];
  machine.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();

  let stale = dir.join("consumer-bench/asks/stale");

  std::fs::create_dir_all(&stale).unwrap();
  std::fs::File::open(&stale)
    .unwrap()
    .set_modified(SystemTime::now() - Duration::from_secs(3 * 24 * 60 * 60))
    .unwrap();

  let mut source = Source {
    name: "app".to_owned(),
    root: repo.clone(),
    checkout: repo.clone(),
    commit: committed(&repo, "one"),
  };
  let consumers = ["app".to_owned()];
  let env = Env::new();
  let send = |source: &Source| {
    std::fs::write(&log, "").unwrap();

    let sent = machine
      .send_trees(&ConsumerTrees {
        sources: std::slice::from_ref(source),
        consumers: &consumers,
        plan: b"{}",
        env: &env,
        given_up: &|| false,
      })
      .unwrap()
      .unwrap();
    let pushes = std::fs::read_to_string(&log).unwrap().matches("git-receive-pack").count();

    (sent, pushes)
  };
  let there = mirrored(&dir.join("consumer-bench"), &repo);
  let held = |commit: &str| git(&there, &["cat-file", "-t", commit]);

  let ((bench, words), pushes) = send(&source);
  let plan = Path::new(&bench.path).join(words.last().unwrap());

  assert_eq!(held(&source.commit), "commit");
  assert_eq!(pushes, 1);
  assert_eq!(std::fs::read_to_string(plan).unwrap(), "{}");
  assert!(!there.join("file").exists(), "the clone there is never checked out");
  assert!(!stale.exists(), "an ask past its days is taken away");
  assert_eq!(send(&source).1, 0, "a commit held there is not sent again");

  source.commit = committed(&repo, "two");

  assert_eq!(send(&source).1, 1);
  assert_eq!(held(&source.commit), "commit");
}
