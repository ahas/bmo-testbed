//! A content's length and SHA-256, read off a stream a chunk at a time.

use std::io::Read;
use std::path::Path;

use sha2::{Digest as _, Sha256};

/// A file's or a stream's length and SHA-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest {
  pub size: u64,
  pub sha256: String,
}

/// A stream read whole.
pub fn digest_of(mut stream: impl Read) -> std::io::Result<Digest> {
  let mut hasher = Sha256::new();
  let mut size = 0u64;
  let mut chunk = vec![0u8; 1 << 20];

  loop {
    let read = stream.read(&mut chunk)?;

    if read == 0 {
      break;
    }

    hasher.update(&chunk[..read]);
    size += read as u64;
  }

  Ok(Digest {
    size,
    sha256: format!("{:x}", hasher.finalize()),
  })
}

/// A file's SHA-256, none where it does not read.
pub fn file_sha256(path: &Path) -> Option<String> {
  std::fs::File::open(path).and_then(digest_of).ok().map(|digest| digest.sha256)
}
