//! `deploy --artifact` over the real verb (docs/artifacts.md, 「A deployment from an artifact」): a settings file
//! the release newly declares is written before its env link is laid, and the release goes live. The `systemctl`
//! first on the path stands in for the service manager.

use bmo_testbed_core::policy::artifacts::ARTIFACTS;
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
