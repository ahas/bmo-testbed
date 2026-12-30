//! A heavy command run in the machine's turn and run again where the kernel killed a process in a group it
//! stands in for want of memory, not at a ceiling it met (docs/testbed.md, 「Memory」). The
//! Cargo verb runs every compiling command so, as does a declared check step that asks for it. Each ends
//! on a line saying how long it waited and how long it ran.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::short_run::Invocation;
use crate::silence::{HUNG_EXIT_CODE, Waited, speak_for_holder};
use crate::step_fence::{RUN_MARK, STEP_MARK, StepFence};
use crate::stop::Stop;
use crate::turn::{
  Env, Lane, NOT_RUN_EXIT_CODE, Race, TestbedTurn, TurnAsk, record_turn_times, take_turn_moving,
  times_words,
};

/// How the wait for memory is paced, and how many runs a command is given.
#[derive(Clone, Copy, Debug)]
pub struct MemoryLimits {
  /// How long a killed command waits before it looks at the memory at all.
  pub settle: Duration,
  /// How much memory has to be available before a killed command runs again.
  pub needed_bytes: u64,
  /// How often it looks, and how often it says it is still waiting.
  pub poll: Duration,
  pub notice: Duration,
  /// Runs in all, the first included.
  pub runs: u32,
}

impl Default for MemoryLimits {
  /// The limits the policy keeps to.
  fn default() -> Self {
    let limits = &LANES.memory_limits;

    Self {
      settle: Duration::from_secs(limits.settle_seconds),
      needed_bytes: limits.needed_gigabytes << 30,
      poll: Duration::from_secs(limits.poll_seconds),
      notice: Duration::from_secs(limits.notice_seconds),
      runs: limits.runs,
    }
  }
}

/// How one run of the command ended: its exit code, or the signal that ended it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunEnd {
  pub code: Option<i32>,
  pub signal: Option<i32>,
}

impl RunEnd {
  pub fn passed(self) -> bool {
    self.code == Some(0)
  }

  /// The code a caller ends on: the run's own, or 1 where a signal ended it.
  pub fn exit_code(self) -> u8 {
    self.code.and_then(|code| u8::try_from(code).ok()).unwrap_or(1)
  }

  /// How it ended, as a line names it: its exit code, or the signal that ended it.
  pub fn words(self) -> String {
    let said = &LANES.memory;

    match (self.signal, self.code) {
      (Some(signal), _) => fill_marks(&said.signal, &[("signal", &signal.to_string())]),
      (None, code) => fill_marks(&said.exit, &[("code", &code.unwrap_or(1).to_string())]),
    }
  }
}

impl From<&Waited> for RunEnd {
  /// A watched run: the hung code where it was ended as hung, its status otherwise.
  fn from(waited: &Waited) -> Self {
    match (&waited.hung, waited.status) {
      (Some(_), _) | (None, None) => Self {
        code: waited.code(),
        signal: None,
      },
      (None, Some(status)) => Self::from(status),
    }
  }
}

impl From<std::process::ExitStatus> for RunEnd {
  fn from(status: std::process::ExitStatus) -> Self {
    use std::os::unix::process::ExitStatusExt as _;

    Self {
      code: status.code(),
      signal: status.signal(),
    }
  }
}

/// A control group with a memory ceiling, and how often its own usage has reached that ceiling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryFence {
  pub cgroup: String,
  pub ceiling_bytes: u64,
  pub ceiling_reached: u64,
}

/// What the command stands on, each a seam a test fills.
pub trait HeavyHands {
  /// The command, as the lines about it name it.
  fn what(&self) -> String;
  /// The machine's turn, with whatever waiting it says on the way.
  fn take_turn(&mut self) -> TestbedTurn;
  /// One run of the command, inside the turn it is handed.
  fn run(&mut self, turn: &TestbedTurn) -> RunEnd;
  /// The ceilings and kill counts the command's runs are judged by, as they stand now.
  fn standing(&self) -> Standing;
  /// The memory available now; none where the machine does not say.
  fn available_bytes(&self) -> Option<u64>;
  fn sleep(&mut self, how_long: Duration);
  /// Seconds on a clock that only moves forward.
  fn now(&self) -> f64;
  fn say(&mut self, line: &str);
  /// Where the wait for the turn and the run after it are written down, for a caller that reads them.
  fn record(&mut self, waited_seconds: f64, ran_seconds: f64);
  /// Whether the run was told to stop, so no further run is given to it.
  fn stopped(&self) -> bool {
    false
  }
}

// The kernel's own listings under /proc are lines of a name and a number, a shape of their own that no
// library reads; a line is found by its name and its first number taken.
pub fn proc_number(file: &Path, name: &str) -> Option<u64> {
  let text = std::fs::read_to_string(file).ok()?;

  text.lines().find_map(|line| {
    let mut words = line.split(|c: char| c.is_whitespace() || c == ':').filter(|word| !word.is_empty());

    (words.next() == Some(name)).then(|| words.next()?.parse().ok())?
  })
}

/// The kernel's count of out-of-memory kills since boot.
pub fn machine_oom_kills() -> Option<u64> {
  proc_number(Path::new("/proc/vmstat"), "oom_kill")
}

/// The memory available now.
pub fn machine_available_bytes() -> Option<u64> {
  proc_number(Path::new("/proc/meminfo"), "MemAvailable").map(|kilobytes| kilobytes * 1024)
}

/// Where the kernel lays its control groups out as folders.
pub const CGROUP_ROOT: &str = "/sys/fs/cgroup";

/// This process's control group, its path under the hierarchy.
// The unified hierarchy's line of /proc/self/cgroup is its id, an empty list of controllers and the group's
// path, colon to colon; the path is everything after the second colon.
pub fn own_cgroup() -> Option<String> {
  let text = std::fs::read_to_string("/proc/self/cgroup").ok()?;

  text.lines().find_map(|line| line.strip_prefix("0::")).map(str::to_owned)
}

// The group and every group above it that has a ceiling, each with its own count of reaching it: the local
// `oom` event, which only that group's ceiling raises. Its `oom_kill` is no such sign, since a kill of the whole
// machine's shortage counts in the victim's group as well.
fn fences_up_from(group: &str) -> Vec<MemoryFence> {
  Path::new(group)
    .ancestors()
    .filter(|group| !matches!(group.to_str(), Some("/" | "")))
    .filter_map(|group| read_fence(Path::new(CGROUP_ROOT), &group.to_string_lossy()))
    .collect()
}

/// The group at `group`, its path under the hierarchy laid out at `root`, as a fence: its ceiling and its own
/// count of reaching it. None where it has no ceiling or no longer stands.
pub fn read_fence(root: &Path, group: &str) -> Option<MemoryFence> {
  let dir = root.join(group.trim_start_matches('/'));
  let ceiling_bytes = std::fs::read_to_string(dir.join("memory.max")).ok()?.trim().parse().ok()?;
  let ceiling_reached = proc_number(&dir.join("memory.events.local"), "oom")?;

  Some(MemoryFence {
    cgroup: group.to_owned(),
    ceiling_bytes,
    ceiling_reached,
  })
}

/// The fence whose own ceiling was reached between the two readings, or none.
pub fn fence_reached<'a>(before: &[MemoryFence], after: &'a [MemoryFence]) -> Option<&'a MemoryFence> {
  after.iter().find(|fence| {
    before
      .iter()
      .find(|one| one.cgroup == fence.cgroup)
      .is_some_and(|earlier| fence.ceiling_reached > earlier.ceiling_reached)
  })
}

/// A group a command may stand in, and the kernel's count of the processes of that group itself it killed for
/// want of memory, those of the groups under it left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnGroup {
  pub cgroup: String,
  /// None where the count cannot be read.
  pub kills: Option<u64>,
  /// Whether the command stands, or has stood, in it.
  pub holds: bool,
}

impl OwnGroup {
  /// The group at `cgroup` under the hierarchy laid out at `root`.
  pub fn read(root: &Path, cgroup: &str, holds: bool) -> Self {
    let events = root.join(cgroup.trim_start_matches('/')).join("memory.events.local");

    Self {
      cgroup: cgroup.to_owned(),
      kills: proc_number(&events, "oom_kill"),
      holds,
    }
  }

  // A scope the testbed started for one run or step alone; every other group is shared with others.
  fn dedicated(&self) -> bool {
    let name = self.cgroup.rsplit('/').next().unwrap_or_default();

    name.ends_with(".scope") && [RUN_MARK, STEP_MARK].iter().any(|mark| name.starts_with(mark))
  }
}

/// What a command's runs are judged by, read before and after each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Standing {
  /// The ceilings of the groups the command may stand in and of the groups above them.
  pub ceilings: Vec<MemoryFence>,
  pub groups: Vec<OwnGroup>,
  /// The whole machine's count of out-of-memory kills.
  pub machine_kills: Option<u64>,
}

impl Standing {
  /// The standing of a command started into `fence`, or beside this process where it has none or did not get
  /// into it. This process's own group is read either way, so a command that misses its fence during a run has
  /// a count from before it.
  pub fn read(fence: Option<&StepFence>) -> Self {
    let root = Path::new(CGROUP_ROOT);
    let fenced = fence.map(|fence| fence.group.as_str());
    let own = own_cgroup();
    let beside = fence.is_none_or(StepFence::missed);

    Self {
      ceilings: fenced.into_iter().chain(own.as_deref()).flat_map(fences_up_from).collect(),
      groups: fenced
        .map(|group| OwnGroup::read(root, group, true))
        .into_iter()
        .chain(own.map(|group| OwnGroup::read(root, &group, beside)))
        .collect(),
      machine_kills: machine_oom_kills(),
    }
  }

  // The groups holding the command now, each with its count at `before` and now.
  fn counted<'a>(
    &'a self,
    before: &'a Self,
  ) -> impl Iterator<Item = (&'a OwnGroup, Option<(u64, u64)>)> + 'a {
    self.groups.iter().filter(|group| group.holds).map(|group| {
      let earlier = before.groups.iter().find(|one| one.cgroup == group.cgroup).and_then(|one| one.kills);

      (group, earlier.zip(group.kills))
    })
  }

  // The groups holding the command in which a process was killed since `before`.
  fn struck<'a>(&'a self, before: &'a Self) -> impl Iterator<Item = &'a OwnGroup> + 'a {
    self
      .counted(before)
      .filter(|(_, counts)| counts.is_some_and(|(earlier, now)| now > earlier))
      .map(|(group, _)| group)
  }
}

/// The ceiling that ended a run between the two readings: that of a group holding the command, or of one above
/// such a group only where a process of that group was killed, since others share the one above.
pub fn ceiling_met<'a>(before: &Standing, after: &'a Standing) -> Option<&'a MemoryFence> {
  after.ceilings.iter().find(|fence| {
    let held = after.groups.iter().any(|group| group.holds && group.cgroup == fence.cgroup);
    let above_struck =
      after.struck(before).any(|group| Path::new(&group.cgroup).starts_with(&fence.cgroup));

    (held || above_struck) && fence_reached(&before.ceilings, std::slice::from_ref(*fence)).is_some()
  })
}

/// Whose process a failed run's kill for want of memory ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kill {
  /// No kill is taken to have touched the run.
  None,
  /// One of the command's own, in a scope the testbed started for it alone.
  Own,
  /// One of the command's or another's, which the counts do not tell apart.
  Unknown,
}

/// What a run is taken for, by the counts read before and after it. The kill may land on a process the command
/// started rather than the command itself, and the command then fails with a code of its own rather than the
/// signal. A passed run is taken for none, and so is a run ended as hung, which would hang again.
pub fn judge_kill(run: RunEnd, before: &Standing, after: &Standing) -> Kill {
  if run.passed() || run.code == Some(i32::from(HUNG_EXIT_CODE)) {
    return Kill::None;
  }

  if after.struck(before).any(OwnGroup::dedicated) {
    return Kill::Own;
  }

  let unread =
    after.counted(before).next().is_none() || after.counted(before).any(|(_, counts)| counts.is_none());
  let machine_rose =
    matches!((before.machine_kills, after.machine_kills), (Some(before), Some(after)) if after > before);

  if after.struck(before).next().is_some() || (unread && machine_rose) {
    Kill::Unknown
  } else {
    Kill::None
  }
}

/// Bytes as a line names them, in gigabytes to one decimal.
pub fn gigabytes(bytes: u64) -> String {
  format!("{:.1} GB", bytes as f64 / f64::from(1u32 << 30))
}

// What a line says, opened by the mark.
fn say(hands: &mut dyn HeavyHands, line: &str) {
  hands.say(&format!("{} {line}", LANES.memory.mark));
}

// After a kill: a settling pause, then a wait until enough memory is available, however long that takes, said
// now and again while it goes on.
fn wait_for_memory(hands: &mut dyn HeavyHands, limits: &MemoryLimits) {
  let said = &LANES.memory;
  let what = hands.what();

  hands.sleep(limits.settle);

  let started = hands.now();
  let mut next_notice = started + limits.notice.as_secs_f64();

  while !hands.stopped() {
    let Some(available) = hands.available_bytes() else {
      say(hands, &fill_marks(&said.unread, &[("what", &what)]));

      return;
    };

    if available >= limits.needed_bytes {
      say(
        hands,
        &fill_marks(&said.freed, &[("what", &what), ("available", &gigabytes(available))]),
      );

      return;
    }

    if hands.now() >= next_notice {
      let minutes = ((hands.now() - started) / 60.0).round().to_string();

      say(
        hands,
        &fill_marks(
          &said.short,
          &[("what", &what), ("available", &gigabytes(available)), ("minutes", &minutes)],
        ),
      );
      next_notice += limits.notice.as_secs_f64();
    }

    hands.sleep(limits.poll);
  }
}

/// The command, run in its turn and run again after each out-of-memory kill until the runs are spent. Answers
/// the exit code the caller ends on, `on_pass` run inside the turn once a run has passed; a turn not had runs
/// nothing and answers the testbed's code for it. A run a signal ended, which nothing took for a memory kill,
/// says so on a line before the code it ends on.
pub fn run_in_turn(hands: &mut dyn HeavyHands, limits: &MemoryLimits, on_pass: &mut dyn FnMut()) -> u8 {
  let said = &LANES.memory;
  let what = hands.what();
  let turn = hands.take_turn();

  match &turn {
    TestbedTurn::Queued { .. } => {
      say(hands, &fill_marks(&said.not_run, &[("what", &what), ("turn", &turn.words())]));

      return NOT_RUN_EXIT_CODE;
    }
    // Nothing runs or is said here; the caller ends on what the other side answers.
    TestbedTurn::Moved { .. } => return NOT_RUN_EXIT_CODE,
    TestbedTurn::Own { waited_seconds, .. } if waited_seconds.round() > 0.0 => {
      let seconds = waited_seconds.round().to_string();

      say(hands, &fill_marks(&said.took, &[("what", &what), ("seconds", &seconds)]));
    }
    _ => {}
  }

  let started = hands.now();
  let code = runs(hands, &turn, limits, on_pass);
  let ran = hands.now() - started;
  let waited = turn.waited_seconds();

  say(
    hands,
    &fill_marks(&said.times, &[("what", &what), ("times", &times_words(waited, ran))]),
  );
  hands.record(waited, ran);
  drop(turn);

  code
}

// The runs inside a turn had: the first, and one more after each kill for want of memory.
fn runs(
  hands: &mut dyn HeavyHands,
  turn: &TestbedTurn,
  limits: &MemoryLimits,
  on_pass: &mut dyn FnMut(),
) -> u8 {
  let said = &LANES.memory;
  let what = hands.what();
  let runs = limits.runs.to_string();

  // Whether every kill so far was of a process of this command.
  let mut all_own = true;

  for run in 1.. {
    let before = hands.standing();
    let done = hands.run(turn);

    // A run the machine ended says nothing of how long its command takes.
    if (done.signal.is_some() || done.exit_code() == NOT_RUN_EXIT_CODE)
      && let Some(timing) = turn.timing()
    {
      timing.spoil();
    }

    if done.passed() {
      on_pass();

      return 0;
    }

    let after = hands.standing();

    // A ceiling is looked at first: its own count says it was met even where no kill count can be read or moved,
    // and such a run would meet it again.
    if let Some(fence) = ceiling_met(&before, &after) {
      if let Some(timing) = turn.timing() {
        timing.spoil();
      }

      let line = fill_marks(
        &said.fenced,
        &[
          ("what", &what),
          ("end", &done.words()),
          ("ceiling", &gigabytes(fence.ceiling_bytes)),
          ("fence", &fence.cgroup),
        ],
      );

      say(hands, &line);

      return done.exit_code();
    }

    let kill = judge_kill(done, &before, &after);

    if kill == Kill::None {
      if done.signal.is_some() {
        let code = done.exit_code().to_string();

        say(
          hands,
          &fill_marks(&said.killed, &[("what", &what), ("end", &done.words()), ("code", &code)]),
        );
      }

      return done.exit_code();
    }

    all_own &= kill == Kill::Own;

    if let Some(timing) = turn.timing() {
      timing.spoil();
    }

    if run >= limits.runs {
      let whose = if all_own { &said.whose_own } else { &said.whose_unknown };
      let line = if limits.runs == 1 { &said.once } else { &said.spent };

      say(hands, &fill_marks(line, &[("what", &what), ("whose", whose), ("runs", &runs)]));

      return 1;
    }

    let whose = if kill == Kill::Own { &said.whose_own } else { &said.whose_unknown };
    let line = fill_marks(
      &said.again,
      &[
        ("what", &what),
        ("end", &done.words()),
        ("whose", whose),
        ("run", &run.to_string()),
        ("runs", &runs),
      ],
    );

    say(hands, &line);
    wait_for_memory(hands, limits);

    if hands.stopped() {
      return NOT_RUN_EXIT_CODE;
    }
  }

  unreachable!("the runs end inside the loop")
}

/// The machine's own hands for a command of `lane`: its turn taken with the waiting said on standard error
/// under the mark, the machine's memory and the command's standing read, and each run started by `start`, handed
/// the turn it runs under, whose variable a command started under it carries and whose share of the width it
/// runs on.
pub struct MachineHands<'a> {
  pub what: String,
  pub lane: Lane,
  pub checkout: String,
  pub env: Env,
  /// The words the command runs and the folder they run in, where their test files may show it to be short.
  pub invocation: Option<Invocation>,
  pub start: &'a mut dyn FnMut(&TestbedTurn) -> RunEnd,
  /// The fence the command is started into, which this process does not stand in: a check step's own.
  pub command_fence: Option<&'a StepFence>,
  /// Gives up the wait for the turn, and any run after it, once raised.
  pub stop: Stop,
  /// Settled for here once the turn is had; settled for there, the wait is given up and nothing runs here.
  pub race: Race,
  started: Instant,
}

impl<'a> MachineHands<'a> {
  pub fn new(
    what: String,
    lane: Lane,
    checkout: String,
    env: Env,
    start: &'a mut dyn FnMut(&TestbedTurn) -> RunEnd,
  ) -> Self {
    Self {
      what,
      lane,
      checkout,
      env,
      invocation: None,
      start,
      command_fence: None,
      stop: Stop::default(),
      race: Race::default(),
      started: Instant::now(),
    }
  }
}

impl HeavyHands for MachineHands<'_> {
  fn what(&self) -> String {
    self.what.clone()
  }

  fn take_turn(&mut self) -> TestbedTurn {
    let say = |line: &str| eprintln!("{} {line}", LANES.memory.mark);

    let ask = TurnAsk {
      command: self.what.clone(),
      invocation: self.invocation.clone(),
      lane: self.lane,
      say: &say,
      path: None,
      env: self.env.clone(),
      checkout: self.checkout.clone(),
      poll: None,
      notice_seconds: None,
    };

    take_turn_moving(&ask, &self.stop, &self.race)
  }

  fn run(&mut self, turn: &TestbedTurn) -> RunEnd {
    (self.start)(turn)
  }

  fn standing(&self) -> Standing {
    Standing::read(self.command_fence)
  }

  fn available_bytes(&self) -> Option<u64> {
    machine_available_bytes()
  }

  // A wait for memory is no silence: each pause ends by telling the holder above that the command still stands.
  fn sleep(&mut self, how_long: Duration) {
    std::thread::sleep(how_long);
    speak_for_holder();
  }

  fn now(&self) -> f64 {
    self.started.elapsed().as_secs_f64()
  }

  fn say(&mut self, line: &str) {
    eprintln!("{line}");
  }

  fn stopped(&self) -> bool {
    self.stop.raised()
  }

  fn record(&mut self, waited_seconds: f64, ran_seconds: f64) {
    record_turn_times(&self.env, &self.what, self.lane, waited_seconds, ran_seconds, None);
  }
}
