//! Where the commands of a shell line run, and the text of the package script one of them names, for the
//! `classify` verb (docs/testbed.md, 「A shell hook sends a harness's heavy command to it」). A folder is none
//! where the line does not tell it.

use std::path::{Path, PathBuf};

use bmo_testbed_core::languages::ScriptCall;

const PACKAGE_MANIFEST: &str = "package.json";

// The folder `path` names from `from`, where the line spells it out and it stands.
fn entered(from: Option<&Path>, path: &str) -> Option<PathBuf> {
  if path == "-" || path.contains(['$', '`', '~', '*']) {
    return None;
  }

  let path = Path::new(path);
  let joined = if path.is_absolute() { path.to_path_buf() } else { from?.join(path) };

  joined.canonicalize().ok().filter(|folder| folder.is_dir())
}

/// The folder a `cd` or a `pushd` handed `args` leads to from `from`.
pub fn moved(from: Option<&Path>, args: &[String]) -> Option<PathBuf> {
  let mut paths = args.iter().filter(|word| *word == "-" || !word.starts_with('-'));

  match (paths.next(), paths.next()) {
    (Some(path), None) => entered(from, path),
    _ => None,
  }
}

/// The script's text in the nearest manifest at or above the folder it runs in, and that manifest's folder;
/// none where the folder is not known or that manifest holds no such script.
pub fn script_text(call: &ScriptCall, from: Option<&Path>) -> Option<(String, PathBuf)> {
  let mut folder = from.map(Path::to_path_buf);

  for named in call.folders.as_ref()? {
    folder = entered(folder.as_deref(), named);
  }

  let folder = folder?;
  let owner = folder.ancestors().find(|one| one.join(PACKAGE_MANIFEST).is_file())?;
  let text = std::fs::read_to_string(owner.join(PACKAGE_MANIFEST)).ok()?;
  let manifest: serde_json::Value = serde_json::from_str(&text).ok()?;
  let script = manifest.get("scripts")?.get(&call.name)?.as_str()?;

  Some((script.to_owned(), owner.to_path_buf()))
}
