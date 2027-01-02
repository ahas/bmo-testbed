//! A release's sources (docs/deploy.md, 「Following a source」): what of them a build read, and the verdict on
//! whether the service is to be built again.

use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::deployment::DeployPlaces;
use bmo_testbed_deploy::expansion::{CommittedTree, LaidTree};
use bmo_testbed_deploy::release::release_dir;
use bmo_testbed_deploy::sources::{
  Built, BuiltSource, Class, FollowState, Heads, Judgement, Verdict, daily_window, judge, relocated,
  sources_read, write_built, write_follow_state,
};
use chrono::{TimeZone, Utc};

use crate::stand::must;

fn write(at: &Path, text: &str) {
  std::fs::create_dir_all(at.parent().unwrap()).unwrap();
  std::fs::write(at, text).unwrap();
}

// A repository under `dir` with a remote, holding the files given; its root and head.
fn repository(dir: &Path, name: &str, files: &[(&str, &str)]) -> (PathBuf, String) {
  let origin = dir.join(format!("{name}.git"));
  let root = dir.join(name);

  must(&["init", "--quiet", "--bare", "-b", "main", &origin.to_string_lossy()], dir);
  must(&["clone", "--quiet", &origin.to_string_lossy(), &root.to_string_lossy()], dir);

  for (path, text) in files {
    write(&root.join(path), text);
  }

  let head = commit(&root, "first");

  (std::fs::canonicalize(root).unwrap(), head)
}

fn commit(root: &Path, message: &str) -> String {
  must(&["add", "."], root);
  must(&["commit", "--quiet", "--allow-empty", "-m", message], root);
  must(&["push", "--quiet", "origin", "HEAD:main"], root);
  must(&["rev-parse", "HEAD"], root)
}

fn declaration(dir: &Path, name: &str) -> String {
  format!(
    "testbed = 0\nname = \"{name}\"\n\n[deploy]\nroot = \"{0}/live-{name}\"\ndata_root = \"{0}/data\"\n",
    dir.display()
  )
}

fn record(dir: &Path, name: &str, commit: &str) {
  write(
    &dir.join(format!("live-{name}/deployed.json")),
    &format!(r#"{{"commit":"{commit}","subject":"s","at":"2026-01-01T00:00:00Z","backup":""}}"#),
  );
}

// A service live at its head, its release built from `lib`'s first commit reading `src/` and its manifests.
struct Scene {
  dir: tempfile::TempDir,
  service: PathBuf,
  live: String,
  library: PathBuf,
  built: String,
}

impl Scene {
  fn new() -> Self {
    let dir = tempfile::tempdir().unwrap();
    let (library, built) = repository(
      dir.path(),
      "lib",
      &[("src/lib.rs", "one"), ("Cargo.toml", "[package]"), ("README", "r")],
    );
    let declared = declaration(dir.path(), "service");
    let (service, live) = repository(dir.path(), "service", &[("testbed.toml", declared.as_str())]);
    let scene = Self {
      dir,
      service,
      live,
      library,
      built,
    };

    record(scene.dir.path(), "service", &scene.live);

    let release = release_dir(&scene.places().deploy_dir, &scene.live);

    std::fs::create_dir_all(release.join("bin")).unwrap();
    write_built(
      &release,
      &Built {
        machine: None,
        sources: vec![BuiltSource {
          name: "lib".to_owned(),
          path: PathBuf::from("../lib"),
          commit: scene.built.clone(),
          same: None,
          files: vec!["Cargo.toml".to_owned(), "src".to_owned()],
        }],
      },
    )
    .unwrap();

    scene
  }

  fn env(&self) -> Env {
    let home = self.dir.path().to_string_lossy().into_owned();

    Env::from([("HOME".to_owned(), home)])
  }

  fn places(&self) -> DeployPlaces {
    DeployPlaces::of(&Repository::read(&self.service).unwrap(), &self.env()).unwrap()
  }

  // The library changing one of its files.
  fn change(&self, file: &str) -> String {
    write(
      &self.library.join(file),
      &format!("changed {file} {}", must(&["rev-parse", "HEAD"], &self.library)),
    );
    commit(&self.library, file)
  }

  // The library as a deployed repository with the commit given live.
  fn deployed(&self, live: &str) {
    write(&self.library.join("testbed.toml"), &declaration(self.dir.path(), "lib"));
    commit(&self.library, "declared");
    record(self.dir.path(), "lib", live);
  }

  fn judged(&self) -> Judgement {
    let repo = Repository::read(&self.service).unwrap();

    judge(&repo, &self.places(), &self.env(), None, &mut Heads::new()).unwrap().unwrap()
  }
}

#[test]
fn a_change_to_a_file_the_build_did_not_read_leaves_nothing_waiting() {
  let scene = Scene::new();

  assert_eq!(scene.judged().verdict, Verdict::Nothing);
  scene.change("README");
  assert_eq!(scene.judged().verdict, Verdict::Nothing);
}

#[test]
fn a_library_change_waits_for_the_daily_run_while_a_live_deployed_source_goes_out_hourly() {
  let scene = Scene::new();
  let head = scene.change("src/lib.rs");

  assert_eq!(scene.judged().verdict, Verdict::Due(Class::Daily));

  scene.deployed(&head);
  assert_eq!(scene.judged().verdict, Verdict::Due(Class::Hourly));
}

#[test]
fn a_deployed_source_not_yet_live_is_waited_for() {
  let scene = Scene::new();

  scene.deployed(&scene.built.clone());
  scene.change("src/lib.rs");

  assert_eq!(scene.judged().verdict, Verdict::WaitsSource(vec!["lib".to_owned()]));
}

#[test]
fn own_changes_not_live_wait_for_an_ordinary_deployment() {
  let scene = Scene::new();

  scene.change("src/lib.rs");
  write(&scene.service.join("main.rs"), "own");
  commit(&scene.service, "own");

  assert_eq!(scene.judged().verdict, Verdict::Ordinary);
}

#[test]
fn a_failed_follow_up_stops_until_a_file_read_changes_again() {
  let scene = Scene::new();
  let head = scene.change("src/lib.rs");
  let places = scene.places();
  let state = FollowState {
    failed: [("lib".to_owned(), head)].into(),
    ran: 0,
    ..FollowState::default()
  };

  write_follow_state(&places.deploy_root, &state).unwrap();
  assert_eq!(scene.judged().verdict, Verdict::Stopped);

  scene.change("README");
  assert_eq!(scene.judged().verdict, Verdict::Stopped);

  scene.change("src/lib.rs");
  assert_eq!(scene.judged().verdict, Verdict::Due(Class::Daily));
}

#[test]
fn the_daily_window_opens_at_its_time_and_closes_after_its_hours() {
  let at = |hour, minute| Utc.with_ymd_and_hms(2026, 3, 2, hour, minute, 0).unwrap();

  assert_eq!(daily_window("00:30", &at(0, 29)), None);
  assert_eq!(daily_window("00:30", &at(4, 29)), Some(at(0, 30).timestamp_millis()));
  assert_eq!(daily_window("00:30", &at(4, 30)), None);
}

// The dep-info names files through the links beside the build tree, a space inside a path escaped.
#[test]
fn a_build_reads_its_dep_info_into_each_sources_files_and_the_manifests_above_them() {
  let dir = tempfile::tempdir().unwrap();
  let store = dir.path().join("store");
  let tree = LaidTree {
    repository: dir.path().join("lib"),
    commit: "c".to_owned(),
  };
  let worktree = CommittedTree {
    repository: tree.repository.clone(),
    head: tree.commit.clone(),
    inside: PathBuf::new(),
  }
  .worktree(&store);
  let linked = dir.path().join("beside lib");
  let built = dir.path().join("built");

  write(&worktree.join("crate/src/lib.rs"), "");
  write(&worktree.join("crate/words.json"), "");
  std::os::unix::fs::symlink(&worktree, &linked).unwrap();

  let escaped = linked.to_string_lossy().replace(' ', "\\ ");
  let dep_info = format!("/b/app: {escaped}/crate/src/lib.rs {escaped}/crate/words.json\n");

  write(&built.join("app.d"), &dep_info);

  let read = sources_read(
    &dir.path().join("service"),
    &store,
    std::slice::from_ref(&tree),
    &built,
    &["app".to_owned()],
  );

  assert_eq!(read[0].path, PathBuf::from("../lib"));
  assert_eq!(
    read[0].files,
    [
      "Cargo.toml",
      "crate/Cargo.toml",
      "crate/src/Cargo.toml",
      "crate/src/lib.rs",
      "crate/words.json"
    ]
  );

  let unread = sources_read(&dir.path().join("service"), &store, &[tree], &built, &["other".to_owned()]);

  assert_eq!(unread[0].files, [""]);
}

#[test]
fn a_dep_info_from_another_machine_is_named_from_this_one() {
  let moved = relocated(
    "/far/bench/target/app: /far/bench/src/main.rs /far/base/a\\ b.rs\n",
    Path::new("/far/bench"),
    Path::new("/here/tree"),
  );

  assert_eq!(moved, "/far/bench/target/app: /here/tree/src/main.rs /here/base/a\\ b.rs\n");
}
