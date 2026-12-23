//! The two placements that send a run elsewhere (docs/boundary.md, 「Placement」), members of the placement
//! type: the placed machine the settings name, reached over `ssh`, where the run is the testbed's `placed`
//! verb in a bench copy of the checkout; and the placement endpoint asked over HTTP, whose answer names the
//! bench and the run's event stream. Either way the caller makes the bench ready over `ssh`: the commit
//! pushed into it, the open files and the outside trees copied over, and the output and the result come back.
//! While the run lasts it stands here as a placed run of its lane, running once the far side says its turn
//! there came (docs/boundary.md, 「A run placed elsewhere stands here too」).

use std::io::{BufRead as _, BufReader, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::missing::MACHINE_VARIABLE;
use bmo_testbed_core::placement::{
  Closed, Fill, LOADED_EXIT_CODE, PlaceAsk, PlacedRun, Placement, SetAsk, lane_closed, lane_taken,
  lane_takes, machine_loaded,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::run::begun_log;
use bmo_testbed_core::silence::{Heard, Silence, said_while_quiet};
use bmo_testbed_core::turn::{
  Env, FRONT_VARIABLE, Lane, NEXT_VARIABLE, NOT_RUN_EXIT_CODE, process_env, stands_at_front, stands_next,
};
use bmo_testbed_core::verb::home_of;
use bmo_testbed_deploy::expansion::{Reach, committed_tree, normalize, outside_roots, outside_roots_at};
use bmo_testbed_suite::cargo::CACHE_PROGRAM;
use bmo_testbed_suite::crates::{CLOSE_BENCH_VARIABLE, checkout_target_name};
use bmo_testbed_suite::quick::shared_versions::{main_shared_text, shared_checkout};
use bmo_testbed_suite::setup::setup_lines;
use futures_util::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sse_stream::SseStream;

use crate::cargo::{forget_sent, gigabytes, sent_due};
use crate::seen_outside::{commit_named, open_digest};
use crate::words::BINARY;

mod close_bench;
pub mod connection;
mod far_release;
pub mod git_ignored;
mod machine_hook;
mod outage;
mod shared_answer;

use connection::{
  PUSH_BROKE, RSYNC_BROKE, SSH_BROKE, again, ask_within, broke_on, connect_pauses, connecting, tried,
};

pub use close_bench::{Slot, close_here};
pub use far_release::{LiveRelease, MachineState, PLACED_TESTBED_LOCK, running_deploy_tree};
pub use machine_hook::{MACHINE_ENV_FILE, machine_hook, notice_hook};
pub use outage::{OUTAGE_DIR, Outage, RELEASE_FAILED_DIR, ReleaseFailure};

/// The variable naming the placement endpoint over the declaration's.
pub const PLACEMENT_VARIABLE: &str = "BMO_TESTBED_PLACEMENT";
/// The branch a bench is handed the caller's commit on.
pub const BENCH_BRANCH: &str = "bmo-bench";
/// The directory under the data root where a placed machine's lacking compile cache is remembered, one file
/// for the machine whose modification time says when the telling last went out (docs/boundary.md, 「The
/// placed machine」).
pub const CACHE_MISSING_DIR: &str = "testbed/placed-cache-missing";

// The sentinel lines the bench sweep's listing stands between: the machine answers one where its search path
// holds no compile cache, and the two others divide the runs' trees from the deployments'.
const CACHE_MISS_MARK: &str = "#cache-missing";
const BENCH_SECTION: &str = "#runs";
const DEPLOY_SECTION: &str = "#deployments";
const CLOSE_SECTION: &str = "#closes";

// How many trees one removal command is handed, so a machine's whole accumulation of leftovers is no one
// command line too long.
const SWEEP_CHUNK: usize = 60;

// The events a placed run's stream carries.
const OUTPUT_EVENT: &str = "output";
const RESULT_EVENT: &str = "result";

/// The placement endpoint asked over HTTP.
pub struct HttpPlacement {
  pub endpoint: String,
}

// What a run posts to the endpoint.
#[derive(Serialize)]
struct Asked<'a> {
  checkout: String,
  remote: String,
  commit: String,
  command: &'a [String],
  directory: String,
  lane: Lane,
  front: bool,
  next: bool,
}

/// Where the caller's copy of its checkout stands on the placed machine.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Bench {
  pub destination: String,
  pub path: String,
  #[serde(default = "Bench::ssh")]
  pub ssh: Vec<String>,
}

impl Bench {
  fn ssh() -> Vec<String> {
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

// What the endpoint answers.
#[derive(Deserialize)]
#[serde(tag = "place", rename_all = "lowercase")]
enum Answer {
  Local,
  Remote {
    machine: String,
    bench: Bench,
    run: String,
  },
}

// The result a placed run's stream ends on.
#[derive(Deserialize)]
struct Ended {
  line: String,
  code: i64,
}

fn git(dir: &Path, args: &[&str]) -> String {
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
fn place_in_checkout(dir: &Path) -> String {
  git(dir, &["rev-parse", "--show-prefix"]).trim_end_matches('/').to_owned()
}

/// Whether a run stays here for the directory it was started in: one the bench copy leaves out, a folder git
/// ignores in its checkout or one inside it, which the bench would not hold; said on a line naming it. A
/// directory in no checkout is not kept for this: its copy says what fails there.
fn kept_outside_copy(ask: &PlaceAsk<'_>) -> bool {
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

fn quoted(word: &str) -> String {
  shlex::try_quote(word).map_or_else(|_| word.to_owned(), |word| word.into_owned())
}

// The words as one command line a shell reads back into them, as `rsync -e` and `GIT_SSH_COMMAND` take one.
fn shell_line(words: &[String]) -> String {
  words.iter().map(|word| quoted(word)).collect::<Vec<_>>().join(" ")
}

fn said(output: &std::io::Result<Output>) -> String {
  match output {
    Ok(done) => String::from_utf8_lossy(&done.stderr).trim().to_owned(),
    Err(why) => why.to_string(),
  }
}

fn succeeded(output: &std::io::Result<Output>) -> bool {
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
}

/// A repository holding shared versions, and the place there of the checkout the registry finds it by.
#[derive(Clone, PartialEq, Eq)]
struct SharedCopy {
  repository: String,
  place: String,
}

// Whether `tree`, laid at `place`, is a checkout of a shared repository laid anywhere but at the place of the
// copy `shared` names the run finds it by: a worker's copy, or the shared copy itself reached through a link
// that stands at another path, as a borrowed work tree's link into its base checkout does.
fn another_shared_copy(tree: &Path, place: &str, shared: &[SharedCopy]) -> bool {
  !shared.is_empty()
    && Repository::read(tree)
      .is_ok_and(|read| shared.iter().any(|copy| copy.place != place && read.name() == copy.repository))
}

/// A tree laid beside the bench at its place under the bench root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BenchTree {
  /// A tree copied as it stands in its checkout, open files and all: what a run reads.
  AsItStands { tree: PathBuf, place: String },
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
fn far_path(path: &str) -> String {
  match path.strip_prefix("~/") {
    Some(rest) => format!("~/{}", quoted(rest)),
    None => quoted(path),
  }
}

// The words a command is run by, its program first: with the connection's options where `ssh` reaches a
// machine, the settings' own alone for this one, whose shell takes none of them.
fn reaching(ssh: &[String], destination: &str) -> Vec<String> {
  if destination.is_empty() { ssh.to_vec() } else { connecting(ssh) }
}

// The bytes written to a file on the far machine through one `ssh` command reading them from its input: into a
// file beside it named by the far shell's process, given the octal `mode` where one is named, then renamed over
// it, so a run there reading the file reads the whole of one content or the other, and a process running the
// file there goes on with the one it started.
fn laid_over(
  pauses: &[Duration],
  ssh: &[String],
  destination: &str,
  file: &str,
  bytes: &[u8],
  mode: Option<&str>,
) -> std::io::Result<Output> {
  let far = far_path(file);
  let moded = mode.map_or_else(String::new, |mode| format!("chmod {mode} {far}.$$ && "));
  let line = format!("cat > {far}.$$ && {moded}mv -f {far}.$$ {far}");
  let words = reaching(ssh, destination);
  let (program, options) = words.split_at(1);

  tried(pauses, None, SSH_BROKE, || {
    fed(
      Command::new(&program[0])
        .args(options)
        .args((!destination.is_empty()).then_some(destination))
        .arg(&line),
      bytes,
    )
  })
}

// The command run with the bytes on its input. The input is closed before the wait, which ends the command's
// reading, and the command is waited on whether or not the writing went through; a command that failed is
// answered as it ended, since a refused connection also breaks the pipe it was being written through.
fn fed(command: &mut Command, input: &[u8]) -> std::io::Result<Output> {
  let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
  let written = child.stdin.take().map_or(Ok(()), |mut pipe| pipe.write_all(input));
  let done = child.wait_with_output()?;

  if done.status.success() {
    written?;
  }

  Ok(done)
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
  pauses: &[Duration],
  ssh_command: &str,
  from: &Path,
  to: &str,
  kept: &[String],
  protected: &[Vec<u8>],
) -> Result<(), String> {
  let left_out = git_ignored::ignored_in(from)?;
  let rule = |kind: &[u8], pattern: &[u8]| [kind, pattern, b"\0"].concat();
  let rules: Vec<u8> = left_out
    .iter()
    .map(|path| rule(b"- ", &git_ignored::rsync_pattern(path)))
    .chain(kept.iter().map(|pattern| rule(b"- ", pattern.as_bytes())))
    .chain(protected.iter().map(|path| rule(b"P ", &git_ignored::rsync_pattern(path))))
    .collect::<Vec<Vec<u8>>>()
    .concat();

  let done = tried(pauses, None, RSYNC_BROKE, || {
    fed(
      Command::new("rsync")
        .args(["-a", "--no-times", "--checksum", "--delete"])
        .args(["--exclude", ".git", "--from0", "--filter=. -", "-e", ssh_command])
        .arg(format!("{}/", from.display()))
        .arg(format!("{to}/")),
      &rules,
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

// The repository put at its commit at its place there, through `ssh`; the line saying what failed where a
// step did.
fn put_at_commit(
  bench: &Bench,
  ssh: &dyn Fn(String) -> std::io::Result<Output>,
  ssh_command: &str,
  pauses: &[Duration],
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

  let pushed = tried(pauses, None, PUSH_BROKE, || {
    Command::new("git")
      .args(["push", "-q", "--force"])
      .arg(bench.at(at.place))
      .arg(format!("{}:refs/heads/{BENCH_BRANCH}", at.commit))
      .current_dir(at.repository)
      .env("GIT_SSH_COMMAND", ssh_command)
      .stdin(Stdio::null())
      .output()
  });

  if !succeeded(&pushed) {
    return Err(failed(&said_of.unpushed, &pushed));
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
  let pauses = source.pauses;
  let ssh = |line: String| {
    tried(pauses, None, SSH_BROKE, || {
      Command::new(&program[0])
        .args(options)
        .args((!bench.destination.is_empty()).then_some(&bench.destination))
        .arg(&line)
        .stdin(Stdio::null())
        .output()
    })
  };

  // A bench for a deployment is the commit alone: whatever an earlier run's open files, its setup or its build
  // left standing goes, ignored or not.
  put_at_commit(
    bench,
    &ssh,
    &ssh_command,
    pauses,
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

    rsync_over(pauses, &ssh_command, checkout, &bench.at(&bench.path), &[], &protected)
      .map_err(|said| fill_marks(&said_of.uncopied, &[("said", &said)]))?;
  }

  for laid_tree in &source.trees {
    let (tree, place) = match laid_tree {
      BenchTree::AsItStands { tree, place } => (tree, place),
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
          pauses,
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
    let made = ssh(format!("mkdir -p {}", far_path(place)));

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
    // The copy of a tree there holds no repository, so what it keeps is what git ignores in the tree here.
    rsync_over(pauses, &ssh_command, tree, &bench.at(place), &kept, &[]).map_err(|said| {
      fill_marks(&said_of.tree_uncopied, &[("tree", &tree.to_string_lossy()), ("said", &said)])
    })?;
  }

  for (file, text) in &source.laid {
    let laid = laid_over(pauses, &bench.ssh, &bench.destination, file, text.as_bytes(), None);

    if !succeeded(&laid) {
      return Err(fill_marks(&said_of.file_unlaid, &[("file", file), ("said", &said(&laid))]));
    }
  }

  Ok(())
}

/// What a tree copied as it stands held: its commit and the digest of its open files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stood {
  pub tree: PathBuf,
  commit: Option<String>,
  open: Option<Option<String>>,
}

impl Stood {
  fn of(tree: &Path) -> Self {
    Self {
      tree: tree.to_path_buf(),
      commit: commit_named(tree, "HEAD"),
      open: open_digest(tree),
    }
  }

  fn at(tree: &Path, commit: &str) -> Self {
    Self {
      commit: Some(commit.to_owned()),
      ..Self::of(tree)
    }
  }

  fn still(&self) -> bool {
    Self::of(&self.tree) == *self
  }
}

fn stood(trees: &[BenchTree]) -> Vec<Stood> {
  trees
    .iter()
    .filter_map(|tree| match tree {
      BenchTree::AsItStands { tree, .. } => Some(Stood::of(tree)),
      BenchTree::Committed { .. } => None,
    })
    .collect()
}

// Whether a line of the far run's output is the one saying its turn there came.
fn says_turn_came(line: &[u8]) -> bool {
  says(line, &LANES.placed.turn_came)
}

// Whether a line of the far run's output is these words and no more.
fn says(line: &[u8], words: &str) -> bool {
  let line = line.strip_suffix(b"\n").unwrap_or(line);

  line.strip_suffix(b"\r").unwrap_or(line) == words.as_bytes()
}

// The log a line of the far run's output says its command writes there, where it is that start line.
fn says_begun(line: &[u8]) -> Option<PathBuf> {
  let line = String::from_utf8_lossy(line);

  begun_log(line.trim_end_matches(['\n', '\r']))
}

// The far run's standard error passed on to this process's as it comes, line by line, but for three lines that
// go no further: the one saying the run's line reached the machine, noted in `kept`, where one is handed; the
// one saying its turn there came, which marks the placed run running here, where one stands; and the one naming
// its log there, handed to `begun`. Each failing log a line names as kept there is noted in
// `kept`, where one is handed.
fn passed_on(
  from: impl Read,
  placed: Option<&PlacedRun<'_>>,
  kept: Option<&KeptThere>,
  mut begun: impl FnMut(&Path),
) {
  let mut from = BufReader::new(from);
  let mut line = Vec::new();
  let mut to = std::io::stderr();

  while from.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
    if says(&line, &LANES.placed.reached_there) {
      if let Some(kept) = kept {
        kept.reached.store(true, Ordering::Relaxed);
      }
    } else if says_turn_came(&line) {
      if let Some(placed) = placed {
        placed.turn_came();
      }
    } else if let Some(far) = says_begun(&line) {
      begun(&far);
    } else {
      if let Some(kept) = kept {
        kept.hear(&line);
      }

      if !kept.is_some_and(|kept| kept.hold(&line, false)) {
        let _ = to.write_all(&line).and_then(|()| to.flush());
      }
    }

    line.clear();
  }
}

// The far run's standard output passed on to this process's as it comes, line by line, each failing log a line
// names as kept there noted in `kept`. Writing on stops once standard output refuses, and the stream is still
// read to its end, so the far side never stalls on a full pipe.
fn passed_out(from: impl Read, kept: &KeptThere) {
  let mut from = BufReader::new(from);
  let mut line = Vec::new();
  let mut to = std::io::stdout();
  let mut writing = true;

  while from.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
    kept.hear(&line);
    kept.last_said(&line);

    if writing && !kept.hold(&line, true) {
      writing = to.write_all(&line).and_then(|()| to.flush()).is_ok();
    }

    line.clear();
  }
}

// The failing logs a far run's output named as kept there, gathered as its lines pass, each once; the last
// line its standard output gave that was not blank, which a verb asked `--json` answers on; and the lines naming
// the run's own log there, held back until the log is brought here and the line can name the copy.
#[derive(Debug, Default)]
struct KeptThere {
  reached: AtomicBool,
  paths: Mutex<Vec<String>>,
  last: Mutex<Option<String>>,
  held: Mutex<Vec<HeldLine>>,
}

// A line of the far run's output naming its log there: the stream it came on, the line, and the file there.
#[derive(Debug, Clone)]
struct HeldLine {
  out: bool,
  line: String,
  far: String,
}

impl HeldLine {
  // The line naming the copy here where the log was brought, and the file there, said as standing on that
  // machine, where it was not; a `--json` command run names no log for one not brought, as for any run placed
  // elsewhere.
  fn rewritten(&self, here: Option<&Path>, machine: &str) -> String {
    if let Ok(serde_json::Value::Object(mut run)) = serde_json::from_str(self.line.trim()) {
      let path = here.map_or_else(String::new, |here| here.display().to_string());

      run.insert("logPath".to_owned(), serde_json::Value::String(path));
      return serde_json::Value::Object(run).to_string();
    }

    let named = here.map_or_else(
      || fill_marks(&LANES.placed.run_log_there, &[("far", &self.far), ("machine", machine)]),
      |here| here.display().to_string(),
    );
    let line = self.line.trim_end();

    match line.rfind(&self.far) {
      Some(at) => format!("{}{named}{}", &line[..at], &line[at + self.far.len()..]),
      None => line.to_owned(),
    }
  }
}

impl KeptThere {
  // Notes the file a line names where it is a change check's `failing log kept:` line.
  fn hear(&self, line: &[u8]) {
    let Some(path) = kept_named(&String::from_utf8_lossy(line)) else { return };
    let mut paths = self.paths.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

    if !paths.contains(&path) {
      paths.push(path);
    }
  }

  // Holds back a line naming the run's own log there, `out` where it came on standard output; whether it was.
  fn hold(&self, line: &[u8], out: bool) -> bool {
    let line = String::from_utf8_lossy(line).into_owned();
    let Some(far) = run_log_named(&line) else { return false };

    self
      .held
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .push(HeldLine { out, line, far });
    true
  }

  // The lines held back, in the order they came.
  fn held(&self) -> Vec<HeldLine> {
    self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
  }

  // Notes a line of standard output as the last one, where it is not blank.
  fn last_said(&self, line: &[u8]) {
    let line = String::from_utf8_lossy(line).trim().to_owned();

    if !line.is_empty() {
      *self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(line);
    }
  }

  // The files noted, in the order their lines came.
  fn paths(&self) -> Vec<String> {
    self.paths.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
  }

  // The last line of standard output noted.
  fn last(&self) -> Option<String> {
    self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
  }
}

// The file a line of a change check's output names where it is its `failing log kept:` line, whatever
// repository name opens it; none for any other line.
fn kept_named(line: &str) -> Option<String> {
  let (before, after) = SUITE.check.kept.split_once("{path}")?;
  let line = line.trim_end();
  let at = line.find(before)?;
  let path = line[at + before.len()..].strip_suffix(after)?;

  (!path.is_empty()).then(|| path.to_owned())
}

// The run's own log a line of a far run's output names: a run's result line, a change check's `log:` line, or
// the `logPath` of a `--json` command run; none for any other line, or one naming no absolute path.
fn run_log_named(line: &str) -> Option<String> {
  let trimmed = line.trim();

  if trimmed.starts_with('{') {
    let run: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let path = run.get("logPath")?.as_str()?;

    return path.starts_with('/').then(|| path.to_owned());
  }

  named_after(&LANES.run.line, "{log}", trimmed)
    .or_else(|| named_after(&SUITE.check.log, "{path}", trimmed))
}

// The absolute path a line gives where the policy's `template` puts `mark`, read after the words that stand
// right before the mark in it; none where the line holds no such path.
fn named_after(template: &str, mark: &str, line: &str) -> Option<String> {
  let (before, after) = template.split_once(mark)?;
  let before = before.rsplit('}').next().unwrap_or(before);
  let at = line.rfind(before)?;
  let path = line[at + before.len()..].strip_suffix(after)?;

  path.starts_with('/').then(|| path.to_owned())
}

// The `ssh` copying a log of the placed machine into this one's copy while the run there goes. Dropped, it is
// ended at once.
struct Copying {
  child: Child,
  copy: PathBuf,
}

impl Copying {
  // The run there ended over a standing connection: its input closed, the follower ends by itself, taking the
  // `tail` there with it.
  fn ended(mut self) {
    drop(self.child.stdin.take());
    let _ = self.child.wait();
  }
}

impl Drop for Copying {
  fn drop(&mut self) {
    drop(self.child.stdin.take());
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

// A run the placed machine dropped: the line saying so, and the code of a run not run.
fn dropped(machine: &str, said: &str) -> u8 {
  println!("{}", fill_marks(&LANES.run.dropped, &[("machine", machine), ("said", said)]));
  NOT_RUN_EXIT_CODE
}

impl HttpPlacement {
  // The endpoint's answer to the run, or why there is none that reads.
  async fn asked(&self, client: &reqwest::Client, asked: &Asked<'_>) -> Result<Answer, String> {
    let answered = client
      .post(&self.endpoint)
      .json(asked)
      .send()
      .await
      .and_then(reqwest::Response::error_for_status)
      .map_err(|why| why.to_string())?;

    answered.json::<Answer>().await.map_err(|why| why.to_string())
  }

  // The run read off its stream: its output to standard error, its result line to standard output.
  async fn streamed(
    client: &reqwest::Client,
    machine: &str,
    run: &str,
    placed: &PlacedRun<'_>,
    heard: &AtomicU64,
  ) -> u8 {
    let said = &LANES.placed;
    let opened = client.get(run).send().await.and_then(reqwest::Response::error_for_status);
    let response = match opened {
      Ok(response) => response,
      Err(why) => return dropped(machine, &fill_marks(&said.unread, &[("why", &why.to_string())])),
    };
    let mut events = std::pin::pin!(SseStream::from_bytes_stream(response.bytes_stream()));

    while let Some(event) = events.next().await {
      let Ok(event) = event else { break };
      let data = event.data.unwrap_or_default();

      heard.fetch_add(1, Ordering::Relaxed);

      match event.event.as_deref() {
        Some(OUTPUT_EVENT) if says_turn_came(data.as_bytes()) => placed.turn_came(),
        // The run there is not followed over this road, and its path is none of this machine's.
        Some(OUTPUT_EVENT) if says_begun(data.as_bytes()).is_some() => {}
        Some(OUTPUT_EVENT) => eprintln!("{data}"),
        Some(RESULT_EVENT) => match serde_json::from_str::<Ended>(&data) {
          Ok(ended) => {
            println!("{}", ended.line);
            return u8::try_from(ended.code).unwrap_or(1);
          }
          Err(why) => return dropped(machine, &fill_marks(&said.unread, &[("why", &why.to_string())])),
        },
        _ => {}
      }
    }

    dropped(machine, &said.no_result)
  }

  async fn placed(&self, ask: &PlaceAsk<'_>, heard: &AtomicU64) -> Option<u8> {
    let found = git(&ask.cwd, &["rev-parse", "--show-toplevel"]);
    let checkout = if found.is_empty() { ask.cwd.clone() } else { PathBuf::from(found) };
    let remote = reachable_remote(&checkout);
    let asked = Asked {
      checkout: checkout.to_string_lossy().into_owned(),
      remote: remote.clone(),
      commit: git(&checkout, &["rev-parse", "HEAD"]),
      command: ask.command,
      directory: place_in_checkout(&ask.cwd),
      lane: ask.lane,
      front: stands_at_front(ask.env),
      next: stands_next(ask.env),
    };
    // The endpoint is named by the deployment: a loopback one is reached by its socket where one
    // answers beside its port on this machine, an endpoint elsewhere by the address itself.
    let client = bmo_app_transport::client(&self.endpoint).unwrap_or_default();
    let local = |why: &str| {
      eprintln!("{}", fill_marks(&LANES.placed.local, &[("endpoint", &self.endpoint), ("why", why)]));
      None
    };

    match self.asked(&client, &asked).await {
      Ok(Answer::Local) => None,
      Ok(Answer::Remote {
        machine,
        bench,
        run,
      }) => {
        let placed = PlacedRun::stand(ask, &checkout, &machine);
        let pauses = connect_pauses();
        let source = BenchSource {
          checkout: &checkout,
          remote: &remote,
          commit: &asked.commit,
          open_files: true,
          trees: Vec::new(),
          laid: Vec::new(),
          pauses: &pauses,
        };

        if let Err(said) = ready_bench(&bench, &source) {
          return Some(dropped(&machine, &said));
        }

        eprintln!(
          "{}",
          fill_marks(&LANES.placed.running, &[("machine", &machine), ("bench", &bench.path)])
        );

        Some(Self::streamed(&client, &machine, &run, &placed, heard).await)
      }
      Err(why) => local(&why),
    }
  }
}

impl Placement for HttpPlacement {
  fn place(&self, ask: &PlaceAsk<'_>) -> Option<u8> {
    if kept_outside_copy(ask) {
      return None;
    }

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
    let heard = AtomicU64::new(0);

    // The endpoint names the machine only once it answers, so the line names the endpoint.
    standing(&self.endpoint, &heard, || runtime.block_on(self.placed(ask, &heard)))
  }
}

/// The placed machine the settings name (docs/boundary.md, 「The placed machine」), read from
/// `<data root>/env/placement.toml`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MachineSettings {
  /// The machine as this machine's `ssh` reaches it; none where placement is paused (docs/boundary.md, 「The
  /// placed machine」).
  #[serde(default)]
  pub destination: Option<String>,
  #[serde(default)]
  pub machine: Option<String>,
  #[serde(default = "MachineSettings::bench")]
  pub bench: String,
  /// The deployments' bench root there, apart from the runs' (docs/boundary.md, 「A deployment's bench stands
  /// apart」).
  #[serde(default = "MachineSettings::deploy_bench")]
  pub deploy_bench: String,
  /// The root of the benches a close's check runs in, there and on this machine (docs/boundary.md, 「The
  /// close's benches」).
  #[serde(default = "MachineSettings::close_bench")]
  pub close_bench: String,
  #[serde(default = "Bench::ssh")]
  pub ssh: Vec<String>,
  #[serde(default = "MachineSettings::testbed")]
  pub testbed: String,
  #[serde(default = "MachineSettings::cargo_target")]
  pub cargo_target: String,
  /// The free space in gigabytes below which a disk there sends `placed-disk-low`; the prune policy's where
  /// none is named.
  #[serde(default)]
  pub disk_free_gigabytes: Option<f64>,
  /// The paths there whose disks' free space is read beside the build directory's.
  #[serde(default)]
  pub disk_paths: Vec<String>,
  /// The machines a run that can be placed goes to, first choice first, by name; the placed machine, then this
  /// one, where none is named (docs/boundary.md, 「Placement」).
  #[serde(default)]
  pub order: Option<Vec<String>>,
  /// The machines a change check over several checkouts goes to, first choice first, by name; the placed
  /// machine alone where none is named (docs/boundary.md, 「Placement」).
  #[serde(default)]
  pub combined_order: Option<Vec<String>>,
  /// How a run chooses among the machines of its order: `order`, the first that takes it, where none is named;
  /// or `even`, the one whose lane stands least full, so the machines share the runs (docs/boundary.md,
  /// 「Placement」).
  #[serde(default)]
  pub balance: Option<String>,
}

/// A machine of the placement order: this one, or the placed machine the settings name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ordered {
  Here,
  Placed,
}

/// The filesystem holding a disk path of the placed machine: its source, which for a WSL drive mount is the
/// drive itself, and its free space in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FarDisk {
  pub source: String,
  pub free_bytes: u64,
}

// `findmnt`'s JSON answer for one target: the filesystems holding it, the deepest mount first.
#[derive(Deserialize)]
struct Mounts {
  filesystems: Vec<Mount>,
}

#[derive(Deserialize)]
struct Mount {
  source: String,
  avail: MountBytes,
}

// A size in `findmnt`'s JSON: a number, or a string of digits where its version writes every column as text.
#[derive(Deserialize)]
#[serde(untagged)]
enum MountBytes {
  Number(u64),
  Text(String),
}

impl Mount {
  fn disk(self) -> Option<FarDisk> {
    let free_bytes = match self.avail {
      MountBytes::Number(bytes) => bytes,
      MountBytes::Text(text) => text.parse().ok()?,
    };

    Some(FarDisk {
      source: self.source,
      free_bytes,
    })
  }
}

/// Where the placed machine keeps the user units laid on it, under its home.
pub const FAR_UNIT_DIR: &str = "~/.config/systemd/user";

/// The settings file's name under the data root's `env/`.
pub const PLACEMENT_SETTINGS: &str = "placement.toml";

/// How the placement settings under a data root stand, as `status` names them (docs/boundary.md, 「`status`」).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementState {
  /// They name a placed machine.
  Placed,
  /// They name no destination, so every run runs here.
  Paused,
  /// No settings file stands.
  None,
  /// The file does not read.
  Unread,
}

impl PlacementState {
  /// How the settings under a data root stand now.
  pub fn of(data_root: &Path) -> Self {
    match MachineSettings::read(data_root) {
      None => Self::None,
      Some(Err(_)) => Self::Unread,
      Some(Ok(settings)) if settings.paused() => Self::Paused,
      Some(Ok(_)) => Self::Placed,
    }
  }

  /// The word `status --json` answers it by.
  pub fn word(self) -> &'static str {
    match self {
      Self::Placed => "placed",
      Self::Paused => "paused",
      Self::None => "none",
      Self::Unread => "unread",
    }
  }

  /// The line `status` says of it, where it says one: placement paused, naming the settings file.
  pub fn line(self, data_root: &Path) -> Option<String> {
    let file = data_root.join("env").join(PLACEMENT_SETTINGS);

    (self == Self::Paused).then(|| fill_marks(&LANES.placed.paused, &[("file", &file.to_string_lossy())]))
  }
}

impl MachineSettings {
  fn bench() -> String {
    "~/.local/share/bmo/bench".to_owned()
  }

  fn deploy_bench() -> String {
    "~/.local/share/bmo/deploy-bench".to_owned()
  }

  fn close_bench() -> String {
    "~/.local/share/bmo/close-bench".to_owned()
  }

  fn testbed() -> String {
    "~/.local/share/bmo-testbed/deploy/bin/bmo-testbed".to_owned()
  }

  fn cargo_target() -> String {
    "~/.local/share/bmo/cargo-target".to_owned()
  }

  /// Whether a run chooses the least full machine of its order rather than the first that takes it.
  pub fn even(&self) -> bool {
    self.balance.as_deref().map(str::trim) == Some("even")
  }

  /// The settings under a data root: none where no file stands there, the reason where one does not read.
  pub fn read(data_root: &Path) -> Option<Result<Self, String>> {
    let file = data_root.join("env").join(PLACEMENT_SETTINGS);
    let text = std::fs::read_to_string(&file).ok()?;

    let unsettled =
      |why: &str| fill_marks(&LANES.placed.unsettled, &[("file", &file.to_string_lossy()), ("why", why)]);

    Some(
      toml::from_str::<Self>(&text)
        .map_err(|why| unsettled(&why.to_string()))
        .and_then(|settings| match settings.disk_free_gigabytes {
          Some(floor) if !floor.is_finite() || floor < 0.0 => Err(unsettled(&LANES.placed.negative_floor)),
          _ => Ok(settings),
        })
        .and_then(|settings| match settings.order().and(settings.combined_order()) {
          Ok(_) => Ok(settings),
          Err(why) => Err(unsettled(&why)),
        }),
    )
  }

  /// The placement order, first choice first: the machines the settings' `order` names, each by the placed
  /// machine's label or this machine's name, or the placed machine then this one where it names none. Why it
  /// does not read where it is empty, names a machine twice or names one that is neither.
  pub fn order(&self) -> Result<Vec<Ordered>, String> {
    match &self.order {
      Some(names) => self.ordered(names),
      None if self.paused() => Ok(vec![Ordered::Here]),
      None => Ok(vec![Ordered::Placed, Ordered::Here]),
    }
  }

  /// The order a change check over several checkouts walks, first choice first: the machines the settings'
  /// `combined_order` names, read as `order` is, or the placed machine alone where it names none, so the set
  /// never falls to this machine.
  pub fn combined_order(&self) -> Result<Vec<Ordered>, String> {
    match &self.combined_order {
      Some(names) => self.ordered(names),
      None if self.paused() => Ok(vec![Ordered::Here]),
      None => Ok(vec![Ordered::Placed]),
    }
  }

  /// Whether placement is paused: the settings name no `destination`, so no machine is placed and every run
  /// runs here, the rest of the file read all the same (docs/boundary.md, 「The placed machine」).
  pub fn paused(&self) -> bool {
    self.destination.is_none()
  }

  /// The machine as this machine's `ssh` reaches it, empty where placement is paused; a placement is made only
  /// of settings that name one.
  pub fn destination(&self) -> &str {
    self.destination.as_deref().unwrap_or_default()
  }

  // The machines named, each by the placed machine's label or this machine's name; why the names do not read
  // where they are none, name a machine twice or name one that is neither.
  fn ordered(&self, names: &[String]) -> Result<Vec<Ordered>, String> {
    let words = &LANES.placed;

    if names.is_empty() {
      return Err(words.order_empty.clone());
    }

    let mut order = Vec::with_capacity(names.len());

    for name in names {
      let ordered = if *name == words.here {
        Ordered::Here
      } else if self.paused() {
        return Err(fill_marks(&words.order_paused, &[("name", name), ("here", &words.here)]));
      } else if name == self.label() {
        Ordered::Placed
      } else {
        return Err(fill_marks(
          &words.order_unknown,
          &[("name", name), ("machine", self.label()), ("here", &words.here)],
        ));
      };

      if order.contains(&ordered) {
        return Err(fill_marks(&words.order_twice, &[("name", name)]));
      }

      order.push(ordered);
    }

    Ok(order)
  }

  /// The free space below which a disk there sends `placed-disk-low`, in bytes.
  pub fn disk_floor_bytes(&self) -> u64 {
    let gigabytes = self.disk_free_gigabytes.unwrap_or(PRUNE.placed_disk_free_gigabytes);

    (gigabytes * 1e9) as u64
  }

  /// The paths there whose disks' free space is read: the build directory's, then each the settings name,
  /// once each.
  pub fn disk_paths(&self) -> Vec<String> {
    let mut paths = vec![self.cargo_target.clone()];

    for path in &self.disk_paths {
      if !paths.contains(path) {
        paths.push(path.clone());
      }
    }

    paths
  }

  /// The label the lines name the machine by.
  pub fn label(&self) -> &str {
    self.machine.as_deref().unwrap_or_else(|| self.destination())
  }

  /// Where a tree of this machine stands under the root of a bench made ready for `purpose`: at its path
  /// under this machine's home, or at its whole path where it stands outside it.
  pub fn place_of(&self, purpose: BenchFor<'_>, tree: &Path, home: &Path) -> String {
    let relative = tree.strip_prefix(home).unwrap_or(tree);

    format!("{}/{}", purpose.root(self), relative.to_string_lossy().trim_start_matches('/'))
  }

  fn as_bench(&self, path: String) -> Bench {
    Bench {
      destination: self.destination().to_owned(),
      path,
      ssh: self.ssh.clone(),
    }
  }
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
  fn place(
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
  pub path: String,
  pub checkouts: Vec<String>,
  pub heads: Vec<String>,
  pub within: String,
  /// What each tree copied for a close held as its copy began; none for any other bench.
  pub stood: Vec<Stood>,
  /// Whether it is a close bench, whose build directory the run there marks.
  pub close: bool,
}

/// A machine's own answer about a lane: why it takes no run, with the line it said, where it takes none.
struct FarLane {
  closed: Option<Closed>,
  said: String,
}

/// The placed machine, a member of the placement type: every run goes there over `ssh`, as the testbed's
/// `placed` verb in a bench copy of the checkout.
pub struct MachinePlacement {
  pub settings: MachineSettings,
  pub home: PathBuf,
  /// The testbed deploy tree whose live release the testbed there is kept to (docs/boundary.md, 「The placed
  /// machine」); none where this one runs from no release, such as a checkout's own build, and then nothing is
  /// compared.
  pub deploy_tree: Option<PathBuf>,
  /// The data root, whose `locks/` holds the lock every bringing of the testbed there to a release holds.
  pub data_root: PathBuf,
  /// Where the machine's own events go: its outage, its return and a testbed there that could not be brought to the
  /// live release (docs/boundary.md, 「Events」).
  pub hook: Hook,
  /// The pauses between the tries of a command there whose connection is refused or breaks.
  pub pauses: Vec<Duration>,
}

/// Why the binaries were not read back: the line saying so, and whether the connection broke under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfetched {
  pub said: String,
  pub broken: bool,
}

/// What words run on the placed machine came to: the code they ended with there, or the connection broken
/// under them, `ssh`'s own 255 or no code at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FarEnd {
  Ended(u8),
  Broken,
}

/// What words run on the placed machine came to, read back: how they ended, the last line their standard output
/// gave that was not blank, and each failing log they kept there, brought here (docs/boundary.md, 「The placed
/// machine」).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FarRun {
  pub end: FarEnd,
  pub last_line: Option<String>,
  pub brought: Vec<PathBuf>,
}

impl MachinePlacement {
  /// The placement under a data root, its benches standing under the home `env` names and its events going to the
  /// machine's own hook: none where the settings name no machine or do not read, the reason said on a line; the
  /// line naming `HOME` where they name one and `env` names no home.
  pub fn named(data_root: &Path, env: &Env) -> Option<Result<Self, String>> {
    match MachineSettings::read(data_root)? {
      Ok(settings) if settings.paused() => None,
      Ok(settings) => Some(home_of(env).map(|home| Self {
        settings,
        home,
        deploy_tree: running_deploy_tree(),
        data_root: data_root.to_path_buf(),
        hook: machine_hook(data_root, &process_env()),
        pauses: connect_pauses(),
      })),
      Err(why) => {
        eprintln!("{why}");
        None
      }
    }
  }

  // Whether the benches stand on this machine, which names no destination and is reached by its own shell.
  fn on_this_machine(&self) -> bool {
    self.settings.destination.is_none()
  }

  // Every command run there over `ssh`, the connection asked to answer at the lanes policy's pace after the
  // settings' own options, so one that dies under a silent command ends as broken instead of standing for ever
  // (docs/boundary.md, 「The placed machine」).
  fn ssh(&self) -> Command {
    let words = reaching(&self.settings.ssh, self.settings.destination());
    let (program, options) = words.split_at(1);
    let mut command = Command::new(&program[0]);

    command.args(options).args(self.settings.destination.as_deref()).stdin(Stdio::null());
    command
  }

  // The line run there and read back, tried again where the connection is refused or breaks.
  fn ran_there(&self, line: &str) -> std::io::Result<Output> {
    tried(&self.pauses, None, SSH_BROKE, || self.ssh().arg(line).output())
  }

  // Whether the machine takes a command at all, tried again only for as long as that question is given.
  fn probed(&self) -> std::io::Result<Output> {
    tried(&self.pauses, Some(ask_within()), SSH_BROKE, || self.ssh().arg("true").output())
  }

  /// The units a release marks for this machine laid there (docs/deploy.md, 「The unit links」): each written
  /// whole under that machine's user units and renamed over whatever stood at its name, that account's login
  /// linger turned on so its user manager and every timer laid on it stand past the connection that laid them
  /// (its failure said on a line, the units laid all the same), then its service manager reloaded and each
  /// timer enabled and started; what that machine or `ssh` said where a step failed.
  pub fn lay_units(&self, units: &[(String, String)], timers: &[String]) -> Result<(), String> {
    let made = self.ran_there(&format!("mkdir -p {}", far_path(FAR_UNIT_DIR)));

    if !succeeded(&made) {
      return Err(said(&made));
    }

    for (name, text) in units {
      let file = format!("{FAR_UNIT_DIR}/{name}");
      let destination = self.settings.destination();
      let laid = laid_over(&self.pauses, &self.settings.ssh, destination, &file, text.as_bytes(), None);

      if !succeeded(&laid) {
        return Err(said(&laid));
      }
    }

    let linger = self.ran_there("loginctl enable-linger");

    if !succeeded(&linger) {
      eprintln!(
        "{}",
        fill_marks(
          &LANES.placed.linger_unenabled,
          &[("machine", self.settings.label()), ("said", &said(&linger))]
        )
      );
    }

    let started = std::iter::once("systemctl --user daemon-reload".to_owned())
      .chain(timers.iter().map(|timer| format!("systemctl --user enable --now {}", quoted(timer))))
      .collect::<Vec<_>>()
      .join(" && ");
    let done = self.ran_there(&started);

    if succeeded(&done) { Ok(()) } else { Err(said(&done)) }
  }

  /// The filesystem holding each disk path there (docs/deploy.md, 「The Cargo build directory」), in the
  /// settings' order, none for a path whose filesystem does not read; what `ssh` said where the machine was not
  /// reached.
  pub fn disk_free(&self) -> Result<Vec<(String, Option<FarDisk>)>, String> {
    let paths = self.settings.disk_paths();
    // One JSON value a path, in order: `findmnt`'s own answer for the filesystem holding it, or `null` where
    // `findmnt` cannot read the path.
    let line = paths
      .iter()
      .map(|path| {
        format!(
          "{{ findmnt --json --bytes --output SOURCE,AVAIL --target {} 2>/dev/null || echo null; }}",
          far_path(path)
        )
      })
      .collect::<Vec<_>>()
      .join("; ");
    let read = self.ran_there(&line);

    if !succeeded(&read) {
      return Err(said(&read));
    }

    let out = read.map(|done| String::from_utf8_lossy(&done.stdout).into_owned()).unwrap_or_default();
    let mut answers = serde_json::Deserializer::from_str(&out).into_iter::<Option<Mounts>>();

    Ok(
      paths
        .into_iter()
        .map(|path| {
          let disk = answers
            .next()
            .and_then(Result::ok)
            .flatten()
            .and_then(|mounts| mounts.filesystems.into_iter().next())
            .and_then(Mount::disk);

          (path, disk)
        })
        .collect(),
    )
  }

  /// Whether the machine takes a run of the lane now, as its `status --free` answers: seats free and the machine
  /// calm take it, every seat held or waited for takes one only where the machine stands `last` in the order,
  /// and a loaded machine or one whose disk reads below the settings' free floor takes none wherever it stands
  /// (docs/boundary.md, 「Placement」). Said on the `full` line where it takes none, carrying the line it gave,
  /// the line of the disk below its floor, or `no_answer` where the answer does not come. A machine turned
  /// away for a disk below the floor sweeps its benches there before the refusal is said; a refusal of
  /// seats or load sweeps nothing.
  pub fn takes_run(&self, lane: Lane, last: bool) -> bool {
    let FarLane { closed, said } = self.asked_lane(lane);

    if !lane_takes(closed, last) {
      eprintln!(
        "{}",
        fill_marks(&LANES.placed.full, &[("machine", self.settings.label()), ("why", &said)])
      );
      return false;
    }

    let Some(low) = self.disk_below_floor() else {
      return true;
    };

    // A sweep only ever takes space away, so the machine a run passes on from for want of it is the one
    // that gains most by sweeping before it says so (docs/boundary.md, 「The placed machine」).
    self.sweep_benches();

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.full, &[("machine", self.settings.label()), ("why", &low)])
    );

    false
  }

  // The line naming a disk of the machine below the settings' free floor, none where every disk that reads
  // stands at or above it. A disk whose free space does not read is said on a line and counts as above, and
  // so does every one at once where the reading itself does not come: the machine is never refused on a
  // figure it does not have (docs/boundary.md, 「Placement」).
  fn disk_below_floor(&self) -> Option<String> {
    let readings = match self.disk_free() {
      Ok(readings) => readings,
      Err(said) => {
        eprintln!(
          "{}",
          fill_marks(
            &LANES.placed.disk_unread_whole,
            &[("machine", self.settings.label()), ("said", &said)]
          )
        );
        return None;
      }
    };
    let floor = self.settings.disk_floor_bytes();
    let mut low = None;

    for (path, disk) in readings {
      let Some(disk) = disk else {
        eprintln!(
          "{}",
          fill_marks(&LANES.placed.disk_unread, &[("path", &path), ("machine", self.settings.label())])
        );
        continue;
      };

      if disk.free_bytes < floor && low.is_none() {
        low = Some(fill_marks(
          &LANES.placed.disk_low,
          &[
            ("path", &path),
            ("source", &disk.source),
            ("free", &gigabytes(disk.free_bytes)),
            ("floor", &gigabytes(floor)),
          ],
        ));
      }
    }

    low
  }

  /// What the machine's `status --free` said of the lane. An answer that does not come, or comes with a code
  /// naming no reason, is taken for every seat held or waited for, as an answer that does not say it takes one
  /// has always been.
  fn asked_lane(&self, lane: Lane) -> FarLane {
    let narrow = if lane == Lane::Narrow { " --narrow" } else { "" };
    let asked = self.ran_there(&format!("{} status --free{narrow}", self.settings.testbed));
    let (code, line) = match asked.as_ref() {
      Ok(done) => (done.status.code(), String::from_utf8_lossy(&done.stdout).trim().to_owned()),
      Err(_) => (None, String::new()),
    };
    let said = if line.is_empty() { LANES.placed.no_answer.clone() } else { line };

    FarLane {
      // An answer with no code at all, one ended on a signal, says nothing of the machine: full of seats.
      closed: match code {
        Some(0) => None,
        Some(code) if code == i32::from(LOADED_EXIT_CODE) => Some(Closed::Loaded(said.clone())),
        Some(_) | None => Some(Closed::Seats),
      },
      said,
    }
  }

  /// The machine of `order` whose lane stands least full, each read as its share of its own seats and the first
  /// of the order taken where two stand alike. A placed machine that is loaded, or does not answer, is passed
  /// over; this machine, loaded, only for a placed machine with a seat free, since a run waiting in another
  /// machine's line starts no sooner than one waiting here. None where every machine is passed over, and then
  /// the run runs here (docs/boundary.md, 「Placement」).
  pub fn least_full(&self, order: &[Ordered], env: &Env, lane: Lane) -> Option<Ordered> {
    let read: Vec<(Fill, Ordered)> = order
      .iter()
      .filter_map(|ordered| {
        let fill = match ordered {
          Ordered::Here => lane_taken(env, lane),
          Ordered::Placed => self.far_fill(lane)?,
        };

        Some((fill, *ordered))
      })
      .collect();
    let free_there = read.iter().any(|(fill, ordered)| *ordered == Ordered::Placed && fill.free());
    let here_passed = free_there && machine_loaded(env).is_some();

    read
      .into_iter()
      .filter(|(_, ordered)| !(here_passed && *ordered == Ordered::Here))
      .reduce(|least, next| if next.0.less_than(&least.0) { next } else { least })
      .map(|(_, ordered)| ordered)
  }

  /// How full the placed machine's lane stands, as its `status --fill` answers; a machine whose testbed does not
  /// answer that yet is read from its `status --free`, a free seat counted as an empty lane and a full one as a
  /// full lane, so it still takes runs until it is brought to the live release. None where it is loaded or does
  /// not answer.
  fn far_fill(&self, lane: Lane) -> Option<Fill> {
    let narrow = if lane == Lane::Narrow { " --narrow" } else { "" };
    let asked = self.ran_there(&format!("{} status --fill{narrow}", self.settings.testbed)).ok()?;

    if asked.status.code() == Some(i32::from(LOADED_EXIT_CODE)) {
      return None;
    }

    if asked.status.success()
      && let Some(fill) = Fill::read(&String::from_utf8_lossy(&asked.stdout))
    {
      return Some(fill);
    }

    match self.asked_lane(lane).closed {
      None => Some(Fill { taken: 0, seats: 1 }),
      Some(Closed::Seats) => Some(Fill { taken: 1, seats: 1 }),
      Some(Closed::Loaded(..)) => None,
    }
  }

  /// Whether the machine answers; what `ssh` said where it does not, on the `unreached` line.
  pub fn reached(&self) -> bool {
    match self.answers() {
      Ok(()) => true,
      Err(said) => {
        eprintln!(
          "{}",
          fill_marks(&LANES.placed.unreached, &[("machine", self.settings.label()), ("said", &said)])
        );
        false
      }
    }
  }

  /// The bench of a checkout made ready at a commit for `purpose`, its outside trees with it, and the
  /// checkout holding the shared versions the declaration names, found through this machine's registry; the
  /// bench's path there, and the far places of every tree copied, which are that run's checkouts there.
  /// Nothing is made ready where the testbed there is not the live testbed release.
  pub fn ready(&self, checkout: &Path, commit: &str, purpose: BenchFor<'_>) -> Result<ReadyBench, String> {
    self.live_there()?;
    self.made_ready(checkout, commit, purpose, &[], &[])
  }

  // The checkout the registry finds the shared repository of a declaration by, with the place there it is known
  // at; none where the declaration names no shared versions.
  fn shared_copy_of(
    &self,
    repo: &Repository,
    purpose: BenchFor<'_>,
  ) -> Result<Option<(SharedCopy, Repository)>, String> {
    let Some(shared) = &repo.declaration.check.shared_versions else {
      return Ok(None);
    };
    let there = shared_checkout(&shared.repository, &process_env())?;
    let place = match purpose {
      BenchFor::Close(slot) => slot.shared_place(&there.root, &shared.repository)?,
      BenchFor::Run | BenchFor::Deployment(_) => self.settings.place_of(purpose, &there.root, &self.home),
    };
    let copy = SharedCopy {
      repository: shared.repository.clone(),
      place,
    };

    Ok(Some((copy, there)))
  }

  // The bench made ready, the release there taken as already compared, no tree laid at or under a place
  // `benches` names: those are benches of their own, made ready beside it. `set_copies` are the shared copies
  // every checkout of a set declares, known to the run beside this checkout's own.
  fn made_ready(
    &self,
    checkout: &Path,
    commit: &str,
    purpose: BenchFor<'_>,
    benches: &[String],
    set_copies: &[SharedCopy],
  ) -> Result<ReadyBench, String> {
    // A bench of this machine takes its history from the push alone, with no remote to reach.
    let remote = if self.on_this_machine() { String::new() } else { reachable_remote(checkout) };
    // A deployment's bench lays the trees its commit's workspace names, never the checkout's working tree's
    // (docs/deploy.md, 「The releases」); a run's lays what the checkout names as it stands.
    let mut trees = match purpose {
      BenchFor::Deployment(_) => {
        let git = |line: &[String], cwd: &Path| bmo_testbed_deploy::run::run_quiet(line, Some(cwd));

        outside_roots_at(checkout, checkout, commit, Reach::Chained, &self.data_root, &git)?
      }
      BenchFor::Run | BenchFor::Close(_) => outside_roots(checkout, checkout, Reach::Chained)?,
    };
    // The shared versions' file as the shared checkout's main holds it, laid over that checkout's copy, since
    // the copy is its working tree and the run there reads the copy as it stands.
    let mut laid = Vec::new();
    let mut shared_apart = None;
    let mut shared_copies = set_copies.to_vec();
    // The declaration naming the sibling trees and the shared versions is the commit's for a deployment, so an
    // edit standing in the checkout lays nothing a deployment's gate reads (docs/boundary.md, 「The placed
    // machine」).
    let repo = match purpose {
      BenchFor::Deployment(_) => {
        Some(Repository::at_commit(checkout, commit).map_err(|refused| refused.0)?)
      }
      BenchFor::Run | BenchFor::Close(_) => Repository::read(checkout).ok(),
    };

    // The trees its tests read by a path no manifest names, laid as a tree a manifest names is: at the path
    // named, a link among them, since the tests there read that path.
    for sibling in repo.iter().flat_map(|repo| &repo.declaration.test.sibling_trees) {
      let named = checkout.join(sibling);

      std::fs::canonicalize(&named).map_err(|why| {
        fill_marks(
          &LANES.placed.sibling_absent,
          &[("tree", &sibling.to_string_lossy()), ("why", &why.to_string())],
        )
      })?;

      trees.push(normalize(&named));
    }

    if let Some(repo) = &repo
      && let Some((copy, there)) = self.shared_copy_of(repo, purpose)?
    {
      let file = &QUICK_CHECKS.shared_versions.file;

      laid.push((format!("{}/{file}", copy.place), main_shared_text(&there)?));

      // A close bench holds the shared copy apart from the trees it reads by path, which may be the same
      // repository at the place the build reads it.
      if matches!(purpose, BenchFor::Close(_)) {
        shared_apart = Some(BenchTree::AsItStands {
          tree: there.root,
          place: copy.place.clone(),
        });
      } else {
        trees.push(there.root);
      }

      shared_copies.push(copy);
    }

    // A checkout of a repository holding shared versions is that repository, known once by the copy of the
    // checkout the registry finds: the bench is listed only where it is that copy, so a worker's copy is never
    // a second checkout giving the name (docs/boundary.md, 「The placed machine」).
    let known_by_its_shared_copy = repo
      .as_ref()
      .is_some_and(|repo| shared_copies.iter().any(|copy| repo.name() == copy.repository));

    trees.sort();
    trees.dedup();

    // A tree of the shared repository laid at any place but its registry copy's, a worker's checkout a sibling
    // link reaches or a borrowed work tree's link into the copy itself, is laid where the build reads it and left
    // out of the run's registry, so the run knows that repository by the one copy the registry here finds. A
    // deployment lays a copy as its repository's committed tree, which is that copy.
    let mut unlisted: Vec<String> = Vec::new();

    for tree in trees.iter().filter(|_| purpose.open_files()) {
      let place = purpose.place(tree, checkout, &self.settings, &self.home)?;

      if another_shared_copy(tree, &place, &shared_copies) {
        unlisted.push(place);
      }
    }
    let mut trees = trees
      .iter()
      .map(|tree| purpose.tree(tree, checkout, &self.settings, &self.home))
      .collect::<Result<Vec<BenchTree>, String>>()?;

    trees.extend(shared_apart);

    // Two trees of one repository are that repository laid once.
    let mut seen = std::collections::HashSet::new();

    trees.retain(|tree| seen.insert(tree.place().to_owned()));
    let path = purpose.bench_place(&self.settings, checkout, &self.home);
    let (beside, trees): (Vec<BenchTree>, Vec<BenchTree>) = trees.into_iter().partition(|tree| {
      benches.iter().any(|bench| {
        *bench != path && (tree.place() == bench || tree.place().starts_with(&format!("{bench}/")))
      })
    });
    let places = trees.iter().map(|tree| tree.place().to_owned()).collect::<Vec<String>>();
    let checkouts = (!known_by_its_shared_copy)
      .then(|| path.clone())
      .into_iter()
      .chain(trees.iter().chain(&beside).map(|tree| tree.place().to_owned()))
      .filter(|place| !unlisted.contains(place))
      .collect();
    let heads = trees
      .iter()
      .filter_map(|tree| match tree {
        BenchTree::Committed { commit, .. } => Some(commit.clone()),
        BenchTree::AsItStands { .. } => None,
      })
      .collect();
    let source = BenchSource {
      checkout,
      remote: &remote,
      commit,
      open_files: purpose.open_files(),
      trees,
      laid,
      pauses: &self.pauses,
    };

    // Read before the copy, so a tree moving under it shows as moved afterwards.
    let stood = match purpose {
      BenchFor::Close(_) => {
        let mut stood = stood(&source.trees);

        // The checkout itself too, at the commit its bench is put at.
        stood.push(Stood::at(checkout, commit));
        stood
      }
      BenchFor::Run | BenchFor::Deployment(_) => Vec::new(),
    };

    ready_bench(&self.settings.as_bench(path.clone()), &source)?;

    if !purpose.open_files() {
      self.remove_stale_benches(checkout, commit, &path, &places);
      self.trees_stand(&places)?;
    }

    Ok(ReadyBench {
      path,
      checkouts,
      heads,
      within: String::new(),
      stood,
      close: matches!(purpose, BenchFor::Close(_)),
    })
  }

  // The benches other checkouts of the repository left beside its one deployment bench there taken away: each
  // repository in the bench's folder whose root commits are the commit's own, but for the bench itself and for
  // every folder `laid` names or holds one of; said on a line, and failing nothing (docs/boundary.md,
  // 「A deployment's bench stands apart」).
  fn remove_stale_benches(&self, checkout: &Path, commit: &str, bench: &str, laid: &[String]) {
    let words = &LANES.placed;
    let roots = Command::new("git")
      .args(["rev-list", "--max-parents=0", commit])
      .current_dir(checkout)
      .stdin(Stdio::null())
      .stderr(Stdio::null())
      .output()
      .ok()
      .filter(|done| done.status.success())
      .map(|done| {
        let mut roots: Vec<String> =
          String::from_utf8_lossy(&done.stdout).split_whitespace().map(str::to_owned).collect();

        roots.sort();
        roots.iter().map(|root| format!("{root} ")).collect::<String>()
      })
      .filter(|roots| !roots.is_empty());
    let (Some(roots), Some((folder, name))) = (roots, bench.rsplit_once('/')) else {
      return;
    };
    // A tree laid for this deployment is kept, and so is the folder of the bench's folder holding one deeper
    // down: a sibling repository whose history was split from the deployed repository's shares its root
    // commits, so the roots alone would take that dependency for another checkout's leftover.
    let mut kept = vec![name.to_owned()];
    let below = format!("{folder}/");

    for place in laid {
      if let Some(rest) = place.strip_prefix(&below) {
        let first = rest.split('/').next().unwrap_or_default();

        if !first.is_empty() && !kept.iter().any(|kept| kept == first) {
          kept.push(first.to_owned());
        }
      }
    }

    let skips = kept
      .iter()
      .map(|kept| format!("[ \"$d\" = {} ] && continue;", quoted(kept)))
      .collect::<Vec<String>>()
      .join(" ");
    // Each folder's root commits are read as git lists them, sorted and each followed by a space, as `roots` is.
    let line = format!(
      "cd {} 2>/dev/null || exit 0; for d in */; do d=${{d%/}}; {skips} \
       [ -e \"$d/.git\" ] || continue; \
       r=$(git -C \"$d\" rev-list --max-parents=0 HEAD 2>/dev/null | sort | tr '\\n' ' '); \
       [ \"$r\" = {} ] || continue; rm -rf -- \"$d\" && echo \"$d\"; done; exit 0",
      far_path(folder),
      quoted(&roots),
    );
    let done = self.ran_there(&line);
    let machine = self.settings.label();

    match done {
      Ok(done) if done.status.success() => {
        let names: Vec<String> = String::from_utf8_lossy(&done.stdout).lines().map(str::to_owned).collect();

        if !names.is_empty() {
          eprintln!(
            "{}",
            fill_marks(&words.stale_removed, &[("machine", machine), ("names", &names.join(", "))])
          );
        }
      }
      done => eprintln!(
        "{}",
        fill_marks(&words.stale_unremoved, &[("machine", machine), ("said", &said(&done))])
      ),
    }
  }

  /// The superseded benches taken away there and the compile cache read, once a run the caller placed there
  /// has ended and once where the machine turns a run away for a disk below the settings' free floor
  /// (`takes_run`; docs/boundary.md, 「The placed machine」): every tree under either bench root whose place is
  /// one this machine lays trees at and whose counterpart no longer stands here is removed, the trees it took
  /// said on a line; where the machine's `ssh` finds no compile cache on its search path, `cache_there` says
  /// and tells it. Nothing here fails a run: a listing the machine will not answer is said on a line, and a
  /// tree that stands under a checkout or tree which stands here is left whatever else it holds.
  pub fn sweep_benches(&self) {
    // One command lists both roots, each tree relative to its root so its place maps back to this machine
    // without knowing that machine's home, and the cache question is asked in the same `ssh` the builds
    // there answer from. The sentinels divide the three answers; a relative path never begins with one.
    let listing = format!(
      "{{ command -v {program} >/dev/null 2>&1 || echo {missing}; echo {runs}; \
       {{ cd {bench} 2>/dev/null && find . -mindepth 2 -name .git -prune -print; }} 2>/dev/null; \
       echo {deploys}; \
       {{ cd {deploy} 2>/dev/null && find . -mindepth 3 -name .git -prune -print; }} 2>/dev/null; \
       echo {closes}; {close_trees} true; }}",
      program = quoted(CACHE_PROGRAM),
      closes = quoted(CLOSE_SECTION),
      close_trees = self.close_listing(),
      missing = quoted(CACHE_MISS_MARK),
      runs = quoted(BENCH_SECTION),
      bench = far_path(self.settings.bench.trim_end_matches('/')),
      deploys = quoted(DEPLOY_SECTION),
      deploy = far_path(self.settings.deploy_bench.trim_end_matches('/')),
    );
    let read = self.ran_there(&listing);

    if !succeeded(&read) {
      eprintln!(
        "{}",
        fill_marks(
          &LANES.placed.swept_unswept,
          &[("machine", self.settings.label()), ("said", &said(&read))]
        )
      );
      return;
    }

    let listing = read.map(|done| String::from_utf8_lossy(&done.stdout).into_owned()).unwrap_or_default();

    self.cache_there(!listing.lines().any(|line| line == CACHE_MISS_MARK));

    let mut section = "";
    let mut runs: Vec<String> = Vec::new();
    let mut deploys: Vec<String> = Vec::new();
    let mut closes: Vec<String> = Vec::new();

    for line in listing.lines().filter(|line| !line.is_empty()) {
      if line.starts_with('#') {
        section = line;
        continue;
      }

      let Some(tree) = line.strip_suffix("/.git").map(|rest| rest.trim_start_matches("./")) else {
        continue;
      };

      if section == CLOSE_SECTION {
        closes.push(tree.to_owned());
        continue;
      }

      if !self.superseded(section, tree) {
        continue;
      }

      match section {
        BENCH_SECTION => runs.push(tree.to_owned()),
        DEPLOY_SECTION => deploys.push(tree.to_owned()),
        _ => {}
      }
    }

    self.sweep_root(self.settings.bench.trim_end_matches('/'), &runs);
    self.sweep_root(self.settings.deploy_bench.trim_end_matches('/'), &deploys);
    self.sweep_root(self.settings.close_bench.trim_end_matches('/'), &self.superseded_slots(&closes));
  }

  // The repositories under the close benches' root, one `.git` a slot's bench.
  fn close_listing(&self) -> String {
    format!(
      "{{ cd {} 2>/dev/null && find . -mindepth 3 -name .git -prune -print; }} 2>/dev/null;",
      far_path(self.settings.close_bench.trim_end_matches('/'))
    )
  }

  // The close benches alone swept, for this machine, whose other bench roots may hold another machine's.
  fn sweep_close(&self) {
    let listed = self.ssh().arg(format!("{{ {} true; }}", self.close_listing())).output();

    if !succeeded(&listed) {
      eprintln!(
        "{}",
        fill_marks(
          &LANES.placed.swept_unswept,
          &[("machine", self.settings.label()), ("said", &said(&listed))]
        )
      );
      return;
    }

    let trees: Vec<String> = listed
      .map(|done| String::from_utf8_lossy(&done.stdout).into_owned())
      .unwrap_or_default()
      .lines()
      .filter_map(|line| line.strip_suffix("/.git").map(|rest| rest.trim_start_matches("./").to_owned()))
      .collect();

    self.sweep_root(self.settings.close_bench.trim_end_matches('/'), &self.superseded_slots(&trees));
  }

  // The slots, each `<repository>/<number>`, none of whose repositories stands here any more.
  fn superseded_slots(&self, trees: &[String]) -> Vec<String> {
    let mut slots: std::collections::BTreeMap<String, bool> = std::collections::BTreeMap::new();

    for tree in trees {
      let mut parts = tree.splitn(3, '/');
      let (Some(repository), Some(number), Some(place)) = (parts.next(), parts.next(), parts.next()) else {
        continue;
      };
      let gone = self.superseded(BENCH_SECTION, place);

      *slots.entry(format!("{repository}/{number}")).or_insert(true) &= gone;
    }

    slots.into_iter().filter_map(|(slot, gone)| gone.then_some(slot)).collect()
  }

  // Whether the tree the sweep found under `section` at `tree`, relative to its bench root and without its
  // `.git`, is superseded: the counterpart of its place — this machine's home before it, or the whole path it
  // mirrors where that never stood under home — no longer exists here. A listing of a section the sweep did
  // not ask for names nothing.
  fn superseded(&self, section: &str, tree: &str) -> bool {
    // A deployment's trees stand under the folder of the repository's name, which maps to no place here.
    let place = match section {
      DEPLOY_SECTION => tree.split_once('/').map_or("", |(_, rest)| rest),
      BENCH_SECTION => tree,
      _ => return false,
    };

    if place.is_empty() {
      return false;
    }

    // The counterpart either where a tree under home is laid or where one outside it is laid as its whole
    // path from the root; superseded where neither stands.
    let under_home = self.home.join(place);
    let from_root = PathBuf::from(format!("/{place}"));

    !(under_home.exists() || from_root.exists())
  }

  // The listed trees of one bench root taken away, in chunks, each `cd`ed into its root first so the
  // relative places carry that machine's own expansion of it; what it took, or what it said, on a line.
  fn sweep_root(&self, root: &str, trees: &[String]) {
    if trees.is_empty() {
      return;
    }

    let mut taken: Vec<&str> = Vec::new();

    for chunk in trees.chunks(SWEEP_CHUNK) {
      let removal = format!(
        "cd {root} && rm -rf -- {trees}",
        root = far_path(root),
        trees = chunk.iter().map(|tree| quoted(tree)).collect::<Vec<_>>().join(" ")
      );
      let done = self.ran_there(&removal);

      if succeeded(&done) {
        taken.extend(chunk.iter().map(String::as_str));
      } else {
        eprintln!(
          "{}",
          fill_marks(
            &LANES.placed.swept_unswept,
            &[("machine", self.settings.label()), ("said", &said(&done))]
          )
        );
      }
    }

    if taken.is_empty() {
      return;
    }

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.swept, &[("machine", self.settings.label()), ("names", &taken.join(", "))])
    );
  }

  // What the sweep's read of the compile cache costs (docs/boundary.md, 「The placed machine」): a machine
  // found without one is said and sent `placed-compile-cache-missing` once as it comes to lack it and again
  // only every due span it stays lacking, the telling remembered under the data root; a machine found with
  // one has the memory taken away, so a later lack is told at once.
  fn cache_there(&self, present: bool) {
    let marked = self.data_root.join(CACHE_MISSING_DIR).join(self.settings.label());

    if present {
      forget_sent(&marked);
      return;
    }

    if !sent_due(&marked, now_ms()) {
      return;
    }

    let machine = self.settings.label();

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.cache_missing, &[("program", CACHE_PROGRAM), ("machine", machine)])
    );

    self.hook.send(&Event {
      name: "placed-compile-cache-missing",
      commit: None,
      summary: fill_marks(
        &LANES.placed.cache_missing_event,
        &[("machine", machine), ("program", CACHE_PROGRAM)],
      ),
      detail: json!({ "machine": machine, "program": CACHE_PROGRAM }),
    });
  }

  // Every tree a deployment's manifests name by a path standing on the bench before any step reads it: where
  // one does not, the bench is at fault and not the commit, the making of the bench failing with the missing
  // trees named (docs/boundary.md, 「A deployment's bench stands apart」).
  fn trees_stand(&self, laid: &[String]) -> Result<(), String> {
    if laid.is_empty() {
      return Ok(());
    }

    let words = &LANES.placed;
    let listed = laid.iter().map(|place| far_path(place)).collect::<Vec<String>>().join(" ");
    let line = format!(
      "for p in {listed}; do git -C \"$p\" rev-parse --verify -q HEAD >/dev/null 2>&1 || echo \"$p\"; \
       done; exit 0"
    );

    match self.ran_there(&line) {
      Ok(done) if done.status.success() => {
        let missing: Vec<String> =
          String::from_utf8_lossy(&done.stdout).lines().map(str::to_owned).collect();

        if missing.is_empty() {
          return Ok(());
        }

        Err(fill_marks(
          &words.trees_gone,
          &[("machine", self.settings.label()), ("names", &missing.join(", "))],
        ))
      }
      done => Err(fill_marks(
        &words.trees_unread,
        &[("machine", self.settings.label()), ("said", &said(&done))],
      )),
    }
  }

  // The one `ssh` command running the words in the bench through the `placed` verb.
  fn placed_line(&self, bench: &ReadyBench, words: &[String], setup: bool) -> String {
    let env = process_env();
    // The caller's place in the line goes with it, so a deployment stands at the front there as it does here.
    let place = [(FRONT_VARIABLE, stands_at_front(&env)), (NEXT_VARIABLE, stands_next(&env))]
      .into_iter()
      .filter(|(_, stands)| *stands)
      .map(|(name, _)| format!("{name}=1 "))
      .collect::<String>();
    // Tied: the standard input this side holds open while it waits ends with this process, and whatever runs
    // there with it, so a caller ended here leaves nothing running there.
    // This machine keeps its own name.
    let named = if self.on_this_machine() {
      String::new()
    } else {
      format!("{MACHINE_VARIABLE}={} ", quoted(self.settings.label()))
    };
    // This machine's own shell is no connection to have reached anything over.
    let reached = if self.on_this_machine() {
      String::new()
    } else {
      format!("echo {} >&2; ", quoted(&LANES.placed.reached_there))
    };
    let close = if bench.close { format!("{CLOSE_BENCH_VARIABLE}=1 ") } else { String::new() };
    let mut line = format!(
      "{reached}cd {} && {place}{named}{close}{} placed --tied",
      far_path(&bench.path),
      far_path(&self.settings.testbed)
    );

    if setup {
      line.push_str(" --setup");
    }

    if !bench.within.is_empty() {
      line.push_str(" --dir ");
      line.push_str(&quoted(&bench.within));
    }

    for checkout in &bench.checkouts {
      line.push_str(" --checkout ");
      line.push_str(&far_path(checkout));
    }

    line.push_str(" --");

    // The testbed binary there is named from that machine's home, which its shell resolves.
    for word in words {
      line.push(' ');
      line.push_str(&if word == &self.settings.testbed { far_path(word) } else { quoted(word) });
    }

    line
  }

  /// The words run in the bench through the `placed` verb, as `run_there` runs them; the code they ended with,
  /// 75 where the connection broke, said on the `dropped` line.
  pub fn run(
    &self,
    bench: &ReadyBench,
    words: &[String],
    setup: bool,
    placed: Option<&PlacedRun<'_>>,
    heard: &Arc<AtomicU64>,
  ) -> u8 {
    match self.run_there(bench, words, setup, placed, heard) {
      FarEnd::Ended(code) => code,
      FarEnd::Broken => dropped(self.settings.label(), &LANES.placed.broken),
    }
  }

  /// The words run in the bench through the `placed` verb, the output and the result this process's, the
  /// placed run standing here, where one does, marked running once its turn there came, and every byte that
  /// comes back counted into `heard`: the code they ended with there, or the connection broken under them.
  pub fn run_there(
    &self,
    bench: &ReadyBench,
    words: &[String],
    setup: bool,
    placed: Option<&PlacedRun<'_>>,
    heard: &Arc<AtomicU64>,
  ) -> FarEnd {
    self.run_read(bench, words, setup, placed, heard).end
  }

  /// The words run in the bench as `run_there` runs them, with what came back: the last line of their standard
  /// output and the failing logs they kept there, brought here once they ended. A log the run there says it
  /// writes is copied here while it runs, and `placed` told the copy, where its asker asked to be told.
  pub fn run_read(
    &self,
    bench: &ReadyBench,
    words: &[String],
    setup: bool,
    placed: Option<&PlacedRun<'_>>,
    heard: &Arc<AtomicU64>,
  ) -> FarRun {
    let said = &LANES.placed;
    let line = self.placed_line(bench, words, setup);

    eprintln!(
      "{}",
      fill_marks(&said.running, &[("machine", self.settings.label()), ("bench", &bench.path)])
    );

    // The far side's `placed` verb ends a command there that falls silent; this side passes the output on, and
    // tells its own holder while it comes.
    let look = Silence::default().look;
    let begun = placed.and_then(PlacedRun::begun);
    let mut copying = Vec::new();
    // A connection that broke before the line reached the machine started nothing there, so the run is started
    // again; one that broke after it is the run's own end.
    let (code, kept) = again(
      &self.pauses,
      None,
      || {
        let kept = KeptThere::default();
        let started = self
          .ssh()
          .arg(&line)
          .stdin(Stdio::piped())
          .stdout(Stdio::piped())
          .stderr(Stdio::piped())
          .spawn();
        let status = started.and_then(|mut child| {
          // Held, never written, until the run there ends: the tie of its `placed` verb.
          let _tie = child.stdin.take();
          let far_output = child.stdout.take().map(|out| Heard::new(out, Arc::clone(heard), look));
          let far_errors = child.stderr.take().map(|errors| Heard::new(errors, Arc::clone(heard), look));

          std::thread::scope(|scope| {
            if let Some(far_output) = far_output {
              scope.spawn(|| passed_out(far_output, &kept));
            }

            if let Some(far_errors) = far_errors {
              scope.spawn(|| {
                passed_on(far_errors, placed, Some(&kept), |far| {
                  if let Some(begun) = begun
                    && let Some(one) = self.copying(far)
                  {
                    begun(&one.copy);
                    copying.push(one);
                  }
                });
              });
            }

            child.wait()
          })
        });

        (status.ok().and_then(|status| status.code()), kept)
      },
      |(code, kept)| *code == Some(255) && !kept.reached.load(Ordering::Relaxed),
    );
    let end = match code {
      // 255 is `ssh`'s own: the connection broke or was never made.
      Some(255) | None => FarEnd::Broken,
      Some(code) => FarEnd::Ended(u8::try_from(code).unwrap_or(1)),
    };

    // Ended before a log is brought, which writes over the copy.
    for one in copying {
      match end {
        FarEnd::Ended(_) => one.ended(),
        FarEnd::Broken => drop(one),
      }
    }

    let brought = match end {
      FarEnd::Ended(_) => kept.paths().iter().filter_map(|far| self.bring(far)).collect(),
      FarEnd::Broken => Vec::new(),
    };

    // Each line naming the run's own log there names the copy brought here instead, once the run ended.
    for held in kept.held() {
      let here = match end {
        FarEnd::Ended(_) => self.bring_run_log(&held.far),
        FarEnd::Broken => None,
      };
      let line = held.rewritten(here.as_deref(), self.settings.label());

      if held.out {
        println!("{line}");
      } else {
        eprintln!("{line}");
      }
    }

    FarRun {
      end,
      last_line: kept.last(),
      brought,
    }
  }

  /// A log a run kept there, read over `ssh` and written under this machine's data root at
  /// `testbed/placed/<machine>/` by its own name, said on standard error: the copy here, none where it could not
  /// be read there or written here, which is said instead (docs/boundary.md, 「The placed machine」).
  pub fn bring(&self, far: &str) -> Option<PathBuf> {
    let machine = self.settings.label();

    match self.brought(far) {
      Ok(path) => {
        eprintln!(
          "{}",
          fill_marks(&LANES.placed.log_brought, &[("machine", machine), ("path", &path.to_string_lossy())])
        );
        Some(path)
      }
      Err(said) => {
        eprintln!(
          "{}",
          fill_marks(&LANES.placed.log_unbrought, &[("machine", machine), ("far", far), ("said", &said)])
        );
        None
      }
    }
  }

  // A run's own log read from the machine and written under this machine's data root as `bring` writes a kept
  // one: the copy here, or none, said on standard error, where it could not be read there or written here.
  fn bring_run_log(&self, far: &str) -> Option<PathBuf> {
    let machine = self.settings.label();

    self
      .brought(far)
      .inspect_err(|said| {
        eprintln!(
          "{}",
          fill_marks(
            &LANES.placed.run_log_unbrought,
            &[("machine", machine), ("far", far), ("said", said)]
          )
        );
      })
      .ok()
  }

  // Where the copy here of a log of the machine's stands, by its own name; none for a path naming no file.
  fn copy_of(&self, far: &Path) -> Option<PathBuf> {
    let dir = self.data_root.join("testbed").join("placed").join(self.settings.label());

    far.file_name().map(|name| dir.join(name))
  }

  // A log still being written there, followed into its copy here: none where the copy or `ssh` could not be
  // started, the whole log being brought once the run ends. The far side ends its `tail` once its input ends,
  // however this side goes.
  fn copying(&self, far: &Path) -> Option<Copying> {
    let copy = self.copy_of(far)?;

    std::fs::create_dir_all(copy.parent()?).ok()?;

    let into = std::fs::File::create(&copy).ok()?;
    let follow = format!("tail -n +1 -f -- {} & cat > /dev/null; kill $!", quoted(&far.to_string_lossy()));
    let child = self
      .ssh()
      .arg(format!("sh -c {}", quoted(&follow)))
      .stdin(Stdio::piped())
      .stdout(into)
      .stderr(Stdio::null())
      .spawn()
      .ok()?;

    Some(Copying { child, copy })
  }

  // One log read from the machine and written under this machine's data root by its own name: the copy's path,
  // or what was answered where it could not be read there or written here.
  fn brought(&self, far: &str) -> Result<PathBuf, String> {
    let path = self.copy_of(Path::new(far)).ok_or_else(|| far.to_owned())?;
    let read = self.ran_there(&format!("cat -- {}", quoted(far)));

    if !succeeded(&read) {
      return Err(said(&read));
    }

    let text = read.map(|done| done.stdout).unwrap_or_default();

    path
      .parent()
      .map_or(Ok(()), std::fs::create_dir_all)
      .and_then(|()| std::fs::write(&path, text))
      .map_err(|why| why.to_string())?;

    Ok(path)
  }

  /// The line saying the connection to the machine broke, as a deployment's work there names it.
  pub fn broke(&self) -> String {
    fill_marks(&LANES.placed.broke, &[("machine", self.settings.label())])
  }

  /// The words run in the bench through the `placed` verb with no setup, what they say on standard error this
  /// process's; what they printed on standard output where they ended 0, none otherwise.
  pub fn read(&self, bench: &ReadyBench, words: &[String]) -> Option<String> {
    let line = self.placed_line(bench, words, false);
    let done = tried(&self.pauses, None, SSH_BROKE, || {
      let mut child = self
        .ssh()
        .arg(&line)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
      // Held, never written, until the run there ends: the tie of its `placed` verb.
      let _tie = child.stdin.take();
      let far_errors = child.stderr.take();

      std::thread::scope(|scope| {
        if let Some(far_errors) = far_errors {
          scope.spawn(|| passed_on(far_errors, None, None, |_| {}));
        }

        child.wait_with_output()
      })
    })
    .ok()?;

    done.status.success().then(|| String::from_utf8_lossy(&done.stdout).into_owned())
  }

  /// The binaries read back into a directory here from the bench's own directory under the machine's shared
  /// Cargo build directory, the one that machine's Cargo verb builds the bench in.
  pub fn fetch_binaries(
    &self,
    bench: &ReadyBench,
    profile: &str,
    binaries: &[String],
    into: &Path,
  ) -> Result<(), Unfetched> {
    let words = &LANES.placed;
    let unfetched = |what: &str, broken: bool| Unfetched {
      said: fill_marks(&words.unfetched, &[("machine", self.settings.label()), ("said", what)]),
      broken,
    };
    // The bench's whole path there, which that machine's testbed names its build directory by.
    let there = self.ran_there(&format!("cd {} && pwd", far_path(&bench.path)));

    if !succeeded(&there) {
      return Err(unfetched(&said(&there), broke_on(&there, SSH_BROKE)));
    }

    let whole = there
      .map(|done| String::from_utf8_lossy(&done.stdout).trim().to_owned())
      .unwrap_or_default();
    let built = format!(
      "{}/checkouts/{}/{profile}",
      self.settings.cargo_target.trim_end_matches('/'),
      checkout_target_name(Path::new(&whole))
    );

    std::fs::create_dir_all(into).map_err(|why| unfetched(&why.to_string(), false))?;

    if binaries.is_empty() {
      return Ok(());
    }

    // Every binary over one connection.
    let ssh_command = shell_line(&connecting(&self.settings.ssh));
    let fetched = tried(&self.pauses, None, RSYNC_BROKE, || {
      Command::new("rsync")
        .args(["-a", "-e", &ssh_command])
        .args(
          binaries
            .iter()
            .map(|binary| format!("{}:{built}/{binary}", self.settings.destination())),
        )
        .arg(format!("{}/", into.display()))
        .stdin(Stdio::null())
        .output()
    });

    if succeeded(&fetched) {
      Ok(())
    } else {
      Err(unfetched(&said(&fetched), broke_on(&fetched, RSYNC_BROKE)))
    }
  }

  /// A run placed on the machine: its testbed brought to the live release, the bench made ready at the
  /// checkout's `HEAD` with its open files, and the words run there as the testbed's own `run`; the code it ended
  /// with there, or the code of a run not run where the bench could not be made ready on an answering machine.
  /// None where it did not go, said on a line: the machine cannot be reached or brought to the live release, every
  /// seat of the lane there is held or waited for while another machine follows this one in the order, or the
  /// machine is loaded. From the moment it goes there it says it still runs every minute none of its output came
  /// back.
  fn placed(&self, ask: &PlaceAsk<'_>, last: bool) -> Option<u8> {
    let heard = Arc::new(AtomicU64::new(0));
    let went = standing(self.settings.label(), &heard, || self.placed_heard(ask, last, &heard));

    if went.is_some() {
      self.sweep_benches();
    }

    went
  }

  // The run placed as `placed` places it, every byte of its output that comes back counted into `heard`.
  fn placed_heard(&self, ask: &PlaceAsk<'_>, last: bool, heard: &Arc<AtomicU64>) -> Option<u8> {
    if !self.ready_for(ask) || !self.takes_run(ask.lane, last) {
      return None;
    }

    let found = git(&ask.cwd, &["rev-parse", "--show-toplevel"]);
    let checkout = if found.is_empty() { ask.cwd.clone() } else { PathBuf::from(found) };
    let placed = PlacedRun::stand(ask, &checkout, self.settings.label());
    let commit = git(&checkout, &["rev-parse", "HEAD"]);
    let bench = match self.made_ready(&checkout, &commit, BenchFor::Run, &[], &[]) {
      Ok(bench) => ReadyBench {
        within: place_in_checkout(&ask.cwd),
        ..bench
      },
      Err(said) => return self.passed_unready(&said),
    };
    let mut words = vec![self.settings.testbed.clone()];

    // A verb of this binary, the suite's, runs as the same verb of the testbed there; anything else as a
    // run of its own there.
    if ask.command.first().is_some_and(|first| first == BINARY) {
      words.extend(ask.command.iter().skip(1).cloned());
    } else {
      words.push("run".to_owned());

      if ask.lane == Lane::Narrow {
        words.push("--narrow".to_owned());
      }

      if let Some(adapter) = ask.adapter {
        words.extend(["--adapter".to_owned(), adapter.to_owned()]);
      }

      words.push("--".to_owned());
      words.extend(ask.command.iter().cloned());
    }

    self.ended_there(&bench, &words, Some(&placed), heard)
  }

  // The words run in the bench: the code they ended with there, or none where the connection broke under them,
  // said on its line, so the run passes on down the order and starts again from its beginning
  // (docs/boundary.md, 「The placed machine」).
  fn ended_there(
    &self,
    bench: &ReadyBench,
    words: &[String],
    placed: Option<&PlacedRun<'_>>,
    heard: &Arc<AtomicU64>,
  ) -> Option<u8> {
    match self.run_there(bench, words, true, placed, heard) {
      FarEnd::Ended(code) => Some(code),
      FarEnd::Broken => {
        eprintln!("{}", fill_marks(&LANES.placed.broke_passed_on, &[("machine", self.settings.label())]));
        None
      }
    }
  }

  // A run whose bench there could not be made ready: it passes on down the order, said on its line, where the
  // machine no longer answers, and ends as not run where it still does, the bench being at fault.
  fn passed_unready(&self, said: &str) -> Option<u8> {
    if self.answers().is_ok() {
      return Some(dropped(self.settings.label(), said));
    }

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.unready_passed_on, &[("machine", self.settings.label()), ("said", said)])
    );
    None
  }

  /// A change check over several checkouts placed on the machine as one run (docs/boundary.md, 「Placement」):
  /// the machine waited for and its testbed brought to the live release once, every checkout made ready at its
  /// own place under the bench root at its `HEAD` with its open files, the trees they read laid beside them once,
  /// each checkout's setup run in its own bench, and the set run in the first checkout's bench as the
  /// testbed's change check there. None where it did not go, as for one run. It says it still runs as one run
  /// does.
  fn placed_set(&self, ask: &SetAsk<'_>, last: bool) -> Option<u8> {
    let heard = Arc::new(AtomicU64::new(0));
    let went = standing(self.settings.label(), &heard, || self.placed_set_heard(ask, last, &heard));

    if went.is_some() {
      self.sweep_benches();
    }

    went
  }

  // The set placed as `placed_set` places it, every byte of its output that comes back counted into `heard`.
  fn placed_set_heard(&self, ask: &SetAsk<'_>, last: bool, heard: &Arc<AtomicU64>) -> Option<u8> {
    if !self.ready_for(&ask.run) || !self.takes_run(ask.run.lane, last) {
      return None;
    }

    let first = ask.checkouts.first()?;
    let machine = self.settings.label();
    let placed = PlacedRun::stand(&ask.run, first, machine);
    // A close's check takes slots of the close benches, held until the run ends.
    let slots = if stands_next(ask.run.env) {
      match self.close_slots(ask.checkouts) {
        Ok(slots) => slots,
        Err(said) => return self.passed_unready(&said),
      }
    } else {
      None
    };
    let (benches, words) = match self.lay_and_say(ask, slots.as_ref()) {
      Ok(laid) => laid,
      Err(said) => return self.passed_unready(&said),
    };
    let knowing = |bench: &ReadyBench| ReadyBench {
      path: bench.path.clone(),
      checkouts: bench.checkouts.clone(),
      heads: vec![],
      within: String::new(),
      stood: vec![],
      close: bench.close,
    };

    // The first checkout's setup runs with the set; every other one's in its own bench before it.
    for (checkout, bench) in ask.checkouts.iter().zip(&benches).skip(1) {
      let has_setup = Repository::read(checkout).is_ok_and(|repo| !setup_lines(&repo).is_empty());

      if has_setup {
        let code = self.ended_there(&knowing(bench), &[SETUP_ALONE.to_owned()], None, heard)?;

        if code != 0 {
          return Some(code);
        }
      }
    }

    self.ended_there(&knowing(&benches[0]), &words, Some(&placed), heard)
  }
}

/// The variable naming how often a placed run whose output has not come back says it still runs, in
/// milliseconds, over the lanes policy's; a test sets it short.
pub const STANDING_VARIABLE: &str = "BMO_TESTBED_PLACED_STANDING_MS";

/// How often a placed run says it still runs where none of its output passed: the caller here, of a run whose
/// output has not come back, and the `placed` verb there, of a command that works without writing.
/// `placed_standing_seconds`, or the milliseconds `BMO_TESTBED_PLACED_STANDING_MS` names.
pub fn standing_every() -> Duration {
  std::env::var(STANDING_VARIABLE)
    .ok()
    .and_then(|given| given.parse::<u64>().ok())
    .filter(|ms| *ms > 0)
    .map_or_else(|| Duration::from_secs(LANES.numbers.placed_standing_seconds), Duration::from_millis)
}

// `work`, a run placed on `machine`, done while a line says it still runs there at the end of every
// `placed_standing_seconds` in which none of its output came back into `heard` (docs/testbed.md, 「A run on
// another machine」).
fn standing<T>(machine: &str, heard: &AtomicU64, work: impl FnOnce() -> T) -> T {
  let every = standing_every();
  let say = |seconds: u64| {
    eprintln!(
      "{}",
      fill_marks(&LANES.placed.still_running, &[("machine", machine), ("seconds", &seconds.to_string())])
    );
  };

  said_while_quiet(every, heard, &say, work)
}

// The command run after a bench's setup where the setup alone is asked for: one that does nothing.
const SETUP_ALONE: &str = "true";

/// The path of `to` as seen from `from`, both places under one bench root written with `/`: up from `from` to
/// where they part, then down to `to`; `.` where they are one place.
pub fn path_from(from: &str, to: &str) -> String {
  let from: Vec<&str> = from.split('/').filter(|part| !part.is_empty()).collect();
  let to: Vec<&str> = to.split('/').filter(|part| !part.is_empty()).collect();
  let shared = from.iter().zip(&to).take_while(|(one, other)| one == other).count();
  let parts: Vec<&str> = std::iter::repeat_n("..", from.len() - shared)
    .chain(to[shared..].iter().copied())
    .collect();

  if parts.is_empty() { ".".to_owned() } else { parts.join("/") }
}

impl Placement for MachinePlacement {
  /// The run walks the order: it goes to the first machine that takes a run of its lane now, where a machine
  /// whose every seat is held or waited for takes one only from the last of the order, and a loaded machine
  /// takes none wherever it stands. A machine that does not take it passes the run on, and a run no machine
  /// took runs where it was started, in this machine's line.
  fn place(&self, ask: &PlaceAsk<'_>) -> Option<u8> {
    if kept_outside_copy(ask) {
      return None;
    }

    // The settings were held to both orders as they were read, so a placement stands only on an order that reads.
    let order = match self.settings.order() {
      Ok(order) => order,
      Err(why) => {
        eprintln!("{why}");
        return Some(bmo_testbed_core::verb::REFUSED_EXIT_CODE);
      }
    };

    if self.settings.even() {
      return match self.least_full(&order, ask.env, ask.lane) {
        Some(Ordered::Placed) => self.placed(ask, true),
        Some(Ordered::Here) | None => None,
      };
    }

    let last = order.len().saturating_sub(1);

    for (at, ordered) in order.into_iter().enumerate() {
      let stands_last = at == last;

      match ordered {
        Ordered::Here => {
          if lane_takes(lane_closed(ask.env, ask.lane), stands_last) {
            return None;
          }
        }
        Ordered::Placed => {
          if let Some(code) = self.placed(ask, stands_last) {
            return Some(code);
          }
        }
      }
    }

    None
  }

  /// The set walks `combined_order` as a run walks `order`: by default the placed machine alone, so the set
  /// waits in that machine's line, which only a machine loaded past its share turns away.
  fn place_set(&self, ask: &SetAsk<'_>) -> Option<u8> {
    // The settings were held to both orders as they were read, so a placement stands only on an order that reads.
    let order = match self.settings.combined_order() {
      Ok(order) => order,
      Err(why) => {
        eprintln!("{why}");
        return Some(bmo_testbed_core::verb::REFUSED_EXIT_CODE);
      }
    };

    if self.settings.even() {
      return match self.least_full(&order, ask.run.env, ask.run.lane) {
        Some(Ordered::Placed) => self.placed_set(ask, true),
        Some(Ordered::Here) | None => None,
      };
    }

    let last = order.len().saturating_sub(1);

    for (at, ordered) in order.into_iter().enumerate() {
      let stands_last = at == last;

      match ordered {
        Ordered::Here => {
          if lane_takes(lane_closed(ask.run.env, ask.run.lane), stands_last) {
            return None;
          }
        }
        Ordered::Placed => {
          if let Some(code) = self.placed_set(ask, stands_last) {
            return Some(code);
          }
        }
      }
    }

    None
  }
}
