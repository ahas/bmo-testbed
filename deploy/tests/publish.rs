//! A channel's publishing (docs/artifacts.md, 「The channel」): which old nightly builds and `bmo` packages it
//! removes, and what its APT index lists. The real `packaging/publish.sh` runs over a package host of the test's own, with `gpg`,
//! `apt-ftparchive` and `dpkg` stood in for, so it runs on a machine without the Debian tools.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, SystemTime};

use crate::stand::names_in;

const APT: &str = r#"#!/bin/sh
[ "$1" = packages ] || exit 0
for deb in "$2"/*.deb; do [ ! -e "$deb" ] || echo "Filename: $deb"; done
"#;

const GPG: &str = r#"#!/bin/sh
[ -z "${GPG_FAILS:-}" ] || exit 2
while [ $# -gt 0 ]; do
  [ "$1" != -o ] || : > "$2"
  shift
done
"#;

/// `dpkg --compare-versions <one> <gt|lt> <other>`, ordered by `sort -V`, which agrees on the versions used here.
const DPKG: &str = r#"#!/bin/sh
[ "$2" != "$4" ] || exit 1
first="$(printf '%s\n' "$2" "$4" | sort -V | head -n 1)"
case "$3" in gt) [ "$first" = "$4" ] ;; lt) [ "$first" = "$2" ] ;; *) exit 2 ;; esac
"#;

struct Host {
  root: tempfile::TempDir,
}

/// A program written by a child of its own, so no process another test forks holds it open for writing.
pub fn program(at: &Path, script: &str) {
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
    program(&root.path().join("bin/dpkg"), DPKG);
    fs::write(root.path().join("presets.toml"), "[[repository]]\nname = \"app\"\n").unwrap();
    Self { root }
  }

  fn units(&self, channel: &str) -> PathBuf {
    self.root.path().join("host/units").join(channel)
  }

  /// A build the channel already holds, laid there this many days ago.
  fn held(&self, channel: &str, name: &str, version: &str, days: u64) {
    let units = self.units(channel);
    build(&units, name, version);
    for suffix in ["tar.zst", "json"] {
      age(&units.join(format!("{name}-{version}-x86_64.{suffix}")), days);
    }
  }

  fn pool(&self) -> PathBuf {
    self.root.path().join("host/apt/pool/main")
  }

  /// A `bmo` package the pool already holds, laid there this many days ago.
  fn packaged(&self, version: &str, days: u64) {
    fs::create_dir_all(self.pool()).unwrap();
    let file = self.pool().join(format!("bmo_{version}_amd64.deb"));
    fs::write(&file, "package").unwrap();
    age(&file, days);
  }

  /// The files the channel's APT index lists, in name order.
  fn listed(&self, channel: &str) -> Vec<String> {
    let index = self.root.path().join(format!("host/apt/dists/{channel}/main/binary-amd64/Packages"));
    let mut files: Vec<String> = fs::read_to_string(index)
      .unwrap()
      .lines()
      .filter_map(|line| line.strip_prefix("Filename: pool/main/").map(str::to_owned))
      .collect();
    files.sort();
    files
  }

  /// The channel's `<name>.json`, naming the build of this version.
  fn point(&self, channel: &str, name: &str, version: &str) {
    let units = self.units(channel);
    let manifest = units.join(format!("{name}-{version}-x86_64.json"));
    fs::copy(manifest, units.join(format!("{name}.json"))).unwrap();
  }

  /// Publishes what stands under `artifacts/` and the `bmo` package of this version.
  fn publish(&self, channel: &str, package: &str, gpg_fails: bool) -> Output {
    let root = self.root.path();
    let deb = format!("bmo_{package}_amd64.deb");
    fs::write(root.join(&deb), "package").unwrap();
    let path = format!("{}:{}", root.join("bin").display(), std::env::var("PATH").unwrap());
    Command::new("sh")
      .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/publish.sh"))
      .arg(channel)
      .args(["artifacts", "presets.toml", &deb, "host", "gnupg"].map(|at| root.join(at)))
      .arg("key")
      .env("PATH", path)
      .env("GPG_FAILS", if gpg_fails { "1" } else { "" })
      .output()
      .unwrap()
  }
}

fn age(file: &Path, days: u64) {
  let laid = SystemTime::now() - Duration::from_secs(days * 86_400);
  fs::File::options().write(true).open(file).unwrap().set_modified(laid).unwrap();
}

/// The package file of each version named, in name order.
fn debs(versions: &[&str]) -> Vec<String> {
  let mut files: Vec<String> = versions.iter().map(|version| format!("bmo_{version}_amd64.deb")).collect();
  files.sort();
  files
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
  host.packaged("1.0.0-0.nightly.20200101", 30);
  host.packaged("1.0.0-0.nightly.20200102", 29);
  host.packaged("1.0.0-0.nightly.20200103", 6);
  host.packaged("1.0.0-0.nightly.20200104", 9);
  host.packaged("0.9.0", 30);
  host.packaged("0.9.0-beta.1", 30);

  let ran = host.publish("nightly", "1.0.0-0.nightly.20200201", false);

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
  // `20200104` is what apt took until this publishing.
  let left = debs(&[
    "0.9.0",
    "0.9.0-beta.1",
    "1.0.0-0.nightly.20200103",
    "1.0.0-0.nightly.20200104",
    "1.0.0-0.nightly.20200201",
  ]);
  assert_eq!(names_in(&host.pool()), left);
  assert_eq!(host.listed("nightly"), left);
}

#[test]
fn the_highest_package_stays_however_old() {
  let host = Host::new();
  host.packaged("1.10.0-0.nightly.20200101", 30);

  let ran = host.publish("nightly", "1.9.0-0.nightly.20200201", false);

  assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
  let left = debs(&["1.10.0-0.nightly.20200101", "1.9.0-0.nightly.20200201"]);
  assert_eq!(names_in(&host.pool()), left);
  assert_eq!(host.listed("nightly"), left);
}

#[test]
fn a_publishing_that_fails_removes_nothing() {
  let host = Host::new();
  host.held("nightly", "gone", "1.0.0-0.nightly.20200101", 30);
  host.packaged("1.0.0-0.nightly.20200101", 30);
  host.packaged("1.0.0-0.nightly.20200102", 30);

  let ran = host.publish("nightly", "1.0.0-0.nightly.20200201", true);

  assert!(!ran.status.success());
  assert_eq!(files_in(&host.units("nightly")), files(&["gone-1.0.0-0.nightly.20200101"]));
  assert!(host.pool().join("bmo_1.0.0-0.nightly.20200101_amd64.deb").exists());
}

#[test]
fn a_stable_publishing_removes_nothing_and_lists_no_nightly() {
  let host = Host::new();
  for channel in ["stable", "nightly"] {
    host.held(channel, "gone", "1.0.0-0.nightly.20200101", 30);
  }

  host.packaged("1.0.0-0.nightly.20200101", 30);
  host.packaged("1.0.0-0.nightly.20200102", 30);

  let ran = host.publish("stable", "1.0.0", false);

  assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
  for channel in ["stable", "nightly"] {
    assert_eq!(files_in(&host.units(channel)), files(&["gone-1.0.0-0.nightly.20200101"]));
  }
  assert_eq!(
    names_in(&host.pool()),
    debs(&["1.0.0", "1.0.0-0.nightly.20200101", "1.0.0-0.nightly.20200102"])
  );
  assert_eq!(host.listed("stable"), debs(&["1.0.0"]));
}
