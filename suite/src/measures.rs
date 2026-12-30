//! The files a change took past the measure of a file's length, or grew further past it (docs/checks.md,
//! 「The change check」). Generated files and somebody else's code are left out.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

use bmo_testbed_core::policy::measures::MEASURES;

use crate::files::submodule_paths;
use crate::quick::files::{is_recorded, under};
use crate::quick::language::is_code;
use crate::workspace::git_lines;

/// A file past the measure that holds more lines than it did at the change's base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrownFile {
  pub path: String,
  pub lines: usize,
  pub before: usize,
}

// Lines as they stand in the bytes, blank ones counted, a last line with no newline too.
fn line_count(bytes: &[u8]) -> usize {
  bytes.split_inclusive(|byte| *byte == b'\n').count()
}

pub(crate) fn marked_generated(bytes: &[u8]) -> bool {
  let left_out = &MEASURES.left_out;

  bytes.split_inclusive(|byte| *byte == b'\n').take(left_out.head_lines).any(|line| {
    let line = String::from_utf8_lossy(line).to_lowercase();

    left_out.generated_marks.iter().any(|mark| line.contains(mark.as_str()))
  })
}

// What git printed, byte for byte.
pub(crate) fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
  let done = Command::new("git")
    .args(args)
    .current_dir(root)
    .stdin(Stdio::null())
    .output()
    .map_err(|why| format!("git {}: {why}", args.join(" ")))?;

  if !done.status.success() {
    return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&done.stderr).trim()));
  }

  Ok(done.stdout)
}

// The path each renamed file had at `since`, by the path it has now.
fn renamed_since(root: &Path, since: &str) -> Result<HashMap<String, String>, String> {
  let listed = git_bytes(root, &["diff", "-M", "--diff-filter=R", "--name-status", "-z", since])?;
  let listed = String::from_utf8_lossy(&listed);
  let mut words = listed.split('\0');
  let mut renamed = HashMap::new();

  while let (Some(_status), Some(old), Some(new)) = (words.next(), words.next(), words.next()) {
    renamed.insert(new.to_owned(), old.to_owned());
  }

  Ok(renamed)
}

// The lines a path held at `since`, none where it did not stand there.
fn lines_at(root: &Path, since: &str, path: &str) -> Result<usize, String> {
  if git_lines(root, &["ls-tree", "--name-only", since, "--", path])?.is_empty() {
    return Ok(0);
  }

  Ok(line_count(&git_bytes(root, &["show", &format!("{since}:{path}")])?))
}

// Whether a path holds somebody else's words or code, which no measure reads: recorded input, a vendored folder
// or a submodule.
pub(crate) fn left_out_path(path: &str, submodules: &[String]) -> bool {
  is_recorded(path)
    || MEASURES.left_out.vendored_folders.iter().any(|folder| under(path, folder))
    || submodules.iter().any(|sub| Path::new(path).starts_with(sub))
}

/// The code files among `changed` that hold more lines than the measure and more than they did at `since`,
/// the longest first; none where `since` is no commit this checkout's history holds, since nothing says
/// then what the change grew.
pub fn grown_files(root: &Path, since: &str, changed: &[String]) -> Result<Vec<GrownFile>, String> {
  if git_lines(root, &["rev-parse", "--verify", "--quiet", &format!("{since}^{{commit}}")]).is_err() {
    return Ok(Vec::new());
  }

  let submodules = submodule_paths(root);
  let long: Vec<(&String, usize)> = changed
    .iter()
    .filter(|path| is_code(path) && !left_out_path(path, &submodules))
    .filter_map(|path| {
      let bytes = std::fs::read(root.join(path)).ok()?;
      let lines = line_count(&bytes);

      (lines > MEASURES.numbers.file_lines && !marked_generated(&bytes)).then_some((path, lines))
    })
    .collect();

  if long.is_empty() {
    return Ok(Vec::new());
  }

  let renamed = renamed_since(root, since)?;
  let mut grown = Vec::new();

  for (path, lines) in long {
    let before = lines_at(root, since, renamed.get(path).unwrap_or(path))?;

    if lines > before {
      grown.push(GrownFile {
        path: path.clone(),
        lines,
        before,
      });
    }
  }

  grown.sort_by_key(|one| (Reverse(one.lines), one.path.clone()));
  Ok(grown)
}
