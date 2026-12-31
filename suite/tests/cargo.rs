use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bmo_testbed_core::languages::cargo_compiles as compiles;
use bmo_testbed_core::left_state::{CARGO_BUILD_LOCK_NAME, Ended, check, guarded};
use bmo_testbed_suite::cargo::{
  CargoInvocation, WRAPPER_VARIABLE, cargo_invocation, left_state_profiles, stands_built,
  tests_stand_built_within,
};
use bmo_testbed_suite::crates::checkout_target_dir;

use crate::stand::{words, write};

fn named<'a>(invocation: &'a CargoInvocation, variable: &str) -> &'a str {
  invocation.named(variable).unwrap_or_default()
}

#[test]
fn clippy_runs_as_a_check_through_the_checkouts_own_wrapper_with_the_lint_arguments_after_the_mark() {
  let dir = tempfile::tempdir().unwrap();
  let invocation = cargo_invocation(dir.path(), &words(&["clippy", "--workspace", "--", "-D", "warnings"]));

  assert_eq!(invocation.command[1..], words(&["check", "--workspace"]));
  assert!(invocation.command[0].ends_with("cargo"));
  assert_eq!(named(&invocation, "CLIPPY_ARGS"), "-D__CLIPPY_HACKERY__warnings__CLIPPY_HACKERY__");
  assert_eq!(
    named(&invocation, "RUSTC_WORKSPACE_WRAPPER"),
    checkout_target_dir(dir.path()).join("workspace-clippy/clippy-driver").to_string_lossy()
  );
  assert_eq!(invocation.env.iter().filter(|(name, _)| name == "RUSTC_WORKSPACE_WRAPPER").count(), 1);
}

#[test]
fn any_other_command_goes_to_cargo_as_it_stands_in_the_checkouts_own_target_directory() {
  let dir = tempfile::tempdir().unwrap();
  let invocation =
    cargo_invocation(dir.path(), &words(&["test", "-p", "sample-crate", "--", "--nocapture"]));

  assert_eq!(invocation.command[1..], words(&["test", "-p", "sample-crate", "--", "--nocapture"]));
  assert_eq!(
    named(&invocation, "CARGO_TARGET_DIR"),
    checkout_target_dir(dir.path()).to_string_lossy()
  );
  assert!(invocation.named("CLIPPY_ARGS").is_none());
}

#[test]
fn a_cargo_started_under_another_cargos_run_is_handed_nothing_that_cargo_set_for_its_own_package() {
  let dir = tempfile::tempdir().unwrap();
  let invocation = cargo_invocation(dir.path(), &words(&["fmt"]));
  let command = invocation.command(dir.path());
  let removed: Vec<String> = command
    .get_envs()
    .filter(|(_, value)| value.is_none())
    .map(|(name, _)| name.to_string_lossy().into_owned())
    .collect();

  // This test runs under Cargo, which set its own package's variables for it.
  assert!(removed.iter().any(|name| name == "CARGO_MANIFEST_DIR"), "{removed:?}");
  assert!(removed.iter().any(|name| name == "CARGO_PKG_NAME"), "{removed:?}");
}

#[test]
fn a_command_compiles_past_a_toolchain_and_the_options_before_it_and_a_reading_verb_does_not() {
  assert!(compiles(&words(&["+nightly", "--locked", "clippy"])));
  assert!(compiles(&words(&["test", "-p", "sample-crate"])));
  assert!(!compiles(&words(&["fmt", "--all", "--check"])));
  assert!(!compiles(&words(&["metadata", "--no-deps"])));
  assert!(!compiles(&[]));
}

// "the Cargo verb sets CARGO_PROFILE_DEV_INCREMENTAL, CARGO_PROFILE_TEST_INCREMENTAL and
// CARGO_PROFILE_RELEASE_INCREMENTAL to true ..., unless its caller already names them", and "the verb names as RUSTC_WRAPPER a
// wrapper ... A caller that names RUSTC_WRAPPER keeps its own, a machine without the program builds as it
// always did".
#[test]
fn a_build_keeps_incremental_state_in_every_profile_and_goes_through_the_machine_s_compile_cache() {
  use bmo_testbed_suite::cargo::{INCREMENTAL_VARIABLES, build_cache};

  let set = |name: &str, value: &str| (name.to_owned(), value.to_owned());
  let none = std::collections::HashMap::new();
  let cache = std::path::Path::new("/opt/tools/sccache");
  let incremental = INCREMENTAL_VARIABLES.map(|name| set(name, "true"));

  assert_eq!(build_cache(&none, None), incremental);
  assert_eq!(
    build_cache(&none, Some(cache)),
    [
      incremental[0].clone(),
      incremental[1].clone(),
      incremental[2].clone(),
      set(WRAPPER_VARIABLE, "/opt/tools/sccache")
    ]
  );

  let own: std::collections::HashMap<String, String> =
    [set(INCREMENTAL_VARIABLES[0], "false"), set(WRAPPER_VARIABLE, "other")]
      .into_iter()
      .collect();

  assert_eq!(build_cache(&own, Some(cache)), [incremental[1].clone(), incremental[2].clone()]);
}

// The crate's build directory stands under the build root, outside the folder the test made.
struct Built(std::path::PathBuf);

impl Drop for Built {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

#[test]
fn a_build_stands_built_only_while_nothing_is_left_to_compile_and_asking_compiles_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let target = Built(checkout_target_dir(root));
  let binary = target.0.join("debug/sample");
  let args = words(&["build", "--locked", "-q"]);
  let build = || assert!(cargo_invocation(root, &args).command(root).status().unwrap().success());

  write(
    root,
    "Cargo.toml",
    "[package]\nname = \"sample\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
  );
  write(
    root,
    "Cargo.lock",
    "version = 4\n\n[[package]]\nname = \"sample\"\nversion = \"0.0.0\"\n",
  );
  write(root, "src/main.rs", "fn main() {}\n");

  assert!(!stands_built(root, &args));

  build();
  assert!(stands_built(root, &args));

  let held = std::fs::read(&binary).unwrap();

  write(root, "src/main.rs", "fn main() {\n  println!(\"changed\");\n}\n");
  assert!(!stands_built(root, &args));
  assert_eq!(std::fs::read(&binary).unwrap(), held);

  build();
  assert!(stands_built(root, &args));
}

// A library and a program of one workspace with their tests built, the library's build script probing the
// compiler through the wrapper and run again once `probed` changes.
fn tested_workspace(root: &Path) -> Built {
  let target = Built(checkout_target_dir(root));
  let package = |name: &str, extra: &str| {
    format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n{extra}")
  };

  write(root, "Cargo.toml", "[workspace]\nmembers = [\"low\", \"high\"]\nresolver = \"3\"\n");
  write(root, "low/Cargo.toml", &package("low", ""));
  write(
    root,
    "low/src/lib.rs",
    "pub const PROBE: &str = env!(\"PROBE\");\n#[test]\nfn low() {}\n",
  );
  write(root, "low/probe.rs", "");
  write(root, "low/probed", "1");
  write(
    root,
    "low/build.rs",
    r#"fn main() {
  let var = |name| std::env::var(name).unwrap();
  let answered = std::process::Command::new(var("RUSTC_WRAPPER"))
    .arg(var("RUSTC"))
    .args(["--crate-type=lib", "--crate-name=probe", "--emit=metadata", "probe.rs", "--out-dir", &var("OUT_DIR")])
    .status()
    .unwrap();
  println!("cargo:rerun-if-changed=probed");
  println!("cargo:rustc-env=PROBE={}", answered.success());
}
"#,
  );
  write(
    root,
    "high/Cargo.toml",
    &package("high", "[dependencies]\nlow = { path = \"../low\" }\n"),
  );
  write(
    root,
    "high/src/main.rs",
    "fn main() {\n  print!(\"{}\", low::PROBE);\n}\n#[test]\nfn high() {}\n",
  );
  write(
    root,
    "Cargo.lock",
    "version = 4\n\n[[package]]\nname = \"high\"\nversion = \"0.0.0\"\ndependencies = [\n \"low\",\n]\n\n[[package]]\nname = \"low\"\nversion = \"0.0.0\"\n",
  );
  target
}

// The names of the targets a build of the tests had to compile.
fn compiled(root: &Path) -> Vec<String> {
  let args = words(&["test", "--locked", "--no-run", "-q", "--message-format=json"]);
  let built = cargo_invocation(root, &args).command(root).output().unwrap();

  assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));

  let mut names: Vec<String> = String::from_utf8_lossy(&built.stdout)
    .lines()
    .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
    .filter(|said| said["reason"] == "compiler-artifact" && said["fresh"] == false)
    .map(|said| said["target"]["name"].as_str().unwrap().to_owned())
    .collect();

  names.sort();
  names.dedup();
  names
}

#[test]
fn asking_of_a_test_build_leaves_the_next_build_nothing_more_to_compile() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let target = tested_workspace(root);
  let args = words(&["test", "-p", "high", "--", "--exact", "high"]);
  let within = Duration::from_secs(120);

  assert!(!tests_stand_built_within(root, &args, within), "nothing is built yet");
  compiled(root);
  assert!(tests_stand_built_within(root, &args, within));
  assert_eq!(compiled(root), Vec::<String>::new(), "after a question that found it built");

  // Held as a running build holds it, so the question ends at its time and not by an answer.
  let lock = std::fs::File::open(target.0.join("debug").join(CARGO_BUILD_LOCK_NAME)).unwrap();

  lock.lock().unwrap();
  assert!(!tests_stand_built_within(root, &args, Duration::from_millis(300)));
  lock.unlock().unwrap();
  assert_eq!(compiled(root), Vec::<String>::new(), "after an ended question");

  write(root, "high/src/main.rs", "fn main() {}\n");
  assert!(!tests_stand_built_within(root, &args, within), "a source changed");
  assert_eq!(compiled(root), ["high"], "after a refused question");

  // The script runs again inside the question, and its probe is answered as in a build.
  write(root, "high/src/main.rs", "fn main() {\n  print!(\"{}\", low::PROBE);\n}\n");
  compiled(root);
  write(root, "low/probed", "2");
  tests_stand_built_within(root, &args, within);
  compiled(root);

  let ran = cargo_invocation(root, &words(&["run", "-q", "--locked", "-p", "high"]))
    .command(root)
    .output()
    .unwrap();

  assert_eq!(String::from_utf8_lossy(&ran.stdout), "true");
}

// A crate of many modules, so that its compile writes for a while after it changed the finished session.
// `seed` is what the first module's answer turns on.
fn modules(root: &Path, seed: u64) {
  const MODULES: u64 = 48;
  let mut main = String::new();
  let mut sum = "0u64".to_owned();

  for module in 0..MODULES {
    let seed = if module == 0 { seed } else { module };
    let mut text = String::new();
    let mut call = format!("{seed}u64");

    for one in 0..24 {
      text.push_str(&format!(
        "pub fn f{one}(x: u64) -> u64 {{\n  (0..x % 7 + 2).map(|n| n.wrapping_mul({one} + {module}) ^ x).fold({one}, u64::wrapping_add)\n}}\n"
      ));
      call = format!("m{module}::f{one}({call})");
    }

    write(root, &format!("src/m{module}.rs"), &text);
    main.push_str(&format!("mod m{module};\n"));
    sum = format!("{sum}.wrapping_add({call})");
  }

  main.push_str(&format!("fn main() {{\n  println!(\"{{}}\", {sum});\n}}\n"));
  write(root, "src/main.rs", &main);
}

// Whether a file of a finished session was written after rustc finished it, as a compile under way does.
fn finished_session_changed(incremental: &Path) -> bool {
  let entries = |dir: &Path| -> Vec<PathBuf> {
    std::fs::read_dir(dir)
      .into_iter()
      .flatten()
      .flatten()
      .map(|entry| entry.path())
      .collect()
  };
  let modified = |path: &Path| std::fs::metadata(path).and_then(|file| file.modified()).ok();

  entries(incremental).iter().flat_map(|krate| entries(krate)).any(|session| {
    let Some(finished) = modified(&session.join("work-products.bin")) else { return false };

    !session.to_string_lossy().ends_with("-working")
      && entries(&session).iter().any(|file| modified(file).is_some_and(|at| at > finished))
  })
}

#[test]
fn a_build_after_a_stopped_compile_answers_as_one_from_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let target = Built(checkout_target_dir(root));
  let args = words(&["build", "--release", "--offline", "-q"]);
  let mut invocation = cargo_invocation(root, &args);
  // The compile cache is left out, and the compiler is the only thing that writes.
  invocation.env.push((WRAPPER_VARIABLE.to_owned(), String::new()));
  // A machine that builds without incremental state, as a GitHub runner does, would have nothing to cut.
  invocation.env.push(("CARGO_INCREMENTAL".to_owned(), "1".to_owned()));

  let profiles = left_state_profiles(&invocation, &args);
  let checked = || {
    let mut said = Vec::new();

    for profile in &profiles {
      check(profile, &mut |line| said.push(line.to_owned()));
    }

    said
  };
  let build = || assert!(invocation.command(root).status().unwrap().success());
  let answer = || Command::new(target.0.join("release/sample")).output().unwrap().stdout;
  let incremental = target.0.join("release/incremental");

  write(
    root,
    "Cargo.toml",
    "[package]\nname = \"sample\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
  );
  modules(root, 1);
  // The first build goes through the guard, as the verb's does: what it made is not emptied by the next.
  guarded(&profiles, &mut |_| {}, &mut |_, _| {
    build();
    ((), Ended::Passed)
  });

  let first = answer();

  assert_eq!(checked(), Vec::<String>::new());

  // A kill that lands after the compiler finished cuts nothing, so the cut is tried until one lands.
  let cut = (2..12).any(|seed| {
    modules(root, seed);

    let mut child = invocation.command(root).process_group(0).spawn().unwrap();
    let ended = loop {
      if finished_session_changed(&incremental) {
        // SAFETY: the group is the child's own, which has not been waited for.
        unsafe { libc::kill(-i32::try_from(child.id()).unwrap(), libc::SIGKILL) };
        break None;
      }

      if let Some(status) = child.try_wait().unwrap() {
        break Some(status);
      }

      std::thread::yield_now();
    };

    child.wait().unwrap();
    ended.is_none() && finished_session_changed(&incremental)
  });

  assert!(cut, "no kill landed while the compiler wrote");
  modules(root, 1);

  let said = checked();

  assert_eq!(said.len(), 1, "{said:?}");
  build();
  assert_eq!(answer(), first);
}
