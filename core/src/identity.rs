//! The identity keys of the units, as the account service reads them (docs/boundary.md, 「`identity`」), and the
//! testbed's own key, which it calls other units under.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::policy::fill_marks;
use crate::policy::verbs::VERBS;

/// The folder under the data root whose files are the identity keys, one for each namespace.
const FOLDER: &str = "env/identity";

/// The file the key of `namespace` stands in under `data_root`.
pub fn key_file(data_root: &Path, namespace: &str) -> PathBuf {
  data_root.join(FOLDER).join(format!("{namespace}.token"))
}

/// The key of `namespace` as it stands under `data_root`, or the line saying where it is not.
pub fn key(data_root: &Path, namespace: &str) -> Result<String, String> {
  let path = key_file(data_root, namespace);

  match std::fs::read_to_string(&path).map(|text| text.trim().to_owned()) {
    Ok(key) if !key.is_empty() => Ok(key),
    _ => Err(fill_marks(
      &VERBS.identity.missing,
      &[("namespace", namespace), ("path", &path.to_string_lossy())],
    )),
  }
}

/// Whether an answer of `status` refuses the credential it was asked with: the answer of a unit that does not take
/// the testbed's key, which the verbs that still hold the old token ask again with.
pub fn refuses_credential(status: u16) -> bool {
  VERBS.identity.credential_refusals.contains(&status)
}

/// The key the testbed calls other units under: the key of the namespace it keeps its own objects under.
pub fn own_key(data_root: &Path) -> Result<String, String> {
  key(data_root, &VERBS.identity.own_namespace)
}

/// `bytes` bytes of the kernel's randomness.
pub fn random(bytes: usize) -> Result<Vec<u8>, String> {
  let mut out = vec![0; bytes];

  std::fs::File::open("/dev/urandom")
    .and_then(|mut source| source.read_exact(&mut out))
    .map_err(|why| why.to_string())?;
  Ok(out)
}
