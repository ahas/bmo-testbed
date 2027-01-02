//! `deploy follow` as a shell runs it (docs/deploy.md, 「Following a source」): which follow-ups it starts, to a
//! stand-in `systemd-run` that starts nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

use bmo_testbed_cli::lock_line::follow_commit;
use bmo_testbed_core::close_line::{CloseStand, close_line_of};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::queue::try_flock;
use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::release::release_dir;
use bmo_testbed_deploy::sources::{FollowState, daily_window, write_follow_state};
use chrono::Local;

use crate::stand::{Ran, install, ran, testbed};

fn git(dir: &Path, args: &[&str], at: i64) -> String {
  let date = format!("@{at} +0000");
  let done = Command::new("git")
    .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
    .args(args)
    .current_dir(dir)
    .env("GIT_COMMITTER_DATE", &date)
    .output()
    .unwrap();

  assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
  String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

fn write(path: &Path, text: &str) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, text).unwrap();
}

// A repository with a remote and one commit of `file`, made at the moment given; its root and head.
fn repository(dir: &Path, name: &str, file: (&str, &str), at: i64) -> (PathBuf, String) {
  let origin = dir.join(format!("{name}.git"));
  let root = dir.join(name);

  git(dir, &["init", "-q", "--bare", "-b", "main", &origin.to_string_lossy()], at);
  git(dir, &["clone", "-q", &origin.to_string_lossy(), &root.to_string_lossy()], at);
  write(&root.join(file.0), file.1);
  (root.clone(), commit(&root, at))
}

fn commit(root: &Path, at: i64) -> String {
  git(root, &["add", "."], at);
  git(root, &["commit", "-q", "-m", "work"], at);
  git(root, &["push", "-q", "origin", "HEAD:main"], at);
  git(root, &["rev-parse", "HEAD"], at)
}

fn declaration(dir: &Path, name: &str) -> String {
  format!(
    "testbed = 0\nname = \"{name}\"\n\n[deploy]\nroot = \"{0}/live-{name}\"\ndata_root = \"{0}/runtime\"\n",
    dir.display()
  )
}

fn record(dir: &Path, name: &str, commit: &str) {
  write(
    &dir.join(format!("live-{name}/deployed.json")),
    &format!(r#"{{"commit":"{commit}","subject":"s","at":"2026-01-01T00:00:00Z","backup":""}}"#),
  );
}

// Services live at their heads, each built from a library of its own that changed since, at the moment given;
// `hourly`'s library is deployed with its change live, `held`'s with its change not live.
struct Scene {
  dir: tempfile::TempDir,
  services: Vec<PathBuf>,
  /// The time the daily window opens at, one for the scene's runs.
  at: String,
}

impl Scene {
  fn new(names: &[(&str, i64)]) -> Self {
    let dir = tempfile::tempdir().unwrap();
    let services = names.iter().map(|(name, at)| Self::service(dir.path(), name, *at)).collect::<Vec<_>>();
    let listed: Vec<String> = services.iter().map(|root| format!("\"{}\"", root.display())).collect();

    write(&dir.path().join("checkouts.toml"), &format!("checkouts = [{}]\n", listed.join(", ")));
    std::fs::create_dir_all(dir.path().join("runtime")).unwrap();
    std::fs::create_dir_all(dir.path().join("testbed-data")).unwrap();

    let at = Local::now().format("%H:%M").to_string();
    let scene = Self { dir, services, at };

    std::fs::create_dir_all(scene.dir.path().join("bin")).unwrap();

    install(
      &format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"{}\"\n",
        scene.dir.path().join("started").display()
      ),
      &scene.dir.path().join("bin").join("systemd-run"),
    );
    scene
  }

  fn service(dir: &Path, name: &str, at: i64) -> PathBuf {
    let (library, built) = repository(dir, &format!("{name}-lib"), ("src/lib.rs", "one"), 100);
    let declared = declaration(dir, name);
    let (service, live) = repository(dir, name, ("testbed.toml", &declared), 100);

    record(dir, name, &live);

    let release = release_dir(&dir.join(format!("live-{name}/deploy")), &live);
    let sources = format!(
      r#"{{"sources":[{{"name":"{name}-lib","path":"../{name}-lib","commit":"{built}","files":["src"]}}]}}"#
    );

    write(&release.join("bin/built-sources.json"), &sources);

    if name == "hourly" || name == "held" {
      write(&library.join("testbed.toml"), &declaration(dir, &format!("{name}-lib")));

      let declared = commit(&library, 100);

      record(dir, &format!("{name}-lib"), &declared);
    }

    write(&library.join("src/lib.rs"), "two");

    let changed = commit(&library, at);

    if name == "hourly" {
      record(dir, &format!("{name}-lib"), &changed);
    }

    service
  }

  fn follow(&self, args: &[&str]) -> Ran {
    let mut command = testbed(&self.services[0], &self.dir.path().join("testbed-data"), args);
    let path = std::env::var("PATH").unwrap_or_default();

    command
      .env("PATH", format!("{}:{path}", self.dir.path().join("bin").display()))
      .env("XDG_CONFIG_HOME", self.dir.path().join("config"))
      .env("BMO_TESTBED_CHECKOUTS", self.dir.path().join("checkouts.toml"))
      .env("BMO_TESTBED_FOLLOW_AT", &self.at);
    ran(&mut command)
  }

  // The services a unit was started for, in order.
  fn started(&self) -> Vec<String> {
    let lines = std::fs::read_to_string(self.dir.path().join("started")).unwrap_or_default();
    let _ = std::fs::remove_file(self.dir.path().join("started"));

    lines
      .lines()
      .filter_map(|line| line.strip_prefix("--working-directory="))
      .filter_map(|path| Path::new(path).file_name())
      .map(|name| name.to_string_lossy().into_owned())
      .collect()
  }
}

#[test]
fn the_hourly_run_starts_a_live_sources_follow_up_and_no_other() {
  let scene = Scene::new(&[("daily", 200), ("held", 200), ("hourly", 200)]);
  let run = scene.follow(&["deploy", "follow"]);

  assert_eq!(scene.started(), ["hourly"], "{}", run.out);
}

#[test]
fn the_daily_run_starts_the_longest_waiting_up_to_its_bound_and_each_once_a_window() {
  let scene = Scene::new(&[("newest", 400), ("older", 300), ("oldest", 200)]);
  let run = scene.follow(&["deploy", "follow", "--daily"]);

  assert_eq!(scene.started(), ["oldest", "older"], "{}", run.out);

  // One place held by a follow-up that runs leaves one to start.
  let locks = scene.dir.path().join("testbed-data/locks");
  std::fs::create_dir_all(&locks).unwrap();
  let held = try_flock(&locks.join("follow-0.lock")).unwrap();

  scene.follow(&["deploy", "follow", "--daily"]);
  assert_eq!(scene.started(), ["oldest"]);

  // One tried in this window without concluding goes after those not yet tried.
  let window = daily_window(&scene.at, &Local::now()).unwrap();
  let tried = FollowState {
    attempted: window,
    ..FollowState::default()
  };

  write_follow_state(&scene.dir.path().join("live-oldest"), &tried).unwrap();
  scene.follow(&["deploy", "follow", "--daily"]);
  assert_eq!(scene.started(), ["older"]);

  drop(held);
  scene.follow(&["deploy", "follow", "--daily"]);
  assert_eq!(scene.started(), ["older", "newest"]);

  // One whose follow-up ran in this window waits for the next.
  let state = FollowState {
    ran: window,
    ..FollowState::default()
  };

  write_follow_state(&scene.dir.path().join("live-oldest"), &state).unwrap();
  scene.follow(&["deploy", "follow", "--daily"]);
  assert_eq!(scene.started(), ["older", "newest"]);
}

// The follow commit goes onto main only over the head it was judged at, with nothing ahead in the merge line.
#[test]
fn a_follow_commit_is_not_pushed_past_a_busy_line_or_a_moved_main() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("testbed-data");
  let (root, head) =
    repository(dir.path(), "sample", ("testbed.toml", "testbed = 0\nname = \"sample\"\n"), 100);
  git(&root, &["config", "user.name", "Test"], 100);
  git(&root, &["config", "user.email", "test@example.com"], 100);

  let repo = Repository::read(&root).unwrap();
  let env = Env::from([("BMO_DATA_DIR".to_owned(), data.to_string_lossy().into_owned())]);
  let push = |head: &str| follow_commit(&repo, head, "Follow\n\nBuilt-From: lib@abc", &env);

  std::fs::create_dir_all(&data).unwrap();
  let line = close_line_of(&data, &root).unwrap();
  let ahead = CloseStand::follow(&[line], &env, Some(false));

  assert_eq!(push(&head), Err(DEPLOY.follow.line_busy.clone()));
  drop(ahead);

  write(&root.join("other.txt"), "moved");
  let moved = commit(&root, 200);

  assert_eq!(push(&head), Err(DEPLOY.follow.moved.clone()));
  assert_eq!(
    git(&root, &["ls-remote", "origin", "main"], 0).split_whitespace().next(),
    Some(moved.as_str())
  );

  let pushed = push(&moved).unwrap();

  assert_eq!(
    git(&root, &["ls-remote", "origin", "main"], 0).split_whitespace().next(),
    Some(pushed.as_str())
  );
}
