//! A set of checkouts placed as one run, laid as here: waiting in a full placed machine, turned away by a loaded
//! one and checked where it was started, and run here where no placed machine is named; and every command there
//! asking the connection to keep answering.

use super::order::{Both, far_apart, holding};
use super::*;
use crate::consumers::{WIDER, changed, machine};
use crate::stand::with_toolchain;

// A close's set is placed in a slot of each repository's close benches, named to the run there from the
// first's, and recorded under the checkouts closing.
#[test]
fn a_close_s_set_is_placed_in_the_close_benches_and_recorded_under_its_checkouts() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("work/alpha");
  let beta = dir.join("work/beta");
  let (ssh, lines) = set_ssh(&dir, "exit 1", 0);

  settle(&dir, &ssh, "stand");
  checkout(&alpha, "testbed = 0\n");
  checkout(&beta, "testbed = 0\n");

  // A slot whose repository stands here no longer, which the run does not wait to have taken away.
  let slots = dir.join(".local/share/bmo/close-bench");

  checkout(&slots.join("gone/1/work/gone"), "testbed = 0\n");

  let done = ran(
    testbed(&alpha, &dir, &["check", "--checkout", ".", "--checkout", "../beta"])
      .env("HOME", &dir)
      .env("BMO_TESTBED_NEXT", "1"),
  );

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);

  let handed = std::fs::read_to_string(&lines).expect("the set was placed");
  let words = shlex::split(handed.lines().last().unwrap()).unwrap();
  let slot = |name: &str| format!("~/.local/share/bmo/close-bench/{name}/1/work/{name}");

  assert!(words.windows(2).any(|pair| pair[0] == "cd" && pair[1] == slot("alpha")), "{words:?}");
  assert!(words.iter().any(|word| word == "BMO_TESTBED_CLOSE_BENCH=1"), "{words:?}");
  assert!(words.iter().any(|word| word.starts_with("../../../../beta/1/work/beta@")), "{words:?}");
  assert!(dir.join(".local/share/bmo/close-bench/beta/1/work/beta/testbed.toml").is_file());
  assert!(slots.join("gone/1").exists());
  assert!(slots.join("alpha/1/work/alpha").is_dir());

  for repo in [&alpha, &beta] {
    let passed = on_machine(repo, &dir, &["passed", "--check"]);

    assert_eq!(passed.code, 0, "{}\n{}", passed.out, passed.err);
  }
}

// "a change check over several checkouts is placed as one set: every checkout laid in one bench at the place it
// has under this machine's home, the set run there by one `ssh` command naming each checkout by its path from
// the first's bench and its since by the commit, and by default waiting in the placed machine's line however
// many of its seats are held"; a checkout past the first with a project to install and no declared setup has
// its own bench set up first
#[test]
fn a_set_of_checkouts_is_placed_as_one_run_laid_as_here_and_waits_in_a_full_placed_machine() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("work/alpha");
  let beta = dir.join("base/beta");
  let (ssh, lines) = set_ssh(&dir, "exit 1", 0);

  settle(&dir, &ssh, "stand");
  checkout(&alpha, "testbed = 0\n");
  checkout(
    &beta,
    "testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n\n[projects]\npaths = [\"client\"]\n",
  );
  std::fs::create_dir_all(beta.join("client")).unwrap();
  std::fs::write(beta.join("client/package.json"), "{}\n").unwrap();
  std::fs::write(beta.join("client/bun.lock"), "{}\n").unwrap();
  git(&beta, &["add", "."]);
  git(&beta, &["commit", "-q", "-m", "a project"]);
  std::fs::write(alpha.join("open.txt"), "not yet committed").unwrap();
  git(&beta, &["branch", "base"]);

  let beta_base = git(&beta, &["rev-parse", "base"]);
  let alpha_head = git(&alpha, &["rev-parse", "HEAD"]);
  let done = on_machine(&alpha, &dir, &["check", "--checkout", ".", "--checkout", "../../base/beta@base"]);
  let handed = std::fs::read_to_string(&lines).expect("the set was placed");
  let handed: Vec<&str> = handed.lines().collect();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(handed.len(), 2, "{handed:?}");
  assert!(
    handed[0].contains(&format!("cd {}", dir.join("bench/base/beta").display()))
      && handed[0].contains("--setup")
      && handed[0].ends_with("-- true"),
    "{}",
    handed[0]
  );

  let handed = &handed[1..];

  assert!(
    handed[0].contains(&format!("cd {}", dir.join("bench/work/alpha").display())),
    "{}",
    handed[0]
  );
  let first = handed[0]
    .find(&format!(".@{alpha_head}"))
    .expect("the first checkout is named from its bench");
  let second = handed[0]
    .find(&format!("../../base/beta@{beta_base}"))
    .expect("the second is named from the first's bench");

  assert!(first < second, "{}", handed[0]);
  assert!(
    handed[0].contains(&format!("--checkout {}", dir.join("bench/base/beta").display())),
    "{}",
    handed[0]
  );
  assert!(!done.out.contains("check:"), "the set ran here: {}", done.out);

  for (bench, from) in [(dir.join("bench/work/alpha"), &alpha), (dir.join("bench/base/beta"), &beta)] {
    assert_eq!(git(&bench, &["rev-parse", "HEAD"]), git(from, &["rev-parse", "HEAD"]));
  }

  assert_eq!(
    std::fs::read_to_string(dir.join("bench/work/alpha/open.txt")).unwrap(),
    "not yet committed"
  );
}

// "a change check over several checkouts placed elsewhere is also written on the machine that placed it, one
// kind-`check` run per checkout, as it ended there"
#[test]
fn a_placed_set_is_answered_by_passed_on_the_machine_that_placed_it_as_it_ended_there() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let beta = dir.join("beta");
  let set = ["check", "--checkout", ".", "--checkout", "../beta"];

  checkout(&alpha, "testbed = 0\n");
  checkout(&beta, "testbed = 0\n");

  // The newest run on the commit answers, so the failed set takes the earlier pass back.
  for (end, answered) in [(0, 0), (1, 1)] {
    let (ssh, lines) = set_ssh(&dir, "exit 1", end);

    settle(&dir, &ssh, "stand");

    let done = on_machine(&alpha, &dir, &set);

    assert_eq!(done.code, i32::from(end), "{}\n{}", done.out, done.err);
    assert!(lines.exists(), "the set was not placed");

    for repo in [&alpha, &beta] {
      let passed = on_machine(repo, &dir, &["passed", "--check"]);

      assert_eq!(passed.code, answered, "{}\n{}", passed.out, passed.err);
    }
  }

  // The second set stood on the first one's passes, and what they leave to check reached the placed machine
  // as one word of its command.
  let sent = std::fs::read_to_string(dir.join("placed-lines")).unwrap();
  let words = shlex::split(sent.lines().last().unwrap()).unwrap();
  let ground = &words[words.iter().position(|word| word == "--ground").unwrap() + 1];
  let ground: Vec<serde_json::Value> = serde_json::from_str(ground).unwrap();

  assert_eq!(ground.len(), 2, "{sent}");
  assert_eq!(ground[0]["commit"], git(&alpha, &["rev-parse", "HEAD"]).as_str());
}

// The consumer's build waits for the set to stand at the placed machine, then does not compile: the input
// the run there is tied by is closed, and the set is not sent again.
#[test]
fn a_consumer_that_does_not_build_lets_the_placed_set_go() {
  let held = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(held.path()).unwrap();
  let data = dir.join("data");
  let (ssh, lines) = (dir.join("ssh"), dir.join("placed-lines"));
  let (there, closed) = (dir.join("there"), dir.join("closed"));
  let base = machine(&dir);

  install(
    &SSH.replacen(
      "shift\nexec",
      &format!(
        "shift\ncase \"$*\" in *\" placed \"*) echo \"$*\" >> {lines}; : > {there}; timeout 240 cat >/dev/null \
         && : > {closed}; exit 75 ;; *\"status --free\"*) exit 1 ;; esac\nexec",
        lines = lines.display(),
        there = there.display(),
        closed = closed.display(),
      ),
      1,
    ),
    &ssh,
  );
  settle(&data, &ssh, "stand");
  std::fs::write(
    dir.join("app/build.rs"),
    format!(
      "fn main() {{\n    for _ in 0..4800 {{\n        if std::path::Path::new({there:?}).exists() {{\n            return;\n        }}\n        std::thread::sleep(std::time::Duration::from_millis(50));\n    }}\n    panic!(\"what the build waited for never came\");\n}}\n"
    ),
  )
  .unwrap();
  git(&dir.join("app"), &["add", "-A"]);
  git(&dir.join("app"), &["commit", "-q", "-m", "a build script"]);
  changed(&dir, "used/src/lib.rs", WIDER);

  let done = ran(with_toolchain(
    testbed(&dir.join("shared"), &data, &["check", "--checkout", &format!(".@{base}")])
      .env("HOME", &dir)
      .env("BMO_CARGO_TARGET_DIR", dir.join("target"))
      .env_remove("BMO_TESTBED_PLACEMENT"),
  ));

  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);
  assert!(closed.exists(), "the run there was not let go\n{}\n{}", done.out, done.err);
  assert_eq!(std::fs::read_to_string(&lines).unwrap().lines().count(), 1);
  assert!(done.out.contains(&SUITE.check.set_ended), "{}", done.out);
  assert!(done.out.contains("check FAILED: app: does not build against shared "), "{}", done.out);
}

// "a loaded machine takes no run wherever it stands in the order, and a run no machine of the order takes runs
// where it was started": the set whose placed machine answers loaded is checked here, though the settings name
// no other machine for it
#[test]
fn a_set_turns_away_a_loaded_placed_machine_and_is_checked_where_it_was_started() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let beta = dir.join("beta");
  let loaded = i32::from(LOADED_EXIT_CODE).to_string();
  let (ssh, lines) = set_ssh(&dir, &format!("exit {loaded}"), 0);

  settle(&dir, &ssh, "stand");
  checkout(&alpha, "testbed = 0\n");
  checkout(&beta, "testbed = 0\n");

  let done = on_machine(&alpha, &dir, &["check", "--checkout", ".", "--checkout", "../beta"]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(checked_here(&done), "{}", done.out);
  assert!(!lines.exists(), "a loaded machine was handed the set");
}

// Whether both checkouts of the set were checked here, by the lines naming each one's check.
fn checked_here(done: &Ran) -> bool {
  ["alpha: check:", "beta: check:"]
    .iter()
    .all(|head| done.out.lines().any(|line| line.starts_with(head)))
}

// "a testbed whose settings name no placed machine runs the set here, and so does a set kept here where no placed
// machine is named; every other placement refuses it: the endpoint, and a run a declared variable keeps here while
// a placed machine is named, unless that machine's combined_order names this machine"
#[test]
fn a_set_runs_here_where_no_placed_machine_is_named_and_is_refused_where_one_would_take_it() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let alpha = dir.join("alpha");
  let beta = dir.join("beta");
  let (ssh, lines) = set_ssh(&dir, "exit 1", 0);
  let set = ["check", "--checkout", ".", "--checkout", "../beta"];

  checkout(&alpha, "testbed = 0\n\n[runner]\nlocal_variables = [\"STAND_LOCAL\"]\n");
  checkout(&beta, "testbed = 0\n");

  let unplaced = on_machine(&alpha, &dir, &set);

  assert_eq!(unplaced.code, 0, "{}\n{}", unplaced.out, unplaced.err);
  assert!(checked_here(&unplaced), "{}", unplaced.out);

  let kept_unplaced = ran(testbed(&alpha, &dir, &set).env("HOME", &dir).env("STAND_LOCAL", "1"));

  assert_eq!(kept_unplaced.code, 0, "{}\n{}", kept_unplaced.out, kept_unplaced.err);
  assert!(checked_here(&kept_unplaced), "{}", kept_unplaced.out);

  settle(&dir, &ssh, "stand");

  let endpoint = ran(
    testbed(&alpha, &dir, &set)
      .env("HOME", &dir)
      .env("BMO_TESTBED_PLACEMENT", "http://127.0.0.1:9"),
  );

  assert_eq!(endpoint.code, 1, "{}\n{}", endpoint.out, endpoint.err);
  assert!(endpoint.err.contains(&LANES.placed.set_one_checkout), "{}", endpoint.err);

  let kept = ran(testbed(&alpha, &dir, &set).env("HOME", &dir).env("STAND_LOCAL", "1"));

  assert_eq!(kept.code, 1, "{}\n{}", kept.out, kept.err);
  assert!(
    kept.err.contains(&fill_marks(&LANES.placed.set_kept, &[("named", "STAND_LOCAL")])),
    "{}",
    kept.err
  );
  assert!(!lines.exists(), "a refused set was placed");

  let settings = dir.join("env/placement.toml");
  let named = std::fs::read_to_string(&settings).unwrap() + "combined_order = [\"machine-2\", \"local\"]\n";

  std::fs::write(&settings, named).unwrap();

  let here = ran(testbed(&alpha, &dir, &set).env("HOME", &dir).env("STAND_LOCAL", "1"));

  assert_eq!(here.code, 0, "{}\n{}", here.out, here.err);
  assert!(
    here.err.contains(&fill_marks(&LANES.placed.kept, &[("named", "STAND_LOCAL")])),
    "{}",
    here.err
  );
  assert!(checked_here(&here), "{}", here.out);
}

// "every command run there over `ssh` asks the connection to answer every `alive_seconds` of the lanes policy
// (30), after the settings' own `ssh` options, and `ssh` ends it as broken once `alive_misses` (4) asks in a
// row go unanswered"
#[test]
fn every_command_there_asks_the_connection_to_keep_answering() {
  let dir = tempfile::tempdir().unwrap();
  let mut placement = released(dir.path(), None, None);
  let ssh = dir.path().join("recording-ssh");
  let heard = dir.path().join("ssh-args");

  install(&format!("#!/bin/sh\necho \"$*\" > '{}'\n", heard.display()), &ssh);
  placement.settings.ssh =
    vec![ssh.to_string_lossy().into_owned(), "-o".to_owned(), "BatchMode=yes".to_owned()];

  assert_eq!(placement.answers(), Ok(()));

  let numbers = &LANES.numbers;
  let asked = std::fs::read_to_string(&heard).unwrap();

  assert_eq!(
    asked.trim(),
    format!(
      "-o BatchMode=yes -o ServerAliveInterval={} -o ServerAliveCountMax={} -o ConnectTimeout={} stand true",
      numbers.alive_seconds, numbers.alive_misses, LANES.connection.connect_seconds
    )
  );
}

// The settings of `dir` naming both machines in the order a set walks too.
fn both_for_sets(dir: &Path, combined: [&str; 2]) {
  let file = dir.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();

  std::fs::write(&file, format!("{text}combined_order = [\"{}\", \"{}\"]\n", combined[0], combined[1]))
    .unwrap();
}

const MARKING_STEP: &str = "testbed = 0\n\n[[check.step]]\nid = \"mark\"\nlane = \"wide\"\n\
                            command = \"echo ran >> \\\"$BMO_DATA_DIR/marker\\\"\"\n";

// "a set under both orders runs here and its steps move, a close's in its benches here too"
#[test]
fn a_set_under_both_orders_is_checked_here_and_its_step_moves() {
  for close in [false, true] {
    let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart(""));
    let beta = both.dir.join("beta");

    both_for_sets(&both.dir, [&LANES.placed.here, "machine-2"]);
    checkout(&beta, "testbed = 0\n");
    std::fs::write(both.repo.join("testbed.toml"), MARKING_STEP).unwrap();
    git(&both.repo, &["commit", "-q", "-am", "a step"]);
    std::fs::write(both.repo.join("open.txt"), "changed").unwrap();

    let here = holding(&both.here_lock(), Lane::Wide);
    let mut command =
      testbed(&both.repo, &both.dir, &["check", "--checkout", ".", "--checkout", "../beta"]);

    command
      .env("HOME", &both.dir)
      .env("BMO_TESTBED_SEATS", "1")
      .env(MOVE_PACE_VARIABLE, "50");

    if close {
      command.env("BMO_TESTBED_NEXT", "1");
    }

    let done = ran(&mut command);
    let log = done.out.lines().filter_map(|line| line.rsplit_once("log: ")).next_back();
    let log = log.and_then(|(_, path)| std::fs::read_to_string(path).ok()).unwrap_or_default();

    drop(here);
    assert_eq!(done.code, 0, "close {close}\n{}\n{}", done.out, done.err);
    assert_eq!(both.ran_lines(), 1, "close {close}\n{}\n{}", done.out, done.err);
    // The step's own output says where it ran; the set itself was started here.
    assert!(log.contains("running on machine-2"), "close {close}\n{log}\n{}", done.out);
    assert!(done.out.contains("check:"), "close {close}\n{}", done.out);
  }
}

// A close's bench holds the shared versions' file in a copy that is no repository, and a step leaving it takes
// that copy as laid, wherever their repository's main has moved to since.
#[test]
fn a_close_step_moves_with_the_shared_versions_its_bench_was_laid_with() {
  // The shared main moves once the bench is laid, at the first line the step's move sends.
  let moving = "if [ ! -e \"$HOME/moved\" ] && \
     [ -n \"$(find \"$HOME/.local/share/bmo/close-bench\" -name shared-versions.toml 2>/dev/null)\" ]; then \
     echo 'rt = \"2.0.0\"' >> \"$HOME/shared/shared-versions.toml\"; \
     git -C \"$HOME/shared\" -c user.name=Test -c user.email=test@example.com commit -qam moved && \
     : > \"$HOME/moved\"; fi";
  let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart(moving));
  let shared = both.dir.join("shared");
  let laid = "[snapshot]\nrt = \"1.0.0\"\n";
  // Where it runs, and the shared versions as each checkout the run there knows holds them.
  let look = "echo ran >> \"$BMO_DATA_DIR/marker\"\n\
              for root in $(grep -o '\"/[^\"]*\"' \"$BMO_TESTBED_CHECKOUTS\" | tr -d '\"'); do\n\
              cat \"$root/shared-versions.toml\" 2>/dev/null >> \"$BMO_DATA_DIR/read\"\n\
              done\ntrue\n";

  both_for_sets(&both.dir, [&LANES.placed.here, "machine-2"]);
  checkout(&shared, "testbed = 0\nname = \"shared-base\"\n");
  std::fs::write(shared.join("shared-versions.toml"), laid).unwrap();
  git(&shared, &["add", "."]);
  git(&shared, &["commit", "-q", "-m", "versions"]);
  std::fs::create_dir_all(both.dir.join("testbed")).unwrap();
  std::fs::write(both.dir.join("testbed/checkouts.toml"), format!("checkouts = [{shared:?}]\n")).unwrap();
  checkout(&both.dir.join("beta"), "testbed = 0\n");
  std::fs::write(both.repo.join("look.sh"), look).unwrap();
  std::fs::write(
    both.repo.join("testbed.toml"),
    "testbed = 0\n\n[check.shared_versions]\nrepository = \"shared-base\"\n\n[[check.step]]\n\
     id = \"look\"\nlane = \"wide\"\ncommand = \"sh look.sh\"\n",
  )
  .unwrap();
  git(&both.repo, &["add", "."]);
  git(&both.repo, &["commit", "-q", "-am", "a step"]);

  let here = holding(&both.here_lock(), Lane::Wide);
  let done = ran(
    testbed(&both.repo, &both.dir, &["check", "--checkout", ".", "--checkout", "../beta"])
      .env("HOME", &both.dir)
      .env("BMO_TESTBED_SEATS", "1")
      .env("BMO_TESTBED_NEXT", "1")
      .env(MOVE_PACE_VARIABLE, "50"),
  );

  drop(here);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(both.dir.join("moved").exists(), "{}\n{}", done.out, done.err);
  assert_eq!(both.ran_lines(), 1, "{}\n{}", done.out, done.err);
  assert_eq!(std::fs::read_to_string(both.dir.join("read")).unwrap_or_default(), laid);
}

#[test]
fn a_set_of_an_order_without_this_machine_is_checked_here_and_its_step_moves() {
  let both = Both::new(["machine-2", &LANES.placed.runners], &far_apart(""));
  let file = both.dir.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();

  std::fs::write(&file, format!("{text}[runners]\n")).unwrap();
  checkout(&both.dir.join("beta"), "testbed = 0\n");
  std::fs::write(both.repo.join("testbed.toml"), MARKING_STEP).unwrap();
  git(&both.repo, &["commit", "-q", "-am", "a step"]);
  std::fs::write(both.repo.join("open.txt"), "changed").unwrap();

  let here = holding(&both.here_lock(), Lane::Wide);
  let done = ran(
    testbed(&both.repo, &both.dir, &["check", "--checkout", ".", "--checkout", "../beta"])
      .env("HOME", &both.dir)
      .env("BMO_TESTBED_SEATS", "1")
      .env(MOVE_PACE_VARIABLE, "50"),
  );
  let log = done.out.lines().filter_map(|line| line.rsplit_once("log: ")).next_back();
  let log = log.and_then(|(_, path)| std::fs::read_to_string(path).ok()).unwrap_or_default();

  drop(here);
  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert_eq!(both.ran_lines(), 1, "{}\n{}", done.out, done.err);
  assert!(log.contains("running on machine-2"), "{log}\n{}", done.out);
  assert!(done.out.contains("check:"), "{}", done.out);
}

// "a set let go ends a step that moved"
#[test]
fn a_set_let_go_ends_the_step_that_moved() {
  let held = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(held.path()).unwrap();
  let data = dir.join("data");
  let ssh = dir.join("ssh");
  let there = data.join("there");
  let base = machine(&dir);
  let shared = dir.join("shared");

  // Seats to spare there, so the consumer's build never waits behind the step that moved.
  install(&far_apart("export BMO_TESTBED_SEATS=4;"), &ssh);
  settle(&data, &ssh, "stand");

  let file = data.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();

  std::fs::write(&file, format!("{text}order = [\"machine-2\", \"{}\"]\n", LANES.placed.here)).unwrap();
  both_for_sets(&data, [&LANES.placed.here, "machine-2"]);
  std::fs::write(
    shared.join("testbed.toml"),
    "testbed = 0\nname = \"shared\"\n\n[[check.step]]\nid = \"stay\"\nlane = \"wide\"\n\
     command = \"echo $$ > \\\"$BMO_DATA_DIR/there\\\"; sleep 240; : > \\\"$BMO_DATA_DIR/finished\\\"\"\n",
  )
  .unwrap();
  // The consumer's build fails once the step stands there. A step left running ends by itself, under the
  // silence limit, and leaves its mark.
  std::fs::write(
    dir.join("app/build.rs"),
    format!(
      "fn main() {{\n    for _ in 0..4800 {{\n        if std::fs::read_to_string({there:?}).is_ok_and(|pid| pid.ends_with('\\n')) {{\n            return;\n        }}\n        std::thread::sleep(std::time::Duration::from_millis(50));\n    }}\n    panic!(\"what the build waited for never came\");\n}}\n"
    ),
  )
  .unwrap();
  git(&dir.join("app"), &["add", "-A"]);
  git(&dir.join("app"), &["commit", "-q", "-m", "a build script"]);
  changed(&dir, "used/src/lib.rs", WIDER);

  let done = ran(with_toolchain(
    testbed(&shared, &data, &["check", "--checkout", &format!(".@{base}")])
      .env("HOME", &dir)
      .env("BMO_CARGO_TARGET_DIR", dir.join("target"))
      .env_remove("BMO_TESTBED_PLACEMENT"),
  ));

  assert!(
    !there.with_file_name("finished").exists(),
    "the step ran to its end: {}\n{}",
    done.out,
    done.err
  );
  assert_eq!(done.code, 1, "{}\n{}", done.out, done.err);

  let pid: i64 = std::fs::read_to_string(&there).expect("the step stood there").trim().parse().unwrap();

  until("the step there ended", || !process_alive(pid), PATIENCE);
}

// A folder holding the programs named, which only a `PATH` naming it finds.
fn holding_programs(dir: &Path, programs: &[&str]) -> PathBuf {
  std::fs::create_dir_all(dir).unwrap();

  for program in programs {
    install("#!/bin/sh\n", &dir.join(program));
  }

  dir.to_path_buf()
}

// A step naming no lane and needing `program`, which writes where it ran and then runs `then`.
fn needing(id: &str, program: &str, then: &str) -> String {
  format!(
    "\n[[check.step]]\nid = \"{id}\"\nprograms = [\"{program}\"]\n\
     command = \"echo \\\"$SAMPLE_AT\\\" >> \\\"$BMO_DATA_DIR/marker\\\"; {then}\"\n"
  )
}

#[test]
fn a_step_this_machine_lacks_a_program_for_runs_once_on_the_one_that_has_it() {
  for (has, then, code) in [(true, "true", 0), (true, "false", 1), (false, "true", 75)] {
    let held = tempfile::tempdir().unwrap();
    let programs: &[&str] = if has { &["sample-program"] } else { &[] };
    let bin = holding_programs(&held.path().join("bin"), programs);
    let ssh = far_apart(&format!("export PATH='{}':\"$PATH\" SAMPLE_AT=there", bin.display()));
    let both = Both::new([&LANES.placed.here, "machine-2"], &ssh);

    both_for_sets(&both.dir, [&LANES.placed.here, "machine-2"]);
    std::fs::write(
      both.repo.join("testbed.toml"),
      format!("testbed = 0\n{}", needing("native", "sample-program", then)),
    )
    .unwrap();
    git(&both.repo, &["commit", "-q", "-am", "a step"]);
    std::fs::write(both.repo.join("open.txt"), "changed").unwrap();

    let done = ran(
      testbed(&both.repo, &both.dir, &["check", "--checkout", "."])
        .env("HOME", &both.dir)
        .env(MOVE_PACE_VARIABLE, "50"),
    );

    assert_eq!(done.code, code, "{}\n{}", done.out, done.err);
    assert_eq!(both.ran_lines(), usize::from(has), "{}\n{}", done.out, done.err);

    if !has {
      assert!(done.out.contains("sample-program") && !done.out.contains("FAILED"), "{}", done.out);
    }
  }
}

// A set goes whole to a machine with every program its steps need; where none has them all it runs here and each
// step goes to the machine that has its own.
#[test]
fn a_set_goes_to_a_machine_with_every_program_and_otherwise_each_step_to_its_own() {
  let cases: [([&[&str]; 2], [&str; 2]); 2] = [
    ([&["sample-program"], &["sample-program", "sample-other"]], ["machine-3", "machine-3"]),
    ([&["sample-program"], &["sample-other"]], ["machine-2", "machine-3"]),
  ];

  for (provided, expected) in cases {
    let held = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(held.path()).unwrap();
    let repo = dir.join("work/alpha");
    let mut settings =
      "order = [\"machine-2\", \"machine-3\"]\ncombined_order = [\"machine-2\", \"machine-3\"]\n"
        .to_owned();

    for (at, programs) in provided.iter().enumerate() {
      let label = format!("machine-{}", at + 2);
      let bin = holding_programs(&dir.join(format!("bin-{label}")), programs);
      let ssh = dir.join(format!("ssh-{label}"));

      install(
        &far_apart(&format!("export PATH='{}':\"$PATH\" SAMPLE_AT={label}", bin.display())),
        &ssh,
      );
      settings.push_str(&format!(
        "\n[[machines]]\nmachine = \"{label}\"\ndestination = \"stand\"\nbench = \"{}\"\nssh = [\"{}\"]\ntestbed = \"{}\"\n",
        dir.join(format!("bench-{label}")).display(),
        ssh.display(),
        env!("CARGO_BIN_EXE_bmo-testbed"),
      ));
    }

    std::fs::create_dir_all(dir.join("env")).unwrap();
    std::fs::write(dir.join("env/placement.toml"), settings).unwrap();
    checkout(&repo, "testbed = 0\n");

    let declared = format!(
      "testbed = 0\n{}{}",
      needing("one", "sample-program", "true"),
      needing("two", "sample-other", "true")
    );

    std::fs::write(repo.join("testbed.toml"), declared).unwrap();
    git(&repo, &["commit", "-q", "-am", "steps"]);
    std::fs::write(repo.join("open.txt"), "changed").unwrap();

    let done = on_machine(&repo, &dir, &["check", "--checkout", "."]);
    let marker = std::fs::read_to_string(dir.join("marker")).unwrap_or_default();
    let mut ran_on: Vec<&str> = marker.lines().collect();

    ran_on.sort_unstable();
    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    assert_eq!(ran_on, expected, "{}\n{}", done.out, done.err);
  }
}

// A placed set is followed here while it runs there: its step, looking from inside, finds itself open under
// the checkout that placed it. A connection that breaks under it leaves no run standing as running.
#[test]
fn a_placed_set_is_followed_here_as_it_runs_and_a_broken_connection_leaves_nothing_running() {
  for breaks in [false, true] {
    let dir = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(dir.path()).unwrap();
    let alpha = dir.join("work/alpha");
    let ssh = dir.join("ssh");
    let look = format!(
      "for i in $(seq 200); do\n\
       '{bin}' runs --checkout '{at}' --json > \"{seen}\"\n\
       grep -q '\"state\":\"running\",\"exitCode\"' \"{seen}\" && exit 0\n\
       sleep 0.05\n\
       done\n\
       exit 1\n",
      bin = env!("CARGO_BIN_EXE_bmo-testbed"),
      at = alpha.display(),
      seen = dir.join("seen").display(),
    );

    std::fs::write(dir.join("look.sh"), look).unwrap();

    let script = if breaks {
      SSH.replacen(
        "shift\nexec sh -c \"$*\"",
        "shift\ncase \"$*\" in *\" placed \"*) sh -c \"$*\"; exit 255 ;; esac\nexec sh -c \"$*\"",
        1,
      )
    } else {
      SSH.to_owned()
    };

    install(&script, &ssh);
    settle(&dir, &ssh, "stand");
    checkout(
      &alpha,
      &format!(
        "testbed = 0\n\n[[check.step]]\nid = \"look\"\ncommand = \"sh {}\"\n",
        dir.join("look.sh").display()
      ),
    );

    let done = on_machine(&alpha, &dir, &["check", "--checkout", "."]);

    assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
    assert!(
      !format!("{}{}", done.out, done.err).contains("testbed-heard"),
      "{}\n{}",
      done.out,
      done.err
    );

    let after = on_machine(&alpha, &dir, &["runs", "--checkout", "."]);

    assert!(after.out.contains("step look: ended"), "{}", after.out);
    assert!(!after.out.contains("check running"), "{}", after.out);
    assert_eq!(after.out.contains("check not-run"), breaks, "{}", after.out);
  }
}
