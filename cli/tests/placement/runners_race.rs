//! A run waiting here and sent to the runners is taken once, by one side.

use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use bmo_testbed_cli::placement::LastResort;
use bmo_testbed_cli::placement::runners::{
  CommitAsk, PUSHED_DIR, Pushed, REST_DIR, RunnerPlacement, RunnersStep, Seats, Slug, needed_programs,
  note_start, rest, rest_late, resting, trees,
};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::turn::{PlaceReason, Race, read_lane, read_turn_times};
use bmo_testbed_core::turn_runs::{TurnRun, TurnRuns};
use bmo_testbed_core::verb::BINARY;

use super::fleet::{Far, far_ssh, machine};
use super::runners_stand::{REFUSED_LINE, Stand, Ways, stand};
use super::*;

const WORDS: &[&str] = &["sh", "-c", "exit 0"];

// "the runners won: their code is the run's, nothing ran here, and the results are taken away there"
#[test]
fn a_run_the_runners_take_first_ends_with_their_code_and_never_runs_here() {
  let stand = stand(Ways::Ends(5));
  let (ended, here) = stand.run(|| stand.told());

  assert_eq!((ended, here), (Some(5), 0));
  // A second run reads where the first went, and the runners stand past every placed machine.
  let went: Vec<_> =
    read_turn_times(&stand.root.join("times")).into_iter().map(|one| one.machine).collect();

  assert_eq!(went, [Some(LANES.placed.runners.clone())]);
  assert_eq!(stand.hub.removed.load(Ordering::SeqCst), 1);
  assert!(!stand.bench().is_empty());
}

// "this computer won while the jobs were still preparing: the run there is cancelled"
#[test]
fn a_run_taken_here_while_the_runners_prepare_is_cancelled_there() {
  let stand = stand(Ways::Preparing);
  let (ended, here) = stand.run(|| stand.told());

  assert_eq!((ended, here), (None, 1));
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
}

// "a result that comes back in part runs the run again from its beginning, once, and is not sent again"
#[test]
fn a_run_whose_results_do_not_come_back_whole_runs_once_more_here() {
  let stand = stand(Ways::Resultless);
  let (ended, here) = stand.run(|| stand.told());

  assert_eq!((ended, here), (None, 1));
  assert_eq!(stand.hub.asked.load(Ordering::SeqCst), 2);

  let rests = resting(&stand.root);

  assert_eq!(rests.len(), 1);
  assert_eq!(rests[0].repository.as_deref(), Some("one/open"));
  assert!(rests[0].why.contains("bench 0"), "{}", rests[0].why);
}

// "a test that found no program on the runner that this computer has is no failed check"
#[test]
fn a_run_that_found_no_program_on_the_runner_runs_once_more_here() {
  let stand = stand(Ways::Unfound("sh"));

  assert_eq!(stand.run(|| stand.told()), (None, 1));

  let rests = resting(&stand.root);

  assert_eq!(rests.len(), 1);
  assert_eq!(rests[0].repository.as_deref(), Some("one/open"));
  assert!(rests[0].why.contains("the program sh "), "{}", rests[0].why);
}

#[test]
fn a_program_this_computer_lacks_too_leaves_the_runner_s_failure_standing() {
  let stand = stand(Ways::Unfound("no-such-program-5964"));

  assert_eq!(stand.run(|| stand.told()), (Some(1), 0));
  assert!(resting(&stand.root).is_empty());
}

#[test]
fn a_run_that_could_not_open_a_library_on_the_runner_runs_once_more_here() {
  for ways in [Ways::Unopened("libc.so.6"), Ways::UnopenedSetup("libc.so.6")] {
    let stand = stand(ways);

    assert_eq!(stand.run(|| stand.told()), (None, 1));

    let rests = resting(&stand.root);

    assert_eq!(rests.len(), 1);
    assert_eq!(rests[0].repository.as_deref(), Some("one/open"));
    assert!(rests[0].why.contains("the library libc.so.6 "), "{}", rests[0].why);
  }
}

#[test]
fn a_library_this_computer_lacks_too_leaves_the_runner_s_failure_standing() {
  let stand = stand(Ways::Unopened("libno-such-6002.so.1"));

  assert_eq!(stand.run(|| stand.told()), (Some(1), 0));
  assert!(resting(&stand.root).is_empty());
}

#[test]
fn a_connection_refused_on_the_runner_rests_it_by_what_this_computer_says() {
  let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
  let answering = listener.local_addr().unwrap().port();
  let day = RUNNERS.send.unfit_rest_seconds;

  for (port, rest) in [(Some(answering), day), (None, RUNNERS.send.rest_seconds)] {
    let stand = stand(Ways::Refused(port));
    let before = now_ms();
    let lasts = i64::try_from(rest).unwrap() * 1000;

    assert_eq!(stand.run(|| stand.told()), (None, 1));

    let rests = resting(&stand.root);

    assert_eq!(rests.len(), 1);
    assert!(rests[0].why.contains(REFUSED_LINE), "{}", rests[0].why);
    assert!(rests[0].until >= before + lasts && rests[0].until <= now_ms() + lasts);
  }

  // Nothing listens on port 1, so the failure is not the runner's want.
  let stand = stand(Ways::Refused(Some(1)));

  assert_eq!(stand.run(|| stand.told()), (Some(1), 0));
  assert!(resting(&stand.root).is_empty());
}

// "a claimed run called off on GitHub runs again here and rests nothing"
#[test]
fn a_claimed_run_called_off_without_a_result_rests_nothing() {
  let stand = stand(Ways::Dropped);

  assert_eq!(stand.run(|| stand.told()), (None, 1));
  assert!(resting(&stand.root).is_empty());
}

// "a run on the test database is sent as any other: the step on the runner starts the server there"
#[test]
fn a_step_on_the_test_database_goes_to_the_runners() {
  let stand = stand(Ways::Ends(5));
  let words = ["bmo-testbed", "step", "--name=a check", "--database", "--", "true"];

  assert_eq!(stand.run_of(&words, || stand.told()), (Some(5), 0));
  assert!(git(&stand.remote, &["show", "bmo-bench:plan.json"]).contains("--database"));
}

// "the plan names what the setup runs and what the declaration names for its tests or gives with a tool"
#[test]
fn a_plan_names_the_programs_the_repository_needs_on_a_runner() {
  let stand = stand(Ways::Ends(0));
  let declared = format!(
    "testbed = 0\n[test]\nsetup = [\"cd . && git --version\", \"/bin/sh -c true\"]\nprograms = [\"uv\"]\n\
     [[test.tool]]\nurl = \"https://example.org/a.tar\"\nsha256 = \"{}\"\nprograms = {{ stand-one = \"one\" }}\n",
    "0f".repeat(32)
  );

  std::fs::write(stand.work.join("testbed.toml"), declared).unwrap();
  git(&stand.work, &["add", "testbed.toml"]);
  git(&stand.work, &["commit", "-q", "-m", "setup"]);
  // A hash GitHub's main does not hold yet is read as a secret and keeps the run here.
  git(&stand.work, &["push", "-q", "origin", "HEAD:main"]);

  assert_eq!(stand.run(|| stand.told()), (Some(0), 0));

  let plan = git(&stand.remote, &["show", "bmo-bench:plan.json"]);
  let plan: serde_json::Value = serde_json::from_str(&plan).unwrap();

  assert_eq!(plan["programs"], serde_json::json!(["git", "stand-one", "uv"]));
}

#[test]
fn a_plan_names_the_browser_package_versions_the_commit_locks() {
  let bun = r#"{"lockfileVersion": 1, "packages": {
    "playwright-core": ["playwright-core@1.50.1", "", {}, "sha512-x"],
    "other/playwright-core": ["playwright-core@1.49.0", "", {}, "sha512-y"],
  }}"#;
  let npm = r#"{"packages": {"node_modules/playwright-core": {"version": "1.48.2"},
    "node_modules/a/node_modules/playwright-core": {"version": "1.50.1"}}}"#;
  let committed = |files: &[(&str, &str)]| {
    let stand = stand(Ways::Ends(0));

    for (path, text) in files {
      std::fs::create_dir_all(stand.work.join(path).parent().unwrap()).unwrap();
      std::fs::write(stand.work.join(path), text).unwrap();
    }

    git(&stand.work, &["add", "."]);
    git(&stand.work, &["commit", "-q", "-m", "locks"]);
    // A hash GitHub's main does not hold yet is read as a secret and keeps the run here.
    git(&stand.work, &["push", "-q", "origin", "HEAD:main"]);
    assert_eq!(stand.run(|| stand.told()), (Some(0), 0));

    let plan = git(&stand.remote, &["show", "bmo-bench:plan.json"]);

    serde_json::from_str::<serde_json::Value>(&plan).unwrap()
  };

  let plan = committed(&[("app/bun.lock", bun), ("site/package-lock.json", npm)]);

  assert_eq!(plan["browsers"], serde_json::json!(["1.48.2", "1.49.0", "1.50.1"]));

  let other = r#"{"lockfileVersion": 1, "packages": {"left": ["left@1.0.0", "", {}, "sha512-z"]}}"#;
  let plan = committed(&[("app/bun.lock", other), ("site/package-lock.json", "{}")]);

  assert_eq!(plan.get("browsers"), None);
}

// "what a command runs through a shell is read, and the projects' check scripts where it runs the suite"
#[test]
fn the_programs_a_command_and_a_project_s_check_script_run_are_needed() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();
  let written = |path: &str, text: &str| {
    std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    std::fs::write(root.join(path), text).unwrap();
  };

  written("testbed.toml", "testbed = 0\n[projects]\ndiscover = false\npaths = [\"app\"]\n");
  written(
    "app/package.json",
    r#"{"scripts": {"check": "PATH=\"$HOME/bin:$PATH\" env git status && ls"}}"#,
  );

  let repo = Repository::read(root).unwrap();
  let needed = |words: &[&str]| {
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

    needed_programs(&repo, &[], &[words], false)
  };
  let script = "cd . && export A=1 && command -v git && cat x && ./own.sh";

  assert_eq!(needed(&["bmo-testbed", "run", "--", "sh", "-c", script]), ["cat"]);
  assert_eq!(needed(&["bmo-testbed", "suite"]), ["git", "ls"]);

  // A name the project's own packages give is theirs, though this machine has it too.
  written("app/node_modules/.bin/git", "");
  assert_eq!(needed(&["bmo-testbed", "suite"]), ["ls"]);
}

// The stand's checkout with runs of "a check" long enough to be split in two.
fn split(ways: Ways) -> Stand {
  let stand = stand(ways);
  let runs = TurnRuns::of(&data_env(&stand.root), &stand.work.to_string_lossy(), "a check").unwrap();

  runs.keep(TurnRun {
    waited_seconds: 0.0,
    ran_seconds: 90.0,
    short: false,
    ended: 1,
    ..TurnRun::default()
  });
  stand
}

const TESTS: &[&str] = &["bmo-testbed", "cargo", "test"];

// "a run of tests goes in shares, and the first code that is not 0 is its code"
#[test]
fn a_split_run_ends_with_the_first_failing_share_s_code() {
  let stand = split(Ways::Ends(3));

  assert_eq!(stand.run_of(TESTS, || stand.told()), (Some(3), 0));

  let plan = git(&stand.remote, &["show", "bmo-bench:plan.json"]);

  assert!(plan.contains(r#""share":"1/2""#) && plan.contains(r#""share":"2/2""#), "{plan}");
  assert_eq!(stand.hub.removed.load(Ordering::SeqCst), 2);
}

// "a result of another share than asked is no result: the run runs again here"
#[test]
fn a_result_of_another_share_runs_the_run_again_here() {
  let stand = split(Ways::OtherShare);

  assert_eq!(stand.run_of(TESTS, || stand.told()), (None, 1));
}

// "a job whose command's step was skipped never claims the run"
#[test]
fn a_run_that_skipped_its_command_leaves_the_run_waiting_here() {
  let stand = stand(Ways::Skipped);

  assert_eq!(stand.run(|| stand.told()), (None, 1));
  assert_eq!(stand.hub.removed.load(Ordering::SeqCst), 1);
}

// "whatever a run's results come to, none of its artifacts stays there, and no record of its push here"
#[test]
fn an_ended_run_leaves_no_artifact_however_its_results_are_taken() {
  for ways in [Ways::Ends(0), Ways::OtherShare, Ways::Lacking, Ways::Unrun] {
    let stand = stand(ways);

    stand.run(|| stand.told());

    assert_eq!(stand.hub.removed.load(Ordering::SeqCst), 1);
    assert_eq!(records(&stand), 0);
  }
}

// "a run cancelled here is cleared by the next sweep, one its process still holds is left alone"
#[test]
fn the_sweep_clears_what_an_unheld_push_left_and_leaves_a_held_one() {
  let stand = stand(Ways::Preparing);

  stand.run(|| stand.told());

  assert_eq!((records(&stand), stand.hub.removed.load(Ordering::SeqCst)), (1, 0));
  assert!(stand.runners().sweep().is_empty());
  assert_eq!((records(&stand), stand.hub.removed.load(Ordering::SeqCst)), (0, 1));

  let slug = Slug::of("https://github.com/one/open.git").unwrap();
  let held = Pushed::record(&stand.root, &slug, "abc").unwrap();
  let asked = stand.hub.asked.load(Ordering::SeqCst);

  assert!(stand.runners().sweep().is_empty());
  assert_eq!((records(&stand), stand.hub.asked.load(Ordering::SeqCst)), (1, asked));
  drop(held);
}

// "a run going with no process behind it is cancelled and kept for the next sweep"
#[test]
fn the_sweep_cancels_a_run_still_going_and_keeps_its_record() {
  let stand = stand(Ways::Running);
  let slug = Slug::of("https://github.com/one/open.git").unwrap();

  drop(Pushed::record(&stand.root, &slug, "abc").unwrap());

  assert!(stand.runners().sweep().is_empty());
  assert_eq!((records(&stand), stand.hub.cancelled.load(Ordering::SeqCst)), (1, 1));
}

fn records(stand: &Stand) -> usize {
  std::fs::read_dir(stand.root.join(PUSHED_DIR)).map_or(0, Iterator::count)
}

// "no path of this machine reaches the push: a command naming its checkout stays here"
#[test]
fn a_command_naming_its_checkout_is_never_pushed() {
  let stand = stand(Ways::Ends(0));
  let named = format!("cat {}/Cargo.lock", stand.work.display());
  // Long enough for a run that may go to be pushed and asked about.
  let heard = || stand.told_within(Duration::from_millis(500));

  assert_eq!(stand.run_of(&["sh", "-c", &named], heard), (None, 1));
  assert_eq!((stand.hub.asked.load(Ordering::SeqCst), stand.bench()), (0, String::new()));
}

// A run of an order without this machine: this machine's seat is held, and it is not to run there.
fn off(stand: &Stand, last_resort: LastResort, free: impl FnOnce() + Send) -> (Option<u8>, usize) {
  stand.run_over(&stand.placed(vec![Ordered::Runners], last_resort), WORDS, free)
}

#[test]
fn an_order_without_this_machine_sends_to_the_runners() {
  let stand = stand(Ways::Ends(5));

  assert_eq!(off(&stand, LastResort::Wait, || stand.told()), (Some(5), 0));
}

#[test]
fn with_this_machine_the_last_resort_resting_runners_leave_it_the_run() {
  let stand = stand(Ways::Ends(5));

  rest(&stand.root, &writing_hook(&stand.root), None, "a test", Duration::from_secs(600));

  assert_eq!(off(&stand, LastResort::Local, || {}), (None, 1));
}

#[test]
fn a_waiting_run_goes_to_the_runners_once_their_rest_ends() {
  let stand = stand(Ways::Ends(5));

  rest(&stand.root, &writing_hook(&stand.root), None, "a test", Duration::from_millis(500));

  assert_eq!(off(&stand, LastResort::Wait, || stand.told()), (Some(5), 0));
}

#[test]
fn a_waiting_run_the_runners_lose_once_ends_not_run() {
  let stand = stand(Ways::Resultless);

  assert_eq!(off(&stand, LastResort::Wait, || stand.told()), (Some(NOT_RUN_EXIT_CODE), 0));
}

// The stand's runners beside one machine that answers full until `go` stands.
pub(super) fn beside_a_full_machine(stand: &Stand, go: &Path) -> PlacedMachines {
  let mut machine = machine(&stand.root, 0, Far::Takes);
  // The far side reads the checkout's repository where this side does.
  let case = format!(
    "*'status --fill'*) [ -e '{}' ] || {{ echo '3 3'; exit 0; }} ;; \
     *'status --free'*) [ -e '{}' ] || exit 1 ;; \
     *) export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0='url.{}.insteadOf' \
     GIT_CONFIG_VALUE_0=https://github.com/one/open.git ;;",
    go.display(),
    go.display(),
    stand.remote.display()
  );

  machine.settings.ssh = vec![far_ssh(&stand.root, "ssh-full", &case)];

  let mut placement = stand.placed(vec![Ordered::Placed(0), Ordered::Runners], LastResort::Wait);

  placement.machines = vec![machine];
  placement
}

#[test]
fn with_the_machine_full_a_run_goes_once_to_the_runners() {
  let stand = stand(Ways::Ends(5));
  let go = stand.root.join("go");
  let placement = beside_a_full_machine(&stand, &go);

  assert_eq!(stand.run_over(&placement, WORDS, || stand.told()), (Some(5), 0));
  assert_eq!(went(&stand), [Some(LANES.placed.runners.clone())]);
}

#[test]
fn a_machine_that_frees_while_the_runners_prepare_takes_the_run_once() {
  let stand = stand(Ways::Preparing);
  let go = stand.root.join("go");
  let placement = beside_a_full_machine(&stand, &go);
  let frees = || {
    stand.told();
    std::fs::write(&go, "").unwrap();
  };

  assert_eq!(stand.run_over(&placement, WORDS, frees), (Some(0), 0));
  assert_eq!(went(&stand), [Some("machine-2".to_owned())]);
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
}

pub(super) fn went(stand: &Stand) -> Vec<Option<String>> {
  read_turn_times(&stand.root.join("times")).into_iter().map(|one| one.machine).collect()
}

#[test]
fn a_waiting_run_looks_at_the_runners_again_after_a_rest_its_own_run_there_began() {
  let stand = stand(Ways::Broken);
  let go = stand.root.join("go");
  let placement = beside_a_full_machine(&stand, &go);
  let mut env = data_env(&stand.root);

  env.insert(
    "BMO_TESTBED_LOCK".to_owned(),
    stand.root.join("testbed.lock").to_string_lossy().into_owned(),
  );

  let frees = || {
    let resting = || {
      let waiting = read_lane(&env, Lane::Wide).waiting;

      waiting
        .iter()
        .flat_map(|entry| &entry.places)
        .any(|at| matches!(at.why, PlaceReason::Resting { .. }))
    };

    until("the runners resting", resting, Duration::from_secs(60));
    std::fs::write(&go, "").unwrap();
  };

  assert_eq!(stand.run_over(&placement, WORDS, frees), (Some(0), 0));
  assert_eq!(went(&stand), [Some("machine-2".to_owned())]);
}

// What the sender tells of one command sent over the checkout's commit, a step to a word.
fn told_of(stand: &Stand, runners: &RunnerPlacement) -> Vec<&'static str> {
  let tree = trees(&stand.work, &stand.root).unwrap().remove(0);
  let ask = CommitAsk {
    checkout: stand.work.clone(),
    placed: vec![(tree, git(&stand.work, &["rev-parse", "HEAD"]))],
    since: None,
    programs: Vec::new(),
    mean: None,
    whole: vec![WORDS.iter().map(|word| (*word).to_owned()).collect()],
    split: None,
  };
  let steps = RefCell::new(Vec::new());
  let came = runners.run_commits(&ask, &Race::default(), &|| false, &|step| {
    if matches!(step, RunnersStep::Stands(..)) {
      return;
    }

    steps.borrow_mut().push(match step {
      RunnersStep::Trying => "trying",
      RunnersStep::Sent(_) => "sent",
      RunnersStep::Stands(..) => unreachable!(),
      RunnersStep::Passed(PlaceReason::Resting { .. }) => "resting",
      RunnersStep::Passed(_) => "passed",
    });
  });

  assert!(came.is_none());
  steps.into_inner()
}

#[test]
fn the_sender_passes_a_resting_run_on_without_trying_it() {
  let stand = stand(Ways::Ends(0));
  let runners = stand.runners();

  rest(&stand.root, &runners.hook, None, "full up", Duration::from_secs(600));

  assert_eq!(told_of(&stand, &runners), ["resting"]);
  assert_eq!(stand.hub.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn a_run_sent_there_that_never_reaches_its_command_is_passed_on() {
  let stand = stand(Ways::Preparing);
  let runners = RunnerPlacement {
    start_limit: Duration::from_millis(200),
    ..stand.runners()
  };

  assert_eq!(told_of(&stand, &runners), ["trying", "sent", "passed"]);
}

// The runners ahead of this machine, whose seat is free by the time the run could stand here.
fn ahead(stand: &Stand, runners: RunnerPlacement, words: &[&str]) -> (Option<u8>, usize) {
  let mut placement = stand.placed(vec![Ordered::Runners, Ordered::Here], LastResort::Local);

  placement.runners = Some(runners);
  stand.run_over(&placement, words, || {})
}

fn said(stand: &Stand) -> Vec<String> {
  stand.said.lock().unwrap().clone()
}

fn not_sent(why: &str) -> String {
  fill_marks(&RUNNERS.words.held, &[("why", why)])
}

#[test]
fn runners_ahead_of_a_free_machine_take_the_run_though_they_are_slow_to_start_it() {
  // Ten looks take longer than the head start a run sent first is given.
  let stand = stand(Ways::Late(10));

  assert_eq!(ahead(&stand, stand.runners(), WORDS), (Some(0), 0));
  assert_eq!(went(&stand), [Some(LANES.placed.runners.clone())]);
  assert_eq!(said(&stand), Vec::<String>::new());
}

#[test]
fn runners_ahead_with_every_seat_taken_pass_the_run_on_at_once() {
  let stand = stand(Ways::Ends(5));
  let held = Seats::take(&stand.root, 4, 4).unwrap();

  assert_eq!(ahead(&stand, stand.runners(), WORDS), (None, 1));
  assert_eq!(stand.hub.asked.load(Ordering::SeqCst), 0);
  assert_eq!(said(&stand), [not_sent(&LANES.placed.why_full)]);
  drop(held);
}

// Long enough for a first look at the run's jobs to come before it on a loaded machine.
const LEAD: Duration = Duration::from_secs(1);

fn led_by(stand: &Stand, preparing: Duration) -> RunnerPlacement {
  RunnerPlacement {
    lead: LEAD,
    preparing,
    ..stand.runners()
  }
}

fn late_line(words: &str, job: &str, seconds: &str) -> String {
  let jobs = format!("{job} (packages)");

  fill_marks(words, &[("jobs", &jobs), ("seconds", seconds)])
}

#[test]
fn a_run_with_no_job_at_its_command_at_the_lead_goes_on_and_is_called_off_there() {
  let stand = stand(Ways::Preparing);

  assert_eq!(ahead(&stand, led_by(&stand, Duration::from_secs(60)), WORDS), (None, 1));
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
  assert_eq!(said(&stand), [late_line(&RUNNERS.words.preparing_over, "bench 0", "1")]);
}

#[test]
fn one_job_late_past_the_lead_is_waited_for_and_the_runners_run_it() {
  let stand = split(Ways::OneSlow);
  let waiting = late_line(&RUNNERS.words.preparing_waited, "bench 1", "60");
  let ran = std::thread::scope(|scope| {
    scope.spawn(|| stand.ready_once_said(&waiting));
    ahead(&stand, led_by(&stand, Duration::from_secs(60)), TESTS)
  });

  assert_eq!(ran, (Some(0), 0));
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 0);
  assert_eq!(said(&stand), std::slice::from_ref(&waiting));
}

#[test]
fn one_job_late_past_the_longer_wait_runs_once_here() {
  let stand = split(Ways::OneSlow);

  assert_eq!(ahead(&stand, led_by(&stand, LEAD * 2), TESTS), (None, 1));
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
  assert_eq!(
    said(&stand),
    [
      late_line(&RUNNERS.words.preparing_waited, "bench 1", "2"),
      late_line(&RUNNERS.words.preparing_over, "bench 1", "2"),
    ]
  );
}

#[test]
fn a_job_no_runner_took_passes_the_run_on_at_the_lead() {
  let stand = split(Ways::OneUnstarted);
  let values = [("unstarted", "1"), ("total", "2"), ("seconds", "1")];

  assert_eq!(ahead(&stand, led_by(&stand, Duration::from_secs(60)), TESTS), (None, 1));
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
  assert_eq!(said(&stand), [fill_marks(&RUNNERS.words.lead_over, &values)]);
}

#[test]
fn a_job_failed_before_its_command_passes_the_run_on_at_once_and_rests_the_repository() {
  let stand = split(Ways::OneFailed);
  let early = [("why", RUNNERS.words.failed_early.as_str()), ("job", "bench 1")];

  // The stand's lead is a minute, which this run does not wait out.
  assert_eq!(ahead(&stand, stand.runners(), TESTS), (None, 1));
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
  assert_eq!(said(&stand), [not_sent(&fill_marks(&RUNNERS.words.early_job, &early))]);

  let rests = resting(&stand.root);

  assert_eq!(rests.len(), 1);
  assert_eq!(rests[0].repository.as_deref(), Some("one/open"));
  assert!(rests[0].why.contains("step packages of job bench 1"), "{}", rests[0].why);
}

#[test]
fn a_run_with_one_job_late_past_the_start_limit_rests_no_runner() {
  let stand = split(Ways::OneSlow);
  let placement = hasty(&stand, vec![Ordered::Here, Ordered::Runners], LastResort::Local);
  assert_eq!(stand.run_over(&placement, TESTS, || called_off(&stand)), (None, 1));
  assert!(resting(&stand.root).is_empty());
}

#[test]
fn a_change_holding_a_secret_shape_is_not_pushed_and_says_why_once_before_going_on() {
  let stand = stand(Ways::Ends(0));

  std::fs::write(stand.work.join("key"), format!("token = \"ghp_{}\"\n", "a1B2".repeat(9))).unwrap();

  assert_eq!(ahead(&stand, stand.runners(), WORDS), (None, 1));
  assert_eq!(stand.bench(), "");

  let said = said(&stand);

  assert_eq!(said.len(), 1, "{said:?}");
  assert!(said[0].starts_with(&not_sent("key")), "{said:?}");
}

#[test]
fn a_resting_or_a_json_run_says_why_and_goes_on() {
  let resting = stand(Ways::Ends(5));

  rest(&resting.root, &writing_hook(&resting.root), None, "a test", Duration::from_secs(600));

  assert_eq!(ahead(&resting, resting.runners(), WORDS), (None, 1));
  assert_eq!(said(&resting), [fill_marks(&RUNNERS.words.off, &[("why", "a test")])]);

  let json = stand(Ways::Ends(5));

  assert_eq!(ahead(&json, json.runners(), &[BINARY, "check", "--json"]), (None, 1));
  assert_eq!(said(&json), [not_sent(&RUNNERS.words.one_stream)]);
  assert_eq!(json.hub.asked.load(Ordering::SeqCst), 0);
}

#[test]
fn a_run_that_rests_the_runners_says_what_rested_them() {
  let stand = stand(Ways::Refusing);

  assert_eq!(ahead(&stand, stand.runners(), WORDS), (None, 1));

  let said = said(&stand);

  assert_eq!(said.len(), 1, "{said:?}");
  assert!(said[0].starts_with(&fill_marks(&RUNNERS.words.off, &[("why", "")])), "{said:?}");
  assert!(said[0].contains("403"), "{said:?}");
}

// The stand's placement, its runners giving a run up a second after sending it.
fn hasty(stand: &Stand, order: Vec<Ordered>, last_resort: LastResort) -> PlacedMachines {
  let mut placement = stand.placed(order, last_resort);

  placement.runners = Some(RunnerPlacement {
    start_limit: Duration::from_secs(1),
    ..stand.runners()
  });
  placement
}

fn called_off(stand: &Stand) {
  let cancelled = || stand.hub.cancelled.load(Ordering::SeqCst) == 1;

  until("the late run is called off", cancelled, Duration::from_secs(60));
}

#[test]
fn a_late_run_beside_one_that_started_goes_on_alone_and_rests_nothing() {
  let stand = stand(Ways::Preparing);
  let placement = hasty(&stand, vec![Ordered::Here, Ordered::Runners], LastResort::Local);
  let free = || {
    stand.told();
    note_start(&stand.root);
    called_off(&stand);
  };

  assert_eq!(stand.run_over(&placement, WORDS, free), (None, 1));
  assert!(resting(&stand.root).is_empty());
}

#[test]
fn a_late_run_with_none_started_beside_it_rests_the_runners_briefly() {
  let stand = stand(Ways::Preparing);
  let placement = hasty(&stand, vec![Ordered::Here, Ordered::Runners], LastResort::Local);
  let free = || {
    stand.told();
    until("the runners rest", || !resting(&stand.root).is_empty(), Duration::from_secs(60));
  };

  assert_eq!(stand.run_over(&placement, WORDS, free), (None, 1));

  let rests = resting(&stand.root);

  assert_eq!((rests.len(), rests[0].repository.as_deref()), (1, None));
  assert!(rests[0].until <= now_ms() + 60_000);
}

#[test]
fn a_run_that_reached_its_command_is_kept_as_a_start() {
  let stand = stand(Ways::Ends(0));
  let before = now_ms();

  assert_eq!(stand.run(|| stand.told()), (Some(0), 0));
  assert!(!rest_late(&stand.root, &stand.runners().hook, before, "late"));
}

#[test]
fn a_waiting_run_late_beside_one_that_started_is_sent_again() {
  let stand = stand(Ways::LateOnce);
  let placement = hasty(&stand, vec![Ordered::Runners], LastResort::Wait);
  let free = || {
    stand.told();
    note_start(&stand.root);
    called_off(&stand);
  };

  assert_eq!(stand.run_over(&placement, WORDS, free), (Some(0), 0));
  assert!(resting(&stand.root).is_empty());
  assert_eq!(stand.hub.cancelled.load(Ordering::SeqCst), 1);
}

#[test]
fn a_start_ends_a_waiting_run_s_wait_for_the_rest_of_a_late_one() {
  let stand = stand(Ways::Ends(5));
  let hook = writing_hook(&stand.root);

  // Ten minutes, longer than the stand waits to be asked about a run.
  for _ in 0..5 {
    let _ = std::fs::remove_dir_all(stand.root.join(REST_DIR));
    assert!(rest_late(&stand.root, &hook, now_ms() + 1000, "late"));
  }

  let mut env = data_env(&stand.root);

  env.insert(
    "BMO_TESTBED_LOCK".to_owned(),
    stand.root.join("testbed.lock").to_string_lossy().into_owned(),
  );

  let free = || {
    let resting = || {
      let waiting = read_lane(&env, Lane::Wide).waiting;

      waiting
        .iter()
        .flat_map(|entry| &entry.places)
        .any(|at| matches!(at.why, PlaceReason::Resting { .. }))
    };

    until("the run waits out the rest", resting, Duration::from_secs(60));
    note_start(&stand.root);
    stand.told();
  };

  assert_eq!(off(&stand, LastResort::Wait, free), (Some(5), 0));
}
