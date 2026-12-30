//! `deploy --artifact` over the real verb (docs/artifacts.md, 「A deployment from an artifact」): a settings file
//! the release newly declares is written before its env link is laid, and the release goes live. The `systemctl`
//! first on the path stands in for the service manager. And `--verify` over one signed by a key the policy does
//! not name.

use base64::Engine as _;
use bmo_testbed_core::policy::artifacts::ARTIFACTS;
use ed25519_dalek::{Signer as _, SigningKey};
use sha2::{Digest, Sha256};

use crate::stand::{install, ran, testbed};

#[test]
fn an_artifact_s_new_settings_file_is_written_and_linked_and_the_release_goes_live() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let [release, data, bin] = ["release", "data", "bin"].map(|name| root.join(name));

  for folder in [&release, &data, &bin] {
    std::fs::create_dir_all(folder).unwrap();
  }

  std::fs::write(
    release.join("testbed.toml"),
    format!(
      "testbed = 0\nname = \"sample\"\n\n[deploy]\nroot = \"{}\"\ndata_root = \"{}\"\n\n\
       [[deploy.env_links]]\nlink = \"linked.env\"\ntarget = \"env/sample.env\"\n",
      root.join("live").display(),
      data.display(),
    ),
  )
  .unwrap();
  std::fs::write(
    release.join("install.toml"),
    "install = 1\n\n[[settings]]\nfile = \"env/sample.env\"\ntext = \"ROOT={{data_root}}\\n\"\n",
  )
  .unwrap();
  install("#!/bin/sh\nexit 0\n", &bin.join("systemctl"));

  let archive = root.join("sample.tar.zst");
  let packed = std::process::Command::new("tar")
    .args(["--zstd", "-cf"])
    .arg(&archive)
    .arg("-C")
    .arg(&release)
    .arg(".")
    .status()
    .unwrap();

  assert!(packed.success());

  let manifest = serde_json::json!({
    "name": "sample",
    "version": "1.0.0",
    "commit": "0123456789abcdef0123456789abcdef01234567",
    "sha256": format!("{:x}", Sha256::digest(std::fs::read(&archive).unwrap())),
    "signature": "",
    "glibc": "2.17",
  });

  std::fs::write(root.join("sample.json"), manifest.to_string()).unwrap();

  let mut command = testbed(root, &data, &["deploy", "--artifact", &archive.to_string_lossy()]);

  command
    .env("HOME", root)
    .env("XDG_CONFIG_HOME", root.join("config"))
    .env("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default()))
    .env(&ARTIFACTS.signing.allow_unsigned, "1");

  let done = ran(&mut command);

  assert_eq!(done.code, 0, "{}{}", done.out, done.err);
  assert_eq!(
    std::fs::read_to_string(root.join("live/deploy/linked.env")).unwrap(),
    format!("ROOT={}\n", data.display())
  );
}

#[test]
fn verifying_an_artifact_signed_by_another_key_refuses_it_and_lays_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let data = root.join("data");
  let archive = root.join("sample.tar.zst");

  std::fs::create_dir_all(&data).unwrap();
  std::fs::write(&archive, "a release").unwrap();

  let digest = Sha256::digest(std::fs::read(&archive).unwrap());
  let signature = SigningKey::from_bytes(&[3; 32]).sign(&digest);
  let manifest = serde_json::json!({
    "name": "sample",
    "sha256": format!("{digest:x}"),
    "signature": base64::engine::general_purpose::STANDARD.encode(signature.to_bytes()),
    "glibc": "2.17",
  });

  std::fs::write(root.join("sample.json"), manifest.to_string()).unwrap();

  let mut command = testbed(root, &data, &["deploy", "--artifact", &archive.to_string_lossy(), "--verify"]);

  command.env("HOME", root).env_remove(&ARTIFACTS.signing.allow_unsigned);

  let done = ran(&mut command);
  let mut left: Vec<_> = std::fs::read_dir(root).unwrap().map(|entry| entry.unwrap().file_name()).collect();

  left.sort();
  assert_eq!(done.code, 2, "{}{}", done.out, done.err);
  assert_eq!(left, ["data", "sample.json", "sample.tar.zst"]);
  assert_eq!(std::fs::read_dir(&data).unwrap().count(), 0);
}
