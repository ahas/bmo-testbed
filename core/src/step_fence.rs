//! The fence a check step runs in (docs/checks.md, 「The static check」): a transient scope of its own, which
//! the user's service manager starts around a keeper the step holds, and which the step's command moves
//! itself into before it executes, or where it may not, as from a login session's scope, is moved into by the
//! manager while it waits to execute. The command and everything it starts then count against the scope's own
//! ceiling, never against the unit the step's caller stands in.

use std::ffi::CString;
use std::io::{Read as _, Write as _};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::fence::{FenceLimits, FenceSeams, LiveFence, attach_call, start_scope, user_bus_refusal};
use crate::memory::{CGROUP_ROOT, MemoryFence, fence_reached, gigabytes, read_fence};
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::policy::static_check::STATIC_CHECK;

/// The slice every step's fence runs in, one of this repository's `units/` (docs/deploy.md, 「The slices」).
pub const CHECK_SLICE: &str = "bmo-check.slice";

/// The start of the name of every step's scope.
pub const STEP_MARK: &str = "bmo-check-";

/// The start of the name of the scope a testbed run stands in.
pub const RUN_MARK: &str = "bmo-run-";

// The keeper's script, given the scope's name and the cgroup root: it waits for the pipe its holder keeps to end,
// which happens only where the holder died without ending it, then kills everything in its own group, that
// group's name checked first, since a keeper never moved stands in the holder's caller's group. It ignores TERM,
// so whoever ends a run whole cannot end it before it has ended its group.
const KEEPER: &str = r#"
trap '' TERM
while read -r _; do :; done
read -r own < /proc/self/cgroup
own=${own#0::}
case $own in
  */"$1") echo 1 > "$2$own/cgroup.kill" ;;
esac
"#;

/// The scope of the `count`th fence the process `pid` opened.
pub fn step_unit(pid: u32, count: u64) -> String {
  format!("{STEP_MARK}{pid}-{count}.scope")
}

/// What a step's fence holds it to, as the policy keeps it.
pub fn step_limits() -> FenceLimits {
  let ceilings = &STATIC_CHECK.fence;

  FenceLimits {
    memory_gb: ceilings.memory_gb,
    swap_gb: ceilings.swap_gb,
    tasks: ceilings.tasks,
  }
}

/// A step's scope, standing while the step holds it: the keeper it was started around is ended when it goes.
pub struct StepFence {
  pub unit: String,
  /// The scope's control group, by its path under the cgroup root.
  pub group: String,
  procs: CString,
  opened: Option<MemoryFence>,
  keeper: Child,
  // Whether a command started here was ever left outside the scope.
  missed: AtomicBool,
  // The environment the manager is asked in, and whether a command tries to move itself before it is moved.
  env: Vec<(String, String)>,
  moves_itself: bool,
}

impl StepFence {
  /// A scope of its own, started around a keeper this process holds, or why none could be had.
  pub fn open(limits: FenceLimits, seams: &mut dyn FenceSeams) -> Result<Self, String> {
    static OPENED: AtomicU64 = AtomicU64::new(0);

    let env = seams.env();

    if let Some(refused) = user_bus_refusal(&env) {
      return Err(refused);
    }

    let unit = step_unit(seams.pid(), OPENED.fetch_add(1, Ordering::Relaxed));
    // The keeper reads a pipe this process holds, and stands in a process group of its own, so a kill of this
    // process's group leaves it to end what the scope holds.
    let mut keeper = Command::new("sh")
      .args(["-c", KEEPER, "keeper", &unit, CGROUP_ROOT])
      .process_group(0)
      .stdin(Stdio::piped())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .spawn()
      .map_err(|why| why.to_string())?;
    let group = match start_scope(&unit, CHECK_SLICE, keeper.id(), limits, &env, seams) {
      Ok(group) => group,
      Err(why) => {
        let _ = keeper.kill();
        let _ = keeper.wait();

        return Err(why);
      }
    };
    let procs = Path::new(CGROUP_ROOT).join(group.trim_start_matches('/')).join("cgroup.procs");

    Ok(Self {
      procs: CString::new(procs.to_string_lossy().into_owned()).map_err(|why| why.to_string())?,
      opened: read_fence(Path::new(CGROUP_ROOT), &group),
      unit,
      group,
      keeper,
      missed: AtomicBool::new(false),
      moves_itself: seams.moves_itself(),
      env,
    })
  }

  /// Opens one on the machine's own manager, saying on standard error why none could be had.
  pub fn open_for(name: &str) -> Option<Self> {
    Self::open(step_limits(), &mut LiveFence).map_err(|why| say_none(name, &why)).ok()
  }

  /// `command` started inside the scope, born there: it moves itself in before it executes, and where it may not,
  /// it waits while the manager moves it, then executes. The answer is the start, and why the command does not
  /// stand in the scope where it does not; a command that could not be moved still runs.
  pub fn spawn(&self, command: &mut Command) -> (std::io::Result<Child>, Option<String>) {
    let (Some((told, telling)), Some((waiting, going))) = (pipe(), pipe()) else {
      self.missed.store(true, Ordering::Relaxed);

      return (
        offered_first(command).spawn(),
        Some(self.unjoined("no pipe could be made to tell the move")),
      );
    };
    let procs = self.procs.clone();
    let tell = telling.as_raw_fd();
    let wait = waiting.as_raw_fd();
    let itself = self.moves_itself;

    // SAFETY: between fork and exec the closure calls only getpid, open, read, write and close, each safe there,
    // on memory made before the fork. Every pipe end closes at exec, so the reader hears nothing where the command
    // moved itself, and its error number and process number where it did not, after which it waits for the
    // manager's move to be told before it executes.
    unsafe {
      command.pre_exec(move || {
        let mut errno = 0;

        if itself {
          let fd = libc::open(procs.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
          let moved = fd >= 0 && libc::write(fd, b"0".as_ptr().cast(), 1) == 1;

          if moved {
            libc::close(fd);
            return Ok(());
          }

          errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);

          if fd >= 0 {
            libc::close(fd);
          }
        }

        let mut message = [0u8; 8];

        message[..4].copy_from_slice(&errno.to_ne_bytes());
        message[4..].copy_from_slice(&libc::getpid().to_ne_bytes());
        libc::write(tell, message.as_ptr().cast(), message.len());

        let mut moved = [1u8; 1];

        libc::read(wait, moved.as_mut_ptr().cast(), 1);

        if moved[0] == 0 {
          offer_to_killer();
        }

        Ok(())
      });
    }

    std::thread::scope(|scope| {
      let moving = scope.spawn(move || self.moved_by_manager(told, going));
      let child = command.spawn();

      // This process's ends go, so the reader hears the end of the pipe where the command told nothing.
      drop(telling);
      drop(waiting);

      let missed = moving.join().unwrap_or_else(|_| Some(self.unjoined("the move could not be told")));

      if missed.is_some() {
        self.missed.store(true, Ordering::Relaxed);
      }

      (child, missed)
    })
  }

  // What a command started into the scope told: none where it moved itself or never started; where it did not,
  // the manager asked to move it, the command then let go on, and why it stands outside where the manager did
  // not move it either.
  fn moved_by_manager(&self, told: OwnedFd, going: OwnedFd) -> Option<String> {
    let mut message = [0u8; 8];

    std::fs::File::from(told).read_exact(&mut message).ok()?;

    let errno = i32::from_ne_bytes(message[..4].try_into().unwrap_or_default());
    let pid = u32::from_ne_bytes(message[4..].try_into().unwrap_or_default());
    let (moved, said) = LiveFence.call(&attach_call(&self.unit, pid), &self.env);

    let _ = std::fs::File::from(going).write_all(&[u8::from(moved)]);

    if moved {
      return None;
    }

    let own = (errno != 0).then(|| std::io::Error::from_raw_os_error(errno).to_string());

    Some(self.unjoined(&fill_marks(
      &STATIC_CHECK.fence_unmoved,
      &[("own", own.as_deref().unwrap_or("its own move was not tried")), ("said", &said)],
    )))
  }

  fn unjoined(&self, why: &str) -> String {
    fill_marks(&STATIC_CHECK.fence_unjoined, &[("unit", &self.unit), ("why", why)])
  }

  /// Whether a command started here ever stayed outside the scope, so it stood beside its starter.
  pub fn missed(&self) -> bool {
    self.missed.load(Ordering::Relaxed)
  }

  /// The scope as it stands, where its own ceiling has been reached since it was opened.
  pub fn reached(&self) -> Option<MemoryFence> {
    let now = read_fence(Path::new(CGROUP_ROOT), &self.group)?;
    let opened = self.opened.clone()?;

    fence_reached(&[opened], std::slice::from_ref(&now)).cloned()
  }
}

impl Drop for StepFence {
  fn drop(&mut self) {
    // Killed before it is waited for: waiting closes its pipe, which would end what the scope holds.
    let _ = self.keeper.kill();
    let _ = self.keeper.wait();
  }
}

/// A heavy step to be started: what its lines name it by, and its fence where one could be had.
#[derive(Clone, Copy)]
pub struct Stepped<'a> {
  pub name: &'a str,
  pub fence: Option<&'a StepFence>,
}

/// A heavy step's command started inside `fence`; where it gets none it stands beside whoever starts it, so it
/// and what it starts are offered to the kernel's out-of-memory killer first. The answer is `StepFence::spawn`'s.
pub fn spawn_heavy(
  command: &mut Command,
  fence: Option<&StepFence>,
) -> (std::io::Result<Child>, Option<String>) {
  match fence {
    Some(fence) => fence.spawn(command),
    None => (offered_first(command).spawn(), None),
  }
}

/// `command` started as `spawn_heavy` starts it where it is a heavy step's, saying why on standard error where
/// it does not stand in its fence, and as it is where it is none.
pub fn start_in(command: &mut Command, step: Option<Stepped<'_>>) -> std::io::Result<Child> {
  let Some(step) = step else {
    return command.spawn();
  };
  let (child, missed) = spawn_heavy(command, step.fence);

  if let Some(why) = missed {
    say_none(step.name, &why);
  }

  child
}

fn offered_first(command: &mut Command) -> &mut Command {
  // SAFETY: between fork and exec the closure calls only what `offer_to_killer` does, each safe there.
  unsafe {
    command.pre_exec(|| {
      offer_to_killer();
      Ok(())
    })
  }
}

// The process's own score raised to the highest, which needs no right; one that cannot be leaves it as the
// kernel would have judged it anyway. Only open, write and close, so it may run between fork and exec.
fn offer_to_killer() {
  // SAFETY: the path and the bytes are constants, and the descriptor is this function's own.
  unsafe {
    let fd = libc::open(c"/proc/self/oom_score_adj".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);

    if fd >= 0 {
      libc::write(fd, b"1000".as_ptr().cast(), 4);
      libc::close(fd);
    }
  }
}

/// The line saying that `what`, which ended as `end` says, met its fence's own ceiling; none where the fence
/// did not reach it.
pub fn over_ceiling_line(fence: &StepFence, what: &str, end: &str) -> Option<String> {
  let reached = fence.reached()?;

  Some(fill_marks(
    &LANES.memory.fenced,
    &[
      ("what", what),
      ("end", end),
      ("ceiling", &gigabytes(reached.ceiling_bytes)),
      ("fence", &reached.cgroup),
    ],
  ))
}

// A pipe whose two ends close at exec: its reading end, then its writing end.
fn pipe() -> Option<(OwnedFd, OwnedFd)> {
  let mut ends = [-1; 2];

  // SAFETY: pipe2 fills the two descriptors it is handed, which are owned from here on.
  if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
    return None;
  }

  // SAFETY: both descriptors were just opened and nothing else owns them.
  Some(unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) })
}

/// Says on standard error that the step `name` runs where its caller stands, and why.
pub fn say_none(name: &str, why: &str) {
  eprintln!("{}", fill_marks(&STATIC_CHECK.fence_none, &[("name", name), ("why", why)]));
}
