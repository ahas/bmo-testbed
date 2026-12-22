//! Reading at a pace, dropping what was read from the page cache.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::{FileExt as _, OpenOptionsExt as _};
use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};

use crate::policy::DEDUPE;

/// How fast a run reads; no rate reads unpaced.
pub struct Pace {
  rate: Option<u64>,
  due: Instant,
}

impl Pace {
  pub fn new(rate: Option<u64>) -> Self {
    Self {
      rate,
      due: Instant::now(),
    }
  }

  fn took(&mut self, bytes: usize) {
    let Some(rate) = self.rate else {
      return;
    };
    let now = Instant::now();

    self.due = self.due.max(now) + Duration::from_secs_f64(bytes as f64 / rate as f64);
    std::thread::sleep(self.due.saturating_duration_since(now));
  }
}

/// A file opened to be read, never through a symbolic link nor waiting on another's lease.
pub fn open(path: &Path) -> io::Result<File> {
  OpenOptions::new()
    .read(true)
    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
    .open(path)
}

fn chunk(file: &File, offset: u64, into: &mut [u8]) -> io::Result<usize> {
  let mut filled = 0;

  while filled < into.len() {
    let read = file.read_at(&mut into[filled..], offset + filled as u64)?;

    if read == 0 {
      break;
    }

    filled += read;
  }

  // SAFETY: the descriptor is the open file's own; the advice touches no memory of this process. A file
  // system that takes no advice keeps the pages, which changes nothing read.
  unsafe {
    libc::posix_fadvise(file.as_raw_fd(), offset.cast_signed(), filled as i64, libc::POSIX_FADV_DONTNEED);
  }

  Ok(filled)
}

pub fn sha256(file: &File, pace: &mut Pace) -> io::Result<[u8; 32]> {
  let mut hasher = Sha256::new();
  let mut held = vec![0; DEDUPE.numbers.chunk_bytes];
  let mut offset = 0;

  loop {
    let read = chunk(file, offset, &mut held)?;

    if read == 0 {
      return Ok(hasher.finalize().into());
    }

    hasher.update(&held[..read]);
    offset += read as u64;
    pace.took(read);
  }
}

/// Whether two files hold the same bytes; `go_on` is asked between chunks, and a no ends the reading as
/// not the same.
pub fn same_bytes(one: &File, other: &File, pace: &mut Pace, go_on: &dyn Fn() -> bool) -> io::Result<bool> {
  let mut left = vec![0; DEDUPE.numbers.chunk_bytes];
  let mut right = vec![0; DEDUPE.numbers.chunk_bytes];
  let mut offset = 0;

  while go_on() {
    let read = chunk(one, offset, &mut left)?;

    if read != chunk(other, offset, &mut right)? || left[..read] != right[..read] {
      return Ok(false);
    }

    if read == 0 {
      return Ok(true);
    }

    offset += read as u64;
    pace.took(read * 2);
  }

  Ok(false)
}
