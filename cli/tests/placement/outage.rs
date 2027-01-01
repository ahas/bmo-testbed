//! A machine out of reach passing the run on at once, to the next machine or here, one event for each outage and
//! one for the machine's return, sent to the hook the machine's testbed environment file names, and `status`
//! reading the machine's release against the live one.

use super::*;
use std::time::Instant;

// "Where neither names a hook, the placed machine's events go to the owner's supervisor": through `notice`, an
// outage reaches the receiver's instructions as one notice however many runs give up on it, and its end as one more
#[test]
fn an_outage_and_its_end_reach_the_owner_s_supervisor_as_one_notice_each_through_notice() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let refusing = dir.join("refusing-ssh");
  let receiver = ReceiverStand::answering(201);
  let mut machine = released(&dir, None, None);
  let answering = machine.settings.ssh.clone();

  install("#!/bin/sh\necho 'no agent attached' >&2\nexit 255\n", &refusing);
  receiver.written_under(&machine.data_root, "stand-token");
  // The binary's own `notice`, on the test's data root and on no receiver the test's environment names.
  machine.hook.command = Some(format!(
    "env -u RECEIVER_ADDRESS BMO_DATA_DIR='{}' '{}' notice",
    machine.data_root.display(),
    env!("CARGO_BIN_EXE_bmo-testbed")
  ));
  machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let command = vec!["true".to_owned()];
  let env = data_env(&dir);
  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: dir.clone(),
    env: &env,
    turn: None,
    invocation: None,
    begun: None,
    build: None,
  };
  let codes = || receiver.noticed().iter().map(|one| one.body["kind"].clone()).collect::<Vec<_>>();

  assert!(!machine.ready_for(&ask));
  assert!(!machine.ready_for(&ask));
  assert_eq!(codes(), [json!("testbed:placed-unreachable")], "one outage is one notice");
  assert_eq!(receiver.noticed()[0].body["said"]["fact"]["detail"]["machine"], "machine-2");

  machine.settings.ssh = answering;
  assert!(machine.ready_for(&ask));
  assert!(machine.ready_for(&ask));
  assert_eq!(
    codes(),
    [json!("testbed:placed-unreachable"), json!("testbed:placed-recovered")],
    "its end is one notice more"
  );
}

// "where a disk there stands below the floor, that it takes no run now, naming each such disk's path, source, free
// space and the floor"
#[test]
fn status_says_a_disk_below_the_floor_and_how_much_is_free() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, Some(LIVE), Some(LIVE));
  let answering = dir.join("answering-ssh");

  install(
    &format!(
      "#!/bin/sh\n\
       printf '%s\\n' '{{\"filesystems\": [{{\"source\": \"/dev/sdd\", \"avail\": 12000000000}}]}}'\n\
       echo built-from:\necho {LIVE}\necho status-free:\necho status-free-code:0\n"
    ),
    &answering,
  );
  machine.settings.ssh = vec![answering.to_string_lossy().into_owned()];
  machine.settings.disk_free_gigabytes = Some(10.0);

  let roomy = machine.state();

  assert_eq!(roomy.release.as_deref(), Some(LIVE));
  assert!(roomy.current && !roomy.disks[0].below_floor, "{roomy:?}");

  machine.settings.disk_free_gigabytes = Some(50.0);

  let low = machine.state();
  let target = machine.settings.cargo_target.clone();
  let disk = fill_marks(
    &LANES.placed.disk_low,
    &[("path", &target), ("source", "/dev/sdd"), ("free", "12.0 GB"), ("floor", "50.0 GB")],
  );
  let said = fill_marks(&LANES.status.machine_closed, &[("why", &disk)]);
  let shown = serde_json::to_value(&low).unwrap();

  assert_eq!(low.line(), roomy.line() + &said);
  assert_eq!(shown["diskFloorBytes"], 50_000_000_000_u64);
  assert_eq!(
    shown["disks"],
    json!([{ "path": target, "source": "/dev/sdd", "freeBytes": 12_000_000_000_u64, "belowFloor": true }])
  );
}

// "A machine that cannot be reached passes the run on ... The first run that passes on for it sends
// `placed-unreachable`", once for the outage however many runs pass on; the machine answering again ends the outage
// and sends `placed-recovered` once; the events go to the hook the machine's testbed environment file names, plain
// or in quotes
#[test]
fn an_outage_is_told_once_however_many_runs_pass_on_and_its_end_once_to_the_machine_s_hook() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let refusing = dir.join("refusing-ssh");
  let marker = dir.join("ran-here");
  let hook = writing_hook(&dir).command.unwrap();
  let env_file = dir.join("data").join(MACHINE_ENV_FILE);

  checkout(&repo, "testbed = 0\n");
  install("#!/bin/sh\necho 'no agent attached' >&2\nexit 255\n", &refusing);
  std::fs::create_dir_all(env_file.parent().unwrap()).unwrap();
  std::fs::write(&env_file, format!("OTHER=1\nBMO_TESTBED_EVENT_HOOK=\"{hook}\"\n")).unwrap();

  let mut machine = released(&dir, None, None);
  let answering = machine.settings.ssh.clone();

  machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];
  machine.hook = machine_hook(&machine.data_root, &Env::new());

  let command = vec!["touch".to_owned(), marker.to_string_lossy().into_owned()];
  let env = data_env(&dir);
  let ask = PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: repo.clone(),
    env: &env,
    turn: None,
    invocation: None,
    begun: None,
    build: None,
  };

  // The order names this machine after the one away, so each run passes on to run here.
  assert_eq!(alone(&machine).place(&ask), None);
  assert_eq!(alone(&machine).place(&ask), None);
  assert!(!marker.exists(), "the placement runs nothing itself");

  let (events, payload) = sent(&dir);

  assert_eq!(events, "placed-unreachable\n", "one outage is told once");
  assert_eq!(payload["detail"]["machine"], "machine-2");
  assert_eq!(payload["detail"]["said"], "no agent attached");
  assert!(payload["detail"]["since"].is_string(), "{payload}");

  let since = payload["detail"]["since"].clone();

  machine.settings.ssh = answering;
  assert_eq!(machine.answers(), Ok(()));
  assert_eq!(machine.answers(), Ok(()));

  let (events, payload) = sent(&dir);

  assert_eq!(events, "placed-unreachable\nplaced-recovered\n", "its end is told once");
  assert_eq!(payload["detail"]["since"], since);

  machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];
  assert_eq!(alone(&machine).place(&ask), None);
  assert_eq!(
    sent(&dir).0,
    "placed-unreachable\nplaced-recovered\nplaced-unreachable\n",
    "a new outage is told again"
  );
}

// An outage that ends before any run passed on for it was never told, so its end is not told either.
#[test]
fn an_outage_no_run_passed_on_for_ends_untold() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let refusing = dir.join("refusing-ssh");
  let mut machine = released(&dir, None, None);
  let answering = machine.settings.ssh.clone();

  install("#!/bin/sh\necho 'no agent attached' >&2\nexit 255\n", &refusing);
  machine.hook = writing_hook(&dir);
  machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];
  assert!(machine.answers().is_err());

  machine.settings.ssh = answering;
  assert_eq!(machine.answers(), Ok(()));
  assert!(!dir.join("events").exists());
}

// "the environment's `BMO_TESTBED_EVENT_HOOK`, else the one the machine's testbed environment file names, else
// none"
#[test]
fn the_machine_s_hook_is_the_environment_s_else_its_testbed_environment_file_s() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let file = dir.join(MACHINE_ENV_FILE);
  let named = |env: &Env| machine_hook(&dir, env).command;
  let none = Env::new();

  assert_eq!(named(&none), None);

  std::fs::create_dir_all(file.parent().unwrap()).unwrap();
  std::fs::write(
    &file,
    "BMO_CARGO_TARGET_CEILING_GB=300\nBMO_TESTBED_EVENT_HOOK=/opt/tell --to supervisor\n",
  )
  .unwrap();
  assert_eq!(named(&none).as_deref(), Some("/opt/tell --to supervisor"));

  std::fs::write(&file, "BMO_TESTBED_EVENT_HOOK='/opt/tell --to supervisor'\n").unwrap();
  assert_eq!(named(&none).as_deref(), Some("/opt/tell --to supervisor"));

  let set = Env::from([("BMO_TESTBED_EVENT_HOOK".to_owned(), "/opt/other".to_owned())]);

  assert_eq!(named(&set).as_deref(), Some("/opt/other"));
}

// "Nothing waits for a machine to come back": a machine that does not answer is asked once, and the run passes on
#[test]
fn a_run_passes_on_at_once_from_a_machine_out_of_reach() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let ssh = dir.join("ssh");
  let asked = dir.join("asked");
  let mut machine = released(&dir, None, None);

  // The machine would answer from the fourth time it is asked on.
  install(
    &dropping_ssh(&dir, 0).replacen(
      "shift\n",
      &format!(
        "shift\nn=$(( $(cat {asked} 2>/dev/null || echo 0) + 1 ))\necho $n > {asked}\n\
         if [ $n -le 3 ]; then echo 'no agent attached' >&2; exit 255; fi\n",
        asked = asked.display()
      ),
      1,
    ),
    &ssh,
  );
  machine.settings.ssh = vec![ssh.to_string_lossy().into_owned()];
  machine.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();
  checkout(&dir.join("repo"), "testbed = 0\n");

  let command = vec!["sh".to_owned(), "-c".to_owned(), "exit 7".to_owned()];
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

  assert_eq!(alone(&machine).place(&ask), None);

  let times: usize = std::fs::read_to_string(&asked).unwrap().trim().parse().unwrap();

  assert_eq!(times, 1, "it was asked {times} times");
}

// "A connection that breaks once the run has begun passes the run on too ... the run starts again from its
// beginning on the next machine in the order that takes it, or here"
#[test]
fn a_run_whose_connection_breaks_under_it_passes_on() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let ssh = dir.join("ssh");
  let mut machine = released(&dir, None, None);

  // The run's own line there breaks; every other line answers.
  install(&dropping_ssh(&dir, 1), &ssh);
  machine.settings.ssh = vec![ssh.to_string_lossy().into_owned()];
  machine.settings.testbed = env!("CARGO_BIN_EXE_bmo-testbed").to_owned();
  checkout(&dir.join("repo"), "testbed = 0\n");

  let command = vec!["sh".to_owned(), "-c".to_owned(), "exit 7".to_owned()];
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

  assert_eq!(alone(&machine).place(&ask), None, "the broken run passes on");
  assert_eq!(alone(&machine).place(&ask), Some(7), "a run that ends there gives its own code");
}

// `status` reads the placed machine: "whether it answers, and where it does, the commit its testbed is built from and
// whether that is this machine's live testbed release"
#[test]
fn status_reads_the_machine_s_release_against_the_live_one_and_says_one_out_of_reach() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  // Each case asks under a data root of its own, so none reads another's answer.
  let state = |machine: &mut MachinePlacement, case: &str| {
    machine.data_root = dir.join(case);
    // No disk stands below it, and the build root there does not stand, so none reads.
    machine.settings.disk_free_gigabytes = Some(0.0);
    machine.state()
  };
  let current = state(&mut released(&dir, Some(LIVE), Some(LIVE)), "current");

  assert_eq!(
    current,
    MachineState {
      machine: "machine-2".to_owned(),
      reached: true,
      said: None,
      outage_since: None,
      release: Some(LIVE.to_owned()),
      live: Some(LIVE.to_owned()),
      current: true,
      disk_floor_bytes: 0,
      disks: Vec::new(),
      // The testbed there answers no `status`, so nothing is said of what it takes or runs.
      takes: false,
      why: None,
      taken: None,
      seats: None,
      running: Vec::new(),
    }
  );
  assert_eq!(
    current.line(),
    fill_marks(
      &LANES.status.machine,
      &[
        ("machine", "machine-2"),
        ("state", &fill_marks(&LANES.status.machine_current, &[("release", &LIVE[..12])])),
      ]
    )
  );

  let behind = state(&mut released(&dir, Some(FAR), Some(LIVE)), "behind");

  assert!(!behind.current && behind.reached, "{behind:?}");
  assert!(
    behind.line().ends_with(&fill_marks(
      &LANES.status.machine_behind,
      &[("release", &FAR[..12]), ("live", &LIVE[..12])]
    )),
    "{}",
    behind.line()
  );

  let refusing = dir.join("refusing-ssh");
  let mut away = released(&dir, Some(LIVE), Some(LIVE));

  install("#!/bin/sh\necho 'no agent attached' >&2\nexit 255\n", &refusing);
  away.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  // A run found it away, so an outage stands.
  away.data_root = dir.join("away");
  assert!(away.answers().is_err());

  let unreached = state(&mut away, "away");
  let since = unreached.outage_since.clone().expect("the outage a run began");
  let outage = fill_marks(&LANES.status.machine_outage, &[("since", &since)]);

  assert!(!unreached.reached && !unreached.current, "{unreached:?}");
  assert_eq!(unreached.said.as_deref(), Some("no agent attached"));
  assert!(
    unreached.line().ends_with(&fill_marks(
      &LANES.status.machine_unreached,
      &[("said", "no agent attached"), ("outage", &outage)]
    )),
    "{}",
    unreached.line()
  );
}

// One machine away is passed over on its own and told on its own: two machines away are two outages, and one
// answering again ends its own alone.
#[test]
fn each_machine_s_outage_is_told_and_ended_on_its_own() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let refusing = dir.join("refusing-ssh");

  install("#!/bin/sh\nexit 255\n", &refusing);

  let mut machines = vec![released(&dir, None, None), listed(&dir, "machine-3")];
  let answering = machines[0].settings.ssh.clone();

  for machine in &mut machines {
    machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];
    machine.hook = writing_hook(&dir);
  }

  checkout(&dir.join("repo"), "testbed = 0\n");

  let command = vec!["true".to_owned()];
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
  let mut placement = placed(machines);

  assert_eq!(placement.place(&ask), None);
  assert_eq!(placement.place(&ask), None);
  assert_eq!(sent(&dir).0, "placed-unreachable\nplaced-unreachable\n", "one notice a machine");

  placement.machines[0].settings.ssh = answering;
  assert_eq!(placement.machines[0].answers(), Ok(()));
  assert!(placement.machines[1].answers().is_err());

  let (events, payload) = sent(&dir);

  assert_eq!(events, "placed-unreachable\nplaced-unreachable\nplaced-recovered\n");
  assert_eq!(payload["detail"]["machine"], "machine-2");
  assert!(!placement.machines[1].ready_for(&ask));
  assert_eq!(sent(&dir).0, events, "the outage still standing was told already");
}

// A label may start with another one and a dot, whose marks a machine found brought leaves standing.
#[test]
fn a_machine_found_brought_clears_its_own_release_failures_alone() {
  let dir = tempfile::tempdir().unwrap();
  let (one, other) = (ReleaseFailure::of(dir.path(), "a"), ReleaseFailure::of(dir.path(), "a.b"));

  assert!(one.first_to_tell(LIVE));
  assert!(other.first_to_tell(LIVE));

  one.cleared();

  assert!(one.first_to_tell(LIVE), "its own mark is gone");
  assert!(!other.first_to_tell(LIVE), "the other machine's stands");
}
