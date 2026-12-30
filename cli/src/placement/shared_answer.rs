//! The placed machine's answer to `status`, shared by every caller of this machine for a short while
//! (docs/boundary.md, 「The placed machine」), so callers asking at once open one connection.

use std::path::PathBuf;
use std::time::Duration;

use bmo_testbed_client::{LaneName, Page, Queue};
use bmo_testbed_core::placement::{Fill, LOADED_EXIT_CODE, PLACED_VARIABLE};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::queue::{HeldLock, LockWait, now_ms, take_lock};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::Lane;
use serde::{Deserialize, Serialize};

use super::connection::{SSH_BROKE, output, tried};
use super::{FarDisk, MachinePlacement, far_path, said};

/// The directory under the data root the shared answers stand in.
const ANSWER_DIR: &str = "testbed/placed-state";

// The lines opening each part of what the one question answers, after the disks; the code `status --free` ended
// on follows its mark on the same line.
const RELEASE_MARK: &str = "built-from:";
const FREE_MARK: &str = "status-free:";
const CODE_MARK: &str = "status-free-code:";
const STATUS_MARK: &str = "status-json:";

/// What the machine answered: whether it was reached, what `ssh` said where it was not, the commit its testbed
/// names, each disk path there that read with the filesystem holding it, the code its `status --free` ended on,
/// the seats its `status --fill` counts and the runs its `status --json` holds; a part that did not read is empty.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Answer {
  pub reached: bool,
  pub said: Option<String>,
  pub release: Option<String>,
  pub disks: Vec<(String, FarDisk)>,
  pub free_code: Option<i32>,
  pub taken: Option<usize>,
  pub seats: Option<usize>,
  pub running: Vec<Running>,
}

/// A run holding a seat of a placed machine: its command, checkout and lane, and when its turn came there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Running {
  pub command: String,
  pub checkout: String,
  pub lane: LaneName,
  pub started_at: Option<i64>,
}

// What is read of the machine's `status --json`.
#[derive(Deserialize)]
struct FarStatus {
  queues: Page<Queue>,
}

// The runs holding a seat in what `status --json` answered; none where it does not read.
fn running_in(status: &str) -> Vec<Running> {
  let Ok(status) = serde_json::from_str::<FarStatus>(status) else { return Vec::new() };

  status
    .queues
    .items
    .into_iter()
    .flat_map(|queue| {
      let lane = queue.name;

      queue.holders.into_iter().map(move |holder| Running {
        command: holder.command,
        checkout: holder.checkout,
        lane,
        started_at: holder.held_at,
      })
    })
    .collect()
}

/// What the machine said of one lane to a run looking to move there: how full it stands, whether every disk of
/// it that reads stands at or above the floor, and when the asking began, in milliseconds.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Seen {
  pub taken: usize,
  pub seats: usize,
  pub memory: Option<u64>,
  pub disk_room: bool,
  /// It takes no run for its load, which its seats here read as full.
  #[serde(default)]
  pub loaded: bool,
  pub asked_at: i64,
}

#[derive(Serialize, Deserialize)]
struct KeptSeen {
  under: AskedUnder,
  seen: Seen,
}

// The settings an answer was asked under: one asked under others is another machine's.
#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct AskedUnder {
  destination: String,
  ssh: Vec<String>,
  testbed: String,
  cargo_target: String,
  disk_paths: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kept {
  answered_at: i64,
  under: AskedUnder,
  answer: Answer,
}

impl MachinePlacement {
  /// The answer kept while it is fresh, else asked under the lock and kept; asked and not kept where the lock was
  /// not had.
  pub(super) fn shared_answer(&self) -> Answer {
    if let Some(answer) = self.kept_answer() {
      return answer;
    }

    let Some(_held) = self.answer_lock() else { return self.asked_answer() };

    if let Some(answer) = self.kept_answer() {
      return answer;
    }

    let answer = self.asked_answer();

    // A call let go says nothing of the machine.
    if !self.let_go.raised() {
      self.keep(&answer);
    }

    answer
  }

  /// The kept answer taken away, under its lock so that a question already on its way cannot keep its answer after.
  pub(super) fn drop_shared_answer(&self) {
    let _held = self.answer_lock();
    let _ = std::fs::remove_file(self.answer_file());
  }

  /// What the machine says of `lane`, kept and shared for `fresh` or the policy's share time, the shorter, a
  /// loaded machine read as one with no seat free; the error where it does not answer or its answer does not
  /// read. Nothing is said of it.
  pub(super) fn seen_there(&self, lane: Lane, fresh: Duration) -> Result<Seen, ()> {
    let narrow = lane == Lane::Narrow;
    let file = self.data_root.join(ANSWER_DIR).join(format!(
      "{}-{}.json",
      self.settings.label(),
      if narrow { "narrow" } else { "wide" }
    ));
    let share = fresh.min(Duration::from_secs(LANES.connection.share_seconds)).as_millis();
    let kept: Option<KeptSeen> =
      std::fs::read(&file).ok().and_then(|text| serde_json::from_slice(&text).ok());

    if let Some(kept) = kept.filter(|kept| {
      kept.under == self.asked_under()
        && u128::try_from(now_ms() - kept.seen.asked_at).is_ok_and(|age| age < share)
    }) {
      return Ok(kept.seen);
    }

    let asked_at = now_ms();
    let flag = if narrow { " --narrow" } else { "" };
    let done = self
      .ran_there(&format!("{} status --fill{flag}", self.settings.testbed))
      .map_err(drop)?;
    let loaded = done.status.code() == Some(i32::from(LOADED_EXIT_CODE));
    let fill = match done.status.code() {
      Some(0) => Fill::read(&String::from_utf8_lossy(&done.stdout)).ok_or(())?,
      Some(_) if loaded => Fill {
        taken: 1,
        seats: 1,
        memory: None,
        holds: false,
      },
      _ => return Err(()),
    };
    let floor = self.settings.disk_floor_bytes();
    let disk_room = self.disk_free().map_or(true, |disks| {
      self.keep_disk_room(&disks);
      disks.iter().all(|(_, disk)| disk.as_ref().is_none_or(|disk| disk.free_bytes >= floor))
    });
    // A call let go says nothing of the machine, its disks included.
    if self.let_go.raised() {
      return Err(());
    }

    let seen = Seen {
      taken: fill.taken,
      seats: fill.seats,
      memory: fill.memory,
      disk_room,
      loaded,
      asked_at,
    };
    let keep = KeptSeen {
      under: self.asked_under(),
      seen: seen.clone(),
    };

    if let Ok(text) = serde_json::to_vec(&keep) {
      let beside = file.with_extension("json.tmp");
      let _ = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&beside, text))
        .and_then(|()| std::fs::rename(&beside, &file));
    }

    Ok(seen)
  }

  fn answer_file(&self) -> PathBuf {
    self.data_root.join(ANSWER_DIR).join(format!("{}.json", self.settings.label()))
  }

  fn answer_lock(&self) -> Option<HeldLock> {
    let numbers = &LANES.connection;
    let locks = self.data_root.join("locks");
    let poll = Duration::from_millis(numbers.share_poll_milliseconds).min(Stop::look_every());
    let deadline = now_ms() + i64::try_from(numbers.share_wait_seconds).unwrap_or(i64::MAX / 2000) * 1000;
    let mut wait_on = |_: Option<&str>| {
      (!self.let_go.raised() && now_ms() < deadline).then(|| now_ms() + poll.as_millis() as i64)
    };
    let wait = LockWait {
      holder: format!("asking {} for its status ({})", self.settings.label(), std::process::id()),
      wait_on: Some(&mut wait_on),
      poll: Some(poll),
      ..LockWait::default()
    };

    std::fs::create_dir_all(&locks).ok()?;
    take_lock(&locks.join(format!("placed-state-{}.lock", self.settings.label())), 0.0, wait)
  }

  fn asked_under(&self) -> AskedUnder {
    AskedUnder {
      destination: self.settings.destination().to_owned(),
      ssh: self.settings.ssh.clone(),
      testbed: self.settings.testbed.clone(),
      cargo_target: self.settings.cargo_target.clone(),
      disk_paths: self.settings.disk_paths.clone(),
    }
  }

  // The kept answer where it was asked under these settings within the policy's share time.
  fn kept_answer(&self) -> Option<Answer> {
    let kept: Kept = serde_json::from_slice(&std::fs::read(self.answer_file()).ok()?).ok()?;
    let age = chrono::Utc::now().timestamp_millis().checked_sub(kept.answered_at)?;
    let share = Duration::from_secs(LANES.connection.share_seconds).as_millis();
    let fresh = u128::try_from(age).is_ok_and(|age| age < share);

    (fresh && kept.under == self.asked_under()).then_some(kept.answer)
  }

  // Written beside and renamed over, so a reader never meets half an answer; one not written is asked again.
  fn keep(&self, answer: &Answer) {
    let file = self.answer_file();
    let beside = file.with_extension("json.tmp");
    let kept = Kept {
      answered_at: chrono::Utc::now().timestamp_millis(),
      under: self.asked_under(),
      answer: answer.clone(),
    };
    let Ok(text) = serde_json::to_vec(&kept) else { return };
    let _ = file
      .parent()
      .map_or(Ok(()), std::fs::create_dir_all)
      .and_then(|()| std::fs::write(&beside, text))
      .and_then(|()| std::fs::rename(&beside, &file));
  }

  // One connection asks everything `status` shows of the machine.
  fn asked_answer(&self) -> Answer {
    let testbed = &self.settings.testbed;
    let line = format!(
      "{}; echo {RELEASE_MARK}; cat {}; echo {FREE_MARK}; {testbed} status --free; echo {CODE_MARK}$?; \
       {testbed} status --fill; echo {STATUS_MARK}; {PLACED_VARIABLE}=1 {testbed} status --json",
      self.disks_line(),
      far_path(&self.far_built_from_file())
    );
    let read = tried(&self.pauses, Some(self.ask_within), SSH_BROKE, &self.let_go, || {
      output(self.ssh().arg(&line), None, &self.let_go)
    });
    // `ssh` ends with 255 of its own where it could not reach the machine; any other end is the machine's answer.
    let reached = read.as_ref().is_ok_and(|done| done.status.code() != Some(255));
    let out = read
      .as_ref()
      .ok()
      .filter(|_| reached)
      .map(|done| String::from_utf8_lossy(&done.stdout).into_owned())
      .unwrap_or_default();
    let opened = |mark: &str| format!("{mark}\n");
    let (disks, rest) = out.split_once(&opened(RELEASE_MARK)).unwrap_or_default();
    let (release, rest) = rest.split_once(&opened(FREE_MARK)).unwrap_or((rest, ""));
    let (_, rest) = rest.split_once(CODE_MARK).unwrap_or_default();
    let (code, rest) = rest.split_once('\n').unwrap_or_default();
    let (fill, status) = rest.split_once(&opened(STATUS_MARK)).unwrap_or_default();
    let fill = Fill::read(fill);

    Answer {
      reached,
      said: (!reached).then(|| said(&read)),
      release: Some(release.trim().to_owned()).filter(|commit| !commit.is_empty()),
      disks: if reached {
        self
          .disks_read(disks)
          .into_iter()
          .filter_map(|(path, disk)| disk.map(|disk| (path, disk)))
          .collect()
      } else {
        Vec::new()
      },
      free_code: code.trim().parse().ok(),
      taken: fill.map(|fill| fill.taken),
      seats: fill.map(|fill| fill.seats),
      running: running_in(status),
    }
  }
}
