//! A bench on the far machine: what a run is for, where its copy of the checkout stands and how it is made ready.

use bmo_testbed_deploy::expansion::LaidTree;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::placement::PlaceAsk;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_deploy::expansion::committed_tree;
use serde::Deserialize;

use super::connection::{LetGo, PUSH_BROKE, RSYNC_BROKE, SSH_BROKE, connecting, output, tried};
use super::{BENCH_BRANCH, BenchHold, MachineSettings, Slot, Stood, git_ignored, laid};

/// Where the caller's copy of its checkout stands on the placed machine.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Bench {
  pub destination: String,
  pub path: String,
  #[serde(default = "Bench::ssh")]
  pub ssh: Vec<String>,
}

impl Bench {
  pub(super) fn ssh() -> Vec<String> {
    vec!["ssh".to_owned()]
  }

  // A bench of this machine names no destination: its shell is this machine's and its paths are its own.
  fn at(&self, path: &str) -> String {
    if self.destination.is_empty() {
      path.to_owned()
    } else {
      format!("{}:{path}", self.destination)
    }
  }
}

pub(super) fn git(dir: &Path, args: &[&str]) -> String {
  Command::new("git")
    .args(args)
    .current_dir(dir)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()
    .filter(|done| done.status.success())
    .map(|done| String::from_utf8_lossy(&done.stdout).trim().to_owned())
    .unwrap_or_default()
}

/// Where a directory stands in its checkout: its path from the checkout's top with `/` between its parts, empty
/// at the top or outside any checkout. A run started there runs in the same folder of a bench copy.
pub(super) fn place_in_checkout(dir: &Path) -> String {
  git(dir, &["rev-parse", "--show-prefix"]).trim_end_matches('/').to_owned()
}

/// Whether a run stays here for the directory it was started in: one the bench copy leaves out, a folder git
/// ignores in its checkout or one inside it, which the bench would not hold; said on a line naming it. A
/// directory in no checkout is not kept for this: its copy says what fails there.
pub(super) fn kept_outside_copy(ask: &PlaceAsk<'_>) -> bool {
  let top = git(&ask.cwd, &["rev-parse", "--show-toplevel"]);
  let ignored = !top.is_empty()
    && git_ignored::ignored_in(Path::new(&top))
      .is_ok_and(|ignored| git_ignored::lies_in_ignored(&place_in_checkout(&ask.cwd), &ignored));

  if ignored {
    eprintln!("{}", fill_marks(&LANES.placed.ignored_dir, &[("dir", &ask.cwd.to_string_lossy())]));
  }

  ignored
}

/// The remote a bench on another machine clones: the checkout's `origin`, and where that names a repository on
/// this machine, which reads as nothing there, the `origin` that repository names in turn, followed until one
/// names a repository elsewhere. Empty where the chain ends on this machine or comes back on itself.
pub fn reachable_remote(checkout: &Path) -> String {
  let mut seen: Vec<PathBuf> = std::fs::canonicalize(checkout).into_iter().collect();
  let mut here = checkout.to_path_buf();

  loop {
    let remote = git(&here, &["remote", "get-url", "origin"]);
    let Some(next) = local_repository(&here, &remote) else {
      return remote;
    };

    if seen.contains(&next) {
      return String::new();
    }

    seen.push(next.clone());
    here = next;
  }
}

// The directory on this machine a remote names: a `file` URL's path, or the remote read as a path from the
// repository naming it, as git reads it; none where the remote is empty or names no directory here.
fn local_repository(from: &Path, remote: &str) -> Option<PathBuf> {
  if remote.is_empty() {
    return None;
  }

  let path = url::Url::parse(remote)
    .ok()
    .filter(|url| url.scheme() == "file")
    .and_then(|url| url.to_file_path().ok())
    .unwrap_or_else(|| from.join(remote));

  std::fs::canonicalize(path).ok().filter(|path| path.is_dir())
}

pub(super) fn quoted(word: &str) -> String {
  shlex::try_quote(word).map_or_else(|_| word.to_owned(), |word| word.into_owned())
}

// The words as one command line a shell reads back into them, as `rsync -e` and `GIT_SSH_COMMAND` take one.
pub(super) fn shell_line(words: &[String]) -> String {
  words.iter().map(|word| quoted(word)).collect::<Vec<_>>().join(" ")
}

pub(super) fn said(output: &std::io::Result<Output>) -> String {
  match output {
    Ok(done) => String::from_utf8_lossy(&done.stderr).trim().to_owned(),
    Err(why) => why.to_string(),
  }
}

pub(super) fn succeeded(output: &std::io::Result<Output>) -> bool {
  output.as_ref().is_ok_and(|done| done.status.success())
}

/// A checkout the bench is made from: its root, its reachable remote, the commit the bench is put at, whether
/// its open files go over, the outside trees laid at their own places under the bench root, and the files
/// laid over those trees.
pub struct BenchSource<'a> {
  pub checkout: &'a Path,
  pub remote: &'a str,
  pub commit: &'a str,
  pub open_files: bool,
  /// Each outside tree, as it is laid under the bench root.
  pub trees: Vec<BenchTree>,
  /// Each file written over a laid tree once every tree is laid: its place there, and its text.
  pub laid: Vec<(String, String)>,
  /// The pauses between the tries of a copy whose connection is refused or breaks.
  pub pauses: &'a [Duration],
  /// Whether the calls making it are no longer waited for.
  pub let_go: &'a LetGo,
}

/// A repository holding shared versions, and the place there of the checkout the registry finds it by.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct SharedCopy {
  pub(super) repository: String,
  pub(super) place: String,
}

// Whether `tree`, laid at `place`, is a checkout of a shared repository laid anywhere but at the place of the
// copy `shared` names the run finds it by: a worker's copy, or the shared copy itself reached through a link
// that stands at another path, as a borrowed work tree's link into its base checkout does.
pub(super) fn another_shared_copy(tree: &Path, place: &str, shared: &[SharedCopy]) -> bool {
  !shared.is_empty()
    && Repository::read(tree)
      .is_ok_and(|read| shared.iter().any(|copy| copy.place != place && read.name() == copy.repository))
}

/// A tree laid beside the bench at its place under the bench root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BenchTree {
  /// A tree copied as it stands in its checkout, open files and all: what a run reads.
  AsItStands {
    tree: PathBuf,
    place: String,
    /// Whether the copy is made a git repository there, so git lists its files as it does here.
    repository: bool,
  },
  /// A repository put at a commit the way the bench is, its untracked files taken away: what a deployment
  /// reads, since it builds committed trees only (docs/deploy.md, 「The releases」).
  Committed {
    repository: PathBuf,
    remote: String,
    commit: String,
    place: String,
  },
}

impl BenchTree {
  /// Where the tree stands under the bench root.
  pub fn place(&self) -> &str {
    match self {
      Self::AsItStands { place, .. } | Self::Committed { place, .. } => place,
    }
  }
}

// A path on the placed machine as its shell reads it: `~` opening it is that machine's home, left for the
// shell; the rest is quoted.
pub(super) fn far_path(path: &str) -> String {
  match path.strip_prefix("~/") {
    Some(rest) => format!("~/{}", quoted(rest)),
    None => quoted(path),
  }
}

// The words a command is run by, its program first: with the connection's options where `ssh` reaches a
// machine, the settings' own alone for this one, whose shell takes none of them.
pub(super) fn reaching(ssh: &[String], destination: &str) -> Vec<String> {
  if destination.is_empty() { ssh.to_vec() } else { connecting(ssh) }
}

// The bytes written to a file on the far machine through one `ssh` command reading them from its input: into a
// file beside it named by the far shell's process, given the octal `mode` where one is named, then renamed over
// it, so a run there reading the file reads the whole of one content or the other, and a process running the
// file there goes on with the one it started. It is renamed only where every byte arrived, since a call let go
// ends its input early.
pub(super) fn laid_over(
  (pauses, let_go): (&[Duration], &LetGo),
  ssh: &[String],
  destination: &str,
  file: &str,
  bytes: &[u8],
  mode: Option<&str>,
) -> std::io::Result<Output> {
  let far = far_path(file);
  let moded = mode.map_or_else(String::new, |mode| format!("chmod {mode} {far}.$$ && "));
  let line = format!(
    "cat > {far}.$$ && {{ [ $(wc -c < {far}.$$) -eq {length} ] || {{ echo {short} >&2; false; }}; }} && \
     {moded}mv -f {far}.$$ {far} || {{ rm -f {far}.$$; exit 1; }}",
    length = bytes.len(),
    short = quoted(&LANES.placed.cut_short),
  );
  let words = reaching(ssh, destination);
  let (program, options) = words.split_at(1);

  tried(pauses, None, SSH_BROKE, let_go, || {
    output(
      Command::new(&program[0])
        .args(options)
        .args((!destination.is_empty()).then_some(destination))
        .arg(&line),
      Some(bytes),
      let_go,
    )
  })
}

// A tree copied over with `rsync`, the `.git` directory, each path git ignores in it here and each pattern
// `kept` names left out, so the copy neither writes nor deletes them, and each path of `protected`, those the
// far side's own git ignores there, left standing there; what git said where it cannot name what it ignores
// here, or `rsync` where it failed. The rules go to `rsync` on its input as one merged rule file, read before
// it starts the far side. A file goes over by its content and stands there with the moment of the copy, since
// a build there reads a source by its modification time against what it last built: the time a file has here
// may be older than that build, and carried over it would make the build count the file as built already, or
// set back a file the bench's checkout has just written.
fn rsync_over(
  (pauses, let_go): (&[Duration], &LetGo),
  ssh_command: &str,
  (from, left_out): (&Path, &[Vec<u8>]),
  to: &str,
  kept: &[String],
  protected: &[Vec<u8>],
) -> Result<(), String> {
  let rule = |kind: &[u8], pattern: &[u8]| [kind, pattern, b"\0"].concat();
  let rules: Vec<u8> = left_out
    .iter()
    .map(|path| rule(b"- ", &git_ignored::rsync_pattern(path)))
    .chain(kept.iter().map(|pattern| rule(b"- ", pattern.as_bytes())))
    .chain(protected.iter().map(|path| rule(b"P ", &git_ignored::rsync_pattern(path))))
    .collect::<Vec<Vec<u8>>>()
    .concat();

  let done = tried(pauses, None, RSYNC_BROKE, let_go, || {
    output(
      Command::new("rsync")
        .args(["-a", "--no-times", "--checksum", "--delete"])
        .args(["--exclude", ".git", "--from0", "--filter=. -", "-e", ssh_command])
        .arg(format!("{}/", from.display()))
        .arg(format!("{to}/")),
      Some(&rules),
      let_go,
    )
  });

  if succeeded(&done) { Ok(()) } else { Err(said(&done)) }
}

/// A repository put at a commit there: where its place holds none, cloned from its remote, or made empty where
/// it has none or the clone fails there, handed the commit and checked out at it detached, its untracked
/// files taken away where asked, the ones its git ignores among them, so nothing an earlier run built or
/// installed there stands beside the commit.
struct AtCommit<'a> {
  repository: &'a Path,
  remote: &'a str,
  commit: &'a str,
  place: &'a str,
  clean: bool,
}

// The commit pushed from the repository here to the bench branch of the repository at `place` there.
pub(super) fn pushed(
  (pauses, let_go): (&[Duration], &LetGo),
  bench: &Bench,
  ssh_command: &str,
  repository: &Path,
  commit: &str,
  place: &str,
) -> std::io::Result<Output> {
  tried(pauses, None, PUSH_BROKE, let_go, || {
    let mut push = Command::new("git");

    push
      .args(["push", "-q", "--force"])
      .arg(bench.at(place))
      .arg(format!("{commit}:refs/heads/{BENCH_BRANCH}"))
      .current_dir(repository)
      .env("GIT_SSH_COMMAND", ssh_command);
    output(&mut push, None, let_go)
  })
}

// The repository put at its commit at its place there, through `ssh`; the line saying what failed where a
// step did.
fn put_at_commit(
  bench: &Bench,
  ssh: &dyn Fn(String) -> std::io::Result<Output>,
  ssh_command: &str,
  (pauses, let_go): (&[Duration], &LetGo),
  at: &AtCommit<'_>,
) -> Result<(), String> {
  let said_of = &LANES.placed;
  let failed = |line: &str, output: &std::io::Result<Output>| fill_marks(line, &[("said", &said(output))]);
  let path = far_path(at.place);
  let empty = format!("git init -q {path}");
  // A remote the machine there cannot read, or asks it for credentials it has none for, leaves the bench
  // empty, and the push carries the history it lacks.
  let make = if at.remote.is_empty() {
    empty
  } else {
    format!("GIT_TERMINAL_PROMPT=0 git clone -q {} {path} || {empty}", quoted(at.remote))
  };
  // A folder an earlier run copied there as another checkout's outside tree is made a repository in place; the
  // push then carries what it lacks.
  let made = ssh(format!("test -d {path}/.git || {{ test -d {path} && git init -q {path}; }} || {make}"));

  if !succeeded(&made) {
    return Err(failed(&said_of.failed, &made));
  }

  let sent = pushed((pauses, let_go), bench, ssh_command, at.repository, at.commit, at.place);

  if !succeeded(&sent) {
    return Err(failed(&said_of.unpushed, &sent));
  }

  let clean = if at.clean { " && git clean -qfdx" } else { "" };
  let checked_out = ssh(format!("cd {path} && git checkout -q --force --detach {BENCH_BRANCH}{clean}"));

  if !succeeded(&checked_out) {
    return Err(failed(&said_of.failed, &checked_out));
  }

  Ok(())
}

/// The bench made ready from a checkout: put at the commit the way any repository there is, the checkout's
/// open files copied over it where asked, and each outside tree laid at its place. The line saying what
/// failed where a step did.
pub fn ready_bench(bench: &Bench, source: &BenchSource<'_>) -> Result<(), String> {
  let checkout = source.checkout;
  let said_of = &LANES.placed;
  let failed = |line: &str, output: &std::io::Result<Output>| fill_marks(line, &[("said", &said(output))]);
  if bench.ssh.is_empty() {
    return Err(fill_marks(&said_of.failed, &[("said", "")]));
  }

  let words = reaching(&bench.ssh, &bench.destination);
  let ssh_command = shell_line(&words);
  let (program, options) = words.split_at(1);
  let road = (source.pauses, source.let_go);
  let (pauses, let_go) = road;
  let ssh = |line: String| {
    tried(pauses, None, SSH_BROKE, let_go, || {
      let mut command = Command::new(&program[0]);

      command
        .args(options)
        .args((!bench.destination.is_empty()).then_some(&bench.destination))
        .arg(&line);
      output(&mut command, None, let_go)
    })
  };

  // A bench for a deployment is the commit alone: whatever an earlier run's open files, its setup or its build
  // left standing goes, ignored or not.
  put_at_commit(
    bench,
    &ssh,
    &ssh_command,
    road,
    &AtCommit {
      repository: checkout,
      remote: source.remote,
      commit: source.commit,
      place: &bench.path,
      clean: !source.open_files,
    },
  )?;

  if source.open_files {
    // What the bench's own git ignores there stays, an installed package or a build's output among them,
    // though this checkout holds none of it.
    let listing = git_ignored::LISTING.map(quoted).join(" ");
    let listed = ssh(format!("cd {} && {listing}", far_path(&bench.path)));

    if !succeeded(&listed) {
      return Err(failed(&said_of.uncopied, &listed));
    }

    let protected = listed.map(|done| git_ignored::listed(&done.stdout)).unwrap_or_default();

    git_ignored::ignored_in(checkout)
      .and_then(|left_out| {
        rsync_over(road, &ssh_command, (checkout, &left_out), &bench.at(&bench.path), &[], &protected)
      })
      .map_err(|said| fill_marks(&said_of.uncopied, &[("said", &said)]))?;
  }

  // A close's bench holds its trees as copies of repositories standing elsewhere.
  let records = laid::read(checkout);

  for laid_tree in &source.trees {
    let (tree, place, repository) = match laid_tree {
      BenchTree::AsItStands {
        tree,
        place,
        repository,
      } => (tree, place, *repository),
      BenchTree::Committed {
        repository,
        remote,
        commit,
        place,
      } => {
        put_at_commit(
          bench,
          &ssh,
          &ssh_command,
          road,
          &AtCommit {
            repository,
            remote,
            commit,
            place,
            clean: true,
          },
        )?;
        continue;
      }
    };
    let path = far_path(place);
    let init = if repository {
      format!(" && {{ test -d {path}/.git || git init -q {path}; }}")
    } else {
      String::new()
    };
    let made = ssh(format!("mkdir -p {path}{init}"));

    if !succeeded(&made) {
      return Err(failed(&said_of.failed, &made));
    }

    // A file laid over this tree is left out of its copy, with the one its laying writes beside it, so neither
    // this copy nor another run's copying the same tree there puts the tree's own file back over it.
    let kept: Vec<String> = source
      .laid
      .iter()
      .filter_map(|(file, _)| file.strip_prefix(&format!("{place}/")))
      .map(|relative| format!("/{relative}*"))
      .collect();
    // What the copy keeps is what git ignores in the tree here, never what a repository there ignores.
    laid::copy_of(&records, tree)
      .map_or_else(|| git_ignored::ignored_in(tree), |copy| copy.ignored())
      .and_then(|left_out| rsync_over(road, &ssh_command, (tree, &left_out), &bench.at(place), &kept, &[]))
      .map_err(|said| {
        fill_marks(&said_of.tree_uncopied, &[("tree", &tree.to_string_lossy()), ("said", &said)])
      })?;
  }

  for (file, text) in &source.laid {
    let laid = laid_over(road, &bench.ssh, &bench.destination, file, text.as_bytes(), None);

    if !succeeded(&laid) {
      return Err(fill_marks(&said_of.file_unlaid, &[("file", file), ("said", &said(&laid))]));
    }
  }

  Ok(())
}

/// What a bench on the placed machine is made ready for, which says where its trees stand there and whether
/// the checkout's open files go over (docs/boundary.md, 「The placed machine」).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchFor<'a> {
  /// A run: the commit with the open files over it, its trees under the runs' bench root, where a run of
  /// another checkout copies the same trees as they stand.
  Run,
  /// A deployment of the named repository: the commit alone, its trees under that repository's folder of the
  /// deployments' bench root, which no run and no other repository's deployment copies into.
  Deployment(&'a str),
  /// A close's check: as a run, at a slot of the repository's close benches, every tree it reads beside it.
  Close(&'a Slot),
}

impl BenchFor<'_> {
  /// The root the bench and its trees stand under there.
  pub fn root(self, settings: &MachineSettings) -> String {
    match self {
      Self::Run => settings.bench.trim_end_matches('/').to_owned(),
      Self::Deployment(repository) => {
        format!("{}/{repository}", settings.deploy_bench.trim_end_matches('/'))
      }
      Self::Close(slot) => slot.root.clone(),
    }
  }

  /// Whether the checkout's open files go over the commit.
  pub fn open_files(self) -> bool {
    matches!(self, Self::Run | Self::Close(_))
  }

  /// Where the bench of a checkout stands there: a run's at the checkout's own place; a deployment's at the
  /// place its repository's main checkout would have beside the checkout, so every checkout of the repository
  /// deploys from one bench (docs/boundary.md, 「A deployment's bench stands apart」).
  pub fn bench_place(self, settings: &MachineSettings, checkout: &Path, home: &Path) -> String {
    match self {
      Self::Run => settings.place_of(self, checkout, home),
      Self::Deployment(_) => settings.place_of(self, &main_checkout_place(checkout), home),
      Self::Close(slot) => slot.path.clone(),
    }
  }

  /// Where a tree the checkout reads is laid as it stands: at its own place under the bench root, or for a
  /// close at its path from the bench as it has from the checkout.
  pub(super) fn place(
    self,
    tree: &Path,
    checkout: &Path,
    settings: &MachineSettings,
    home: &Path,
  ) -> Result<String, String> {
    match self {
      Self::Run | Self::Deployment(_) => Ok(settings.place_of(self, tree, home)),
      Self::Close(slot) => slot.beside(checkout, tree),
    }
  }

  /// How a tree the checkout's workspace names outside it is laid beside the bench: for a run, copied as it
  /// stands; for a deployment, the repository holding it at the head of its main branch, since a deployment
  /// builds committed trees only (docs/deploy.md, 「The releases」). Why a tree has no committed tree to lay.
  pub fn tree(
    self,
    tree: &Path,
    checkout: &Path,
    settings: &MachineSettings,
    home: &Path,
  ) -> Result<BenchTree, String> {
    match self {
      Self::Run | Self::Close(_) => Ok(BenchTree::AsItStands {
        tree: tree.to_path_buf(),
        place: self.place(tree, checkout, settings, home)?,
        repository: matches!(self, Self::Run),
      }),
      Self::Deployment(_) => {
        let committed = committed_tree(tree, checkout)?;

        Ok(BenchTree::Committed {
          remote: reachable_remote(&committed.repository),
          place: settings.place_of(self, &committed.repository, home),
          repository: committed.repository,
          commit: committed.head,
        })
      }
    }
  }
}

/// Where the repository's main checkout would stand beside a checkout: in the folder holding the checkout, under
/// the folder name of the work tree the checkout's common git directory belongs to. A checkout whose common git
/// directory is no work tree's `.git`, or cannot be read, keeps its own place.
pub fn main_checkout_place(checkout: &Path) -> PathBuf {
  let common = Command::new("git")
    .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
    .current_dir(checkout)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()
    .filter(|done| done.status.success())
    .map(|done| PathBuf::from(String::from_utf8_lossy(&done.stdout).trim()));
  let main_name = common
    .filter(|dir| dir.file_name().is_some_and(|name| name == ".git"))
    .and_then(|dir| dir.parent().and_then(Path::file_name).map(ToOwned::to_owned));

  match (main_name, checkout.parent()) {
    (Some(name), Some(folder)) => folder.join(name),
    _ => checkout.to_path_buf(),
  }
}

/// A bench made ready: its path on the placed machine, the checkouts a run there knows, the bench and every tree
/// copied beside it, the heads of the committed trees laid beside it, none for a run's, and the folder of the
/// bench the words run in, from its top, empty for the top itself.
pub struct ReadyBench {
  /// The hold on a run's bench, kept while it is used.
  pub hold: Option<BenchHold>,
  pub path: String,
  pub checkouts: Vec<String>,
  pub heads: Vec<LaidTree>,
  pub within: String,
  /// How the words spell the checkout's top, each written there as the bench's top.
  pub from: Vec<String>,
  /// What each tree copied for a close held as its copy began; none for any other bench.
  pub stood: Vec<Stood>,
  /// Whether it is a close bench, whose build directory the run there marks.
  pub close: bool,
}
