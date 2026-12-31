//! The benches a close's check runs in (docs/boundary.md, 「The close's benches」): a few slots a repository,
//! each at one path whatever checkout is closing, so a build there goes on from the last one's; on the placed
//! machine, and on this one where no machine takes the check.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::io::{BufRead as _, BufReader};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::machine_hook::machine_hook;
use bmo_testbed_core::placement::{PLACED_HERE, PLACED_VARIABLE, SetAsk};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::measures::MEASURES;
use bmo_testbed_core::queue::{HeldSeats, LockWait, Rank, SeatWait, Spare, now_ms, take_seats};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, process_env};
use bmo_testbed_core::verb::home_of;
use bmo_testbed_core::witness::{Marked, TELL_VARIABLE, marker_of};
use bmo_testbed_deploy::expansion::normalize;
use bmo_testbed_suite::setup::setup_lines;

use crate::own::CALLED_FROM_VARIABLE;

use super::connection::{ask_within, grace};
use super::{
  BenchFor, LetGo, MachinePlacement, MachineSettings, PLACEMENT_SETTINGS, PlacementSettings, ReadyBench,
  SETUP_ALONE, SharedCopy, Stood, path_from, running_deploy_tree, standing_every, tie,
};

// The folder under the data root holding the slots' locks, one folder a machine and one a repository in it.
const LOCKS_DIR: &str = "testbed/close-bench-locks";
// The folder of the first slot taken where the set's shared repositories are laid, apart from every bench.
const SHARED_DIR: &str = "shared";

/// One slot of a repository's close benches, its places written as that machine reads them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
  /// The slot's folder, which the bench and every tree laid for it stand strictly under.
  pub root: String,
  /// The bench: the path the repository's main work tree has from home, under the slot.
  pub path: String,
  /// Where the shared repositories of the set stand.
  pub shared: String,
}

impl Slot {
  /// Where a tree the checkout reads stands for this bench: at its path from the bench as it has from the
  /// checkout. The line saying why where that leaves the slot or meets the bench.
  pub(super) fn beside(&self, checkout: &Path, tree: &Path) -> Result<String, String> {
    let from_checkout = path_from(&checkout.to_string_lossy(), &tree.to_string_lossy());
    let place = normalize(&Path::new(&self.path).join(from_checkout));

    self.held(tree, &place)
  }

  /// Where the shared repository of that name stands.
  pub(super) fn shared_place(&self, tree: &Path, name: &str) -> Result<String, String> {
    self.held(tree, &normalize(&Path::new(&self.shared).join(name)))
  }

  // The place, held to stand under the slot and apart from the bench, since laying a tree there deletes what
  // the tree does not hold.
  fn held(&self, tree: &Path, place: &Path) -> Result<String, String> {
    let bench = Path::new(&self.path);
    let root = Path::new(&self.root);
    let shared = Path::new(&self.shared);
    let inside = |outer: &Path| place.starts_with(outer) && place != outer;
    let held = (inside(root) || inside(shared))
      && !place.components().any(|part| part == Component::ParentDir)
      && !place.starts_with(bench)
      && !bench.starts_with(place);

    if held {
      return Ok(place.to_string_lossy().into_owned());
    }

    Err(fill_marks(
      &LANES.placed.close_outside,
      &[
        ("tree", &tree.to_string_lossy()),
        ("place", &place.to_string_lossy()),
        ("bench", &self.path),
      ],
    ))
  }
}

/// Why a set was not laid.
pub(super) enum Unlaid {
  /// A bench could not be made ready, with the line saying why.
  Unready(String),
  /// The main copies could not be held still, which the set's caller says.
  Unheld,
}

impl From<String> for Unlaid {
  fn from(why: String) -> Self {
    Self::Unready(why)
  }
}

/// The slots a set holds, in the order of its checkouts, let go when this is dropped.
pub(super) struct Slots {
  pub slots: Vec<Slot>,
  _held: Vec<HeldSeats>,
}

// The work tree the checkout's common git directory belongs to; the checkout itself where that directory is no
// work tree's `.git`.
fn main_work_tree(checkout: &Path) -> PathBuf {
  Command::new("git")
    .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
    .current_dir(checkout)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()
    .filter(|done| done.status.success())
    .map(|done| PathBuf::from(String::from_utf8_lossy(&done.stdout).trim()))
    .filter(|dir| dir.file_name().is_some_and(|name| name == ".git"))
    .and_then(|dir| dir.parent().map(Path::to_path_buf))
    .unwrap_or_else(|| checkout.to_path_buf())
}

impl MachinePlacement {
  /// The placement whose benches stand on this machine, reached by its own shell and running this binary;
  /// the line saying why where the settings do not read or the environment names no home.
  fn here(data_root: &Path, env: &Env) -> Result<Self, String> {
    let home = home_of(env)?;
    let mut settings = match PlacementSettings::read(data_root) {
      Some(settings) => settings?.own,
      None => toml::from_str::<MachineSettings>("").map_err(|why| {
        fill_marks(&LANES.placed.unsettled, &[("file", PLACEMENT_SETTINGS), ("why", &why.to_string())])
      })?,
    };

    if let Some(under_home) = settings.close_bench.strip_prefix("~/") {
      settings.close_bench = home.join(under_home).to_string_lossy().into_owned();
    }

    settings.destination = None;
    settings.machine = Some(LANES.placed.this_machine.clone());
    settings.ssh = vec!["sh".to_owned(), "-c".to_owned()];
    settings.testbed = std::env::current_exe()
      .map_err(|why| fill_marks(&LANES.placed.failed, &[("said", &why.to_string())]))?
      .to_string_lossy()
      .into_owned();

    Ok(Self {
      settings,
      home,
      deploy_tree: running_deploy_tree(),
      data_root: data_root.to_path_buf(),
      hook: machine_hook(data_root, &process_env()),
      // Nothing between this machine and its own shell breaks to be tried again.
      pauses: Vec::new(),
      ask_within: ask_within(),
      grace: grace(),
      beat: super::connection::beat(),
      let_go: LetGo::default(),
    })
  }

  /// The slots of the checkouts' repositories, one each, waited for in the order of the repositories' names so
  /// two sets never hold what the other waits for; none where two checkouts are of one repository, whose set
  /// takes the ordinary benches. `stop` raised gives the wait up, said as the line of a slot not taken.
  pub(super) fn close_slots(&self, checkouts: &[PathBuf], stop: &Stop) -> Result<Option<Slots>, String> {
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();

    for (at, checkout) in checkouts.iter().enumerate() {
      let name = Repository::read(checkout).map_err(|refused| refused.0)?.name();

      if by_name.insert(name, at).is_some() {
        return Ok(None);
      }
    }

    let root = self.settings.close_bench.trim_end_matches('/');
    let mut taken: Vec<Option<(String, PathBuf)>> = vec![None; checkouts.len()];
    let mut held = Vec::with_capacity(checkouts.len());

    for (name, at) in by_name {
      let seat = self.take_slot(&name, stop)?;
      let number = seat.seat().file_name().unwrap_or_default().to_string_lossy().into_owned();
      let main = main_work_tree(&checkouts[at]);
      let relative = main.strip_prefix(&self.home).unwrap_or(&main).to_path_buf();

      taken[at] = Some((format!("{root}/{name}/{number}"), relative));
      held.push(seat);
    }

    let taken: Vec<(String, PathBuf)> = taken.into_iter().flatten().collect();
    let shared = taken.first().map_or_else(String::new, |(slot, _)| format!("{slot}/{SHARED_DIR}"));
    let slots = taken
      .into_iter()
      .map(|(slot, main)| Slot {
        path: format!("{slot}/{}", main.to_string_lossy().trim_start_matches('/')),
        root: slot,
        shared: shared.clone(),
      })
      .collect();

    Ok(Some(Slots { slots, _held: held }))
  }

  // One of the repository's slots on this machine of the placement, the first free of them, waited for while
  // every one is held and said so.
  fn take_slot(&self, repository: &str, stop: &Stop) -> Result<HeldSeats, String> {
    let machine = self.settings.label();
    let dir = self.data_root.join(LOCKS_DIR).join(machine).join(repository);
    let seats: Vec<PathBuf> =
      (1..=LANES.numbers.close_benches).map(|number| dir.join(number.to_string())).collect();
    let said = fill_marks(&LANES.placed.close_waiting, &[("repository", repository), ("machine", machine)]);
    let millis = |span: Duration| i64::try_from(span.as_millis()).unwrap_or(i64::MAX);
    let (every, look) = (millis(standing_every()), millis(Stop::look_every()));
    let mut next_said = 0;
    let mut wait_on = |_: Option<&str>| {
      if stop.raised() {
        return None;
      }

      let now = now_ms();

      if now >= next_said {
        let _ = writeln!(std::io::stderr(), "{said}");
        next_said = now.saturating_add(every);
      }

      Some(next_said.min(now.saturating_add(look)))
    };

    std::fs::create_dir_all(&dir)
      .map_err(|why| fill_marks(&LANES.placed.failed, &[("said", &why.to_string())]))?;

    take_seats(
      &seats,
      0.0,
      SeatWait {
        lock: LockWait {
          holder: format!("{repository} {}", std::process::id()),
          wait_on: Some(&mut wait_on),
          rank: Rank::Next,
          ..LockWait::default()
        },
        seats: None,
        deployment_seat: None,
        front: false,
        spare: &|| Spare::Start,
        looked: None,
        gate: None,
      },
    )
    // A slot freed as the stop was raised is let go at once.
    .filter(|_| !stop.raised())
    .ok_or_else(|| said.clone())
  }

  /// Every checkout of a set made ready at its `HEAD` with its open files and the trees it reads, at its slot
  /// where the set has slots and at its own place under the runs' bench root otherwise; the benches, each
  /// knowing every checkout the set's run knows.
  pub(super) fn lay_set(
    &self,
    checkouts: &[PathBuf],
    slots: Option<&Slots>,
  ) -> Result<Vec<ReadyBench>, String> {
    let purposes: Vec<BenchFor<'_>> = (0..checkouts.len())
      .map(|at| slots.map_or(BenchFor::Run, |slots| BenchFor::Close(&slots.slots[at])))
      .collect();
    let places: Vec<String> = checkouts
      .iter()
      .zip(&purposes)
      .map(|(checkout, purpose)| purpose.bench_place(&self.settings, checkout, &self.home))
      .collect();
    let mut shared_copies: Vec<SharedCopy> = Vec::new();

    for (checkout, purpose) in checkouts.iter().zip(&purposes) {
      if let Ok(repo) = Repository::read(checkout)
        && let Some((copy, _)) = self.shared_copy_of(&repo, *purpose)?
        && !shared_copies.contains(&copy)
      {
        shared_copies.push(copy);
      }
    }

    // A close bench is the checkout's alone, so a tree another of the set reads is copied into each slot.
    let apart: &[String] = if slots.is_some() { &[] } else { &places };
    let mut benches = Vec::with_capacity(checkouts.len());

    for (checkout, purpose) in checkouts.iter().zip(&purposes) {
      let commit = super::git(checkout, &["rev-parse", "HEAD"]);

      benches.push(self.laid_ready(checkout, &commit, *purpose, apart, &shared_copies)?);
    }

    let mut known: Vec<String> = Vec::new();

    for one in benches.iter().flat_map(|bench| &bench.checkouts) {
      if !known.contains(one) {
        known.push(one.clone());
      }
    }

    for bench in &mut benches {
      bench.checkouts.clone_from(&known);
    }

    Ok(benches)
  }

  /// The set laid, and the words that run it there from the first bench. A close's words read what its
  /// checkouts stand on as they are asked, so they are asked right after the laying, and where a tree copied
  /// for it has moved by then the set is laid once more; the line saying so where it moved again.
  pub(super) fn lay_and_say(
    &self,
    ask: &SetAsk<'_>,
    slots: Option<&Slots>,
  ) -> Result<(Vec<ReadyBench>, Vec<String>), Unlaid> {
    for _ in 0..2 {
      // Held through the laying and the words, so every tree read is of one commit.
      let _held = (ask.hold)().ok_or(Unlaid::Unheld)?;
      let benches = self.lay_set(ask.checkouts, slots)?;
      let paths: Vec<String> =
        benches.iter().map(|bench| path_from(&benches[0].path, &bench.path)).collect();
      let words = std::iter::once(self.settings.testbed.clone()).chain((ask.words)(&paths)).collect();

      if benches.iter().flat_map(|bench| &bench.stood).all(Stood::still) {
        return Ok((benches, words));
      }
    }

    Err(Unlaid::Unready(LANES.placed.close_moved.clone()))
  }

  /// A close's check over several checkouts run in close benches of this machine, as the testbed's change
  /// check there, `SetAsk::words` naming each checkout from the first bench; none where the set takes no
  /// slots, so it is checked where it stands.
  fn run_here(&self, ask: &SetAsk<'_>) -> Result<Option<u8>, String> {
    let Some(slots) = self.close_slots(ask.checkouts, ask.stop)? else {
      return Ok(None);
    };
    let (benches, words) = match self.lay_and_say(ask, Some(&slots)) {
      Ok(laid) => laid,
      Err(Unlaid::Unheld) => return Ok(Some(NOT_RUN_EXIT_CODE)),
      Err(Unlaid::Unready(why)) => return Err(why),
    };

    for (checkout, bench) in ask.checkouts.iter().zip(&benches).skip(1) {
      if Repository::read(checkout).is_ok_and(|repo| !setup_lines(&repo).is_empty()) {
        let code = self.run_in_place(bench, &[SETUP_ALONE.to_owned()], ask)?;

        if code != 0 {
          return Ok(Some(code));
        }
      }
    }

    self.run_in_place(&benches[0], &words, ask).map(Some)
  }

  // The words run in a bench of this machine through the `placed` verb, its output this process's own.
  fn run_in_place(&self, bench: &ReadyBench, words: &[String], ask: &SetAsk<'_>) -> Result<u8, String> {
    let stop = ask.stop;

    if stop.raised() {
      return Ok(NOT_RUN_EXIT_CODE);
    }

    let line = self.placed_line(bench, words, true, false);
    let failed = |why: std::io::Error| fill_marks(&LANES.placed.failed, &[("said", &why.to_string())]);
    // The folder a testbed hands its words on from is the caller's: kept, the run would read the caller's
    // checkout rather than the bench.
    let mut command = self.ssh();

    command
      .arg(line)
      .env_remove(CALLED_FROM_VARIABLE)
      .env(TELL_VARIABLE, "1")
      .stdin(Stdio::piped());

    // Read off the settings as saved: this placement's own name no other machine.
    if PlacementSettings::read(&self.data_root)
      .and_then(Result::ok)
      .is_some_and(|saved| saved.set_steps_move())
    {
      command.env(PLACED_VARIABLE, PLACED_HERE);
    }

    // Its standard error goes to a file of this run's own and never a pipe: a process the run leaves running
    // would hold a pipe open, and reading it would wait for that process.
    let said = std::env::temp_dir().join(format!("bmo-testbed-bench-errors-{}", std::process::id()));
    let errors = std::fs::File::create(&said).map_err(failed)?;
    let mut child = command.stderr(errors).spawn().map_err(failed)?;
    let (ended, ending) = mpsc::channel::<()>();
    let heard = ask.heard;
    let status = std::thread::scope(|scope| {
      let said = &said;

      scope.spawn(move || hear_in_place(said, &ending, heard));

      let status = tie::waited(&mut child, (stop, self.beat));

      drop(ended);
      status
    });
    let _ = std::fs::remove_file(&said);
    let status = status.map_err(failed)?;

    if stop.raised() && !status.success() {
      return Ok(NOT_RUN_EXIT_CODE);
    }

    Ok(status.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(1))
  }
}

// The bench run's standard error passed on as it is written, but for the lines telling its steps and long
// tests, until `ending` says the run has ended and what it wrote has been read.
fn hear_in_place(said: &Path, ending: &mpsc::Receiver<()>, heard: &(dyn Fn(Marked) + Sync)) {
  let every = Duration::from_millis(MEASURES.numbers.heard_poll_ms);
  let Ok(file) = std::fs::File::open(said) else { return };
  let mut from = BufReader::new(file);
  let mut line = Vec::new();
  let mut to = std::io::stderr();

  let mut pass_on = |line: &[u8]| match marker_of(&String::from_utf8_lossy(line)) {
    Some(marked) => heard(marked),
    None => {
      let _ = to.write_all(line).and_then(|()| to.flush());
    }
  };

  loop {
    let over = !matches!(ending.recv_timeout(every), Err(RecvTimeoutError::Timeout));

    // A line still being written stays in `line` until its end has come.
    while from.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) && (over || line.ends_with(b"\n")) {
      pass_on(&line);
      line.clear();
    }

    if over {
      // Words the run ended on without ending their line.
      if !line.is_empty() {
        pass_on(&line);
      }

      break;
    }
  }
}

/// A close's check over several checkouts run in this machine's close benches: the code it ended with there, a
/// run not run where the benches could not be made ready, or none where the set takes no slots.
pub fn close_here(data_root: &Path, ask: &SetAsk<'_>) -> Option<u8> {
  let ran = MachinePlacement::here(data_root, ask.run.env).and_then(|here| {
    let code = here.run_here(ask)?;

    if code.is_some() {
      here.sweep_close();
    }

    Ok(code)
  });

  match ran {
    Ok(code) => code,
    Err(_) if ask.stop.raised() => Some(NOT_RUN_EXIT_CODE),
    Err(why) => {
      eprintln!("{why}");
      Some(NOT_RUN_EXIT_CODE)
    }
  }
}
