//! `identity`: a unit's identity key made where the account service reads it (docs/boundary.md, 「`identity`」),
//! and left as it is where it stands.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_install::declaration::Encoding;
use bmo_testbed_install::run::write_whole;
use serde_json::json;

use crate::said::Said;
use crate::words::IdentityArgs;

/// The folder under the data root whose files are the identity keys, one for each namespace.
const FOLDER: &str = "env/identity";

/// The file the key of `namespace` stands in under `data_root`.
pub fn key_file(data_root: &Path, namespace: &str) -> PathBuf {
  data_root.join(FOLDER).join(format!("{namespace}.token"))
}

fn random(bytes: usize) -> Result<Vec<u8>, String> {
  let mut out = vec![0; bytes];

  std::fs::File::open("/dev/urandom")
    .and_then(|mut source| source.read_exact(&mut out))
    .map_err(|why| why.to_string())?;
  Ok(out)
}

/// The key of the namespace `args` names made under `data_root`: 0 where it was made or already stands, and
/// then a key that stands is not read or rewritten; 1 where it could not be written.
pub fn identity(args: &IdentityArgs, data_root: &Path) -> Said {
  let said = &VERBS.identity;
  let path = key_file(data_root, &args.namespace);
  let shown = path.display().to_string();
  let marks = [("namespace", args.namespace.as_str()), ("path", shown.as_str())];
  let answer = |made: bool, line: String| Said {
    out: vec![if args.json { json!({ "made": made, "path": shown }).to_string() } else { line }],
    ..Said::default()
  };

  if path.exists() {
    return answer(false, fill_marks(&said.stands, &marks));
  }

  let written = random(INSTALL.numbers.token_bytes).and_then(|bytes| {
    let text = Encoding::Hex.text(&INSTALL.token.prefix, &bytes);

    write_whole(&path, &format!("{text}\n"), 0o600)
  });

  match written {
    Ok(()) => answer(true, fill_marks(&said.made, &marks)),
    Err(why) => Said {
      err: vec![fill_marks(&said.unreadable, &[marks[0], marks[1], ("why", &why)])],
      code: 1,
      ..Said::default()
    },
  }
}
