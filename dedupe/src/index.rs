//! The index under the testbed's data folder: the hash of each file read, the mode a file had before its
//! write bits were taken, and the temporary names a merge has standing. A mode and a temporary name are
//! committed before the change they describe, so a run cut short loses neither.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::fill_shown;
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::policy::DEDUPE;
use crate::survey::Identity;

const SCHEMA: &str = "
  CREATE TABLE IF NOT EXISTS hashes (
    dev INTEGER, ino INTEGER, size INTEGER, mtime_ns INTEGER, sha256 BLOB NOT NULL,
    PRIMARY KEY (dev, ino)
  );
  CREATE TABLE IF NOT EXISTS guarded (
    dev INTEGER, ino INTEGER, birth_ns INTEGER, mode INTEGER NOT NULL,
    PRIMARY KEY (dev, ino)
  );
  CREATE TABLE IF NOT EXISTS pending (
    temporary BLOB PRIMARY KEY, path BLOB NOT NULL,
    keeper_dev INTEGER, keeper_ino INTEGER, loser_dev INTEGER, loser_ino INTEGER
  );
";

/// A temporary name a merge made: the path it was made for, and the inodes of the two sides.
#[derive(Debug, Clone)]
pub struct Pending {
  pub temporary: PathBuf,
  pub path: PathBuf,
  pub keeper: (u64, u64),
  pub loser: (u64, u64),
}

/// The mode a file had, and its birth, which tells it from a later file on its inode.
#[derive(Debug, Clone, Copy)]
pub struct Guarded {
  pub id: Identity,
  pub birth_ns: Option<i64>,
  pub mode: u32,
}

pub struct Index {
  connection: Connection,
  path: PathBuf,
}

/// Where the index stands under a data root.
pub fn index_path(data_root: &Path) -> PathBuf {
  data_root.join("testbed").join(&DEDUPE.names.index_dir).join(&DEDUPE.names.index_file)
}

fn failure(path: &Path, why: &dyn std::fmt::Display) -> String {
  fill_shown(&DEDUPE.words.index_failed, &[("path", &path.display()), ("why", why)])
}

// SQLite's integers are signed: a device or inode number is kept bit for bit.
fn signed(number: u64) -> i64 {
  number.cast_signed()
}

fn bytes(path: &Path) -> &[u8] {
  path.as_os_str().as_bytes()
}

impl Index {
  pub fn open(path: &Path) -> Result<Self, String> {
    if let Some(folder) = path.parent() {
      std::fs::create_dir_all(folder).map_err(|why| failure(path, &why))?;
    }

    let connection = Connection::open(path).map_err(|why| failure(path, &why))?;
    connection.execute_batch(SCHEMA).map_err(|why| failure(path, &why))?;

    Ok(Self {
      connection,
      path: path.to_owned(),
    })
  }

  fn write(&self, sql: &str, values: impl rusqlite::Params) -> Result<(), String> {
    self.connection.execute(sql, values).map(drop).map_err(|why| failure(&self.path, &why))
  }

  pub fn hash(&self, id: &Identity) -> Result<Option<[u8; 32]>, String> {
    self
      .connection
      .query_row(
        "SELECT sha256 FROM hashes WHERE dev = ?1 AND ino = ?2 AND size = ?3 AND mtime_ns = ?4",
        params![signed(id.dev), signed(id.ino), signed(id.size), id.mtime_ns],
        |row| row.get(0),
      )
      .optional()
      .map_err(|why| failure(&self.path, &why))
  }

  pub fn keep_hash(&self, id: &Identity, sha256: &[u8; 32]) -> Result<(), String> {
    self.write(
      "INSERT OR REPLACE INTO hashes VALUES (?1, ?2, ?3, ?4, ?5)",
      params![signed(id.dev), signed(id.ino), signed(id.size), id.mtime_ns, sha256],
    )
  }

  pub fn guarded(&self, id: &Identity) -> Result<Option<Guarded>, String> {
    self
      .connection
      .query_row(
        "SELECT birth_ns, mode FROM guarded WHERE dev = ?1 AND ino = ?2",
        params![signed(id.dev), signed(id.ino)],
        |row| {
          Ok(Guarded {
            id: *id,
            birth_ns: row.get(0)?,
            mode: row.get(1)?,
          })
        },
      )
      .optional()
      .map_err(|why| failure(&self.path, &why))
  }

  pub fn keep_mode(&self, guarded: &Guarded) -> Result<(), String> {
    self.write(
      "INSERT OR REPLACE INTO guarded VALUES (?1, ?2, ?3, ?4)",
      params![signed(guarded.id.dev), signed(guarded.id.ino), guarded.birth_ns, guarded.mode],
    )
  }

  pub fn forget_mode(&self, id: &Identity) -> Result<(), String> {
    self.write(
      "DELETE FROM guarded WHERE dev = ?1 AND ino = ?2",
      params![signed(id.dev), signed(id.ino)],
    )
  }

  pub fn keep_pending(&self, one: &Pending) -> Result<(), String> {
    self.write(
      "INSERT OR REPLACE INTO pending VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
      params![
        bytes(&one.temporary),
        bytes(&one.path),
        signed(one.keeper.0),
        signed(one.keeper.1),
        signed(one.loser.0),
        signed(one.loser.1)
      ],
    )
  }

  pub fn forget_pending(&self, temporary: &Path) -> Result<(), String> {
    self.write("DELETE FROM pending WHERE temporary = ?1", params![bytes(temporary)])
  }

  pub fn pending(&self) -> Result<Vec<Pending>, String> {
    let path = |held: Vec<u8>| PathBuf::from(OsString::from_vec(held));
    let inode = |row: &rusqlite::Row<'_>, at: usize| {
      Ok::<_, rusqlite::Error>((
        row.get::<_, i64>(at)?.cast_unsigned(),
        row.get::<_, i64>(at + 1)?.cast_unsigned(),
      ))
    };

    self
      .connection
      .prepare("SELECT temporary, path, keeper_dev, keeper_ino, loser_dev, loser_ino FROM pending")
      .and_then(|mut statement| {
        statement
          .query_map([], |row| {
            Ok(Pending {
              temporary: path(row.get(0)?),
              path: path(row.get(1)?),
              keeper: inode(row, 2)?,
              loser: inode(row, 4)?,
            })
          })?
          .collect()
      })
      .map_err(|why| failure(&self.path, &why))
  }
}
