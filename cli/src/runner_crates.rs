//! The crates a repository's lock files name, all fetched before a runner's command (docs/boundary.md,
//! 「`runner`」): a test that builds offline finds them whatever the runner's cache held.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bmo_testbed_core::cargo_lock::align_path_packages;
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_suite::cargo::{CargoInvocation, cargo_invocation};

// Every lock the repository at `main` tracks, and the one at its top, which it may leave untracked.
pub(crate) fn locks(main: &Path) -> Result<Vec<PathBuf>, String> {
  let unlisted =
    |why: &str| fill_shown(&RUNNERS.words.unlisted_locks, &[("path", &main.display()), ("why", &why)]);
  let listed = Command::new("git")
    .arg("-C")
    .arg(main)
    .args(["ls-files", "-z", "--", ":(glob)**/Cargo.lock"])
    .output()
    .map_err(|why| unlisted(&why.to_string()))?;

  if !listed.status.success() {
    return Err(unlisted(String::from_utf8_lossy(&listed.stderr).trim()));
  }

  let tracked = String::from_utf8_lossy(&listed.stdout);

  Ok(
    tracked
      .split_terminator('\0')
      .chain(["Cargo.lock"])
      .map(|lock| main.join(lock))
      .collect(),
  )
}

/// `cargo fetch --locked` for each lock of the repository at `main` with a manifest beside it, all of them
/// within one limit; the reason where one was not fetched.
pub(crate) fn fetch_locked(main: &Path) -> Result<(), String> {
  let said = &RUNNERS.words;
  let seconds = RUNNERS.runner.crates_seconds;
  let deadline = Instant::now() + Duration::from_secs(seconds);
  let mut held = locks(main)?;

  held.retain(|lock| lock.is_file() && lock.with_file_name("Cargo.toml").is_file());
  held.sort();
  held.dedup();

  for lock in held {
    let named = lock.strip_prefix(main).unwrap_or(&lock).display();
    let began = Instant::now();

    fetch(lock.parent().unwrap_or(main), deadline).map_err(|why| {
      if Instant::now() >= deadline {
        fill_shown(&said.crates_overdue, &[("lock", &named), ("seconds", &seconds)])
      } else {
        fill_shown(&said.crates_unfetched, &[("lock", &named), ("why", &why)])
      }
    })?;

    let took = format!("{:.1}", began.elapsed().as_secs_f64());

    eprintln!("{}", fill_shown(&said.crates_fetched, &[("lock", &named), ("seconds", &took)]));
  }

  Ok(())
}

// A sibling whose version alone moved leaves the lock behind its manifest, which `--locked` refuses: the lock
// is aligned for the fetch and put back after it.
fn fetch(dir: &Path, deadline: Instant) -> Result<(), String> {
  let args = ["fetch", "--locked", "--quiet"].map(str::to_owned);
  let invocation = cargo_invocation(dir, &args);
  let cargo = || bounded(&invocation, deadline);
  let aligned = align_path_packages(dir, &args, &cargo);
  let done = cargo().args(&args).current_dir(dir).stdin(Stdio::null()).output();

  aligned.put_back();

  let done = done.map_err(|why| why.to_string())?;

  if done.status.success() {
    Ok(())
  } else {
    Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
  }
}

// The Cargo of `invocation` ended at `deadline`, without its arguments.
fn bounded(invocation: &CargoInvocation, deadline: Instant) -> Command {
  // `timeout` reads zero as no limit.
  let left = deadline.saturating_duration_since(Instant::now()).as_secs_f64().max(0.001);
  let mut command = CargoInvocation {
    command: vec!["timeout".to_owned()],
    env: invocation.env.clone(),
  }
  .program();

  command
    .arg("-k")
    .arg(RUNNERS.runner.crates_kill_seconds.to_string())
    .arg(format!("{left:.3}"))
    .arg(&invocation.command[0]);
  command
}
