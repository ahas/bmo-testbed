//! `testbed/deploy_waiting` (docs/deploy.md, 「Every waiting main put live: `deploy_waiting`」): each repository of
//! the registry read against its live commit, a line for each in name order: nothing waits where its main branch's
//! head is live, a repository with nothing live passed over, and a waiting head deployed through the verb as
//! `testbed/deploy` deploys it, or on a dry run only said.

use std::path::{Path, PathBuf};
use std::process::Command;

use bmo_testbed_client::{Deployment, DeploymentState};
use bmo_testbed_deploy::release::release_dir;
use bmo_testbed_record::{Record, record_path as deployments_path};
use serde_json::json;

use crate::following::{NOW_MS, deployment};
use crate::stand::{
  COMMIT, call_of, checkout, env, logged, record, record_path, registry, script, testbed, text, tool, write,
};

fn git(at: &Path, args: &[&str]) -> String {
  let ran = Command::new("git")
    .args([
      "-c",
      "user.name=Test",
      "-c",
      "user.email=test@example.com",
      "-c",
      "init.defaultBranch=main",
    ])
    .args(args)
    .current_dir(at)
    .env_remove("GIT_DIR")
    .env_remove("GIT_WORK_TREE")
    .output()
    .unwrap();

  assert!(ran.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ran.stderr));
  String::from_utf8_lossy(&ran.stdout).trim().to_owned()
}

// A checkout of the name under `dir` with a remote holding `commits` commits on main, its deployment record naming
// the commit `live` back from the head where one is given; its main branch's head.
fn repository(
  dir: &Path,
  folder: &str,
  name: &str,
  commits: usize,
  live: Option<usize>,
) -> (PathBuf, String) {
  let origin = dir.join(format!("{folder}.git"));
  let root = checkout(dir, folder, name);

  git(dir, &["init", "-q", "--bare", &origin.to_string_lossy()]);
  git(&root, &["init", "-q"]);
  git(&root, &["remote", "add", "origin", &origin.to_string_lossy()]);

  for nth in 0..commits {
    write(&root.join("work.txt"), &nth.to_string());
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", &format!("work {nth}")]);
  }

  git(&root, &["push", "-q", "origin", "HEAD:main"]);

  if let Some(back) = live {
    let commit = git(&root, &["rev-parse", &format!("HEAD~{back}")]);

    write(&record_path(dir, folder), &record(&commit, "Work", "Because", "2026-11-01T10:00:00"));
  }

  (root.clone(), git(&root, &["rev-parse", "HEAD"]))
}

// A registry of three: `agency` whose head is live, `job` whose head is one commit past what is live, and `mail`
// with nothing live.
fn registry_of_three(dir: &Path) -> (PathBuf, String, PathBuf) {
  let (agency, _) = repository(dir, "agency", "bmo-agency", 1, Some(0));
  let (job, head) = repository(dir, "job", "bmo-job", 2, Some(1));
  let (mail, _) = repository(dir, "mail", "bmo-mail", 1, None);

  (registry(dir, &[&mail, &job, &agency]), head, job)
}

// "`dry_run`, a boolean, which says what waits and starts nothing"; "A repository with no live release is never put
// live by it"
#[test]
fn a_dry_run_says_each_repository_in_name_order_and_starts_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let bin = dir.path().join("bin");
  let (at, head, _) = registry_of_three(dir.path());

  testbed(&bin, "exit 0");

  let answer = tool(
    &call_of("testbed/deploy_waiting", json!({ "why": "Batch", "dry_run": true })).to_string(),
    &env(dir.path(), &bin, &at),
  )
  .answer();
  let lines: Vec<String> = text(&answer).lines().map(str::to_owned).collect();

  assert_eq!(answer["isError"], false, "{lines:?}");
  assert_eq!(lines.len(), 3, "{lines:?}");
  assert!(lines[0].starts_with("bmo-agency: nothing waits"), "{lines:?}");
  assert!(lines[1].starts_with("bmo-job: waits: live ") && lines[1].contains(&head), "{lines:?}");
  assert!(lines[2].starts_with("bmo-mail: passed over: nothing of it is live"), "{lines:?}");
  assert!(logged(dir.path(), "words").is_empty(), "nothing is started on a dry run");
}

// "It starts every waiting repository's deployment first, then follows each to its end, each as `testbed/deploy`
// does with the head as its commit"; "The answer is an error where any deployment did not go live"
#[test]
fn a_waiting_head_is_deployed_through_the_verb_and_what_it_came_to_answered() {
  let dir = tempfile::tempdir().unwrap();
  let bin = dir.path().join("bin");
  let (at, head, job) = registry_of_three(dir.path());

  testbed(&bin, "echo 'its gate failed and main still stands on it' >&2\nexit 2");
  script(&bin, "systemctl", "echo inactive\nexit 3");

  let answer = tool(
    &call_of("testbed/deploy_waiting", json!({ "why": "Batch carrying the queue fix" })).to_string(),
    &env(dir.path(), &bin, &at),
  )
  .answer();
  let said = text(&answer);

  assert_eq!(answer["isError"], true, "{said}");
  assert!(said.contains("bmo-job: the deploy verb refused: its gate failed"), "{said}");
  assert!(said.lines().next().unwrap().starts_with("bmo-agency: nothing waits"), "{said}");
  assert_eq!(
    logged(dir.path(), "words").lines().collect::<Vec<_>>(),
    ["deploy", &format!("--commit={head}"), "--message=Batch carrying the queue fix"]
  );
  assert_eq!(logged(dir.path(), "cwd").trim(), job.to_string_lossy());
  assert_eq!(logged(dir.path(), "harness"), "none none");
}

// "Taken up again it starts nothing": a deployment ended since the call was first made is answered, and a
// repository still waiting with none is said to wait
#[test]
fn a_call_taken_up_again_answers_what_was_asked_and_starts_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let bin = dir.path().join("bin");
  let (at, _, _) = registry_of_three(dir.path());
  let ended = Deployment {
    ended_at: Some(*NOW_MS + 2),
    ..deployment(DeploymentState::Live, 1)
  };

  testbed(&bin, "exit 0");
  Record::open_file(&deployments_path(&dir.path().join("data")))
    .unwrap()
    .write_deployment(&ended)
    .unwrap();

  let mut request = call_of("testbed/deploy_waiting", json!({ "why": "Batch" }));

  request["first_asked_at"] = json!(*NOW_MS);

  let answer = tool(&request.to_string(), &env(dir.path(), &bin, &at)).answer();
  let said = text(&answer);

  assert_eq!(answer["isError"], false, "{said}");
  assert!(said.starts_with(&format!("bmo-agency: live: {COMMIT}")), "{said}");
  assert!(said.contains("bmo-job: waits: "), "{said}");
  assert!(logged(dir.path(), "words").is_empty(), "a call taken up again starts nothing");
}

// `job` live at its first commit, and `changes` committed and pushed past it.
fn moved_past_live(dir: &Path, changes: &[(&str, &str)]) -> (PathBuf, PathBuf) {
  let (job, _) = repository(dir, "job", "bmo-job", 1, None);

  write(&job.join("Cargo.lock"), &lock("1.0.0", ""));
  git(&job, &["add", "."]);
  git(&job, &["commit", "-q", "-m", "lock"]);
  write(
    &record_path(dir, "job"),
    &record(&git(&job, &["rev-parse", "HEAD"]), "Work", "Because", "2026-11-01T10:00:00"),
  );

  for (file, text) in changes {
    write(&job.join(file), text);
  }

  git(&job, &["add", "."]);
  git(&job, &["commit", "-q", "-m", "moved"]);
  git(&job, &["push", "-q", "origin", "HEAD:main"]);

  (registry(dir, &[&job]), job)
}

// A lock with one package from a registry at `version`, the repository's own naming `dependencies`.
fn lock(version: &str, dependencies: &str) -> String {
  format!(
    "version = 4\n\n[[package]]\nname = \"job\"\nversion = \"0.1.0\"\n{dependencies}\n[[package]]\nname = \"held\"\nversion = \"{version}\"\nsource = \"registry+https://example.com/index\"\n"
  )
}

// "a main that only follows the lock entries of what it builds against does not wait"
#[test]
fn a_main_that_only_followed_its_lock_does_not_wait() {
  let followed = lock("1.0.0", "dependencies = [\n \"held\",\n]\n");
  let raised = lock("1.1.0", "");

  for (changes, waits) in [
    (vec![("Cargo.lock", followed.as_str())], false),
    (vec![("Cargo.lock", raised.as_str())], true),
    (vec![("Cargo.lock", followed.as_str()), ("work.txt", "more")], true),
  ] {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    let (at, _) = moved_past_live(dir.path(), &changes);

    testbed(&bin, "exit 0");

    let answer = tool(
      &call_of("testbed/deploy_waiting", json!({ "why": "Batch", "dry_run": true })).to_string(),
      &env(dir.path(), &bin, &at),
    )
    .answer();
    let said = text(&answer);
    let expected = if waits {
      "bmo-job: waits: "
    } else {
      "bmo-job: nothing waits: only Cargo.lock differs"
    };

    assert!(said.starts_with(expected), "{changes:?}: {said}");
  }
}

// "`Cargo.lock` alone differs and a source changed": the repository waits, its follow-up said.
#[test]
fn a_repository_whose_source_changed_waits_though_its_own_head_brings_only_its_lock() {
  let dir = tempfile::tempdir().unwrap();
  let bin = dir.path().join("bin");
  let (library, built) = repository(dir.path(), "lib", "base-lib", 1, None);
  let (root, _) = repository(dir.path(), "job", "bmo-job", 1, None);
  let lock = |text: &str| {
    write(&root.join("Cargo.lock"), text);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "lock"]);
    git(&root, &["push", "-q", "origin", "HEAD:main"]);
    git(&root, &["rev-parse", "HEAD"])
  };
  let live = lock("version = 4\n");

  lock("version = 4\n\n");
  write(
    &record_path(dir.path(), "job"),
    &record(&live, "Work", "Because", "2026-11-01T10:00:00Z"),
  );
  let release = release_dir(&dir.path().join("job-deploy/deploy"), &live);
  let sources =
    json!({ "sources": [{ "name": "base-lib", "path": "../lib", "commit": built, "files": [""] }] });

  write(&release.join("bin/built-sources.json"), &sources.to_string());
  write(&library.join("work.txt"), "changed");
  git(&library, &["add", "."]);
  git(&library, &["commit", "-q", "-m", "change"]);
  git(&library, &["push", "-q", "origin", "HEAD:main"]);
  testbed(&bin, "exit 0");

  let at = registry(dir.path(), &[&root]);
  let answer = tool(
    &call_of("testbed/deploy_waiting", json!({ "why": "Batch", "dry_run": true })).to_string(),
    &env(dir.path(), &bin, &at),
  )
  .answer();

  assert!(text(&answer).starts_with("bmo-job: waits: waits for the daily run"), "{answer}");
  assert!(logged(dir.path(), "words").is_empty(), "nothing is started on a dry run");
}
