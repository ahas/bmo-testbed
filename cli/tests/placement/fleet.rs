//! Several placed machines together: every one asked at once, the ones that are down, loaded or short of disk
//! passed over alone, the run going once to one that takes it, waiting in the last line where none does, and the
//! least full chosen where the placement is even; and a run waiting here raced over all of them, run once.

use std::io::Write as _;
use std::time::Instant;

use bmo_testbed_cli::placement::Balance;
use bmo_testbed_core::placement::SetAsk;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{PlaceReason, Side, read_lane, take_turn_moving};
use bmo_testbed_core::turn_runs::{TurnRun, TurnRuns};

use bmo_testbed_cli::placement::LastResort;

use super::order::{far_apart, holding};
use super::runners_race::{beside_a_full_machine, went};
use super::runners_stand::{Ways, stand};
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Far {
  Takes,
  Down,
  Hung,
  Loaded,
  LowDisk,
  Full,
  // Free as the machines are asked, its seats all held by the time it is gone to.
  Filled,
  // Takes a run and holds the checkout's build, which it says when asked about it.
  Holds,
  HoldsLowDisk,
}

// A stand-in `ssh` on a far side of its own, `case` answering the lines it names before any runs there.
pub(super) fn far_ssh(dir: &Path, name: &str, case: &str) -> String {
  let ssh = dir.join(name);
  let text =
    dropping_ssh(dir, 0).replacen("exec sh -c", &format!("case \"$*\" in {case} esac\nexec sh -c"), 1);

  install(&text, &ssh);
  ssh.to_string_lossy().into_owned()
}

pub(super) fn machine(dir: &Path, at: usize, far: Far) -> MachinePlacement {
  let label = format!("machine-{}", at + 2);
  let mut machine = listed(dir, &label);

  machine.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();

  let filled = "*'status --fill'*) echo '0 3'; exit 0 ;; *'status --free'*) exit 1 ;;";
  let down = format!("*) echo >> '{}'; exit 255 ;;", dir.join(format!("asked-{label}")).display());
  // Hangs until the test lets it go; the guard ends a real hang alone, and leaves `waited-out` saying so.
  let hung = format!(
    "*) n=0; while [ ! -e '{go}' ] && [ $n -lt 2400 ]; do sleep 0.1; n=$((n+1)); done; \
     [ -e '{go}' ] || echo > '{out}'; exit 255 ;;",
    go = dir.join("let-go").display(),
    out = dir.join("waited-out").display(),
  );
  let holds = "*'status --fill --built '*' --build build:debug'*) echo '1 3 99999999999 built'; exit 0 ;;";
  let case = match far {
    Far::Takes | Far::LowDisk => "",
    Far::Holds | Far::HoldsLowDisk => holds,
    Far::Down => &down,
    Far::Hung => &hung,
    Far::Loaded => "*'status --fill'*|*'status --free'*) echo 'loaded'; exit 3 ;;",
    Far::Full => "*'status --fill'*) echo '3 3'; exit 0 ;; *'status --free'*) exit 1 ;;",
    Far::Filled => filled,
  };

  machine.settings.ssh = vec![far_ssh(dir, &format!("ssh-{label}"), case)];

  if matches!(far, Far::LowDisk | Far::HoldsLowDisk) {
    machine.settings.disk_paths = vec![dir.to_string_lossy().into_owned()];
    machine.settings.disk_free_gigabytes = Some(1e9);
  }

  machine
}

fn fleet(dir: &Path, fars: &[Far]) -> PlacedMachines {
  let mut machines: Vec<_> = fars.iter().enumerate().map(|(at, far)| machine(dir, at, *far)).collect();

  // Every machine, since the grace taken is the one of whichever answered first.
  if fars.iter().any(|far| matches!(far, Far::Hung)) {
    for machine in &mut machines {
      machine.grace = Duration::from_secs(1);
      // Longer than the hanging stand-in's guard, so a run that waits for its answer meets the guard.
      machine.ask_within = PATIENCE * 2;
    }
  }

  placed(machines)
}

// This machine's lanes empty under the directory, and no load making it loaded.
fn here(dir: &Path) -> Env {
  let mut env = data_env(dir);

  env.insert("BMO_TESTBED_LOCK".to_owned(), dir.join("here.lock").to_string_lossy().into_owned());
  env.insert(LOADED_VARIABLE.to_owned(), "100000000".to_owned());
  env
}

// The run placed, and the machines it ran on, one a line.
fn run_on(dir: &Path, placement: &PlacedMachines) -> (Option<u8>, String) {
  run_building(dir, placement, None)
}

// The same run, making the build named.
fn run_building(dir: &Path, placement: &PlacedMachines, build: Option<&str>) -> (Option<u8>, String) {
  run_in(dir, placement, &here(dir), build)
}

fn run_in(dir: &Path, placement: &PlacedMachines, env: &Env, build: Option<&str>) -> (Option<u8>, String) {
  let marker = dir.join("marker");
  let command = vec![
    "sh".to_owned(),
    "-c".to_owned(),
    format!("echo \"$BMO_TESTBED_MACHINE\" >> '{}'; exit 7", marker.display()),
  ];
  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: dir.join("repo"),
    env,
    turn: build.map(|_| TURN),
    invocation: None,
    begun: None,
    build,
  };
  let code = placement.place(&ask);

  (code, std::fs::read_to_string(marker).unwrap_or_default())
}

const TURN: &str = "a check";

// The turns kept of the building run's command: each machine's reused seconds, and on the first a build from
// nothing.
fn kept(dir: &Path, speeds: &[(&str, f64)], from_nothing: f64) {
  let runs = TurnRuns::of(&here(dir), &dir.join("repo").to_string_lossy(), TURN).unwrap();
  let keep = |machine: &str, ran_seconds, cold| {
    runs.keep(TurnRun {
      ran_seconds,
      ended: now_ms(),
      machine: Some(machine.to_owned()),
      cold: Some(cold),
      ..TurnRun::default()
    });
  };

  for (machine, seconds) in speeds {
    for _ in 0..LANES.choice.least_runs {
      keep(machine, *seconds, false);
    }
  }

  keep(speeds[0].0, from_nothing, true);
}

fn scene() -> (tempfile::TempDir, PathBuf) {
  let held = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(held.path()).unwrap();

  checkout(&dir.join("repo"), "testbed = 0\n");
  (held, dir)
}

fn outage_stands(dir: &Path, label: &str) -> bool {
  dir.join("data/testbed/placed-outage").join(label).exists()
}

#[test]
fn only_the_machines_down_loaded_or_short_of_disk_are_passed_over_and_the_run_goes_once() {
  let fleets: [&[Far]; 5] = [
    &[Far::Takes],
    &[Far::Down, Far::Takes],
    &[Far::Loaded, Far::Takes],
    &[Far::LowDisk, Far::Takes],
    &[Far::Down, Far::Loaded, Far::LowDisk, Far::Takes, Far::Loaded],
  ];

  for fars in fleets {
    let (_held, dir) = scene();
    let takes = fars.iter().position(|far| *far == Far::Takes).unwrap();
    let ran = run_on(&dir, &fleet(&dir, fars));

    assert_eq!(ran, (Some(7), format!("machine-{}\n", takes + 2)));

    for (at, far) in fars.iter().enumerate() {
      assert_eq!(outage_stands(&dir, &format!("machine-{}", at + 2)), *far == Far::Down, "machine {at}");
    }
  }
}

#[test]
fn a_run_goes_to_a_fast_machine_over_a_slow_holder_until_the_build_costs_more_and_is_kept() {
  for (from_nothing, ran) in [(20.0, "machine-2\n"), (1000.0, "machine-3\n")] {
    let (_held, dir) = scene();
    let mut placement = fleet(&dir, &[Far::Takes, Far::Holds]);

    placement.balance = Balance::Soonest;
    kept(&dir, &[("machine-2", 10.0), ("machine-3", 40.0)], from_nothing);

    assert_eq!(run_building(&dir, &placement, Some("build:debug")), (Some(7), ran.to_owned()));

    let runs = TurnRuns::of(&here(&dir), &dir.join("repo").to_string_lossy(), TURN)
      .unwrap()
      .every_run();
    let last = runs.last().unwrap();

    assert_eq!(
      (last.machine.as_deref(), last.cold),
      (Some(ran.trim()), Some(ran == "machine-2\n")),
      "the run sent is kept with whether it built from nothing"
    );
  }
}

#[test]
fn with_no_line_here_a_run_whose_freed_seat_was_taken_still_goes_to_that_machine_when_it_frees_again() {
  let (_held, dir) = scene();
  let shown = dir.display();
  // Full until the file of its own stands, each asking counted; the first machine's freed seat is gone, once,
  // by the time the run is sent to take it.
  let machines: Vec<MachinePlacement> = (0..2)
    .map(|at| {
      let lost = if at == 0 {
        format!("*'status --free'*) [ -e '{shown}/lost' ] || {{ : > '{shown}/lost'; exit 1; }} ;;")
      } else {
        String::new()
      };
      let case = format!(
        "*'status --fill'*) echo >> '{shown}/asked-{at}'; \
         if [ -e '{shown}/freed-{at}' ]; then echo '0 3 99999999999'; else echo '3 3 99999999999'; fi; exit 0 ;; \
         {lost}"
      );
      let mut machine = machine(&dir, at, Far::Takes);

      machine.settings.ssh = vec![far_ssh(&dir, &format!("ssh-freed-{at}"), &case)];
      machine
    })
    .collect();
  let mut placement = placed(machines);

  placement.balance = Balance::Soonest;
  placement.order = vec![Ordered::Placed(0), Ordered::Placed(1)];
  kept(&dir, &[("machine-2", 10.0), ("machine-3", 40.0)], 20.0);

  let asked = || std::fs::read_to_string(dir.join("asked-1")).unwrap_or_default().lines().count();
  let ran = std::thread::scope(|scope| {
    scope.spawn(|| {
      until("both asked again while full", || asked() > 1, PATIENCE);
      std::fs::write(dir.join("freed-0"), "").unwrap();
    });

    let mut env = here(&dir);

    env.insert(MOVE_PACE_VARIABLE.to_owned(), "100".to_owned());
    run_in(&dir, &placement, &env, Some("build:debug"))
  });

  assert!(dir.join("lost").exists(), "the freed seat was not lost once");
  assert_eq!(ran, (Some(7), "machine-2\n".to_owned()));
}

#[test]
fn with_no_seat_free_anywhere_a_run_joins_no_other_machines_line_while_it_can_stand_here() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Full]);

  placement.balance = Balance::Soonest;
  placement.order = vec![Ordered::Placed(0), Ordered::Here];

  let _here = holding(&dir.join("here.lock"), Lane::Wide);
  let mut env = here(&dir);

  env.insert("BMO_TESTBED_SEATS".to_owned(), "1".to_owned());

  assert_eq!(run_in(&dir, &placement, &env, None), (None, String::new()));
}

#[test]
fn a_holder_short_of_disk_passes_the_run_to_another_machine_once() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Takes, Far::HoldsLowDisk]);

  placement.balance = Balance::Soonest;
  kept(&dir, &[("machine-3", 10.0), ("machine-2", 10.0)], 100.0);

  assert_eq!(run_building(&dir, &placement, Some("build:debug")), (Some(7), "machine-2\n".to_owned()));
}

#[test]
fn a_machine_that_hangs_keeps_no_building_run_from_this_machine() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Hung]);

  placement.balance = Balance::Soonest;
  placement.order = vec![Ordered::Here, Ordered::Placed(0)];

  let ran = run_building(&dir, &placement, Some("build:debug"));
  let waited_out = dir.join("waited-out").exists();

  std::fs::write(dir.join("let-go"), "").unwrap();
  assert_eq!(ran, (None, String::new()));
  assert!(!waited_out, "the run waited for the hanging machine's answer");
}

// The building run waited for here and on the placed machines: where it ran, one a line.
fn move_building(dir: &Path, placement: &PlacedMachines) -> String {
  let marker = dir.join("marker");
  let line = format!("echo \"$BMO_TESTBED_MACHINE\" >> '{}'", marker.display());
  let command = ["sh".to_owned(), "-c".to_owned(), line];
  let mut env = here(dir);

  // A head start no run here outlasts, so this machine's line is stood in only for a run that was not sent.
  env.insert(MOVE_PACE_VARIABLE.to_owned(), "60000".to_owned());

  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: dir.join("repo"),
    env: &env,
    turn: Some(TURN),
    invocation: None,
    begun: None,
    build: Some("build:debug"),
  };

  placement.place_moving(&ask, &mut |race| {
    if race.claim(Side::Here) {
      let mut ran = std::fs::OpenOptions::new().create(true).append(true).open(&marker).unwrap();

      writeln!(ran, "here").unwrap();
    }
  });
  std::fs::read_to_string(&marker).unwrap_or_default()
}

#[test]
fn a_run_a_free_machine_would_stand_for_is_sent_first_to_the_holder_of_its_build() {
  for (far, ran) in [(Far::Holds, "machine-2\n"), (Far::HoldsLowDisk, "here\n")] {
    let (_held, dir) = scene();
    let mut placement = fleet(&dir, &[far]);

    placement.balance = Balance::Soonest;
    kept(&dir, &[("machine-2", 10.0)], 100.0);
    placement.order = vec![Ordered::Here, Ordered::Placed(0)];

    assert_eq!(move_building(&dir, &placement), ran);
  }
}

#[test]
fn of_two_machines_freeing_together_a_waiting_run_goes_once_to_the_holder_of_its_build() {
  let (_held, dir) = scene();
  let shown = dir.display();
  // Full as the run first chooses; then free, answering once both are asked, the holder later in the order.
  let waited = |at: usize, built: &str| {
    let case = format!(
      "*'status --fill --built '*) echo '3 3 99999999999 {built}'; exit 0 ;; \
       *'status --fill'*) : > '{shown}/heard-{at}'; \
       while [ $(ls '{shown}' | grep -c '^heard-') -lt 2 ] && [ -d '{shown}' ]; do sleep 0.02; done; \
       echo '0 3 99999999999'; exit 0 ;;"
    );
    let mut machine = machine(&dir, at, Far::Takes);

    machine.settings.ssh = vec![far_ssh(&dir, &format!("ssh-waited-{at}"), &case)];
    machine.grace = PATIENCE;
    machine
  };
  let mut placement = placed(vec![waited(0, ""), waited(1, "built")]);

  placement.balance = Balance::Soonest;
  kept(&dir, &[("machine-2", 10.0), ("machine-3", 10.0)], 100.0);

  placement.order = vec![Ordered::Here, Ordered::Placed(0), Ordered::Placed(1)];

  // The one seat here, held by a process of its own since a line never shows a waiter its own holder's.
  let lock = dir.join("here.lock");
  let free = dir.join("free");
  // Gives the seat up by itself after a minute, so a run that never moves ends here and fails the test.
  let until_free = format!(
    "n=0; while [ ! -e '{}' ] && [ -d '{shown}' ] && [ $n -lt 3000 ]; do sleep 0.02; n=$((n+1)); done",
    free.display()
  );
  let mut holder = testbed(
    &dir.join("repo"),
    &dir.join("holder"),
    &["run", "--adapter", "plain", "--", "sh", "-c", &until_free],
  )
  .env("BMO_TESTBED_LOCK", &lock)
  .env("BMO_TESTBED_SEATS", "1")
  .env("HOME", &dir)
  .spawn()
  .unwrap();

  until("the seat here held", || !read_queue(&lock).holders.is_empty(), PATIENCE);

  let marker = dir.join("marker");
  let line = format!("echo \"$BMO_TESTBED_MACHINE\" >> '{}'", marker.display());
  let command = ["sh".to_owned(), "-c".to_owned(), line];
  let mut env = here(&dir);

  env.insert("BMO_TESTBED_SEATS".to_owned(), "1".to_owned());
  env.insert("BMO_TESTBED_SEAT_FREE_GB".to_owned(), "0".to_owned());
  // The head start, four paces, outlasts the first choice, so this side stands once that has been heard.
  env.insert(MOVE_PACE_VARIABLE.to_owned(), "500".to_owned());

  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: dir.join("repo"),
    env: &env,
    turn: Some(TURN),
    invocation: None,
    begun: None,
    build: Some("build:debug"),
  };
  let mut ran_here = false;

  placement.place_moving(&ask, &mut |race| {
    let turn = TurnAsk {
      command: "a check".to_owned(),
      invocation: None,
      lane: Lane::Wide,
      say: &|_| {},
      path: None,
      env: env.clone(),
      checkout: dir.join("repo").to_string_lossy().into_owned(),
      poll: Some(Duration::from_millis(10)),
      notice_seconds: None,
    };

    ran_here = take_turn_moving(&turn, &Stop::default(), race).had();
  });
  std::fs::write(&free, "").unwrap();
  holder.wait().unwrap();

  assert!(!ran_here);
  assert_eq!(std::fs::read_to_string(marker).unwrap(), "machine-3\n");
}

#[test]
fn a_silent_machine_is_passed_by_for_one_that_answers_and_is_not_waited_out() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Hung, Far::Takes]);

  placement.balance = Balance::Soonest;
  placement.order = every(&placement);
  kept(&dir, &[("machine-2", 1.0), ("machine-3", 10.0)], 100.0);

  let ran = run_building(&dir, &placement, Some("build:debug"));
  let waited_out = dir.join("waited-out").exists();

  std::fs::write(dir.join("let-go"), "").unwrap();
  assert_eq!(ran, (Some(7), "machine-3\n".to_owned()));
  assert!(!waited_out, "the run waited for the hanging machine's answer");
}

#[test]
fn where_no_machine_takes_the_run_it_waits_in_the_line_of_the_last_one_not_loaded() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Full, Far::Full, Far::Loaded]);

  placement.order = placement.combined_order.clone();

  assert_eq!(run_on(&dir, &placement), (Some(7), "machine-3\n".to_owned()));
}

// A machine that answers only its fill, and that only once all `of` of the machines have been asked.
fn filled(dir: &Path, at: usize, fill: &str, of: usize) -> MachinePlacement {
  let mut machine = machine(dir, at, Far::Takes);
  let dir_shown = dir.display();
  let case = format!(
    "*'status --fill'*) : > '{dir_shown}/heard-{at}'; \
     while [ $(ls '{dir_shown}' | grep -c '^heard-') -lt {of} ] && [ -d '{dir_shown}' ]; do sleep 0.02; done; \
     echo '{fill}'; exit 0 ;;"
  );

  machine.settings.ssh = vec![far_ssh(dir, &format!("ssh-fill-{at}"), &case)];
  machine
}

fn every(placement: &PlacedMachines) -> Vec<Ordered> {
  placement.combined_order.clone()
}

#[test]
fn an_even_choice_of_one_two_or_five_takes_the_least_full_and_asks_them_all_at_once() {
  for fills in [&["2 3"][..], &["2 3", "1 3"], &["3 3", "2 3", "2 3", "1 3", "2 3"]] {
    let (_held, dir) = scene();
    let machines = fills.iter().enumerate().map(|(at, fill)| filled(&dir, at, fill, fills.len())).collect();
    let placement = placed(machines);
    let least = fills.iter().position(|fill| fill.starts_with('1')).unwrap_or(0);
    let chosen = placement.least_full(&every(&placement), &here(&dir), Lane::Wide);

    assert_eq!(chosen, Some(Ordered::Placed(least)));
  }
}

#[test]
fn a_machine_that_hangs_keeps_no_run_from_another() {
  let (_held, dir) = scene();
  let placement = fleet(&dir, &[Far::Hung, Far::Takes]);
  let ran = run_on(&dir, &placement);
  let waited_out = dir.join("waited-out").exists();

  std::fs::write(dir.join("let-go"), "").unwrap();
  assert_eq!(ran, (Some(7), "machine-3\n".to_owned()));
  assert!(!waited_out, "the run waited for the hanging machine's answer");
}

#[test]
fn a_machine_that_fills_after_it_was_asked_is_waited_for_where_no_other_answers() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Down, Far::Filled]);

  placement.order = every(&placement);

  assert_eq!(run_on(&dir, &placement), (Some(7), "machine-3\n".to_owned()));
}

#[test]
fn a_machine_found_down_is_not_tried_again_once_the_chosen_one_turns_the_run_away() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Down, Far::LowDisk]);

  placement.order = every(&placement);

  assert_eq!(run_on(&dir, &placement), (None, String::new()));
  assert_eq!(std::fs::read_to_string(dir.join("asked-machine-2")).unwrap(), "\n");
}

#[test]
fn an_even_choice_passes_a_machine_that_cannot_be_reached_over_a_full_one() {
  let (_held, dir) = scene();
  let placement = fleet(&dir, &[Far::Down, Far::Full]);

  assert_eq!(
    placement.least_full(&every(&placement), &here(&dir), Lane::Wide),
    Some(Ordered::Placed(1))
  );
}

#[test]
fn a_set_passes_a_machine_that_is_down_and_runs_once_on_the_next() {
  let (_held, dir) = scene();
  let placement = fleet(&dir, &[Far::Down, Far::Takes]);
  let marker = dir.join("marker");
  let line = format!("echo \"$BMO_TESTBED_MACHINE\" >> '{}'; exit 7", marker.display());
  let words =
    move |_: &[String]| ["run", "--adapter", "plain", "--", "sh", "-c", &line].map(str::to_owned).to_vec();
  let env = here(&dir);
  let command = ["check".to_owned()];
  let checkouts = [dir.join("repo")];
  let ask = SetAsk {
    run: PlaceAsk {
      asked: Instant::now(),
      command: &command,
      adapter: None,
      lane: Lane::Wide,
      programs: &[],
      cwd: dir.join("repo"),
      env: &env,
      turn: Some(&LANES.choice.set_command),
      invocation: None,
      begun: None,
      build: None,
    },
    checkouts: &checkouts,
    words: &words,
    heard: &|_| {},
    stop: &Stop::default(),
    hold: &|| Some(Vec::new()),
  };

  assert_eq!(placement.place_set(&ask), Some(7));
  assert_eq!(std::fs::read_to_string(marker).unwrap(), "machine-3\n");

  let kept = TurnRuns::of(&env, &dir.join("repo").to_string_lossy(), &LANES.choice.set_command)
    .unwrap()
    .every_run();

  assert_eq!(kept.last().and_then(|run| run.machine.as_deref()), Some("machine-3"));
}

// This machine and `count` placed ones of a seat each, every lane held, a run of the binary waiting here.
struct Waiting {
  _keep: tempfile::TempDir,
  dir: PathBuf,
  repo: PathBuf,
}

impl Waiting {
  // `case` answers the lines sent to the machine at `at` before any runs there; `keys` stand in its table.
  fn new(
    count: usize,
    here_first: bool,
    case: &dyn Fn(usize) -> String,
    keys: &dyn Fn(usize) -> String,
  ) -> Self {
    let (keep, dir) = scene();
    let names: Vec<String> = (0..count).map(|at| format!("\"machine-{}\"", at + 2)).collect();
    let here = format!("\"{}\"", LANES.placed.here);
    let order = if here_first { [vec![here], names].concat() } else { [names, vec![here]].concat() };
    let mut settings = format!("order = [{}]\n", order.join(", "));

    for at in 0..count {
      let ssh = dir.join(format!("ssh-{at}"));
      let text = far_apart(&format!("case \"$*\" in {} esac", case(at)))
        .replace("far.lock", &format!("far-{at}.lock"));

      install(&text, &ssh);
      settings.push_str(&format!(
        "[[machines]]\nmachine = \"machine-{}\"\ndestination = \"stand\"\nbench = \"{}\"\nssh = [\"{}\"]\ntestbed = \"{}\"\ndisk_free_gigabytes = 0.0\n{}",
        at + 2,
        dir.join(format!("bench-{at}")).display(),
        ssh.display(),
        env!("CARGO_BIN_EXE_bmo-testbed"),
        keys(at),
      ));
    }

    std::fs::create_dir_all(dir.join("env")).unwrap();
    std::fs::write(dir.join("env/placement.toml"), settings).unwrap();

    let repo = dir.join("repo");

    Self {
      _keep: keep,
      dir,
      repo,
    }
  }

  fn far(&self, at: usize) -> TestbedTurn {
    holding(&self.dir.join(format!("far-{at}.lock")), Lane::Wide)
  }

  fn here(&self) -> TestbedTurn {
    holding(&self.dir.join("testbed.lock"), Lane::Wide)
  }

  // The command line writing down where the run went.
  fn marking(&self) -> String {
    format!("echo \"${{BMO_TESTBED_MACHINE:-here}}\" >> {}", self.dir.join("marker").display())
  }

  fn start(&self) -> std::process::Child {
    self.start_line(&self.marking())
  }

  // A start whose machines still to answer are waited for a second.
  fn start_graced(&self) -> std::process::Child {
    self
      .command(&self.marking())
      .env("BMO_TESTBED_PLACED_GRACE_MS", "1000")
      .spawn()
      .expect("the binary starts")
  }

  fn start_line(&self, line: &str) -> std::process::Child {
    self.command(line).spawn().expect("the binary starts")
  }

  fn command(&self, line: &str) -> std::process::Command {
    let mut command =
      testbed(&self.repo, &self.dir, &["run", "--adapter", "plain", "--", "sh", "-c", line]);

    command
      .env("HOME", &self.dir)
      .env_remove("BMO_TESTBED_MACHINE")
      .env("BMO_TESTBED_SEATS", "1")
      .env("BMO_TESTBED_SEAT_FREE_GB", "0")
      .env(MOVE_PACE_VARIABLE, "50")
      .stdout(std::process::Stdio::piped())
      .stderr(std::process::Stdio::piped());
    command
  }

  fn ran(&self) -> String {
    std::fs::read_to_string(self.dir.join("marker")).unwrap_or_default()
  }

  fn in_line(&self) {
    until(
      "the run waiting here",
      || !read_queue(&self.dir.join("testbed.lock")).waiting.is_empty(),
      PATIENCE,
    );
  }
}

fn plain(_: usize) -> String {
  String::new()
}

#[test]
fn a_run_waiting_here_runs_once_on_whichever_of_one_two_or_five_frees_first() {
  for count in [1, 2, 5] {
    let waiting = Waiting::new(count, true, &plain, &plain);
    let here = waiting.here();
    let mut far: Vec<_> = (0..count).map(|at| Some(waiting.far(at))).collect();
    let run = waiting.start();

    waiting.in_line();
    assert_eq!(waiting.ran(), "");
    far[count - 1] = None;

    let done = finished(run);

    drop(here);
    assert_eq!(done.code, 0, "{count}\n{}\n{}", done.out, done.err);
    assert_eq!(waiting.ran(), format!("machine-{}\n", count + 1), "{}", done.err);
  }
}

#[test]
fn machines_freeing_at_the_same_moment_run_it_once() {
  for count in [2, 5] {
    let waiting = Waiting::new(count, true, &plain, &plain);
    let here = waiting.here();
    let far: Vec<_> = (0..count).map(|at| waiting.far(at)).collect();
    let run = waiting.start();

    waiting.in_line();
    drop(far);

    let done = finished(run);

    drop(here);
    assert_eq!(done.code, 0, "{count}\n{}\n{}", done.out, done.err);
    assert_eq!(waiting.ran().lines().count(), 1, "{}\n{}", waiting.ran(), done.err);
  }
}

#[test]
fn a_machine_the_run_was_sent_to_while_looked_at_is_not_sent_it_again() {
  // Events force the overlap, however slow the computer: the run is sent first to machine-3 only once it is
  // looked at there too, and that look ends only once machine-3 has what was sent first, which it holds until
  // a second run arrives.
  let wait = |file: &str, lines: u32, tries: u32| {
    format!(
      "n=0; while [ $(cat \"$BMO_DATA_DIR/{file}\" 2>/dev/null | wc -l) -lt {lines} ] && [ $n -lt {tries} ]; \
       do sleep 0.05; n=$((n+1)); done"
    )
  };
  let case = |at: usize| match at {
    // Answers the choice of the one sent first once machine-3 was asked twice, the second time by its look.
    0 => format!("*'status --fill'*) {}; sleep 1; echo loaded; exit 3 ;;", wait("asked", 2, 600)),
    1 => format!(
      "*'status --fill'*) echo >> \"$BMO_DATA_DIR/asked\" ;; *' placed '*) echo >> \"$BMO_DATA_DIR/sent\"; {} ;;",
      wait("sent", 2, 100)
    ),
    // Never chosen first; its look holds machine-3's from going until the run was sent there.
    _ => format!("*'status --fill'*) {}; echo loaded; exit 3 ;;", wait("sent", 1, 600)),
  };
  let keys = |at: usize| if at == 2 { "after_seconds = 0\n".to_owned() } else { String::new() };
  let waiting = Waiting::new(3, true, &case, &keys);
  let here = waiting.here();
  let run = waiting
    .command(&waiting.marking())
    .env("BMO_TESTBED_PLACED_GRACE_MS", PATIENCE.as_millis().to_string())
    .spawn()
    .expect("the binary starts");
  let done = finished(run);

  drop(here);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(waiting.ran(), "machine-3\n", "{}", done.err);

  let sent = std::fs::read_to_string(waiting.dir.join("sent")).unwrap();

  assert_eq!(sent.lines().count(), 1, "{}", done.err);
}

#[test]
fn a_run_whose_machine_breaks_under_it_ends_once_on_another() {
  let broke = |at: usize| {
    if at == 0 {
      format!(
        "*\" placed \"*) echo \"{}\" >&2; {}; : > \"$BMO_DATA_DIR/broke\"; exit 255 ;;",
        LANES.placed.turn_came,
        reading_to_go()
      )
    } else {
      String::new()
    }
  };
  let waiting = Waiting::new(2, false, &broke, &plain);
  let here = waiting.here();
  let far = waiting.far(1);
  let run = waiting.start();

  until("the connection broken", || waiting.dir.join("broke").exists(), PATIENCE);
  drop(far);

  let done = finished(run);

  drop(here);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(waiting.ran(), "machine-3\n", "{}", done.err);
}

#[test]
fn a_machine_that_hangs_asked_copied_to_or_waited_on_holds_the_run_back_from_nothing() {
  for hung in [
    "*) sleep 600 ;;",
    "true) sleep 600 ;;",
    "*'git '*) sleep 600 ;;",
    "*\" placed \"*) sleep 600 ;;",
  ] {
    let case = |at: usize| if at == 0 { hung.to_owned() } else { String::new() };

    // To the healthy machine, then back to this one.
    for on_healthy in [true, false] {
      let waiting = Waiting::new(2, false, &case, &plain);
      let here = waiting.here();
      let far = waiting.far(1);
      let began = Instant::now();
      // The unanswering machine is waited for no longer than the grace.
      let run = waiting.start_graced();

      waiting.in_line();

      let (freed, kept) = if on_healthy { (far, here) } else { (here, far) };

      drop(freed);

      let done = finished(run);

      drop(kept);
      assert_eq!(done.code, 0, "{hung} {on_healthy}\n{}\n{}", done.out, done.err);
      assert_eq!(waiting.ran(), if on_healthy { "machine-3\n" } else { "here\n" }, "{hung}\n{}", done.err);
      assert!(began.elapsed() < PATIENCE, "{hung} {on_healthy} {:?}", began.elapsed());
    }
  }
}

#[test]
fn a_machine_with_a_long_wait_of_its_own_is_neither_sent_to_first_nor_moved_to_early() {
  let slow = |at: usize| if at == 0 { "after_seconds = 3600\n".to_owned() } else { String::new() };
  let waiting = Waiting::new(2, false, &plain, &slow);
  let here = waiting.here();
  let far = waiting.far(1);
  let run = waiting.start();

  waiting.in_line();
  drop(far);

  let done = finished(run);

  drop(here);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(waiting.ran(), "machine-3\n", "{}", done.err);
}

#[test]
fn an_even_waiting_run_goes_to_the_least_full_of_the_machines_with_room() {
  // Each machine answers how full it is only once both have been asked, so both are still being asked when the
  // first answer comes.
  let filled = |at: usize| {
    let taken = if at == 0 { 2 } else { 1 };

    format!(
      "*'status --fill'*) : > \"$BMO_DATA_DIR/heard-{at}\"; \
       while [ $(ls \"$BMO_DATA_DIR\" | grep -c '^heard-') -lt 2 ] && [ -d \"$BMO_DATA_DIR\" ]; \
       do sleep 0.02; done; echo '{taken} 3'; exit 0 ;;"
    )
  };
  let now = |_: usize| "after_seconds = 0\n".to_owned();
  let waiting = Waiting::new(2, false, &filled, &now);
  let file = waiting.dir.join("env/placement.toml");
  let settings = std::fs::read_to_string(&file).unwrap();

  std::fs::write(&file, format!("balance = \"even\"\n{settings}")).unwrap();

  let here = waiting.here();
  // A pace this long has each machine looked at once, and no second one sent to however late the first starts.
  let run = waiting
    .command(&waiting.marking())
    .env(MOVE_PACE_VARIABLE, PATIENCE.as_millis().to_string())
    .spawn()
    .expect("the binary starts");
  let done = finished(run);

  drop(here);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(waiting.ran(), "machine-3\n", "{}", done.err);
}

#[test]
fn a_whole_suite_and_a_whole_check_go_where_they_are_expected_to_end_first_and_are_kept() {
  for (verb, kept_as) in [("suite", &SUITE.run.whole), ("check", &LANES.choice.check_command)] {
    let waiting = Waiting::new(2, false, &plain, &plain);
    let env = data_env(&waiting.dir);
    let runs = TurnRuns::of(&env, &waiting.repo.to_string_lossy(), kept_as).unwrap();

    // A check is placed whole only where the order leaves this machine out.
    let file = waiting.dir.join("env/placement.toml");
    let settings = std::fs::read_to_string(&file).unwrap();

    std::fs::write(&file, settings.replace(&format!(", \"{}\"]", LANES.placed.here), "]")).unwrap();
    // The time there counts from the first turn, so the check takes one.
    std::fs::write(
      waiting.repo.join("testbed.toml"),
      "testbed = 0\n\n[[check.step]]\nid = \"turn\"\ncommand = \"true\"\nlane = \"wide\"\n",
    )
    .unwrap();

    // The later of the two is the faster, which the least full would not choose.
    for (machine, ran_seconds) in [("machine-2", 40.0), ("machine-3", 10.0)] {
      for _ in 0..LANES.choice.least_runs {
        runs.keep(TurnRun {
          ran_seconds,
          ended: now_ms(),
          machine: Some(machine.to_owned()),
          cold: Some(false),
          ..TurnRun::default()
        });
      }
    }

    // The stand-in far side shares the data root, so its own turn is kept too, under no machine.
    let sent = || runs.every_run().into_iter().filter_map(|run| run.machine).collect::<Vec<_>>();
    let before = sent().len();
    let mut command = testbed(&waiting.repo, &waiting.dir, &[verb]);

    command
      .env("HOME", &waiting.dir)
      .env_remove("BMO_TESTBED_MACHINE")
      .env("BMO_TESTBED_SEAT_FREE_GB", "0")
      .stdout(std::process::Stdio::piped())
      .stderr(std::process::Stdio::piped());

    let done = finished(command.spawn().expect("the binary starts"));
    let kept = sent();

    assert_eq!(kept.len(), before + 1, "{verb}\n{}\n{}", done.out, done.err);
    assert_eq!(kept.last().map(String::as_str), Some("machine-3"), "{verb}\n{}", done.err);
  }
}

// Lets every held command go, a failed assertion's too.
struct Released(PathBuf);

impl Drop for Released {
  fn drop(&mut self) {
    let _ = std::fs::write(&self.0, "");
  }
}

#[test]
fn twice_as_many_commands_as_seats_each_run_once_with_one_two_or_five_machines() {
  for count in [1, 2, 5] {
    let waiting = Waiting::new(count, true, &plain, &plain);
    let released = Released(waiting.dir.join("release"));
    // This machine and each placed one has a seat; a command holds its seat until the release.
    let seats = count + 1;
    let runs: Vec<_> = (0..seats * 2)
      .map(|number| {
        waiting.start_line(&format!(
          "echo \"{number} ${{BMO_TESTBED_MACHINE:-here}}\" >> {marker}; n=0; \
           while [ ! -e {release} ] && [ $n -lt 2400 ]; do sleep 0.1; n=$((n+1)); done",
          marker = waiting.dir.join("marker").display(),
          release = released.0.display(),
        ))
      })
      .collect();

    until("every seat taken", || waiting.ran().lines().count() >= seats, PATIENCE);
    drop(released);

    for run in runs {
      let done = finished(run);

      assert_eq!(done.code, 0, "{count}\n{}\n{}", done.out, done.err);
    }

    let ran = waiting.ran();
    let mut numbers: Vec<usize> =
      ran.lines().map(|line| line.split_once(' ').unwrap().0.parse().unwrap()).collect();

    numbers.sort_unstable();
    assert_eq!(numbers, (0..seats * 2).collect::<Vec<_>>(), "{count}\n{ran}");

    for at in 0..count {
      let machine = format!(" machine-{}", at + 2);

      assert!(ran.lines().any(|line| line.ends_with(&machine)), "{count}\n{ran}");
    }
  }
}

// A folder holding the programs named, which only a `PATH` naming it finds.
fn holding_programs(dir: &Path, name: &str, programs: &[&str]) -> PathBuf {
  let bin = dir.join(name);

  std::fs::create_dir_all(&bin).unwrap();

  for program in programs {
    install("#!/bin/sh\n", &bin.join(program));
  }

  bin
}

// A machine whose every line is written down, with the program on its `PATH` alone where `has` says so, and
// `first` answering the lines it names before that.
fn providing(dir: &Path, at: usize, has: bool, first: &str) -> MachinePlacement {
  let mut machine = machine(dir, at, Far::Takes);
  let lines = dir.join("lines");
  let path = if has {
    format!("export PATH='{}':\"$PATH\"", holding_programs(dir, "provided", &[PROGRAM]).display())
  } else {
    ":".to_owned()
  };
  let case = format!("{first} *) echo \"$*\" >> '{}'; {path} ;;", lines.display());

  machine.settings.ssh = vec![far_ssh(dir, &format!("providing-{at}"), &case)];
  machine
}

const PROGRAM: &str = "sample-program";

// The run of a command needing `programs`, waiting here where the placement says so: the code it ended with
// elsewhere, whether it ran here, and the machines it ran on.
fn moved(dir: &Path, placement: &PlacedMachines, programs: &[String]) -> (Option<u8>, bool, String) {
  let marker = dir.join("marker");
  let command = vec![
    "sh".to_owned(),
    "-c".to_owned(),
    format!("echo \"$BMO_TESTBED_MACHINE\" >> '{}'; exit 7", marker.display()),
  ];
  let mut env = here(dir);

  env.insert(MOVE_PACE_VARIABLE.to_owned(), "50".to_owned());

  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs,
    cwd: dir.join("repo"),
    env: &env,
    turn: None,
    invocation: None,
    begun: None,
    build: None,
  };
  let mut here_too = false;
  let ended = placement.place_moving(&ask, &mut |_| here_too = true);

  (
    ended.map(|ended| ended.code),
    here_too,
    std::fs::read_to_string(marker).unwrap_or_default(),
  )
}

#[test]
fn a_machine_lacking_a_program_is_passed_over_and_none_is_asked_where_no_program_is_named() {
  for programs in [vec![PROGRAM.to_owned()], Vec::new()] {
    let (_held, dir) = scene();
    let placement = placed(vec![providing(&dir, 0, false, ""), providing(&dir, 1, true, "")]);
    let command = vec![
      "sh".to_owned(),
      "-c".to_owned(),
      format!("echo \"$BMO_TESTBED_MACHINE\" >> '{}'", dir.join("marker").display()),
    ];
    let env = here(&dir);
    let code = placement.place(&PlaceAsk {
      asked: Instant::now(),
      command: &command,
      adapter: Some("plain"),
      lane: Lane::Wide,
      programs: &programs,
      cwd: dir.join("repo"),
      env: &env,
      turn: None,
      invocation: None,
      begun: None,
      build: None,
    });
    let ran = std::fs::read_to_string(dir.join("marker")).unwrap_or_default();
    let lines = std::fs::read_to_string(dir.join("lines")).unwrap();

    assert_eq!(code, Some(0));
    assert_eq!(ran, if programs.is_empty() { "machine-2\n" } else { "machine-3\n" });
    assert_eq!(lines.contains("command -v"), !programs.is_empty(), "{lines}");
  }
}

#[test]
fn a_run_this_machine_lacks_a_program_for_goes_to_one_that_has_it_and_stays_where_none_does() {
  let programs = [PROGRAM.to_owned()];
  let (_held, dir) = scene();
  let both = placed(vec![providing(&dir, 0, false, ""), providing(&dir, 1, true, "")]);

  assert_eq!(moved(&dir, &both, &programs), (Some(7), false, "machine-3\n".to_owned()));

  let (_held, dir) = scene();
  let neither = placed(vec![providing(&dir, 0, false, ""), providing(&dir, 1, false, "")]);

  assert_eq!(moved(&dir, &neither, &programs), (None, true, String::new()));
}

#[test]
fn a_run_needing_a_program_waits_for_a_loaded_machine_that_has_it() {
  let (_held, dir) = scene();
  let asked = dir.join("asked");
  // Loaded the first two times it is asked how it stands.
  let loaded = format!(
    "*'status --f'*) n=$(cat '{0}' 2>/dev/null || echo 0); echo $((n+1)) > '{0}'; \
     [ $n -ge 2 ] || {{ echo loaded; exit 3; }} ;;",
    asked.display()
  );
  let placement = placed(vec![providing(&dir, 0, true, &loaded)]);

  assert_eq!(
    moved(&dir, &placement, &[PROGRAM.to_owned()]),
    (Some(7), false, "machine-2\n".to_owned())
  );
}

// A step needing `sh`, which this machine has, waiting here: a machine that answers it lacks it, or that never
// answers, is sent nothing and holds nothing back.
#[test]
fn a_waiting_step_is_not_moved_to_a_machine_that_lacks_its_program_or_hangs_on_the_question() {
  for (answer, asks) in [("echo sh; exit 0", 2), ("sleep 600", 1)] {
    let case =
      move |_: usize| format!("*'command -v'*) echo asked >> \"$BMO_DATA_DIR/asked\"; {answer} ;;");
    let waiting = Waiting::new(1, false, &case, &plain);
    let here = waiting.here();
    let marking = "echo \"${BMO_TESTBED_MACHINE:-here}\" >> \"$BMO_DATA_DIR/marker\"";
    let run = testbed(
      &waiting.repo,
      &waiting.dir,
      &["step", "--name", "native", "--dir", ".", "--program", "sh"],
    )
    .args(["--", "sh", "-c", marking])
    .env("HOME", &waiting.dir)
    .env_remove("BMO_TESTBED_MACHINE")
    .env("BMO_TESTBED_SEATS", "1")
    .env("BMO_TESTBED_SEAT_FREE_GB", "0")
    .env(MOVE_PACE_VARIABLE, "50")
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .spawn()
    .expect("the binary starts");

    waiting.in_line();
    until(
      "the machine asked",
      || std::fs::read_to_string(waiting.dir.join("asked")).is_ok_and(|text| text.lines().count() >= asks),
      PATIENCE,
    );

    let freed = Instant::now();

    drop(here);

    let done = finished(run);

    assert_eq!(done.code, 0, "{answer}\n{}\n{}", done.out, done.err);
    assert_eq!(waiting.ran(), "here\n", "{answer}\n{}", done.err);
    assert!(freed.elapsed() < PATIENCE, "{answer} {:?}", freed.elapsed());
  }
}

struct Freed<'a>(&'a Path);

impl Drop for Freed<'_> {
  fn drop(&mut self) {
    let _ = std::fs::write(self.0, "");
  }
}

#[test]
fn a_run_no_machine_takes_waits_off_this_machine_saying_why_each_took_none() {
  let (_held, dir) = scene();
  let go = dir.join("go");
  let mut placement = fleet(&dir, &[Far::Takes, Far::Down, Far::Loaded, Far::LowDisk]);
  let filled = format!("*'status --fill'*) [ -e '{}' ] || {{ echo '3 3'; exit 0; }} ;;", go.display());

  placement.machines[0].settings.ssh = vec![far_ssh(&dir, "ssh-filled", &filled)];
  placement.order = placement.combined_order.clone();
  placement.balance = Balance::Soonest;

  let mut env = here(&dir);

  env.insert(MOVE_PACE_VARIABLE.to_owned(), "50".to_owned());

  let places = || {
    let line = read_lane(&env, Lane::Wide);

    line.waiting.into_iter().flat_map(|entry| entry.places).collect::<Vec<_>>()
  };
  let ran = std::thread::scope(|scope| {
    // Freed however the test ends, so a failure never leaves the scope waiting on the run.
    let freed = Freed(&go);
    let run = scope.spawn(|| run_in(&dir, &placement, &env, None));

    until("the reason of every machine", || places().len() == 4, PATIENCE);

    let mut told = places();

    told.sort_by(|one, other| one.place.cmp(&other.place));
    drop(freed);

    let reasons: Vec<PlaceReason> = told.into_iter().map(|wait| wait.why).collect();

    assert_eq!(
      reasons,
      [PlaceReason::Full, PlaceReason::Unreached, PlaceReason::Loaded, PlaceReason::DiskLow]
    );
    run.join().unwrap()
  });

  assert_eq!(ran, (Some(7), "machine-2\n".to_owned()));
  assert_eq!(places(), [], "a run that went waits no more");
}

// The line a run writes where it ran, ending 7.
fn marking(dir: &Path) -> String {
  format!("echo \"$BMO_TESTBED_MACHINE\" >> '{}'; exit 7", dir.join("marker").display())
}

// The run as one waited for goes: its code, how often `here` was asked to take it, and the machines it ran on.
fn run_moving(
  dir: &Path,
  placement: &PlacedMachines,
  env: &Env,
  programs: &[String],
) -> (Option<u8>, usize, String) {
  run_line(dir, placement, env, programs, &marking(dir))
}

fn run_line(
  dir: &Path,
  placement: &PlacedMachines,
  env: &Env,
  programs: &[String],
  line: &str,
) -> (Option<u8>, usize, String) {
  let command = ["sh".to_owned(), "-c".to_owned(), line.to_owned()];
  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs,
    cwd: dir.join("repo"),
    env,
    turn: None,
    invocation: None,
    begun: None,
    build: None,
  };
  let mut here = 0;
  let ended = placement.place_moving(&ask, &mut |_| here += 1);
  let marker = std::fs::read_to_string(dir.join("marker")).unwrap_or_default();

  (ended.map(|ended| ended.code), here, marker)
}

fn moving_env(dir: &Path) -> Env {
  let mut env = here(dir);

  env.insert(MOVE_PACE_VARIABLE.to_owned(), "50".to_owned());
  env
}

// Machine `at` full until `go` stands.
fn full_until(dir: &Path, placement: &mut PlacedMachines, at: usize, go: &Path) {
  let go = go.display();
  let case = format!(
    "*'status --fill'*) [ -e '{go}' ] || {{ echo '3 3'; exit 0; }} ;; *'status --free'*) [ -e '{go}' ] || exit 1 ;;"
  );

  placement.machines[at].settings.ssh = vec![far_ssh(dir, &format!("ssh-full-{at}"), &case)];
}

// The order without this machine, the run waiting where no place takes it.
fn waiting_off(placement: &mut PlacedMachines) {
  placement.order = placement.combined_order.clone();
  placement.balance = Balance::Soonest;
  placement.last_resort = LastResort::Wait;
}

#[test]
fn a_run_of_an_order_without_this_machine_waits_for_two_full_machines_and_goes_once_to_the_one_that_frees()
{
  let (_held, dir) = scene();
  let (never, go) = (dir.join("never"), dir.join("go"));
  let mut placement = fleet(&dir, &[Far::Takes, Far::Takes]);

  full_until(&dir, &mut placement, 0, &never);
  full_until(&dir, &mut placement, 1, &go);
  waiting_off(&mut placement);

  let env = moving_env(&dir);
  let (started, over) = (dir.join("started"), dir.join("over"));
  let line = format!(
    "touch '{}'; while [ ! -e '{}' ]; do sleep 0.02; done; {}",
    started.display(),
    over.display(),
    marking(&dir)
  );
  let ran = std::thread::scope(|scope| {
    // Freed however the test ends, so a failure never leaves the scope waiting on the run.
    let freed = (Freed(&never), Freed(&go));
    let ends = Freed(&over);
    let run = scope.spawn(|| run_line(&dir, &placement, &env, &[], &line));
    let waits = || read_lane(&env, Lane::Wide).waiting.iter().any(|entry| entry.places.len() == 2);

    until("both machines said why", waits, PATIENCE);
    drop(freed.1);
    until("the run started there", || started.exists(), PATIENCE);
    until("the run out of the line", || read_lane(&env, Lane::Wide).waiting.is_empty(), PATIENCE);
    drop(ends);
    run.join().unwrap()
  });

  assert_eq!(ran, (Some(7), 0, "machine-3\n".to_owned()));
}

#[test]
fn with_this_machine_the_last_resort_it_takes_a_run_only_where_no_place_is_worth_waiting_for() {
  let (_held, dir) = scene();
  let go = dir.join("go");
  let mut placement = fleet(&dir, &[Far::Takes, Far::Down]);

  full_until(&dir, &mut placement, 0, &go);
  waiting_off(&mut placement);
  placement.order.push(Ordered::Runners);
  placement.last_resort = LastResort::Local;

  let env = moving_env(&dir);
  let ran = std::thread::scope(|scope| {
    let freed = Freed(&go);
    let run = scope.spawn(|| run_moving(&dir, &placement, &env, &[]));
    let waits = || read_lane(&env, Lane::Wide).waiting.iter().any(|entry| entry.places.len() == 2);

    until("both machines said why", waits, PATIENCE);
    drop(freed);
    run.join().unwrap()
  });

  assert_eq!(ran, (Some(7), 0, "machine-2\n".to_owned()), "a full machine is waited for");

  std::fs::remove_file(dir.join("marker")).unwrap();
  placement.machines = fleet(&dir, &[Far::Down, Far::LowDisk]).machines;

  assert_eq!(run_moving(&dir, &placement, &env, &[]), (None, 1, String::new()));
}

#[test]
fn a_waiting_run_no_place_can_ever_take_ends_not_run() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Takes, Far::Takes]);
  let not_run = (Some(NOT_RUN_EXIT_CODE), 0, String::new());

  waiting_off(&mut placement);

  let env = moving_env(&dir);
  // This machine lacks it too.
  let lacked = ["no-such-program-5964".to_owned()];

  assert_eq!(run_moving(&dir, &placement, &env, &lacked), not_run);

  // Both answer, and no bench can be laid on either.
  std::fs::write(dir.join("a-file"), "").unwrap();

  for machine in &mut placement.machines {
    machine.settings.bench = dir.join("a-file/bench").to_string_lossy().into_owned();
  }

  assert_eq!(run_moving(&dir, &placement, &env, &[]), not_run);

  placement.order.push(Ordered::Runners);
  placement.last_resort = LastResort::Local;

  assert_eq!(run_moving(&dir, &placement, &env, &[]), (None, 1, String::new()));
}

#[test]
fn a_waiting_run_whose_harness_is_gone_is_given_up() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Down]);

  waiting_off(&mut placement);

  let mut gone = std::process::Command::new("true").spawn().unwrap();
  let pid = gone.id();

  gone.wait().unwrap();

  let mut env = moving_env(&dir);

  env.insert("CLAUDE_PID".to_owned(), pid.to_string());

  assert_eq!(run_moving(&dir, &placement, &env, &[]), (Some(NOT_RUN_EXIT_CODE), 0, String::new()));
}

#[test]
fn a_waiting_run_whose_far_side_ends_before_its_turn_is_sent_again() {
  let (_held, dir) = scene();
  let mut placement = fleet(&dir, &[Far::Takes]);
  let once = dir.join("once");
  let case = format!("*' placed '*) [ -e '{0}' ] || {{ touch '{0}'; exit 0; }} ;;", once.display());

  placement.machines[0].settings.ssh = vec![far_ssh(&dir, "ssh-early", &case)];
  waiting_off(&mut placement);

  let ran = run_moving(&dir, &placement, &moving_env(&dir), &[]);

  assert!(once.exists());
  assert_eq!(ran, (Some(7), 0, "machine-2\n".to_owned()));
}

// The one checkout of `dir` placed as a set marking where it ran.
fn place_set(
  dir: &Path,
  placement: &PlacedMachines,
  env: &Env,
  programs: &[String],
  stop: &Stop,
) -> Option<u8> {
  let line = marking(dir);
  let words =
    move |_: &[String]| ["run", "--adapter", "plain", "--", "sh", "-c", &line].map(str::to_owned).to_vec();
  let command = ["check".to_owned()];
  let checkouts = [dir.join("repo")];

  placement.place_set(&SetAsk {
    run: PlaceAsk {
      asked: Instant::now(),
      command: &command,
      adapter: None,
      lane: Lane::Wide,
      programs,
      cwd: dir.join("repo"),
      env,
      turn: Some(&LANES.choice.set_command),
      invocation: None,
      begun: None,
      build: None,
    },
    checkouts: &checkouts,
    words: &words,
    heard: &|_| {},
    stop,
    hold: &|| Some(Vec::new()),
  })
}

#[test]
fn a_waiting_set_waits_out_machines_out_of_reach_and_ends_not_run_where_none_ever_takes_it() {
  let (_held, dir) = scene();
  let go = dir.join("go");
  let mut placement = fleet(&dir, &[Far::Takes, Far::Takes]);

  for at in 0..2 {
    let case = format!("*) [ -e '{}' ] || exit 255 ;;", go.display());

    placement.machines[at].settings.ssh = vec![far_ssh(&dir, &format!("ssh-away-{at}"), &case)];
  }

  waiting_off(&mut placement);

  let env = moving_env(&dir);
  let stop = Stop::default();
  let set = |programs: &[String]| place_set(&dir, &placement, &env, programs, &stop);
  let ran = std::thread::scope(|scope| {
    let freed = Freed(&go);
    let run = scope.spawn(|| set(&[]));
    let waits = || !read_lane(&env, Lane::Wide).waiting.is_empty();

    until("the set waiting", waits, PATIENCE);
    drop(freed);
    run.join().unwrap()
  });

  assert_eq!(ran, Some(7));
  assert_eq!(set(&["no-such-program-5964".to_owned()]), Some(NOT_RUN_EXIT_CODE));
}

#[test]
fn a_set_let_go_while_every_machine_is_full_ends_not_run() {
  let (_held, dir) = scene();
  let never = dir.join("never");
  let mut placement = fleet(&dir, &[Far::Takes, Far::Takes]);

  full_until(&dir, &mut placement, 0, &never);
  full_until(&dir, &mut placement, 1, &never);
  waiting_off(&mut placement);

  let env = moving_env(&dir);
  let stop = Stop::default();
  let ran = std::thread::scope(|scope| {
    // Frees the machines however the test ends, so a set that does not let go still ends.
    let freed = Freed(&never);
    let run = scope.spawn(|| place_set(&dir, &placement, &env, &[], &stop));
    let waits = || !read_lane(&env, Lane::Wide).waiting.is_empty();

    until("the set waiting", waits, PATIENCE);
    stop.raise();
    until("the set let go", || run.is_finished(), PATIENCE);
    drop(freed);
    run.join().unwrap()
  });

  assert_eq!(ran, Some(NOT_RUN_EXIT_CODE));
}

#[test]
fn a_run_the_runners_pass_on_goes_to_the_next_machine_of_the_order() {
  let stand = stand(Ways::Ends(5));
  let go = stand.root.join("go");
  let mut placement = beside_a_full_machine(&stand, &go);

  placement.order = vec![Ordered::Runners, Ordered::Placed(0)];
  std::fs::write(&go, "").unwrap();
  bmo_testbed_cli::placement::runners::rest(
    &stand.root,
    &writing_hook(&stand.root),
    None,
    "a test",
    Duration::from_secs(600),
  );

  assert_eq!(stand.run_over(&placement, &["sh", "-c", "exit 0"], || {}), (Some(0), 0));
  assert_eq!(went(&stand), [Some("machine-2".to_owned())]);
  assert_eq!(stand.hub.asked.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn a_machine_ahead_of_the_runners_takes_the_run_while_it_has_a_seat_and_passes_it_to_them_full() {
  for (free, code, to) in [(true, 0, "machine-2"), (false, 5, LANES.placed.runners.as_str())] {
    let stand = stand(Ways::Ends(5));
    let go = stand.root.join("go");
    let mut placement = beside_a_full_machine(&stand, &go);

    placement.order = vec![Ordered::Placed(0), Ordered::Runners, Ordered::Here];
    placement.last_resort = LastResort::Local;

    if free {
      std::fs::write(&go, "").unwrap();
    }

    assert_eq!(stand.run_over(&placement, &["sh", "-c", "exit 0"], || {}), (Some(code), 0), "{free}");
    assert_eq!(went(&stand), [Some(to.to_owned())]);
  }
}

#[test]
fn a_run_of_a_program_this_machine_lacks_says_why_it_skips_the_runners_ahead() {
  let (_held, dir) = scene();
  let stand = stand(Ways::Ends(5));
  let mut placement = placed(vec![providing(&dir, 0, true, "")]);

  placement.order = vec![Ordered::Runners, Ordered::Placed(0), Ordered::Here];
  placement.runners = Some(stand.runners());

  let (code, here_too, _) = moved(&dir, &placement, &[PROGRAM.to_owned()]);

  assert_eq!((code, here_too), (Some(7), false));
  assert_eq!(
    *stand.said.lock().unwrap(),
    [bmo_testbed_core::policy::fill_marks(
      &RUNNERS.words.held,
      &[("why", &RUNNERS.words.lacks_here)]
    )]
  );
}
