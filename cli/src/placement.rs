//! The two placements that send a run elsewhere (docs/boundary.md, 「Placement」), members of the placement
//! type: the placed machine the settings name, reached over `ssh`, where the run is the testbed's `placed`
//! verb in a bench copy of the checkout; and the placement endpoint asked over HTTP, whose answer names the
//! bench and the run's event stream. Either way the caller makes the bench ready over `ssh`: the commit
//! pushed into it, the open files and the outside trees copied over, and the output and the result come back.
//! While the run lasts it stands here as a placed run of its lane, running once the far side says its turn
//! there came (docs/boundary.md, 「A run placed elsewhere stands here too」).

use std::io::{BufRead as _, BufReader, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::machine_hook::machine_hook;
use bmo_testbed_core::missing::MACHINE_VARIABLE;
use bmo_testbed_core::placement::{
  Closed, EndedThere, Fill, LOADED_EXIT_CODE, PlaceAsk, PlacedRun, Placement, SetAsk, lane_closed,
  lane_taken, lane_takes, machine_loaded, takes_short_run,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::run::begun_log;
use bmo_testbed_core::silence::{Heard, Silence, said_while_quiet};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{
  Env, FRONT_VARIABLE, Lane, NEXT_VARIABLE, NOT_RUN_EXIT_CODE, Race, process_env, stands_at_front,
  stands_next,
};
use bmo_testbed_core::verb::home_of;
use bmo_testbed_deploy::expansion::{Reach, normalize, outside_roots, outside_roots_at};
use bmo_testbed_suite::cargo::CACHE_PROGRAM;
use bmo_testbed_suite::check::DATABASE_VARIABLE;
use bmo_testbed_suite::crates::{CLOSE_BENCH_VARIABLE, checkout_target_name};
use bmo_testbed_suite::quick::shared_versions::{main_shared_text, shared_checkout};
use bmo_testbed_suite::setup::setup_lines;
use serde::Deserialize;
use serde_json::json;

use crate::cargo::{forget_sent, gigabytes, sent_due};
use crate::seen_outside::{commit_named, open_digest};
use crate::words::BINARY;

mod bench;
mod close_bench;
pub mod connection;
mod far_log;
mod far_prune;
mod far_release;
pub mod git_ignored;
mod held_trees;
mod hold;
mod http;
mod mover;
mod outage;
mod settings;
mod shared_answer;
mod sweep;
mod tie;

pub use bench::{
  Bench, BenchFor, BenchSource, BenchTree, ReadyBench, main_checkout_place, reachable_remote, ready_bench,
};
use bench::{
  SharedCopy, another_shared_copy, far_path, git, kept_outside_copy, laid_over, place_in_checkout, quoted,
  reaching, said, shell_line, succeeded,
};
pub use close_bench::{Slot, close_here};
use connection::{RSYNC_BROKE, SSH_BROKE, again, ask_within, broke_on, connect_pauses, connecting, tried};
use far_log::{Copying, KeptThere, dropped};
pub use far_release::{DiskState, LiveRelease, MachineState, PLACED_TESTBED_LOCK, running_deploy_tree};
pub use held_trees::ConsumerTrees;
pub use hold::BenchHold;
pub use http::HttpPlacement;
pub use mover::{MOVE_PACE_VARIABLE, Made, Sending, Sink};
pub use outage::{OUTAGE_DIR, Outage, RELEASE_FAILED_DIR, ReleaseFailure};
pub use settings::{FAR_UNIT_DIR, FarDisk, MachineSettings, Ordered, PLACEMENT_SETTINGS, PlacementState};
use settings::{Mount, Mounts};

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
    let FarLane { closed, said } = self.asked_lane(lane);

    if !lane_takes(closed, last) {
      eprintln!(
        "{}",
        fill_marks(&LANES.placed.full, &[("machine", self.settings.label()), ("why", &said)])
      );
      return false;
    }

    let (readings, low) = self.disk_below_floor();
    let Some(low) = low else {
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
      None => Some(Fill {
        taken: 0,
        seats: 1,
        memory: None,
      }),
      Some(Closed::Seats) => Some(Fill {
        taken: 1,
        seats: 1,
        memory: None,
      }),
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
      .made_ready(checkout, commit, purpose, benches, set_copies, false)?
      .ok_or_else(|| fill_marks(&LANES.placed.bench_busy, &[("machine", self.settings.label())]))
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
  // every checkout of a set declares, known to the run beside this checkout's own. A run's bench is held for as
  // long as the answer is; with `or_stay`, none where others run in it at another state, and laid over all the
  // same without.
  fn made_ready(
    &self,
    checkout: &Path,
    commit: &str,
    purpose: BenchFor<'_>,
    benches: &[String],
    set_copies: &[SharedCopy],
    or_stay: bool,
  ) -> Result<Option<ReadyBench>, String> {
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

    let bench = self.settings.as_bench(path.clone());
    let hold = if matches!(purpose, BenchFor::Run) {
      let mut trees = self::stood(&source.trees);

      trees.push(Stood::at(checkout, commit));

      let state = hold::state_of(&trees, &source.laid);
      let dir = self.data_root.join("locks");
      let name = format!("bench-{}-{}", self.settings.label(), checkout_target_name(Path::new(&path)));
      let sets_up = repo.as_ref().is_some_and(|repo| !setup_lines(repo).is_empty());
      let asked = BenchHold::ask(&dir, &name, state.as_deref(), sets_up)
        .map_err(|why| fill_marks(&LANES.placed.failed, &[("said", &why.to_string())]))?;

      match asked {
        hold::Asked::Alone(held) => {
          ready_bench(&bench, &source)?;

          if !held.laid(state.as_deref()) && or_stay {
            return Ok(None);
          }

          Some(held)
        }
        hold::Asked::Shared(held) => Some(held),
        hold::Asked::Busy(_) if or_stay => return Ok(None),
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
    race: &Race,
  ) -> Raced {
    let moving = tie::Moving::new(race, self.running_line(bench), sending.out);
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
    let let_go = || stop.raised() || moving.is_some_and(tie::Moving::settled);
    let going = || {
      if let Some(hold) = &bench.hold {
        hold.set_up_ended();
      }

      if let Some(placed) = placed {
        placed.turn_came();
      }
    };

    if moving.is_none() {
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

            tie::waited_moving(&mut child, stop, moving, &going)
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
          scope.spawn(|| passed_on(far_errors, None, None, None, |_| {}));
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

    standing(self.settings.label(), &heard, &|| true, || self.placed_heard(ask, last, &heard))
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
    // Where this machine stands in the order too, a bench others run in at another state is not gone to.
    let or_stay = self.settings.order().is_ok_and(|order| order.contains(&Ordered::Here));
    let bench = match self.made_ready(&checkout, &commit, BenchFor::Run, &[], &[], or_stay) {
      Ok(Some(bench)) => ReadyBench {
        within: place_in_checkout(&ask.cwd),
        ..bench
      },
      Ok(None) => {
        eprintln!("{}", fill_marks(&LANES.placed.bench_busy, &[("machine", self.settings.label())]));
        return None;
      }
      Err(said) => return self.passed_unready(&said),
    };
    self.ended_there(&bench, &self.far_words(ask), Some(&placed), heard, &Stop::default())
  }

  // The words that run `ask` there: a verb of this binary, the suite's, as the same verb of the testbed there,
  // anything else as a run of its own there.
  fn far_words(&self, ask: &PlaceAsk<'_>) -> Vec<String> {
    let mut words = vec![self.settings.testbed.clone()];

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

    standing(self.settings.label(), &heard, &|| true, || self.placed_set_heard(ask, last, &heard))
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
      match self.close_slots(ask.checkouts, ask.stop) {
        Ok(slots) => slots,
        Err(_) if ask.stop.raised() => return Some(NOT_RUN_EXIT_CODE),
        Err(said) => return self.passed_unready(&said),
      }
    } else {
      None
    };
    if ask.stop.raised() {
      return Some(NOT_RUN_EXIT_CODE);
    }

    let (benches, words) = match self.lay_and_say(ask, slots.as_ref()) {
      Ok(laid) => laid,
      Err(_) if ask.stop.raised() => return Some(NOT_RUN_EXIT_CODE),
      Err(said) => return self.passed_unready(&said),
    };
    let knowing = |bench: &ReadyBench| ReadyBench {
      hold: None,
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
        let code = self.ended_there(&knowing(bench), &[SETUP_ALONE.to_owned()], None, heard, ask.stop)?;

        if code != 0 {
          return Some(code);
        }
      }
    }

    self.ended_there(&knowing(&benches[0]), &words, Some(&placed), heard, ask.stop)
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
  fn moves(&self) -> bool {
    self.waits_on_both()
  }

  fn moves_set(&self) -> bool {
    self.settings.set_steps_move()
  }

  fn place_moving(&self, ask: &PlaceAsk<'_>, here: &mut dyn FnMut(&Race)) -> Option<EndedThere> {
    if self.waits_on_both() {
      return self.moving(ask, here, None);
    }

    let ended = self.place(ask).map(EndedThere::untimed);

    if ended.is_none() {
      here(&Race::default());
    }

    ended
  }

  /// The run walks the order: it goes to the first machine that takes a run of its lane now, where a machine
  /// whose every seat is held or waited for takes one only from the last of the order, and a loaded machine
  /// takes none wherever it stands. A machine that does not take it passes the run on, and a run no machine
  /// took runs where it was started, in this machine's line. A short run a short command's seat here takes now
  /// stays, whatever the order says.
  fn place(&self, ask: &PlaceAsk<'_>) -> Option<u8> {
    if kept_outside_copy(ask) || takes_short_run(ask) {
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
    // Checked here, where each heavy step waits on both machines on its own.
    if self.settings.set_steps_move() {
      return None;
    }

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
