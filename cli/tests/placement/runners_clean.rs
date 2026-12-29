//! What would go up to the runners, checked before it is pushed.

use bmo_testbed_cli::placement::runners::{Screen, Uploaded, snapshot};

use super::runners_snapshot::published;
use crate::stand::git;

// "a finding keeps the run here, and names the place and the kind, never what was found"
#[test]
fn a_secret_personal_data_or_a_listed_name_clears_nothing_and_is_not_said() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let names = dir.path().join("names");

  std::fs::write(&names, "# held\n\nZeph[y]rine => a name\n[private]\nplain\n").unwrap();

  let screen = Screen::reading(Some(&names)).unwrap();
  // Put together here, so this file holds none of them.
  let token = format!("ghp_{}", "a1B2".repeat(9));
  let home = format!("/{}/{}/notes", "home", "quillon");
  let held = [
    ("file.txt", format!("key {token}\n").into_bytes(), token.clone()),
    ("file.txt", format!("see {home}\n").into_bytes(), "quillon".to_owned()),
    ("file.txt", b"for zephyrine\n".to_vec(), "zephyrine".to_owned()),
    ("zephyrine.txt", b"plain\n".to_vec(), "zephyrine".to_owned()),
    ("image.bin", vec![0, 159, 146, 150], "\u{0}".to_owned()),
  ];

  for (path, content, value) in held {
    std::fs::write(work.join(path), content).unwrap();

    let made = snapshot(&work, &remote.to_string_lossy()).unwrap();
    let findings = screen.clear(made, &[], None, &[]).unwrap_err().join("\n");

    assert!(!findings.to_lowercase().contains(&value), "{path}: {findings}");
    std::fs::remove_file(work.join(path)).unwrap();
  }

  let made = snapshot(&work, &remote.to_string_lossy()).unwrap();
  let findings = screen.clear(made, &[], None, &[("the command", &token)]).unwrap_err().join("\n");

  assert!(findings.contains("the command") && !findings.contains(&token), "{findings}");
  assert!(Screen::reading(Some(&dir.path().join("absent"))).is_err());

  std::fs::write(&names, "one(\n").unwrap();
  assert!(Screen::reading(Some(&names)).is_err());
}

// "a cleared commit stands under a ref that is no branch while the run lasts"
#[test]
fn a_cleared_commit_is_held_under_its_own_ref_until_it_is_let_go() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let to = remote.to_string_lossy().into_owned();
  let held = || git(&remote, &["for-each-ref", "--format=%(objectname)", "refs/bmo-bench"]);
  let screen = Screen::reading(None).unwrap();
  let clean = screen.clear(snapshot(&work, &to).unwrap(), &[], None, &[]).unwrap();

  assert!(Uploaded::of(&clean, &to).unwrap().is_none(), "main holds it already");

  std::fs::write(work.join("open.txt"), "open\n").unwrap();

  let made = snapshot(&work, &to).unwrap();
  let commit = made.commit.clone();
  let cleared = screen.clear(made, &[], None, &[]).unwrap();
  let uploaded = Uploaded::of(&cleared, &to).unwrap().unwrap();

  assert_eq!(held(), commit);
  drop(uploaded);
  assert_eq!(held(), "");
}

// "a line the public version of a file holds is public already"
#[test]
fn a_changed_file_is_read_in_the_lines_it_adds() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let to = remote.to_string_lossy().into_owned();
  let token = format!("ghp_{}", "a1B2".repeat(9));
  let digest = "0f".repeat(32);
  let begin = format!("-----BEGIN {} KEY-----", "PRIVATE");

  std::fs::write(work.join("fixture.txt"), format!("{token}\nfirst\n")).unwrap();
  std::fs::write(work.join("Cargo.lock"), "first\n").unwrap();
  std::fs::write(work.join("key.txt"), format!("{begin}\n")).unwrap();
  git(&work, &["add", "."]);
  git(&work, &["commit", "-q", "-m", "public"]);
  git(&work, &["push", "-q", "origin", "main"]);

  let screen = Screen::reading(None).unwrap();
  let found = |path: &str, text: String| {
    let before = std::fs::read(work.join(path)).unwrap();

    std::fs::write(work.join(path), text).unwrap();

    let cleared = screen.clear(snapshot(&work, &to).unwrap(), &[], None, &[]);

    std::fs::write(work.join(path), before).unwrap();
    cleared.err().unwrap_or_default().join("\n")
  };

  assert_eq!(found("fixture.txt", format!("{token}\nsecond\n")), "");
  assert_eq!(found("Cargo.lock", format!("first\nchecksum = \"{digest}\"\n")), "");

  for (path, text) in [
    ("fixture.txt", format!("{token}\nfirst\nagain {token}\n")),
    ("Cargo.lock", format!("first\n{token}\n")),
    ("fixture.txt", format!("{token}\nfirst\n{digest}\n")),
    ("key.txt", format!("{begin}\nbody\n")),
  ] {
    let said = found(path, text);

    assert!(said.contains(path) && !said.contains(&token), "{path}: {said}");
  }
}

// "a run starts with a commit holding the workflow and the plan as it was read, on the bench branch"
#[test]
fn a_run_starts_with_the_cleared_plan_on_the_bench_branch() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let to = remote.to_string_lossy().into_owned();
  let screen = Screen::reading(None).unwrap();

  std::fs::write(work.join("open.txt"), "open\n").unwrap();

  let made = snapshot(&work, &to).unwrap();
  let parent = made.commit.clone();
  let cleared = screen.clear(made, &[], Some("{\"jobs\":[]}"), &[]).unwrap();

  for _ in 0..2 {
    let started = cleared.start(&to).unwrap();

    assert_eq!(git(&remote, &["rev-parse", "bmo-bench"]), started);
    assert_eq!(git(&remote, &["rev-parse", "bmo-bench^"]), parent);
  }

  assert_eq!(
    git(&remote, &["ls-tree", "-r", "--name-only", "bmo-bench"]),
    ".github/workflows/bench.yml\nplan.json"
  );
  assert_eq!(git(&remote, &["show", "bmo-bench:plan.json"]), "{\"jobs\":[]}");
}
