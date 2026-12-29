//! The runners' seats this machine counts: one lock file a seat, so every run of every checkout together
//! stands no more jobs than the settings allow.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

/// The seats one run holds, given up as this goes.
#[derive(Debug)]
pub struct Seats(Vec<File>);

impl Seats {
  /// Up to `wanted` of the `concurrent` seats under a data root that no one holds; none where none is free.
  pub fn take(data_root: &Path, concurrent: u64, wanted: u64) -> Option<Self> {
    let mut held = Vec::new();

    for at in 0..concurrent {
      if held.len() as u64 >= wanted {
        break;
      }

      if let Some(file) = seat(data_root, at) {
        held.push(file);
      }
    }

    (!held.is_empty()).then_some(Self(held))
  }

  pub fn count(&self) -> u64 {
    self.0.len() as u64
  }

  /// How many of the seats are held now.
  pub fn held(data_root: &Path, concurrent: u64) -> u64 {
    (0..concurrent)
      .filter(|at| file(data_root, *at).exists() && seat(data_root, *at).is_none())
      .count() as u64
  }
}

fn file(data_root: &Path, at: u64) -> PathBuf {
  data_root.join("locks").join(format!("runner-seat-{at}.lock"))
}

// The seat locked, none where another holds it.
fn seat(data_root: &Path, at: u64) -> Option<File> {
  let path = file(data_root, at);

  std::fs::create_dir_all(path.parent()?).ok()?;

  let file = OpenOptions::new().create(true).truncate(false).write(true).open(path).ok()?;

  file.try_lock().ok()?;

  Some(file)
}
