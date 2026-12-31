//! A checkout as one commit a runner can fetch: its own commit where nothing is open and GitHub's main holds
//! it, else one commit of the whole tree on the point where it left main, under a neutral author and message.
//! The checkout's index, branches and remote-tracking refs stay as they were.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::{BENCH_WORKFLOW, BENCH_WORKFLOW_PATH, PLAN_PATH, RUNNERS};

use super::{Cleared, Content, HELD_REFS, ended_by, git, git_fed, git_line, push};
use crate::placement::BENCH_BRANCH;
use crate::placement::LetGo;

/// The commit a checkout goes up as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
  /// The checkout's top.
  pub checkout: PathBuf,
  /// The repository it is compared with and fetched from.
  pub remote: String,
  /// The commit that repository's main stands on.
  pub main: String,
  /// The newest commit of that main `commit` stands on: all it holds is public.
  pub fork: String,
  pub commit: String,
  /// Whether `commit` was made here and so has to be pushed.
  pub made: bool,
}

impl Snapshot {
  /// Whether that main holds `rev`, so a runner can fetch it; a run compared with a commit it does not hold is
  /// not sent.
  pub fn holds(&self, rev: &str) -> bool {
    on(&self.checkout, rev, &self.main)
  }
}

fn on(checkout: &Path, rev: &str, main: &str) -> bool {
  git(checkout, &["merge-base", "--is-ancestor", rev, main], &[]).is_ok()
}

/// The checkout as it stands against the main of `remote`, its open files and unpushed commits in one commit;
/// the line saying why where it cannot be made.
pub fn snapshot(checkout: &Path, remote: &str) -> Result<Snapshot, String> {
  let words = &RUNNERS.words;
  let checkout = PathBuf::from(git_line(checkout, &["rev-parse", "--show-toplevel"])?);
  let main = fetched_main(&checkout, remote)?;

  let head = git_line(&checkout, &["rev-parse", "HEAD"])?;
  // Without the optional lock, `status` leaves the index as it is.
  let open = git(&checkout, &["status", "--porcelain", "-z"], &[("GIT_OPTIONAL_LOCKS", "0")])?;
  let (fork, commit, made) = if open.is_empty() && on(&checkout, &head, &main) {
    (head.clone(), head, false)
  } else {
    let fork = git_line(&checkout, &["merge-base", &head, &main])
      .map_err(|_| fill_marks(&words.unrelated, &[("remote", remote)]))?;
    let commit = committed(&checkout, &fork)?;

    (fork, commit, true)
  };

  Ok(Snapshot {
    checkout,
    remote: remote.to_owned(),
    main,
    fork,
    commit,
    made,
  })
}

/// What stands in a copy of the repository at `checkout`, in one commit of that repository, whose index, HEAD,
/// branches and working tree stay as they were.
pub fn snapshot_laid(checkout: &Path, remote: &str, content: &Content) -> Result<Snapshot, String> {
  let checkout = checkout.to_path_buf();
  let main = fetched_main(&checkout, remote)?;
  let head = git_line(&checkout, &["rev-parse", "HEAD"])?;
  let tree = laid_tree(&checkout, content)?;
  let as_head = tree == git_line(&checkout, &["rev-parse", "HEAD^{tree}"])?;
  let (fork, commit, made) = if as_head && on(&checkout, &head, &main) {
    (head.clone(), head, false)
  } else {
    let fork = git_line(&checkout, &["merge-base", &head, &main])
      .map_err(|_| fill_marks(&RUNNERS.words.unrelated, &[("remote", remote)]))?;
    let commit = neutral_commit(&checkout, &tree, Some(&fork))?;

    (fork, commit, true)
  };

  Ok(Snapshot {
    checkout,
    remote: remote.to_owned(),
    main,
    fork,
    commit,
    made,
  })
}

/// A commit of the checkout's repository as it goes up: one the main of `remote` holds, never one made here.
pub fn held_commit(checkout: &Path, remote: &str, commit: &str) -> Result<Snapshot, String> {
  let checkout = checkout.to_path_buf();
  let main = fetched_main(&checkout, remote)?;

  if !on(&checkout, commit, &main) {
    return Err(fill_marks(&RUNNERS.words.unpushed_since, &[("rev", commit)]));
  }

  Ok(Snapshot {
    checkout,
    remote: remote.to_owned(),
    main,
    fork: commit.to_owned(),
    commit: commit.to_owned(),
    made: false,
  })
}

// The commit the main of `remote` stands on, its objects held here.
fn fetched_main(checkout: &Path, remote: &str) -> Result<String, String> {
  let listed = git_line(checkout, &["ls-remote", "--exit-code", remote, "refs/heads/main"])?;
  let main = listed.split_whitespace().next().unwrap_or_default().to_owned();

  if git(checkout, &["cat-file", "-e", &format!("{main}^{{commit}}")], &[]).is_err() {
    // No ref of the checkout moves, `FETCH_HEAD` among them.
    let fetch = ["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--no-auto-maintenance"];

    git(checkout, &[&fetch[..], &[remote, &main]].concat(), &[])?;
  }

  Ok(main)
}

impl Cleared {
  /// Starts the run: a commit holding the workflow, the cleared plan and the declaration as the cleared
  /// snapshot holds it, its parent that snapshot, force-pushed to the bench branch of `to`. The commit is answered, which the run is found by.
  pub fn start(&self, to: &str) -> Result<String, String> {
    let snapshot = self.snapshot();
    let checkout = &snapshot.checkout;
    let plan = self.plan().ok_or_else(|| RUNNERS.words.no_plan.clone())?;
    let declared = declared_in(checkout, &snapshot.commit)?;
    let mut files = vec![(BENCH_WORKFLOW_PATH, BENCH_WORKFLOW), (PLAN_PATH, plan)];

    files.extend(declared.as_deref().map(|text| (DECLARATION.file.as_str(), text)));

    let commit = commit_of(checkout, &files, Some(&snapshot.commit))?;
    let spec = format!("+{commit}:refs/heads/{BENCH_BRANCH}");

    // Only its time ends a push: one GitHub took while this side gave up would leave a run nobody cancels.
    ended_by(LetGo::default(), || push(checkout, to, &spec))?;

    Ok(commit)
  }
}

// The declaration `commit` holds; none where it has none.
fn declared_in(checkout: &Path, commit: &str) -> Result<Option<String>, String> {
  let file = DECLARATION.file.as_str();

  if git_line(checkout, &["ls-tree", "--name-only", commit, "--", file])?.is_empty() {
    return Ok(None);
  }

  let text = git(checkout, &["cat-file", "blob", &format!("{commit}:{file}")], &[])?;

  String::from_utf8(text).map(Some).map_err(|why| why.to_string())
}

/// A commit of the files given alone, on `parent` where one is named, made in the
/// repository at `checkout` without touching its index or refs.
pub(super) fn commit_of(
  checkout: &Path,
  files: &[(&str, &str)],
  parent: Option<&str>,
) -> Result<String, String> {
  let unwritten = |why: std::io::Error| fill_marks(&RUNNERS.words.no_index, &[("why", &why.to_string())]);
  let dir = tempfile::tempdir().map_err(unwritten)?;
  let index = dir.path().join("index").to_string_lossy().into_owned();
  let under = [("GIT_INDEX_FILE", index.as_str())];

  for (path, text) in files {
    let file = dir.path().join("file");

    std::fs::write(&file, text).map_err(unwritten)?;

    let file = file.to_string_lossy();
    let blob = git_line(checkout, &["hash-object", "-w", "--no-filters", &file])?;
    let entry = format!("100644,{blob},{path}");

    git(checkout, &["update-index", "--add", "--cacheinfo", &entry], &under)?;
  }

  let tree = String::from_utf8_lossy(&git(checkout, &["write-tree"], &under)?).trim().to_owned();

  neutral_commit(checkout, &tree, parent)
}

// A commit saying nothing of who made it or where, in UTC.
fn neutral_commit(checkout: &Path, tree: &str, parent: Option<&str>) -> Result<String, String> {
  let words = &RUNNERS.snapshot;
  let date = format!("@{} +0000", now().as_secs());
  let mut asked = vec!["commit-tree", tree, "-m", &words.message];

  asked.extend(parent.into_iter().flat_map(|parent| ["-p", parent]));

  let commit = git(
    checkout,
    &asked,
    &[
      ("GIT_AUTHOR_NAME", &words.name),
      ("GIT_AUTHOR_EMAIL", &words.email),
      ("GIT_AUTHOR_DATE", &date),
      ("GIT_COMMITTER_NAME", &words.name),
      ("GIT_COMMITTER_EMAIL", &words.email),
      ("GIT_COMMITTER_DATE", &date),
    ],
  )?;

  Ok(String::from_utf8_lossy(&commit).trim().to_owned())
}

// The whole tree as it stands, committed onto `fork` through an index of its own.
fn committed(checkout: &Path, fork: &str) -> Result<String, String> {
  let index = IndexCopy::of(checkout)?;
  let under = [("GIT_INDEX_FILE", index.file.as_str())];

  git(checkout, &["add", "--all"], &under)?;

  let tree = written_tree(checkout, &under)?;

  neutral_commit(checkout, &tree, Some(fork))
}

// The tree of the repository at `checkout` with its copied folders as they stand in the copy, every other path
// as HEAD holds it.
pub(in crate::placement) fn laid_tree(checkout: &Path, content: &Content) -> Result<String, String> {
  let index = IndexCopy::of(checkout)?;
  let git_dir = git_line(checkout, &["rev-parse", "--absolute-git-dir"])?;
  let root = &content.root;
  let work_tree = root.to_string_lossy();
  // The index's caches describe the repository's own folder, not the copy.
  let under = [
    ("GIT_INDEX_FILE", index.file.as_str()),
    ("GIT_DIR", git_dir.as_str()),
    ("GIT_WORK_TREE", &*work_tree),
    ("GIT_CONFIG_COUNT", "2"),
    ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
    ("GIT_CONFIG_VALUE_0", "false"),
    ("GIT_CONFIG_KEY_1", "core.untrackedCache"),
    ("GIT_CONFIG_VALUE_1", "false"),
  ];
  let paths: Vec<String> = content.paths.iter().map(|path| format!(":(literal){path}")).collect();
  let paths: Vec<&str> = paths.iter().map(String::as_str).collect();

  if !paths.is_empty() {
    let others: Vec<String> =
      content.paths.iter().map(|path| format!(":(exclude,literal){path}")).collect();
    let mut reset = vec!["reset", "--quiet", "HEAD", "--", "."];

    reset.extend(others.iter().map(String::as_str));
    git(root, &reset, &under)?;
  }

  git(root, &[&["add", "--all", "--"][..], &paths].concat(), &under)?;

  if !paths.is_empty() {
    drop_ignored(checkout, root, &under)?;
  }

  written_tree(root, &under)
}

// The copy of some folders holds none of the ignore files above them, so what was added is asked of the
// repository itself and what it ignores is taken out again.
fn drop_ignored(checkout: &Path, root: &Path, under: &[(&str, &str)]) -> Result<(), String> {
  let added = ["diff", "--cached", "--name-only", "-z", "--no-renames", "--diff-filter=A", "HEAD"];
  let added = git(root, &added, under)?;

  if added.is_empty() {
    return Ok(());
  }

  let ignored = ignored_among(checkout, &added)?;

  if !ignored.is_empty() {
    git_fed(root, &["update-index", "--force-remove", "-z", "--stdin"], under, Some(&ignored), &[0])?;
  }

  Ok(())
}

// Those of the NUL-ended paths the repository at `checkout` ignores, each ended the same way.
fn ignored_among(checkout: &Path, paths: &[u8]) -> Result<Vec<u8>, String> {
  // Ends with 1 where nothing asked about is ignored.
  git_fed(checkout, &["check-ignore", "-z", "--stdin"], &[], Some(paths), &[0, 1])
}

/// The files of the copy at `tree` of the folder `within` the repository at `checkout` that the repository ignores,
/// each from the copy's top: the copy holds none of the ignore files above that folder.
pub(in crate::placement) fn ignored_above(
  checkout: &Path,
  tree: &Path,
  within: &str,
) -> Result<Vec<Vec<u8>>, String> {
  let above = format!("{within}/").into_bytes();
  let git_dir = git_line(checkout, &["rev-parse", "--absolute-git-dir"])?;
  let work_tree = tree.to_string_lossy();
  let under = [("GIT_DIR", git_dir.as_str()), ("GIT_WORK_TREE", &*work_tree)];
  let untracked = git(tree, &["ls-files", "-z", "--others"], &under)?;
  let asked: Vec<u8> = untracked
    .split_inclusive(|byte| *byte == 0)
    .flat_map(|name| [above.as_slice(), name].concat())
    .collect();

  if asked.is_empty() {
    return Ok(Vec::new());
  }

  Ok(
    ignored_among(checkout, &asked)?
      .split(|byte| *byte == 0)
      .filter_map(|name| name.strip_prefix(above.as_slice()))
      .map(<[u8]>::to_vec)
      .collect(),
  )
}

fn written_tree(dir: &Path, under: &[(&str, &str)]) -> Result<String, String> {
  Ok(String::from_utf8_lossy(&git(dir, &["write-tree"], under)?).trim().to_owned())
}

// A copy of a checkout's index, to build a tree in: copied, so the files git already knows unchanged are not
// read again.
struct IndexCopy {
  file: String,
  _dir: tempfile::TempDir,
}

impl IndexCopy {
  fn of(checkout: &Path) -> Result<Self, String> {
    let unwritten = |why: std::io::Error| fill_marks(&RUNNERS.words.no_index, &[("why", &why.to_string())]);
    let dir = tempfile::tempdir().map_err(unwritten)?;
    let index = dir.path().join("index");
    let own = git_line(checkout, &["rev-parse", "--git-path", "index"])?;

    std::fs::copy(checkout.join(own), &index).map_err(unwritten)?;

    Ok(Self {
      file: index.to_string_lossy().into_owned(),
      _dir: dir,
    })
  }
}

fn now() -> std::time::Duration {
  SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

/// A commit held on a repository under a ref that is no branch, so no workflow starts on it; taken away when
/// this goes.
#[derive(Debug)]
pub struct Uploaded {
  checkout: PathBuf,
  to: String,
  pub name: String,
}

impl Uploaded {
  /// A cleared commit pushed to `to`; none where its repository's main already holds it.
  pub fn of(cleared: &Cleared, to: &str) -> Result<Option<Self>, String> {
    let snapshot = cleared.snapshot();

    if !snapshot.made {
      return Ok(None);
    }

    let name = format!("{HELD_REFS}{}-{}", std::process::id(), now().as_nanos());
    let spec = format!("{}:{name}", snapshot.commit);

    ended_by(LetGo::default(), || push(&snapshot.checkout, to, &spec))?;

    Ok(Some(Self {
      checkout: snapshot.checkout.clone(),
      to: to.to_owned(),
      name,
    }))
  }
}

impl Drop for Uploaded {
  fn drop(&mut self) {
    let gone = format!(":{}", self.name);

    // Taken away even where the run that pushed it was let go.
    let removed = ended_by(LetGo::default(), || push(&self.checkout, &self.to, &gone));

    if let Err(why) = removed {
      eprintln!("{}", fill_marks(&RUNNERS.words.unremoved, &[("name", &self.name), ("why", &why)]));
    }
  }
}
