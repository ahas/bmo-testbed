//! One whole run: what an earlier run left standing is taken down, the files are surveyed and read, each
//! group of identical files is merged into one, shared files are guarded and files down to one name get
//! their mode back. A dry run reads and counts, and changes no file.

use std::collections::BTreeMap;
use std::time::SystemTime;

use bmo_testbed_core::policy::fill_shown;

use crate::index::Index;
use crate::merge::{self, Side};
use crate::policy::DEDUPE;
use crate::read::{self, Pace};
use crate::settings::Plan;
use crate::survey::{Identity, Inode, WRITE_BITS, survey};

/// One set's files and the bytes they take on disk before and after, an inode counted once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetCount {
  pub name: String,
  pub files: usize,
  pub bytes_before: u64,
  /// What a dry run expects, and what a run came to.
  pub bytes_after: u64,
}

#[derive(Debug, Default)]
pub struct Report {
  pub sets: Vec<SetCount>,
  /// How many files this run read to hash.
  pub hashed: usize,
  pub failed: Vec<String>,
}

// Files that may share one inode: the same bytes under the same owner, group, read bits and access list.
type Alike<'a> = (u64, u64, [u8; 32], u32, u32, u32, &'a [u8]);

/// The hash of an eligible file, read only where the index has none for it as it is; none where the file
/// is gone or changed.
fn hash_of(
  inode: &Inode,
  index: &Index,
  pace: &mut Pace,
  report: &mut Report,
) -> Result<Option<[u8; 32]>, String> {
  if let Some(held) = index.hash(&inode.id)? {
    return Ok(Some(held));
  }

  let path = &inode.names[0];
  let read = read::open(path).and_then(|file| {
    let sha256 = read::sha256(&file, pace)?;

    Ok((Identity::of(&file.metadata()?) == inode.id).then_some(sha256))
  });

  match read {
    Ok(Some(sha256)) => {
      report.hashed += 1;
      index.keep_hash(&inode.id, &sha256)?;

      Ok(Some(sha256))
    }
    Ok(None) => Ok(None),
    Err(why) if matches!(why.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::WouldBlock) => {
      Ok(None)
    }
    Err(why) => {
      report
        .failed
        .push(fill_shown(&DEDUPE.words.file_failed, &[("path", &path.display()), ("why", &why)]));

      Ok(None)
    }
  }
}

/// The group split so each part may become one inode: files keeping their times go with those of the same
/// time, and the rest join the largest part.
fn parts(group: Vec<&Inode>) -> Vec<Vec<&Inode>> {
  let (timed, free): (Vec<_>, Vec<_>) = group.into_iter().partition(|one| one.keep_times);
  let mut by_time: BTreeMap<i64, Vec<&Inode>> = BTreeMap::new();

  for one in timed {
    by_time.entry(one.id.mtime_ns).or_default().push(one);
  }

  let mut parts: Vec<Vec<&Inode>> = by_time.into_values().collect();

  match parts.iter_mut().max_by_key(|part| part.len()) {
    Some(largest) => largest.extend(free),
    None => parts.push(free),
  }

  parts
}

/// The part's inode the others merge into: one keeping its time where any does, then the one with the most
/// names, so the fewest move.
fn keeper<'a>(part: &[&'a Inode]) -> Option<&'a Inode> {
  part
    .iter()
    .copied()
    .max_by_key(|one| (one.keep_times, one.nlink, std::cmp::Reverse(one.id)))
}

pub fn pass(
  plan: &Plan,
  index: &Index,
  now: SystemTime,
  pace: &mut Pace,
  dry_run: bool,
) -> Result<Report, String> {
  let mut report = Report::default();

  if !dry_run {
    for left in index.pending()? {
      if let Err(why) = merge::unwind(&left, index) {
        report.failed.push(why);
      }
    }
  }

  let found = survey(plan);

  report.failed.extend(found.failed);
  report.sets = plan
    .sets
    .iter()
    .map(|set| SetCount {
      name: set.name.clone(),
      files: 0,
      bytes_before: 0,
      bytes_after: 0,
    })
    .collect();

  for inode in &found.inodes {
    let count = &mut report.sets[inode.set];

    count.files += inode.names.len();
    count.bytes_before += inode.id.size;
    count.bytes_after += inode.id.size;
  }

  let eligible: Vec<&Inode> = found.inodes.iter().filter(|one| one.eligible(now)).collect();
  let mut by_size: BTreeMap<(u64, u64), Vec<&Inode>> = BTreeMap::new();

  for inode in &eligible {
    by_size.entry((inode.id.dev, inode.id.size)).or_default().push(inode);
  }

  let mut alike: BTreeMap<Alike<'_>, Vec<&Inode>> = BTreeMap::new();

  for one in by_size.into_values().filter(|same| same.len() > 1).flatten() {
    let Some(sha256) = hash_of(one, index, pace, &mut report)? else {
      continue;
    };
    let key = (
      one.id.dev,
      one.id.size,
      sha256,
      one.uid,
      one.gid,
      one.mode & !WRITE_BITS,
      one.acl.as_slice(),
    );

    alike.entry(key).or_default().push(one);
  }

  for part in alike.into_values().flat_map(parts) {
    let Some(kept) = keeper(&part) else {
      continue;
    };

    for loser in part.iter().filter(|one| !one.id.same_inode(&kept.id)) {
      let freed = dry_run || {
        let side = Side {
          path: &kept.names[0],
          id: kept.id,
        };

        match merge::merge(side, loser.id, &loser.names, index, pace, &mut |_, _| {}) {
          Ok(merged) => merged.freed,
          Err(why) => {
            report.failed.push(why);
            false
          }
        }
      };

      if freed {
        report.sets[loser.set].bytes_after -= loser.id.size;
      }
    }
  }

  if dry_run {
    return Ok(report);
  }

  for inode in eligible.iter().filter(|one| one.nlink > 1 && one.mode & WRITE_BITS != 0) {
    // A file this run merged away no longer stands at its names, and the guard passes it over.
    let side = Side {
      path: &inode.names[0],
      id: inode.id,
    };

    if let Err(why) = merge::guard(side, index) {
      report.failed.push(why);
    }
  }

  for path in found.inodes.iter().flat_map(|one| &one.names) {
    if let Err(why) = merge::restore(path, index) {
      report.failed.push(why);
    }
  }

  Ok(report)
}
