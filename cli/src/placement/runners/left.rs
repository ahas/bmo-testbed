//! What each push left on GitHub (docs/boundary.md, 「GitHub Actions' runners」): a record under the data root
//! that the run's own process holds locked, and the sweep of the records no process holds.

use std::fs::{File, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_core::policy::runners::{BENCH_WORKFLOW_PATH, RUNNERS};
use bmo_testbed_core::queue::now_ms;
use serde::{Deserialize, Serialize};

use super::{Fault, Github, RunnerPlacement, Slug};
use crate::placement::BENCH_BRANCH;

/// The folder of the records under a data root.
pub const PUSHED_DIR: &str = "testbed/runners-pushed";

#[derive(Debug, Serialize, Deserialize)]
struct Record {
  repository: String,
  commit: String,
  at_ms: i64,
}

/// The record of one push, locked while this stands.
#[derive(Debug)]
pub struct Pushed {
  path: PathBuf,
  _held: File,
}

impl Pushed {
  /// The push of `commit` to `slug` recorded and held.
  pub fn record(data_root: &Path, slug: &Slug, commit: &str) -> std::io::Result<Self> {
    let dir = data_root.join(PUSHED_DIR);

    std::fs::create_dir_all(&dir)?;

    // Two runs can push one commit in the same second, and each forgets its own record alone.
    let name = format!("{}-{commit}-{}", slug.to_string().replace('/', "_"), std::process::id());
    let (new, path) = (dir.join(format!("{name}.new")), dir.join(format!("{name}.json")));
    let record = Record {
      repository: slug.url(),
      commit: commit.to_owned(),
      at_ms: now_ms(),
    };
    let mut held = File::create(&new)?;

    // Locked before it takes the name the sweep reads, so the sweep never finds it unheld.
    held.lock()?;
    held.write_all(serde_json::to_string(&record).map_err(std::io::Error::other)?.as_bytes())?;
    std::fs::rename(&new, &path)?;

    Ok(Self { path, _held: held })
  }

  /// Nothing of the push is left there.
  pub(super) fn forget(&self) {
    remove(&self.path);
  }
}

fn remove(path: &Path) {
  if let Err(why) = std::fs::remove_file(path)
    && why.kind() != std::io::ErrorKind::NotFound
  {
    eprintln!("{}: {why}", path.display());
  }
}

impl RunnerPlacement {
  /// Every record no process holds, seen to: the artifacts of an ended run removed and its record with them, a
  /// run still going cancelled and left for the next sweep, a record a day old dropped. What failed, a line
  /// each.
  pub fn sweep(&self) -> Vec<String> {
    let Ok(records) = std::fs::read_dir(self.data_root.join(PUSHED_DIR)) else {
      return Vec::new();
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
      Ok(runtime) => runtime,
      Err(why) => return vec![why.to_string()],
    };
    let mut github = None;
    let mut failed = Vec::new();

    for path in records.filter_map(|one| Some(one.ok()?.path())) {
      if path.extension().is_none_or(|extension| extension != "json") {
        continue;
      }

      // One its run holds, or removed since it was listed, is left.
      let Ok(file) = File::open(&path) else { continue };

      match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => continue,
        Err(TryLockError::Error(why)) => {
          failed.push(format!("{}: {why}", path.display()));
          continue;
        }
      }

      let read = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Record>(&text).ok())
        .and_then(|record| Some((Slug::of(&record.repository)?, record)));
      let day = Duration::from_secs(RUNNERS.send.record_seconds).as_millis();
      let Some((slug, record)) =
        read.filter(|(_, record)| u128::from(now_ms().saturating_sub(record.at_ms).unsigned_abs()) < day)
      else {
        remove(&path);
        continue;
      };

      if github.is_none() {
        match Github::token(self.token_file.as_deref()) {
          Ok(token) => github = Some(Github::new(&self.api, token)),
          Err(why) => {
            failed.push(why.to_string());
            break;
          }
        }
      }

      let Some(github) = &github else { break };

      match runtime.block_on(swept(github, &slug, &record.commit)) {
        Ok(true) => remove(&path),
        Ok(false) => {}
        // GitHub refusing for now refuses the rest as well.
        Err(why @ Fault::Refused(403 | 429)) => {
          failed.push(format!("{slug}: {why}"));
          break;
        }
        Err(why) => failed.push(format!("{slug}: {why}")),
      }
    }

    failed
  }
}

// Whether nothing of the push of `commit` is left to see to.
async fn swept(github: &Github, slug: &Slug, commit: &str) -> Result<bool, Fault> {
  let Some(run) = github.run_of(slug, commit, BENCH_BRANCH, BENCH_WORKFLOW_PATH).await? else {
    return Ok(false);
  };

  if run.status != "completed" {
    github.cancel(slug, run.id).await?;

    return Ok(false);
  }

  cleared(github, slug, run.id).await.map(|()| true)
}

// Every artifact of a run removed; the first that stays is the error, after the others were asked.
pub(super) async fn cleared(github: &Github, slug: &Slug, run: u64) -> Result<(), Fault> {
  let mut stayed = Ok(());

  for artifact in github.artifacts(slug, run).await? {
    if let Err(why) = github.remove_artifact(slug, artifact.id).await {
      stayed = stayed.and(Err(why));
    }
  }

  stayed
}

// What every dependency cache's key starts with.
const CACHE_PREFIX: &str = "runner-";

// The repository's dependency caches past its share of GitHub's room removed, the most recently used kept; the
// newest stays whatever its size.
pub async fn trimmed(github: &Github, slug: &Slug) -> Result<(), Fault> {
  let branch = format!("refs/heads/{BENCH_BRANCH}");
  let most = RUNNERS.send.cache_gigabytes * 1_000_000_000;
  let caches = github.caches(slug, BENCH_BRANCH, CACHE_PREFIX).await?;
  let ours = caches.iter().filter(|one| one.branch == branch && one.key.starts_with(CACHE_PREFIX));
  let mut held = 0;

  for (at, cache) in ours.enumerate() {
    held += cache.size_in_bytes;

    if at > 0 && held > most {
      github.remove_cache(slug, cache.id).await?;
    }
  }

  Ok(())
}
