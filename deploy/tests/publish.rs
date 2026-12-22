//! A channel's publishing (docs/artifacts.md, 「The channel」): which of the channel's old nightly builds it
//! removes. The real `packaging/publish.sh` runs over a package host of the test's own, with `gpg` and
//! `apt-ftparchive` stood in for.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, SystemTime};

use crate::stand::names_in;

const APT: &str = r#"#!/bin/sh
[ "$1" = packages ] || exit 0
for deb in "$2"/*.deb; do echo "Filename: $deb"; done
"#;

const GPG: &str = r#"#!/bin/sh
[ -z "${GPG_FAILS:-}" ] || exit 2
while [ $# -gt 0 ]; do
  [ "$1" != -o ] || : > "$2"
  shift
done
"#;

struct Host {
  root: tempfile::TempDir,
}

/// A program written by a child of its own, so no process another test forks holds it open for writing.
fn program(at: &Path, script: &str) {
  let mut child = Command::new("sh")
    .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
    .arg(at)
    .stdin(Stdio::piped())
    .spawn()
    .unwrap();
  child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
  assert!(child.wait().unwrap().success());
}

/// A build of `name` at `version` in `folder`, its archive and manifest.
fn build(folder: &Path, name: &str, version: &str) {
  let stem = format!("{name}-{version}-x86_64");
  fs::write(folder.join(format!("{stem}.tar.zst")), "archive").unwrap();
  let manifest = serde_json::json!({ "name": name, "file": format!("{stem}.tar.zst") });
  fs::write(folder.join(format!("{stem}.json")), manifest.to_string()).unwrap();
}

impl Host {
  fn new() -> Self {
    let root = tempfile::tempdir().unwrap();
    for folder in ["bin", "artifacts", "gnupg", "host/units/nightly", "host/units/stable"] {
      fs::create_dir_all(root.path().join(folder)).unwrap();
    }
    program(&root.path().join("bin/apt-ftparchive"), APT);
    program(&root.path().join("bin/gpg"), GPG);
    fs::write(root.path().join("presets.toml"), "[[repository]]\nname = \"app\"\n").unwrap();
    fs::write(root.path().join("bmo_1_amd64.deb"), "package").unwrap();
    Self { root }
  }

  fn units(&self, channel: &str) -> PathBuf {
    self.root.path().join("host/units").join(channel)
  }

  /// A build the channel already holds, laid there this many days ago.
  fn held(&self, channel: &str, name: &str, version: &str, days: u64) {
    let units = self.units(channel);
    build(&units, name, version);
    let laid = SystemTime::now() - Duration::from_secs(days * 86_400);
    for suffix in ["tar.zst", "json"] {
      let file = units.join(format!("{name}-{version}-x86_64.{suffix}"));
      fs::File::options().write(true).open(file).unwrap().set_modified(laid).unwrap();
    }
  }

  /// The channel's `<name>.json`, naming the build of this version.
  fn point(&self, channel: &str, name: &str, version: &str) {
    let units = self.units(channel);
    let manifest = units.join(format!("{name}-{version}-x86_64.json"));
    fs::copy(manifest, units.join(format!("{name}.json"))).unwrap();
  }

  fn publish(&self, channel: &str, gpg_fails: bool) -> Output {
    let root = self.root.path();
    let path = format!("{}:{}", root.join("bin").display(), std::env::var("PATH").unwrap());
    Command::new("sh")
      .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/publish.sh"))
      .arg(channel)
      .args(["artifacts", "presets.toml", "bmo_1_amd64.deb", "host", "gnupg"].map(|at| root.join(at)))
      .arg("key")
      .env("PATH", path)
      .env("GPG_FAILS", if gpg_fails { "1" } else { "" })
      .output()
      .unwrap()
  }
}

/// The two files of each build named, in name order.
fn files(stems: &[&str]) -> Vec<String> {
  let mut files: Vec<String> = stems
    .iter()
    .flat_map(|stem| [format!("{stem}-x86_64.json"), format!("{stem}-x86_64.tar.zst")])
    .collect();
  files.sort();
  files
}

fn files_in(folder: &Path) -> Vec<String> {
  let mut files: Vec<String> =
    names_in(folder).into_iter().filter(|name| name.contains("-x86_64.")).collect();
  files.sort();
  files
}

#[test]
fn a_nightly_publishing_removes_the_old_nightlies_nothing_fetches() {
  let host = Host::new();
  // `app`'s pointer moves from the second to the build published now.
  host.held("nightly", "app", "1.0.0-0.nightly.20200101", 30);
  host.held("nightly", "app", "1.0.0-0.nightly.20200102", 29);
  host.point("nightly", "app", "1.0.0-0.nightly.20200102");
  host.held("nightly", "quiet", "1.0.0-0.nightly.20200101", 30);
  host.point("nightly", "quiet", "1.0.0-0.nightly.20200101");
  host.held("nightly", "gone", "1.0.0-0.nightly.20200101", 8);
  host.held("nightly", "fresh", "1.0.0-0.nightly.20200101", 6);
  host.held("nightly", "released", "1.0.0", 30);
  host.held("nightly", "tried", "1.1.0-beta.1", 30);
  build(&host.root.path().join("artifacts"), "app", "1.0.0-0.nightly.20200201");

  let ran = host.publish("nightly", false);

  assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
  assert_eq!(
    files_in(&host.units("nightly")),
    files(&[
      "app-1.0.0-0.nightly.20200102",
      "app-1.0.0-0.nightly.20200201",
      "fresh-1.0.0-0.nightly.20200101",
      "quiet-1.0.0-0.nightly.20200101",
      "released-1.0.0",
      "tried-1.1.0-beta.1",
    ])
  );
}

#[test]
fn a_publishing_that_fails_removes_nothing() {
  let host = Host::new();
  host.held("nightly", "gone", "1.0.0-0.nightly.20200101", 30);

  let ran = host.publish("nightly", true);

  assert!(!ran.status.success());
  assert_eq!(files_in(&host.units("nightly")), files(&["gone-1.0.0-0.nightly.20200101"]));
}

#[test]
fn a_stable_publishing_removes_nothing() {
  let host = Host::new();
  for channel in ["stable", "nightly"] {
    host.held(channel, "gone", "1.0.0-0.nightly.20200101", 30);
  }

  let ran = host.publish("stable", false);

  assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
  for channel in ["stable", "nightly"] {
    assert_eq!(files_in(&host.units(channel)), files(&["gone-1.0.0-0.nightly.20200101"]));
  }
}
