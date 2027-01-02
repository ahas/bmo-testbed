//! The two placements that send a run elsewhere (docs/boundary.md, 「Placement」), members of the placement
//! type: the placed machine the settings name, reached over `ssh`, where the run is the testbed's `placed`
//! verb in a bench copy of the checkout; and the placement endpoint asked over HTTP, whose answer names the
//! bench and the run's event stream. Either way the caller makes the bench ready over `ssh`: the commit
//! pushed into it, the open files and the outside trees copied over, and the output and the result come back.
//! While the run lasts it stands here as a placed run of its lane, running once the far side says its turn
//! there came (docs/boundary.md, 「A run placed elsewhere stands here too」).

use bmo_testbed_deploy::expansion::LaidTree;
use bmo_testbed_deploy::sources::relocated;
use std::io::{BufRead as _, BufReader, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use bmo_testbed_core::ahead::{AHEAD_VARIABLE, stands_ahead};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::main_copy::{CopyLock, MainCopy};
use bmo_testbed_core::missing::MACHINE_VARIABLE;
use bmo_testbed_core::placement::{Closed, LOADED_EXIT_CODE, PlaceAsk, PlacedRun, SetAsk, lane_takes};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::main_copy::MAIN_COPY;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::run::begun_log;
use bmo_testbed_core::silence::{Heard, Silence, said_while_quiet};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  FRONT_VARIABLE, Lane, NEXT_VARIABLE, NOT_RUN_EXIT_CODE, PlaceReason, Race, process_env, stands_at_front,
  stands_next,
};
use bmo_testbed_core::witness::marker_of;
use bmo_testbed_deploy::expansion::{Reach, outside_roots, outside_roots_at};
use bmo_testbed_suite::cargo::CACHE_PROGRAM;
use bmo_testbed_suite::check::DATABASE_VARIABLE;
use bmo_testbed_suite::crates::{CLOSE_BENCH_VARIABLE, checkout_target_name};
use bmo_testbed_suite::quick::shared_versions::checkout_shared_text;
use bmo_testbed_suite::setup::setup_lines;
use serde::Deserialize;
use serde_json::json;

use crate::cargo::{forget_sent, gigabytes, sent_due};
use crate::seen_outside::{commit_named, open_digest};
use crate::words::BINARY;

mod back;
mod bench;
mod board;
mod choice;
mod close_bench;
pub mod connection;
mod far_log;
mod far_prune;
mod far_release;
pub mod git_ignored;
mod held_trees;
mod hold;
mod http;
mod laid;
mod machines;
mod mover;
pub mod named_paths;
mod outage;
pub(crate) mod reads;
pub mod runners;
mod settings;
mod shared_answer;
mod survey;
mod sweep;
mod tie;

pub use bench::{
  Bench, BenchFor, BenchSource, BenchTree, ReadyBench, main_checkout_place, reachable_remote, ready_bench,
};
use bench::{
  SharedCopy, another_shared_copy, far_path, git, kept_outside_copy, laid_over, place_in_checkout, quoted,
  reaching, said, shell_line, succeeded,
};
pub use choice::{Choice, Reason, Standing, soonest};
use close_bench::Unlaid;
pub use close_bench::{Slot, close_here};
pub use connection::LetGo;
use connection::{RSYNC_BROKE, SSH_BROKE, again, broke_on, connecting, held, output, tried};
use far_log::{Copying, KeptThere, dropped};
pub use far_release::{
  DiskState, LiveRelease, MachineState, PLACED_TESTBED_LOCK, Why, running_deploy_tree,
};
pub use held_trees::ConsumerTrees;
pub use hold::BenchHold;
pub use http::HttpPlacement;
pub use machines::PlacedMachines;
pub(crate) use mover::Moved;
pub use mover::{MOVE_PACE_VARIABLE, Made, Sending, Sink};
pub use outage::{OUTAGE_DIR, Outage, RELEASE_FAILED_DIR, ReleaseFailure};
pub use settings::{
  Balance, FAR_UNIT_DIR, FarDisk, LastResort, MachineSettings, Ordered, PLACEMENT_SETTINGS,
  PlacementSettings, PlacementState, RunnerSettings,
};
use settings::{Mount, Mounts};
pub use shared_answer::Running;
pub use survey::Answered;

/// The variable naming the placement endpoint over the declaration's.
pub const PLACEMENT_VARIABLE: &str = "BMO_TESTBED_PLACEMENT";
/// The branch a bench is handed the caller's commit on.
pub const BENCH_BRANCH: &str = "bmo-bench";
/// The directory under the data root where a placed machine's lacking compile cache is remembered, one file
/// for the machine whose modification time says when the telling last went out (docs/boundary.md, 「The
/// placed machine」).
pub const CACHE_MISSING_DIR: &str = "testbed/placed-cache-missing";

/// The same for a placed machine whose compile cache stays broken, under this machine's data root.
pub const CACHE_BROKEN_DIR: &str = "testbed/placed-cache-broken";

// The sentinel lines the bench sweep's listing stands between: the machine answers one where its search path
// holds no compile cache, and the two others divide the runs' trees from the deployments'.
const CACHE_MISS_MARK: &str = "#cache-missing";
const CACHE_BROKEN_MARK: &str = "#cache-broken ";
const BENCH_SECTION: &str = "#runs";
const DEPLOY_SECTION: &str = "#deployments";
const CLOSE_SECTION: &str = "#closes";

// How many trees one removal command is handed, so a machine's whole accumulation of leftovers is no one
// command line too long.
const SWEEP_CHUNK: usize = 60;

// The events a placed run's stream carries.
const OUTPUT_EVENT: &str = "output";
const RESULT_EVENT: &str = "result";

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

// `stood` of the trees a run from `checkout` takes along. A close bench's copy among them is no repository, so
// its state is read as its repository would hold it.
fn stood_from(checkout: &Path, trees: &[BenchTree]) -> Vec<Stood> {
  let records = laid::read(checkout);
  let mut stood = stood(trees);

  for one in &mut stood {
    if let Some(copy) = laid::copy_of(&records, &one.tree) {
      (one.commit, one.open) = (copy.state(), Some(None));
    }
  }

  stood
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

// The far run's standard error passed on to this process's as it comes, line by line, kept back while `moving`
// keeps it, but for three lines that go no further: the one saying the run's line reached the machine, noted in
// `kept`, where one is handed; the one saying its turn there came, which `moving` is told, or which marks the
// placed run running here, where one stands; and the one naming its log there, handed to `begun`. Each failing
// log a line names as kept there is noted in `kept`, where one is handed.
fn passed_on(
  from: impl Read,
  placed: Option<&PlacedRun<'_>>,
  kept: Option<&KeptThere>,
  moving: Option<&tie::Moving<'_>>,
  mut begun: impl FnMut(&Path),
) {
  let heard = placed.and_then(PlacedRun::heard);
  let mut from = BufReader::new(from);
  let mut line = Vec::new();
  let mut to = std::io::stderr();

  while from.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
    if says(&line, &LANES.placed.reached_there) {
      if let Some(kept) = kept {
        kept.reached.store(true, Ordering::Relaxed);
      }
    } else if says_turn_came(&line) {
      if let Some(moving) = moving {
        moving.turn_came();
      } else if let Some(placed) = placed {
        placed.turn_came();
      }
    } else if let Some(heard) = heard
      && let Some(marked) = marker_of(&String::from_utf8_lossy(&line))
    {
      heard(marked);
    } else if marker_of(&String::from_utf8_lossy(&line)).is_some() {
      // A step's telling goes on to whoever reads it as it comes, kept back by nothing.
      let _ = to.write_all(&line).and_then(|()| to.flush());
    } else if let Some(far) = says_begun(&line) {
      // A log begun before the run went, a setup's own, is of a run that may never go.
      if moving.is_none_or(tie::Moving::went) {
        begun(&far);
      }
    } else {
      if let Some(kept) = kept {
        kept.hear(&line);
      }

      if !kept.is_some_and(|kept| kept.hold(&line, false))
        && !moving.is_some_and(|moving| moving.keeps(false, &line))
      {
        let _ = to.write_all(&line).and_then(|()| to.flush());
      }
    }

    line.clear();
  }
}

// The far run's standard output passed on to this process's as it comes, line by line, each failing log a line
// names as kept there noted in `kept`; or handed as it stands to what `moving` has take it. Writing on stops
// once standard output refuses, and the stream is still read to its end, so the far side never stalls on a full
// pipe.
fn passed_out(from: impl Read, kept: &KeptThere, moving: Option<&tie::Moving<'_>>) {
  let mut from = BufReader::new(from);
  let mut line = Vec::new();
  let mut to = std::io::stdout();
  let mut writing = true;

  while from.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
    if let Some(moving) = moving.filter(|moving| moving.takes_output()) {
      moving.output(&line);
      line.clear();
      continue;
    }

    kept.hear(&line);
    kept.last_said(&line);

    if writing && !kept.hold(&line, true) && !moving.is_some_and(|moving| moving.keeps(true, &line)) {
      writing = to.write_all(&line).and_then(|()| to.flush()).is_ok();
    }

    line.clear();
  }
}

/// A machine's own answer about a lane: why it takes no run, with the line it said, where it takes none.
struct FarLane {
  closed: Option<Closed>,
  said: String,
}

/// The placed machine, a member of the placement type: every run goes there over `ssh`, as the testbed's
/// `placed` verb in a bench copy of the checkout.
#[derive(Clone)]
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
  /// How long a question of the machine is given.
  pub ask_within: Duration,
  /// How long the machines still to answer are waited for once one takes a run.
  pub grace: Duration,
  /// How often a run there that is waited for is told this side still waits (docs/boundary.md, 「`placed`」).
  pub beat: Duration,
  /// Whether the calls there are no longer waited for.
  pub let_go: LetGo,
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

/// What a run sent to wait on the placed machine too came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raced {
  /// It never went: nothing ran there, and this side waits on.
  Stayed,
  /// It went, and ended there with this code.
  Ended(u8),
  /// It went and the connection broke under it: it is run here from its beginning.
  Broken,
}

// What becomes of a run's bench others run in, and of one that already stands as the run asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Laying {
  // Laid over all the same.
  Over,
  // Left to those who run in it at another state.
  Aside,
  // Left as `Aside` leaves it, and used as it was left where it stands as asked.
  AsLeft,
}

/// What words run on the placed machine came to, read back: how they ended, the last line their standard output
/// gave that was not blank, each failing log they kept there, brought here, and each line naming a library they
/// were slow to compile (docs/boundary.md, 「The placed machine」).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FarRun {
  pub end: FarEnd,
  pub last_line: Option<String>,
  pub brought: Vec<PathBuf>,
  pub notices: Vec<String>,
}

// The committed trees a bench is laid with, each at its commit.
fn committed_heads(trees: &[BenchTree]) -> Vec<LaidTree> {
  trees
    .iter()
    .filter_map(|tree| match tree {
      BenchTree::Committed {
        repository, commit, ..
      } => Some(LaidTree {
        repository: std::fs::canonicalize(repository).unwrap_or_else(|_| repository.clone()),
        commit: commit.clone(),
      }),
      BenchTree::AsItStands { .. } => None,
    })
    .collect()
}

impl MachinePlacement {
  // This machine's placement, its calls let go also once `let_go` is raised.
  fn letting_go(&self, let_go: LetGo) -> Self {
    Self {
      let_go: self.let_go.or(let_go),
      ..self.clone()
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

  // The bytes laid over a file of the machine, as `laid_over` lays them.
  fn laid_over(
    &self,
    destination: &str,
    file: &str,
    bytes: &[u8],
    mode: Option<&str>,
  ) -> std::io::Result<Output> {
    laid_over((&self.pauses, &self.let_go), &self.settings.ssh, destination, file, bytes, mode)
  }

  // The line run there and read back, tried again where the connection is refused or breaks.
  fn ran_there(&self, line: &str) -> std::io::Result<Output> {
    tried(&self.pauses, None, SSH_BROKE, &self.let_go, || {
      output(self.ssh().arg(line), None, &self.let_go)
    })
  }

  // Whether the machine takes a command at all, tried again only for as long as that question is given.
  fn probed(&self) -> std::io::Result<Output> {
    tried(&self.pauses, Some(self.ask_within), SSH_BROKE, &self.let_go, || {
      output(self.ssh().arg("true"), None, &self.let_go)
    })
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
      let laid = self.laid_over(destination, &file, text.as_bytes(), None);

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
    let read = self.ran_there(&self.disks_line());

    if !succeeded(&read) {
      return Err(said(&read));
    }

    let out = read.map(|done| String::from_utf8_lossy(&done.stdout).into_owned()).unwrap_or_default();

    Ok(self.disks_read(&out))
  }

  // The line reading the disks there: one JSON value a path, in order, `findmnt`'s own answer for the filesystem
  // holding it, or `null` where `findmnt` cannot read the path.
  fn disks_line(&self) -> String {
    self
      .settings
      .disk_paths()
      .iter()
      .map(|path| {
        format!(
          "{{ findmnt --json --bytes --output SOURCE,AVAIL --target {} 2>/dev/null || echo null; }}",
          far_path(path)
        )
      })
      .collect::<Vec<_>>()
      .join("; ")
  }

  // What `disks_line` answered in `out`, a path a disk, none where its filesystem did not read.
  fn disks_read(&self, out: &str) -> Vec<(String, Option<FarDisk>)> {
    let mut answers = serde_json::Deserializer::from_str(out).into_iter::<Option<Mounts>>();

    self
      .settings
      .disk_paths()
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
      .collect()
  }

  /// Whether the machine takes a run of the lane now, as its `status --free` answers: seats free and the machine
  /// calm take it, every seat held or waited for takes one only where the machine stands `last` in the order,
  /// and a loaded machine or one whose disk reads below the settings' free floor takes none wherever it stands
  /// (docs/boundary.md, 「Placement」). Said on the `full` line where it takes none, carrying the line it gave,
  /// the line of the disk below its floor, or `no_answer` where the answer does not come. A machine turned
  /// away for a disk below the floor sweeps its benches there before the refusal is said; a refusal of
  /// seats or load sweeps nothing.
  pub fn takes_run(&self, lane: Lane, last: bool) -> bool {
    self.declines(lane, last).is_none()
  }

  // Why the machine takes no run of the lane now, said as `takes_run` says it; none where it takes one.
  fn declines(&self, lane: Lane, last: bool) -> Option<PlaceReason> {
    let FarLane { closed, said } = self.asked_lane(lane);

    if self.let_go.raised() {
      return Some(PlaceReason::Unreached);
    }

    let why = match closed {
      Some(Closed::Loaded(_)) => PlaceReason::Loaded,
      _ => PlaceReason::Full,
    };

    if !lane_takes(closed, last) {
      eprintln!(
        "{}",
        fill_marks(&LANES.placed.full, &[("machine", self.settings.label()), ("why", &said)])
      );
      return Some(why);
    }

    (!self.disk_room()).then_some(PlaceReason::DiskLow)
  }

  // Whether no disk of the machine's reads below the settings' free floor, one that does swept and said.
  fn disk_room(&self) -> bool {
    let (readings, low) = self.disk_below_floor();
    let Some(low) = low else {
      if self.let_go.raised() {
        return false;
      }
      self.keep_disk_room(&readings);
      return true;
    };

    // A sweep only ever takes space away, so the machine a run passes on from for want of it is the one
    // that gains most by sweeping before it says so (docs/boundary.md, 「The placed machine」).
    self.sweep_benches();
    self.keep_disk_room(&readings);

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.full, &[("machine", self.settings.label()), ("why", &low)])
    );

    false
  }

  // What the machine's disks read, and the line naming one below the settings' free floor, no line where every
  // disk that reads stands at or above it. A disk whose free space does not read is said on a line and counts
  // as above, and so does every one at once where the reading itself does not come: the machine is never
  // refused on a figure it does not have (docs/boundary.md, 「Placement」).
  fn disk_below_floor(&self) -> (Vec<(String, Option<FarDisk>)>, Option<String>) {
    let readings = match self.disk_free() {
      Ok(readings) => readings,
      Err(_) if self.let_go.raised() => return (Vec::new(), None),
      Err(said) => {
        eprintln!(
          "{}",
          fill_marks(
            &LANES.placed.disk_unread_whole,
            &[("machine", self.settings.label()), ("said", &said)]
          )
        );
        return (Vec::new(), None);
      }
    };
    let floor = self.settings.disk_floor_bytes();
    let mut low = None;

    for (path, disk) in &readings {
      let Some(disk) = disk else {
        eprintln!(
          "{}",
          fill_marks(&LANES.placed.disk_unread, &[("path", path), ("machine", self.settings.label())])
        );
        continue;
      };

      if disk.free_bytes < floor && low.is_none() {
        low = Some(fill_marks(
          &LANES.placed.disk_low,
          &[
            ("path", path),
            ("source", &disk.source),
            ("free", &gigabytes(disk.free_bytes)),
            ("floor", &gigabytes(floor)),
          ],
        ));
      }
    }

    (readings, low)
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
    self.laid_ready(checkout, commit, purpose, &[], &[])
  }

  // The bench made ready whoever else holds it.
  fn laid_ready(
    &self,
    checkout: &Path,
    commit: &str,
    purpose: BenchFor<'_>,
    benches: &[String],
    set_copies: &[SharedCopy],
  ) -> Result<ReadyBench, String> {
    self
      .made_ready(checkout, commit, purpose, benches, set_copies, Laying::Over)?
      .ok_or_else(|| fill_marks(&LANES.placed.bench_busy, &[("machine", self.settings.label())]))
  }

  // The checkout the registry finds the shared repository of a declaration by, with the place there it is known
  // at; none where the declaration names no shared versions.
  fn shared_copy_of(
    &self,
    repo: &Repository,
    purpose: BenchFor<'_>,
  ) -> Result<Option<(SharedCopy, Repository)>, String> {
    let Some((name, there)) = reads::shared_repository(&repo.declaration, &process_env())? else {
      return Ok(None);
    };
    let place = match purpose {
      BenchFor::Close(slot) => slot.shared_place(&there.root, &name)?,
      BenchFor::Run | BenchFor::Deployment(_) => self.settings.place_of(purpose, &there.root, &self.home),
    };
    let copy = SharedCopy {
      repository: name,
      place,
    };

    Ok(Some((copy, there)))
  }

  // A deployment's bench lays the trees its commit's workspace names, never the checkout's working tree's
  // (docs/deploy.md, 「The releases」); a run's lays what the checkout names as it stands.
  fn built_trees(
    &self,
    checkout: &Path,
    commit: &str,
    purpose: BenchFor<'_>,
  ) -> Result<Vec<PathBuf>, String> {
    Ok(match purpose {
      BenchFor::Deployment(_) => {
        let git = |line: &[String], cwd: &Path| bmo_testbed_deploy::run::run_quiet(line, Some(cwd));

        outside_roots_at(checkout, checkout, commit, Reach::Chained, &self.data_root, &git)?
      }
      BenchFor::Run | BenchFor::Close(_) => {
        laid::outside(checkout).unwrap_or_else(|| outside_roots(checkout, checkout, Reach::Chained))?
      }
    })
  }

  // The bench made ready, the release there taken as already compared, no tree laid at or under a place
  // `benches` names: those are benches of their own, made ready beside it. `set_copies` are the shared copies
  // every checkout of a set declares, known to the run beside this checkout's own. A run's bench is held for as
  // long as the answer is, and `laying` says what becomes of one others run in or one already standing.
  fn made_ready(
    &self,
    checkout: &Path,
    commit: &str,
    purpose: BenchFor<'_>,
    benches: &[String],
    set_copies: &[SharedCopy],
    laying: Laying,
  ) -> Result<Option<ReadyBench>, String> {
    // A bench of this machine takes its history from the push alone, with no remote to reach.
    let remote = if self.on_this_machine() { String::new() } else { reachable_remote(checkout) };
    let mut trees = self.built_trees(checkout, commit, purpose)?;
    // The shared versions' file as this run holds it, laid over the shared checkout's copy, since that copy is
    // a working tree and the run there reads it as it stands.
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

    // The trees its tests read by a path no manifest names, laid as a tree a manifest names is.
    if let Some(repo) = &repo {
      trees.extend(reads::sibling_trees(&repo.declaration, checkout)?);
    }

    // Held from before the shared versions are read until the bench is laid.
    let mut _shared_held = Vec::new();

    if let Some(repo) = &repo
      && let Some((copy, there)) = self.shared_copy_of(repo, purpose)?
    {
      let file = &QUICK_CHECKS.shared_versions.file;

      _shared_held = held_copies(purpose, std::slice::from_ref(&there.root))?;

      laid.push((format!("{}/{file}", copy.place), checkout_shared_text(&there, &process_env())?));

      // A close bench holds the shared copy apart from the trees it reads by path, which may be the same
      // repository at the place the build reads it.
      if matches!(purpose, BenchFor::Close(_)) {
        shared_apart = Some(BenchTree::AsItStands {
          tree: there.root,
          place: copy.place.clone(),
          repository: false,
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

    // Held from before the trees' state is read until the bench is laid.
    let _held = held_copies(purpose, &trees)?;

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
    let heads = committed_heads(&trees);
    let source = BenchSource {
      checkout,
      remote: &remote,
      commit,
      open_files: purpose.open_files(),
      trees,
      laid,
      pauses: &self.pauses,
      let_go: &self.let_go,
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

    let bench = self.settings.as_bench(path.clone());
    let hold = if matches!(purpose, BenchFor::Run) {
      let mut trees = stood_from(checkout, &source.trees);

      trees.push(Stood::at(checkout, commit));

      let state = hold::state_of(&trees, &source.laid);
      let dir = self.data_root.join("locks");
      let name = format!("bench-{}-{}", self.settings.label(), checkout_target_name(Path::new(&path)));
      let sets_up = repo.as_ref().is_some_and(|repo| !setup_lines(repo).is_empty());
      let asked = BenchHold::ask(&dir, &name, state.as_deref(), sets_up, laying == Laying::AsLeft)
        .map_err(|why| fill_marks(&LANES.placed.failed, &[("said", &why.to_string())]))?;

      match asked {
        hold::Asked::Alone(held) => {
          ready_bench(&bench, &source)?;

          if !held.laid(state.as_deref()) && laying != Laying::Over {
            return Ok(None);
          }

          Some(held)
        }
        hold::Asked::Shared(held) => Some(held),
        hold::Asked::Busy(_) if laying != Laying::Over => return Ok(None),
        hold::Asked::Busy(other) => {
          other.forget();
          ready_bench(&bench, &source)?;
          None
        }
      }
    } else {
      ready_bench(&bench, &source)?;
      None
    };

    laid::record((purpose, self.on_this_machine()), Path::new(&path), checkout, &source.trees)
      .map_err(|why| fill_marks(&LANES.placed.failed, &[("said", &why.to_string())]))?;

    if !purpose.open_files() {
      self.remove_stale_benches(checkout, commit, &path, &places);
      self.trees_stand(&places)?;
    }

    Ok(Some(ReadyBench {
      hold,
      path,
      checkouts,
      heads,
      within: String::new(),
      from: Vec::new(),
      stood,
      close: matches!(purpose, BenchFor::Close(_)),
    }))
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

  // What the sweep read of the compile cache that stays broken there, `said` what that machine's `compile-cache`
  // wrote of it (docs/boundary.md, 「The placed machine」): sent `placed-compile-cache-broken` once, and again
  // only once a sweep has found nothing broken there since.
  fn cache_broken(&self, said: Option<&str>) {
    let marked = self.data_root.join(CACHE_BROKEN_DIR).join(self.settings.label());
    let Some(said) = said else {
      forget_sent(&marked);
      return;
    };

    if marked.exists() {
      return;
    }

    if let Some(folder) = marked.parent() {
      let _ = std::fs::create_dir_all(folder);
    }

    let _ = std::fs::write(&marked, said);
    let machine = self.settings.label();
    let values = [("machine", machine), ("said", said)];

    eprintln!("{}", fill_marks(&LANES.placed.cache_broken, &values));

    self.hook.send(&Event {
      name: "placed-compile-cache-broken",
      commit: None,
      summary: fill_marks(&LANES.placed.cache_broken_event, &values),
      detail: json!({ "machine": machine, "said": said }),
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
  fn placed_line(&self, bench: &ReadyBench, words: &[String], setup: bool, go: bool) -> String {
    let env = process_env();
    // The caller's place in the line goes with it, so a deployment stands at the front there as it does here.
    let ahead = std::env::current_dir().is_ok_and(|dir| stands_ahead(&env, &dir));
    let place = [
      (FRONT_VARIABLE, stands_at_front(&env)),
      (NEXT_VARIABLE, stands_next(&env)),
      (AHEAD_VARIABLE, ahead),
    ]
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

    if go {
      line.push_str(" --go");
    }

    // A Cargo step's tests are handed a database server's address, which is each machine's own.
    if words.get(1).is_some_and(|verb| verb == "cargo")
      && env.get(DATABASE_VARIABLE).is_some_and(|at| !at.is_empty())
    {
      line.push_str(" --database");
    }

    if !bench.within.is_empty() {
      line.push_str(" --dir ");
      line.push_str(&quoted(&bench.within));
    }

    for spelled in &bench.from {
      line.push_str(" --from ");
      line.push_str(&quoted(spelled));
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
    match self.run_there(bench, words, setup, placed, heard, &Stop::default()) {
      FarEnd::Ended(code) => code,
      FarEnd::Broken => dropped(self.settings.label(), &LANES.placed.broken),
    }
  }

  /// The words run in the bench through the `placed` verb, the output and the result this process's, the
  /// placed run standing here, where one does, marked running once its turn there came, and every byte that
  /// comes back counted into `heard`: the code they ended with there, or the connection broken under them.
  /// `stop` raised lets the run there go, and starts none that has not started.
  pub fn run_there(
    &self,
    bench: &ReadyBench,
    words: &[String],
    setup: bool,
    placed: Option<&PlacedRun<'_>>,
    heard: &Arc<AtomicU64>,
    stop: &Stop,
  ) -> FarEnd {
    self.run_read(bench, words, setup, placed, heard, stop).end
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
    stop: &Stop,
  ) -> FarRun {
    self.run_tied(bench, words, setup, placed, heard, stop, None)
  }

  /// The words run there for a run also waiting here, as `sending` has them run: the far side holds the seat it
  /// has until `race` is settled for there, and is let go once it is settled for here. Nothing it says is passed
  /// on, and `placed` not marked running, unless it goes.
  pub fn run_racing(
    &self,
    bench: &ReadyBench,
    words: &[String],
    sending: &Sending<'_>,
    placed: Option<&PlacedRun<'_>>,
    heard: &Arc<AtomicU64>,
    (race, at): (&Race, usize),
  ) -> Raced {
    let lines = sending.out.map(|sink| move |line: &[u8]| sink(at, line));
    let out = lines.as_ref().map(|lines| lines as &tie::Lines<'_>);
    let moving = tie::Moving::new((race, at), self.running_line(bench), out, self.grace);
    let run = self.run_tied(bench, words, sending.setup, placed, heard, sending.stop, Some(&moving));

    if !moving.went() {
      return Raced::Stayed;
    }

    let end = if moving.told() { run.end } else { FarEnd::Broken };

    self.settled_there(end, sending.stop).map_or(Raced::Broken, Raced::Ended)
  }

  fn running_line(&self, bench: &ReadyBench) -> String {
    fill_marks(&LANES.placed.running, &[("machine", self.settings.label()), ("bench", &bench.path)])
  }

  // The run `run_read` reads back, or the one `run_racing` sends, where `moving` is handed.
  #[allow(clippy::too_many_arguments)]
  fn run_tied(
    &self,
    bench: &ReadyBench,
    words: &[String],
    setup: bool,
    placed: Option<&PlacedRun<'_>>,
    heard: &Arc<AtomicU64>,
    stop: &Stop,
    moving: Option<&tie::Moving<'_>>,
  ) -> FarRun {
    let setup = setup && !bench.hold.as_ref().is_some_and(BenchHold::shared);
    let line = self.placed_line(bench, words, setup, moving.is_some());
    let let_go = || stop.raised() || self.let_go.raised() || moving.is_some_and(tie::Moving::settled);
    let going = || {
      if let Some(hold) = &bench.hold {
        hold.set_up_ended();
      }

      if let Some(placed) = placed {
        placed.turn_came();
      }
    };

    // A run not held for this side's word starts there unasked.
    if moving.is_none() {
      if let Some(placed) = placed {
        placed.command_starts();
      }

      eprintln!("{}", self.running_line(bench));
    }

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
      &self.let_go,
      || {
        let kept = KeptThere::default();

        if let_go() {
          return (Some(i32::from(NOT_RUN_EXIT_CODE)), kept);
        }

        let started = self
          .ssh()
          .arg(&line)
          .stdin(Stdio::piped())
          .stdout(Stdio::piped())
          .stderr(Stdio::piped())
          .spawn();
        let status = started.and_then(|mut child| {
          let far_output = child.stdout.take().map(|out| Heard::new(out, Arc::clone(heard), look));
          let far_errors = child.stderr.take().map(|errors| Heard::new(errors, Arc::clone(heard), look));

          std::thread::scope(|scope| {
            if let Some(far_output) = far_output {
              scope.spawn(|| passed_out(far_output, &kept, moving));
            }

            if let Some(far_errors) = far_errors {
              scope.spawn(|| {
                passed_on(far_errors, placed, Some(&kept), moving, |far| {
                  if let Some(begun) = begun
                    && let Some(one) = self.copying(far)
                  {
                    begun(&one.copy);
                    copying.push(one);
                  }
                });
              });
            }

            tie::waited_moving(&mut child, (stop, self.beat), moving, &going)
          })
        });

        (status.ok().and_then(|status| status.code()), kept)
      },
      |(code, kept)| *code == Some(255) && !kept.reached.load(Ordering::Relaxed) && !let_go(),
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

    // What a run that never went left there is nobody's to read.
    if moving.is_some_and(|moving| !moving.went()) {
      return FarRun {
        end,
        last_line: None,
        brought: Vec::new(),
        notices: Vec::new(),
      };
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
      notices: kept.notices(),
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
  pub(crate) fn bring_run_log(&self, far: &str) -> Option<PathBuf> {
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
    let line = self.placed_line(bench, words, false, false);
    let done = tried(&self.pauses, None, SSH_BROKE, &self.let_go, || {
      let mut child = self
        .ssh()
        .arg(&line)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
      let tie = Mutex::new(child.stdin.take());
      let far_errors = child.stderr.take();

      std::thread::scope(|scope| {
        if let Some(far_errors) = far_errors {
          scope.spawn(|| passed_on(far_errors, None, None, None, |_| {}));
        }

        let (waited, over) = mpsc::channel::<()>();

        let tie = &tie;

        scope.spawn(move || tie::say_waiting(tie, self.beat, &over));

        let done = held(child, None, &self.let_go);

        drop(waited);
        done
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
    tree: &Path,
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

    let dep_infos: Vec<String> = binaries.iter().map(|binary| format!("{binary}.d")).collect();

    // An earlier build's dep-info says nothing of this one's files.
    for file in &dep_infos {
      let _ = std::fs::remove_file(into.join(file));
    }

    // Every binary over one connection, then their dep-info, which a binary may have none of.
    let ssh_command = shell_line(&connecting(&self.settings.ssh));
    let read_back = |files: &[String], options: &[&str]| {
      let fetched = tried(&self.pauses, None, RSYNC_BROKE, &self.let_go, || {
        let mut rsync = Command::new("rsync");

        rsync
          .args(["-a", "-e", &ssh_command])
          .args(options)
          .args(files.iter().map(|file| format!("{}:{built}/{file}", self.settings.destination())))
          .arg(format!("{}/", into.display()));
        output(&mut rsync, None, &self.let_go)
      });

      if succeeded(&fetched) {
        Ok(())
      } else {
        Err(unfetched(&said(&fetched), broke_on(&fetched, RSYNC_BROKE)))
      }
    };

    read_back(binaries, &[])?;
    read_back(&dep_infos, &["--ignore-missing-args"])?;

    // The dep-info names the bench's paths there; the sources are read through the build tree here.
    for file in dep_infos.iter().map(|file| into.join(file)).filter(|file| file.exists()) {
      std::fs::read_to_string(&file)
        .and_then(|text| std::fs::write(&file, relocated(&text, Path::new(&whole), tree)))
        .map_err(|why| unfetched(&why.to_string(), false))?;
    }

    Ok(())
  }

  /// A run placed on the machine: its testbed brought to the live release, the bench made ready at the
  /// checkout's `HEAD` with its open files, and the words run there as the testbed's own `run`; the code it ended
  /// with there, or the code of a run not run where the bench could not be made ready on an answering machine.
  /// None where it did not go, said on a line: the machine cannot be reached or brought to the live release, every
  /// seat of the lane there is held or waited for while another machine follows this one in the order, or the
  /// machine is loaded. From the moment it goes there it says it still runs every minute none of its output came
  /// back.
  fn placed(
    &self,
    ask: &PlaceAsk<'_>,
    last: bool,
    laying: Laying,
    holds: Option<bool>,
  ) -> Result<u8, PlaceReason> {
    let heard = Arc::new(AtomicU64::new(0));

    standing(self.settings.label(), &heard, &|| true, || {
      self.placed_heard(ask, last, laying, holds, &heard)
    })
  }

  // The run placed as `placed` places it, every byte of its output that comes back counted into `heard`.
  fn placed_heard(
    &self,
    ask: &PlaceAsk<'_>,
    last: bool,
    laying: Laying,
    holds: Option<bool>,
    heard: &Arc<AtomicU64>,
  ) -> Result<u8, PlaceReason> {
    if !self.ready_for(ask) {
      return Err(PlaceReason::Unreached);
    }

    if let Some(why) = self.declines(ask.lane, last) {
      return Err(why);
    }

    let found = git(&ask.cwd, &["rev-parse", "--show-toplevel"]);
    let checkout = if found.is_empty() { ask.cwd.clone() } else { PathBuf::from(found) };
    let placed = PlacedRun::stand(ask, &checkout, self.settings.label()).building(holds);
    let commit = git(&checkout, &["rev-parse", "HEAD"]);
    let bench = match self.made_ready(&checkout, &commit, BenchFor::Run, &[], &[], laying) {
      Ok(Some(bench)) => ReadyBench {
        within: place_in_checkout(&ask.cwd),
        from: named_paths::spellings(ask.command, &checkout),
        ..bench
      },
      Ok(None) => {
        let why = fill_marks(&LANES.placed.bench_busy, &[("machine", self.settings.label())]);

        eprintln!("{why}");
        return Err(PlaceReason::Unsendable { why });
      }
      Err(said) => return self.passed_unready(&said),
    };
    self
      .ended_there(&bench, &self.far_words(ask), Some(&placed), heard, &Stop::default())
      .inspect(|code| placed.ran(*code))
      .ok_or(PlaceReason::Unreached)
  }

  // The words that run `ask` there: a verb of this binary, the suite's, as the same verb of the testbed there,
  // anything else as a run of its own there.
  fn far_words(&self, ask: &PlaceAsk<'_>) -> Vec<String> {
    words_there(&self.settings.testbed, ask)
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
    stop: &Stop,
  ) -> Option<u8> {
    let end = self.run_there(bench, words, true, placed, heard, stop);

    self.settled_there(end, stop)
  }

  // The code a run there came to, or none where the connection broke under it, said on its line.
  fn settled_there(&self, end: FarEnd, stop: &Stop) -> Option<u8> {
    match end {
      FarEnd::Ended(0) => Some(0),
      // A run let go ends as not run, however the connection to it ended.
      _ if stop.raised() => Some(NOT_RUN_EXIT_CODE),
      FarEnd::Ended(code) => Some(code),
      FarEnd::Broken => {
        eprintln!("{}", fill_marks(&LANES.placed.broke_passed_on, &[("machine", self.settings.label())]));
        None
      }
    }
  }

  // A run whose bench there could not be made ready: it passes on down the order, said on its line, where the
  // machine no longer answers, and ends as not run where it still does, the bench being at fault.
  fn passed_unready(&self, said: &str) -> Result<u8, PlaceReason> {
    if self.let_go.raised() {
      return Err(PlaceReason::Unreached);
    }

    if self.answers().is_ok() {
      return Ok(dropped(self.settings.label(), said));
    }

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.unready_passed_on, &[("machine", self.settings.label()), ("said", said)])
    );
    Err(PlaceReason::Unreached)
  }

  /// A change check over several checkouts placed on the machine as one run (docs/boundary.md, 「Placement」):
  /// the machine waited for and its testbed brought to the live release once, every checkout made ready at its
  /// own place under the bench root at its `HEAD` with its open files, the trees they read laid beside them once,
  /// each checkout's setup run in its own bench, and the set run in the first checkout's bench as the
  /// testbed's change check there. None where it did not go, as for one run. It says it still runs as one run
  /// does.
  fn placed_set(&self, ask: &SetAsk<'_>, last: bool) -> Result<u8, PlaceReason> {
    let heard = Arc::new(AtomicU64::new(0));

    standing(self.settings.label(), &heard, &|| true, || self.placed_set_heard(ask, last, &heard))
  }

  // The set placed as `placed_set` places it, every byte of its output that comes back counted into `heard`.
  fn placed_set_heard(
    &self,
    ask: &SetAsk<'_>,
    last: bool,
    heard: &Arc<AtomicU64>,
  ) -> Result<u8, PlaceReason> {
    if !self.ready_for(&ask.run) {
      return Err(PlaceReason::Unreached);
    }

    if let Some(why) = self.declines(ask.run.lane, last) {
      return Err(why);
    }

    let first = ask.checkouts.first().ok_or(PlaceReason::Unreached)?;
    let machine = self.settings.label();
    let placed = PlacedRun::stand(&ask.run, first, machine).hearing(ask.heard);
    // A close's check takes slots of the close benches, held until the run ends.
    let slots = if stands_next(ask.run.env) {
      match self.close_slots(ask.checkouts, ask.stop) {
        Ok(slots) => slots,
        Err(_) if ask.stop.raised() => return Ok(NOT_RUN_EXIT_CODE),
        Err(said) => return self.passed_unready(&said),
      }
    } else {
      None
    };
    if ask.stop.raised() {
      return Ok(NOT_RUN_EXIT_CODE);
    }

    let (benches, words) = match self.lay_and_say(ask, slots.as_ref()) {
      Ok(laid) => laid,
      Err(_) if ask.stop.raised() => return Ok(NOT_RUN_EXIT_CODE),
      Err(Unlaid::Unheld) => return Ok(NOT_RUN_EXIT_CODE),
      Err(Unlaid::Unready(said)) => return self.passed_unready(&said),
    };
    let knowing = |bench: &ReadyBench| ReadyBench {
      hold: None,
      path: bench.path.clone(),
      checkouts: bench.checkouts.clone(),
      heads: vec![],
      within: String::new(),
      from: Vec::new(),
      stood: vec![],
      close: bench.close,
    };

    // The first checkout's setup runs with the set; every other one's in its own bench before it.
    for (checkout, bench) in ask.checkouts.iter().zip(&benches).skip(1) {
      let has_setup = Repository::read(checkout).is_ok_and(|repo| !setup_lines(&repo).is_empty());

      if has_setup {
        let code = self
          .ended_there(&knowing(bench), &[SETUP_ALONE.to_owned()], None, heard, ask.stop)
          .ok_or(PlaceReason::Unreached)?;

        if code != 0 {
          return Ok(code);
        }
      }
    }

    self
      .ended_there(&knowing(&benches[0]), &words, Some(&placed), heard, ask.stop)
      .inspect(|code| placed.ran(*code))
      .ok_or(PlaceReason::Unreached)
  }
}

/// The variable naming how often a placed run whose output has not come back says it still runs, in
/// milliseconds, over the lanes policy's; a test sets it short.
pub const STANDING_VARIABLE: &str = "BMO_TESTBED_PLACED_STANDING_MS";

/// How often a placed run says it still runs where none of its output passed: the caller here, of a run whose
/// output has not come back, and the `placed` verb there, of a command that works without writing.
/// `placed_standing_seconds`, or the milliseconds `BMO_TESTBED_PLACED_STANDING_MS` names.
pub fn standing_every() -> Duration {
  given_milliseconds(STANDING_VARIABLE)
    .unwrap_or_else(|| Duration::from_secs(LANES.numbers.placed_standing_seconds))
}

/// The variable naming how long a tied `placed` run waits for its caller's next word, in milliseconds, over the
/// lanes policy's; a test sets it short.
pub const GAP_VARIABLE: &str = "BMO_TESTBED_PLACED_GAP_MS";

/// How long a tied run's caller, once it has said it still waits, may be silent before it counts as gone:
/// `alive_misses` of `alive_seconds`, or the milliseconds `BMO_TESTBED_PLACED_GAP_MS` names.
pub fn caller_gap() -> Duration {
  given_milliseconds(GAP_VARIABLE).unwrap_or_else(|| {
    Duration::from_secs(LANES.numbers.alive_seconds.saturating_mul(LANES.numbers.alive_misses))
  })
}

fn given_milliseconds(variable: &str) -> Option<Duration> {
  std::env::var(variable)
    .ok()
    .and_then(|given| given.parse::<u64>().ok())
    .filter(|ms| *ms > 0)
    .map(Duration::from_millis)
}

// `work`, a run placed on `machine`, done while a line says it still runs there at the end of every
// `placed_standing_seconds` in which none of its output came back into `heard`, where `runs_there` says it does
// (docs/testbed.md, 「A run on another machine」).
fn standing<T>(
  machine: &str,
  heard: &AtomicU64,
  runs_there: &(dyn Fn() -> bool + Sync),
  work: impl FnOnce() -> T,
) -> T {
  let every = standing_every();
  let say = |seconds: u64| {
    if !runs_there() {
      return;
    }

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.still_running, &[("machine", machine), ("seconds", &seconds.to_string())])
    );
  };

  said_while_quiet(every, heard, &say, work)
}

// The main copies a run's bench reads beside it, held still; a close's set holds them all through its laying.
fn held_copies(purpose: BenchFor<'_>, trees: &[PathBuf]) -> Result<Vec<CopyLock>, String> {
  if !matches!(purpose, BenchFor::Run) {
    return Ok(Vec::new());
  }

  let limit = Duration::from_secs(MAIN_COPY.lock_seconds);

  trees
    .iter()
    .filter_map(|tree| MainCopy::holding(tree))
    .map(|copy| {
      copy.held_still(limit).map_err(|why| {
        fill_marks(&MAIN_COPY.unmoved, &[("repository", &copy.tree.display().to_string()), ("why", &why)])
      })
    })
    .collect()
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

// The words the testbed named `testbed` somewhere else runs the run by: its own verb, or `run` around the
// command of another program.
fn words_there(testbed: &str, ask: &PlaceAsk<'_>) -> Vec<String> {
  let mut words = vec![testbed.to_owned()];

  if ask.command.first().is_some_and(|first| first == BINARY) {
    words.extend(ask.command.iter().skip(1).cloned());
    return words;
  }

  words.push("run".to_owned());

  if ask.lane == Lane::Narrow {
    words.push("--narrow".to_owned());
  }

  if let Some(adapter) = ask.adapter {
    words.extend(["--adapter".to_owned(), adapter.to_owned()]);
  }

  words.push("--".to_owned());
  words.extend(ask.command.iter().cloned());
  words
}
