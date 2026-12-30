//! A root folder of files to merge, its index, and settings over it. Time is passed in: a run asked for
//! later than the files' modification reads them as rested, with no wait.

use std::fs::{File, FileTimes, Permissions};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bmo_testbed_dedupe::index::Index;
use bmo_testbed_dedupe::merge::Side;
use bmo_testbed_dedupe::pass::{Report, pass};
use bmo_testbed_dedupe::read::Pace;
use bmo_testbed_dedupe::settings::{Plan, SetSettings, Settings};
use bmo_testbed_dedupe::survey::Identity;

pub struct Ground {
  pub dir: tempfile::TempDir,
  pub root: PathBuf,
  pub index: Index,
}

pub fn set(files: &[&str], settle_minutes: u64, keep_times: bool) -> SetSettings {
  SetSettings {
    files: files.iter().map(|one| (*one).to_owned()).collect(),
    settle_minutes,
    keep_times,
  }
}

/// How long a wait on a condition goes before its test fails, saying what it waited for.
pub const PATIENCE: Duration = Duration::from_secs(240);

/// Bytes long enough to be merged, the same for the same letter.
pub fn body(letter: u8) -> Vec<u8> {
  vec![letter; 8192]
}

/// A moment after every file written so far has rested for an hour.
pub fn later() -> SystemTime {
  SystemTime::now() + Duration::from_secs(3600)
}

pub fn mode(path: &Path) -> u32 {
  std::fs::metadata(path).unwrap().mode() & 0o7777
}

pub fn ino(path: &Path) -> u64 {
  std::fs::metadata(path).unwrap().ino()
}

pub fn names(path: &Path) -> u64 {
  std::fs::metadata(path).unwrap().nlink()
}

pub fn set_mode(path: &Path, mode: u32) {
  std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

pub fn set_modified(path: &Path, when: SystemTime) {
  File::open(path).unwrap().set_times(FileTimes::new().set_modified(when)).unwrap();
}

/// A new file put at a path by rename, as a program replaces one.
pub fn replace(path: &Path, bytes: &[u8]) {
  let beside = path.with_extension("new");

  std::fs::write(&beside, bytes).unwrap();
  std::fs::rename(beside, path).unwrap();
}

pub fn side(path: &Path) -> Side<'_> {
  Side {
    path,
    id: Identity::of(&std::fs::metadata(path).unwrap()),
  }
}

impl Ground {
  pub fn new() -> Self {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");

    std::fs::create_dir(&root).unwrap();

    let index = Index::open(&dir.path().join("index/dedupe.sqlite")).unwrap();

    Self { dir, root, index }
  }

  /// A file under the root, of mode 0o664.
  pub fn file(&self, relative: &str, bytes: &[u8]) -> PathBuf {
    let path = self.root.join(relative);

    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    set_mode(&path, 0o664);

    path
  }

  pub fn plan(&self, sets: Vec<SetSettings>, exclude: &[&str]) -> Plan {
    Plan::of(Settings {
      root: self.root.to_str().unwrap().to_owned(),
      dry_run: false,
      exclude: exclude.iter().map(|one| (*one).to_owned()).collect(),
      set: sets,
    })
    .unwrap()
  }

  pub fn everything(&self) -> Plan {
    self.plan(vec![set(&["**"], 2, false)], &[])
  }

  pub fn run_at(&self, plan: &Plan, now: SystemTime, dry_run: bool) -> Report {
    let report = pass(plan, &self.index, now, &mut Pace::new(None), dry_run).unwrap();

    assert_eq!(report.failed, Vec::<String>::new());

    report
  }

  pub fn run(&self, plan: &Plan) -> Report {
    self.run_at(plan, later(), false)
  }

  /// Whether a temporary name of a merge stands anywhere under the root.
  pub fn temporaries(&self) -> Vec<PathBuf> {
    fn walk(folder: &Path, into: &mut Vec<PathBuf>) {
      for entry in std::fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();

        if entry.file_type().unwrap().is_dir() {
          walk(&entry.path(), into);
        } else if entry.file_name().to_string_lossy().starts_with(".dedupe-") {
          into.push(entry.path());
        }
      }
    }

    let mut found = Vec::new();

    walk(&self.root, &mut found);

    found
  }
}
