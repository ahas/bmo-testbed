//! A repository's deployment taken off the machine (docs/deploy.md, 「Taking a repository off: `deploy
//! remove`」): the live release's removal steps, the unit links into the deploy tree and the tree, planned
//! unless asked, the data root kept.

use std::cell::RefCell;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::own_major;
use bmo_testbed_deploy::deployment::DeployPlaces;
use bmo_testbed_deploy::removal::{Act, RemovalHands, acts, live_declaration, remove};
use bmo_testbed_deploy::run::Ran;

// Hands that record each command and answer it, a step named `fails` failing; nothing reaches the machine's
// service manager.
#[derive(Default)]
struct Recorded {
  ran: RefCell<Vec<(String, PathBuf)>>,
  said: RefCell<Vec<String>>,
}

impl RemovalHands for Recorded {
  fn run(&self, words: &[String], cwd: &Path) -> Ran {
    let line = words.join(" ");
    let ok = !line.contains("fails");

    self.ran.borrow_mut().push((line, cwd.to_path_buf()));
    Ran {
      ok,
      code: Some(if ok { 0 } else { 3 }),
      out: if ok { String::new() } else { "the service did not answer".to_owned() },
    }
  }

  fn say(&self, line: &str) {
    self.said.borrow_mut().push(line.to_owned());
  }
}

// A deploy root under `root` with a live release whose declaration carries a removal step, a failing one and
// a step of another phase; one unit linked into the tree and one linked elsewhere.
fn laid(root: &Path) -> DeployPlaces {
  let deploy_root = root.join("deploy-root");
  let release = deploy_root.join("deploy-releases/abc");
  let units = root.join("units");
  let elsewhere = root.join("elsewhere.service");

  std::fs::create_dir_all(&release).unwrap();
  std::fs::create_dir_all(&units).unwrap();
  std::fs::create_dir_all(root.join("data")).unwrap();
  std::fs::write(
    release.join("testbed.toml"),
    format!(
      "testbed = {}\n[deploy]\nroot = \"x\"\ndata_root = \"y\"\n\n\
       [[deploy.step]]\nid = \"declare\"\ncommand = \"bin/declare\"\nphase = \"after-health\"\n\n\
       [[deploy.step]]\nid = \"withdraw\"\ncommand = \"bin/withdraw\"\nphase = \"removal\"\n\n\
       [[deploy.step]]\nid = \"unregister\"\ncommand = \"bin/fails\"\nphase = \"removal\"\n",
      own_major()
    ),
  )
  .unwrap();
  std::fs::write(release.join("example.service"), "[Service]\n").unwrap();
  std::fs::write(&elsewhere, "[Service]\n").unwrap();
  symlink("deploy-releases/abc", deploy_root.join("deploy")).unwrap();
  symlink(deploy_root.join("deploy/example.service"), units.join("example.service")).unwrap();
  symlink(&elsewhere, units.join("other.service")).unwrap();

  DeployPlaces {
    source: root.join("checkout"),
    deploy_dir: deploy_root.join("deploy"),
    data_root: root.join("data"),
    backup_dir: None,
    unit_dir: units,
    record: deploy_root.join("deployed.json"),
    log: deploy_root.join("deployed.log"),
    progress: deploy_root.join("deploy-progress.json"),
    bot_unit: None,
    deploy_root,
  }
}

#[test]
fn the_plan_names_the_removal_steps_then_the_units_into_the_tree_then_the_tree_and_changes_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let places = laid(dir.path());
  let hands = Recorded::default();
  let live = live_declaration(&places, &hands);
  let planned = acts(&places, live.as_ref());

  assert_eq!(
    planned,
    [
      Act::Step {
        id: "withdraw".to_owned(),
        command: "bin/withdraw".to_owned(),
        cwd: places.deploy_dir.clone(),
      },
      Act::Step {
        id: "unregister".to_owned(),
        command: "bin/fails".to_owned(),
        cwd: places.deploy_dir.clone(),
      },
      Act::Unit {
        name: "example.service".to_owned(),
        link: places.unit_dir.join("example.service"),
      },
      Act::Reload,
      Act::Tree {
        path: places.deploy_root.clone(),
      },
    ]
  );
  assert_eq!(remove(&planned, false, &places, &hands), 0);
  assert!(hands.ran.borrow().is_empty());
  assert!(places.deploy_root.exists());
  assert!(hands.said.borrow().iter().take(5).all(|line| line.starts_with("planned ")));
}

#[test]
fn a_removal_runs_its_steps_from_the_live_release_goes_on_past_a_failed_one_and_keeps_the_data_root() {
  let dir = tempfile::tempdir().unwrap();
  let places = laid(dir.path());
  let hands = Recorded::default();
  let live = live_declaration(&places, &hands);

  assert_eq!(remove(&acts(&places, live.as_ref()), true, &places, &hands), 0);

  let ran: Vec<String> = hands.ran.borrow().iter().map(|(line, _)| line.clone()).collect();

  assert_eq!(
    ran,
    [
      "sh -c bin/withdraw",
      "sh -c bin/fails",
      "systemctl --user disable --now example.service",
      "systemctl --user daemon-reload",
    ]
  );
  assert_eq!(hands.ran.borrow()[0].1, places.deploy_dir);
  assert!(hands.said.borrow().iter().any(|line| line.contains("unregister ended 3")));
  assert!(!places.deploy_root.exists());
  assert!(std::fs::symlink_metadata(places.unit_dir.join("example.service")).is_err());
  assert!(std::fs::symlink_metadata(places.unit_dir.join("other.service")).is_ok());
  assert!(places.data_root.exists());
}

#[test]
fn a_repository_with_no_live_release_runs_no_step_and_says_so() {
  let dir = tempfile::tempdir().unwrap();
  let places = laid(dir.path());
  let hands = Recorded::default();

  std::fs::remove_file(&places.deploy_dir).unwrap();

  let live = live_declaration(&places, &hands);

  assert!(live.is_none());
  assert!(hands.said.borrow()[0].starts_with("no live release at "));
  assert!(!acts(&places, None).iter().any(|act| matches!(act, Act::Step { .. })));
}
