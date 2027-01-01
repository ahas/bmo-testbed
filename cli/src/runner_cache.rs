//! The `runner-cache` verb (docs/boundary.md, 「`runner-cache`」): the runner's store and downloaded crates cut to
//! what the next run's cache should hold, and the key that names it.

use std::path::{Path, PathBuf};
use std::process::Command;

use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;
use bmo_testbed_suite::crates::{cargo_target_root, toolchain_environment};
use bmo_testbed_suite::shared_units::{LockedCrates, keep_locked_units};

use crate::runner::Plan;
use crate::words::RunnerCacheArgs;

// The file in the store, and so in its cache, saying units were dropped from it for its size.
const CAPPED_NAME: &str = "cache-capped";

/// `runner-cache`: prints `key=` and the key the store is to be saved under, empty where it is not; 2 outside a
/// GitHub Actions runner or where the plan or the locks do not read.
pub(crate) fn runner_cache(args: &RunnerCacheArgs) -> u8 {
  match key(args) {
    Ok(key) => {
      println!("key={key}");
      0
    }
    Err(why) => {
      eprintln!("{why}");
      REFUSED_EXIT_CODE
    }
  }
}

fn key(args: &RunnerCacheArgs) -> Result<String, String> {
  let said = &RUNNERS.words;

  // It removes most of the build directory, which only a runner's is to lose.
  if std::env::var("GITHUB_ACTIONS").ok().as_deref() != Some("true") {
    return Err(said.not_a_runner.clone());
  }

  let plan: Plan = std::fs::read(&args.plan)
    .map_err(|why| why.to_string())
    .and_then(|text| serde_json::from_slice(&text).map_err(|why| why.to_string()))
    .map_err(|why| fill_shown(&said.unread_plan, &[("path", &args.plan.display()), ("why", &why)]))?;
  let home = std::env::var_os("HOME")
    .filter(|home| !home.is_empty())
    .ok_or_else(|| said.no_home.clone())?;
  let main = PathBuf::from(home).join(&RUNNERS.runner.bench).join(&plan.main);
  let mut locked = LockedCrates::default();

  for lock in locks(&main)? {
    locked.add(&lock);
  }

  let cargo_home = toolchain_environment()
    .into_iter()
    .find_map(|(name, value)| (name == "CARGO_HOME").then(|| PathBuf::from(value)))
    .unwrap_or_default();
  let store = cargo_target_root();
  let family = &plan.cache;
  let same_family = args.restored.starts_with(&format!("{family}-"));
  let marked = store.join(CAPPED_NAME);
  let was_capped = same_family && marked.exists();
  let most = RUNNERS.runner.cached_units_gigabytes * 1_000_000_000;
  let kept = keep_locked_units(&store, &cargo_home, &locked, most);

  remove_unlocked_crates(&cargo_home, &locked);

  if (kept.capped || was_capped)
    && let Err(why) = std::fs::write(&marked, "")
  {
    return Err(fill_shown(&said.unwritten, &[("path", &marked.display()), ("why", &why)]));
  }

  // A store capped before and capped again holds another half of what is built: saved, the two would replace
  // one another run after run.
  let key = kept
    .set
    .filter(|_| !(kept.capped && was_capped))
    .map(|set| format!("{family}-{set}"))
    .filter(|key| args.restored != *key && !args.restored.starts_with(&format!("{key}-")));

  Ok(key.unwrap_or_default())
}

// Every lock the repository at `main` tracks, and the one at its top, which it may leave untracked.
fn locks(main: &Path) -> Result<Vec<PathBuf>, String> {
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

// The downloaded crates no lock names removed.
fn remove_unlocked_crates(cargo_home: &Path, locked: &LockedCrates) {
  let read = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path());

  for file in read(&cargo_home.join("registry/cache")).flat_map(|index| read(&index).collect::<Vec<_>>()) {
    let named = file
      .file_name()
      .and_then(|name| name.to_str())
      .and_then(|name| name.strip_suffix(".crate"));

    if !named.is_some_and(|named| locked.holds_crate(named))
      && let Err(why) = std::fs::remove_file(&file)
    {
      eprintln!("{}: {why}", file.display());
    }
  }
}
