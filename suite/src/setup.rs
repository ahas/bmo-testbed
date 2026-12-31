//! A checkout made ready for its checks (docs/checks.md, 「The checkout's setup」): the locked-package
//! install of each project of its own and the declared `[test].setup` steps, run in it where its ready mark
//! does not match it, once however many checks start in it at a time, and judged by what they left in the
//! working tree. The mark stands under the data root, never in the checkout.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::languages::LANGUAGES;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::check::{Step, checkout_names, run_standing};
use crate::check_again::Again;
use crate::static_check::{CheckStep, spawn_step};
use crate::workspace::own_projects;

/// The lines that make a checkout ready, in the order they run: for each project of its own, the install of
/// each declared language whose lockfile stands in the project's folder, then the declared `[test].setup`
/// lines.
pub fn setup_lines(repo: &Repository) -> Vec<String> {
  let languages = repo.declaration.test.languages();
  let mut lines = Vec::new();

  for project in own_projects(repo) {
    for language in &languages {
      if let (Some(command), Some(lockfile)) = (language.install_command(), language.lockfile())
        && repo.root.join(&project.dir).join(lockfile).is_file()
      {
        let dir = shlex::try_quote(&project.dir).expect("a folder that was read holds no NUL");
        let command = shlex::try_join(command.iter().copied()).expect("a language's own words hold no NUL");

        lines.push(fill_marks(&SUITE.setup.install, &[("dir", &dir), ("command", &command)]));
      }
    }
  }

  lines.extend(repo.declaration.test.setup.iter().cloned());
  lines
}

/// A checkout's setup to make ready.
pub struct Readying<'a> {
  pub root: &'a Path,
  /// The setup lines, each run with `sh -c` at the checkout's top, in order.
  pub lines: &'a [String],
  pub data_root: &'a Path,
  /// Whether the steps run even where the mark says the checkout is ready, as `placed --setup` asks.
  pub always: bool,
}

/// How one setup line ended.
pub struct LineEnd {
  pub ok: bool,
  /// How it ended, as a line names it: its exit code or the signal that ended it.
  pub end: String,
  /// What it wrote, where its runner kept it; empty where its output went on as it came.
  pub said: String,
}

/// What making the checkout ready came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ready {
  /// There is no setup line to run.
  Nothing,
  /// The checkout's mark matched it: nothing ran.
  Already,
  /// The steps ran, as many as named, and passed.
  Made(usize),
}

/// Why a checkout could not be made ready: the line saying so, and the last lines of what the failing step
/// wrote, to stand under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotReady {
  pub line: String,
  pub said: Vec<String>,
}

impl NotReady {
  fn alone(line: String) -> Self {
    Self { line, said: vec![] }
  }

  /// The line and, under it, the lines of the step's output, each indented.
  pub fn lines(&self) -> Vec<String> {
    std::iter::once(self.line.clone())
      .chain(self.said.iter().map(|line| format!("  {line}")))
      .collect()
  }
}

// The name a setup line runs under, in its minute line and its fence.
const SETUP_STEP: &str = "setup";

// What the mark keeps: what the checkout's setup was run against, and the paths git ignores that it made,
// which must still stand for the checkout to count as ready.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Mark {
  key: String,
  made: Vec<String>,
}

/// Whether the checkout was made ready once and its mark no longer holds.
pub fn outdated(data_root: &Path, root: &Path, lines: impl FnOnce() -> Vec<String>) -> bool {
  let Some(mark) = read_mark(&kept_files(data_root, root).0) else {
    return false;
  };

  !setup_key(root, &lines()).is_ok_and(|key| holds(&mark, &key, root))
}

/// The checkout made ready: nothing where no setup is declared or its mark matches it; else, holding the
/// checkout's setup lock, the mark read again, and where it still does not match, every step run in order
/// through `run`, the working tree read before and after, and the mark written once they all passed and left
/// nothing but ignored paths behind.
pub fn ready_checkout(readying: &Readying<'_>, run: &dyn Fn(&str) -> LineEnd) -> Result<Ready, NotReady> {
  let words = &SUITE.setup;
  let root = readying.root;
  let shown_root = root.display();
  let unread =
    |why: String| NotReady::alone(fill_shown(&words.unread, &[("root", &shown_root), ("why", &why)]));

  if readying.lines.is_empty() {
    return Ok(Ready::Nothing);
  }

  let key = setup_key(root, readying.lines).map_err(unread)?;
  let (mark_path, lock_path) = kept_files(readying.data_root, root);

  if !readying.always && read_mark(&mark_path).is_some_and(|mark| holds(&mark, &key, root)) {
    return Ok(Ready::Already);
  }

  if let Some(dir) = lock_path.parent() {
    std::fs::create_dir_all(dir).map_err(|why| unread(why.to_string()))?;
  }

  let lock = File::create(&lock_path).map_err(|why| unread(why.to_string()))?;

  lock.lock().map_err(|why| unread(why.to_string()))?;

  // Another check may have made it ready while this one waited for the lock.
  let earlier = read_mark(&mark_path);

  if !readying.always && earlier.as_ref().is_some_and(|mark| holds(mark, &key, root)) {
    return Ok(Ready::Already);
  }

  let before = TreeState::read(root).map_err(unread)?;

  for line in readying.lines {
    let ended = run(line);

    if !ended.ok {
      let shown = SUITE.numbers.check_shown_lines;
      let lines: Vec<&str> = ended.said.lines().filter(|line| !line.trim().is_empty()).collect();
      let said = lines[lines.len().saturating_sub(shown)..]
        .iter()
        .map(|line| (*line).to_owned())
        .collect();

      return Err(NotReady {
        line: fill_shown(&words.failed, &[("command", &line), ("end", &ended.end), ("root", &shown_root)]),
        said,
      });
    }
  }

  let after = TreeState::read(root).map_err(unread)?;
  let changed: Vec<&String> = after.seen.difference(&before.seen).collect();

  if !changed.is_empty() {
    let paths = changed.iter().map(|path| path.as_str()).collect::<Vec<_>>().join(&words.joiner);

    return Err(NotReady::alone(fill_shown(&words.dirtied, &[("root", &shown_root), ("paths", &paths)])));
  }

  // What the setup made is what is ignored now and was not before, and what an earlier setup made that still
  // stands, since a setup run over its own output makes nothing new.
  let mut made: BTreeSet<String> = after.ignored.difference(&before.ignored).cloned().collect();

  made.extend(
    earlier
      .into_iter()
      .flat_map(|mark| mark.made)
      .filter(|path| after.ignored.contains(path)),
  );

  write_mark(
    &mark_path,
    &Mark {
      key,
      made: made.into_iter().collect(),
    },
  )
  .map_err(unread)?;

  Ok(Ready::Made(readying.lines.len()))
}

/// One setup line run at the checkout's top as the change check runs a step where it stands: watched for
/// silence and ended as hung where it writes nothing for the limit, its output kept, and `say` handed the
/// check's minute line while it runs.
pub fn run_setup_line(root: &Path, line: &str, say: &(dyn Fn(&str) + Sync)) -> LineEnd {
  let step = Step {
    name: SETUP_STEP.to_owned(),
    step: CheckStep {
      id: SETUP_STEP.to_owned(),
      dir: PathBuf::from("."),
      command: vec!["sh".to_owned(), "-c".to_owned(), line.to_owned()],
      env: vec![],
      lane: None,
      heavy: false,
      retry_out_of_memory: false,
      watched: true,
      left_out: None,
      programs: Vec::new(),
      heard: None,
    },
    tests: false,
    again: Again::Never,
    once_more: false,
  };
  let every = Duration::from_secs(SUITE.numbers.check_standing_seconds);
  let done = run_standing(&step, every, say, || spawn_step(root, &step.step));

  LineEnd {
    ok: done.code == 0 && done.signal.is_none(),
    end: done.end_words(),
    said: done.output,
  }
}

/// The files a checkout's ready mark and its setup lock are kept in, under the data root's `testbed/`.
pub fn kept_files(data_root: &Path, root: &Path) -> (PathBuf, PathBuf) {
  let (folder, hash) = checkout_names(root);
  let named = |name: &str| {
    data_root
      .join("testbed")
      .join(fill_shown(name, &[("folder", &folder), ("hash", &hash)]))
  };

  (named(&SUITE.setup.mark), named(&SUITE.setup.lock))
}

// What the setup is run against: its lines, and the content of every tracked file whose name a language
// names as one its installs read, wherever it stands in the tree, as it stands in the working tree.
fn setup_key(root: &Path, lines: &[String]) -> Result<String, String> {
  let names: BTreeSet<&str> = LANGUAGES
    .iter()
    .flat_map(|language| language.install_inputs().iter().copied())
    .collect();
  let tracked = git_entries(root, &["ls-files", "-z"])?;
  let mut hasher = Sha256::new();

  for line in lines {
    hasher.update(line.as_bytes());
    hasher.update([0]);
  }

  for path in tracked {
    let named = Path::new(&path)
      .file_name()
      .and_then(|name| name.to_str())
      .is_some_and(|name| names.contains(name));

    if named {
      hasher.update(path.as_bytes());
      hasher.update([0]);
      hasher.update(std::fs::read(root.join(&path)).unwrap_or_default());
      hasher.update([0]);
    }
  }

  Ok(format!("{:x}", hasher.finalize()))
}

// Whether the mark matches the checkout: made against the same key, and everything it made still standing.
fn holds(mark: &Mark, key: &str, root: &Path) -> bool {
  mark.key == key && mark.made.iter().all(|path| root.join(path).exists())
}

fn read_mark(path: &Path) -> Option<Mark> {
  serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

// The mark written beside its place and renamed over it, so a reader never meets half of one.
fn write_mark(path: &Path, mark: &Mark) -> Result<(), String> {
  let written = serde_json::to_vec(mark).map_err(|why| why.to_string())?;
  let mut beside = path.as_os_str().to_owned();

  beside.push(".new");
  std::fs::write(&beside, written).map_err(|why| why.to_string())?;
  std::fs::rename(&beside, path).map_err(|why| why.to_string())
}

// The working tree as git sees it: every entry of its status but the ignored ones, and the ignored paths.
struct TreeState {
  seen: BTreeSet<String>,
  ignored: BTreeSet<String>,
}

impl TreeState {
  fn read(root: &Path) -> Result<Self, String> {
    let mut state = Self {
      seen: BTreeSet::new(),
      ignored: BTreeSet::new(),
    };

    for entry in git_entries(root, &["--no-optional-locks", "status", "--porcelain=v1", "-z", "--ignored"])?
    {
      match entry.strip_prefix("!! ") {
        Some(path) => state.ignored.insert(path.to_owned()),
        None => state.seen.insert(entry),
      };
    }

    Ok(state)
  }
}

// What a git command answers in the checkout, split at its NUL separators.
fn git_entries(root: &Path, args: &[&str]) -> Result<Vec<String>, String> {
  let done = Command::new("git")
    .args(args)
    .current_dir(root)
    .stdin(Stdio::null())
    .output()
    .map_err(|why| why.to_string())?;

  if !done.status.success() {
    return Err(String::from_utf8_lossy(&done.stderr).trim().to_owned());
  }

  Ok(
    String::from_utf8_lossy(&done.stdout)
      .split('\0')
      .filter(|entry| !entry.is_empty())
      .map(str::to_owned)
      .collect(),
  )
}
