//! The runners' rest (docs/boundary.md, 「GitHub Actions' runners」): after GitHub refused, a push failed or a
//! runner proved unfit, no run is sent for a while and each goes on as with no runners at all. One mark a
//! scope under the data root, told once as it begins.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::logs::{logs_dir, shown_log};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::run::log_name;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Slug, alone};

/// The directory under the data root the rests stand in.
pub const REST_DIR: &str = "testbed/runners-rest";

const EVENT: &str = "runners-resting";

// The mark of the rest every repository shares.
const ALL: &str = "all";

/// A rest standing now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rest {
  /// The repository resting alone; none where every one rests.
  pub repository: Option<String>,
  pub why: String,
  /// When it ends, in milliseconds.
  pub until: i64,
}

impl Rest {
  /// When it ends, as RFC 3339.
  pub fn ends(&self) -> String {
    chrono::DateTime::from_timestamp_millis(self.until)
      .map(|end| end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
      .unwrap_or_default()
  }
}

/// Every rest standing under a data root.
pub fn resting(data_root: &Path) -> Vec<Rest> {
  let Ok(marks) = std::fs::read_dir(data_root.join(REST_DIR)) else { return Vec::new() };
  let mut rests: Vec<Rest> = marks
    .filter_map(|mark| read(&mark.ok()?.path()))
    .filter(|rest| rest.until > now_ms())
    .collect();

  rests.sort_by(|one, other| one.repository.cmp(&other.repository));
  rests
}

/// The rest keeping a run of `repository` here, none where it may be sent.
pub fn rest_of(data_root: &Path, repository: Option<&Slug>) -> Option<Rest> {
  let name = repository.map(ToString::to_string);

  resting(data_root)
    .into_iter()
    .find(|rest| rest.repository.is_none() || rest.repository == name)
}

/// The runners, or one repository on them, rested for `time`: told where no rest of that scope stood.
pub fn rest(data_root: &Path, hook: &Hook, repository: Option<&Slug>, why: &str, time: Duration) {
  let dir = data_root.join(REST_DIR);
  let name = repository.map(ToString::to_string);
  let file = dir.join(name.as_deref().map_or_else(|| ALL.to_owned(), |name| name.replace('/', "_")));
  let rest = Rest {
    repository: name,
    why: why.to_owned(),
    until: now_ms().saturating_add(i64::try_from(time.as_millis()).unwrap_or(i64::MAX)),
  };

  // Read and written under one lock, so of those beginning it at once one alone tells.
  if !begun(data_root, &dir, &file, &rest).unwrap_or(false) {
    return;
  }

  let summary = fill_marks(&RUNNERS.words.rested, &[("until", &rest.ends()), ("why", why)]);

  eprintln!("{summary}");
  hook.send(&Event {
    name: EVENT,
    commit: None,
    summary,
    detail: json!({"repository": rest.repository, "why": rest.why, "until": rest.ends()}),
  });
}

/// `record` kept in a log of its own, and `why`, cut, naming it; `why` alone where it could not be written.
pub(super) fn kept(data_root: &Path, why: &str, record: &str) -> String {
  let short: String = why.chars().take(RUNNERS.send.why_characters).collect();
  let dir = logs_dir(data_root);
  let log = dir.join(log_name(now_ms(), "runners"));

  match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&log, record)) {
    Ok(()) => {
      let log = shown_log(&log.to_string_lossy());

      fill_marks(&RUNNERS.words.kept, &[("log", &log), ("why", &short)])
    }
    Err(error) => {
      let log = log.display().to_string();
      let error = error.to_string();

      eprintln!("{}", fill_marks(&RUNNERS.words.unwritten, &[("path", &log), ("why", &error)]));
      short
    }
  }
}

fn read(file: &PathBuf) -> Option<Rest> {
  serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

fn begun(data_root: &Path, dir: &Path, file: &PathBuf, rest: &Rest) -> std::io::Result<bool> {
  let _alone = alone(data_root, "runners-rest")?;

  if read(file).is_some_and(|standing| standing.until > now_ms()) {
    return Ok(false);
  }

  std::fs::create_dir_all(dir)?;
  std::fs::write(file, serde_json::to_string(rest).map_err(std::io::Error::other)?)?;

  Ok(true)
}
