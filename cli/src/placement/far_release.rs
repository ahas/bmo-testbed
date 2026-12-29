//! The placed machine's testbed kept to this machine's live testbed release (docs/boundary.md, 「The placed
//! machine」; docs/testbed.md, 「A run on another machine」): which release is live, what that machine's testbed
//! names, bringing it there under one lock, the wait of a run for a machine that does not answer, the run that
//! ends as not run instead of running here with the event it sends, and what `status` reads of that machine.

use std::path::{Path, PathBuf};

use bmo_testbed_core::events::Event;
use bmo_testbed_core::placement::{LOADED_EXIT_CODE, PlaceAsk};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::{HeldLock, LockWait, now_ms, take_lock};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_deploy::release::{built_from, link_of, live_release_real};
use bmo_testbed_deploy::tree::{BUILT_FROM, short};
use serde::Serialize;
use serde_json::json;

use super::outage::{Outage, ReleaseFailure};
use super::shared_answer::{Answer, Running};
use super::{Answered, MachinePlacement, far_path, gigabytes, said, succeeded};

/// The lock every bringing of a placed machine's testbed to a release holds, under the data root's `locks/`, its
/// label added for a machine of a `[[machines]]` table.
pub const PLACED_TESTBED_LOCK: &str = "placed-testbed.lock";

/// The release this machine's testbed deploy tree names now: its directory, and the commit it was built from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRelease {
  pub dir: PathBuf,
  pub commit: String,
}

/// The deploy tree the running binary's release stands beside, the link each deployment of the testbed moves onto
/// the release it puts live; none where the binary stands in no release, such as a checkout's own build.
pub fn running_deploy_tree() -> Option<PathBuf> {
  let binary = std::env::current_exe().ok()?;
  let release = binary.parent()?.parent()?;
  let link = link_of(release);

  (link != release).then_some(link)
}

/// A disk path of the placed machine as `status` reads it: the filesystem holding it, its free space, and whether
/// that stands below the settings' floor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskState {
  pub path: String,
  pub source: String,
  pub free_bytes: u64,
  pub below_floor: bool,
}

/// The placed machine as `status` reads it (docs/boundary.md, 「`status`」): whether it answers and what `ssh`
/// said where it does not, when the outage the runs placed there remember began, the commit its testbed names,
/// the live testbed release's, whether they are one, the settings' disk floor and each disk there that read,
/// whether it takes a run now and why not, the seats of its wide lane and the runs holding one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineState {
  pub machine: String,
  pub reached: bool,
  pub said: Option<String>,
  pub outage_since: Option<String>,
  pub release: Option<String>,
  pub live: Option<String>,
  pub current: bool,
  pub disk_floor_bytes: u64,
  pub disks: Vec<DiskState>,
  pub takes: bool,
  pub why: Option<Why>,
  pub taken: Option<usize>,
  pub seats: Option<usize>,
  pub running: Vec<Running>,
}

/// Why a placed machine takes no run now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
  Unreached,
  /// Loaded past its share.
  Busy,
  /// Every seat held or waited for.
  Full,
  DiskLow,
  /// Not in the placement order.
  NotInOrder,
}

impl MachineState {
  // The machine as one the placement order leaves out; one not reached keeps that as its reason.
  pub(super) fn leave_out(&mut self) {
    if self.reached {
      self.takes = false;
      self.why = Some(Why::NotInOrder);
    }
  }

  /// The line `status` prints for the machine.
  pub fn line(&self) -> String {
    let words = &LANES.status;
    let short_of = |commit: &Option<String>| commit.as_deref().map(short).unwrap_or_default();
    let (release, live) = (short_of(&self.release), short_of(&self.live));
    let state = match (self.reached, &self.release, &self.live) {
      (false, ..) => {
        let since = self
          .outage_since
          .as_deref()
          .map(|since| fill_marks(&words.machine_outage, &[("since", since)]))
          .unwrap_or_default();

        fill_marks(
          &words.machine_unreached,
          &[("said", self.said.as_deref().unwrap_or("")), ("outage", &since)],
        )
      }
      (true, _, None) => fill_marks(&words.machine_uncompared, &[("release", &release)]),
      (true, None, Some(_)) => fill_marks(&words.machine_unreleased, &[("live", &live)]),
      (true, Some(_), Some(_)) if self.current => {
        fill_marks(&words.machine_current, &[("release", &release)])
      }
      (true, Some(_), Some(_)) => {
        fill_marks(&words.machine_behind, &[("release", &release), ("live", &live)])
      }
    };

    let state = match (self.taken, self.seats) {
      (Some(taken), Some(seats)) if self.reached => {
        state
          + &fill_marks(
            &words.machine_seats,
            &[("taken", &taken.to_string()), ("seats", &seats.to_string())],
          )
      }
      _ => state,
    };
    let state = if self.running.is_empty() {
      state
    } else {
      let now = now_ms();
      let runs = self
        .running
        .iter()
        .map(|run| {
          let age = run.started_at.map(|started| ((now - started).max(0) / 1000).to_string());

          fill_marks(
            &words.machine_run,
            &[
              ("command", &run.command),
              ("lane", run.lane.into()),
              ("checkout", &run.checkout),
              (
                "age",
                &age.map(|seconds| fill_marks(&words.age, &[("seconds", &seconds)])).unwrap_or_default(),
              ),
            ],
          )
        })
        .collect::<Vec<_>>()
        .join(&words.machine_run_joiner);

      state + &fill_marks(&words.machine_running, &[("runs", &runs)])
    };

    let closed = self.why.and_then(|why| match why {
      Why::Busy => Some(words.machine_busy.clone()),
      Why::Full => Some(words.machine_full.clone()),
      Why::NotInOrder => Some(words.machine_not_in_order.clone()),
      // Said by the state itself, and by the disks below.
      Why::Unreached | Why::DiskLow => None,
    });
    let low = self
      .disks
      .iter()
      .filter(|disk| disk.below_floor)
      .map(|disk| {
        fill_marks(
          &LANES.placed.disk_low,
          &[
            ("path", &disk.path),
            ("source", &disk.source),
            ("free", &gigabytes(disk.free_bytes)),
            ("floor", &gigabytes(self.disk_floor_bytes)),
          ],
        )
      })
      .collect::<Vec<_>>();
    let reasons = closed.into_iter().chain(low).collect::<Vec<_>>().join("; ");
    let state = if self.reached && !reasons.is_empty() {
      state + &fill_marks(&words.machine_closed, &[("why", &reasons)])
    } else {
      state
    };

    fill_marks(&words.machine, &[("machine", &self.machine), ("state", &state)])
  }
}

impl MachinePlacement {
  /// The live testbed release, read at the moment of asking; none where this testbed runs from no release or the
  /// deploy tree names none that was built.
  pub fn live(&self) -> Option<LiveRelease> {
    let dir = live_release_real(self.deploy_tree.as_deref()?)?;

    Some(LiveRelease {
      commit: built_from(&dir)?,
      dir,
    })
  }

  /// Whether the testbed there is the live testbed release (docs/boundary.md, 「The placed machine」); the line
  /// naming both commits where it is not, or where none reads there. Nothing is compared where no release is live.
  pub fn live_there(&self) -> Result<(), String> {
    self.live().map_or(Ok(()), |live| self.compared(&live))
  }

  // Whether the testbed there names the live release's commit; the `stale` or `unreleased` line where it does not.
  fn compared(&self, live: &LiveRelease) -> Result<(), String> {
    let words = &LANES.placed;
    let machine = self.settings.label();

    match self.far_built_from() {
      Ok(far) if far == live.commit => Ok(()),
      Ok(far) => Err(fill_marks(
        &words.stale,
        &[("machine", machine), ("far", &short(&far)), ("live", &short(&live.commit))],
      )),
      Err(said) => Err(fill_marks(
        &words.unreleased,
        &[
          ("machine", machine),
          ("file", &self.far_built_from_file()),
          ("said", &said),
          ("live", &short(&live.commit)),
        ],
      )),
    }
  }

  // The `built-from` beside the testbed binary there.
  pub(super) fn far_built_from_file(&self) -> String {
    Path::new(&self.settings.testbed)
      .with_file_name(BUILT_FROM)
      .to_string_lossy()
      .into_owned()
  }

  // The commit the `built-from` there names; what reading it said where it names none.
  fn far_built_from(&self) -> Result<String, String> {
    let read = self.ran_there(&format!("cat {}", far_path(&self.far_built_from_file())));

    read
      .as_ref()
      .ok()
      .filter(|done| done.status.success())
      .map(|done| String::from_utf8_lossy(&done.stdout).trim().to_owned())
      .filter(|commit| !commit.is_empty())
      .ok_or_else(|| said(&read))
  }

  /// The binary of a release the testbed there would run: the file in the release's `bin/` of the name the
  /// settings' `testbed` ends in; none where the release holds no such file, so it carries no testbed.
  pub fn testbed_in(&self, release: &Path) -> Option<PathBuf> {
    Some(release.join(self.testbed_name())).filter(|binary| binary.is_file())
  }

  // The name the settings' `testbed` ends in, under `bin/`.
  fn testbed_name(&self) -> String {
    format!(
      "bin/{}",
      Path::new(&self.settings.testbed).file_name().unwrap_or_default().to_string_lossy()
    )
  }

  // The lock every bringing of the testbed there holds, taken within the policy's time; the line saying it was not.
  fn held_lock(&self) -> Result<HeldLock, String> {
    let locks = self.data_root.join("locks");
    // The machine of the top-level keys keeps the plain name; a table's is told apart by its label.
    let name = if self.settings.listed {
      PLACED_TESTBED_LOCK.replace(".lock", &format!("-{}.lock", self.settings.label()))
    } else {
      PLACED_TESTBED_LOCK.to_owned()
    };
    let lock = locks.join(name);
    let seconds = LANES.numbers.placed_lock_seconds;
    let poll = Stop::look_every();
    let deadline = now_ms() + i64::try_from(seconds).unwrap_or(i64::MAX / 2000) * 1000;
    // Asked from the start, so the wait ends once the call is let go.
    let mut wait_on = |_: Option<&str>| {
      (!self.let_go.raised() && now_ms() < deadline).then(|| now_ms() + poll.as_millis() as i64)
    };
    let wait = LockWait {
      holder: format!("bringing the testbed on {} ({})", self.settings.label(), std::process::id()),
      wait_on: Some(&mut wait_on),
      poll: Some(poll),
      ..LockWait::default()
    };
    let _ = std::fs::create_dir_all(&locks);

    take_lock(&lock, 0.0, wait).ok_or_else(|| {
      fill_marks(
        &LANES.placed.lock_unheld,
        &[("file", &lock.to_string_lossy()), ("seconds", &seconds.to_string())],
      )
    })
  }

  /// The testbed there brought to a release's (docs/boundary.md, 「The placed machine」), under the lock: the
  /// release's `binary` written onto the settings' `testbed` and run there once, the `built-from` beside it onto
  /// the one beside that, last, and that `built-from` read back, which must name `commit`. The files written
  /// there; the reason where the lock was not had, the machine is not reached, a file is not written, what is read
  /// back names another commit or none, or the testbed there does not run.
  pub fn bring_testbed(&self, binary: &Path, commit: &str) -> Result<Vec<String>, String> {
    let _held = self.held_lock()?;

    self.copied(binary, commit)
  }

  // The testbed there brought to a release's, the lock taken already.
  fn copied(&self, binary: &Path, commit: &str) -> Result<Vec<String>, String> {
    let words = &LANES.placed;
    let probed = self.probed();

    if !succeeded(&probed) {
      return Err(fill_marks(&words.testbed_unreached, &[("said", &said(&probed))]));
    }

    let unwritten =
      |file: &str, why: &str| fill_marks(&words.testbed_unwritten, &[("file", file), ("said", why)]);
    let far_testbed = self.settings.testbed.clone();
    let far_built_from = self.far_built_from_file();
    let far_bin = Path::new(&far_testbed)
      .parent()
      .map(|bin| bin.to_string_lossy().into_owned())
      .unwrap_or_default();

    if !far_bin.is_empty() {
      let made = self.ran_there(&format!("mkdir -p {}", far_path(&far_bin)));

      if !succeeded(&made) {
        return Err(unwritten(&far_bin, &said(&made)));
      }
    }

    let lay = |from: &Path, to: &str, mode: Option<&str>| {
      let bytes = std::fs::read(from).map_err(|why| unwritten(to, &why.to_string()))?;
      let laid = self.laid_over(self.settings.destination(), to, &bytes, mode);

      if succeeded(&laid) { Ok(()) } else { Err(unwritten(to, &said(&laid))) }
    };

    lay(binary, &far_testbed, Some("755"))?;

    // The copied binary asked its help there before the `built-from` beside it names the commit, so one that does
    // not run on that machine is found now and the machine never reads as brought.
    let ran = self.ran_there(&format!("{} --help > /dev/null", far_path(&far_testbed)));

    if !succeeded(&ran) {
      return Err(fill_marks(&words.testbed_unrun, &[("said", &said(&ran))]));
    }

    lay(&binary.with_file_name(BUILT_FROM), &far_built_from, None)?;

    match self.far_built_from() {
      Ok(far) if far == commit => self.drop_shared_answer(),
      Ok(far) => {
        return Err(fill_marks(&words.testbed_other, &[("far", &short(&far)), ("live", &short(commit))]));
      }
      Err(why) => {
        return Err(fill_marks(&words.testbed_unread, &[("file", &far_built_from), ("said", &why)]));
      }
    }

    Ok(vec![far_testbed, far_built_from])
  }

  /// The testbed there brought to the live testbed release before anything runs there (docs/testbed.md, 「A run on
  /// another machine」), where it is not that release already, said on a line; the reason naming both commits and
  /// what the machine answered where it could not be. The live release is read again once the lock is held, so a
  /// release no longer live is never copied over a newer one.
  pub fn brought_live(&self) -> Result<(), String> {
    if self.live_there().is_ok() {
      return Ok(());
    }

    let _held = self.held_lock()?;
    let Some(live) = self.live() else { return Ok(()) };
    let Err(stale) = self.compared(&live) else { return Ok(()) };
    let words = &LANES.placed;
    let binary = self.testbed_in(&live.dir).ok_or_else(|| {
      fill_marks(
        &words.live_uncarried,
        &[("release", &live.dir.to_string_lossy()), ("binary", &self.testbed_name())],
      )
    });

    match binary.and_then(|binary| self.copied(&binary, &live.commit)) {
      Ok(_) => {
        eprintln!(
          "{}",
          fill_marks(
            &words.brought_live,
            &[("machine", self.settings.label()), ("live", &short(&live.commit))]
          )
        );
        Ok(())
      }
      Err(why) => Err(fill_marks(&words.unbrought, &[("stale", &stale), ("said", &why)])),
    }
  }

  /// Whether the machine answers; what `ssh` said where it does not. Where it does not, an outage of it begins
  /// unless one stands; where it does, an outage standing ends, and the one process that ends an outage that was
  /// told sends `placed-recovered`.
  pub fn answers(&self) -> Result<(), String> {
    let probed = self.probed();
    let outage = Outage::of(&self.data_root, self.settings.label());

    if !succeeded(&probed) {
      if !self.let_go.raised() {
        outage.begun();
      }

      return Err(said(&probed));
    }

    if let Some(since) = outage.ended() {
      let machine = self.settings.label();

      self.hook.send(&Event {
        name: "placed-recovered",
        commit: None,
        summary: fill_marks(&LANES.placed.recovered_event, &[("machine", machine), ("since", &since)]),
        detail: json!({ "machine": machine, "since": since }),
      });
    }

    Ok(())
  }

  /// A run's way onto the machine (docs/boundary.md, 「The placed machine」): the machine answering and its testbed
  /// the live release, and every program the run needs on its `PATH`. False where it does not come to that, its
  /// line said: the machine not answering or its testbed not brought to the live release while it answers, their
  /// events sent, or a program it lacks. The run then passes on.
  pub fn ready_for(&self, ask: &PlaceAsk<'_>) -> bool {
    let unanswered = match self.answers() {
      Ok(()) => match self.brought_live() {
        Ok(()) => {
          ReleaseFailure::of(&self.data_root, self.settings.label()).cleared();

          match self.lacking(ask.programs) {
            Ok(lacking) if lacking.is_empty() => return true,
            Ok(lacking) => {
              self.say_lacking(&lacking);
              return false;
            }
            Err(said) => said,
          }
        }
        Err(why) => match self.answers() {
          Ok(()) => {
            if !self.let_go.raised() {
              self.release_failed(ask, &why);
            }

            return false;
          }
          Err(said) => said,
        },
      },
      Err(said) => said,
    };

    if !self.let_go.raised() {
      self.passed_unreached(ask, &unanswered);
    }

    false
  }

  // A machine a run is not sent to for what it answered of the lane, said as it would be had the run gone to it;
  // one that had not answered when the choice was made is one that did not answer.
  pub(super) fn passed(&self, ask: &PlaceAsk<'_>, answered: Option<&Answered>) {
    if self.let_go.raised() {
      return;
    }

    let full = |why: &str| {
      let values = [("machine", self.settings.label()), ("why", why)];

      eprintln!("{}", fill_marks(&LANES.placed.full, &values));
    };
    let unreached = |said: &str| {
      Outage::of(&self.data_root, self.settings.label()).begun();
      self.passed_unreached(ask, said);
    };

    match answered {
      Some(Answered::Full(_)) => full(&LANES.placed.seats_taken),
      Some(Answered::Loaded(line)) => full(line),
      Some(Answered::Unreached(said)) => unreached(said),
      None => unreached(&LANES.placed.no_answer),
      Some(Answered::Free(_)) => {}
    }
  }

  // A run whose machine did not answer: its line, and the event of the outage where no run told it before.
  fn passed_unreached(&self, ask: &PlaceAsk<'_>, unanswered: &str) {
    let machine = self.settings.label();
    let outage = Outage::of(&self.data_root, machine);

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.unreached_passed_on, &[("machine", machine), ("said", unanswered)])
    );

    if outage.first_to_tell() {
      self.hook.send(&Event {
        name: "placed-unreachable",
        commit: None,
        summary: fill_marks(&LANES.placed.unreachable_event, &[("machine", machine)]),
        detail: json!({
          "machine": machine,
          "since": outage.since(),
          "command": ask.command,
          "said": unanswered,
        }),
      });
    }
  }

  // A run whose machine answers but whose testbed could not be brought to the live release: its line, and the event
  // where no run told this release's failure before.
  fn release_failed(&self, ask: &PlaceAsk<'_>, why: &str) {
    let machine = self.settings.label();
    let live = self.live().map(|live| live.commit);

    eprintln!("{}", fill_marks(&LANES.placed.release_failed, &[("said", why)]));

    if !ReleaseFailure::of(&self.data_root, machine).first_to_tell(live.as_deref().unwrap_or("none")) {
      return;
    }

    self.hook.send(&Event {
      name: "placed-release-failed",
      commit: None,
      summary: fill_marks(
        &LANES.placed.release_failed_event,
        &[("machine", machine), ("live", live.as_deref().map(short).unwrap_or_default().as_str())],
      ),
      detail: json!({
        "machine": machine,
        "command": ask.command,
        "live": live,
        "far": self.far_built_from().ok(),
        "said": why,
      }),
    });
  }

  /// The machine as `status` reads it: its answer, shared for a short while, the testbed it names compared with
  /// the live testbed release and its disks with the floor read now.
  pub fn state(&self) -> MachineState {
    let Answer {
      reached,
      said,
      release,
      disks,
      free_code,
      taken,
      seats,
      running,
    } = self.shared_answer();
    let live = self.live().map(|live| live.commit);
    let floor = self.settings.disk_floor_bytes();
    let low = disks.iter().any(|(_, disk)| disk.free_bytes < floor);
    // In the order a run would be turned away: a loaded machine before its disks, its seats last.
    let why = if !reached {
      Some(Why::Unreached)
    } else if free_code == Some(i32::from(LOADED_EXIT_CODE)) {
      Some(Why::Busy)
    } else if low {
      Some(Why::DiskLow)
    } else {
      (free_code == Some(1)).then_some(Why::Full)
    };

    MachineState {
      machine: self.settings.label().to_owned(),
      reached,
      said,
      outage_since: Outage::of(&self.data_root, self.settings.label()).since(),
      current: release.is_some() && release == live,
      release,
      live,
      disk_floor_bytes: floor,
      disks: disks
        .into_iter()
        .map(|(path, disk)| DiskState {
          path,
          below_floor: disk.free_bytes < floor,
          source: disk.source,
          free_bytes: disk.free_bytes,
        })
        .collect(),
      // A machine that did not answer how it stands is not said to take a run.
      takes: why.is_none() && free_code == Some(0),
      why,
      taken,
      seats,
      running,
    }
  }
}
