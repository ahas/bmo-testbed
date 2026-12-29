//! The change check over several checkouts (docs/checks.md, 「The change check over several checkouts」):
//! every checkout's steps that read the tree run before any checkout runs a step of its own, those run
//! checkout by checkout as far as the wide lane has seats, and a failing step ends the whole set, what is under
//! way included, each checkout kept in the record as far as its own run reached.

use crate::stand::PATIENCE;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::process::process_alive;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, SEATS_VARIABLE};
use bmo_testbed_core::witness::{LongSeen, RunBegun, RunEnded, RunVerdict, RunWitness, StepSeen};
use bmo_testbed_suite::check::{CheckAsk, SetChecked, SetMember, SetStops, Step, plan, run_set, run_step};
use bmo_testbed_suite::static_check::TimedRun;

fn run_git(at: &Path, args: &[&str]) -> String {
  let done = Command::new("git")
    .args(args)
    .current_dir(at)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_SYSTEM", "/dev/null")
    .env("GIT_AUTHOR_NAME", "Test")
    .env("GIT_AUTHOR_EMAIL", "test@example.com")
    .env("GIT_COMMITTER_NAME", "Test")
    .env("GIT_COMMITTER_EMAIL", "test@example.com")
    .stdin(Stdio::null())
    .output()
    .expect("git runs");

  assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
  String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

// A checkout of `name` on its main branch with the declaration given, holding one new file its change reads.
fn checkout(dir: &Path, name: &str, declaration: &str) -> Repository {
  std::fs::create_dir_all(dir).unwrap();
  std::fs::write(dir.join("testbed.toml"), format!("testbed = 0\nname = \"{name}\"\n{declaration}"))
    .unwrap();
  run_git(dir, &["init", "-q", "-b", "main"]);
  run_git(dir, &["add", "-A"]);
  run_git(dir, &["commit", "-qm", "base"]);
  std::fs::write(dir.join("page.md"), "a page\n").unwrap();

  let repo = Repository::read(dir).unwrap();
  let planned = plan(
    &repo,
    &CheckAsk {
      since: Some(run_git(dir, &["rev-parse", "HEAD"])),
      files: vec![],
    },
  )
  .expect("the change reads");

  assert!(
    !planned.steps.is_empty(),
    "{name}: its plan holds no step: {:?}",
    planned.steps.iter().map(|step| step.name.clone()).collect::<Vec<_>>()
  );
  repo
}

// A checkout with a Rust workspace whose one crate its change reaches, and one declared step of its own.
fn cargo_checkout(dir: &Path) -> Repository {
  std::fs::create_dir_all(dir.join("src")).unwrap();
  std::fs::write(
    dir.join("Cargo.toml"),
    "[package]\nname = \"one\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
  )
  .unwrap();
  std::fs::write(dir.join("src/lib.rs"), "//! A package.\n").unwrap();

  let repo = checkout(dir, "one", "[[check.step]]\nid = \"beside\"\ncommand = \"x\"\n");

  std::fs::write(dir.join("src/lib.rs"), "//! A changed package.\n").unwrap();
  repo
}

// The set of the checkouts given, each planned since its own `HEAD` and logging beside it.
fn members(data: &Path, repos: &[Repository]) -> Vec<SetMember> {
  repos
    .iter()
    .map(|repo| {
      let plan = plan(
        repo,
        &CheckAsk {
          since: Some(run_git(&repo.root, &["rev-parse", "HEAD"])),
          files: vec![],
        },
      )
      .expect("the change reads");

      SetMember {
        command: format!("check --checkout {}", repo.root.display()),
        log: data.join(format!("own-{}.log", repo.name())),
        plan,
        repo: repo.clone(),
      }
    })
    .collect()
}

fn ran(code: i32, output: &str) -> TimedRun {
  TimedRun {
    code,
    signal: None,
    output: output.to_owned(),
    waited_seconds: 0.0,
    ran_seconds: 0.0,
    stopped: false,
    machine: None,
  }
}

fn seats(count: usize) -> Env {
  let mut env = Env::new();

  env.insert(SEATS_VARIABLE.to_owned(), count.to_string());
  env
}

// Every checkout's run in the record: its repository's name, and where it came to.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<(String, String)>>>);

impl Kept {
  fn of(&self, repository: &str) -> Vec<String> {
    self
      .0
      .lock()
      .unwrap()
      .iter()
      .filter(|(kept, _)| kept == repository)
      .map(|(_, said)| said.clone())
      .collect()
  }
}

// One checkout's run, kept under the name its set knows it by.
struct KeptOf {
  kept: Kept,
  name: String,
}

impl RunWitness for KeptOf {
  fn began(&self, _: &RunBegun<'_>) -> Option<i64> {
    self.kept.0.lock().unwrap().push((self.name.clone(), "began".to_owned()));
    Some(1)
  }

  fn ended(&self, _: i64, end: &RunEnded) {
    let verdict = match end.verdict {
      RunVerdict::Passed => "passed",
      RunVerdict::Failed => "failed",
      RunVerdict::NotRun => "not-run",
    };
    self.kept.0.lock().unwrap().push((self.name.clone(), verdict.to_owned()));
  }
}

// Who asked what of the injected run: the checkout's name, the step's name, and whether it runs the tree.
type Asked = (String, String, bool);

struct AskedFor {
  named: Vec<(PathBuf, String)>,
  asked: Arc<Mutex<Vec<Asked>>>,
}

impl AskedFor {
  fn of(&self, root: &Path) -> String {
    self
      .named
      .iter()
      .find(|(known, _)| known == root)
      .map(|(_, name)| name.clone())
      .unwrap_or_default()
  }
}

fn names_of(set: &[SetMember]) -> Vec<(PathBuf, String)> {
  set.iter().map(|member| (member.repo.root.clone(), member.repo.name())).collect()
}

// "the steps that read the tree come first, over every checkout", and they run "as many checkouts at once as
// the wide lane has seats": every heavy step waits until a second one stands beside it, so a set run one
// checkout at a time answers nothing on the join.
#[test]
fn every_checkouts_reading_steps_run_first_and_the_checkouts_run_their_own_steps_at_once() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let declared = "[check]\nquick = [\"layout\"]\n\n[[check.step]]\nid = \"own-step\"\ncommand = \"x\"\n";
  let alpha = checkout(&dir.path().join("alpha"), "alpha", declared);
  let beta = checkout(&dir.path().join("beta"), "beta", declared);
  let set = members(&data, &[alpha, beta]);
  let named = names_of(&set);
  let asked = Arc::new(Mutex::new(Vec::<Asked>::new()));
  let for_whom = AskedFor {
    named: named.clone(),
    asked: asked.clone(),
  };
  let together = Arc::new((Mutex::new(0_usize), Condvar::new()));
  let joined = Arc::new(AtomicUsize::new(0));
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let checked = run_set(
    &set,
    &data.join("set.log"),
    &seats(2),
    &SetStops::default(),
    &|root, step, _| {
      let name = for_whom.of(root);

      for_whom.asked.lock().unwrap().push((name.clone(), step.name.clone(), step.step.heavy));

      if !step.step.heavy {
        return ran(0, "read\n");
      }

      let (standing, arrived) = &*together;
      let mut how_many = standing.lock().unwrap();
      let waiting = Instant::now();

      *how_many += 1;

      if *how_many >= 2 {
        joined.fetch_add(1, Ordering::Relaxed);
      }

      while *how_many < 2 && waiting.elapsed() < PATIENCE {
        let (again, _) = arrived.wait_timeout(how_many, Duration::from_millis(200)).unwrap();

        how_many = again;
      }

      drop(how_many);
      arrived.notify_all();
      ran(0, "own\n")
    },
    &|repo| {
      Box::new(KeptOf {
        kept: kept.clone(),
        name: named
          .iter()
          .find(|(known, _)| *known == repo.root)
          .map(|(_, name)| name.clone())
          .unwrap(),
      })
    },
    &mut |line| said.push(line.to_owned()),
  );

  assert_eq!(checked.code, 0, "{said:?}");

  let asked = asked.lock().unwrap();
  let first_heavy = asked.iter().position(|(_, _, heavy)| *heavy).expect("a step ran the tree");

  // Both checkouts read the tree, and only then does either run a step of its own.
  assert_eq!(first_heavy, 2, "{asked:?}");
  assert!(asked[..2].iter().all(|(_, _, heavy)| !*heavy), "{asked:?}");
  assert_eq!(joined.load(Ordering::Relaxed), 1, "no two checkouts ran a step at once: {asked:?}");
  assert!(said.iter().any(|line| line.starts_with("log: ")), "{said:?}");
  assert_eq!(kept.of("alpha"), ["began".to_owned(), "passed".to_owned()], "{said:?}");
  assert_eq!(kept.of("beta"), ["began".to_owned(), "passed".to_owned()], "{said:?}");
}

// "a failing step stops the set" and "a checkout begun but stopped short of the steps that run the tree ends
// not run": with one seat the failing checkout goes first, and the other never starts.
#[test]
fn a_failing_step_stops_the_checkouts_not_yet_under_way_and_ends_them_not_run() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let declared = "[[check.step]]\nid = \"own-step\"\ncommand = \"x\"\n";
  let failing = checkout(&dir.path().join("failing"), "failing", declared);
  let standing = checkout(&dir.path().join("standing"), "standing", declared);
  let set = members(&data, &[failing, standing]);
  let named = names_of(&set);
  let asked = Arc::new(Mutex::new(Vec::<Asked>::new()));
  let for_whom = AskedFor {
    named: named.clone(),
    asked: asked.clone(),
  };
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let checked = run_set(
    &set,
    &data.join("set.log"),
    &seats(1),
    &SetStops::default(),
    &|root, step, _| {
      let name = for_whom.of(root);

      for_whom.asked.lock().unwrap().push((name.clone(), step.name.clone(), step.step.heavy));
      ran(if name == "failing" { 3 } else { 0 }, "ran\n")
    },
    &|repo| {
      Box::new(KeptOf {
        kept: kept.clone(),
        name: named
          .iter()
          .find(|(known, _)| *known == repo.root)
          .map(|(_, name)| name.clone())
          .unwrap(),
      })
    },
    &mut |line| said.push(line.to_owned()),
  );

  assert_eq!(checked.code, 1, "{said:?}");
  assert_eq!(
    asked.lock().unwrap().as_slice(),
    &[("failing".to_owned(), "own-step".to_owned(), true)],
    "a stopped set ran another checkout's step"
  );
  assert!(said.iter().any(|line| line == "check FAILED: failing: own-step"), "{said:?}");
  assert!(!said.iter().any(|line| line.starts_with("standing: FAILED")), "{said:?}");
  assert_eq!(kept.of("failing"), ["began".to_owned(), "failed".to_owned()], "{said:?}");
  assert_eq!(kept.of("standing"), ["began".to_owned(), "not-run".to_owned()], "{said:?}");

  // Each checkout begun wrote its own log, and the set's log holds both.
  let set_log = std::fs::read_to_string(data.join("set.log")).expect("the set's log");

  assert!(set_log.contains("==== failing ("), "{set_log}");
  assert!(set_log.contains("==== standing ("), "{set_log}");
}

// A checkout whose plan runs the tree nowhere ends with its reading alone, and the set's lines come in the
// order its checkouts were given.
#[test]
fn a_checkout_that_only_reads_the_tree_ends_where_its_reading_ends() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let reading = checkout(&dir.path().join("reading"), "reading", "[check]\nquick = [\"layout\"]\n");
  let building = checkout(
    &dir.path().join("building"),
    "building",
    "[check]\nquick = [\"layout\"]\n\n[[check.step]]\nid = \"own-step\"\ncommand = \"x\"\n",
  );
  let set = members(&data, &[reading, building]);
  let named = names_of(&set);
  let asked = Arc::new(Mutex::new(Vec::<Asked>::new()));
  let for_whom = AskedFor {
    named: named.clone(),
    asked: asked.clone(),
  };
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let checked = run_set(
    &set,
    &data.join("set.log"),
    &seats(3),
    &SetStops::default(),
    &|root, step, _| {
      for_whom
        .asked
        .lock()
        .unwrap()
        .push((for_whom.of(root), step.name.clone(), step.step.heavy));
      ran(0, "")
    },
    &|repo| {
      Box::new(KeptOf {
        kept: kept.clone(),
        name: named
          .iter()
          .find(|(known, _)| *known == repo.root)
          .map(|(_, name)| name.clone())
          .unwrap(),
      })
    },
    &mut |line| said.push(line.to_owned()),
  );

  assert_eq!(checked.code, 0, "{said:?}");
  assert_eq!(
    asked
      .lock()
      .unwrap()
      .iter()
      .map(|(name, step, _)| (name.as_str(), step.as_str()))
      .collect::<Vec<_>>(),
    vec![("reading", "quick checks"), ("building", "quick checks"), ("building", "own-step")]
  );
  assert_eq!(kept.of("reading"), ["began".to_owned(), "passed".to_owned()], "{said:?}");
  assert_eq!(kept.of("building"), ["began".to_owned(), "passed".to_owned()], "{said:?}");
  assert!(!said.iter().any(|line| line.contains("check FAILED")), "{said:?}");
  assert_eq!(said.last().map(|line| line.starts_with("log: ")), Some(true), "{said:?}");
}

// The set run with `run`, its record kept in `kept`, its lines into `said`.
fn checked_with(
  data: &Path,
  set: &[SetMember],
  stops: &SetStops,
  run: &(dyn Fn(&Path, &Step, &Stop) -> TimedRun + Sync),
  kept: &Kept,
  said: &mut Vec<String>,
) -> SetChecked {
  let named = names_of(set);

  run_set(
    set,
    &data.join("set.log"),
    &seats(2),
    stops,
    run,
    &|repo| {
      Box::new(KeptOf {
        kept: kept.clone(),
        name: named
          .iter()
          .find(|(known, _)| *known == repo.root)
          .map(|(_, name)| name.clone())
          .unwrap(),
      })
    },
    &mut |line| said.push(line.to_owned()),
  )
}

// "a failing step of a set ends every step under way": the other checkout's long step, with what it started,
// is ended long before its own end, its checkout ends not run, and only the failing repository is named.
#[test]
fn a_failing_step_ends_the_other_checkouts_step_under_way_and_ends_it_not_run() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let waits = "n=0; while [ ! -s ../started ] && [ $n -lt 4800 ]; do sleep 0.05; n=$((n+1)); done; exit 3";
  let long = "sleep 600 & echo $! > ../started; wait";
  let failing = checkout(
    &dir.path().join("failing"),
    "failing",
    &format!("[[check.step]]\nid = \"breaks\"\ncommand = \"{waits}\"\n"),
  );
  let standing = checkout(
    &dir.path().join("standing"),
    "standing",
    &format!("[[check.step]]\nid = \"long\"\ncommand = \"{long}\"\n"),
  );
  let set = members(&data, &[failing, standing]);
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let checked = checked_with(&data, &set, &SetStops::default(), &run_step, &kept, &mut said);
  let left: i64 = std::fs::read_to_string(dir.path().join("started")).unwrap().trim().parse().unwrap();

  assert!(!process_alive(left), "the long step's process still stands");
  assert_eq!(checked.code, 1, "{said:?}");
  assert_eq!(kept.of("failing"), ["began".to_owned(), "failed".to_owned()], "{said:?}");
  assert_eq!(kept.of("standing"), ["began".to_owned(), "not-run".to_owned()], "{said:?}");

  let failed: Vec<&String> = said.iter().filter(|line| line.starts_with("check FAILED:")).collect();

  assert_eq!(failed, ["check FAILED: failing: breaks"], "{said:?}");
}

// A set stopped by another watcher of its stop has not passed, though nothing of its own failed.
#[test]
fn a_set_stopped_from_outside_ends_not_run() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let declared = "[[check.step]]\nid = \"own-step\"\ncommand = \"x\"\n";
  let one = checkout(&dir.path().join("one"), "one", declared);
  let set = members(&data, &[one]);
  let stops = SetStops::default();
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();

  stops.set.raise();

  let checked = checked_with(&data, &set, &stops, &|_, _, _| ran(0, ""), &kept, &mut said);

  assert_eq!(checked.code, NOT_RUN_EXIT_CODE, "{said:?}");
}

// A set of one checkout runs every step of the tree past a failing one, as the check of one checkout does.
#[test]
fn a_set_of_one_checkout_runs_every_step_past_a_failing_one() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let declared =
    "[[check.step]]\nid = \"first\"\ncommand = \"x\"\n\n[[check.step]]\nid = \"second\"\ncommand = \"x\"\n";
  let one = checkout(&dir.path().join("one"), "one", declared);
  let set = members(&data, &[one]);
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let stops = SetStops::default();
  let checked = checked_with(&data, &set, &stops, &|_, _, _| ran(3, ""), &kept, &mut said);

  assert!(said.iter().any(|line| line == "check FAILED: one: first, second"), "{said:?}");
  assert_eq!(checked.code, 1, "{said:?}");
  assert!(stops.failed.raised() && !stops.set.raised());
}

// A step that reads the tree failing keeps every step that runs it from starting, in a set of one as well.
#[test]
fn a_failing_reading_step_starts_no_step_of_the_tree() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let declared = "[[check.step]]\nid = \"heavy\"\ncommand = \"x\"\n\n[[check.step]]\nid = \"reading\"\ncommand = \"x\"\nreads_only = true\n";
  let set = members(&data, &[checkout(&dir.path().join("one"), "one", declared)]);
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let run = |_: &Path, step: &Step, _: &Stop| {
    assert_eq!(step.name, "reading");
    ran(3, "")
  };
  let checked = checked_with(&data, &set, &SetStops::default(), &run, &kept, &mut said);

  assert!(said.iter().any(|line| line == "check FAILED: one: reading"), "{said:?}");
  assert_eq!(checked.code, 1, "{said:?}");
  assert_eq!(kept.of("one"), ["began", "failed"]);
}

// A test step that passes on its second run has not failed, so whoever watches for a failure is not told.
#[test]
fn a_test_step_that_passes_once_more_raises_no_failure() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let set = members(&data, &[cargo_checkout(&dir.path().join("one"))]);
  let failed_once = "test saves ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\nerror: test failed, to rerun pass `-p one --lib`\nerror: 1 target failed:\n";
  let passed =
    "test saves ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n";
  let runs = AtomicUsize::new(0);
  let run = |_: &Path, step: &Step, _: &Stop| {
    if step.name != "cargo test" {
      return ran(0, "");
    }

    match runs.fetch_add(1, Ordering::SeqCst) {
      0 => ran(101, failed_once),
      _ => ran(0, passed),
    }
  };
  let stops = SetStops::default();
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let checked = checked_with(&data, &set, &stops, &run, &kept, &mut said);

  assert_eq!((checked.code, runs.load(Ordering::SeqCst)), (0, 2), "{said:?}");
  assert!(!stops.failed.raised());
}

// The workspace's lints and crates' tests run beside a checkout's other steps: each side's step waits until the
// other's stands, so one run after the other answers nothing on the wait.
#[test]
fn a_checkout_s_cargo_steps_run_beside_its_other_steps_and_each_is_logged_whole() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let set = members(&data, &[cargo_checkout(&dir.path().join("one"))]);
  let asked: Arc<(Mutex<Vec<bool>>, Condvar)> = Arc::default();
  let run = {
    let asked = asked.clone();

    move |_: &Path, step: &Step, _: &Stop| {
      if step.step.heavy && step.step.left_out.is_none() {
        let cargo = step.name.starts_with("cargo ");
        let (seen, came) = &*asked;
        let mut seen = seen.lock().unwrap();

        seen.push(cargo);
        came.notify_all();

        let (_seen, waited) =
          came.wait_timeout_while(seen, PATIENCE, |seen| !seen.contains(&!cargo)).unwrap();

        if waited.timed_out() {
          return ran(3, "ran alone");
        }
      }

      ran(0, &format!("output of {}", step.name))
    }
  };
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let checked = checked_with(&data, &set, &SetStops::default(), &run, &kept, &mut said);
  let log = std::fs::read_to_string(data.join("set.log")).unwrap();

  assert_eq!(checked.code, 0, "{said:?}");

  for step in &set[0].plan.steps {
    if step.step.left_out.is_none() {
      assert!(log.contains(&format!("output of {}", step.name)), "{}: {log}", step.name);
    }
  }
}

// A step running once more beside another holds nothing the other's lines wait for.
#[test]
fn a_step_s_second_run_lets_the_step_beside_it_be_said() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let set = members(&data, &[cargo_checkout(&dir.path().join("one"))]);
  let failed_once = "test saves ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\nerror: test failed, to rerun pass `-p one --lib`\nerror: 1 target failed:\n";
  let passed =
    "test saves ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n";
  let log = data.join("own-one.log");
  let second: (Mutex<bool>, Condvar) = Default::default();
  let run = |_: &Path, step: &Step, _: &Stop| {
    let (begun, came) = &second;

    if step.name == "beside" {
      let begun = begun.lock().unwrap();
      let (_begun, waited) =
        came.wait_timeout_while(begun, Duration::from_secs(10), |begun| !*begun).unwrap();

      return ran(if waited.timed_out() { 3 } else { 0 }, "");
    }

    if step.name != "cargo test" {
      return ran(0, "");
    }

    if !step.once_more {
      return ran(101, failed_once);
    }

    *begun.lock().unwrap() = true;
    came.notify_all();

    // The other side's step is written down while this second run still stands.
    let deadline = Instant::now() + Duration::from_secs(10);

    while !std::fs::read_to_string(&log).unwrap().contains("==> beside") {
      if Instant::now() > deadline {
        return ran(3, "the step beside was not written");
      }

      std::thread::sleep(Duration::from_millis(5));
    }

    ran(0, passed)
  };
  let mut said: Vec<String> = Vec::new();
  let checked = checked_with(&data, &set, &SetStops::default(), &run, &Kept::default(), &mut said);

  assert_eq!(checked.code, 0, "{said:?}");
}

// A failure on one side ends what runs on the other, where the set ends at its first failure.
#[test]
fn a_failing_step_ends_the_step_running_beside_it() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let declared = "[[check.step]]\nid = \"own-step\"\ncommand = \"x\"\n";
  let one = cargo_checkout(&dir.path().join("one"));
  let other = checkout(&dir.path().join("other"), "other", declared);
  let set = members(&data, &[one, other]);
  let standing = AtomicUsize::new(0);
  let run = |_: &Path, step: &Step, stop: &Stop| {
    if step.name.starts_with("cargo lint") {
      let until = Instant::now() + PATIENCE;

      // Failing only once the other side's step stands, so there is one under way to end.
      while standing.load(Ordering::SeqCst) == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
      }

      return ran(3, "lint failed");
    }

    if step.name == "beside" {
      standing.store(1, Ordering::SeqCst);

      let until = Instant::now() + PATIENCE;

      while !stop.raised() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
      }

      return TimedRun {
        stopped: stop.raised(),
        ..ran(0, "")
      };
    }

    ran(0, "")
  };
  let kept = Kept::default();
  let mut said: Vec<String> = Vec::new();
  let checked = checked_with(&data, &set, &SetStops::default(), &run, &kept, &mut said);

  assert_eq!(checked.code, 1, "{said:?}");
  assert!(said.iter().any(|line| line.starts_with("one: stopped beside")), "{said:?}");
}

// A step no program is here for stops nothing of the set: every checkout runs to its end.
#[test]
fn a_step_missing_a_program_leaves_the_set_not_run_and_the_other_checkout_runs_to_its_end() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let step = |rest: &str| format!("[[check.step]]\nid = \"own-step\"\ncommand = \"true\"\n{rest}");
  let alpha =
    checkout(&dir.path().join("alpha"), "alpha", &step("programs = [\"sample-absent-program\"]\n"));
  let beta = checkout(&dir.path().join("beta"), "beta", &step(""));
  let set = members(&data, &[alpha, beta]);
  let kept = Kept::default();
  let mut said = Vec::new();
  let checked = checked_with(
    &data,
    &set,
    &SetStops::default(),
    &|root, step, stop| run_step(root, step, stop),
    &kept,
    &mut said,
  );

  assert_eq!(checked.code, NOT_RUN_EXIT_CODE);
  assert_eq!(kept.of("alpha"), ["began", "not-run"]);
  assert_eq!(kept.of("beta"), ["began", "passed"]);
  assert!(
    checked.lines.contains(&"check not run: alpha: own-step".to_owned()),
    "{:?}",
    checked.lines
  );
}

// The steps of the run as its witness last heard them.
#[derive(Clone, Default)]
struct Steps(Arc<Mutex<Vec<StepSeen>>>);

impl RunWitness for Steps {
  fn began(&self, _: &RunBegun<'_>) -> Option<i64> {
    Some(1)
  }

  fn ended(&self, _: i64, _: &RunEnded) {}

  fn progressed(&self, _: i64, steps: &[StepSeen], _: &[LongSeen]) {
    *self.0.lock().unwrap() = steps.to_vec();
  }
}

// A step stands open with its witness while it runs, and ends there too where the set's stop ended it.
#[test]
fn a_step_is_told_as_it_opens_and_as_it_ends_a_stopped_one_too() {
  let dir = tempfile::tempdir().unwrap();
  let data = dir.path().join("data");

  std::fs::create_dir_all(&data).unwrap();

  let declared = "[[check.step]]\nid = \"own-step\"\ncommand = \"x\"\n";
  let set = members(&data, &[checkout(&dir.path().join("alpha"), "alpha", declared)]);
  let steps = Steps::default();
  let open: Mutex<Vec<bool>> = Mutex::default();

  run_set(
    &set,
    &data.join("set.log"),
    &seats(1),
    &SetStops::default(),
    &|_, _, _| {
      open
        .lock()
        .unwrap()
        .push(steps.0.lock().unwrap().iter().any(|step| step.ended_at.is_none()));
      TimedRun {
        stopped: true,
        ..ran(1, "")
      }
    },
    &|_| Box::new(steps.clone()),
    &mut |_| {},
  );

  assert_eq!(*open.lock().unwrap(), [true]);

  let seen = steps.0.lock().unwrap();

  assert_eq!(seen.len(), 1);
  assert_eq!((seen[0].exit_code, seen[0].ended_at.is_some()), (Some(1), true));
}
