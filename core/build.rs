//! Builds `quiet.rs` into the shared library the scratch folder is handed with. Cargo sets neither `panic`
//! nor `lto` for one package, so the compiler is called for it here.

use std::path::PathBuf;
use std::process::Command;

fn main() {
  println!("cargo::rerun-if-changed=quiet.rs");

  let named = |name: &str| std::env::var(name).unwrap_or_default();
  let library = PathBuf::from(named("OUT_DIR")).join("quiet.so");
  let arch = named("CARGO_CFG_TARGET_ARCH");

  // A target with no library of this kind embeds an empty one, and its tests run as they are.
  if named("CARGO_CFG_TARGET_OS") != "linux" || !["x86_64", "aarch64"].contains(&arch.as_str()) {
    std::fs::write(&library, []).expect("the build's folder is written");
    return;
  }

  let mut compiler = Command::new(named("RUSTC"));
  compiler
    .args(["--edition", "2024", "--crate-name", "quiet", "--crate-type", "cdylib", "quiet.rs"])
    .args(["--target", &named("TARGET"), "-C", "panic=abort", "-C", "opt-level=2", "-C", "lto=fat"])
    .args([
      "-C",
      "strip=symbols",
      "-C",
      "link-arg=-nostdlib",
      "-C",
      "target-feature=-crt-static",
      "-o",
    ])
    .arg(&library);

  if let Some(linker) = std::env::var_os("RUSTC_LINKER") {
    let mut word = std::ffi::OsString::from("linker=");
    word.push(linker);
    compiler.arg("-C").arg(word);
  }

  let built = compiler.status().expect("the compiler starts");
  assert!(built.success(), "quiet.rs did not build: {built}");
}
