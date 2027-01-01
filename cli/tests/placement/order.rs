//! The order a run goes by: to the first machine with a seat of its lane free, falling to the next when that one
//! is full, one whose disk stands below the free floor taking none wherever it stands, the run passing on naming
//! the disk, a placed run's logs brought here and the even placement's least full machine.

use super::*;
use std::time::Instant;

pub(crate) fn holding(lock: &Path, lane: Lane) -> TestbedTurn {
  take_lane_turn(&TurnAsk {
    command: "a holder".to_owned(),
    invocation: None,
    lane,
    say: &|_| {},
    path: None,
    env: Env::from([
      ("BMO_TESTBED_LOCK".to_owned(), lock.to_string_lossy().into_owned()),
      ("BMO_TESTBED_SEATS".to_owned(), "1".to_owned()),
      ("BMO_TESTBED_SEAT_FREE_GB".to_owned(), "0".to_owned()),
      ("BMO_DATA_DIR".to_owned(), lock.parent().unwrap().to_string_lossy().into_owned()),
    ]),
    checkout: "/checkout".to_owned(),
    poll: None,
    notice_seconds: None,
  })
}

// "a run goes to the first machine in the order with a seat of its lane free now, and falls to the next only
// where every seat there is held or waited for; the last takes it whatever it holds": the placed machine, whose
// lanes stand apart from this one's, first, then this machine first.
#[test]
fn a_run_goes_to_the_first_machine_in_the_order_with_a_seat_free_and_falls_to_the_next_when_it_is_full() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let far_lock = dir.join("far.lock");
  let order = |names: &str| {
    settle(&dir, &ssh, "stand");
    let file = dir.join("env/placement.toml");
    let text = std::fs::read_to_string(&file).unwrap();

    std::fs::write(&file, format!("{text}balance = \"order\"\norder = {names}\n")).unwrap();
  };
  // Each command exits with its own code, so none counts as short for the runs of another.
  let run = |narrow: bool, code: u8| {
    let mut args = vec!["run"];
    let script = format!("exit {code}");

    if narrow {
      args.push("--narrow");
    }

    args.extend(["--adapter", "plain", "--", "sh", "-c", &script]);
    ran(testbed(&repo, &dir, &args).env("HOME", &dir).env("BMO_TESTBED_SEATS", "1"))
  };
  let bench = dir.join("bench/repo");
  let running =
    fill_marks(&LANES.placed.running, &[("machine", "machine-2"), ("bench", &bench.to_string_lossy())]);
  let full =
    fill_marks(&LANES.placed.full, &[("machine", "machine-2"), ("why", &LANES.placed.seats_taken)]);

  // The far side's turns stand at a lock of their own, as another machine's do.
  install(
    &SSH.replace("exec sh -c", &format!("export BMO_TESTBED_LOCK={}; exec sh -c", far_lock.display())),
    &ssh,
  );
  checkout(&repo, "testbed = 0\n");

  order(&format!("[\"machine-2\", \"{}\"]", LANES.placed.here));

  let far_narrow: Vec<TestbedTurn> =
    (0..LANES.numbers.narrow_seats).map(|_| holding(&far_lock, Lane::Narrow)).collect();
  let there = run(false, 7);
  let fell = run(true, 8);

  drop(far_narrow);
  assert_eq!(there.code, 7, "{}\n{}", there.out, there.err);
  assert!(there.err.contains(&running), "{}", there.err);
  assert_eq!(fell.code, 8, "{}\n{}", fell.out, fell.err);
  assert!(fell.err.contains(&full), "{}", fell.err);
  assert!(!fell.err.contains(&running), "{}", fell.err);

  order(&format!("[\"{}\", \"machine-2\"]", LANES.placed.here));

  let here = run(false, 9);
  let local_wide = holding(&dir.join("testbed.lock"), Lane::Wide);
  // The command that has run here is short, so it stays; one never run follows the order.
  let short = run(false, 9);
  let placed = run(false, 10);

  drop(local_wide);
  assert_eq!(here.code, 9, "{}\n{}", here.out, here.err);
  assert!(!here.err.contains(&running), "{}", here.err);
  assert_eq!(short.code, 9, "{}\n{}", short.out, short.err);
  assert!(!short.err.contains(&running), "{}", short.err);
  assert_eq!(placed.code, 10, "{}\n{}", placed.out, placed.err);
  assert!(placed.err.contains(&running), "{}", placed.err);

  // Where the order leaves this machine out, the command short here goes out all the same.
  order("[\"machine-2\"]\nlast_resort = \"wait\"");

  let out = run(false, 9);

  assert_eq!(out.code, 9, "{}\n{}", out.out, out.err);
  assert!(out.err.contains(&running), "{}", out.err);
}

// "the placed machine answers for its own through `status --free`, whose line saying why it takes no run the
// caller passes on ... a loaded machine takes no run wherever it stands in the order, and a run no machine of
// the order takes runs where it was started"
#[test]
fn a_loaded_machine_takes_no_run_wherever_it_stands_and_a_run_none_takes_runs_where_it_stands() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let calm = dir.join("ssh");
  let busy = dir.join("busy-ssh");
  let here = &LANES.placed.here;
  let place = |ssh: &Path, order: &str, share: &str| {
    settle(&dir, ssh, "stand");
    let file = dir.join("env/placement.toml");
    let text = std::fs::read_to_string(&file).unwrap();

    std::fs::write(&file, format!("{text}balance = \"order\"\norder = {order}\n")).unwrap();
    ran(
      testbed(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 7"])
        .env("HOME", &dir)
        .env(LOADED_VARIABLE, share),
    )
  };
  let running = fill_marks(
    &LANES.placed.running,
    &[("machine", "machine-2"), ("bench", &dir.join("bench/repo").to_string_lossy())],
  );
  let passed_on = format!(
    "{}{}",
    LANES.placed.full.split("{why}").next().unwrap().replace("{machine}", "machine-2"),
    LANES.placed.loaded.split("{load}").next().unwrap()
  );

  install(SSH, &calm);
  // The far side's own share of 0 makes it loaded whatever its load.
  install(&SSH.replace("exec sh -c", "export BMO_TESTBED_LOADED_PERCENT=0; exec sh -c"), &busy);
  checkout(&repo, "testbed = 0\n");

  let fell = place(&busy, &format!("[\"machine-2\", \"{here}\"]"), "1000000");

  assert_eq!(fell.code, 7, "{}\n{}", fell.out, fell.err);
  assert!(fell.err.contains(&passed_on), "{}", fell.err);
  assert!(!fell.err.contains(&running), "{}", fell.err);

  let sent = place(&calm, &format!("[\"{here}\", \"machine-2\"]"), "0");

  assert_eq!(sent.code, 7, "{}\n{}", sent.out, sent.err);
  assert!(sent.err.contains(&running), "{}", sent.err);

  // The same machine stands last in the order and turns the run away there too, so it is this machine's.
  let last = place(&busy, &format!("[\"{here}\", \"machine-2\"]"), "0");

  assert_eq!(last.code, 7, "{}\n{}", last.out, last.err);
  assert!(last.err.contains(&passed_on), "{}", last.err);
  assert!(!last.err.contains(&running), "{}", last.err);
}

// "a failing log a placed run keeps there is brought here": a far run that fails naming, under a repository's
// name on its standard output, a failing log kept there has it copied under this machine's data root and said on
// a line; one naming, on its standard error, a log that does not stand there is said not brought; the run's code
// stays the one it ended with there
#[test]
fn a_failing_log_kept_on_the_placed_machine_is_brought_here_and_named() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let far = dir.join("far/check-alpha-1234.failed.log");
  let missing = dir.join("far/check-set-5678.failed.log");
  let kept = |path: &Path| fill_marks(&SUITE.check.kept, &[("path", &path.to_string_lossy())]);

  std::fs::create_dir_all(far.parent().unwrap()).unwrap();
  std::fs::write(&far, "==> tests: exit 1\nthe whole of what failed\n").unwrap();
  install(
    &SSH.replacen(
      "shift\nexec",
      &format!(
        "shift\ncase \"$*\" in *\" placed \"*) echo 'alpha: {}'; echo '{}' >&2; exit 1 ;; esac\nexec",
        kept(&far),
        kept(&missing)
      ),
      1,
    ),
    &ssh,
  );
  settle_there(&dir, &ssh);
  checkout(&repo, "testbed = 0\n");

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 1"]);
  let copy = dir.join("testbed/placed/machine-2/check-alpha-1234.failed.log");
  let brought = fill_marks(
    &LANES.placed.log_brought,
    &[("machine", "machine-2"), ("path", &copy.to_string_lossy())],
  );
  let unbrought_head = fill_marks(
    LANES.placed.log_unbrought.split("{said}").next().unwrap(),
    &[("machine", "machine-2"), ("far", &missing.to_string_lossy())],
  );

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(done.out.contains(&kept(&far)), "the kept line is passed on: {}", done.out);
  assert!(done.err.contains(&brought), "{}", done.err);
  assert_eq!(std::fs::read_to_string(&copy).unwrap(), std::fs::read_to_string(&far).unwrap());
  assert!(done.err.contains(&unbrought_head), "{}", done.err);
}

// "every log path a placed run prints is one of this machine": the run's own log there is brought here once the
// run ended and its line names the copy; one that does not stand there is said not brought, and its line names it
// as the placed machine's, never as a path of this machine
#[test]
fn a_placed_run_s_own_log_is_brought_here_and_its_line_names_the_copy() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");
  let far = dir.join("far/2026-01-01T00-00-00-000Z-plain-1.log");
  let missing = dir.join("far/check-alpha-5678.log");

  std::fs::create_dir_all(far.parent().unwrap()).unwrap();
  std::fs::write(&far, "the whole of the run\n").unwrap();
  install(
    &SSH.replacen(
      "shift\nexec",
      &format!(
        "shift\ncase \"$*\" in *\" placed \"*) echo 'testbed: FAILED in 0.1s (waited 0s), plain: exit 1; log: {}'; echo 'log: {}' >&2; exit 1 ;; esac\nexec",
        far.display(),
        missing.display()
      ),
      1,
    ),
    &ssh,
  );
  settle_there(&dir, &ssh);
  checkout(&repo, "testbed = 0\n");

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 1"]);
  let copy = dir.join("testbed/placed/machine-2/2026-01-01T00-00-00-000Z-plain-1.log");
  let unbrought_head = fill_marks(
    LANES.placed.run_log_unbrought.split("{said}").next().unwrap(),
    &[("machine", "machine-2"), ("far", &missing.to_string_lossy())],
  );
  let there = fill_marks(
    &LANES.placed.run_log_there,
    &[("machine", "machine-2"), ("far", &missing.to_string_lossy())],
  );

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(
    done.out.contains(&format!("plain: exit 1; log: {}", copy.display())),
    "the line names the copy: {}",
    done.out
  );
  assert!(!done.out.contains(&far.to_string_lossy().into_owned()), "{}", done.out);
  assert_eq!(std::fs::read_to_string(&copy).unwrap(), "the whole of the run\n");
  assert!(done.err.contains(&unbrought_head), "{}", done.err);
  assert!(done.err.contains(&format!("log: {there}")), "{}", done.err);
}

// "A machine whose disk stands below the settings' free floor takes none wherever it stands ... a disk whose
// free space does not read counts as above the floor ... This machine's own disk stops nothing": the machine
// that answers its lane as free still takes no run with a disk below the floor, stands last or not, while one
// at or above it, or one whose free space does not read at all, takes the run.
#[test]
fn a_machine_whose_disk_stands_below_the_free_floor_takes_no_run_wherever_it_stands() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);

  install(RUNS, Path::new(&machine.settings.testbed));
  machine.settings.disk_paths = vec![dir.to_string_lossy().into_owned()];

  // A floor no disk reaches.
  machine.settings.disk_free_gigabytes = Some(1e9);

  assert!(!machine.takes_run(Lane::Wide, true), "below the floor takes none standing last");
  assert!(!machine.takes_run(Lane::Wide, false), "below the floor takes none standing first");

  machine.settings.disk_free_gigabytes = Some(0.0);

  assert!(machine.takes_run(Lane::Wide, false), "above the floor takes one");

  // Nothing there reads at all: the machine is not refused on figures it does not have.
  machine.settings.disk_paths = Vec::new();
  machine.settings.disk_free_gigabytes = Some(1e9);

  assert!(
    machine.takes_run(Lane::Wide, false),
    "a disk that does not read counts as above the floor"
  );
}

// A stand-in `ssh` whose placed machine answers `status --fill` with `fill` and `status --free` with `free`, each
// a shell line ending in its code, and nothing else.
fn fill_ssh(dir: &Path, fill: &str, free: &str) -> PathBuf {
  let ssh = dir.join("ssh-fill");

  install(
    &format!(
      "#!/bin/sh\ncase \"$*\" in *\"status --fill\"*) {fill} ;; *\"status --free\"*) {free} ;; esac\nexit 255\n"
    ),
    &ssh,
  );
  ssh
}

// The placed machine reached through `ssh`, choosing evenly.
fn even_placement(dir: &Path, ssh: &Path) -> PlacedMachines {
  placed(vec![MachinePlacement {
    settings: MachineSettings {
      destination: Some("stand".to_owned()),
      machine: Some("machine-2".to_owned()),
      bench: dir.join("bench").to_string_lossy().into_owned(),
      deploy_bench: dir.join("deploy-bench").to_string_lossy().into_owned(),
      close_bench: "~/close-bench".to_owned(),
      consumer_bench: dir.join("consumer-bench").to_string_lossy().into_owned(),
      ssh: vec![ssh.to_string_lossy().into_owned()],
      testbed: "bmo-testbed".to_owned(),
      cargo_target: dir.join("cargo-target").to_string_lossy().into_owned(),
      disk_free_gigabytes: Some(0.0),
      disk_paths: Vec::new(),
      after_seconds: None,
      listed: false,
    },
    home: dir.to_path_buf(),
    deploy_tree: None,
    data_root: dir.join("data"),
    hook: Hook {
      command: None,
      time: PATIENCE,
      repository: None,
      root: None,
    },
    pauses: Vec::new(),
    ask_within: PATIENCE,
    grace: PATIENCE,
    beat: Duration::from_secs(LANES.numbers.alive_seconds),
    let_go: LetGo::default(),
  }])
}

// This machine's lane, empty, under the directory, loaded where `loaded` says so.
fn here_env(dir: &Path, loaded: bool) -> Env {
  Env::from([
    ("BMO_DATA_DIR".to_owned(), dir.join("data").to_string_lossy().into_owned()),
    (
      "BMO_TESTBED_LOCK".to_owned(),
      dir.join("lanes/wide.lock").to_string_lossy().into_owned(),
    ),
    (LOADED_VARIABLE.to_owned(), if loaded { "0" } else { "100000000" }.to_owned()),
  ])
}

// "a run that chooses evenly goes to the machine of its order whose lane stands least full, each read as its share
// of its own seats, a placed machine that is loaded or does not answer passed over, this machine loaded only for a
// placed machine with a seat free, and the first of the order where two stand alike"; "a placed machine whose
// testbed does not answer `status --fill` yet is read from its `status --free`, a free seat counted as an empty
// lane and a full one as a full lane, so it still takes runs until it is brought to the live release"
#[test]
fn an_even_placement_goes_to_the_least_full_machine_of_its_order() {
  let dir = tempfile::tempdir().unwrap();
  let order = [Ordered::Here, Ordered::Placed(0)];

  std::fs::create_dir_all(dir.path().join("lanes")).unwrap();

  // The placed machine full, this one empty: here.
  let placement = even_placement(dir.path(), &fill_ssh(dir.path(), "echo '3 3'; exit 0", "exit 1"));

  assert_eq!(
    placement.least_full(&order, &here_env(dir.path(), false), Lane::Wide),
    Some(Ordered::Here)
  );

  // This one loaded and the placed machine with no seat free: still here, whose line is the shorter.
  assert_eq!(
    placement.least_full(&order, &here_env(dir.path(), true), Lane::Wide),
    Some(Ordered::Here)
  );

  // This one loaded and the placed machine with a seat free: the placed machine, even fuller in its share.
  let seat_free = even_placement(dir.path(), &fill_ssh(dir.path(), "echo '2 3'; exit 0", "exit 0"));

  assert_eq!(
    seat_free.least_full(&order, &here_env(dir.path(), true), Lane::Wide),
    Some(Ordered::Placed(0))
  );

  // The placed machine loaded, and this one too: here, the one machine read.
  let loaded = even_placement(dir.path(), &fill_ssh(dir.path(), "echo 'loaded'; exit 3", "exit 3"));

  assert_eq!(loaded.least_full(&order, &here_env(dir.path(), true), Lane::Wide), Some(Ordered::Here));

  // The placed machine loaded and passed over where the order names no place here: nowhere.
  assert_eq!(loaded.least_full(&[Ordered::Placed(0)], &here_env(dir.path(), true), Lane::Wide), None);

  // Both empty: the first of the order.
  let empty = even_placement(dir.path(), &fill_ssh(dir.path(), "echo '0 3'; exit 0", "exit 0"));

  assert_eq!(empty.least_full(&order, &here_env(dir.path(), false), Lane::Wide), Some(Ordered::Here));
  assert_eq!(
    empty.least_full(&[Ordered::Placed(0), Ordered::Here], &here_env(dir.path(), false), Lane::Wide),
    Some(Ordered::Placed(0))
  );

  // A placed testbed that answers no fill: its free seat reads as an empty lane, its full one as a full lane.
  let placed_first = [Ordered::Placed(0), Ordered::Here];
  let free = even_placement(dir.path(), &fill_ssh(dir.path(), "echo 'unknown flag' >&2; exit 2", "exit 0"));

  assert_eq!(
    free.least_full(&placed_first, &here_env(dir.path(), false), Lane::Wide),
    Some(Ordered::Placed(0))
  );

  let full = even_placement(dir.path(), &fill_ssh(dir.path(), "echo 'unknown flag' >&2; exit 2", "exit 1"));

  assert_eq!(
    full.least_full(&placed_first, &here_env(dir.path(), false), Lane::Wide),
    Some(Ordered::Here)
  );
}

// A checkout and a placed machine whose lanes stand apart from this one's, of one seat each side, the order
// naming both as `order` gives it, and a run looking there at a test's pace.
pub(super) struct Both {
  _keep: tempfile::TempDir,
  pub(super) dir: PathBuf,
  pub(super) repo: PathBuf,
}

impl Both {
  pub(super) fn new(order: [&str; 2], ssh: &str) -> Self {
    let keep = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(keep.path()).unwrap();
    let repo = dir.join("repo");
    let stand_in = dir.join("ssh");

    install(ssh, &stand_in);
    settle(&dir, &stand_in, "stand");

    let file = dir.join("env/placement.toml");
    let text = std::fs::read_to_string(&file).unwrap();

    std::fs::write(
      &file,
      format!("{text}balance = \"order\"\norder = [\"{}\", \"{}\"]\n", order[0], order[1]),
    )
    .unwrap();
    checkout(&repo, "testbed = 0\n");
    Self {
      _keep: keep,
      dir,
      repo,
    }
  }

  pub(super) fn here_lock(&self) -> PathBuf {
    self.dir.join("testbed.lock")
  }

  pub(super) fn far_lock(&self) -> PathBuf {
    self.dir.join("far.lock")
  }

  pub(super) fn marker(&self) -> PathBuf {
    self.dir.join("marker")
  }

  pub(super) fn ran_lines(&self) -> usize {
    std::fs::read_to_string(self.marker()).map_or(0, |text| text.lines().count())
  }

  pub(super) fn start(&self, line: &str, seat_free: &str) -> std::process::Child {
    testbed(&self.repo, &self.dir, &["run", "--adapter", "plain", "--", "sh", "-c", line])
      .env("HOME", &self.dir)
      .env("BMO_TESTBED_SEATS", "1")
      .env("BMO_TESTBED_SEAT_FREE_GB", seat_free)
      .env(MOVE_PACE_VARIABLE, "50")
      .spawn()
      .expect("the binary starts")
  }

  pub(super) fn marking(&self) -> String {
    format!("echo ran >> {}", self.marker().display())
  }

  // When the answer the run keeps of the placed machine was asked for.
  pub(super) fn looked_at(&self) -> Option<i64> {
    let text = std::fs::read(self.dir.join("testbed/placed-state/machine-2-wide.json")).ok()?;

    serde_json::from_slice::<Value>(&text).ok()?["seen"]["asked_at"].as_i64()
  }

  // How long the run has stood in this machine's line, over two looks at the placed machine.
  fn waited_here_for_two_looks(&self) -> Duration {
    until("waiting here", || !read_queue(&self.here_lock()).waiting.is_empty(), PATIENCE);

    let stood = Instant::now();

    self.looks_again();
    stood.elapsed()
  }

  // Waited until the placed machine has been asked twice more, so one look was acted on in full.
  pub(super) fn looks_again(&self) {
    for _ in 0..2 {
      let before = self.looked_at();

      until("a look at the placed machine", || self.looked_at() != before, PATIENCE);
    }
  }

  pub(super) fn running_there(&self) -> String {
    let bench = self.dir.join("bench/repo");

    fill_marks(&LANES.placed.running, &[("machine", "machine-2"), ("bench", &bench.to_string_lossy())])
  }
}

// The one wait and run written for a moved run: its wait no shorter than the one seen here.
fn assert_one_time(file: &Path, command: &str, waited: Duration) {
  let times = read_turn_times(file);

  assert_eq!(times.len(), 1, "{times:?}");
  assert_eq!(times[0].command, command);
  assert_eq!(times[0].machine.as_deref(), Some("machine-2"), "{times:?}");
  assert!(times[0].waited_seconds >= waited.as_secs_f64(), "{times:?}");
  assert!(times[0].ran_seconds > 0.0, "{times:?}");
}

// The stand-in `ssh` with the far side's turns at a lock of their own, `first` run on each line before it.
pub(super) fn far_apart(first: &str) -> String {
  SSH.replace(
    "exec sh -c",
    &format!(
      "unset BMO_TESTBED_PLACED; {first}\nexport BMO_TESTBED_LOCK=\"$BMO_DATA_DIR/far.lock\"; exec sh -c"
    ),
  )
}

// "a waiting run moves once a seat is free on the placed machine, and runs there once"; "A run does not wait
// for the sweep"
#[test]
fn a_run_waiting_here_moves_once_the_placed_machine_has_a_seat_and_runs_there_once() {
  let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart(""));
  let here = holding(&both.here_lock(), Lane::Wide);
  let far = holding(&both.far_lock(), Lane::Wide);
  // A bench there whose place stands nowhere here.
  std::fs::create_dir_all(both.dir.join("bench/gone/.git")).unwrap();
  let run = both.start(&both.marking(), "0");

  both.looks_again();
  assert_eq!(both.ran_lines(), 0);
  drop(far);

  let done = finished(run);

  drop(here);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(done.err.contains(&both.running_there()), "{}", done.err);
  assert_eq!(both.ran_lines(), 1);
  assert!(both.dir.join("bench/gone").exists(), "the moved run waited on a sweep: {}", done.err);
}

// "a moved run's `--json` answer holds the wait it had here and its run there apart"
#[test]
fn a_moved_run_answers_its_wait_and_its_run_under_json() {
  let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart(""));
  let here = holding(&both.here_lock(), Lane::Wide);
  let far = holding(&both.far_lock(), Lane::Wide);
  let run = testbed(&both.repo, &both.dir, &["run", "--json", "--adapter", "plain", "--", "true"])
    .env("HOME", &both.dir)
    .env("BMO_TESTBED_SEATS", "1")
    .env(MOVE_PACE_VARIABLE, "50")
    .spawn()
    .expect("the binary starts");
  let waited = both.waited_here_for_two_looks();

  drop(far);

  let done = finished(run);

  drop(here);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);

  let answer: Value = serde_json::from_str(done.out.lines().last().unwrap()).unwrap();

  assert!(answer["waitedMs"].as_i64().unwrap() >= waited.as_millis() as i64, "{answer}");
  assert!(answer["spentMs"].as_i64().unwrap() > 0, "{answer}");
}

// "the run stays where the placed machine's memory is short of what it needs"
#[test]
fn a_run_stays_here_where_the_placed_machine_is_short_of_memory() {
  let short = far_apart("case \"$*\" in *\"status --fill\"*) echo '0 1 1000'; exit 0 ;; esac");
  let both = Both::new([&LANES.placed.here, "machine-2"], &short);
  let here = holding(&both.here_lock(), Lane::Wide);
  let run = both.start(&both.marking(), "1");

  both.looks_again();
  assert_eq!(both.ran_lines(), 0);
  drop(here);

  let done = finished(run);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!done.err.contains(&both.running_there()), "{}", done.err);
  assert_eq!(both.ran_lines(), 1);
}

// "one seat there takes one of two waiters"
#[test]
fn one_seat_on_the_placed_machine_takes_one_of_two_waiting_runs() {
  let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart(""));
  let here = holding(&both.here_lock(), Lane::Wide);
  let far = holding(&both.far_lock(), Lane::Wide);
  let release = both.dir.join("release");
  let line = |name: &str| {
    format!(
      "{}; while [ ! -e {} ]; do sleep 0.02; done; : {name}",
      both.marking(),
      release.display()
    )
  };
  let runs = [both.start(&line("a"), "0"), both.start(&line("b"), "0")];

  // Both stand here before the seat there frees, so the looks alone hand it out.
  until("both waiting here", || read_queue(&both.here_lock()).waiting.len() == 2, PATIENCE);
  drop(far);
  until("one run there", || both.ran_lines() == 1, PATIENCE);
  both.looks_again();
  assert_eq!(both.ran_lines(), 1);
  drop(here);
  until("the other here", || both.ran_lines() == 2, PATIENCE);
  std::fs::write(&release, "").unwrap();

  let done = runs.map(finished);

  assert!(done.iter().all(|one| one.code == 0));
  assert_eq!(done.iter().filter(|one| one.err.contains(&both.running_there())).count(), 1);
  assert_eq!(both.ran_lines(), 2);
}

// "where the placed machine is full the run starts here as soon as a seat frees"
#[test]
fn a_run_first_for_a_full_placed_machine_starts_here_once_a_seat_frees() {
  let both = Both::new(["machine-2", &LANES.placed.here], &far_apart(""));
  let here = holding(&both.here_lock(), Lane::Wide);
  let far = holding(&both.far_lock(), Lane::Wide);
  let run = both.start(&both.marking(), "0");

  both.looks_again();
  drop(here);

  let done = finished(run);

  drop(far);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!done.err.contains(&both.running_there()), "{}", done.err);
  assert_eq!(both.ran_lines(), 1);
}

// "a run whose connection breaks once it went there starts again here, once"
#[test]
fn a_run_whose_connection_breaks_after_it_went_runs_here_once() {
  let breaks = far_apart(&format!(
    "case \"$*\" in *\" placed \"*) echo \"{}\" >&2; {}; : > \"$BMO_DATA_DIR/broke\"; exit 255 ;; esac",
    LANES.placed.turn_came,
    reading_to_go()
  ));
  let both = Both::new(["machine-2", &LANES.placed.here], &breaks);
  // The seat here is held until the connection has broken, so the run goes there first.
  let here = holding(&both.here_lock(), Lane::Wide);
  let times = both.dir.join("times");
  let run =
    testbed(&both.repo, &both.dir, &["run", "--adapter", "plain", "--", "sh", "-c", &both.marking()])
      .env("HOME", &both.dir)
      .env("BMO_TESTBED_SEATS", "1")
      .env("BMO_TESTBED_SEAT_FREE_GB", "0")
      .env("BMO_TESTBED_TIMES", &times)
      .env(MOVE_PACE_VARIABLE, "50")
      .spawn()
      .expect("the binary starts");

  until("the connection broken", || both.dir.join("broke").exists(), PATIENCE);
  drop(here);

  let done = finished(run);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);

  let broke = fill_marks(&LANES.placed.broke_passed_on, &[("machine", "machine-2")]);

  assert!(done.err.contains(&broke), "{}", done.err);
  assert_eq!(both.ran_lines(), 1);
  // The lost run there and the run here each leave their own, the last saying where it came to its end.
  let machines: Vec<Option<String>> = read_turn_times(&times).into_iter().map(|one| one.machine).collect();

  assert_eq!(machines, [Some("machine-2".to_owned()), None]);
}

// "a run whose checkout holds a file `local_files` names is not moved"
#[test]
fn a_run_holding_a_local_file_waits_here_though_the_placed_machine_has_a_seat() {
  let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart(""));

  std::fs::write(
    both.repo.join("testbed.toml"),
    "testbed = 0\n\n[runner]\nlocal_files = [\"local.env\"]\n",
  )
  .unwrap();
  std::fs::write(both.repo.join("local.env"), "here").unwrap();

  let here = holding(&both.here_lock(), Lane::Wide);
  let run = both.start(&both.marking(), "0");

  until("waiting here", || !read_queue(&both.here_lock()).waiting.is_empty(), PATIENCE);
  assert_eq!(both.looked_at(), None);
  drop(here);

  let done = finished(run);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!done.err.contains(&both.running_there()), "{}", done.err);
  assert_eq!(both.ran_lines(), 1);
}

// What a build writes stays where it ran; a type check writes nothing and moves as any run does.
#[test]
fn a_front_end_build_waits_here_though_the_placed_machine_has_a_seat_and_a_type_check_goes_there() {
  let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart(""));
  let here = holding(&both.here_lock(), Lane::Wide);
  let build = both.start(&format!("{}; true || vite build", both.marking()), "0");

  until("waiting here", || !read_queue(&both.here_lock()).waiting.is_empty(), PATIENCE);
  assert_eq!(both.looked_at(), None);

  let check = finished(both.start(&format!("{}; true || tsc", both.marking()), "0"));

  assert_eq!(check.code, 0, "{}\n{}", check.out, check.err);
  assert!(check.err.contains(&both.running_there()), "{}", check.err);
  drop(here);

  let built = finished(build);

  assert_eq!(built.code, 0, "{}\n{}", built.out, built.err);
  assert!(!built.err.contains(&both.running_there()), "{}", built.err);
  assert!(built.err.contains(&LANES.placed.stays_front), "{}", built.err);
  assert_eq!(both.ran_lines(), 2);
}

// "a try that failed rests before the next": a placed machine whose answer does not read is not asked again at
// every look
#[test]
fn a_placed_machine_whose_answer_does_not_read_is_rested_before_it_is_asked_again() {
  let asked =
    far_apart("case \"$*\" in *\"status --fill\"*) date +%s%3N >> \"$BMO_DATA_DIR/asked\"; exit 2 ;; esac");
  let both = Both::new([&LANES.placed.here, "machine-2"], &asked);
  let here = holding(&both.here_lock(), Lane::Wide);
  // Taken too, so the run is not sent there as it starts and only its looks ask.
  let _far = holding(&both.far_lock(), Lane::Wide);
  let run = both.start(&both.marking(), "0");
  let times = || -> Vec<u64> {
    let text = std::fs::read_to_string(both.dir.join("asked")).unwrap_or_default();

    text.lines().filter_map(|line| line.parse().ok()).collect()
  };

  until("asked twice", || times().len() >= 2, PATIENCE);
  drop(here);

  let done = finished(run);
  let times = times();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  // A look comes every 50 ms at this pace and the rest is twelve of them.
  assert!(times[1] - times[0] >= 600, "{times:?}");
}

// "a run that moved ends on the far side's code and prints no result of its own", a compiling Cargo command
#[test]
fn a_cargo_command_waiting_here_moves_and_answers_for_the_far_run_alone() {
  let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart("unset BMO_TESTBED_TIMES"));
  let times = both.dir.join("times");

  std::fs::create_dir_all(both.repo.join("src")).unwrap();
  std::fs::write(
    both.repo.join("Cargo.toml"),
    "[package]\nname = \"small\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
  )
  .unwrap();
  std::fs::write(both.repo.join("src/lib.rs"), "pub fn one() -> u8 {\n  nothing\n}\n").unwrap();

  let here = holding(&both.here_lock(), Lane::Wide);
  let far = holding(&both.far_lock(), Lane::Wide);
  let mut command = testbed(&both.repo, &both.dir, &["cargo", "check", "--offline"]);

  command
    .env("HOME", &both.dir)
    .env("BMO_TESTBED_SEATS", "1")
    .env("BMO_TESTBED_TIMES", &times)
    .env(MOVE_PACE_VARIABLE, "50");

  let run = with_toolchain(&mut command).spawn().expect("the binary starts");
  let waited = both.waited_here_for_two_looks();

  drop(far);

  let done = finished(run);

  drop(here);
  // The crate does not build, so the far Cargo's own code comes back.
  assert_eq!(done.code, 101, "{}\n{}", done.out, done.err);
  assert!(done.err.contains("running on machine-2"), "{}", done.err);
  assert_eq!(done.err.matches("cargo check waited").count(), 1, "{}", done.err);
  assert_one_time(&times, "cargo check", waited);
}

// "a step moves and runs there once, its code coming back, and the words handed over hold no address of this
// machine's database server"
#[test]
fn a_step_waiting_here_moves_and_is_handed_the_database_server_of_the_machine_it_runs_on() {
  let far = far_apart(
    "unset BMO_TESTBED_TIMES; export BMO_TEST_POSTGRES=far-server\nprintf '%s\\n' \"$*\" >> \"$BMO_DATA_DIR/lines\"",
  );
  let both = Both::new([&LANES.placed.here, "machine-2"], &far);
  let here = holding(&both.here_lock(), Lane::Wide);
  let far = holding(&both.far_lock(), Lane::Wide);
  let line = "echo \"$BMO_TEST_POSTGRES\" >> \"$BMO_DATA_DIR/marker\"; exit 7";
  let run = testbed(
    &both.repo,
    &both.dir,
    &["step", "--name=a-step", "--dir=.", "--database", "--", "sh", "-c", line],
  )
  .env("HOME", &both.dir)
  .env("BMO_TESTBED_SEATS", "1")
  .env("BMO_TEST_POSTGRES", "here-server")
  .env("BMO_TESTBED_TIMES", both.dir.join("times"))
  .env(MOVE_PACE_VARIABLE, "50")
  .spawn()
  .expect("the binary starts");

  let waited = both.waited_here_for_two_looks();

  drop(far);

  let done = finished(run);
  let lines = std::fs::read_to_string(both.dir.join("lines")).unwrap();
  let handed = lines.lines().find(|line| line.contains(" placed ")).expect("the step went there");

  drop(here);
  assert_eq!(done.code, 7, "{}\n{}", done.out, done.err);
  assert_eq!(std::fs::read_to_string(both.marker()).unwrap(), "far-server\n");
  assert!(handed.contains(" step ") && handed.contains("--database"), "{handed}");
  assert!(!handed.contains("here-server"), "{handed}");
  assert_one_time(&both.dir.join("times"), "a-step", waited);
}

// "a moved Cargo command is handed the database server of the machine it runs on, never this one's"
#[test]
fn a_placed_cargo_command_is_handed_the_database_server_of_the_machine_it_runs_on() {
  let far = far_apart("printf '%s\\n' \"$*\" >> \"$BMO_DATA_DIR/lines\"");
  let both = Both::new(["machine-2", &LANES.placed.here], &far);
  let done = ran(
    testbed(&both.repo, &both.dir, &["cargo", "test"])
      .env("HOME", &both.dir)
      .env("BMO_TEST_POSTGRES", "here-server"),
  );
  let lines = std::fs::read_to_string(both.dir.join("lines")).unwrap();
  let handed = lines.lines().find(|line| line.contains(" placed ")).expect("the command went there");

  assert!(
    handed.contains("--database") && !handed.contains("here-server"),
    "{handed}\n{}",
    done.err
  );
}

// "a step whose shell line names a path of this machine stays"
#[test]
fn a_step_naming_a_path_of_this_machine_stays() {
  let far = far_apart("printf '%s\\n' \"$*\" >> \"$BMO_DATA_DIR/lines\"");
  let both = Both::new(["machine-2", &LANES.placed.here], &far);
  let line = "test -e /srv/none >/dev/null; echo ran >> \"$BMO_DATA_DIR/marker\"";
  let done = ran(
    testbed(&both.repo, &both.dir, &["step", "--name=a-step", "--dir=.", "--", "sh", "-c", line])
      .env("HOME", &both.dir),
  );
  let lines = std::fs::read_to_string(both.dir.join("lines")).unwrap_or_default();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(both.ran_lines(), 1);
  assert!(!lines.contains(" placed "), "{lines}");
}

// A Cargo command and a step naming their checkout by an absolute path go to the placed machine and read its
// bench there; a manifest outside the checkout keeps the command here.
#[test]
fn a_command_naming_a_path_inside_its_checkout_goes_and_one_naming_a_path_outside_stays() {
  let far = far_apart("printf '%s\\n' \"$*\" >> \"$BMO_DATA_DIR/lines\"");
  let both = Both::new(["machine-2", &LANES.placed.here], &far);
  let lines = || std::fs::read_to_string(both.dir.join("lines")).unwrap_or_default();
  let check = |manifest: &Path| {
    let manifest = manifest.to_string_lossy().into_owned();
    let mut command =
      testbed(&both.repo, &both.dir, &["cargo", "check", "--offline", "--manifest-path", &manifest]);

    ran(with_toolchain(command.env("HOME", &both.dir)))
  };

  std::fs::create_dir_all(both.repo.join("src")).unwrap();
  std::fs::write(
    both.repo.join("Cargo.toml"),
    "[package]\nname = \"small\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
  )
  .unwrap();
  std::fs::write(both.repo.join("src/lib.rs"), "").unwrap();

  let outside = check(&both.dir.join("elsewhere/Cargo.toml"));

  assert_eq!(outside.code, 101, "{}\n{}", outside.out, outside.err);
  assert!(!lines().contains(" placed "), "{}", lines());

  // That run's kept time would show the next one to be short, which stays here whatever it names.
  std::fs::remove_dir_all(both.dir.join("testbed/turn-runs")).unwrap();

  let inside = check(&both.repo.join("Cargo.toml"));
  let bench = both.dir.join("bench/repo");

  assert_eq!(inside.code, 0, "{}\n{}", inside.out, inside.err);
  assert!(lines().contains(" placed "), "{}", inside.err);
  assert!(inside.err.contains(&format!("({})", bench.display())), "{}", inside.err);

  let line = format!("ls {}/testbed.toml >> \"$BMO_DATA_DIR/marker\"", both.repo.display());
  let step = ran(
    testbed(&both.repo, &both.dir, &["step", "--name=a-step", "--dir=.", "--", "sh", "-c", &line])
      .env("HOME", &both.dir),
  );

  assert_eq!(step.code, 0, "{}\n{}", step.out, step.err);
  assert_eq!(
    std::fs::read_to_string(both.marker()).unwrap(),
    format!("{}\n", bench.join("testbed.toml").display())
  );
}

// A step of a change check may run this testbed by its own path. Where the settings send to the runners it goes
// under the testbed's name, which the machine running it reads as its own; else the path keeps it here.
#[test]
fn a_step_running_this_testbed_by_its_path_goes_only_with_the_runners() {
  let (both, done, lines) = own_path_step(false);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!lines.contains(" placed "), "{lines}");
  drop(both);

  let (_both, done, lines) = own_path_step(true);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(lines.contains(" placed "), "{}", done.err);
  assert!(lines.contains("-- bmo-testbed --help"), "{lines}");
}

fn own_path_step(runners: bool) -> (Both, crate::stand::Ran, String) {
  let far = far_apart("printf '%s\\n' \"$*\" >> \"$BMO_DATA_DIR/lines\"");
  let both = Both::new(["machine-2", &LANES.placed.here], &far);

  if runners {
    let file = both.dir.join("env/placement.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let named = text.replace("order = [", "order = [\"runners\", ");

    std::fs::write(&file, format!("{named}[runners]\n")).unwrap();
  }

  let own = env!("CARGO_BIN_EXE_bmo-testbed");
  let done = ran(
    testbed(&both.repo, &both.dir, &["step", "--name=a-step", "--dir=.", "--", own, "--help"])
      .env("HOME", &both.dir),
  );
  let lines = std::fs::read_to_string(both.dir.join("lines")).unwrap_or_default();

  (both, done, lines)
}

// A command that stays says why while it still waits for this machine's turn; with no machine to go to, it
// says nothing.
#[test]
fn a_command_that_stays_says_why_while_it_waits_and_says_nothing_with_nowhere_to_go() {
  let both = Both::new(["machine-2", &LANES.placed.here], &far_apart(""));
  let outside = both.dir.join("elsewhere/Cargo.toml").to_string_lossy().into_owned();
  let path_line =
    fill_marks(&LANES.placed.stays_path, &[("path", &outside), ("top", &both.repo.to_string_lossy())]);

  std::fs::create_dir_all(both.repo.join("src")).unwrap();
  std::fs::write(
    both.repo.join("Cargo.toml"),
    "[package]\nname = \"small\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
  )
  .unwrap();
  std::fs::write(both.repo.join("src/lib.rs"), "").unwrap();

  let said_while_waiting = |args: &[&str], line: &str| {
    let here = holding(&both.here_lock(), Lane::Wide);
    let log = both.dir.join("stderr");
    let mut command = testbed(&both.repo, &both.dir, args);

    command
      .env("HOME", &both.dir)
      .env("BMO_TESTBED_SEATS", "1")
      .stderr(std::fs::File::create(&log).unwrap());

    let run = with_toolchain(&mut command).spawn().expect("the binary starts");
    let said = || std::fs::read_to_string(&log).unwrap().lines().any(|said| said == line);

    until("the line", said, PATIENCE);
    until("waiting here", || !read_queue(&both.here_lock()).waiting.is_empty(), PATIENCE);
    drop(here);
    finished(run);
  };

  said_while_waiting(&["cargo", "check", "--offline", "--manifest-path", &outside], &path_line);
  let built_line = fill_marks(
    &LANES.placed.stays_build_compile_only,
    &[("command", "bmo-testbed cargo --compile-only build --offline")],
  );

  said_while_waiting(&["cargo", "build", "--offline"], &built_line);
  // A command `--compile-only` is not taken on is offered no such way out.
  said_while_waiting(&["cargo", "bench", "--offline"], &LANES.placed.stays_build);

  std::fs::remove_file(both.dir.join("env/placement.toml")).unwrap();

  let alone = ran(with_toolchain(
    testbed(&both.repo, &both.dir, &["cargo", "build", "--offline"]).env("HOME", &both.dir),
  ));

  assert_eq!(alone.code, 0, "{}\n{}", alone.out, alone.err);
  assert!(!alone.err.contains(&built_line), "{}", alone.err);
}

// `cargo --compile-only` sends a build whose files nothing here reads, and its diagnostics and exit code come
// back; the same command without it, or under the caller's own `BMO_TESTBED_PLACED`, builds here.
#[test]
fn a_compile_only_build_goes_to_the_placed_machine_and_one_without_the_word_stays() {
  let far = far_apart("printf '%s\\n' \"$*\" >> \"$BMO_DATA_DIR/lines\"");
  let both = Both::new(["machine-2", &LANES.placed.here], &far);

  std::fs::create_dir_all(both.repo.join("src")).unwrap();
  std::fs::write(
    both.repo.join("Cargo.toml"),
    "[package]\nname = \"small\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
  )
  .unwrap();
  std::fs::write(both.repo.join("src/lib.rs"), "pub fn broken() -> u8 { \"not a number\" }\n").unwrap();

  let run = |words: &[&str], placed: Option<&str>| {
    let lines = both.dir.join("lines");
    let _ = std::fs::remove_file(&lines);
    let args: Vec<&str> = ["cargo"].iter().chain(words).copied().collect();
    let mut command = testbed(&both.repo, &both.dir, &args);

    command.env("HOME", &both.dir).env_remove(MACHINE_VARIABLE);

    if let Some(value) = placed {
      command.env("BMO_TESTBED_PLACED", value);
    }

    let done = ran(with_toolchain(&mut command));

    (done, std::fs::read_to_string(lines).unwrap_or_default())
  };

  for words in [&["test", "--no-run", "--offline"][..], &["build", "--offline"]] {
    let marked: Vec<&str> = ["--compile-only"].iter().chain(words).copied().collect();
    let (done, lines) = run(&marked, None);
    let sent = format!("bmo-testbed cargo {}\n", words.join(" "));

    assert!(lines.contains(&sent), "{lines}\n{}", done.err);
    assert!(!lines.contains("--compile-only"), "{lines}");
    assert_eq!(done.code, 101, "{}\n{}", done.out, done.err);
    assert!(
      format!("{}{}", done.out, done.err).contains("error[E0308]"),
      "{}\n{}",
      done.out,
      done.err
    );

    for (words, placed) in [(words, None), (&marked[..], Some("1"))] {
      let (done, lines) = run(words, placed);

      assert!(!lines.contains("bmo-testbed cargo"), "{words:?}: {lines}");
      assert_eq!(done.code, 101, "{}\n{}", done.out, done.err);
    }
  }

  for words in [&["--compile-only", "run"][..], &["--compile-only", "prune"]] {
    let (done, lines) = run(words, None);

    assert_eq!(done.code, 2, "{words:?}: {}\n{}", done.out, done.err);
    assert!(done.err.contains(&LANES.placed.compile_only_refused), "{words:?}: {}", done.err);
    assert!(lines.is_empty(), "{lines}");
  }
}

// The caller's own `BMO_TESTBED_PLACED` keeps a run here and is said; a run a `placed` verb started, and one
// inside a held turn, carry it too and say nothing.
#[test]
fn a_run_its_caller_marked_as_placed_says_so_and_a_placed_or_held_run_does_not() {
  let both = Both::new(["machine-2", &LANES.placed.here], &far_apart(""));
  let run = ["run", "--adapter", "plain", "--", "true"];
  let said = |args: &[&str], variables: &[(&str, &str)]| {
    let mut command = testbed(&both.repo, &both.dir, args);

    command
      .env("HOME", &both.dir)
      .env_remove(MACHINE_VARIABLE)
      .envs(variables.iter().copied());

    let done = ran(&mut command);

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    done.err.contains(&LANES.placed.stays_caller)
  };
  let binary = env!("CARGO_BIN_EXE_bmo-testbed");
  let placed: Vec<&str> = ["placed", "--", binary].into_iter().chain(run).collect();

  assert!(said(&run, &[("BMO_TESTBED_PLACED", "1")]));
  assert!(!said(&run, &[("BMO_TESTBED_PLACED", "1"), ("BMO_TESTBED_HELD", "1")]));
  assert!(!said(&placed, &[]));
}

// Two machines, the first away: the run goes to the second, once. A bench there that others run in at another
// state sends the run home where this machine stands in the order, and is laid over where nowhere else is left.
#[test]
fn a_run_passes_the_machine_away_and_runs_once_on_the_next() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let refusing = dir.join("refusing-ssh");
  let marker = dir.join("marker");

  install("#!/bin/sh\nexit 255\n", &refusing);

  let mut away = released(&dir, None, None);
  let mut next = listed(&dir, "machine-3");

  away.settings.ssh = vec![refusing.to_string_lossy().into_owned()];
  // A far side of its own, so the lanes this test's own run holds say nothing of the machine.
  let far = dir.join("far-ssh");

  install(&dropping_ssh(&dir, 0), &far);
  next.settings.ssh = vec![far.to_string_lossy().into_owned()];
  next.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();
  checkout(&dir.join("repo"), "testbed = 0\n");

  let command =
    vec!["sh".to_owned(), "-c".to_owned(), format!("echo ran >> '{}'; exit 7", marker.display())];
  let env = data_env(&dir);
  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: dir.join("repo"),
    env: &env,
    turn: None,
    invocation: None,
    begun: None,
    build: None,
  };
  let bench = next.settings.place_of(BenchFor::Run, &dir.join("repo"), &dir);
  let lock = format!("bench-machine-3-{}.lock", checkout_target_name(Path::new(&bench)));
  let mut placement = placed(vec![away, next]);

  assert_eq!(placement.place(&ask), Some(7));
  assert_eq!(std::fs::read_to_string(&marker).unwrap(), "ran\n");

  let held = std::fs::File::open(dir.join("data/locks").join(lock)).expect("the bench's lock");

  held.lock().unwrap();

  assert_eq!(placement.place(&ask), None, "this machine is still to go to");

  placement.order = vec![Ordered::Placed(0), Ordered::Placed(1)];

  assert_eq!(placement.place(&ask), Some(7), "nowhere else is left");
  assert_eq!(std::fs::read_to_string(&marker).unwrap(), "ran\nran\n");
}

#[test]
fn an_order_without_this_machine_sends_a_step_naming_no_lane_too() {
  let both = Both::new(
    ["machine-2", &LANES.placed.here],
    &far_apart("printf '%s\\n' \"$*\" >> \"$BMO_DATA_DIR/lines\""),
  );
  let marker = both.marker();
  // Named through a variable: an absolute path outside the checkout would keep the step here.
  let declared = "testbed = 0\n\n[check]\nquick = [\"dashes\"]\n\n[[check.step]]\nid = \"mark\"\n\
                  command = \"echo ${BMO_TESTBED_MACHINE:-here} >> \\\"$BMO_DATA_DIR/marker\\\"\"\n";

  std::fs::write(both.repo.join("testbed.toml"), declared).unwrap();
  git(&both.repo, &["commit", "-q", "-am", "a step"]);
  std::fs::write(both.repo.join("open.txt"), "changed").unwrap();

  let file = both.dir.join("env/placement.toml");
  let both_named = std::fs::read_to_string(&file).unwrap();
  let here_left_out = both_named.replace(
    &format!("order = [\"machine-2\", \"{}\"]", LANES.placed.here),
    "order = [\"machine-2\"]\nlast_resort = \"wait\"",
  );

  assert_ne!(here_left_out, both_named);

  for (settings, ran_on) in [(both_named, "here\n"), (here_left_out, "machine-2\n")] {
    std::fs::write(&file, settings).unwrap();
    let _ = std::fs::remove_file(&marker);
    let done = ran(
      testbed(&both.repo, &both.dir, &["check"])
        .env("HOME", &both.dir)
        .env_remove("BMO_TESTBED_MACHINE"),
    );

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), ran_on, "{}\n{}", done.out, done.err);
  }

  // The testbed's own quick checks ran, and none of them was sent.
  let lines = std::fs::read_to_string(both.dir.join("lines")).unwrap_or_default();

  assert!(lines.contains("--name=mark"), "{lines}");
  assert!(!lines.contains("check quick"), "{lines}");
}

// "`status` lists what stays where the placement order leaves this machine out, and a holder that stays says why";
// an order naming this machine says neither.
#[test]
fn what_runs_on_a_left_out_machine_is_among_what_status_lists_as_staying() {
  let held = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(held.path()).unwrap();
  let repo = dir.join("repo");
  // Ends by itself where a failed assertion leaves the file unwritten.
  let wait = "for _ in $(seq 2400); do [ -e go ] && exit 0; sleep 0.05; done; exit 1";
  // A test file that waits as `wait` does.
  let test_file = "import { existsSync } from \"node:fs\";\nimport { test } from \"bun:test\";\n\n\
                   test(\"held\", () => {\n  for (let left = 2400; left > 0 && !existsSync(\"go\"); left -= 1) \
                   Bun.sleepSync(50);\n}, 120000);\n";
  // The file a check's case changes, so that its one waiting step is planned.
  type Case<'a> = (&'a str, &'a [&'a str], Option<&'a str>, Option<&'a str>);

  let cases: [Case<'_>; 5] = [
    (
      "absolutePath",
      &["step", "--name", "held", "--dir", ".", "--", "sh", "-c", wait, "x", "/etc/hosts"],
      None,
      None,
    ),
    (
      "caller",
      &["run", "--adapter", "plain", "--", "sh", "-c", wait],
      Some("BMO_TESTBED_PLACED"),
      None,
    ),
    (
      "localNeed",
      &["run", "--adapter", "plain", "--", "sh", "-c", wait],
      Some("SAMPLE_LOCAL"),
      None,
    ),
    ("caller", &["check"], Some("BMO_TESTBED_PLACED"), Some("wait.test.ts")),
    ("localNeed", &["check"], Some("SAMPLE_LOCAL"), Some("held.txt")),
  ];

  leaving_here_out(&dir);
  let declared = format!(
    "testbed = 0\n\n[runner]\nlocal_variables = [\"SAMPLE_LOCAL\"]\n\n[test]\nlanguages = [\"bun\"]\n\n\
     [[check.step]]\nid = \"held\"\ncommand = '{wait}'\nlane = \"wide\"\nwhen = [\"held.txt\"]\n"
  );

  checkout(&repo, &declared);

  let status = || {
    let done = ran(
      testbed(&repo, &dir, &["status", "--json"])
        .env("HOME", &dir)
        .env_remove("BMO_TESTBED_PLACED"),
    );

    serde_json::from_str::<serde_json::Value>(&done.out).unwrap()
  };

  for (kind, args, variable, changed) in cases {
    for file in ["go", "wait.test.ts", "held.txt"] {
      let _ = std::fs::remove_file(repo.join(file));
    }

    if let Some(changed) = changed {
      std::fs::write(repo.join(changed), test_file).unwrap();
    }

    let mut command = testbed(&repo, &dir, args);

    command.env("HOME", &dir).env_remove("BMO_TESTBED_MACHINE");

    if let Some(variable) = variable {
      command.env(variable, "1");
    }

    let mut run = command.spawn().unwrap();
    let holder = || status()["queues"]["items"][0]["holder"]["staysHere"].clone();

    until(kind, || holder() == kind, PATIENCE);

    // A check's holder is its waiting step, not one of its quick checks passing through.
    if let Some(changed) = changed {
      let command = status()["queues"]["items"][0]["holder"]["command"].to_string();
      let waiting = changed.strip_suffix(".txt").unwrap_or(changed);

      assert!(command.contains(waiting), "{kind}: {command}");
    }

    let listed = status()["staysHere"].clone();

    std::fs::write(repo.join("go"), "").unwrap();
    assert!(run.wait().unwrap().success(), "{kind}");
    assert!(listed.as_array().unwrap().iter().any(|one| one == kind), "{kind}: {listed}");
  }

  let file = dir.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();
  let left_in = format!("order = [\"machine-2\", \"{}\"]\n", LANES.placed.here);

  std::fs::write(&file, text.replace("order = [\"machine-2\"]\nlast_resort = \"wait\"\n", &left_in))
    .unwrap();
  assert_eq!(status()["staysHere"], serde_json::json!([]));

  // A set may still land here by `combined_order`, so a run no place takes is one to list.
  let lands = format!("{text}combined_order = [\"{}\"]\n", LANES.placed.here);

  std::fs::write(&file, lands).unwrap();

  let listed = status()["staysHere"].clone();

  assert!(listed.as_array().unwrap().iter().any(|one| one == "noPlace"), "{listed}");
}

// The line `classify` answers for a command staying on a left-out machine is of a kind `status` lists.
#[test]
fn a_stay_line_classify_answers_on_a_left_out_machine_is_of_a_kind_status_lists() {
  let held = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(held.path()).unwrap();
  let repo = dir.join("repo");

  leaving_here_out(&dir);
  checkout(&repo, "testbed = 0\n");

  // Told only where the run would wait here.
  let _held = holding(&dir.join("testbed.lock"), Lane::Wide);
  let asked = |words: &[&str]| {
    let mut command = testbed(&repo, &dir, words);

    command
      .env("HOME", &dir)
      .env("BMO_TESTBED_SEATS", "1")
      .env_remove("BMO_TESTBED_MACHINE")
      .env_remove("BMO_TESTBED_PLACED");

    let done = ran(&mut command);

    serde_json::from_str::<serde_json::Value>(&done.out).expect(&done.err)
  };
  let line = asked(&["classify", "--json", "bmo-testbed cargo build"])["stays"].clone();
  let listed = asked(&["status", "--json"])["staysHere"].clone();

  assert!(line.is_string(), "{line}");
  assert!(listed.as_array().unwrap().iter().any(|one| one == "resultFiles"), "{listed}");
}
