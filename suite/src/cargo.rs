//! Cargo run over the Rust workspace the way every verb of the testbed runs it (docs/deploy.md, 「The Cargo
//! build directory」; docs/boundary.md, the `cargo` verb; docs/testbed.md): through the shared build
//! directory with the checkout's own crates apart in it, `clippy` as a check through the checkout's own clippy
//! wrapper, on the account's own toolchain, and — where it compiles — in the machine's turn behind the other
//! heavy commands on this machine, run again where the kernel killed it for want of memory, and ended as hung
//! where its standard output and error are both files and nothing is written to them for the silence limit.
//! Formatting and the other reading verbs compile nothing and run at once. A command holding its lock runs
//! with the lock's path packages brought to their manifests, the lock put back once it ends. A compiling
//! command is handed its turn's share of the lane's width as its jobs, unless its words or its environment name them. A build that
//! passed removes, inside the same turn, what the checkout's earlier build of its shape left, and gives its
//! registry units to the machine's store, from which a compiling command is first laid what its lock can use.

use std::cell::{Cell, OnceCell};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use bmo_testbed_core::cargo_lock::{Alignment, align_path_packages, holds_lock};
use bmo_testbed_core::languages::{Cargo, Language as _, cargo_compiles as compiles};
use bmo_testbed_core::left_state::{self, Ended};
use bmo_testbed_core::memory::{MachineHands, MemoryLimits, RunEnd, run_in_turn};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::scratch;
use bmo_testbed_core::short_run::{BuiltAsk, Invocation};
use bmo_testbed_core::silence::{Output, Silence, Watch};
use bmo_testbed_core::slow_library::slow_libraries;
use bmo_testbed_core::step_fence::{StepFence, Stepped, start_in};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::test_runs::TestRunRecord;
use bmo_testbed_core::turn::{
  Env, Lane, NOT_RUN_EXIT_CODE, Race, Side, TestbedTurn, lane_width, machine_threads, process_env,
};

use crate::built;
use crate::compile_cache::{GATE_DIR_NAME, place_refusing_wrapper, place_wrapper};
use crate::crate_tests::share_config;
use crate::crates::{
  cargo_environment, cargo_program, cargo_target_root, checkout_target_dir, on_path, put_in_place,
  set_by_cargo, shared_environment,
};
use crate::own_binary::{running_testbed, testbed_line};
use crate::share::Share;
use crate::shared_units::{Sharing, TARGET_VARIABLE, built_profiles};
use crate::superseded::{Builds, remove_superseded, reporting_args};
use crate::test_server::handed_test_server;
use crate::toolchain::provide_named_component;

// How `cargo clippy` hands its driver the lint arguments: each one followed by this mark, in one variable the
// driver reads and Cargo tracks.
const CLIPPY_ARGS_MARK: &str = "__CLIPPY_HACKERY__";

/// A Cargo command to run in a checkout: the program and its arguments, and the variables it is handed over
/// the caller's own, with every variable a Cargo running the caller set for its own package taken off.
#[derive(Clone, Debug)]
pub struct CargoInvocation {
  pub command: Vec<String>,
  pub env: Vec<(String, String)>,
}

impl CargoInvocation {
  /// The command ready to start in `root`, its standard input closed.
  pub fn command(&self, root: &Path) -> Command {
    let mut command = self.program();

    command.args(&self.command[1..]).current_dir(root).stdin(Stdio::null());
    command
  }

  /// Its program with its variables and no arguments, for another Cargo command asked in the same checkout.
  pub fn program(&self) -> Command {
    let mut command = Command::new(&self.command[0]);

    for (name, _) in std::env::vars_os() {
      if set_by_cargo(&name.to_string_lossy()) {
        command.env_remove(name);
      }
    }

    command.envs(self.env.iter().map(|(name, value)| (name, value)));
    command
  }

  /// The value it hands a variable, the last one named winning.
  pub fn named(&self, variable: &str) -> Option<&str> {
    self
      .env
      .iter()
      .rev()
      .find(|(name, _)| name == variable)
      .map(|(_, value)| value.as_str())
  }
}

// Clippy's wrapper: a link named `clippy-driver` in the checkout's own target directory, the name the toolchain
// installer's proxy in the Cargo home reads to run the driver of the toolchain Cargo runs on; the PATH's driver
// where there is no proxy. Its path, which differs from one checkout to the next, keeps each checkout's lint
// outputs apart.
fn clippy_wrapper(root: &Path, cargo_home: &str) -> PathBuf {
  let proxy = Path::new(cargo_home).join("bin").join("clippy-driver");
  let driver = if proxy.exists() {
    proxy
  } else {
    on_path("clippy-driver").unwrap_or_else(|| PathBuf::from("clippy-driver"))
  };
  let link = checkout_target_dir(root).join("workspace-clippy").join("clippy-driver");

  if std::fs::read_link(&link).ok().as_deref() != Some(driver.as_path()) {
    put_in_place(&link, |made| std::os::unix::fs::symlink(&driver, made));
  }

  link
}

/// The environment the checkout at `root` builds in: Cargo's own and the machine's compile cache. A command
/// handed it uses what the verbs built there before.
pub fn build_environment(root: &Path) -> Vec<(String, String)> {
  let mut env = cargo_environment(root);

  env.extend(machine_build_cache(&process_env()));
  env
}

/// A Cargo command as the verbs run it in the checkout at `root`. `clippy` runs as `cargo check` with the
/// checkout's own clippy wrapper, since `cargo clippy` would name its own driver, one path in every checkout,
/// and its lint arguments after `--` reach the driver the way `cargo clippy` hands them. What stands before
/// `--` goes to `cargo check` as it stands, so `cargo clippy`'s own options, such as `--fix`, are refused
/// there by Cargo.
pub fn cargo_invocation(root: &Path, args: &[String]) -> CargoInvocation {
  let mut env = build_environment(root);
  let cargo_home = env
    .iter()
    .find(|(name, _)| name == "CARGO_HOME")
    .map(|(_, home)| home.clone())
    .unwrap_or_default();
  let program = cargo_program(&cargo_home);

  if args.first().map(String::as_str) != Some("clippy") {
    return CargoInvocation {
      command: std::iter::once(program).chain(args.iter().cloned()).collect(),
      env,
    };
  }

  let split = args.iter().position(|arg| arg == "--").unwrap_or(args.len());
  let lint: String = args.iter().skip(split + 1).map(|arg| format!("{arg}{CLIPPY_ARGS_MARK}")).collect();

  env.retain(|(name, _)| name != "RUSTC_WORKSPACE_WRAPPER");
  env.push((
    "RUSTC_WORKSPACE_WRAPPER".to_owned(),
    clippy_wrapper(root, &cargo_home).to_string_lossy().into_owned(),
  ));
  env.push(("CLIPPY_ARGS".to_owned(), lint));

  CargoInvocation {
    command: [program, "check".to_owned()]
      .into_iter()
      .chain(args[1..split].iter().cloned())
      .collect(),
    env,
  }
}

/// A Cargo command as it runs in a tree that builds in the directory `folder` shares (`shared_environment`,
/// which says what `first` keeps).
pub fn shared_invocation(folder: &Path, first: bool, args: &[String]) -> CargoInvocation {
  let mut env = shared_environment(folder, first);

  env.extend(machine_build_cache(&process_env()));

  let cargo_home = env
    .iter()
    .find(|(name, _)| name == "CARGO_HOME")
    .map(|(_, home)| home.clone())
    .unwrap_or_default();

  CargoInvocation {
    command: std::iter::once(cargo_program(&cargo_home)).chain(args.iter().cloned()).collect(),
    env,
  }
}

/// The command of `invocation` in `root` as a turn and a watch have it: the turn's share of the wide lane as
/// Cargo's jobs, where neither its words nor the caller already name them, and the variables both hand on.
pub fn turn_command(
  invocation: &CargoInvocation,
  root: &Path,
  turn: Option<&TestbedTurn>,
  watch: &Watch,
  env: &Env,
) -> Command {
  let mut command = invocation.command(root);
  let widened = turn
    .filter(|_| !env.contains_key("CARGO_BUILD_JOBS") && invocation.named("CARGO_BUILD_JOBS").is_none())
    .map(|turn| {
      let width = turn.width(lane_width(Lane::Wide, env, machine_threads()));

      Cargo.widen(&invocation.command, width).env
    })
    .unwrap_or_default();

  command
    .envs(turn.and_then(TestbedTurn::held_variable))
    .envs(widened)
    .envs(watch.variable());
  command
}

/// Cargo's variables that set incremental state for the development, the test and the release profile, over
/// what a manifest's profiles say. The one variable that sets it for every profile is left alone: the compile
/// cache refuses to run under it.
pub const INCREMENTAL_VARIABLES: [&str; 3] = [
  "CARGO_PROFILE_DEV_INCREMENTAL",
  "CARGO_PROFILE_TEST_INCREMENTAL",
  "CARGO_PROFILE_RELEASE_INCREMENTAL",
];

/// Cargo's variable naming the program every compiler call goes through.
pub const WRAPPER_VARIABLE: &str = "RUSTC_WRAPPER";

/// The compile cache's program name: a build goes through the cache where the search path holds it, and the
/// placed machine is read for it beside its benches.
pub const CACHE_PROGRAM: &str = "sccache";

/// What a build is given so that it compiles as little as it must, as the Cargo Book states both: the
/// incremental state its profiles' `incremental` setting keeps, set for each profile over the manifest's own
/// word, and the compile cache its 「Shared cache」 names, reached through `cache`, so that a
/// dependency compiled in one checkout is not compiled again in another. A caller's own setting of a
/// variable is kept.
pub fn build_cache(env: &Env, cache: Option<&Path>) -> Vec<(String, String)> {
  let mut set: Vec<(String, String)> = INCREMENTAL_VARIABLES
    .iter()
    .filter(|name| !env.contains_key(**name))
    .map(|name| ((*name).to_owned(), "true".to_owned()))
    .collect();

  if let Some(cache) = cache.filter(|_| !env.contains_key(WRAPPER_VARIABLE)) {
    set.push((WRAPPER_VARIABLE.to_owned(), cache.to_string_lossy().into_owned()));
  }

  set
}

// `build_cache` as this machine gives it: the cache is reached through the gate's wrapper, and by its own
// program where the machine has no `flock` for the gate's locks. A caller naming its own wrapper has none placed.
fn machine_build_cache(env: &Env) -> Vec<(String, String)> {
  let cache = on_path(CACHE_PROGRAM).filter(|_| !env.contains_key(WRAPPER_VARIABLE)).map(|program| {
    match on_path("flock") {
      Some(_) => place_wrapper(&cargo_target_root().join(GATE_DIR_NAME)),
      None => program,
    }
  });

  build_cache(env, cache.as_deref())
}

/// The lock of the checkout's workspace with its path packages brought to their manifests, held so for as long
/// as the value lives and put back as it was found once it goes, unless something else has written it since:
/// for a run whose Cargo commands holding the lock do not all go through the verb.
pub struct HeldLock(Alignment);

impl HeldLock {
  /// The lock at `root` aligned for the Cargo command `args` and held until the value goes, or what the
  /// alignment came to where it needed nothing or was declined (`align_path_packages`); none where the
  /// checkout holds no workspace manifest of its own.
  pub fn aligned(root: &Path, args: &[String]) -> Option<Self> {
    if !root.join("Cargo.toml").is_file() {
      return None;
    }

    let invocation = cargo_invocation(root, args);

    Some(Self(align_path_packages(root, args, &|| invocation.program())))
  }

  /// The one line that says which path packages moved, or why none was moved; none where nothing needed it.
  pub fn said(&self) -> Option<String> {
    self.0.said()
  }
}

impl Drop for HeldLock {
  fn drop(&mut self) {
    self.0.put_back();
  }
}

/// The words running the Cargo verb with `args` as a process of its own, through the running
/// `bmo-testbed`, which carries it: for a step whose output, environment and checkout are its own, which
/// reaches the verb's turn, its retry and its removal of what a build superseded as `bmo-testbed cargo` does.
pub fn cargo_verb_line(args: &[impl AsRef<str>]) -> Vec<String> {
  testbed_line(&std::iter::once("cargo").chain(args.iter().map(AsRef::as_ref)).collect::<Vec<_>>())
}

/// Whether what the Cargo build `args` makes in the checkout at `root` stands built from the source as it is:
/// Cargo is asked in no turn, with the build's own words and variables, through a wrapper that compiles
/// nothing, so it passes only where no unit is left to compile. Nothing it says is shown.
pub fn stands_built(root: &Path, args: &[String]) -> bool {
  let invocation = refusing_invocation(root, args);
  let alignment = align_path_packages(root, args, &|| invocation.program());
  let asked = invocation.command(root).stdout(Stdio::piped()).stderr(Stdio::piped()).output();

  alignment.put_back();

  asked.is_ok_and(|asked| asked.status.success())
}

// The Cargo build `args` asked through the wrapper that compiles nothing.
fn refusing_invocation(root: &Path, args: &[String]) -> CargoInvocation {
  let mut invocation = cargo_invocation(root, args);
  let wrapper = place_refusing_wrapper(&cargo_target_root().join(GATE_DIR_NAME));

  invocation.env.extend([
    (WRAPPER_VARIABLE.to_owned(), wrapper.to_string_lossy().into_owned()),
    ("CARGO_BUILD_JOBS".to_owned(), "1".to_owned()),
  ]);
  invocation
}

/// Whether what the Cargo test run `args` builds in the checkout at `root` stands built, answered in no turn and
/// within the policy's seconds.
pub fn tests_stand_built(root: &Path, args: &[String]) -> bool {
  tests_stand_built_within(root, args, Duration::from_secs(LANES.short_runs.built_ask_seconds))
}

/// `tests_stand_built` answered within `within`: Cargo not done by then is ended with everything it started,
/// and something counts as left to compile. The lock is left as it is, `--locked`, since the question runs in no
/// turn; a lock behind its manifests answers that something is left.
pub fn tests_stand_built_within(root: &Path, args: &[String], within: Duration) -> bool {
  let Some(mut words) = reporting_args(args) else { return false };

  if !holds_lock(&words) {
    let split = words.iter().position(|word| word == "--").unwrap_or(words.len());

    words.insert(split, "--locked".to_owned());
  }

  let mut command = refusing_invocation(root, &words).command(root);

  command.stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
  command.spawn().is_ok_and(|child| passed_within(child, within))
}

// Whether the child, the leader of its own process group, ends well before `within` is over; its group is
// killed where it does not.
fn passed_within(mut child: Child, within: Duration) -> bool {
  let deadline = Instant::now() + within;

  while Instant::now() < deadline {
    match child.try_wait() {
      Ok(Some(status)) => return status.success(),
      Ok(None) => std::thread::sleep(Stop::look_every().min(Duration::from_millis(20))),
      Err(_) => break,
    }
  }

  // SAFETY: signals the group the child was started as the leader of, which it is not yet collected from.
  unsafe { libc::kill(-child.id().cast_signed(), libc::SIGKILL) };
  let _ = child.wait();
  false
}

/// The removal after a passed Cargo command `args` of the verbs, whose output went to a person: Cargo is asked
/// again with the same words for what the build stood on, building and running nothing more.
pub fn remove_superseded_after(root: &Path, args: &[String], say: &mut dyn FnMut(&str)) {
  let Some(reporting) = reporting_args(args) else { return };
  let invocation = cargo_invocation(root, &reporting);
  // The command asked about ran on the lock's path packages brought to their manifests and put the lock back,
  // so the asking holds the lock the same way or Cargo refuses the lock the build itself passed on. What the
  // alignment came to was said for that command, on the same lock, and is not said again.
  let alignment = align_path_packages(root, &reporting, &|| invocation.program());
  let asked = invocation.command(root).stdout(Stdio::piped()).stderr(Stdio::piped()).output();

  alignment.put_back();

  let asked = match asked {
    Ok(asked) => asked,
    Err(why) => return say(&fill_shown(&SUITE.cargo.not_removed, &[("why", &why)])),
  };

  if !asked.status.success() {
    let stderr = String::from_utf8_lossy(&asked.stderr);
    let said = stderr.trim().lines().last().unwrap_or_default();
    let code = asked.status.code().map_or_else(|| SUITE.cargo.no_code.clone(), |code| code.to_string());
    let why = fill_shown(&SUITE.cargo.unasked, &[("code", &code), ("said", &said)]);

    return say(&fill_shown(&SUITE.cargo.not_removed, &[("why", &why)]));
  }

  let wrapper = invocation.named("RUSTC_WORKSPACE_WRAPPER").unwrap_or_default();

  remove_superseded(&Builds::of(root), wrapper, &String::from_utf8_lossy(&asked.stdout), say);
}

/// The name the turn of a Cargo command with `args` is taken under.
pub fn turn_name(args: &[String]) -> String {
  format!("cargo {}", args[0])
}

/// Cargo with `args` in the checkout at `root`, answering the exit code the caller ends on: a command that
/// compiles nothing at once, one that compiles in the machine's turn, watched for silence and run again after
/// an out-of-memory kill, each start of one holding its lock run on the lock's path packages brought to their
/// manifests, with what it superseded removed once it has passed. Cargo stays in this process's
/// own process group, so a terminal's interrupt still reaches it; a hung one is ended with every process
/// under it.
pub fn run_cargo(root: &Path, args: &[String]) -> u8 {
  run_cargo_moving(root, args, &Race::default(), &BuiltAsk::new(tests_stand_built))
}

/// Cargo as `run_cargo` runs it, a compiling command's turn under `race`: nothing run and `NOT_RUN_EXIT_CODE`
/// answered where the race goes to the other side.
pub fn run_cargo_moving(root: &Path, args: &[String], race: &Race, built: &BuiltAsk) -> u8 {
  run_named(root, args, race, turn_name(args), Some(built))
}

/// The build `args` of the checkout's own testbed binary as `run_cargo` runs it, its turn under a name of its
/// own and in the line of the own builds (docs/testbed.md, 「The lanes」).
pub fn run_own_build(root: &Path, args: &[String]) -> u8 {
  run_named(root, args, &Race::default(), SUITE.cargo.own_build_turn.clone(), None)
}

// A run with no question to ask is the build of the checkout's own binary.
fn run_named(root: &Path, args: &[String], race: &Race, name: String, built: Option<&BuiltAsk>) -> u8 {
  let own_build = built.is_none();

  provide_named_component(args, &mut |line| eprintln!("{line}"));

  let share = match Share::from_env() {
    Ok(share) => share,
    Err(why) => {
      eprintln!("{why}");
      return 2;
    }
  };
  let whole = share.is_none();
  let words =
    share.map_or_else(|| args.to_vec(), |share| share.cargo_words(args, &share_config(&running_testbed())));
  let invocation = cargo_invocation(root, &words);

  let compiling = compiles(args);
  let sharing = Sharing::of(&invocation, root, args).filter(|_| compiling);
  let what = std::iter::once("cargo")
    .chain(args.iter().map(String::as_str))
    .collect::<Vec<_>>()
    .join(" ");
  let env: Env = process_env();
  let silence = Silence::at(root);
  let tests = args.first().is_some_and(|first| first == "test" || first == "t");
  // The own build's fence; a Cargo verb's whole run stands in a scope already (docs/testbed.md, 「Memory」).
  let fence = (own_build && compiling).then(|| StepFence::open_for(&what)).flatten();
  let target = checkout_target_dir(root);
  let env_target = invocation
    .named("CARGO_BUILD_TARGET")
    .or_else(|| env.get("CARGO_BUILD_TARGET").map(String::as_str));
  let kind = built::kind(args, env_target);
  // Whether a Cargo has started, so that a build of its kind is marked.
  let started = Cell::new(false);
  // Asked as the first start comes, and once for the starts after a kill.
  let handed = OnceCell::new();
  // Taken before the first start: what a start after a kill finds compiled was compiled since then.
  let since = OnceCell::new();
  // A test time is kept of a run made once: one made again or started after a kill spans both.
  let attempts = Cell::new(0);
  let timed = tests && whole && runs_its_tests(args);
  let start = |turn: Option<&TestbedTurn>| {
    let server =
      match handed.get_or_init(|| if tests { handed_test_server(&env, root) } else { Ok(Vec::new()) }) {
        Ok(server) => server,
        Err(why) => {
          eprintln!("{}", fill_marks(&SUITE.lines.server_down, &[("why", why)]));

          return RunEnd {
            code: Some(NOT_RUN_EXIT_CODE.into()),
            signal: None,
          };
        }
      };
    let alignment = align_path_packages(root, args, &|| invocation.program());

    if let Some(said) = alignment.said() {
      eprintln!("{said}");
    }

    let step = (own_build && compiling).then(|| Stepped {
      name: &what,
      fence: fence.as_ref(),
    });
    since.get_or_init(SystemTime::now);

    let mut attempt = |again: bool, say: &mut dyn FnMut(&str)| {
      attempts.set(attempts.get() + 1);

      // What is built once more is built from nothing, and its time says nothing of the command's.
      if again {
        if let Some(record) = turn.and_then(TestbedTurn::timing) {
          record.spoil();
        }
      } else {
        if let Some(sharing) = &sharing {
          sharing.lay(say);
        }

        if let (Some(kind), Some(record)) = (&kind, turn.and_then(TestbedTurn::timing)) {
          record.built_from_nothing(!built::stands(&target, kind, now_ms()));
        }
      }

      let watch = Watch::new(if compiling { Output::own() } else { Output::Files(Vec::new()) }, silence);
      let mut command = turn_command(&invocation, root, turn, &watch, &env);
      command.envs(server.iter().map(|(name, value)| (name, value)));

      if tests {
        command.envs(scratch::test_variables(&env));
      }

      match start_in(&mut command, step) {
        Ok(mut child) => {
          let waited = watch.wait(&mut child, &what);

          started.set(true);

          if let Some(hung) = &waited.hung {
            eprintln!("{hung}");

            if let Some(record) = turn.and_then(TestbedTurn::timing) {
              record.spoil();
            }
          }

          let run = RunEnd::from(&waited);
          let ended = match run {
            run if run.passed() => Ended::Passed,
            run if run.signal.is_some() || waited.hung.is_some() || waited.stopped => Ended::Stopped,
            _ => Ended::Failed,
          };

          (run, ended)
        }
        Err(why) => {
          eprintln!(
            "{}",
            fill_shown(&SUITE.cargo.unstarted, &[("command", &invocation.command[0]), ("why", &why)])
          );

          let run = RunEnd {
            code: Some(127),
            signal: None,
          };

          (run, Ended::Stopped)
        }
      }
    };
    let mut say = |line: &str| eprintln!("{line}");
    let ended = if compiling {
      left_state::guarded(&left_state_profiles(&invocation, args), &mut say, &mut attempt)
    } else {
      attempt(false, &mut say).0
    };

    alignment.put_back();

    if timed && attempts.get() == 1 && ended.passed() {
      keep_test_time(&env, root, args, turn);
    }

    ended
  };

  if !compiling {
    // It takes no turn, so it is this side's before it starts.
    if !race.claim(Side::Here) {
      return NOT_RUN_EXIT_CODE;
    }

    return start(None).exit_code();
  }

  let mut in_turn = |turn: &TestbedTurn| start(Some(turn));
  let mut hands =
    MachineHands::new(name, Lane::Wide, root.to_string_lossy().into_owned(), env.clone(), &mut in_turn);

  hands.invocation = Some(Invocation {
    words: std::iter::once("cargo".to_owned()).chain(args.iter().cloned()).collect(),
    dir: root.to_path_buf(),
    own_build,
    stands_built: built.cloned(),
  });
  hands.command_fence = fence.as_ref();
  hands.race = race.clone();
  let code = run_in_turn(&mut hands, &MemoryLimits::default(), &mut || {
    remove_superseded_after(root, args, &mut |line| eprintln!("{line}"));

    if let Some(since) = since.get() {
      say_slow_libraries(&invocation, args, *since);
    }

    if let Some(sharing) = &sharing {
      sharing.give(&mut |line| eprintln!("{line}"));
    }
  });
  // Marked once the removal and the giving are done, whether the build passed or not.
  if let Some(kind) = kind.filter(|_| started.get()) {
    built::record(&target, &kind, now_ms());
  }

  code
}

// A build of the test binaries alone says nothing of what these words' tests take.
fn runs_its_tests(args: &[String]) -> bool {
  !args.iter().take_while(|word| *word != "--").any(|word| word == "--no-run")
}

// The test time of a passed run of `args` kept, as its turn saw its tests.
fn keep_test_time(env: &Env, root: &Path, args: &[String], turn: Option<&TestbedTurn>) {
  if let Some(took) = turn.and_then(TestbedTurn::tests_took)
    && let Some(record) = TestRunRecord::of(env, root, args)
  {
    record.keep(took);
  }
}

// The libraries the passed build took too long to compile, in the profile directories it built in, the
// development one aside.
fn say_slow_libraries(invocation: &CargoInvocation, args: &[String], since: SystemTime) {
  let Some(build_dir) = invocation.named("CARGO_BUILD_BUILD_DIR") else { return };
  let env: Env = process_env();
  let target = invocation
    .named(TARGET_VARIABLE)
    .or_else(|| env.get(TARGET_VARIABLE).map(String::as_str));

  for profile in built_profiles(args, target).iter().filter(|profile| !profile.ends_with("debug")) {
    for line in slow_libraries(&Path::new(build_dir).join(profile), since) {
      eprintln!("{line}");
    }
  }
}

/// The profile directories the compiling Cargo command `args` of `invocation` builds in, whose left state is
/// checked before it starts.
pub fn left_state_profiles(invocation: &CargoInvocation, args: &[String]) -> Vec<PathBuf> {
  let Some(build_dir) = invocation.named("CARGO_BUILD_BUILD_DIR") else {
    return Vec::new();
  };
  let env: Env = process_env();
  let target = invocation
    .named(TARGET_VARIABLE)
    .or_else(|| env.get(TARGET_VARIABLE).map(String::as_str));

  built_profiles(args, target)
    .iter()
    .map(|profile| Path::new(build_dir).join(profile))
    .collect()
}
