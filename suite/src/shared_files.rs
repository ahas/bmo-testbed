//! Files build directories share by hard link: which they are, and what removing some paths frees.

use std::collections::HashMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use crate::prune::walk;

/// Whether the file is one build directories share: several links and nobody to write it.
pub(crate) fn is_shared(held: &Metadata) -> bool {
  held.is_file() && held.nlink() >= 2 && held.mode() & 0o222 == 0
}

/// The files under some paths, each with how many of them link it, its links and its allocated size. The paths
/// added must not overlap.
#[derive(Debug, Default)]
pub(crate) struct Walked(HashMap<(u64, u64), (u64, u64, u64)>);

impl Walked {
  pub fn add(&mut self, path: &Path) {
    walk(path, &mut |_, held| {
      if held.is_file() {
        self
          .0
          .entry((held.dev(), held.ino()))
          .or_insert((0, held.nlink(), held.blocks() * 512))
          .0 += 1;
      }
    });
  }

  pub fn is_empty(&self) -> bool {
    self.0.is_empty()
  }

  /// The disk the files hold, whoever else links them.
  pub fn bytes(&self) -> u64 {
    self.0.values().map(|(_, _, bytes)| bytes).sum()
  }

  /// The disk removing the paths frees: the files none of whose links stands elsewhere.
  pub fn freed(&self) -> u64 {
    self
      .0
      .values()
      .filter(|(walked, links, _)| walked >= links)
      .map(|(_, _, bytes)| bytes)
      .sum()
  }
}
