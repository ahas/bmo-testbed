//! How long each test file ran and what it took (docs/testbed.md, 「The lanes」), kept by its repository and its
//! path from the checkout's top, whatever checkout and command ran it, and read off a runner's time report.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::command_record::{prune, write_record};
use crate::declaration::Repository;
use crate::digest::digest_of;
use crate::languages::{LANGUAGES, Language, timed_command_of};
use crate::policy::lanes::LANES;
use crate::queue::now_ms;
use crate::short_run::usual_seconds;
use crate::turn::Env;
use crate::verb::data_root_of;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct FileRun {
  seconds: f64,
  /// The peak of the command that ran the file, where it was measured.
  bytes: Option<u64>,
  /// The command ran this file alone.
  alone: bool,
  ended: i64,
}

#[derive(Serialize, Deserialize)]
struct Kept {
  repository: String,
  file: String,
  runs: Vec<FileRun>,
}

/// What a test file's kept runs say of its next one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnownFile {
  pub seconds: f64,
  pub bytes: Option<u64>,
}

/// One file's run to keep: its path from the folder it ran in, and its seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct FileSeconds {
  pub file: String,
  pub seconds: f64,
}

/// The records of the files run from one folder of a checkout.
pub struct FileRecords {
  folder: PathBuf,
  repository: String,
  top: PathBuf,
  dir: PathBuf,
}

impl FileRecords {
  /// The records for files named from `dir`; none where `env` names no data root or the checkout's declaration
  /// does not read.
  pub fn of(env: &Env, dir: &Path) -> Option<Self> {
    let folder = data_root_of(env).ok()?.join("testbed").join("file-runs");
    let read = Repository::read(dir).ok()?;

    Some(Self {
      folder,
      repository: read.name(),
      top: read.root.canonicalize().ok()?,
      dir: dir.to_path_buf(),
    })
  }

  // The file's path from the checkout's top and its record; none for a file that is not inside the checkout.
  fn record(&self, file: &str) -> Option<(String, PathBuf)> {
    let path = self.dir.join(file).canonicalize().ok()?;
    let from_top = path.strip_prefix(&self.top).ok()?.to_string_lossy().into_owned();
    let digest = digest_of(format!("{}\0{from_top}", self.repository).as_bytes()).ok()?.sha256;

    Some((from_top, self.folder.join(digest)))
  }

  // A record that does not read is no record.
  fn runs(record: &Path) -> Vec<FileRun> {
    std::fs::read_to_string(record)
      .ok()
      .and_then(|text| serde_json::from_str::<Kept>(&text).ok())
      .map_or_else(Vec::new, |kept| kept.runs)
  }

  /// The usual time of the file's kept runs, and the largest peak of its last runs alone; where it was never
  /// measured alone, the smallest peak of the commands that held it. None for a file never run.
  pub fn known(&self, file: &str) -> Option<KnownFile> {
    let runs = Self::runs(&self.record(file)?.1);
    let recent = LANES.short_runs.recent_file_runs;
    let seconds = usual_seconds(runs.iter().map(|run| run.seconds))?;
    let alone = runs.iter().rev().filter(|run| run.alone).filter_map(|run| run.bytes).take(recent).max();

    Some(KnownFile {
      seconds,
      bytes: alone.or_else(|| runs.iter().filter_map(|run| run.bytes).min()),
    })
  }

  /// What a file never run is taken for: a high one of the usual times of the files of its folder that have run,
  /// its memory unknown. None where none of them has, or the file is not there.
  pub fn alike(&self, file: &str) -> Option<KnownFile> {
    let path = self.dir.join(file);

    path.is_file().then_some(())?;

    let mut seconds: Vec<f64> = std::fs::read_dir(path.parent()?)
      .ok()?
      .flatten()
      .filter_map(|beside| self.record(&beside.path().to_string_lossy()))
      .filter_map(|(_, record)| usual_seconds(Self::runs(&record).iter().map(|run| run.seconds)))
      .collect();

    seconds.sort_unstable_by(f64::total_cmp);

    let at = (seconds.len() * LANES.short_runs.unknown_file_percent).div_ceil(100);

    Some(KnownFile {
      seconds: *seconds.get(at.checked_sub(1)?)?,
      bytes: None,
    })
  }

  /// One command's files kept, `bytes` its peak and `alone` whether it ran one file only.
  pub fn keep(&self, files: &[FileSeconds], bytes: Option<u64>, alone: bool) {
    let ended = now_ms();

    for one in files {
      let Some((file, record)) = self.record(&one.file) else { continue };
      let mut runs = Self::runs(&record);

      runs.push(FileRun {
        seconds: one.seconds,
        bytes,
        alone,
        ended,
      });

      let past = runs.len().saturating_sub(LANES.short_runs.kept_file_runs);
      let kept = Kept {
        repository: self.repository.clone(),
        file,
        runs: runs.split_off(past),
      };

      if let Ok(text) = serde_json::to_string(&kept) {
        write_record(&record, &text);
      }
    }

    prune(&self.folder, LANES.memory_gate.keep_days, SystemTime::now());
  }
}

/// A test run's time report, asked of its runner for one start of the command and taken away when dropped.
pub struct TimeReport {
  language: &'static dyn Language,
  command: Vec<String>,
  report: PathBuf,
  records: FileRecords,
}

impl TimeReport {
  /// The report for `command` run in `dir`; none where no runner writes one or there is nowhere to keep it.
  pub fn of(env: &Env, dir: &Path, command: &[String]) -> Option<Self> {
    static REPORTS: AtomicU64 = AtomicU64::new(0);

    let folder = data_root_of(env).ok()?.join("testbed").join("reports");
    let name = format!("{}-{}.xml", std::process::id(), REPORTS.fetch_add(1, Ordering::Relaxed));
    let report = std::path::absolute(folder.join(name)).ok()?;
    let (language, command) = timed_command_of(&LANGUAGES, command, &report)?;
    let records = FileRecords::of(env, dir)?;

    std::fs::create_dir_all(&folder).ok()?;

    Some(Self {
      language,
      command,
      report,
      records,
    })
  }

  /// The command to start, which writes the report.
  pub fn command(&self) -> &[String] {
    &self.command
  }

  /// The ended run's files kept, `bytes` its peak; nothing where it wrote no report.
  pub fn keep(self, bytes: Option<u64>) {
    let Ok(text) = std::fs::read_to_string(&self.report) else { return };
    let reported = self.language.reported_files(&text);
    let alone = reported.len() == 1;
    let timed: Vec<FileSeconds> = reported
      .into_iter()
      .filter_map(|one| {
        Some(FileSeconds {
          seconds: one.seconds?,
          file: one.file,
        })
      })
      .collect();

    self.records.keep(&timed, bytes, alone);
  }
}

impl Drop for TimeReport {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.report);
  }
}
