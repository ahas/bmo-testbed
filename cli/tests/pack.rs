//! The `pack` verb as a caller runs it (docs/artifacts.md, 「The floor」). The `cargo` first on the path stands in
//! for the cross build alone: it asks the real Cargo whether the lock holds as it stands and lays the binary.

use std::path::Path;

use crate::stand::{checkout, git, install, ran, testbed};

const CARGO: &str = r#"#!/bin/sh
[ "$1" = zigbuild ] || exec "$REAL_CARGO" "$@"
"$REAL_CARGO" metadata --locked --offline --format-version 1 > /dev/null || exit 101
while [ $# -gt 0 ]; do
  [ "$1" != --target-dir ] || out="$2"
  [ "$1" != --profile ] || profile="$2"
  shift
done
mkdir -p "$out/x86_64-unknown-linux-gnu/$profile"
echo built > "$out/x86_64-unknown-linux-gnu/$profile/app"
"#;

fn laid(root: &Path, files: &[(&str, &str)]) {
  for (path, text) in files {
    std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    std::fs::write(root.join(path), text).unwrap();
  }
}

fn manifest(name: &str, version: &str, more: &str) -> String {
  format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2021\"\n{more}")
}

// A sibling that has moved its version and taken a dependency the checkout's committed lock does not name.
#[test]
fn a_pack_builds_where_a_sibling_moved_past_the_lock() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let app = root.join("app");

  laid(
    root,
    &[
      (
        "dep/Cargo.toml",
        &manifest("dep", "0.2.0", "\n[dependencies]\nextra = { path = \"../extra\" }\n"),
      ),
      ("dep/src/lib.rs", ""),
      ("extra/Cargo.toml", &manifest("extra", "0.1.0", "")),
      ("extra/src/lib.rs", ""),
    ],
  );
  checkout(&app, "testbed = 0\n\n[artifact]\nkeep = [\"bin\"]\n");
  laid(
    &app,
    &[
      (
        "Cargo.toml",
        &manifest("app", "0.1.0", "\n[dependencies]\ndep = { path = \"../dep\" }\n\n[workspace]\n"),
      ),
      (
        "Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = [\n \"dep\",\n]\n\n\
         [[package]]\nname = \"dep\"\nversion = \"0.1.0\"\n",
      ),
      ("src/main.rs", "fn main() {}\n"),
      ("bmo-extension.toml", ""),
      ("relations.toml", ""),
    ],
  );
  git(&app, &["add", "-A"]);
  git(&app, &["commit", "-qm", "crate"]);

  let stand = root.join("stand");

  std::fs::create_dir_all(&stand).unwrap();
  install(CARGO, &stand.join("cargo"));

  let path = format!("{}:{}", stand.display(), std::env::var("PATH").unwrap());
  let out = root.join("out");
  let mut command = testbed(&app, &root.join("data"), &["pack", "--out", out.to_str().unwrap()]);

  command
    .env("PATH", path)
    .env("REAL_CARGO", env!("CARGO"))
    .env("BMO_CARGO_TARGET_DIR", root.join("cargo-target"));

  let done = ran(&mut command);

  assert_eq!(done.code, 0, "{}", done.err);
  assert!(done.out.contains("dep 0.1.0 -> 0.2.0"), "{}", done.out);
  assert!(done.out.contains("extra"), "{}", done.out);
  assert_eq!(git(&app, &["status", "--porcelain"]), "");
  assert!(!root.join(".pack-app").exists());

  // The declarations a deployment reads travel with every artifact, unnamed by `keep`.
  let listed = std::process::Command::new("sh")
    .args(["-c", "tar --zstd -tf \"$1\"/*.tar.zst", "sh", out.to_str().unwrap()])
    .output()
    .unwrap();
  let listed = String::from_utf8_lossy(&listed.stdout);

  for name in ["bmo-extension.toml", "relations.toml"] {
    assert!(listed.lines().any(|line| line.trim_start_matches("./") == name), "{name}: {listed}");
  }
}
