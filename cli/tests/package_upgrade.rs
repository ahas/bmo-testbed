//! The package's `bmo upgrade` (docs/artifacts.md, 「The package」), run from a copy of the script whose package
//! folder is the test's own, holding the real testbed, over a local folder as the channel: a fetched testbed runs
//! only once that testbed has checked its artifact.

use std::path::Path;
use std::process::Command;

use bmo_testbed_core::policy::artifacts::ARTIFACTS;
use sha2::{Digest, Sha256};

use crate::stand::{Ran, install, ran};

// A channel holding a testbed artifact whose binary leaves a mark when it runs, its manifest unsigned.
fn channel(root: &Path) {
  let [channel, release] = ["channel", "release"].map(|name| root.join(name));

  std::fs::create_dir_all(&channel).unwrap();
  std::fs::create_dir_all(release.join("bin")).unwrap();
  install("#!/bin/sh\ntouch \"$HOME/fetched-ran\"\n", &release.join("bin/bmo-testbed"));

  let archive = channel.join("testbed.tar.zst");
  let packed = Command::new("tar")
    .args(["--zstd", "-cf"])
    .arg(&archive)
    .arg("-C")
    .arg(&release)
    .arg(".")
    .status()
    .unwrap();

  assert!(packed.success());

  let manifest = serde_json::json!({
    "file": "testbed.tar.zst",
    "commit": "0123456789abcdef0123456789abcdef01234567",
    "sha256": format!("{:x}", Sha256::digest(std::fs::read(&archive).unwrap())),
    "glibc": "2.17",
  });

  std::fs::write(channel.join("bmo-testbed.json"), manifest.to_string()).unwrap();
}

// The script's `upgrade` over that channel, the testbed standing for the account a stand-in.
fn upgraded(root: &Path, allow_unsigned: bool) -> Ran {
  let [package, data, bin] = ["package", "data", ".local/bin"].map(|name| root.join(name));

  for folder in [&package, &data.join("install"), &bin] {
    std::fs::create_dir_all(folder).unwrap();
  }

  channel(root);
  std::fs::write(data.join("install/channel"), root.join("channel").to_string_lossy().as_bytes()).unwrap();
  std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_bmo-testbed"), package.join("bmo-testbed")).unwrap();
  install("#!/bin/sh\nexit 0\n", &bin.join("bmo-testbed"));

  let script =
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/bmo")).unwrap();
  let copy = root.join("bmo");

  std::fs::write(&copy, script.replace("/usr/lib/bmo", &package.to_string_lossy())).unwrap();

  let mut command = Command::new("sh");

  command
    .arg(&copy)
    .arg("upgrade")
    .env("HOME", root)
    .env("BMO_DATA_DIR", &data)
    .env_remove(&ARTIFACTS.signing.allow_unsigned);

  if allow_unsigned {
    command.env(&ARTIFACTS.signing.allow_unsigned, "1");
  }

  command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
  ran(&mut command)
}

#[test]
fn a_fetched_testbed_the_check_refuses_never_runs() {
  let dir = tempfile::tempdir().unwrap();
  let done = upgraded(dir.path(), false);

  assert_eq!(done.code, 0, "{}{}", done.out, done.err);
  assert!(done.err.contains("sudo apt install bmo"), "{}", done.err);
  assert!(!dir.path().join("fetched-ran").exists());
}

#[test]
fn a_fetched_testbed_the_check_passes_runs() {
  let dir = tempfile::tempdir().unwrap();
  let done = upgraded(dir.path(), true);

  assert_eq!(done.code, 0, "{}{}", done.out, done.err);
  assert!(dir.path().join("fetched-ran").exists(), "{}{}", done.out, done.err);
}
