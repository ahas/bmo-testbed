//! `shared-versions` (docs/boundary.md, 「`shared-versions`」): the shared versions and the checkouts that hold
//! them move to one table together, a move naming no crate lists the lines the given locks add, a checkout left out or one that does not resolve leaves every file as it
//! was, and `take` keeps what a checkout's exception names.

use std::path::{Path, PathBuf};

use crate::stand::{Ran, git, ran, testbed};

const CRATE: &str = "sample-rt";
const SOURCE: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn put(root: &Path, path: &str, text: &str) {
  let at = root.join(path);

  std::fs::create_dir_all(at.parent().unwrap()).unwrap();
  std::fs::write(at, text).unwrap();
}

fn text(root: &Path, path: &str) -> String {
  std::fs::read_to_string(root.join(path)).unwrap()
}

// A local registry standing for crates.io below `root`: `sample-rt` at 1.0.0, 1.1.0 and 2.0.0, and
// `sample-old`, which asks for its 2.x line.
fn registry(root: &Path) {
  let index: String = ["1.0.0", "1.1.0", "2.0.0"]
    .iter()
    .map(|version| {
      format!(
        "{{\"name\":\"{CRATE}\",\"vers\":\"{version}\",\"deps\":[],\"cksum\":\"{}\",\"features\":{{}},\"yanked\":false}}\n",
        "0".repeat(64)
      )
    })
    .collect();

  put(root, &format!("registry/index/sa/mp/{CRATE}"), &index);
  put(
    root,
    "registry/index/sa/mp/sample-old",
    &format!(
      "{{\"name\":\"sample-old\",\"vers\":\"1.0.0\",\"deps\":[{{\"name\":\"{CRATE}\",\"req\":\"^2\",\"features\":[],\"optional\":false,\"default_features\":true,\"target\":null,\"kind\":\"normal\"}}],\"cksum\":\"{}\",\"features\":{{}},\"yanked\":false}}\n",
      "0".repeat(64)
    ),
  );
  put(
    root,
    "registry/index/sa/mp/sample-toml",
    &format!(
      "{{\"name\":\"sample-toml\",\"vers\":\"1.2.0+spec-1.1.0\",\"deps\":[],\"cksum\":\"{}\",\"features\":{{}},\"yanked\":false}}\n",
      "0".repeat(64)
    ),
  );
  put(
    root,
    ".cargo/config.toml",
    &format!(
      "[source.crates-io]\nreplace-with = \"fixture\"\n\n[source.fixture]\nlocal-registry = {:?}\n",
      root.join("registry").to_string_lossy()
    ),
  );
}

// A committed checkout `name` holding to the shared versions of `shared`, its lock at 1.0.0 of the crate,
// `declared` added to its declaration and `asks` to its dependencies.
fn repository(root: &Path, name: &str, declared: &str, asks: &str) -> PathBuf {
  let repo = root.join(name);

  put(
    &repo,
    "testbed.toml",
    &format!(
      "testbed = 0\nname = \"{name}\"\n\n[check]\nquick = [\"shared-versions\"]\n\n[check.shared_versions]\nrepository = \"shared\"\n{declared}"
    ),
  );
  put(
    &repo,
    "Cargo.toml",
    &format!(
      "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{CRATE} = \"1.0.0\"\n{asks}"
    ),
  );
  put(&repo, "src/lib.rs", "");
  put(
    &repo,
    "Cargo.lock",
    &format!(
      "version = 4\n\n[[package]]\nname = \"{name}\"\nversion = \"0.1.0\"\ndependencies = [\n \"{CRATE}\",\n]\n\n[[package]]\nname = \"{CRATE}\"\nversion = \"1.0.0\"\nsource = \"{SOURCE}\"\nchecksum = \"{}\"\n",
      "0".repeat(64)
    ),
  );

  if name == "shared" {
    put(
      &repo,
      "shared-versions.toml",
      &format!(
        "# The shared versions.\n[dependencies]\n{CRATE} = \"1.0.0\"\n\n[snapshot]\n{CRATE} = \"1.0.0\"\n"
      ),
    );
  }

  git(&repo, &["init", "-q", "-b", "main"]);
  git(&repo, &["add", "-A"]);
  git(&repo, &["commit", "-qm", "start"]);
  repo
}

fn register(root: &Path, names: &[&str]) {
  let listed: Vec<String> =
    names.iter().map(|name| format!("{:?}", root.join(name).to_string_lossy())).collect();

  put(root, "data/testbed/checkouts.toml", &format!("checkouts = [{}]\n", listed.join(", ")));
}

fn scratch() -> (tempfile::TempDir, PathBuf) {
  let dir = tempfile::tempdir().unwrap();
  let root = std::fs::canonicalize(dir.path()).unwrap();

  registry(&root);
  (dir, root)
}

fn shared_versions(root: &Path, words: &[&str]) -> Ran {
  let args: Vec<&str> = std::iter::once("shared-versions").chain(words.iter().copied()).collect();

  ran(&mut testbed(root, &root.join("data"), &args))
}

fn locked(repo: &Path, version: &str) -> bool {
  text(repo, "Cargo.lock").contains(&format!("name = \"{CRATE}\"\nversion = \"{version}\""))
}

#[test]
fn a_move_takes_the_table_and_every_checkout_to_one_version_a_copy_of_a_registered_one_among_them() {
  let (_held, root) = scratch();

  repository(&root, "shared", "", "");
  repository(&root, "app", "", "");
  register(&root, &["shared", "app"]);
  git(&root, &["clone", "-q", "app", "app-copy"]);

  let done =
    shared_versions(&root, &["move", "sample-rt@1.1.0", "--checkout", "shared", "--checkout", "app-copy"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);

  for repo in ["shared", "app-copy"] {
    assert!(locked(&root.join(repo), "1.1.0"), "{repo}");
    assert!(text(&root.join(repo), "Cargo.toml").contains("sample-rt = \"1.1.0\""), "{repo}");
  }

  let table = text(&root.join("shared"), "shared-versions.toml");

  assert!(table.starts_with("# The shared versions.\n"), "{table}");
  assert!(table.ends_with("[snapshot]\nsample-rt = \"1.1.0\"\n"), "{table}");
  assert!(locked(&root.join("app"), "1.0.0"));
}

#[test]
fn a_move_naming_no_crate_lists_what_the_check_refused_and_leaves_the_shared_lines() {
  let (_held, root) = scratch();
  let shared = repository(&root, "shared", "", "");
  let app = repository(&root, "app", "", "sample-old = \"1.0.0\"\n");
  let check = || ran(&mut testbed(&app, &root.join("data"), &["check", "shared-versions"]));

  register(&root, &["shared", "app"]);

  let done = shared_versions(&root, &["move", "--checkout", "shared", "--checkout", "app"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);

  let table = text(&shared, "shared-versions.toml");

  assert!(table.contains("[dependencies]\nsample-rt = \"1.0.0\"\n"), "{table}");
  assert!(table.contains("sample-old = \"1.0.0\""), "{table}");
  assert!(table.contains("sample-rt = [\"1.0.0\", \"2.0.0\"]"), "{table}");
  assert!(text(&app, "Cargo.toml").contains("sample-rt = \"1.0.0\""));

  git(&shared, &["commit", "-qam", "listed"]);

  let checked = check();

  assert_eq!(checked.code, 0, "{}\n{}", checked.out, checked.err);
}

#[test]
fn a_move_leaving_a_holder_of_the_old_version_out_is_refused_and_writes_nothing() {
  let (_held, root) = scratch();
  let shared = repository(&root, "shared", "", "");

  repository(&root, "app", "", "");
  register(&root, &["shared", "app"]);

  let done = shared_versions(&root, &["move", "sample-rt@1.1.0", "--checkout", "shared"]);

  assert_ne!(done.code, 0, "{}", done.out);
  assert!(done.err.contains("app: its main holds sample-rt 1.0.0"), "{}", done.err);
  assert_eq!(git(&shared, &["status", "--porcelain"]), "");
}

#[test]
fn a_move_one_checkout_cannot_resolve_writes_no_file_of_any() {
  let (_held, root) = scratch();
  let shared = repository(&root, "shared", "", "");
  let app = repository(&root, "app", "", "sample-absent = \"1\"\n");

  register(&root, &["shared", "app"]);

  let done =
    shared_versions(&root, &["move", "sample-rt@1.1.0", "--checkout", "shared", "--checkout", "app"]);

  assert_ne!(done.code, 0, "{}", done.out);
  assert!(done.err.contains("sample-absent"), "{}", done.err);

  for repo in [shared, app] {
    assert_eq!(git(&repo, &["status", "--porcelain"]), "");
  }
}

#[test]
fn take_brings_a_checkout_to_the_table_and_keeps_the_version_its_exception_names() {
  let (_held, root) = scratch();
  let shared = repository(&root, "shared", "", "");
  let app = repository(&root, "app", "", "");
  let kept = repository(
    &root,
    "kept",
    "\n[check.shared_versions.exceptions.sample-rt]\nreason = \"sample\"\nlocked = [\"1.0.0\"]\n",
    "",
  );

  register(&root, &["shared", "app", "kept"]);
  put(&shared, "shared-versions.toml", "[dependencies]\n\n[snapshot]\nsample-rt = \"1.1.0\"\n");

  let done =
    shared_versions(&root, &["take", "--checkout", "shared", "--checkout", "app", "--checkout", "kept"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(locked(&app, "1.1.0"));
  assert!(locked(&kept, "1.0.0"));
}

#[test]
fn what_a_move_writes_passes_the_check_with_an_exception_line_and_a_version_with_build_metadata() {
  let (_held, root) = scratch();
  let declared = "\n[check.shared_versions.exceptions.sample-rt]\nreason = \"sample\"\nline = 'sample-rt = { version = \"1.0.0\", default-features = false }'\n";
  let repos = [
    repository(&root, "shared", "", ""),
    repository(&root, "app", declared, "sample-toml = \"1\"\n"),
  ];

  register(&root, &["shared", "app"]);

  let done = shared_versions(
    &root,
    &[
      "move",
      "sample-rt@1.1.0",
      "sample-toml@1.2.0",
      "--checkout",
      "shared",
      "--checkout",
      "app",
    ],
  );

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);

  for repo in &repos {
    git(repo, &["commit", "-qam", "moved"]);
  }

  for repo in &repos {
    let checked = ran(&mut testbed(repo, &root.join("data"), &["check", "shared-versions"]));

    assert_eq!(checked.code, 0, "{}\n{}", checked.out, checked.err);
  }
}
