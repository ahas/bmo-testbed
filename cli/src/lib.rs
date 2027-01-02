//! The `bmo-testbed` binary (docs/boundary.md, 「The binary」): each verb's words read, and handed to the
//! crates that do the work; the classification of a shell line; the placement endpoint asked over HTTP; the
//! record its verbs keep; the HTTP service and the harness plugin it serves; and a checkout of the testbed
//! running its own binary.

pub mod backup;
pub mod call;
pub mod cargo;
pub mod check;
pub mod classify;
pub mod close_line;
pub mod closes;
pub mod compile_cache;
pub mod console;
mod consumer_passes;
pub mod consumers;
pub mod consumers_there;
pub mod dedupe;
pub mod delete_log;
pub mod dependents;
pub mod deploy;
pub mod deploy_history;
mod deploy_sources;
pub mod drill_watch;
pub mod full;
pub mod identity;
pub mod imports;
pub mod install;
pub mod lock_line;
mod main_copies;
pub mod nightly;
pub mod notice;
pub mod nouns;
pub mod own;
pub mod pack;
mod package_script;
pub mod placement;
mod read_trees;
pub mod recorded;
mod removed_names;
pub mod runner;
pub mod runner_cache;
mod runner_crates;
pub mod runner_holds;
mod runner_packages;
mod runner_services;
mod runner_tools;
pub mod runs;
pub mod said;
mod seen_outside;
pub mod serve;
mod settings;
pub mod shared_versions;
pub mod shell;
mod step;
pub mod suite;
pub mod supervise;
pub mod wait;
pub mod words;

use std::ffi::OsString;
use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bmo_testbed_core::ahead;
use bmo_testbed_core::close_line::close_line_path;
use bmo_testbed_core::declaration::{Repository, root_of};
use bmo_testbed_core::fence::LiveFence;
use bmo_testbed_core::languages::LANGUAGES;
use bmo_testbed_core::memory::RunEnd;
use bmo_testbed_core::missing::{MACHINE_VARIABLE, machine_name, missing_line};
use bmo_testbed_core::placement::{
  KeptHere, Local, PLACED_HERE, PLACED_VARIABLE, Placement, Refused, lane_closed,
};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::process::{Ending, TIED_VARIABLE, TiedMark, end_run};
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::silence::{Silence, run_passed_on};
use bmo_testbed_core::step_fence::{StepFence, Stepped, over_ceiling_line};
use bmo_testbed_core::turn::{Env, GO_VARIABLE, Lane, NOT_RUN_EXIT_CODE, process_env};
use bmo_testbed_core::verb::{self, REFUSED_EXIT_CODE, RunWords, VerbGround, data_root};
use bmo_testbed_suite::built;
use bmo_testbed_suite::check::DATABASE_VARIABLE;
use bmo_testbed_suite::crate_tests;
use bmo_testbed_suite::crates::checkout_target_dir;
use bmo_testbed_suite::dependents::CHECKOUTS_VARIABLE;
use bmo_testbed_suite::fence::fence_run;
use bmo_testbed_suite::setup::{LineEnd, Readying, ready_checkout, setup_lines};
use bmo_testbed_suite::share;
use bmo_testbed_suite::test_server::{handed_test_server, test_postgres, test_server_settled};

use crate::classify::{TakesTurn, answer, heavy_command, holds_build, stays};
use crate::placement::runners::{RunnerPlacement, RunnersState};
use crate::placement::{
  HttpPlacement, MachineState, Ordered, PlacedMachines, PlacementSettings, named_paths,
};
use crate::recorded::{Recorded, command_run};
use crate::words::{
  AheadArgs, CargoArgs, CargoWord, ClassifyArgs, CountArgs, CrateTestsWord, DeleteLogArgs, DeployArgs,
  DeployWord, LogArgs, PlacedArgs, RunArgs, TestArgs, TestWord, Verb,
};

/// The placement a run started in a directory asks: kept here where its environment sets a variable the
/// directory's declaration names as this machine's or its checkout holds a file the declaration names so, else
/// the endpoint the environment names, the placed machine the settings name, the endpoint the declaration
/// names, or the local one. A declaration that does not read names nothing.
pub fn placement_of(env: &Env, dir: &Path) -> Box<dyn Placement> {
  let repo = Repository::read(dir).ok();

  match kept_here(env, repo.as_ref()) {
    Ok(Some(kept)) => return Box::new(kept),
    Ok(None) => {}
    Err(why) => return Box::new(Refused { why }),
  }

  let endpoint = env.get(placement::PLACEMENT_VARIABLE).filter(|named| !named.is_empty()).cloned();

  if let Some(endpoint) = endpoint {
    return Box::new(HttpPlacement { endpoint });
  }

  match PlacedMachines::named(&data_root(), env) {
    Some(Ok(placed)) => return Box::new(placed),
    Some(Err(why)) => return Box::new(Refused { why }),
    None => {}
  }

  match repo.and_then(|repo| repo.declaration.runner.placement) {
    Some(endpoint) => Box::new(HttpPlacement { endpoint }),
    None => Box::new(Local),
  }
}

// What keeps a run of the repository here: a variable its declaration names as this machine's, set in the
// environment, else a file it names so, which its checkout holds. A declaration that does not read names
// nothing; a file under a home the environment does not name is the line saying so.
pub(crate) fn kept_here(env: &Env, repo: Option<&Repository>) -> Result<Option<KeptHere>, String> {
  let Some(repo) = repo else {
    return Ok(None);
  };
  let runner = &repo.declaration.runner;

  let kept = match KeptHere::of(env, &runner.local_variables) {
    Some(kept) => Some(kept),
    None => KeptHere::holding(&runner.local_files, |file| repo.path(file, env))?,
  };

  Ok(kept.map(|mut kept| {
    kept.left_out =
      matches!(PlacedMachines::named(&data_root(), env), Some(Ok(placed)) if placed.leaves_here_out());
    kept
  }))
}

/// The placement of a change check over several checkouts (docs/boundary.md, 「Placement」), chosen as one run's
/// is: kept here where the environment sets a variable any of the checkouts' declarations names, or a checkout
/// holds a file its declaration names, and then allowed to stay only where the settings name no placed machine
/// or the placed machine's `combined_order` names this machine; else the endpoint the environment names, the
/// placed machine the settings name, the endpoint the first checkout's declaration names, or the local one,
/// each answering for the set itself.
pub fn set_placement_of(env: &Env, checkouts: &[PathBuf]) -> Box<dyn Placement> {
  let repos: Vec<Option<Repository>> =
    checkouts.iter().map(|checkout| Repository::read(checkout).ok()).collect();

  let mut kept = None;

  for repo in &repos {
    match kept_here(env, repo.as_ref()) {
      Ok(Some(found)) => {
        kept = Some(found);
        break;
      }
      Ok(None) => {}
      Err(why) => return Box::new(Refused { why }),
    }
  }

  if let Some(kept) = kept {
    let set_here = match PlacementSettings::read(&data_root()) {
      None => true,
      Some(settings) => settings
        .ok()
        .and_then(|settings| settings.combined_order().ok())
        .is_some_and(|order| order.contains(&Ordered::Here)),
    };

    return Box::new(KeptHere { set_here, ..kept });
  }

  match checkouts.first() {
    Some(first) => placement_of(env, first),
    None => Box::new(Local),
  }
}

/// Whether a checkout of a set is kept on this machine by a file its declaration names, which git may ignore
/// and a bench then lacks.
pub(crate) fn kept_in_place(env: &Env, checkouts: &[PathBuf]) -> bool {
  checkouts
    .iter()
    .any(|checkout| !matches!(kept_here(env, Repository::read(checkout).ok().as_ref()), Ok(None)))
}

// A placed run's own registry of checkouts, under the data root's `testbed/`, named by this process; none where
// the run was handed no checkout. The line saying why where it could not be written.
fn placed_registry(data_root: &Path, checkouts: &[String]) -> Result<Option<PathBuf>, String> {
  if checkouts.is_empty() {
    return Ok(None);
  }

  let dir = data_root.join("testbed");
  let file = dir.join(format!("placed-checkouts-{}.toml", std::process::id()));
  let mut document = toml_edit::DocumentMut::new();
  let mut list = toml_edit::Array::new();

  for checkout in checkouts {
    list.push(checkout.as_str());
  }

  document["checkouts"] = toml_edit::value(list);
  std::fs::create_dir_all(&dir)
    .and_then(|()| std::fs::write(&file, document.to_string()))
    .map_err(|why| {
      fill_marks(
        &LANES.placed.no_registry,
        &[("file", &file.to_string_lossy()), ("why", &why.to_string())],
      )
    })?;

  Ok(Some(file))
}

// A file taken away as the run ends.
struct TakenAway(PathBuf);

impl Drop for TakenAway {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.0);
  }
}

// The file a `placed --go` run's turn waits for, none standing at it yet.
fn go_file(data_root: &Path) -> PathBuf {
  let dir = data_root.join("testbed");
  let file = dir.join(format!("placed-go-{}", std::process::id()));

  // Where the folder cannot be made, the file cannot either, which is said when the go comes.
  let _ = std::fs::create_dir_all(&dir);
  // One left by an earlier process of this number would be a go nobody gave.
  let _ = std::fs::remove_file(&file);
  file
}

// Hears a tied run's caller until it is gone: its lines end, or it said it still waits and then not again within
// `gap`. `go` is made at the line saying go.
fn hear_caller(lines: &Receiver<Vec<u8>>, mut go: Option<PathBuf>, gap: Duration) -> std::io::Result<()> {
  let mut until = None::<Instant>;

  loop {
    let line = match until {
      Some(until) => lines.recv_timeout(until.saturating_duration_since(Instant::now())).ok(),
      None => lines.recv().ok(),
    };
    let Some(line) = line else {
      return Ok(());
    };

    if line == LANES.placed.alive.as_bytes() {
      until = Instant::now().checked_add(gap);
    } else if line == LANES.placed.go.as_bytes()
      && let Some(file) = go.take()
    {
      std::fs::File::create(file)?;
    }
  }
}

// Held by whichever is ending the tied run, so its input's end and the run's own never do at once.
static ENDING: Mutex<()> = Mutex::new(());

fn end_tied_run(tied: Option<&TiedMark>) {
  let _ending = ENDING.lock().unwrap_or_else(PoisonError::into_inner);

  end_run(Some(i64::from(std::process::id())), tied, &Ending::default());
}

// The tied run ended whole as `placed` leaves, by whatever way it leaves, a panic over a broken stream included.
struct EndedWhole(Option<TiedMark>);

impl Drop for EndedWhole {
  fn drop(&mut self) {
    end_tied_run(self.0.as_ref());
  }
}

// Set once the caller is gone: the tied run is ended then, and again each second after, so nothing started in
// the meantime outlives the caller either.
fn tie_to_caller(go: Option<PathBuf>, tied: Option<TiedMark>) -> Arc<AtomicBool> {
  let gone = Arc::new(AtomicBool::new(false));
  let set = Arc::clone(&gone);
  let (heard, lines) = mpsc::channel();

  // Read apart from the hearing, which a silent input would otherwise hold.
  std::thread::spawn(move || {
    // An input that cannot be read is one the caller no longer holds, as an ended one is.
    for line in std::io::stdin().lock().split(b'\n').map_while(Result::ok) {
      if heard.send(line).is_err() {
        break;
      }
    }
  });
  std::thread::spawn(move || {
    // Nothing is written for a silent caller: the stream may be full, and the run is still to be ended.
    if let Err(why) = hear_caller(&lines, go, placement::caller_gap()) {
      // A go that cannot be handed on would hold the seat for ever. The stream may have nobody reading it, which
      // must not end this thread before it ends the run.
      let line = fill_marks(&LANES.placed.go_unheard, &[("why", &why.to_string())]);
      let _ = writeln!(std::io::stderr(), "{line}");
    }

    set.store(true, Ordering::SeqCst);

    loop {
      end_tied_run(tied.as_ref());
      std::thread::sleep(Duration::from_secs(1));
    }
  });

  gone
}

// A step of a placed run, its output passed on and watched for the bench's silence (docs/testbed.md, 「A holder
// whose command falls silent lets go」): the code it ended with and the end of its standard error, the hung line
// said where it was ended as hung; none where it did not start, said.
fn watched(
  command: &mut Command,
  what: &str,
  silence: Silence,
  step: Option<Stepped<'_>>,
) -> Option<(i32, String)> {
  match run_passed_on(command, silence, what, placement::standing_every(), step) {
    Ok((waited, said)) => {
      if let Some(hung) = &waited.hung {
        eprintln!("{hung}");
      }

      Some((waited.code().unwrap_or(1), said))
    }
    Err(why) => {
      eprintln!("{why}");
      None
    }
  }
}

// This process's search path with the running binary's own folder ahead of it.
fn own_folder_first() -> Result<OsString, String> {
  let binary = std::env::current_exe().map_err(|error| error.to_string())?;
  let inherited = std::env::var_os("PATH").filter(|path| !path.is_empty());
  let folders = binary.parent().map(Path::to_path_buf).into_iter();

  std::env::join_paths(folders.chain(inherited.iter().flat_map(std::env::split_paths)))
    .map_err(|error| error.to_string())
}

/// The far side of a placed run (docs/boundary.md, 「`placed`」): the checkout's setup where asked, then the
/// words run as a command of their own in the folder `--dir` names, marked so the run is never placed again,
/// each watched for the bench's silence; its code, or the refusal said where the bench holds no such folder.
fn placed(args: PlacedArgs) -> u8 {
  // A tied run ends what it runs here once its caller is gone, whatever ended the caller: the standard input the
  // caller holds open while it waits ends with it.
  let go = args.go.then(|| go_file(&data_root()));
  let _go_taken_away = go.clone().map(TakenAway);
  let tied = args.tied.then(|| TiedMark::of(i64::from(std::process::id()), &data_root())).flatten();
  // Declared after the go file's removal, so that the run is ended first.
  let _ended_whole = args.tied.then(|| EndedWhole(tied.clone()));
  let gone = args.tied.then(|| tie_to_caller(go.clone(), tied.clone()));
  let caller_gone = || gone.as_ref().is_some_and(|gone| gone.load(Ordering::SeqCst));
  let said = &LANES.placed;
  let cwd = std::env::current_dir().unwrap_or_default();
  let within = match &args.dir {
    Some(dir) if !cwd.join(dir).is_dir() => {
      eprintln!("{}", fill_marks(&said.no_dir, &[("bench", &cwd.to_string_lossy()), ("dir", dir)]));
      return REFUSED_EXIT_CODE;
    }
    Some(dir) => cwd.join(dir),
    None => cwd.clone(),
  };

  // The checkouts this run knows: a registry of its own, written for it and taken away as it ends.
  let registry = placed_registry(&data_root(), &args.checkouts);
  let registry = match &registry {
    Ok(Some(file)) => Some(file.clone()),
    Ok(None) => None,
    Err(why) => {
      eprintln!("{why}");
      return NOT_RUN_EXIT_CODE;
    }
  };
  let _taken_away = registry.clone().map(TakenAway);
  let search_path = match own_folder_first() {
    Ok(search_path) => search_path,
    Err(why) => {
      eprintln!("{why}");
      return NOT_RUN_EXIT_CODE;
    }
  };
  // A bench of this machine whose caller let its work move keeps saying so.
  let placed = match std::env::var(PLACED_VARIABLE) {
    Ok(value) if value == PLACED_HERE => PLACED_HERE,
    _ => "1",
  };
  // The words' paths into the caller's checkout are written as the bench's; the first word names the program.
  let top = cwd.to_string_lossy();
  let words: Vec<String> = args
    .command
    .iter()
    .enumerate()
    .map(|(at, word)| match at {
      0 => word.clone(),
      _ => named_paths::rewritten(word, &args.from, &top),
    })
    .collect();
  // Named for what runs here, which tells it from a run whose caller set `PLACED_VARIABLE` itself.
  let machine = machine_name();
  let handed = |command: &mut Command| {
    command
      .env(PLACED_VARIABLE, placed)
      .env(MACHINE_VARIABLE, &machine)
      .env("PATH", &search_path);

    if let Some(file) = &registry {
      command.env(CHECKOUTS_VARIABLE, file);
    }

    if let Some(tied) = &tied {
      command.env(TIED_VARIABLE, tied.words());
    }
  };

  let repo = Repository::read(&cwd).ok();
  let silence = repo.as_ref().map_or_else(Silence::default, |repo| repo.declaration.test.silence());

  // The setup runs as the change check runs it, so the check started in the bench finds the bench ready and
  // runs none again (docs/checks.md, 「The checkout's setup」).
  if args.setup
    && let Some(repo) = &repo
  {
    let run_line = |line: &str| {
      let mut command = Command::new("sh");

      command.args(["-c", line]).current_dir(&repo.root).stdin(Stdio::null());
      handed(&mut command);

      if go.is_some() {
        command.env(GO_VARIABLE, "");
      }

      let fence = StepFence::open_for(line);
      let step = Stepped {
        name: line,
        fence: fence.as_ref(),
      };
      let (code, said) = watched(&mut command, line, silence, Some(step)).unwrap_or((1, String::new()));
      let end = RunEnd {
        code: Some(code),
        signal: None,
      }
      .words();
      let over = fence
        .as_ref()
        .filter(|_| code != 0)
        .and_then(|fence| over_ceiling_line(fence, line, &end));
      let missing = missing_line(Some(code), &said, &machine_name());

      LineEnd {
        ok: code == 0,
        said: missing.into_iter().chain(over).collect::<Vec<_>>().join("\n"),
        end,
      }
    };
    let readying = Readying {
      root: &repo.root,
      lines: &setup_lines(repo),
      data_root: &data_root(),
      always: true,
    };

    if let Err(not_ready) = ready_checkout(&readying, &run_line) {
      for line in not_ready.lines() {
        eprintln!("{line}");
      }

      return NOT_RUN_EXIT_CODE;
    }
  }

  let Some((program, rest)) = words.split_first() else {
    return REFUSED_EXIT_CODE;
  };

  if caller_gone() {
    return NOT_RUN_EXIT_CODE;
  }

  let mut command = Command::new(program);

  command.args(rest).current_dir(&within).stdin(Stdio::null());
  handed(&mut command);

  if args.database {
    if let Err(why) = test_server_settled() {
      eprintln!("{}", fill_marks(&VERBS.check.server_down, &[("why", &why)]));
      return NOT_RUN_EXIT_CODE;
    }

    command.env(DATABASE_VARIABLE, test_postgres());
  }

  if let Some(go) = &go {
    command.env(GO_VARIABLE, go);
  }

  watched(&mut command, &words.join(" "), silence, None)
    .map_or(NOT_RUN_EXIT_CODE, |(code, _)| u8::try_from(code).unwrap_or(1))
}

fn run(args: RunArgs) -> u8 {
  fence_run(&mut LiveFence);

  let env = process_env();
  let cwd = std::env::current_dir().unwrap_or_default();
  let place = placement_of(&env, &cwd);
  let root = data_root();
  let witness = Recorded::commands(&root);
  let outcome = verb::run(
    &RunWords {
      stays: holds_build(&args.command, &LANGUAGES, &cwd),
      command: args.command,
      narrow: args.narrow,
      adapter: args.adapter,
      json: args.json,
    },
    &VerbGround {
      data_root: root.clone(),
      env,
      place: place.as_ref(),
      witness: &witness,
      handed: &handed_test_server,
    },
  );

  if args.json {
    println!(
      "{}",
      command_run(
        outcome.code,
        outcome.log.as_deref(),
        outcome.waited_seconds,
        outcome.seconds,
        outcome.test_run,
        Vec::new()
      )
    );
  }

  outcome.code
}

fn status(json: bool) -> u8 {
  let cwd = std::env::current_dir().unwrap_or_default();
  let close_line = close_line_path(&data_root(), &cwd);

  let env = process_env();
  // The placed machines the settings name, read over `ssh` (docs/boundary.md, 「`status`」); a placed run's own
  // `status`, the one a placing machine asks here among them, asks none onward.
  let placed_here = env.get(PLACED_VARIABLE).is_some_and(|value| !value.is_empty() && value != PLACED_HERE);
  let named = if placed_here { None } else { PlacedMachines::named(&data_root(), &env) };
  let (machines, runners, stays): (Vec<MachineState>, _, _) = match named.transpose() {
    Ok(placed) => placed
      .map(|placed| {
        (
          placed.states(),
          placed.runners.as_ref().map(RunnerPlacement::state),
          placed.stays_listed(),
        )
      })
      .unwrap_or_default(),
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let placement = placement::PlacementState::of(&data_root());

  if json {
    println!(
      "{}",
      serve::status_json(
        &env,
        &data_root(),
        close_line.as_deref(),
        machines,
        placement.word(),
        runners,
        &stays
      )
    );
  } else {
    for line in verb::status_lines(close_line.as_deref()) {
      println!("{line}");
    }

    let line = bmo_testbed_deploy::line::DeployLine::under(&data_root());

    for line in bmo_testbed_deploy::line::status_lines(&line.lock, bmo_testbed_core::queue::now_ms()) {
      println!("{line}");
    }

    for machine in &machines {
      println!("{}", machine.line());
    }

    for line in runners.iter().flat_map(RunnersState::lines) {
      println!("{line}");
    }

    if let Some(line) = placement.line(&data_root()) {
      println!("{line}");
    }

    for line in verb::stays_lines(&stays) {
      println!("{line}");
    }
  }

  0
}

fn classify(args: ClassifyArgs) -> u8 {
  let mut takes_turn = Vec::new();

  for given in &args.takes_turn {
    match TakesTurn::read(given) {
      Some(one) => takes_turn.push(one),
      None => {
        eprintln!("{}", fill_marks(&VERBS.classify.unread, &[("command", given)]));
        return REFUSED_EXIT_CODE;
      }
    }
  }

  let folder = std::env::current_dir().ok();
  let heavy = heavy_command(&args.line, &LANGUAGES, &takes_turn, folder.as_deref());
  let stays = args.json.then(|| stays(&args.line, folder.as_deref(), &process_env())).flatten();
  let (said, code) = answer(heavy.as_ref(), stays, args.json);

  println!("{said}");
  code
}

/// The OpenAPI document as `docs/openapi.json` keeps it, its commands the binary's verbs.
pub fn openapi_document() -> String {
  use clap::CommandFactory as _;

  let command = words::Words::command();
  // `nouns` is the protocol's word and `test` the platform's name for verbs already listed.
  let verbs: Vec<&str> = command
    .get_subcommands()
    .filter(|verb| !verb.is_hide_set())
    .map(clap::Command::get_name)
    .filter(|name| !matches!(*name, "nouns" | "test"))
    .collect();

  bmo_testbed_plugin::openapi_json(&verbs)
}

fn run_ahead(args: &AheadArgs) -> u8 {
  match ahead::tell(&process_env(), &args.checkouts, now_ms()) {
    Ok(()) => 0,
    Err(why) => {
      eprintln!("{why}");
      REFUSED_EXIT_CODE
    }
  }
}

fn run_count(args: CountArgs) -> u8 {
  suite::count(&args, &std::env::current_dir().unwrap_or_default()).print()
}

fn run_log(args: LogArgs) -> u8 {
  suite::log(&args, &own::called_from()).print()
}

fn run_delete_log(args: &DeleteLogArgs) -> u8 {
  delete_log::delete_log(args, &data_root(), &own::called_from()).print()
}

fn run_test(args: TestArgs) -> u8 {
  match args.word {
    TestWord::Suite(args) => suite::suite(args),
    TestWord::Console(args) => console::console(args),
    TestWord::Count(args) => run_count(args),
    TestWord::Log(args) => run_log(args),
    TestWord::DeleteLog(args) => run_delete_log(&args),
    TestWord::Template(args) => suite::template(&args),
    TestWord::Full(args) => full::full(&args),
  }
}

fn run_cargo(args: CargoArgs) -> u8 {
  match args.word {
    Some(CargoWord::Prune(args)) => cargo::prune(&args),
    None => cargo::cargo(&args.words, args.compile_only),
  }
}

fn run_deploy(args: DeployArgs) -> u8 {
  match args.word {
    Some(DeployWord::Commit(flags)) => deploy::deploy(&flags),
    Some(DeployWord::Backups) => deploy::backups(),
    Some(DeployWord::First(args)) => deploy::raise_first(&args),
    Some(DeployWord::Urgent(args)) => deploy::urgent(&args),
    Some(DeployWord::Cancel(args)) => deploy::cancel(&args),
    Some(DeployWord::Rollback(args)) => deploy::rollback(&args),
    Some(DeployWord::History(args)) => deploy_history::history(&args),
    Some(DeployWord::Remove(args)) => deploy::remove(&args),
    Some(DeployWord::Sources(args)) => deploy_sources::sources(&args),
    Some(DeployWord::Follow(args)) => deploy_sources::follow(&args),
    None => deploy::deploy(&args.flags),
  }
}

fn print_nouns() -> u8 {
  for noun in nouns::lines() {
    println!("{noun}");
  }

  0
}

/// The binary over its words; the code it ends with.
pub fn main(args: impl IntoIterator<Item = OsString>) -> u8 {
  let code = answered(args);

  bmo_testbed_core::scratch::remove_own();
  code
}

fn answered(args: impl IntoIterator<Item = OsString>) -> u8 {
  bmo_testbed_core::open_files::raise_open_files();

  if let Some(refused) = bmo_testbed_core::verb::start_refused() {
    eprintln!("{refused}");
    return REFUSED_EXIT_CODE;
  }

  // Called by a stand-in's name from the supervisor's folder, the binary answers as that program
  // (docs/supervise.md, 「The stand-ins」).
  let args: Vec<OsString> = args.into_iter().collect();

  if let Some(name) = args.first().and_then(bmo_testbed_supervise::stand_in::stand_in_name) {
    let code = bmo_testbed_supervise::stand_in::main(&name, args);

    return u8::try_from(code).unwrap_or(1);
  }

  let words = match words::read(args) {
    Ok(words) => words,
    Err(error) => {
      let _ = error.print();
      return u8::try_from(error.exit_code()).unwrap_or(REFUSED_EXIT_CODE);
    }
  };

  match words.verb {
    Verb::Run(args) => run(args),
    Verb::Placed(args) => placed(args),
    Verb::Runner(args) => runner::runner(&args),
    Verb::RunnerPackages(args) => runner_packages::runner_packages(&args),
    Verb::RunnerTools(args) => runner_tools::runner_tools(&args),
    Verb::RunnerHolds(args) => runner_holds::runner_holds(&args),
    Verb::RunnerCache(args) => runner_cache::runner_cache(&args),
    Verb::Step(args) => step::step(args),
    Verb::CrateTests(args) => match args.word {
      CrateTestsWord::Record {
        record,
        executable,
        args,
      } => crate_tests::record(&record, executable, args),
      CrateTestsWord::Run { record, package } => crate_tests::run(&record, &package),
      CrateTestsWord::Share { executable, args } => share::run_share(&executable, &args),
    },
    Verb::Status(args) if args.fill => {
      let lane = if args.narrow { Lane::Narrow } else { Lane::Wide };
      let env = process_env();

      match bmo_testbed_core::placement::lane_fill(&env, lane) {
        Some(mut fill) => {
          fill.holds = args.built.as_deref().zip(args.build.as_deref()).is_some_and(|(checkout, kind)| {
            let root = root_of(checkout).unwrap_or_else(|| checkout.to_path_buf());

            built::stands(&checkout_target_dir(&root), kind, now_ms())
          });
          println!("{}", fill.said());
          0
        }
        None => {
          let closed = bmo_testbed_core::placement::machine_loaded(&env);

          println!("{}", closed.as_ref().map_or("", |closed| closed.said()));
          bmo_testbed_core::placement::LOADED_EXIT_CODE
        }
      }
    }
    Verb::Status(args) if args.free => {
      let lane = if args.narrow { Lane::Narrow } else { Lane::Wide };

      match lane_closed(&process_env(), lane) {
        Some(closed) => {
          println!("{}", closed.said());
          closed.code()
        }
        None => 0,
      }
    }
    Verb::Status(args) => status(args.json),
    Verb::Ahead(args) => run_ahead(&args),
    Verb::Runs(args) => runs::runs(&args).print(),
    Verb::CloseLine(args) => close_line::close_line(&args),
    Verb::CloseQueue(args) => close_line::close_queue(&args),
    Verb::Closes(args) => closes::closes(&args, &data_root()).print(),
    Verb::Classify(args) => classify(args),
    Verb::Call(args) => call::call(&args, &data_root()).print(),
    Verb::Suite(args) => suite::suite(args),
    Verb::Dependents(args) => dependents::dependents(&args),
    Verb::Passed(args) => suite::passed(&args),
    Verb::Toolchain(args) => suite::toolchain(&args),
    Verb::Count(args) => run_count(args),
    Verb::Log(args) => run_log(args),
    Verb::DeleteLog(args) => run_delete_log(&args),
    Verb::Wait(args) => wait::wait(args),
    Verb::Template(args) => suite::template(&args),
    Verb::Setup(args) => check::setup(&args),
    Verb::Check(args) => check::check(args),
    Verb::Imports(args) => match suite::repository() {
      Ok(repo) => imports::imports_in(&args.files, args.fix, &repo, &own::called_from()).print(),
      Err(code) => code,
    },
    Verb::Cargo(args) => run_cargo(args),
    Verb::Prune(args) => cargo::prune(&args),
    Verb::Full(args) => full::full(&args),
    Verb::Nightly(args) => nightly::nightly(&args),
    Verb::Deploy(args) => run_deploy(args),
    Verb::Backups => deploy::backups(),
    Verb::Backup(args) => backup::backup(&args.word),
    Verb::Dedupe(args) => dedupe::dedupe(&args),
    Verb::CompileCache => compile_cache::compile_cache(),
    Verb::Serve(args) => serve::serve(&args, &data_root(), process_env()),
    Verb::Mcp(args) => serve::mcp(&args),
    Verb::Notice(args) => notice::notice(&args.event),
    Verb::Identity(args) => identity::identity(&args, &data_root()).print(),
    Verb::SharedVersions(args) => shared_versions::shared_versions(&args),
    Verb::Install(args) => install::install(&args),
    Verb::Upgrade(args) => install::upgrade(&args),
    Verb::Extension(args) => install::extension(&args),
    Verb::Remove(args) => deploy::remove(&args),
    Verb::Pack(args) => pack::pack(&args),
    Verb::Supervise(args) => supervise::supervise(args.word),
    Verb::Nouns => print_nouns(),
    Verb::Test(args) => run_test(args),
  }
}
