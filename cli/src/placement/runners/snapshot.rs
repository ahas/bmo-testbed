//! A checkout as one commit a runner can fetch: its own commit where nothing is open and GitHub's main holds
//! it, else one commit of the whole tree on the point where it left main, under a neutral author and message.
//! The checkout's index, branches and remote-tracking refs stay as they were.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::RUNNERS;

use super::{Cleared, git, git_line};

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
  let listed = git_line(&checkout, &["ls-remote", "--exit-code", remote, "refs/heads/main"])?;
  let main = listed.split_whitespace().next().unwrap_or_default().to_owned();

  if git(&checkout, &["cat-file", "-e", &format!("{main}^{{commit}}")], &[]).is_err() {
    // No ref of the checkout moves, `FETCH_HEAD` among them.
    let fetch = ["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", "--no-auto-maintenance"];

    git(&checkout, &[&fetch[..], &[remote, &main]].concat(), &[])?;
  }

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

// The whole tree as it stands, committed onto `fork` through an index of its own.
fn committed(checkout: &Path, fork: &str) -> Result<String, String> {
  let unwritten = |why: std::io::Error| fill_marks(&RUNNERS.words.no_index, &[("why", &why.to_string())]);
  let dir = tempfile::tempdir().map_err(unwritten)?;
  let index = dir.path().join("index");
  let own = git_line(checkout, &["rev-parse", "--git-path", "index"])?;

  // Copied, so the files git already knows unchanged are not read again.
  std::fs::copy(checkout.join(own), &index).map_err(unwritten)?;

  let index = index.to_string_lossy();
  let under = [("GIT_INDEX_FILE", &*index)];

  git(checkout, &["add", "--all"], &under)?;

  let tree = String::from_utf8_lossy(&git(checkout, &["write-tree"], &under)?).trim().to_owned();
  let words = &RUNNERS.snapshot;
  // In UTC, so the commit says nothing of where it was made.
  let date = format!("@{} +0000", now().as_secs());
  let commit = git(
    checkout,
    &["commit-tree", &tree, "-p", fork, "-m", &words.message],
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

    let name = format!("refs/bmo-bench/{}-{}", std::process::id(), now().as_nanos());
    let spec = format!("{}:{name}", snapshot.commit);

    git(&snapshot.checkout, &["push", "--quiet", "--no-verify", to, &spec], &[])?;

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

    if let Err(why) = git(&self.checkout, &["push", "--quiet", "--no-verify", &self.to, &gone], &[]) {
      eprintln!("{}", fill_marks(&RUNNERS.words.unremoved, &[("name", &self.name), ("why", &why)]));
    }
  }
}
