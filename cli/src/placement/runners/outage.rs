//! The runners' rest (docs/boundary.md, 「GitHub Actions' runners」): after GitHub refused, a push failed, a
//! runner proved unfit or runs stopped starting, no run is sent for a while and each goes on as with no
//! runners at all. One mark a scope under the data root, told once as it begins; beside them one record of the
//! machine's recent starts, which tells a late run from runners that start none.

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

// The record of recent starts, outside `REST_DIR`, whose every file is a mark.
const STARTS: &str = "testbed/runners-starts.json";

// Held over the marks and the record alike.
const LOCK: &str = "runners-rest";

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

/// The runners, or one repository on them, rested for `time`: told where no rest of that scope stood, or the
/// one standing was a late start's, which any other reason replaces.
pub fn rest(data_root: &Path, hook: &Hook, repository: Option<&Slug>, why: &str, time: Duration) {
  let name = repository.map(ToString::to_string);
  let rest = Rest {
    repository: name,
    why: why.to_owned(),
    until: after(time),
  };

  // Read and written under one lock, so of those beginning it at once one alone tells.
  if begun(data_root, &rest).unwrap_or(false) {
    tell(hook, &rest);
  }
}

/// Every runner rested for a run sent at `sent_ms` whose jobs did not start in time, unless another has
/// started since or a rest of them all stands: whether it began one.
pub fn rest_late(data_root: &Path, hook: &Hook, sent_ms: i64, why: &str) -> bool {
  match late_begun(data_root, sent_ms, why) {
    Ok(Some(rest)) => {
      tell(hook, &rest);
      true
    }
    Ok(None) => false,
    Err(error) => {
      unwritten(&data_root.join(STARTS), &error);
      false
    }
  }
}

/// A run's jobs reached their command: the late starts counted so far are forgotten and the rest they began
/// lifted.
pub fn note_start(data_root: &Path) {
  if let Err(error) = started(data_root) {
    unwritten(&data_root.join(STARTS), &error);
  }
}

fn tell(hook: &Hook, rest: &Rest) {
  let summary = fill_marks(&RUNNERS.words.rested, &[("until", &rest.ends()), ("why", &rest.why)]);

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

fn unwritten(path: &Path, error: &std::io::Error) {
  let path = path.display().to_string();
  let error = error.to_string();

  eprintln!("{}", fill_marks(&RUNNERS.words.unwritten, &[("path", &path), ("why", &error)]));
}

fn after(time: Duration) -> i64 {
  now_ms().saturating_add(i64::try_from(time.as_millis()).unwrap_or(i64::MAX))
}

// What the machine's processes share about recent starts.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Starts {
  /// When a run last started, in milliseconds.
  started: i64,
  /// The late starts in a row since that each began a rest.
  late: u32,
  /// When the last of those rests ends.
  rest_until: Option<i64>,
}

impl Starts {
  // None read is a record of nothing.
  fn read(data_root: &Path) -> Self {
    std::fs::read_to_string(data_root.join(STARTS))
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default()
  }
}

fn mark(data_root: &Path, repository: Option<&str>) -> PathBuf {
  let name = repository.map_or_else(|| ALL.to_owned(), |name| name.replace('/', "_"));

  data_root.join(REST_DIR).join(name)
}

fn read(file: &Path) -> Option<Rest> {
  serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

fn standing(file: &Path) -> Option<Rest> {
  read(file).filter(|rest| rest.until > now_ms())
}

fn keep(file: &Path, value: &impl Serialize) -> std::io::Result<()> {
  if let Some(dir) = file.parent() {
    std::fs::create_dir_all(dir)?;
  }

  std::fs::write(file, serde_json::to_string(value).map_err(std::io::Error::other)?)
}

fn begun(data_root: &Path, rest: &Rest) -> std::io::Result<bool> {
  let _alone = alone(data_root, LOCK)?;
  let file = mark(data_root, rest.repository.as_deref());
  let kept = standing(&file).is_some_and(|standing| {
    rest.repository.is_some() || Starts::read(data_root).rest_until != Some(standing.until)
  });

  if kept {
    return Ok(false);
  }

  keep(&file, rest)?;

  Ok(true)
}

fn late_begun(data_root: &Path, sent_ms: i64, why: &str) -> std::io::Result<Option<Rest>> {
  let _alone = alone(data_root, LOCK)?;
  let file = mark(data_root, None);
  let mut starts = Starts::read(data_root);

  if starts.started >= sent_ms || standing(&file).is_some() {
    return Ok(None);
  }

  let numbers = &RUNNERS.send;
  let seconds = numbers
    .slow_rest_seconds
    .saturating_mul(2_u64.saturating_pow(starts.late))
    .min(numbers.rest_seconds);
  let rest = Rest {
    repository: None,
    why: why.to_owned(),
    until: after(Duration::from_secs(seconds)),
  };

  keep(&file, &rest)?;
  starts.late = starts.late.saturating_add(1);
  starts.rest_until = Some(rest.until);
  keep(&data_root.join(STARTS), &starts)?;

  Ok(Some(rest))
}

fn started(data_root: &Path) -> std::io::Result<()> {
  let _alone = alone(data_root, LOCK)?;
  let file = mark(data_root, None);
  let late_until = Starts::read(data_root).rest_until;

  if standing(&file).is_some_and(|rest| Some(rest.until) == late_until) {
    std::fs::remove_file(&file)?;
  }

  let starts = Starts {
    started: now_ms(),
    ..Starts::default()
  };

  keep(&data_root.join(STARTS), &starts)
}
