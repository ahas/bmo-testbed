//! The watching side of `backup drill` (docs/backup.md, 「The restore drill」): the drill runs as a worker of
//! this process, in a control group of its own that is frozen while it gives way and killed however it ends.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use bmo_testbed_backup::give_way::{GiveWay, Readings, Reason};
use bmo_testbed_backup::outcome::Voice;
use bmo_testbed_backup::policy::BACKUP;
use bmo_testbed_backup::settings::Plan;
use bmo_testbed_core::memory::{CGROUP_ROOT, own_cgroup};
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::hold::{Answered, ask};

/// The minutes a full computer may hold the drill, over the policy's.
const FULL_MINUTES: &str = "BMO_TESTBED_DRILL_FULL_MINUTES";

/// The drill's worker run to its end, giving way while asked to; why it could not be run where it could not.
pub fn watch(plan: &Plan, env: &Env, data_root: &Path, say: &mut dyn Voice) -> Result<ExitStatus, String> {
  let mut looker = Looker::new(plan, env, data_root)?;
  let group = match Group::make() {
    Ok(group) => Some(group),
    Err(why) => {
      say.line(&fill_shown(&BACKUP.words.drill_no_group, &[("why", &why)]));
      None
    }
  };
  let pace = Duration::from_secs(BACKUP.numbers.give_way_look_seconds);

  while looker.look(say) {
    std::thread::sleep(pace);
  }

  let ended = run_worker(group.as_ref(), pace, &mut looker, say);

  if let Some(group) = &group {
    group.end();
  }

  ended
}

// The worker started, in the group where there is one, and waited for, the group frozen or not by a look
// every `pace`.
fn run_worker(
  group: Option<&Group>,
  pace: Duration,
  looker: &mut Looker<'_>,
  say: &mut dyn Voice,
) -> Result<ExitStatus, String> {
  let mut command = Command::new("/proc/self/exe");

  command.args(["backup", "drill", "--worker"]);

  if let Some(group) = group {
    group.take(&mut command)?;
  }

  let mut child = command.spawn().map_err(|why| {
    fill_shown(&BACKUP.words.unstarted, &[("what", &"the drill's worker"), ("why", &why)])
  })?;
  let (ended, hears) = mpsc::channel();

  std::thread::spawn(move || ended.send(child.wait()));

  loop {
    match hears.recv_timeout(pace) {
      Ok(status) => return status.map_err(|why| why.to_string()),
      Err(RecvTimeoutError::Disconnected) => {
        return Err("the wait for the drill's worker was lost".to_owned());
      }
      Err(RecvTimeoutError::Timeout) => {
        if let Some(group) = group
          && let Err(why) = group.freeze(looker.look(say))
        {
          say.failure(&why);
        }
      }
    }
  }
}

// What one run's looks go by.
struct Looker<'a> {
  judge: GiveWay,
  began: Instant,
  own: String,
  command: Option<&'a str>,
  data_root: &'a Path,
  runtime: tokio::runtime::Runtime,
  unknown_said: bool,
  held_since: Option<Instant>,
}

impl<'a> Looker<'a> {
  fn new(plan: &'a Plan, env: &Env, data_root: &'a Path) -> Result<Self, String> {
    let minutes = |count: u64| Duration::from_secs(count.saturating_mul(60));
    let full = env
      .get(FULL_MINUTES)
      .and_then(|set| set.parse().ok())
      .unwrap_or(BACKUP.numbers.full_hold_minutes);
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .map_err(|why| why.to_string())?;

    Ok(Self {
      judge: GiveWay::new(minutes(plan.drill_hold_minutes), minutes(full)),
      began: Instant::now(),
      own: own_cgroup().unwrap_or_default(),
      command: plan.drill_hold.as_deref(),
      data_root,
      runtime,
      unknown_said: false,
      held_since: None,
    })
  }

  // Whether the hold command says to wait; one that answers neither way holds nothing, said once.
  fn talking(&mut self, say: &mut dyn Voice) -> bool {
    let Some(command) = self.command else {
      return false;
    };
    let bound = Duration::from_secs(DEPLOY.numbers.hold_ask_seconds);

    match self.runtime.block_on(ask(command, self.data_root, bound)) {
      Answered::Free => false,
      Answered::Holds(_) => true,
      Answered::Unknown(why) => {
        if !self.unknown_said {
          self.unknown_said = true;
          say.line(&fill_shown(&BACKUP.words.drill_hold_unknown, &[("why", &why)]));
        }

        false
      }
    }
  }

  // One look: whether the drill stands still now, a change of that said with its reason.
  fn look(&mut self, say: &mut dyn Voice) -> bool {
    let words = &BACKUP.words;
    let talk = self.talking(say);
    let reason = self.judge.look(self.began.elapsed(), &Readings::of_machine(&self.own, talk));

    match (reason, self.held_since) {
      (Some(reason), None) => {
        let why = match reason {
          Reason::Talk => &words.drill_held_talk,
          Reason::Full => &words.drill_held_full,
        };

        self.held_since = Some(Instant::now());
        say.line(&fill_shown(&words.drill_held, &[("why", why)]));
      }
      (None, Some(since)) => {
        self.held_since = None;
        say.line(&fill_shown(&words.drill_released, &[("seconds", &since.elapsed().as_secs())]));
      }
      _ => {}
    }

    reason.is_some()
  }
}

// The worker's own group under the one this process was started in, which it alone stood in.
struct Group {
  work: PathBuf,
}

fn write(path: &Path, value: &str) -> Result<(), String> {
  OpenOptions::new()
    .write(true)
    .open(path)
    .and_then(|mut file| file.write_all(value.as_bytes()))
    .map_err(|why| format!("{}: {why}", path.display()))
}

fn processes(group: &Path) -> Result<Vec<u32>, String> {
  let file = group.join("cgroup.procs");
  let text = std::fs::read_to_string(&file).map_err(|why| format!("{}: {why}", file.display()))?;

  Ok(text.lines().filter_map(|line| line.parse().ok()).collect())
}

impl Group {
  // This process moved into `watch` and `work` made beside it, held to the policy's memory ceiling.
  fn make() -> Result<Self, String> {
    let own = own_cgroup().ok_or("no control group is read")?;
    let own = Path::new(CGROUP_ROOT).join(own.trim_start_matches('/'));

    if processes(&own)? != [std::process::id()] {
      return Err(format!("{} holds other processes", own.display()));
    }

    let watch = own.join("watch");
    let work = own.join("work");

    for group in [&watch, &work] {
      std::fs::create_dir(group).map_err(|why| format!("{}: {why}", group.display()))?;
    }

    write(&watch.join("cgroup.procs"), &std::process::id().to_string())?;
    write(&own.join("cgroup.subtree_control"), "+memory")?;
    write(&work.join("memory.high"), &BACKUP.numbers.work_memory_high_bytes.to_string())?;
    Ok(Self { work })
  }

  // The command's process moves itself in before it runs, so nothing it starts is ever outside.
  fn take(&self, command: &mut Command) -> Result<(), String> {
    let file = self.work.join("cgroup.procs");
    let mut procs: File = OpenOptions::new()
      .write(true)
      .open(&file)
      .map_err(|why| format!("{}: {why}", file.display()))?;

    // SAFETY: the closure only writes to a file opened before the fork, which allocates nothing.
    unsafe {
      command.pre_exec(move || procs.write_all(b"0"));
    }

    Ok(())
  }

  fn freeze(&self, frozen: bool) -> Result<(), String> {
    write(&self.work.join("cgroup.freeze"), if frozen { "1" } else { "0" })
  }

  // Everything still in the group killed, frozen or not, and waited for until it has gone.
  fn end(&self) {
    if write(&self.work.join("cgroup.kill"), "1").is_err() {
      return;
    }

    while processes(&self.work).is_ok_and(|left| !left.is_empty()) {
      std::thread::sleep(Duration::from_millis(BACKUP.numbers.server_start_poll_milliseconds));
    }
  }
}
