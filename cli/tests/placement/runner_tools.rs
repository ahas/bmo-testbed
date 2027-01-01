//! A runner's own setup from a repository's declaration (docs/boundary.md, 「`runner-tools`」), and the list it
//! makes of what it holds.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::routing::get;
use bmo_testbed_cli::runner::{Plan, PlanTestbed, PlanTools};
use bmo_testbed_cli::runner_holds::Holds;
use bmo_testbed_core::digest::file_sha256;

use crate::stand::{Ran, install, ran, testbed};

// An archive holding `kit/one`, served to whoever asks, each request counted.
fn served(dir: &Path) -> (String, String, Arc<AtomicUsize>) {
  std::fs::create_dir_all(dir.join("made/kit")).unwrap();
  install("#!/bin/sh\necho ran one\n", &dir.join("made/kit/one"));

  let archive = dir.join("kit.tar.gz");
  let made = Command::new("tar")
    .arg("-czf")
    .arg(&archive)
    .arg("-C")
    .arg(dir.join("made"))
    .arg("kit")
    .status();

  assert!(made.unwrap().success());

  let bytes = std::fs::read(&archive).unwrap();
  let asked = Arc::new(AtomicUsize::new(0));
  let counted = Arc::clone(&asked);
  let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
  let url = format!("http://{}/kit.tar.gz", listener.local_addr().unwrap());

  listener.set_nonblocking(true).unwrap();
  std::thread::spawn(move || {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

    runtime.block_on(async move {
      let answer = move || {
        counted.fetch_add(1, Ordering::SeqCst);
        std::future::ready(bytes.clone())
      };
      let listener = tokio::net::TcpListener::from_std(listener).unwrap();

      axum::serve(listener, Router::new().route("/kit.tar.gz", get(answer))).await.unwrap();
    });
  });

  (url, file_sha256(&archive).unwrap(), asked)
}

// `runner-tools` in `dir` as the home, its `rustup` a stand-in writing down what it was asked.
fn set_up(dir: &Path, declaration: Option<&str>) -> Ran {
  let plan = Plan {
    testbed: PlanTestbed {
      commit: "0".repeat(40),
      release: "https://example.org/bmo-testbed".to_owned(),
    },
    repositories: Vec::new(),
    main: "services/main".to_owned(),
    cache: "key".to_owned(),
    tools: PlanTools {
      rust: "1.0.0".to_owned(),
      bun: "1.0.0".to_owned(),
    },
    programs: Vec::new(),
    holds: false,
    browsers: Vec::new(),
    jobs: Vec::new(),
    keep: Vec::new(),
  };
  let asked = dir.join("rustup-asked");

  std::fs::create_dir_all(dir.join("stand")).unwrap();
  install(&format!("#!/bin/sh\necho \"$@\" >> '{}'\n", asked.display()), &dir.join("stand/rustup"));
  std::fs::write(dir.join("plan.json"), serde_json::to_string(&plan).unwrap()).unwrap();

  if let Some(declaration) = declaration {
    std::fs::write(dir.join("testbed.toml"), declaration).unwrap();
  }

  let path = format!("{}:{}", dir.join("stand").display(), std::env::var("PATH").unwrap());
  let words = ["runner-tools", "--plan", "plan.json", "--declaration", "testbed.toml"];

  ran(testbed(dir, &dir.join("data"), &words).env("HOME", dir).env("PATH", path))
}

fn declaring(url: &str, sha256: &str, path: &str) -> String {
  format!(
    "testbed = 0\n[test]\nrust_targets = [\"wasm32-unknown-unknown\"]\n[[test.tool]]\nurl = \"{url}\"\n\
     sha256 = \"{sha256}\"\nprograms = {{ stand-one = \"{path}\" }}\n"
  )
}

#[test]
fn a_tool_of_the_named_hash_is_linked_and_the_targets_are_added() {
  let dir = tempfile::tempdir().unwrap();
  let (url, sha256, _) = served(dir.path());
  let done = set_up(dir.path(), Some(&declaring(&url, &sha256, "kit/one")));

  assert_eq!(done.code, 0, "{}", done.err);

  let said = Command::new(dir.path().join(".local/bin/stand-one")).output().unwrap();

  assert_eq!(said.stdout, b"ran one\n");
  assert_eq!(
    std::fs::read_to_string(dir.path().join("rustup-asked")).unwrap(),
    "target add wasm32-unknown-unknown\n"
  );
}

#[test]
fn a_tool_of_another_hash_or_without_the_named_file_is_not_linked() {
  for (sha256, path) in [(Some("0f".repeat(32)), "kit/one"), (None, "kit/two")] {
    let dir = tempfile::tempdir().unwrap();
    let (url, true_sha256, _) = served(dir.path());
    let done = set_up(dir.path(), Some(&declaring(&url, &sha256.unwrap_or(true_sha256), path)));

    assert_eq!(done.code, 1, "{}", done.err);
    assert!(done.err.contains(&url), "{}", done.err);
    assert!(!dir.path().join(".local/bin").exists());
  }
}

#[test]
fn a_repository_naming_no_tool_asks_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let (_, _, asked) = served(dir.path());
  let done = set_up(dir.path(), None);

  assert_eq!(done.code, 0, "{}", done.err);
  assert_eq!(asked.load(Ordering::SeqCst), 0);
  assert!(!dir.path().join("rustup-asked").exists());
  // Nor is a tool of the policy taken that no program of the plan names.
  assert!(!dir.path().join(".local/bin").exists());
}

#[test]
fn what_a_runner_holds_is_its_path_its_command_index_and_its_packages() {
  let dir = tempfile::tempdir().unwrap();

  std::fs::create_dir_all(dir.path().join("stand")).unwrap();
  install("#!/bin/sh\n", &dir.path().join("stand/stand-here"));
  std::fs::write(dir.path().join("index"), "name: stand-utils\nversion: 1\ncommands: stand-render\n")
    .unwrap();
  std::fs::write(dir.path().join("packages"), "libstand-dev\nstand-utils\n").unwrap();

  let words = ["runner-holds", "--index", "index", "--packages", "packages"];
  let done =
    ran(testbed(dir.path(), &dir.path().join("data"), &words).env("PATH", dir.path().join("stand")));

  assert_eq!(done.code, 0, "{}", done.err);

  let holds: Holds = serde_json::from_str(&done.out).unwrap();

  assert!(holds.has_program("stand-here") && holds.has_program("stand-render"));
  assert!(!holds.has_program("stand-gone"));
  assert!(holds.packages.contains("libstand-dev"));
}
