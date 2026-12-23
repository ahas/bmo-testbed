//! The nightly publishing's report of what it could not pack (docs/boundary.md, 「Events」) and its day mark
//! (docs/artifacts.md, 「The channel」). The real
//! `packaging/nightly.sh` runs over a set of the test's own, with the testbed stood in for.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use crate::publish::program;
use crate::stand::must;

const TESTBED: &str = r#"#!/bin/sh
case "$1 $(basename "$PWD")" in
  "passed gated") exit 1 ;;
  "pack "*) echo "no lock"; exit 1 ;;
esac
"#;

// A checkout of the set that declares an artifact, its `origin` a repository holding its `main`.
fn member(root: &Path, name: &str) {
  let origin = root.join(format!("{name}.git"));
  let checkout = root.join("set").join(name);
  fs::create_dir_all(&checkout).unwrap();
  must(&["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()], root);
  must(&["init", "-q", "-b", "main"], &checkout);
  fs::write(checkout.join("testbed.toml"), "testbed = 0\n\n[artifact]\nkeep = [\"bin\"]\n").unwrap();
  must(&["add", "."], &checkout);
  must(&["commit", "-qm", "start"], &checkout);
  must(&["remote", "add", "origin", origin.to_str().unwrap()], &checkout);
  must(&["push", "-q", "origin", "main"], &checkout);
}

// The set, the host and the data root the script runs over, its events kept in `events` and `payload`.
fn stand(root: &Path) {
  let mut presets = String::new();

  for name in ["first", "gated", "second"] {
    member(root, name);
    presets.push_str(&format!("[[repository]]\nname = \"{name}\"\nfolder = \"{name}\"\n"));
  }

  fs::write(root.join("set/presets.toml"), presets).unwrap();

  for folder in ["bin", "host", "data/env/pkg-gnupg"] {
    fs::create_dir_all(root.join(folder)).unwrap();
  }

  program(&root.join("bin/bmo-testbed"), TESTBED);
  fs::write(root.join("data/env/artifact-signing.key"), "key").unwrap();
  // The hook stands in the machine's environment file, quoted as the service manager takes a value.
  let (events, payload) = (root.join("events"), root.join("payload"));
  fs::write(
    root.join("data/env/testbed.env"),
    format!(
      "BMO_TESTBED_EVENT_HOOK=\"f() {{ echo $1 >> {}; cat > {}; }}; f\"\n",
      events.display(),
      payload.display()
    ),
  )
  .unwrap();
}

fn publish(root: &Path) -> Output {
  Command::new("sh")
    .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/nightly.sh"))
    .env("PATH", format!("{}:{}", root.join("bin").display(), std::env::var("PATH").unwrap()))
    .env("BMO_DATA_DIR", root.join("data"))
    .env("BMO_TESTBED_SET", root.join("set"))
    .env("BMO_PACKAGE_HOST_DIR", root.join("host"))
    .env("BMO_PACKAGE_GPG_KEY", "key")
    .env("BMO_PACKAGE_MAINTAINER", "tester <tester@example.com>")
    .env_remove("BMO_TESTBED_SET_WITH")
    .env_remove("BMO_TESTBED_EVENT_HOOK")
    .output()
    .unwrap()
}

#[test]
fn the_repositories_left_unpacked_are_told_in_one_event() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  stand(root);
  let (events, payload) = (root.join("events"), root.join("payload"));

  let ran = publish(root);
  let said = String::from_utf8_lossy(&ran.stderr);

  assert_eq!(fs::read_to_string(&events).unwrap_or_default(), "nightly-packs-failed\n", "{said}");
  let told: serde_json::Value = serde_json::from_str(&fs::read_to_string(&payload).unwrap()).unwrap();
  let failed: Vec<&str> = told["detail"]["failed"]
    .as_array()
    .unwrap()
    .iter()
    .map(|one| one["repository"].as_str().unwrap())
    .collect();
  assert_eq!(failed, ["first", "second"], "{told}");
}

#[test]
fn a_channel_already_laid_today_is_not_laid_again() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  stand(root);
  let today = Command::new("date").arg("+%Y%m%d").env("TZ", "Asia/Seoul").output().unwrap();
  fs::create_dir_all(root.join("data/testbed")).unwrap();

  fs::write(root.join("data/testbed/nightly-laid"), today.stdout).unwrap();
  let ran = publish(root);
  assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
  assert!(!root.join("data/testbed/nightly-publish").exists());
  assert!(!root.join("events").exists());

  // A mark of an earlier day holds nothing back: every pack is tried, and its failures told.
  fs::write(root.join("data/testbed/nightly-laid"), "20000101\n").unwrap();
  let ran = publish(root);
  assert!(root.join("events").exists(), "{}", String::from_utf8_lossy(&ran.stderr));
}
