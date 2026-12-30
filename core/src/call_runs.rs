//! The runs started under a named call (docs/boundary.md, 「`call`」): a record stood before a run waits,
//! saying whether its command was started. A record that does not read makes its whole call unknown.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::logs::logs_dir;
use crate::policy::lanes::LANES;
use crate::process::{own_process_mark, process_named};
use crate::queue::now_ms;
use crate::turn::Env;
use crate::verb::data_root_of;

/// The variable naming the call a run is started under.
pub const CALL_VARIABLE: &str = "BMO_TESTBED_CALL";

// The folder under the testbed's logs holding a folder for each call.
const CALLS_DIR: &str = "calls";

/// Where a run of a call stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CallState {
  /// Not started, and its process still stands.
  Waiting,
  /// Its command was started, or may have been.
  Started,
  /// Not started, and its process is gone.
  NeverStarted,
}

/// One run of a call: its words, the folder they were given in, and where it stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CallRun {
  pub words: Vec<String>,
  pub cwd: PathBuf,
  pub state: CallState,
}

#[derive(Serialize, Deserialize)]
struct Record {
  words: Vec<String>,
  cwd: PathBuf,
  asked: i64,
  pid: i64,
  mark: Option<String>,
  started: bool,
}

/// Whether a word is a call's id: ASCII letters, digits, `_` and `-`, at least one.
pub fn is_call_id(word: &str) -> bool {
  !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

// This process's record under the call `env` names; none where it names no call.
fn own_record(env: &Env) -> Option<PathBuf> {
  let id = env.get(CALL_VARIABLE).filter(|id| is_call_id(id))?;
  let root = data_root_of(env).ok()?;

  Some(logs_dir(&root).join(CALLS_DIR).join(id).join(format!("{}.json", std::process::id())))
}

fn read(file: &Path) -> Option<Record> {
  serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

// The record written whole in place of the one before. Where it cannot be, the file is left empty, which
// reads as unknown and takes no room to leave.
fn keep(file: &Path, record: &Record) {
  let staged = file.with_extension("tmp");
  let written = serde_json::to_vec(record).map_err(std::io::Error::from).and_then(|text| {
    file.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    std::fs::write(&staged, text)?;
    std::fs::rename(&staged, file)
  });

  if written.is_err() {
    let _ = std::fs::remove_file(&staged);
    let _ = File::create(file);
  }
}

/// This process's run, standing as not started under the call `env` names, before it waits for anything. A
/// record already standing under this process's number that is started, or does not read, is left.
pub fn stand(env: &Env, words: &[String], cwd: &Path) {
  let Some(file) = own_record(env) else { return };

  if file.exists() && read(&file).is_none_or(|record| record.started) {
    return;
  }

  keep(
    &file,
    &Record {
      words: words.to_vec(),
      cwd: cwd.to_path_buf(),
      asked: now_ms(),
      pid: i64::from(std::process::id()),
      mark: own_process_mark(),
      started: false,
    },
  );
}

/// This process's run marked started, where it stands one; said before its command can begin.
pub fn started(env: &Env) {
  let Some(file) = own_record(env) else { return };

  if let Some(record) = read(&file) {
    keep(
      &file,
      &Record {
        started: true,
        ..record
      },
    );
  }
}

fn run_of(file: &Path) -> Option<CallRun> {
  let mut record = read(file)?;
  let mut state = CallState::Started;

  if !record.started {
    if process_named(record.pid, record.mark.as_deref(), record.asked) {
      state = CallState::Waiting;
    } else {
      // It may have marked itself and ended between the read and the look.
      record = read(file)?;

      if !record.started {
        state = CallState::NeverStarted;
      }
    }
  }

  Some(CallRun {
    words: record.words,
    cwd: record.cwd,
    state,
  })
}

/// The runs recorded under the call `id`; none where no record stands or any of them does not read.
pub fn runs_of(data_root: &Path, id: &str) -> Vec<CallRun> {
  if !is_call_id(id) {
    return Vec::new();
  }

  let read_all = || {
    let entries = std::fs::read_dir(logs_dir(data_root).join(CALLS_DIR).join(id)).ok()?;
    let mut files = entries
      .map(|entry| entry.map(|entry| entry.path()))
      .collect::<Result<Vec<_>, _>>()
      .ok()?;

    files.retain(|file| file.extension().is_some_and(|extension| extension == "json"));
    files.sort();
    files.iter().map(|file| run_of(file)).collect::<Option<Vec<_>>>()
  };

  read_all().unwrap_or_default()
}

/// The calls under the testbed's logs folder no run of which has written for the days logs are kept, taken
/// away whole.
pub fn prune_calls(logs: &Path, now: SystemTime) {
  let keep = Duration::from_secs(LANES.numbers.log_keep_days * 24 * 60 * 60);
  let modified = |path: &Path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok();

  for call in std::fs::read_dir(logs.join(CALLS_DIR)).into_iter().flatten().flatten() {
    let call = call.path();
    let records = std::fs::read_dir(&call).into_iter().flatten().flatten().map(|entry| entry.path());
    let newest = records.chain([call.clone()]).filter_map(|path| modified(&path)).max();

    if newest.and_then(|at| now.duration_since(at).ok()).is_some_and(|age| age > keep) {
      let _ = std::fs::remove_dir_all(call);
    }
  }
}
