//! A connection to the placed machine refused or dropped, tried again: the codes that are tried again and for
//! how long, the question whether the machine answers, the copies making a bench ready, a run whose line never
//! reached the machine, the read-back of the built binaries, which ends a broken connection and never a
//! failed build, and the answer about the machine its `status` callers share.

use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use bmo_testbed_cli::placement::connection::{SSH_BROKE, tried};
use bmo_testbed_cli::placement::{
  Bench, BenchFor, BenchSource, FarEnd, LetGo, MachinePlacement, Ordered, ReadyBench, Why, ready_bench,
};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_deploy::deployment::{BuildAsk, Gate, GateFault};
use bmo_testbed_suite::crates::checkout_target_name;
use serde_json::json;

use super::{FAR, LIVE, bringing, dropping_ssh, on_machine, placed, released, settle};
use crate::stand::{checkout, git, install, ran, testbed};

const REFUSED: &str = "Connection closed by stand";

// A stand-in `ssh` running its line on this machine, but for the lines holding the words of a rule: each is
// counted, and the first `times` of them are refused as `ssh` refuses a connection.
fn refusing_ssh(dir: &Path, rules: &[(&str, usize)]) -> PathBuf {
  let ssh = dir.join("ssh");
  let cases: String = rules
    .iter()
    .enumerate()
    .map(|(at, (words, times))| {
      let count = dir.join(format!("count-{at}")).display().to_string();

      format!(
        "case \"$*\" in *'{words}'*) n=$(( $(cat '{count}' 2>/dev/null || echo 0) + 1 )); echo $n > '{count}'\n\
         if [ $n -le {times} ]; then echo '{REFUSED}' >&2; exit 255; fi ;; esac\n"
      )
    })
    .collect();

  install(
    &format!(
      "#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in -o) shift 2 ;; -*) shift ;; *) break ;; esac; done\n\
       shift\n\
       case \"$*\" in *bmo-cargo-prune.service*) exit 0 ;; esac\n{cases}exec sh -c \"$*\"\n"
    ),
    &ssh,
  );
  ssh
}

fn counted(dir: &Path, rule: usize) -> usize {
  std::fs::read_to_string(dir.join(format!("count-{rule}")))
    .map_or(0, |count| count.trim().parse().unwrap())
}

fn scene() -> (tempfile::TempDir, PathBuf) {
  let held = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(held.path()).unwrap();

  (held, dir)
}

fn ended(code: i32, said: &str) -> std::io::Result<Output> {
  Ok(Output {
    status: ExitStatus::from_raw(code << 8),
    stdout: Vec::new(),
    stderr: said.as_bytes().to_vec(),
  })
}

#[test]
fn a_broken_connection_is_tried_again_within_its_tries_and_time_and_any_other_end_is_not() {
  let pauses = [Duration::ZERO; 3];
  let run = |within, codes: &[i32]| {
    let mut asked = 0;
    let done = tried(&pauses, within, SSH_BROKE, &LetGo::default(), || {
      asked += 1;
      ended(codes[(asked - 1).min(codes.len() - 1)], &format!("try {asked}"))
    })
    .unwrap();

    (asked, done.status.code(), String::from_utf8(done.stderr).unwrap())
  };

  assert_eq!(run(None, &[255, 255, 0]), (3, Some(0), "try 3".to_owned()));
  assert_eq!(run(None, &[1, 0]), (1, Some(1), "try 1".to_owned()));
  assert_eq!(run(None, &[255]), (4, Some(255), "try 4".to_owned()));

  let mut asked = 0;
  let once = [Duration::from_secs(600)];
  let _ = tried(&once, Some(Duration::from_secs(1)), SSH_BROKE, &LetGo::default(), || {
    asked += 1;
    ended(255, "")
  });

  assert_eq!(asked, 1, "a pause ending past the time given is not taken");
}

#[test]
fn a_machine_refusing_one_connection_answers_and_begins_no_outage() {
  let (_held, dir) = scene();
  let mut machine = released(&dir, None, None);

  refusing_ssh(&dir, &[("true", 1)]);
  machine.pauses = vec![Duration::ZERO];

  assert_eq!(machine.answers(), Ok(()));
  assert_eq!(counted(&dir, 0), 2);
  assert_eq!(machine.state().outage_since, None);
}

#[test]
fn a_bench_is_made_ready_over_a_push_and_a_copy_each_refused_once() {
  let (_held, dir) = scene();
  let repo = dir.join("repo");
  let mut machine = released(&dir, None, None);

  refusing_ssh(&dir, &[("git-receive-pack", 1), ("rsync --server", 1)]);
  machine.pauses = vec![Duration::ZERO];
  checkout(&repo, "testbed = 0\n");
  std::fs::write(repo.join("open.txt"), "open\n").unwrap();

  let commit = git(&repo, &["rev-parse", "HEAD"]);
  let bench = machine
    .ready(&repo, &commit, BenchFor::Run)
    .map(|bench| PathBuf::from(bench.path))
    .unwrap();

  assert_eq!((counted(&dir, 0), counted(&dir, 1)), (2, 2));
  assert_eq!(std::fs::read_to_string(bench.join("open.txt")).unwrap(), "open\n");
}

#[test]
fn a_file_refused_while_it_is_written_says_what_ssh_said() {
  let (_held, dir) = scene();
  let repo = dir.join("repo");
  let ssh = refusing_ssh(&dir, &[("cat > ", usize::from(u8::MAX))]);

  checkout(&repo, "testbed = 0\n");

  let bench = Bench {
    destination: "stand".to_owned(),
    path: dir.join("bench").to_string_lossy().into_owned(),
    ssh: vec![ssh.to_string_lossy().into_owned()],
  };
  let source = BenchSource {
    checkout: &repo,
    remote: "",
    commit: &git(&repo, &["rev-parse", "HEAD"]),
    open_files: false,
    trees: Vec::new(),
    laid: vec![(dir.join("laid").to_string_lossy().into_owned(), "x".repeat(4 << 20))],
    pauses: &[],
    let_go: &LetGo::default(),
  };
  let said = ready_bench(&bench, &source).unwrap_err();

  assert!(said.contains(REFUSED), "{said}");
}

// A testbed there that runs the words handed to its `placed` verb.
const PLACED: &str = "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n";

#[test]
fn a_run_is_started_again_only_where_its_line_never_reached_the_machine() {
  let (_held, dir) = scene();
  let testbed = dir.join("placed-testbed");
  let mut machine = released(&dir, None, None);
  let bench = ReadyBench {
    hold: None,
    path: dir.to_string_lossy().into_owned(),
    checkouts: Vec::new(),
    heads: Vec::new(),
    within: String::new(),
    from: Vec::new(),
    stood: Vec::new(),
    close: false,
  };
  let words = ["sh", "-c", "exit 7"].map(str::to_owned);

  install(PLACED, &testbed);
  machine.settings.testbed = testbed.to_string_lossy().into_owned();
  machine.pauses = vec![Duration::ZERO; 2];
  refusing_ssh(&dir, &[(" placed ", 1)]);

  let ran = machine.run_there(&bench, &words, false, None, &Arc::default(), &Stop::default());

  assert_eq!((ran, counted(&dir, 0)), (FarEnd::Ended(7), 2));

  // The line runs there and the connection breaks after it.
  let asked = dir.join("asked");

  install(
    &format!(
      "#!/bin/sh\nwhile [ $1 = -o ]; do shift 2; done\nshift\necho >> '{}'\nsh -c \"$*\"\nexit 255\n",
      asked.display()
    ),
    &dir.join("ssh"),
  );

  let ran = machine.run_there(&bench, &words, false, None, &Arc::default(), &Stop::default());

  assert_eq!(ran, FarEnd::Broken);
  assert_eq!(std::fs::read_to_string(&asked).unwrap().lines().count(), 1);
}

#[test]
fn the_line_saying_the_machine_was_reached_is_not_passed_on() {
  let (_held, dir) = scene();
  let repo = dir.join("repo");
  let ssh = dir.join("ssh");

  install(&dropping_ssh(&dir, 1), &ssh);
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", "exit 7"]);

  assert_eq!(done.code, 7, "{}\n{}", done.out, done.err);
  assert!(!done.err.contains(&LANES.placed.reached_there), "{}", done.err);
  // The run ended there: it neither broke nor fell back to this machine.
  assert!(done.err.contains("running on machine-2"), "{}", done.err);
  assert!(!done.out.contains(&LANES.placed.broken), "{}", done.out);
}

#[test]
fn the_binaries_are_read_back_past_a_refused_connection_and_a_missing_one_is_asked_once() {
  let (_held, dir) = scene();
  let bench_dir = dir.join("bench");
  let mut machine = released(&dir, None, None);
  let built = dir
    .join("cargo-target/checkouts")
    .join(checkout_target_name(&bench_dir))
    .join("release");
  let bench = ReadyBench {
    hold: None,
    path: bench_dir.to_string_lossy().into_owned(),
    checkouts: Vec::new(),
    heads: Vec::new(),
    within: String::new(),
    from: Vec::new(),
    stood: Vec::new(),
    close: false,
  };
  let binaries = ["one", "two"].map(str::to_owned);
  let into = dir.join("fetched");

  std::fs::create_dir_all(&bench_dir).unwrap();
  std::fs::create_dir_all(&built).unwrap();

  for binary in &binaries {
    std::fs::write(built.join(binary), binary).unwrap();
  }

  machine.pauses = vec![Duration::ZERO; 2];
  refusing_ssh(&dir, &[("rsync --server", 2)]);

  assert_eq!(machine.fetch_binaries(&bench, "release", &binaries, &into, &into), Ok(()));
  assert_eq!(std::fs::read_to_string(into.join("one")).unwrap(), "one");
  assert_eq!(std::fs::read_to_string(into.join("two")).unwrap(), "two");

  std::fs::remove_file(dir.join("count-0")).unwrap();
  refusing_ssh(&dir, &[("rsync --server", 0)]);

  let missing = machine
    .fetch_binaries(&bench, "release", &["absent".to_owned()], &into, &into)
    .unwrap_err();

  assert_eq!((missing.broken, counted(&dir, 0)), (false, 1), "{}", missing.said);

  refusing_ssh(&dir, &[("rsync --server", usize::from(u8::MAX))]);

  let refused = machine.fetch_binaries(&bench, "release", &binaries, &into, &into).unwrap_err();

  assert!(refused.broken && refused.said.contains(REFUSED), "{}", refused.said);
}

#[test]
fn a_read_back_the_connection_breaks_is_no_failed_build_though_the_machine_answers_again() {
  let (_held, dir) = scene();
  let repo = dir.join("repo");
  let machine = released(&dir, None, None);

  // The build there ends well, and only the read-back is refused.
  let ssh = refusing_ssh(&dir, &[("rsync --server", usize::from(u8::MAX))]);
  let script = std::fs::read_to_string(&ssh).unwrap();

  install(
    &script.replace("exec sh -c", "case \"$*\" in *' placed '*) exit 0 ;; esac\nexec sh -c"),
    &ssh,
  );
  checkout(&repo, "testbed = 0\n");

  let mut gate = bringing(machine, false);

  gate.here_in_order = false;

  let built = gate.build(&BuildAsk {
    root: &repo,
    commit: &git(&repo, &["rev-parse", "HEAD"]),
    tree: &repo,
    profile: "release",
    binaries: &["tool".to_owned()],
    built: &dir.join("built"),
    skipped: &[],
    first: None,
    version: "1.0.0-0.nightly.20261125",
    warn: &|_| {},
  });

  assert!(matches!(built, Some(Err(GateFault::Broken(_)))), "{built:?}");
}

// A stand-in `ssh` appending a line for each call before it does what `then` says.
fn counting_ssh(dir: &Path, then: &str) -> Vec<String> {
  let ssh = dir.join("counting-ssh");
  let calls = dir.join("calls").display().to_string();

  install(
    &format!(
      "#!/bin/sh\necho asked >> '{calls}'\nwhile [ $# -gt 0 ]; do case \"$1\" in -o) shift 2 ;; -*) shift ;; \
       *) break ;; esac; done\nshift\n\
       case \"$*\" in *bmo-cargo-prune.service*) exit 0 ;; esac\n{then}\n"
    ),
    &ssh,
  );
  vec![ssh.to_string_lossy().into_owned()]
}

fn calls(dir: &Path) -> usize {
  std::fs::read_to_string(dir.join("calls")).map_or(0, |calls| calls.lines().count())
}

#[test]
fn eight_asking_the_machine_s_state_at_once_open_one_connection() {
  let (_held, dir) = scene();
  let mut machine = released(&dir, Some(FAR), None);
  let together = Barrier::new(8);

  machine.settings.ssh = counting_ssh(&dir, "exec sh -c \"$*\"");

  let states: Vec<_> = std::thread::scope(|scope| {
    let asking: Vec<_> = (0..8)
      .map(|_| {
        scope.spawn(|| {
          together.wait();
          machine.state()
        })
      })
      .collect();

    asking.into_iter().map(|asked| asked.join().unwrap()).collect()
  });

  assert_eq!(calls(&dir), 1);
  assert!(states.iter().all(|state| state.release.as_deref() == Some(FAR)), "{states:?}");
}

#[test]
fn one_connection_gives_the_release_and_the_disks_and_a_missing_built_from_still_gives_the_disks() {
  let (_held, dir) = scene();

  for (case, far) in [("named", Some(FAR)), ("unnamed", None)] {
    let dir = dir.join(case);

    std::fs::create_dir_all(&dir).unwrap();

    let mut machine = released(&dir, far, None);

    std::fs::create_dir_all(&machine.settings.cargo_target).unwrap();
    machine.settings.ssh = counting_ssh(&dir, "exec sh -c \"$*\"");

    let state = machine.state();

    assert_eq!(calls(&dir), 1, "{case}");
    assert!(state.reached, "{state:?}");
    assert_eq!(state.release.as_deref(), far);
    assert_eq!(state.disks.len(), 1, "{state:?}");
    assert_eq!(state.disks[0].path, machine.settings.cargo_target);
    assert!(state.disks[0].free_bytes > 0, "{state:?}");
  }
}

#[test]
fn a_shared_answer_is_asked_again_once_old_or_dated_ahead_or_asked_under_other_settings() {
  let (_held, dir) = scene();
  let mut machine = released(&dir, Some(FAR), None);
  let kept = dir.join("data/testbed/placed-state/machine-2.json");
  let answered_off_by = |milliseconds: i64| {
    let mut answer: serde_json::Value = serde_json::from_slice(&std::fs::read(&kept).unwrap()).unwrap();

    answer["answeredAt"] = (answer["answeredAt"].as_i64().unwrap() + milliseconds).into();
    std::fs::write(&kept, answer.to_string()).unwrap();
  };
  let share = i64::try_from(LANES.connection.share_seconds).unwrap() * 1000;

  machine.settings.ssh = counting_ssh(&dir, "exec sh -c \"$*\"");
  machine.state();
  machine.state();
  assert_eq!(calls(&dir), 1);

  answered_off_by(-share);
  machine.state();
  assert_eq!(calls(&dir), 2);

  answered_off_by(share);
  machine.state();
  assert_eq!(calls(&dir), 3);

  machine.settings.destination = Some("other".to_owned());
  machine.state();
  assert_eq!(calls(&dir), 4);

  machine.settings.disk_free_gigabytes = Some(1.0);
  assert_eq!(machine.state().disk_floor_bytes, 1_000_000_000);
  assert_eq!(calls(&dir), 4, "the floor is read anew against the kept figures");

  machine.settings.disk_paths = vec![dir.to_string_lossy().into_owned()];
  machine.state();
  assert_eq!(calls(&dir), 5);

  machine.settings.cargo_target = dir.to_string_lossy().into_owned();
  machine.state();
  assert_eq!(calls(&dir), 6);
}

#[test]
fn an_answer_that_the_machine_is_out_of_reach_is_shared_too() {
  let (_held, dir) = scene();
  let mut machine = released(&dir, None, None);

  machine.settings.ssh = counting_ssh(&dir, &format!("echo '{REFUSED}' >&2; exit 255"));

  let first = machine.state();
  let second = machine.state();

  assert_eq!(calls(&dir), 1);
  assert_eq!(first, second);
  assert_eq!((second.reached, second.said.as_deref()), (false, Some(REFUSED)));
}

#[test]
fn bringing_the_testbed_there_to_a_release_drops_the_shared_answer() {
  let (_held, dir) = scene();
  let machine = released(&dir, Some(FAR), None);
  let release = dir.join("release/bin");

  std::fs::create_dir_all(&release).unwrap();
  install("#!/bin/sh\n", &release.join("bmo-testbed"));
  std::fs::write(release.join("built-from"), format!("{LIVE}\n")).unwrap();
  assert_eq!(machine.state().release.as_deref(), Some(FAR));

  machine.bring_testbed(&release.join("bmo-testbed"), LIVE).unwrap();

  assert_eq!(machine.state().release.as_deref(), Some(LIVE));
}

// A stand-in `ssh` that hangs on the lines holding `words`, in a process of its own below its shell, and runs
// every other line here.
fn hanging_ssh(dir: &Path, words: &str) -> PathBuf {
  let ssh = dir.join("ssh");

  install(
    &format!(
      "#!/bin/sh\nwhile [ \"$1\" = -o ]; do shift 2; done\nshift\ncase \"$*\" in *'{words}'*) sleep 600; exit 0 ;; esac\nexec sh -c \"$*\"\n"
    ),
    &ssh,
  );
  ssh
}

#[test]
fn a_call_to_a_machine_that_hangs_comes_back_once_it_is_let_go() {
  let (_held, dir) = scene();
  let mut machine = released(&dir, None, None);
  let asked = Instant::now();

  hanging_ssh(&dir, "true");
  machine.pauses = vec![Duration::from_secs(600)];
  machine.let_go = LetGo::when(move || asked.elapsed() > Duration::from_millis(300));

  assert!(machine.answers().is_err());
  assert!(asked.elapsed() < crate::stand::PATIENCE, "{:?}", asked.elapsed());
  assert_eq!(machine.state().outage_since, None, "a call let go says nothing of the machine");
}

#[test]
fn a_copy_cut_short_leaves_the_file_there_as_it_stood() {
  let (_held, dir) = scene();
  let mut machine = released(&dir, None, None);
  let release = dir.join("release/bin");
  let there = Path::new(&machine.settings.testbed).to_path_buf();
  let ssh = dir.join("ssh");

  std::fs::create_dir_all(&release).unwrap();
  install(super::RUNS, &release.join("bmo-testbed"));
  std::fs::write(release.join("built-from"), format!("{LIVE}\n")).unwrap();
  std::fs::write(&there, "as it stood").unwrap();
  install(
    "#!/bin/sh\nwhile [ \"$1\" = -o ]; do shift 2; done\nshift\ncase \"$*\" in 'cat > '*) head -c 3 | sh -c \"$*\"; exit ;; esac\nexec sh -c \"$*\"\n",
    &ssh,
  );
  machine.pauses = Vec::new();

  let said = machine.bring_testbed(&release.join("bmo-testbed"), LIVE).unwrap_err();

  assert!(said.contains(&LANES.placed.cut_short), "{said}");
  assert_eq!(std::fs::read_to_string(&there).unwrap(), "as it stood");

  let left: Vec<_> = std::fs::read_dir(there.parent().unwrap()).unwrap().flatten().collect();

  assert_eq!(left.len(), 1, "nothing is left beside it: {left:?}");
}

// A machine labelled `label` in a directory of its own, whose testbed answers `status --free` with `free` and
// holds one run, and whose `ssh` counts the connections it is asked over.
fn answering(dir: &Path, label: &str, free: u8) -> MachinePlacement {
  let own = dir.join(label);

  std::fs::create_dir_all(&own).unwrap();

  let mut machine = released(&own, None, None);
  let run = json!({
    "scope": null, "checkout": "/work/one", "command": "cargo test", "pid": 1, "askedAt": 1, "heldAt": 2,
    "kept": false, "front": false, "next": false
  });
  let queues = json!({ "queues": { "more": false, "items": [
    { "name": "wide", "width": 4, "holders": [run], "holder": null, "waiting": [] }
  ] } });

  install(
    &format!(
      "#!/bin/sh\ncase \"$2\" in\n--free) exit {free} ;;\n--fill) echo '1 4' ;;\n--json) echo '{queues}' ;;\nesac\n"
    ),
    &own.join("far/bin/bmo-testbed"),
  );
  std::fs::create_dir_all(&machine.settings.cargo_target).unwrap();
  machine.settings.machine = Some(label.to_owned());
  machine.settings.ssh = counting_ssh(&own, "exec sh -c \"$*\"");
  machine.settings.disk_free_gigabytes = Some(0.0);
  machine
}

// "`status` ... a line for each placed machine ... whether it takes a run now and why not", of one, two and five
// machines, each asked over one connection.
#[test]
fn status_says_of_each_machine_whether_it_takes_a_run_why_not_and_what_it_runs() {
  for count in [1, 2, 5] {
    let (_held, dir) = scene();
    let mut machines: Vec<MachinePlacement> =
      (2..2 + count).map(|number| answering(&dir, &format!("machine-{number}"), 0)).collect();
    let mut expected: Vec<Option<Why>> = vec![None; count];

    if count == 2 {
      expected[1] = Some(Why::NotInOrder);
    }

    if count == 5 {
      machines[1] = answering(&dir.join("busy"), "machine-3", 3);
      machines[2] = answering(&dir.join("full"), "machine-4", 1);
      machines[3].settings.disk_free_gigabytes = Some(1e9);
      install(&format!("#!/bin/sh\necho '{REFUSED}' >&2\nexit 255\n"), &dir.join("refusing-ssh"));
      machines[4].settings.ssh = vec![dir.join("refusing-ssh").to_string_lossy().into_owned()];
      expected = vec![None, Some(Why::Busy), Some(Why::Full), Some(Why::DiskLow), Some(Why::Unreached)];
    }

    let mut all = placed(machines);

    if count == 2 {
      all.order = vec![Ordered::Placed(0), Ordered::Here];
    }

    let states = all.states();
    let whys: Vec<Option<Why>> = states.iter().map(|state| state.why).collect();

    assert_eq!(whys, expected, "{states:?}");

    for (at, state) in states.iter().enumerate() {
      assert_eq!(state.takes, state.why.is_none(), "{state:?}");

      if state.why == Some(Why::Unreached) {
        continue;
      }

      let own = match (count, at) {
        (5, 1) => dir.join("busy/machine-3"),
        (5, 2) => dir.join("full/machine-4"),
        _ => dir.join(&state.machine),
      };

      assert_eq!(calls(&own), 1, "{state:?}");
      assert_eq!((state.taken, state.seats), (Some(1), Some(4)), "{state:?}");
      assert_eq!(state.running.len(), 1, "{state:?}");
      assert_eq!(state.running[0].command, "cargo test");
      assert!(state.line().contains("cargo test (wide, /work/one)"), "{}", state.line());
    }
  }
}

// "With `BMO_TESTBED_PLACED` set to anything but `here` ... no placed machine is asked or listed"
#[test]
fn the_status_a_placed_machine_is_asked_asks_no_machine_onward() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let asked = dir.join("asked");
  let ssh = dir.join("marking-ssh");

  install(&format!("#!/bin/sh\ntouch '{}'\nexit 255\n", asked.display()), &ssh);
  settle(&dir, &ssh, "stand");

  let status = |placed: &str| {
    ran(
      testbed(&dir, &dir, &["status", "--json"])
        .env("HOME", &dir)
        .env("BMO_TESTBED_PLACED", placed),
    )
  };
  let there = status("1");

  assert!(there.out.contains("\"machines\": []"), "{}", there.out);
  assert!(!asked.exists());

  status("here");

  assert!(asked.exists());
}
