//! The change check (docs/checks.md, 「The change check」): what a change named by its files and one read
//! since a commit each select, over a scratch checkout, and what a passing run and a failing one print, every
//! command answered by a stand-in; and a tool checked by its manifest, a package declaring a check and a
//! project of its own, whose steps are run as they stand.

use crate::stand::PATIENCE;
use std::path::Path;
use std::time::Duration;

use bmo_testbed_core::ahead::AHEAD_VARIABLE;
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::deploy_steps::DeployStep;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::measures::MEASURES;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{BACK_ON_VARIABLE, Lane, NEXT_VARIABLE, NOT_RUN_EXIT_CODE};
use bmo_testbed_core::witness::LongSeen;
use bmo_testbed_suite::check::{
  CheckAsk, CheckPlan, Checked, Outside, PassedGround, SetAsking, Step, StepTime, default_log,
  default_since, kept_log, passed_ground, plan, plan_over, run_check, run_check_saying, run_standing,
  run_step, step_words,
};
use bmo_testbed_suite::check_again::Again;
use bmo_testbed_suite::outside_change::{Moved, lock_is_declared_read};
use bmo_testbed_suite::static_check::{
  CheckStep, LeftOut, OwnPackages, TimedRun, cargo_format, cargo_lint,
};

use crate::stand::{git, write};
use bmo_testbed_suite::crates::checkout_target_dir;

// The declaration of the scratch checkout: the quick checks on, one file named as a browser file, a type
// check every change owes, the web front end's own type check only a change under it reaches, and a tools
// directory.
const DECLARED: &str = r#"
testbed = 0

[test]
languages = ["bun"]
browser = ["packages/util/screen*.test.ts"]

[check]
quick = ["layout"]

[[check.step]]
id = "types"
command = "bunx tsc --noEmit"

[[check.step]]
id = "web-types"
command = "bun run typecheck"
dir = "web"
when = ["web/**"]

[tools]
dir = "tools"
"#;

// Two packages, each a module and a test that loads it, two loose test files of the first package (one of
// them the declaration's browser file, which no module hands it), and a web front end, committed on main;
// then a branch whose own commit changes the first package's module. The commit main stood on is answered
// beside the checkout.
fn checkout() -> (tempfile::TempDir, String) {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();

  for (path, text) in [
    ("testbed.toml", DECLARED),
    ("package.json", r#"{ "name": "fixture", "workspaces": ["web", "packages/*"] }"#),
    ("web/package.json", r#"{ "name": "web" }"#),
    ("web/app.config.ts", "export default {};\n"),
    ("packages/util/package.json", r#"{ "name": "@sample/util" }"#),
    ("packages/util/numbers.ts", "export const one = 1;\n"),
    (
      "packages/util/numbers.test.ts",
      "import { one } from \"./numbers\";\n\nconsole.log(one);\n",
    ),
    ("packages/util/screen.test.ts", "console.log(0);\n"),
    ("packages/util/screen-wide.test.ts", "console.log(0);\n"),
    ("packages/util/labels.test.ts", "console.log(0);\n"),
    ("packages/other/package.json", r#"{ "name": "@sample/other" }"#),
    ("packages/other/other.ts", "export const two = 2;\n"),
    (
      "packages/other/other.test.ts",
      "import { two } from \"./other\";\n\nconsole.log(two);\n",
    ),
  ] {
    write(root, path, text);
  }

  git(root, &["init", "-q", "-b", "main"]);
  git(root, &["add", "-A"]);
  git(root, &["commit", "-qm", "base"]);

  let base = git(root, &["rev-parse", "HEAD"]);

  git(root, &["switch", "-qc", "work/1"]);
  write(root, "packages/util/numbers.ts", "export const one = 11;\n");
  git(root, &["commit", "-qam", "the branch's own"]);

  (dir, base)
}

fn repo(root: &Path) -> Repository {
  Repository::read(root).unwrap()
}

fn names(plan: &CheckPlan) -> Vec<String> {
  plan.steps.iter().map(|step| step.name.clone()).collect()
}

fn files(given: &[&str]) -> CheckAsk {
  CheckAsk {
    since: None,
    files: given.iter().map(|file| (*file).to_owned()).collect(),
  }
}

#[test]
fn a_change_read_since_the_commit_its_branch_was_made_from_selects_the_tests_that_load_what_it_changed() {
  let (dir, base) = checkout();
  let repo = repo(dir.path());
  let since = |commit: &str| CheckAsk {
    since: Some(commit.to_owned()),
    files: vec![],
  };
  let named = plan(&repo, &since(&base)).unwrap();
  let defaulted = plan(&repo, &CheckAsk::default()).unwrap();

  assert_eq!(default_since(&repo), base);
  assert_eq!(named.changed, ["packages/util/numbers.ts"]);
  assert_eq!(named.touched.tests, ["packages/util/numbers.test.ts"]);
  assert_eq!(defaulted.touched, named.touched);

  // The quick checks and the declared steps the change reaches first, the web front end's left out of a
  // change that never reaches it, and nothing of Cargo's in a checkout with no workspace of crates.
  assert_eq!(names(&named), [DeployStep::Quick.name(), "types", "bun test"]);
  assert_eq!(
    named.steps.iter().find(|step| step.tests).unwrap().step.command,
    ["bun", "test", "--timeout=120000", "./packages/util/numbers.test.ts"]
  );

  // Read since HEAD on the branch, nothing is changed and no test is owed.
  let still = plan(&repo, &since("HEAD")).unwrap();

  assert!(still.changed.is_empty());
  assert!(!still.steps.iter().any(|step| step.tests));
}

// "the touched test files are one step for each folder they run from, the folder of their runner's
// configuration or else the root, each handed by its path from there", with the per-test limit
#[test]
fn touched_test_files_run_one_step_per_folder_of_their_configuration() {
  let (dir, _) = checkout();
  let root = dir.path();

  write(root, "packages/util/bunfig.toml", "");
  write(root, "packages/other/bunfig.toml", "");
  write(root, "top.test.ts", "console.log(0);\n");

  let planned = plan(
    &repo(root),
    &files(&["packages/util/numbers.test.ts", "packages/other/other.test.ts", "top.test.ts"]),
  )
  .unwrap();
  let tests: Vec<(String, String, Vec<String>)> = planned
    .steps
    .iter()
    .filter(|step| step.tests)
    .map(|step| (step.name.clone(), step.step.dir.display().to_string(), step.step.command.clone()))
    .collect();
  let ran = |name: &str, dir: &str, file: &str| {
    (
      name.to_owned(),
      dir.to_owned(),
      ["bun", "test", "--timeout=120000", file].map(str::to_owned).to_vec(),
    )
  };

  assert_eq!(
    tests,
    [
      ran("bun test", ".", "./top.test.ts"),
      ran("bun test in packages/other", "packages/other", "./other.test.ts"),
      ran("bun test in packages/util", "packages/util", "./numbers.test.ts"),
    ]
  );
}

// "apart from the files the declaration names as browser files: each of those is a step of its own, after the step
// of the other files of its language and folder"; "A browser file's step is handed no per-test limit of the
// runner's own ... and the step of the other files keeps the limit" (docs/checks.md, 「The change check」)
#[test]
fn each_browser_file_is_a_step_of_its_own_without_a_limit_and_the_other_files_keep_theirs() {
  let (dir, _) = checkout();
  let planned = plan(
    &repo(dir.path()),
    &files(&[
      "packages/util/labels.test.ts",
      "packages/util/screen.test.ts",
      "packages/util/screen-wide.test.ts",
    ]),
  )
  .unwrap();
  let tests: Vec<(String, Vec<String>)> = planned
    .steps
    .into_iter()
    .filter(|step| step.tests)
    .map(|step| (step.name, step.step.command))
    .collect();
  let words = |all: &[&str]| all.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
  let browser = |file: &str| fill_marks(&SUITE.file.browser_step, &[("language", "bun"), ("file", file)]);

  assert_eq!(
    tests,
    [
      (
        fill_marks(&SUITE.file.tests_step, &[("language", "bun")]),
        words(&["bun", "test", "--timeout=120000", "./packages/util/labels.test.ts"])
      ),
      (
        browser("packages/util/screen-wide.test.ts"),
        words(&["bun", "test", "--timeout", "0", "./packages/util/screen-wide.test.ts"])
      ),
      (
        browser("packages/util/screen.test.ts"),
        words(&["bun", "test", "--timeout", "0", "./packages/util/screen.test.ts"])
      ),
    ]
  );
}

#[test]
fn a_change_named_by_its_files_selects_by_them_alone_whatever_the_branch_committed() {
  let (dir, _) = checkout();
  let repo = repo(dir.path());
  let given = plan(&repo, &files(&["packages/other/other.ts"])).unwrap();

  assert_eq!(given.from, "1 file(s) given");
  assert_eq!(given.touched.tests, ["packages/other/other.test.ts"]);

  // A change under the web front end reaches the step declared for it, run in its directory.
  let web = plan(&repo, &files(&["web/app.config.ts"])).unwrap();

  assert!(names(&web).contains(&"web-types in web".to_owned()), "{:?}", names(&web));

  // A test file given is a test the change owes itself.
  let test = plan(&repo, &files(&["packages/util/numbers.test.ts"])).unwrap();

  assert_eq!(test.touched.tests, ["packages/util/numbers.test.ts"]);
}

fn ran(code: i32, output: &str) -> TimedRun {
  TimedRun {
    code,
    signal: None,
    output: output.to_owned(),
    waited_seconds: 0.0,
    ran_seconds: 1.0,
    stopped: false,
    machine: None,
  }
}

#[test]
fn a_passing_run_says_each_step_went_through_and_what_the_log_verb_read_of_the_tests() {
  let (dir, base) = checkout();
  let log = dir.path().join("check.log");
  let planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let checked = run_check(dir.path(), &planned, &log, &|_, step| {
    if step.step.command[1..] == ["log", &log.to_string_lossy()] {
      ran(0, "pass 3 · fail 0 · files 1\n")
    } else {
      ran(0, "fine\n")
    }
  });

  let words = &SUITE.check;
  let tests = planned.steps.iter().find(|step| step.tests).unwrap();

  assert_eq!(checked.code, 0, "{:?}", checked.lines);
  assert_eq!(
    checked.lines[0],
    fill_shown(
      &words.heading,
      &[
        ("changed", &planned.changed.len()),
        ("from", &planned.from),
        ("tests", &planned.touched.tests.len()),
        ("tested", &planned.touched.tested_crates.len()),
        ("checked", &planned.touched.checked_crates.len()),
        ("projects", &planned.touched.projects.len()),
        ("tools", &planned.touched.tools.len()),
      ],
    )
  );
  assert!(
    planned.from.starts_with(&fill_shown(&words.since, &[("since", &"")])),
    "{}",
    planned.from
  );
  assert!(
    checked.lines.contains(&fill_shown(
      &words.step,
      &[("outcome", &words.ok), ("name", &tests.name), ("code", &0), ("ran", &1), ("waited", &0)],
    )),
    "{:?}",
    checked.lines
  );
  // The readers of the check's output match a step's line by these openings.
  assert!(checked.lines.iter().any(|line| line.starts_with("ok bun test")), "{:?}", checked.lines);
  assert!(checked.lines.iter().all(|line| !line.starts_with("FAILED")), "{:?}", checked.lines);
  assert!(checked.lines.contains(&"pass 3 · fail 0 · files 1".to_owned()), "{:?}", checked.lines);
  assert_eq!(checked.lines.last().unwrap(), &fill_shown(&words.log, &[("path", &log.display())]));
  assert!(std::fs::read_to_string(&log).unwrap().contains(&fill_shown(
    &words.logged,
    &[("name", &tests.name), ("command", &tests.step.command.join(" ")), ("code", &0)],
  )));
}

#[test]
fn a_passing_step_says_how_many_tests_it_skipped_and_nothing_where_it_skipped_none() {
  let (dir, base) = checkout();
  let planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let said = |skipped: u64| {
    run_check(dir.path(), &planned, &dir.path().join("check.log"), &|_, step| {
      if step.tests {
        ran(0, &format!(" 3 pass\n {skipped} skip\n 0 fail\n"))
      } else {
        ran(0, "fine\n")
      }
    })
    .lines
  };
  let line = fill_shown(&SUITE.check.skipped, &[("count", &2)]);
  let lines = said(2);

  assert!(lines.contains(&line), "{lines:?}");

  let lines = said(0);

  assert!(lines.iter().all(|one| !one.ends_with("test(s) skipped")), "{lines:?}");
}

// "where no language names anything, its last lines", as many as the policy names, those left to the log
// counted in a line of their own
#[test]
fn a_failing_step_no_language_reads_shows_its_last_lines_and_counts_the_earlier_ones() {
  let (dir, base) = checkout();
  let log = dir.path().join("check.log");
  let shown = SUITE.numbers.check_shown_lines;
  let output: String = (1..=shown + 5).map(|at| format!("fault {at}\n")).collect();
  let planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let checked = run_check(dir.path(), &planned, &log, &|_, step| {
    if step.step.command.iter().any(|word| word.contains("tsc")) {
      ran(2, &output)
    } else {
      ran(0, "fine\n")
    }
  });
  let faults: Vec<&String> = checked.lines.iter().filter(|line| line.starts_with("  fault ")).collect();

  assert_eq!(faults.len(), shown, "{:?}", checked.lines);
  assert_eq!(faults[0].as_str(), "  fault 6");
  assert_eq!(faults.last().map(|line| line.as_str()), Some(format!("  fault {}", shown + 5).as_str()));
  assert!(
    checked.lines.contains(&fill_shown(&SUITE.check.earlier, &[("count", &5)])),
    "{:?}",
    checked.lines
  );
  assert!(std::fs::read_to_string(&log).unwrap().contains("fault 1\n"));
}

// "its totals where a language reads them, then what the languages name, each failed test with the lines its
// panic left under it", and the failing log kept apart from the next run's
#[test]
fn a_failing_crate_test_step_shows_its_totals_and_failed_tests_and_keeps_its_log_apart() {
  let (dir, base) = checkout();
  let log = dir.path().join("check.log");
  let planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let tests = [
    "running 3 tests",
    "test reads ... ok",
    "test counts ... FAILED",
    "test writes ... ok",
    "",
    "failures:",
    "",
    "---- counts stdout ----",
    "thread 'counts' panicked at part/tests/count.rs:4:3:",
    "counted wrong",
    "",
    "failures:",
    "    counts",
    "",
    "test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out",
  ]
  .join("\n");
  let failing = |_: &Path, step: &Step| {
    if step.step.command.iter().any(|word| word.contains("tsc")) {
      ran(101, &tests)
    } else {
      ran(0, "fine\n")
    }
  };
  let checked = run_check(dir.path(), &planned, &log, &failing);
  let kept = kept_log(&log);
  let words = &SUITE.check;

  assert_eq!(checked.code, 1);
  assert!(
    checked
      .lines
      .contains(&fill_shown(&words.totals, &[("pass", &2), ("fail", &1), ("skip", &0)])),
    "{:?}",
    checked.lines
  );
  let at = checked.lines.iter().position(|line| line == "  counts").expect("the failed test named");

  assert_eq!(
    checked.lines[at + 1..at + 3],
    ["      thread 'counts' panicked at part/tests/count.rs:4:3:", "      counted wrong"]
  );
  assert!(
    !checked.lines.iter().any(|line| line.contains("test reads ... ok")),
    "{:?}",
    checked.lines
  );
  assert_eq!(
    checked.lines[checked.lines.len() - 2..],
    [
      fill_shown(&words.kept, &[("path", &kept.display())]),
      fill_shown(&words.log, &[("path", &log.display())])
    ]
  );

  // The next run passes and writes the log afresh; the kept copy still holds the failure.
  let passed = run_check(dir.path(), &planned, &log, &|_, _| ran(0, "fine\n"));

  assert_eq!(passed.code, 0);
  assert!(
    !passed.lines.iter().any(|line| line.starts_with("failing log kept")),
    "{:?}",
    passed.lines
  );
  assert!(!std::fs::read_to_string(&log).unwrap().contains("counted wrong"));
  assert!(std::fs::read_to_string(&kept).unwrap().contains("counted wrong"));
}

// "While a step runs it says so on standard error, once a minute by the policy: the step's name and how long it
// has run."
#[test]
fn a_running_step_is_said_to_run_on_until_it_ends() {
  let step = Step {
    name: "crate tests".to_owned(),
    step: CheckStep {
      id: "tests".to_owned(),
      dir: ".".into(),
      command: vec!["true".to_owned()],
      env: vec![],
      lane: None,
      heavy: true,
      retry_out_of_memory: false,
      watched: false,
      left_out: None,
      programs: Vec::new(),
      heard: None,
    },
    again: Again::Never,
    tests: false,
    once_more: false,
  };
  let (heard, said) = std::sync::mpsc::channel::<String>();
  let say = move |line: &str| {
    let _ = heard.send(line.to_owned());
  };

  // The step runs until it has been said to run twice, so the lines come while it runs and not after.
  let done = run_standing(&step, std::time::Duration::from_millis(5), &say, || {
    for _ in 0..2 {
      let line = said.recv_timeout(PATIENCE).expect("a line while the step runs");

      assert!(
        (0..PATIENCE.as_secs()).any(|seconds| {
          line == fill_shown(&SUITE.check.standing, &[("name", &"crate tests"), ("seconds", &seconds)])
        }),
        "the line names the step and how long it has run: {line}"
      );
    }

    ran(0, "fine\n")
  });

  assert_eq!(done, ran(0, "fine\n"), "the step's own run is what it comes to");

  let again = Step {
    once_more: true,
    ..step
  };
  let (heard, said) = std::sync::mpsc::channel::<String>();
  let say = move |line: &str| {
    let _ = heard.send(line.to_owned());
  };

  run_standing(&again, std::time::Duration::from_millis(5), &say, || {
    let line = said
      .recv_timeout(std::time::Duration::from_secs(10))
      .expect("a line while the step runs");

    assert!(
      (0..60).any(|seconds| {
        line == fill_shown(&SUITE.check.standing_again, &[("name", &"crate tests"), ("seconds", &seconds)])
      }),
      "the line says it is the second run: {line}"
    );
    ran(0, "fine\n")
  });
}

// "named as the log is with `failed` before its extension"
#[test]
fn a_kept_log_is_named_as_the_log_with_the_mark_before_its_extension() {
  let mark = &SUITE.check.kept_mark;

  assert_eq!(
    kept_log(Path::new("/data/check-a-1.log")),
    Path::new(&format!("/data/check-a-1.{mark}.log"))
  );
  assert_eq!(kept_log(Path::new("/data/check")), Path::new(&format!("/data/check.{mark}")));
}

#[test]
fn a_failing_run_runs_every_step_to_its_end_and_names_what_failed_without_the_tests_own_output() {
  let (dir, base) = checkout();
  let log = dir.path().join("check.log");
  let planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let checked = run_check(dir.path(), &planned, &log, &|_, step| {
    let command = &step.step.command;

    if command[1..] == ["log", &log.to_string_lossy()] {
      ran(1, "pass 2 · fail 1 · files 1\n\n1 failure(s) the log names:\n  numbers > counts\n")
    } else if command.iter().any(|word| word.contains("tsc")) {
      ran(2, "packages/util/numbers.ts(1,1): error TS2322: wrong\n")
    } else if step.tests {
      ran(1, "(fail) numbers > counts\nthe tests' own noise\n")
    } else {
      ran(0, "fine\n")
    }
  });

  assert_eq!(checked.code, 1);
  assert!(
    checked
      .lines
      .iter()
      .any(|line| line.starts_with("FAILED types") && line.contains("exit 2")),
    "{:?}",
    checked.lines
  );
  assert!(
    checked.lines.contains(&fill_shown(
      &SUITE.check.step,
      &[
        ("outcome", &SUITE.check.failed),
        ("name", &"types"),
        ("code", &2),
        ("ran", &1),
        ("waited", &0)
      ],
    )),
    "{:?}",
    checked.lines
  );
  assert!(
    checked
      .lines
      .contains(&"  packages/util/numbers.ts(1,1): error TS2322: wrong".to_owned()),
    "{:?}",
    checked.lines
  );
  assert!(
    checked.lines.iter().any(|line| line.starts_with("FAILED bun test")),
    "{:?}",
    checked.lines
  );
  assert!(checked.lines.contains(&"  numbers > counts".to_owned()), "{:?}", checked.lines);
  assert!(
    !checked.lines.iter().any(|line| line.contains("the tests' own noise")),
    "{:?}",
    checked.lines
  );
  assert!(std::fs::read_to_string(&log).unwrap().contains("the tests' own noise"));
}

// "a failed reading step ends the check before any step that runs part of the tree, and no test having run,
// no log is read"
#[test]
fn a_failed_reading_step_runs_no_step_of_the_tree() {
  let (dir, base) = checkout();
  let log = dir.path().join("check.log");
  let planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let checked = run_check(dir.path(), &planned, &log, &|_, step| {
    assert!(!step.step.heavy && !step.tests && step.name != "log", "{}", step.name);
    ran(1, "broken\n")
  });

  assert!(planned.steps.iter().any(|step| step.step.heavy), "{:?}", planned.steps);
  assert_eq!(checked.code, 1);
}

// A change refused before its check fails on what refused it, nothing run: a second reading could pass it.
#[test]
fn a_refused_plan_fails_saying_why_without_running_a_step() {
  let (dir, base) = checkout();
  let mut planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();

  planned.refuse(&repo(dir.path()), false, "held.txt:1: refused".to_owned());

  let checked = run_check(dir.path(), &planned, &dir.path().join("check.log"), &|_, step| {
    panic!("{} ran", step.name)
  });

  assert_eq!(checked.code, 1);
  assert!(checked.lines.contains(&"  held.txt:1: refused".to_owned()), "{:?}", checked.lines);
}

// Two tools checked by their manifest beside the packages: `shout`, whose check writes the folder it runs in
// into a file there, and `quiet`, whose manifest names no check.
fn with_tools(root: &Path) {
  let manifest = |name: &str, check: &str| {
    format!(
      "[tool]\nname = \"{name}\"\n{check}run = [\"python3\", \"{name}.py\"]\n\n[[entry]]\nname = \"{name}\"\ndescription = \"Says a text back.\"\n"
    )
  };

  for name in ["shout", "quiet"] {
    write(root, &format!("tools/{name}/{name}.py"), "print('said')\n");
  }

  write(root, "tools/shout/tool.toml", &manifest("shout", "check = 'pwd -P > checked'\n"));
  write(root, "tools/quiet/tool.toml", &manifest("quiet", ""));
}

#[test]
fn a_change_inside_a_tool_no_crate_or_package_holds_runs_its_manifest_s_check_in_its_folder_once() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_tools(root);

  let planned = plan(&repo(root), &files(&["tools/shout/shout.py", "tools/shout/tool.toml"])).unwrap();

  assert_eq!(names(&planned), [DeployStep::Quick.name(), "types", "tools/shout/ check"]);

  let step = planned.steps.last().unwrap();
  let placed = root.join("tools/shout");

  assert_eq!(step.step.dir, Path::new("tools/shout"));

  let done = run_step(root, step, &Stop::default());

  assert_eq!(done.code, 0, "{}", done.output);
  assert_eq!(
    std::fs::read_to_string(placed.join("checked")).unwrap().trim(),
    placed.canonicalize().unwrap().to_string_lossy()
  );
}

#[test]
fn a_tool_whose_manifest_names_no_check_fails_its_step_with_why() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_tools(root);

  let planned = plan(&repo(root), &files(&["tools/quiet/quiet.py"])).unwrap();
  let step = planned.steps.iter().find(|step| step.name == "tools/quiet/ check").unwrap();
  let done = run_step(root, step, &Stop::default());

  assert_ne!(done.code, 0);
  assert_eq!(
    done.output.trim(),
    fill_marks(&SUITE.file.no_tool_check, &[("manifest", "tool.toml"), ("key", "tool.check")])
  );
}

// A package whose folder holds a Python part beside it, `relay/server`, which it reads and checks by the
// command its own section declares.
fn with_package_check(root: &Path) {
  write(
    root,
    "package.json",
    r#"{ "name": "fixture", "workspaces": ["web", "packages/*", "relay/relay"] }"#,
  );
  write(
    root,
    "relay/relay/package.json",
    r#"{ "name": "relay", "bmo": { "reads": ["relay/server/**"], "check": "pwd -P > ../server/checked" } }"#,
  );
  write(root, "relay/relay/relay.ts", "export const relay = 1;\n");
  write(root, "relay/server/serve.py", "print('served')\n");
}

#[test]
fn a_change_a_package_owns_or_reads_runs_the_check_it_declares_inside_its_own_folder() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_package_check(root);

  let repo = repo(root);

  for (file, owed) in [
    ("relay/server/serve.py", true),
    ("relay/relay/relay.ts", true),
    ("packages/util/numbers.ts", false),
  ] {
    let planned = plan(&repo, &files(&[file])).unwrap();

    assert_eq!(names(&planned).contains(&"relay/relay/ check".to_owned()), owed, "{file}");
  }

  let planned = plan(&repo, &files(&["relay/server/serve.py"])).unwrap();
  let step = planned.steps.iter().find(|step| step.name == "relay/relay/ check").unwrap();
  let done = run_step(root, step, &Stop::default());

  assert_eq!(done.code, 0, "{}", done.output);
  assert_eq!(
    std::fs::read_to_string(root.join("relay/server/checked")).unwrap().trim(),
    root.join("relay/relay").canonicalize().unwrap().to_string_lossy()
  );
}

// Two projects of their own beside the workspace, each with its own manifest and lockfile: `site`, whose
// manifest names the check script, and `bare`, whose manifest names none.
fn with_projects(root: &Path) {
  write(
    root,
    "site/package.json",
    r#"{ "name": "site", "scripts": { "check": "tsc && bun test" } }"#,
  );
  write(root, "site/bun.lock", "{}\n");
  write(root, "site/page.ts", "export const page = 1;\n");
  write(root, "bare/package.json", r#"{ "name": "bare" }"#);
  write(root, "bare/bun.lock", "{}\n");
  write(root, "bare/page.ts", "export const page = 1;\n");
  git(root, &["add", "-A"]);
}

#[test]
fn a_change_inside_a_project_of_its_own_runs_its_check_script_there_and_only_that() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_projects(root);

  let planned = plan(&repo(root), &files(&["site/page.ts"])).unwrap();

  assert_eq!(names(&planned), [DeployStep::Quick.name(), "types", "site/ check"]);
  assert_eq!(planned.touched.projects.len(), 1);
  assert!(planned.touched.tests.is_empty());

  let step = planned.steps.last().unwrap();

  assert_eq!(step.step.command, ["bun", "run", "check"]);
  assert_eq!(step.step.dir, Path::new("site"));
  assert_eq!((step.step.lane, step.step.id.as_str()), (Some(Lane::Narrow), "site/ check"));
}

#[test]
fn a_change_to_a_path_a_project_declares_it_reads_runs_its_check_and_no_other_project_s() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_projects(root);
  write(
    root,
    "site/package.json",
    r#"{ "name": "site", "scripts": { "check": "tsc && bun test" }, "bmo": { "reads": ["docs/*.json"] } }"#,
  );
  write(root, "docs/api.json", "{}\n");
  git(root, &["add", "-A"]);

  let planned = plan(&repo(root), &files(&["docs/api.json"])).unwrap();

  assert_eq!(project_steps(&planned), [("site/ check".to_owned(), "site".to_owned())]);
}

#[test]
fn a_project_whose_manifest_names_no_check_script_fails_its_step_with_why() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_projects(root);

  let planned = plan(&repo(root), &files(&["bare/page.ts"])).unwrap();
  let step = planned.steps.iter().find(|step| step.name == "bare/ check").unwrap();
  assert_eq!(step.step.lane, None, "a step only saying why stands in no line");

  let done = run_step(root, step, &Stop::default());

  assert_ne!(done.code, 0);
  assert_eq!(done.output.trim(), fill_marks(&SUITE.file.no_check, &[("script", "check")]));
}

#[test]
fn a_narrowed_project_runs_its_static_script_and_then_the_tests_the_change_touches_there() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_projects(root);
  write(
    root,
    "site/package.json",
    r#"{ "name": "site", "scripts": { "check": "tsc && bun test", "types": "tsc" }, "bmo": {
      "tests": ["tests/**/*.test.ts"], "static": "types", "browser": ["tests/screen/*.test.ts"] } }"#,
  );
  write(root, "site/tests/page.test.ts", "import \"../page\";\n");
  write(root, "site/tests/more.test.ts", "import \"../page\";\n");
  write(root, "site/tests/screen/page.test.ts", "import \"../../page\";\n");
  write(root, "site/tests/other.test.ts", "console.log(0);\n");
  git(root, &["add", "-A"]);

  let planned = plan(&repo(root), &files(&["site/page.ts"])).unwrap();
  let own: Vec<(String, Vec<String>, bool)> = planned
    .steps
    .iter()
    .filter(|step| step.step.dir == Path::new("site"))
    .map(|step| (step.name.clone(), step.step.command.clone(), step.tests))
    .collect();
  let words = |all: &[&str]| all.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
  let inside =
    |name: String| format!("{name}{}", fill_shown(&SUITE.check.where_it_runs, &[("dir", &"site")]));
  let browser = [("language", "bun"), ("file", "tests/screen/page.test.ts")];

  assert_eq!(
    own,
    [
      ("site/ types".to_owned(), words(&["bun", "run", "types"]), false),
      (
        inside(fill_marks(&SUITE.file.tests_step, &[("language", "bun")])),
        words(&["bun", "test", "--timeout=120000", "./tests/more.test.ts", "./tests/page.test.ts"]),
        true
      ),
      (
        inside(fill_marks(&SUITE.file.browser_step, &browser)),
        words(&["bun", "test", "--timeout", "0", "./tests/screen/page.test.ts"]),
        true
      ),
    ]
  );
}

#[test]
fn a_narrowing_that_cannot_be_followed_fails_the_project_s_step_with_why() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_projects(root);

  let why = |declared: &str| {
    write(
      root,
      "site/package.json",
      &format!(r#"{{ "name": "site", "scripts": {{ "check": "bun test" }}, "bmo": {declared} }}"#),
    );

    let planned = plan(&repo(root), &files(&["site/page.ts"])).unwrap();
    let step = planned.steps.iter().find(|step| step.name == "site/ check").unwrap();
    let done = run_step(root, step, &Stop::default());

    assert_ne!(done.code, 0);
    done.output.trim().to_owned()
  };

  assert_eq!(
    why(r#"{ "tests": ["*.test.ts"], "static": "types" }"#),
    fill_marks(&SUITE.file.no_check, &[("script", "types")])
  );

  let unread = fill_marks(&SUITE.file.unread_narrowing, &[("why", "")]);

  assert!(why(r#"{ "tests": ["*.test.ts"] }"#).starts_with(&unread));
}

// The `site` project with a project of its own standing inside it, `site/client`, whose manifest names a
// check script of its own.
fn with_nested_project(root: &Path) {
  with_projects(root);
  write(
    root,
    "site/client/package.json",
    r#"{ "name": "site-client", "scripts": { "check": "bun test" } }"#,
  );
  write(root, "site/client/bun.lock", "{}\n");
  write(root, "site/client/screen.ts", "export const screen = 1;\n");
  git(root, &["add", "-A"]);
}

// The project check steps a change owes, each by its name and the folder it runs in.
fn project_steps(planned: &CheckPlan) -> Vec<(String, String)> {
  planned
    .steps
    .iter()
    .filter(|step| step.name.ends_with("/ check"))
    .map(|step| (step.name.clone(), step.step.dir.to_string_lossy().into_owned()))
    .collect()
}

#[test]
fn a_change_inside_a_nested_project_its_manifest_and_lockfile_among_it_runs_that_project_s_check_alone() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_nested_project(root);

  let planned = plan(
    &repo(root),
    &files(&["site/client/package.json", "site/client/bun.lock", "site/client/screen.ts"]),
  )
  .unwrap();

  assert_eq!(project_steps(&planned), [("site/client/ check".to_owned(), "site/client".to_owned())]);
}

#[test]
fn a_change_of_the_outer_project_outside_the_nested_one_runs_the_outer_project_s_check_alone() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_nested_project(root);

  let planned = plan(&repo(root), &files(&["site/page.ts"])).unwrap();

  assert_eq!(project_steps(&planned), [("site/ check".to_owned(), "site".to_owned())]);
}

#[test]
fn a_change_holding_paths_of_the_outer_and_the_nested_project_runs_both_checks() {
  let (dir, _) = checkout();
  let root = dir.path();

  with_nested_project(root);

  let planned = plan(&repo(root), &files(&["site/page.ts", "site/client/screen.ts"])).unwrap();

  assert_eq!(
    project_steps(&planned),
    [
      ("site/ check".to_owned(), "site".to_owned()),
      ("site/client/ check".to_owned(), "site/client".to_owned()),
    ]
  );
}

// A service's own checkout: a crate at the workspace's root, with its tests and their shared module, and a
// crate of its own folder it depends on; a TypeScript project of its own listing a package of its own
// workspace, whose check the declaration names; test files in a folder of their runner's configuration,
// loading that package by its name; and one declared step.
const SERVICE: &str = r#"
testbed = 0

[test]
languages = ["cargo", "bun"]

[projects]
check_script = "check:types"

[check]
quick = ["layout", "dependencies"]

[[check.step]]
id = "lint"
command = "cargo clippy --workspace --all-targets -- -D warnings"
lane = "wide"
"#;

fn service_checkout() -> tempfile::TempDir {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();

  for (path, text) in [
    ("testbed.toml", SERVICE),
    (
      "Cargo.toml",
      "[package]\nname = \"service\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\npart = { path = \"part\" }\n\n[workspace]\nmembers = [\"part\"]\n",
    ),
    ("src/lib.rs", "pub use part::one;\n"),
    (
      "tests/service.rs",
      "mod support;\n\n#[test]\nfn one() {\n  assert_eq!(support::one(), 1);\n}\n",
    ),
    ("tests/support/mod.rs", "pub fn one() -> u8 {\n  service::one()\n}\n"),
    ("docs/service.md", "# The service\n"),
    (
      "part/Cargo.toml",
      "[package]\nname = \"part\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    ),
    ("part/src/lib.rs", "pub fn one() -> u8 {\n  1\n}\n"),
    (
      "ts/package.json",
      r#"{ "name": "service-ts", "workspaces": ["agent"], "scripts": { "check:types": "tsc --noEmit" } }"#,
    ),
    ("ts/bun.lock", "{}\n"),
    ("ts/agent/package.json", r#"{ "name": "@service/agent" }"#),
    ("ts/agent/harness.ts", "export const harness = 1;\n"),
    ("ts/agent/pane.ts", "export const pane = 1;\n"),
    ("tests/ts/bunfig.toml", ""),
    ("tests/ts/setup.ts", "export const setUp = true;\n"),
    (
      "tests/ts/harness.test.ts",
      "import { harness } from \"@service/agent/harness\";\n\nconsole.log(harness);\n",
    ),
  ] {
    write(root, path, text);
  }

  git(root, &["init", "-q", "-b", "main"]);
  git(root, &["add", "-A"]);
  git(root, &["commit", "-qm", "base"]);

  dir
}

// "the checkout's own declaration is the only source of its checks: a change runs exactly the quick checks
// and the steps it declares, the crates the change marks, the root crate's included, the test files that
// load what it changed, and the declared check script of the project it reaches"
#[test]
fn a_service_checkout_s_change_runs_exactly_what_its_own_declaration_and_layout_owe() {
  let dir = service_checkout();
  let repo = repo(dir.path());
  let given = |file: &str| plan(&repo, &files(&[file])).unwrap();
  let quick = DeployStep::Quick.name();

  let format = DeployStep::CargoFormat.name();
  let lint = DeployStep::CargoLint.name();
  let own = OwnPackages::of(dir.path());

  // A path of the crate standing at the root and its tests' shared module are the root crate's own: the
  // workspace formatted and linted, the declared lint that only repeats it left out, and the crate tested.
  for file in ["src/lib.rs", "tests/support/mod.rs"] {
    let planned = given(file);

    assert_eq!(names(&planned), [quick, "lint", format, lint, "cargo test"], "{file}");
    assert_eq!(planned.steps[1].step.left_out, Some(LeftOut::Covered(DeployStep::CargoLint)), "{file}");
    assert_eq!(
      planned.steps[2..4].iter().map(|step| step.step.clone()).collect::<Vec<_>>(),
      [cargo_format(&own, None), cargo_lint(&own)],
      "{file}"
    );
    assert_eq!(planned.touched.checked_crates, ["service"], "{file}");
    assert_eq!(planned.touched.tested_crates, ["service"], "{file}");
    assert!(planned.touched.tests.is_empty(), "{file}");
  }

  // A document no code names owes no formatting or lint of the workspace; the change check still tests the
  // root crate holding it.
  let document = given("docs/service.md");

  assert_eq!(names(&document), [quick, "lint", "cargo test"]);
  assert_eq!(document.steps[1].step.left_out, None);
  assert_eq!(document.touched.tested_crates, ["service"]);

  let tested = given("src/lib.rs");

  assert!(
    tested
      .steps
      .last()
      .unwrap()
      .step
      .command
      .ends_with(&["-p".to_owned(), "service".to_owned()]),
    "{:?}",
    tested.steps.last().unwrap().step.command
  );

  // A crate of its own folder is tested itself, and the root crate depending on it is checked.
  let part = given("part/src/lib.rs");

  assert_eq!(part.touched.checked_crates, ["part", "service"]);
  assert_eq!(part.touched.tested_crates, ["part"]);

  // A module of the project's own workspace package reaches the test file loading it by the package's
  // name, run from its runner's folder, and the project's declared check script; no crate.
  let harness = given("ts/agent/harness.ts");

  assert_eq!(names(&harness), [quick, "lint", "bun test in tests/ts", "ts/ check:types"]);
  assert_eq!(harness.steps[1].step.left_out, None);
  assert_eq!(harness.touched.tests, ["tests/ts/harness.test.ts"]);
  assert!(harness.touched.checked_crates.is_empty());
  assert_eq!(harness.steps.last().unwrap().step.command, ["bun", "run", "check:types"]);
  assert_eq!(harness.steps.last().unwrap().step.dir, Path::new("ts"));

  // A module no test loads owes the project's check alone.
  assert_eq!(names(&given("ts/agent/pane.ts")), [quick, "lint", "ts/ check:types"]);

  // The runner's folder and its test files are the runner's, not the root crate's.
  for file in ["tests/ts/harness.test.ts", "tests/ts/setup.ts"] {
    assert!(given(file).touched.checked_crates.is_empty(), "{file}");
  }

  assert_eq!(given("tests/ts/harness.test.ts").touched.tests, ["tests/ts/harness.test.ts"]);
}

// "a declared step that only repeats them is left out ... its line is an `ok` line saying it was left out and
// which of the workspace check's steps covers it, with no wait and no run, and it counts as passed"
#[test]
fn a_declared_step_the_workspace_check_covers_is_never_run_and_says_so_as_passed() {
  let dir = service_checkout();
  let log = dir.path().join("check.log");
  let planned = plan(&repo(dir.path()), &files(&["src/lib.rs"])).unwrap();
  let checked = run_check(dir.path(), &planned, &log, &|_, step| {
    assert_ne!(step.name, "lint", "a covered step ran");
    ran(0, "fine\n")
  });
  let left_out =
    fill_shown(&SUITE.check.left_out, &[("name", &"lint"), ("by", &DeployStep::CargoLint.name())]);

  assert_eq!(checked.code, 0, "{:?}", checked.lines);
  assert!(left_out.starts_with("ok lint "), "{left_out}");
  assert_eq!(checked.lines.iter().filter(|line| **line == left_out).count(), 1, "{:?}", checked.lines);
  assert!(std::fs::read_to_string(&log).unwrap().contains(&left_out));
}

// "a crate whose only changed paths are its test files runs those tests alone, a step of its own for each test
// target they reach ... any other path of the crate ... runs the crate's tests whole"
#[test]
fn a_change_to_test_files_alone_runs_their_targets_and_modules_and_any_other_path_the_crate_whole() {
  let dir = service_checkout();
  let root = dir.path();

  write(
    root,
    "part/Cargo.toml",
    "[package]\nname = \"part\"\nversion = \"0.1.0\"\nedition = \"2024\"\nautotests = false\n\n[[test]]\nname = \"main\"\npath = \"tests/main.rs\"\n",
  );
  write(root, "part/tests/main.rs", "mod alpha;\nmod beta;\n");
  write(root, "part/tests/alpha.rs", "#[test]\nfn one() {\n  assert_eq!(part::one(), 1);\n}\n");
  write(
    root,
    "part/tests/beta.rs",
    "#[test]\nfn two() {\n  assert_eq!(part::one() + 1, 2);\n}\n",
  );

  let repo = repo(root);
  let given = |changed: &[&str]| plan(&repo, &files(changed)).unwrap();
  let last = |planned: &CheckPlan| planned.steps.last().unwrap().step.command.clone();

  // A module of the harness runs by its filter, two modules of one harness in one step.
  let one = given(&["part/tests/alpha.rs"]);

  assert_eq!(names(&one).last().unwrap(), "cargo test -p part --test main");
  assert!(last(&one).ends_with(&[
    "--test".to_owned(),
    "main".to_owned(),
    "--".to_owned(),
    "alpha::".to_owned()
  ]));

  let two = given(&["part/tests/alpha.rs", "part/tests/beta.rs"]);

  assert!(last(&two).ends_with(&["--".to_owned(), "alpha::".to_owned(), "beta::".to_owned()]));

  // The harness's own source runs it whole; so does a test target of a file of its own.
  assert!(last(&given(&["part/tests/main.rs"])).ends_with(&["--test".to_owned(), "main".to_owned()]));

  let own = given(&["tests/service.rs"]);

  assert_eq!(names(&own).last().unwrap(), "cargo test -p service --test service");
  assert!(last(&own).ends_with(&["--test".to_owned(), "service".to_owned()]));

  // A source of the crate beside its test file, and a helper of per-file targets, run the crate whole.
  let whole = given(&["part/tests/alpha.rs", "part/src/lib.rs"]);

  assert_eq!(names(&whole).last().unwrap(), "cargo test");
  assert!(last(&whole).ends_with(&["-p".to_owned(), "part".to_owned()]));
  assert_eq!(names(&given(&["tests/support/mod.rs"])).last().unwrap(), "cargo test");

  // A crate run whole and another by its targets are steps of their own.
  let both = given(&["src/lib.rs", "part/tests/beta.rs"]);

  assert_eq!(names(&both)[names(&both).len() - 2..], ["cargo test", "cargo test -p part --test main"]);
  assert_eq!(both.touched.tested_crates, ["part", "service"]);
}

#[test]
fn a_log_left_unnamed_is_one_file_per_run_of_a_checkout_under_the_data_root() {
  let data = Path::new("/data");
  let one = default_log(data, Path::new("/repos/a/sample"), 1_000);
  let other = default_log(data, Path::new("/repos/b/sample"), 1_000);

  assert_ne!(one, other);
  assert_eq!(one.parent(), Some(data.join("testbed").as_path()));
  assert!(one.file_name().unwrap().to_string_lossy().starts_with("check-sample-"));
  assert_ne!(default_log(data, Path::new("/repos/a/sample"), 2_000), one);
}

// "a test file runs where it ... is one a `[[test.reads]]` table names whose paths a changed path matches"
// (docs/checks.md, 「The change check」): a test that reads a folder by listing it names no import of it
#[test]
fn a_test_file_declared_to_read_a_changed_path_runs_though_it_imports_none() {
  let (dir, _) = checkout();
  let root = dir.path();

  write(
    root,
    "testbed.toml",
    &format!(
      "{DECLARED}\n[[test.reads]]\nfiles = [\"packages/*/labels.test.ts\"]\npaths = [\"docs/**\"]\n"
    ),
  );
  write(root, "docs/labels/list.md", "a label\n");

  let reached = plan(&repo(root), &files(&["docs/labels/list.md"])).unwrap();
  let elsewhere = plan(&repo(root), &files(&["notes.md"])).unwrap();

  assert_eq!(reached.touched.tests, ["packages/util/labels.test.ts"]);
  assert!(elsewhere.touched.tests.is_empty(), "{:?}", elsewhere.touched.tests);
}

// "a file the change took past the measure is told as a notice, which changes neither the verdict nor what the
// last lines are"
#[test]
fn a_file_grown_past_the_measure_is_told_and_fails_nothing() {
  let (dir, base) = checkout();
  let log = dir.path().join("check.log");
  let limit = MEASURES.numbers.file_lines;

  write(dir.path(), "packages/util/numbers.ts", &"export {};\n".repeat(limit + 1));

  let planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let notice = fill_shown(
    &MEASURES.words.grown_file,
    &[
      ("path", &"packages/util/numbers.ts"),
      ("lines", &(limit + 1)),
      ("before", &1),
      ("limit", &limit),
    ],
  );
  let passed = run_check(dir.path(), &planned, &log, &|_, _| ran(0, "fine\n"));

  assert_eq!(passed.code, 0, "{:?}", passed.lines);
  assert!(passed.lines.contains(&notice), "{:?}", passed.lines);
  assert_eq!(passed.lines.last().unwrap(), &fill_shown(&SUITE.check.log, &[("path", &log.display())]));
  assert!(std::fs::read_to_string(&log).unwrap().contains(&notice));

  let failed = run_check(dir.path(), &planned, &log, &|_, _| ran(1, "broken\n"));
  let at = |line: &str| failed.lines.iter().position(|one| one == line).unwrap();
  let kept = fill_shown(&SUITE.check.kept, &[("path", &kept_log(&log).display())]);

  assert!(at(&notice) < at(&kept), "{:?}", failed.lines);
  assert!(std::fs::read_to_string(kept_log(&log)).unwrap().contains(&notice));
}

// "the tests' time is told where every step passed, they took past the measure, and the steps timed before grew
// past the share allowed": nothing for a time that was already long, one with nothing to hold it to, or a
// failing check
#[test]
fn a_test_run_grown_past_the_measure_is_told_and_fails_nothing() {
  let (dir, base) = checkout();
  let log = dir.path().join("check.log");
  let mut planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let tests = planned.steps.iter().find(|step| step.tests).unwrap().name.clone();
  let limit = MEASURES.numbers.test_seconds;
  let took = |seconds: u64| format!("Ran 3 tests across 1 file. [{seconds}.00s]\n");
  let checked = |planned: &CheckPlan, code: i32| {
    run_check(dir.path(), planned, &log, &|_, step| {
      if let Some(heard) = step.step.heard.as_ref().filter(|_| step.tests) {
        heard.long(LongSeen {
          name: "store::waits".to_owned(),
          seconds: 240,
          since: None,
        });
      }

      if step.tests { ran(0, &took(limit * 2)) } else { ran(code, "fine\n") }
    })
  };
  let told = |checked: &bmo_testbed_suite::check::Checked| {
    checked.lines.iter().filter(|line| line.starts_with("notice: ")).count()
  };
  let unknown = checked(&planned, 0);

  assert_eq!(told(&unknown), 0, "{:?}", unknown.lines);
  assert_eq!(
    unknown.times,
    [StepTime {
      step: tests.clone(),
      took: Duration::from_secs(limit * 2),
      long_tests: Vec::new(),
    }]
  );

  planned.earlier.insert(tests.clone(), Duration::from_secs(limit * 2));
  assert_eq!(told(&checked(&planned, 0)), 0);

  planned.earlier.insert(tests.clone(), Duration::from_secs(limit));

  let grown = checked(&planned, 0);
  let slowest = fill_shown(
    &MEASURES.words.slow_step,
    &[("name", &tests), ("minutes", &format!("{:.1}", (limit * 2) as f64 / 60.0))],
  );

  assert_eq!(grown.code, 0, "{:?}", grown.lines);
  let named = fill_shown(&MEASURES.words.slow_test, &[("name", &"store::waits"), ("seconds", &240)]);
  let long = fill_shown(&MEASURES.words.slow_tests, &[("tests", &named)]);

  assert_eq!(told(&grown), 3, "{:?}", grown.lines);
  assert!(grown.lines.contains(&long), "{:?}", grown.lines);
  assert!(grown.lines.contains(&slowest), "{:?}", grown.lines);
  assert!(std::fs::read_to_string(&log).unwrap().contains(&slowest));
  assert_eq!(told(&checked(&planned, 1)), 0);
}

fn ground(paths: &[&str]) -> PassedGround {
  PassedGround {
    commit: "passed".to_owned(),
    paths: paths.iter().map(|path| (*path).to_owned()).collect(),
    ..PassedGround::default()
  }
}

fn cargo_tests(planned: &CheckPlan) -> Vec<String> {
  names(planned).into_iter().filter(|name| name.starts_with("cargo test")).collect()
}

// A change checked over a pass runs only what both the change and what moved since the pass reach, and a
// changed dependency owes a crate of the change whole.
#[test]
fn a_check_over_a_pass_runs_what_the_change_and_what_moved_since_both_reach() {
  let dir = service_checkout();
  let declaration = std::fs::read_to_string(dir.path().join("testbed.toml")).unwrap();
  let sources = "\n[[check.step]]\nid = \"sources\"\ncommand = \"true\"\nwhen = [\"src/**\"]\n";

  write(dir.path(), "testbed.toml", &format!("{declaration}{sources}"));

  let repo = repo(dir.path());
  let over = |changed: &[&str], moved: &PassedGround| {
    plan_over(
      &repo,
      &files(changed),
      SetAsking {
        ground: Some(moved),
        leave_browser: false,
      },
    )
    .unwrap()
  };
  let change = ["src/lib.rs"];

  // What the change's crate stands on moved, its test file beside it: the crate is tested whole.
  let below = over(&change, &ground(&["part/src/lib.rs", "tests/service.rs"]));

  assert_eq!(cargo_tests(&below), ["cargo test"]);
  assert_eq!(below.touched.tested_crates, ["service"]);

  // Only its test file moved: that target alone. Nothing of its moved: no crate test.
  assert_eq!(
    cargo_tests(&over(&change, &ground(&["tests/service.rs"]))),
    ["cargo test -p service --test service"]
  );
  assert!(cargo_tests(&over(&change, &ground(&["ts/agent/pane.ts"]))).is_empty());

  // Nothing moved runs nothing; a moved tree outside owes the change's Cargo steps, and a moved declaration
  // the whole change.
  assert!(over(&change, &ground(&[])).steps.is_empty());

  let trees = PassedGround {
    moved: Moved::All,
    ..ground(&[])
  };

  assert_eq!(cargo_tests(&over(&change, &trees)), ["cargo test"]);
  assert!(names(&over(&change, &trees)).contains(&"sources".to_owned()));
  assert_eq!(over(&change, &trees).touched.tested_crates, ["service"]);

  // What moved outside reaches no crate of the change: the lints and declared steps alone. It reaches its
  // crate: that crate's tests too.
  let reaching = |crates: &[&str]| PassedGround {
    moved: Moved::Reaching(crates.iter().map(|name| (*name).to_owned()).collect()),
    ..ground(&[])
  };
  let past = over(&change, &reaching(&[]));

  let lint = DeployStep::CargoLint.name().to_owned();

  assert!(cargo_tests(&past).is_empty());
  assert!(names(&past).contains(&lint), "{:?}", names(&past));
  assert!(names(&over(&change, &reaching(&["service"]))).contains(&lint));
  assert!(names(&past).contains(&"sources".to_owned()), "{:?}", names(&past));
  assert_eq!(cargo_tests(&over(&change, &reaching(&["service"]))), ["cargo test"]);

  let declared = over(&change, &ground(&["testbed.toml"]));

  // All but the first step, where a set's check runs the language check with the quick ones.
  assert_eq!(declared.steps[1..], plan(&repo, &files(&change)).unwrap().steps[1..]);

  // A browser file the pass left out is owed though nothing moved.
  let left = PassedGround {
    left: vec!["tests/ts/harness.test.ts".to_owned()],
    ..ground(&[])
  };

  assert_eq!(over(&change, &left).touched.tests, ["tests/ts/harness.test.ts"]);

  // Where only the commits under the change moved, a reached crate owes the test files the change wrote, none
  // where it wrote none; a moved dependency in another repository owes it whole.
  let rebased = PassedGround {
    rebased: true,
    ..ground(&["part/src/lib.rs"])
  };
  let tested = ["src/lib.rs", "tests/service.rs"];

  assert_eq!(cargo_tests(&over(&tested, &rebased)), ["cargo test -p service --test service"]);
  assert!(cargo_tests(&over(&change, &rebased)).is_empty());
  assert_eq!(cargo_tests(&over(&["src/lib.rs", "tests/support/mod.rs"], &rebased)), ["cargo test"]);

  let elsewhere = PassedGround {
    rebased: true,
    ..reaching(&["service"])
  };

  assert_eq!(cargo_tests(&over(&change, &elsewhere)), ["cargo test"]);
}

// The ground holds what differs from the passed commit, the working tree's own with it, and every path of the
// change the passed check did not read.
#[test]
fn a_pass_s_ground_holds_what_moved_since_it_and_what_it_never_read() {
  let (dir, base) = checkout();
  let root = dir.path();
  let passed = git(root, &["rev-parse", "HEAD"]);
  let paths = |pass_since: &str| {
    passed_ground(root, &base, &passed, pass_since, vec![], Outside::default())
      .unwrap()
      .paths
  };

  assert!(paths(&base).is_empty());
  assert_eq!(paths(&passed), ["packages/util/numbers.ts"]);

  write(root, "packages/other/other.ts", "export const two = 3;\n");

  assert_eq!(paths(&base), ["packages/other/other.ts"]);

  // Moved onto a later main, only that commit's path differs: a rebase, until the change's own path differs too.
  git(root, &["checkout", "-q", "--", "packages/other/other.ts"]);
  git(root, &["reset", "-q", "--hard", &base]);
  write(root, "packages/other/other.ts", "export const two = 5;\n");
  git(root, &["commit", "-qam", "main moved"]);

  let main = git(root, &["rev-parse", "HEAD"]);

  git(root, &["cherry-pick", &passed]);

  let rebased = || passed_ground(root, &main, &passed, &base, vec![], Outside::default()).unwrap().rebased;

  assert!(rebased());
  write(root, "packages/util/numbers.ts", "export const one = 4;\n");
  assert!(!rebased());
}

// A root lock the later check judged by its packages drops out of the ground's paths, unless the pass's change
// never covered it or a declaration reads it.
#[test]
fn a_judged_lock_stays_in_the_ground_only_where_the_pass_never_covered_it() {
  let (dir, base) = checkout();
  let root = dir.path();

  write(root, "Cargo.lock", "version = 4\n");
  git(root, &["add", "Cargo.lock"]);
  git(root, &["commit", "-qm", "a lock"]);

  let passed = git(root, &["rev-parse", "HEAD"]);
  let answered = Outside {
    moved: Moved::Nothing,
    lock_answered: true,
  };
  let paths = |pass_since: &str| {
    passed_ground(root, &base, &passed, pass_since, vec![], answered.clone()).unwrap().paths
  };

  assert!(paths(&passed).contains(&"Cargo.lock".to_owned()));

  write(root, "Cargo.lock", "version = 4\n# moved\n");

  assert!(!paths(&base).contains(&"Cargo.lock".to_owned()));

  let unjudged = Outside {
    moved: Moved::All,
    lock_answered: true,
  };
  let kept = passed_ground(root, &base, &passed, &base, vec![], unjudged).unwrap().paths;

  assert!(kept.contains(&"Cargo.lock".to_owned()));
  assert!(!lock_is_declared_read(&repo(root)));

  let declaration = std::fs::read_to_string(root.join("testbed.toml")).unwrap();

  write(
    root,
    "testbed.toml",
    &format!(
      "{declaration}\n[[check.step]]\nid = \"locked\"\ncommand = \"true\"\nwhen = [\"Cargo.lock\"]\n"
    ),
  );

  assert!(lock_is_declared_read(&repo(root)));
}

// A browser file left out gets no step and is named, the next check owes it though nothing moved, and the
// language check runs in a set's check whether or not it is declared.
#[test]
fn a_browser_file_left_out_is_named_and_owed_by_the_next_check() {
  let (dir, base) = checkout();
  let repo = repo(dir.path());
  let ask = files(&["packages/util/screen.test.ts", "packages/util/numbers.ts"]);
  let asked = |ground: Option<&PassedGround>, leave_browser: bool| {
    plan_over(
      &repo,
      &ask,
      SetAsking {
        ground,
        leave_browser,
      },
    )
    .unwrap()
  };
  let left = asked(None, true);

  assert_eq!(left.left, ["packages/util/screen.test.ts"]);
  assert!(!names(&left).iter().any(|name| name.contains("screen")), "{:?}", names(&left));

  let moved = PassedGround {
    left: left.left.clone(),
    ..ground(&[])
  };
  let next = asked(Some(&moved), false);

  assert!(next.left.is_empty());
  assert!(names(&next).iter().any(|name| name.contains("screen")), "{:?}", names(&next));
  assert_eq!(next.steps[0].step.command.last().map(String::as_str), Some("--language"), "{base}");
}

// Every file a lint or a build is configured by marks the workspace.
#[test]
fn a_change_to_a_lint_or_toolchain_file_alone_formats_and_lints_the_workspace() {
  let dir = service_checkout();
  let repo = repo(dir.path());

  for file in [".rustfmt.toml", "clippy.toml", ".clippy.toml", "rust-toolchain", "rust-toolchain.toml"] {
    let planned = plan(&repo, &files(&[file])).unwrap();

    assert!(names(&planned).contains(&DeployStep::CargoLint.name().to_owned()), "{file}");
  }
}

// A changed file the scratch checkout lacks is made, holding the test that fails.
fn run_twice(changed: &str, answers: &[(i32, &str)]) -> (Checked, usize, String, Vec<Vec<String>>) {
  let dir = service_checkout();

  if !dir.path().join(changed).exists() {
    write(dir.path(), changed, "#[test]\nfn saves() {}\n");
  }

  run_asked(dir.path(), &files(&[changed]), answers)
}

// The first cargo test step of the plan run alone, its runs answered in turn; what the check came to, how many
// runs it took, the lines of the flaky record and each run's command.
fn run_asked(
  root: &Path,
  ask: &CheckAsk,
  answers: &[(i32, &str)],
) -> (Checked, usize, String, Vec<Vec<String>>) {
  let data = tempfile::tempdir().unwrap();
  let mut planned = plan(&repo(root), ask).unwrap();

  planned.steps.retain(|step| step.name.starts_with("cargo test"));
  planned.steps.truncate(1);
  planned.flaky_record = Some(data.path().to_path_buf());

  let commands = std::cell::RefCell::new(Vec::new());
  let checked = run_check(root, &planned, &data.path().join("check.log"), &|_, step| {
    let mut commands = commands.borrow_mut();
    let (code, output) = answers[commands.len().min(answers.len() - 1)];

    commands.push(step.step.command.clone());
    ran(code, output)
  });
  let record = std::fs::read_to_string(data.path().join("testbed/suite-flaky.jsonl")).unwrap_or_default();
  let commands = commands.into_inner();

  (checked, commands.len(), record, commands)
}

const FAILED_ONCE: &str = "test saves ... FAILED\ntest reads ... ok\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\nerror: test failed, to rerun pass `-p part --lib`\nerror: 1 target failed:\n";
const PASSED: &str =
  "test saves ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n";

// A failed crate test runs once more by name: twice failed blocks, once failed passes and is written down,
// and nothing runs again where the failures cannot all be named or the change edits their test file.
#[test]
fn a_failed_crate_test_runs_once_more_by_name_and_no_other_failure_does() {
  let (checked, runs, record, commands) = run_twice("part/src/lib.rs", &[(101, FAILED_ONCE), (0, PASSED)]);

  assert_eq!((checked.code, runs), (0, 2), "{:?}", checked.lines);
  assert!(record.contains("saves"), "{record}");
  assert!(commands[0].contains(&"--no-fail-fast".to_owned()));
  assert!(commands[1].ends_with(&["--".to_owned(), "--exact".to_owned(), "saves".to_owned()]));

  let (checked, runs, record, _) = run_twice("part/src/lib.rs", &[(101, FAILED_ONCE)]);

  assert_eq!((checked.code, runs, record.as_str()), (1, 2, ""));

  // A second run that ran none of the names passed nothing.
  let none = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out\n";

  assert_eq!(run_twice("part/src/lib.rs", &[(101, FAILED_ONCE), (0, none)]).0.code, 1);

  // A build that failed, and a binary that ended with no result beside one that named its failure.
  let crashed = FAILED_ONCE.replace(
    "error: 1 target failed:",
    "error: test failed, to rerun pass `-p part --test main`\nerror: 2 targets failed:",
  );
  // A run ended partway, after one binary had named its failure, never writes Cargo's closing count.
  let killed = FAILED_ONCE.replace("error: 1 target failed:\n", "");

  for output in ["error[E0425]: cannot find value\n", crashed.as_str(), killed.as_str()] {
    assert_eq!(run_twice("part/src/lib.rs", &[(101, output), (0, PASSED)]).1, 1, "{output}");
  }

  let edited = FAILED_ONCE.replace("-p part --lib", "-p service --test service");

  assert_eq!(run_twice("tests/service.rs", &[(101, edited.as_str()), (0, PASSED)]).1, 1);

  // A target's own root file, `main.rs`, is that target's test file.
  for (file, package, target) in
    [("tests/sign_in/main.rs", "service", "sign_in"), ("part/tests/main.rs", "part", "main")]
  {
    let failed = FAILED_ONCE.replace("-p part --lib", &format!("-p {package} --test {target}"));

    assert_eq!(run_twice(file, &[(101, failed.as_str()), (0, PASSED)]).1, 1, "{file}");
    assert_eq!(run_twice("part/src/lib.rs", &[(101, failed.as_str()), (0, PASSED)]).1, 2, "{file}");
  }
}

// A scratch checkout with a harness of modules in the root crate and a file of the same name in another, all
// committed: the commit.
fn harness_checkout() -> (tempfile::TempDir, String) {
  let dir = service_checkout();
  let root = dir.path();

  for (path, text) in [
    ("tests/main.rs", "mod integration;\n\n#[test]\nfn direct() {}\n"),
    (MODULE, HARNESS_MODULE),
    ("tests/integration/alpha.rs", "#[test]\nfn saves() {}\n"),
    ("part/tests/main.rs", "mod integration;\n"),
    ("part/tests/integration/mod.rs", "mod alpha;\n"),
    ("part/tests/integration/alpha.rs", "#[test]\nfn saves() {}\n"),
  ] {
    write(root, path, text);
  }

  git(root, &["init", "-q", "-b", "main"]);
  git(root, &["add", "-A"]);
  git(root, &["commit", "-qm", "base"]);

  let base = git(root, &["rev-parse", "HEAD"]);

  (dir, base)
}

const MODULE: &str = "tests/integration/mod.rs";
const HARNESS_MODULE: &str =
  "mod alpha;\n\nfn helper() {}\n\n#[test]\nfn listed() {}\n\nmod inline {\n  #[test]\n  fn held() {}\n}\n";

// Over the harness checkout with `edits` written, how often the step ran when `test` of the service crate's
// `target` failed once.
fn runs_after(edits: &[(&str, &str)], target: &str, test: &str) -> usize {
  let (dir, base) = harness_checkout();

  for (path, text) in edits {
    write(dir.path(), path, text);
  }

  let failed = FAILED_ONCE
    .replace("test saves ...", &format!("test {test} ..."))
    .replace("-p part --lib", &format!("-p service {target}"));
  let passed = PASSED.replace("test saves ...", &format!("test {test} ..."));
  let ask = CheckAsk {
    since: Some(base),
    files: vec![],
  };
  let (_, runs, _, commands) = run_asked(dir.path(), &ask, &[(101, &failed), (0, &passed)]);

  if runs == 2 {
    assert!(commands[1].ends_with(&["--".to_owned(), "--exact".to_owned(), test.to_owned()]));
  }

  runs
}

#[test]
fn a_failed_test_the_change_did_not_edit_runs_once_more() {
  let listing = format!("mod beta;\n{HARNESS_MODULE}");
  let helper = HARNESS_MODULE.replace("fn helper() {}", "fn helper() -> u8 {\n  1\n}");
  let main = "mod beta;\nmod integration;\n\n#[test]\nfn direct() {}\n";
  let added = [(MODULE, listing.as_str()), ("tests/integration/beta.rs", "#[test]\nfn adds() {}\n")];
  let harness = "--test main";
  let saves = "integration::alpha::saves";

  assert_eq!(runs_after(&added, harness, saves), 2);
  assert_eq!(runs_after(&[("tests/main.rs", main)], harness, "direct"), 2);
  assert_eq!(runs_after(&[(MODULE, &helper)], harness, saves), 2);
  assert_eq!(
    runs_after(
      &[("part/tests/integration/alpha.rs", "#[test]\nfn saves() { }\n#[test]\nfn two() {}\n")],
      harness,
      saves
    ),
    2
  );
  // A file of the crate's `tests/` folder holds no test of its library.
  assert_eq!(
    runs_after(
      &[("tests/integration/alpha.rs", "#[test]\nfn saves() {\n  assert!(true);\n}\n")],
      "--lib",
      saves
    ),
    2
  );
}

#[test]
fn a_failed_test_the_change_edited_stands_on_its_first_run() {
  let edited = "#[test]\nfn saves() {\n  assert!(true);\n}\n";
  let listed = HARNESS_MODULE.replace("fn listed() {}", "fn listed() {\n  helper();\n}");
  let added = format!("mod beta;\n{HARNESS_MODULE}");
  let harness = "--test main";

  assert_eq!(
    runs_after(&[("tests/integration/alpha.rs", edited)], harness, "integration::alpha::saves"),
    1
  );
  assert_eq!(runs_after(&[(MODULE, &listed)], harness, "integration::listed"), 1);
  assert_eq!(runs_after(&[(MODULE, &listed)], harness, "integration::inline::held"), 1);
  assert_eq!(
    runs_after(
      &[(MODULE, &added), ("tests/integration/beta.rs", "#[test]\nfn adds() {}\n")],
      harness,
      "integration::beta::adds"
    ),
    1
  );

  // A file named as changed while it stands as it did counts as edited.
  let (dir, _) = harness_checkout();
  let failed = FAILED_ONCE
    .replace("test saves ...", "test integration::listed ...")
    .replace("-p part --lib", "-p service --test main");

  assert_eq!(run_asked(dir.path(), &files(&[MODULE]), &[(101, &failed), (0, PASSED)]).1, 1);
}

// What failed and why, and that it runs once more, stand in the log and are said before the second run starts.
#[test]
fn a_first_failure_is_logged_and_said_before_the_step_runs_once_more() {
  let panicked = FAILED_ONCE.replace(
    "test reads ... ok\n",
    "test reads ... ok\n\n---- saves stdout ----\nthread 'saves' panicked at part/src/lib.rs:4:3:\nsaved wrong\n",
  );

  // The second run is sent back where the first says it ran, to this machine where it names none.
  for (second, code, machine) in [((0, PASSED), 0, Some("machine-2")), ((101, panicked.as_str()), 1, None)]
  {
    let dir = service_checkout();
    let repo = repo(dir.path());
    let data = tempfile::tempdir().unwrap();
    let log = data.path().join("check.log");
    let mut planned = plan(&repo, &files(&["part/src/lib.rs"])).unwrap();

    planned.steps.retain(|step| step.name.starts_with("cargo test"));

    let name = planned.steps[0].name.clone();
    let said = std::cell::RefCell::new(Vec::<String>::new());
    let runs = std::cell::Cell::new(0);
    let checked = run_check_saying(
      dir.path(),
      &planned,
      &log,
      &|_, step| {
        runs.set(runs.get() + 1);

        if runs.get() == 1 {
          return TimedRun {
            machine: machine.map(str::to_owned),
            ..ran(101, &panicked)
          };
        }

        let back = machine.unwrap_or(LANES.placed.here.as_str()).to_owned();
        let words = step_words(&step.step, "tests", Lane::Wide);

        assert_eq!(
          step.step.env[step.step.env.len() - 2..],
          [(BACK_ON_VARIABLE.to_owned(), back), (NEXT_VARIABLE.to_owned(), "1".to_owned())]
        );
        assert!(
          !words.iter().any(|word| word.contains(BACK_ON_VARIABLE) || word.contains(NEXT_VARIABLE)),
          "{words:?}"
        );

        let mut marked = step.step.clone();

        marked.env.push((AHEAD_VARIABLE.to_owned(), "1".to_owned()));
        assert_eq!(step_words(&marked, "tests", Lane::Wide), words);

        let written = std::fs::read_to_string(&log).unwrap();
        let heard = said.borrow().join("\n");
        let once_more = fill_marks(
          &SUITE.again.once_more,
          &[
            ("mark", &SUITE.lines.mark),
            ("unit", &name),
            ("what", &fill_marks(&SUITE.again.tests, &[("names", "saves")])),
          ],
        );
        let first_failed = fill_shown(
          &SUITE.check.first_failed,
          &[
            ("name", &name),
            ("ran", &"1"),
            ("what", &fill_marks(&SUITE.again.tests, &[("names", "saves")])),
          ],
        );

        assert!(step.once_more);
        assert!(written.contains("saved wrong") && written.contains(&once_more), "{written}");
        assert!(heard.contains(&first_failed) && heard.contains("saved wrong"), "{heard}");
        ran(second.0, second.1)
      },
      &mut |line| said.borrow_mut().push(line.to_owned()),
    );

    assert_eq!((checked.code, runs.get()), (code, 2), "{:?}", checked.lines);
    assert_eq!(checked.lines, said.into_inner());
  }
}

// The check's test file steps alone over the two-package checkout, their runs answered in turn.
fn files_twice(changed: &[&str], answers: &[(i32, &str)]) -> (u8, Vec<Vec<String>>, String) {
  let (dir, _) = checkout();
  let repo = repo(dir.path());
  let data = tempfile::tempdir().unwrap();
  let mut planned = plan(&repo, &files(changed)).unwrap();

  planned.steps.retain(|step| step.tests);
  planned.flaky_record = Some(data.path().to_path_buf());

  let commands = std::cell::RefCell::new(Vec::new());
  let checked = run_check(dir.path(), &planned, &data.path().join("check.log"), &|_, step| {
    if !step.tests {
      return ran(0, "");
    }

    let mut commands = commands.borrow_mut();
    let (code, output) = answers[commands.len().min(answers.len() - 1)];

    commands.push(step.step.command.clone());
    ran(code, output)
  });
  let record = std::fs::read_to_string(data.path().join("testbed/suite-flaky.jsonl")).unwrap_or_default();

  (checked.code, commands.into_inner(), record)
}

// A failed browser file runs once more as it ran, and a failed step of several files only those its output
// names, where its counts add up; a test file the change edits is never run again.
#[test]
fn a_failed_test_file_runs_once_more_alone_unless_the_change_edits_it() {
  // The browser file is reached by the change to what it reads; both runs are its own command.
  let screen = "packages/util/screen.test.ts";
  let (code, commands, record) = files_twice(&["packages/util/screen.test.ts"], &[(1, ""), (0, "")]);

  assert_eq!((code, commands.len(), record.as_str()), (1, 1, ""), "{screen} edited");

  // Two files in one step: the failed one alone runs again.
  let two = ["packages/util/numbers.ts", "packages/other/other.ts"];
  let failed = "packages/util/numbers.test.ts:\n(fail) one\n\n 1 pass\n 1 fail\n";
  let (code, commands, record) = files_twice(&two, &[(1, failed), (0, "")]);

  assert_eq!((code, commands.len()), (0, 2), "{commands:?}");
  assert!(commands[1].iter().any(|word| word.ends_with("numbers.test.ts")), "{commands:?}");
  assert!(!commands[1].iter().any(|word| word.ends_with("other.test.ts")), "{commands:?}");
  assert!(record.contains("numbers.test.ts"), "{record}");

  // A failure the counts hold beyond the named lines leaves nothing to narrow to.
  let more = "packages/util/numbers.test.ts:\n(fail) one\n\n 1 pass\n 2 fail\n";

  assert_eq!(files_twice(&two, &[(1, more), (0, "")]).1.len(), 1);
}

#[test]
fn a_failed_browser_file_runs_once_more_as_it_ran() {
  let (dir, _) = checkout();
  let repo = repo(dir.path());
  let data = tempfile::tempdir().unwrap();
  let ask = files(&["packages/util/screen.test.ts"]);
  let mut planned = plan(&repo, &ask).unwrap();

  planned.steps.retain(|step| step.tests);
  planned.flaky_record = Some(data.path().to_path_buf());
  // Reached by the change and not edited by it.
  planned.changed = vec!["packages/util/numbers.ts".to_owned()];

  let commands = std::cell::RefCell::new(Vec::new());
  let checked = run_check(dir.path(), &planned, &data.path().join("check.log"), &|_, step| {
    if !step.tests {
      return ran(0, "");
    }

    let mut commands = commands.borrow_mut();

    commands.push(step.step.command.clone());
    ran(i32::from(commands.len() == 1), "")
  });
  let commands = commands.into_inner();
  let record = std::fs::read_to_string(data.path().join("testbed/suite-flaky.jsonl")).unwrap();

  assert_eq!((checked.code, commands.len()), (0, 2), "{:?}", checked.lines);
  assert_eq!(commands[0], commands[1]);
  assert!(record.contains("screen.test.ts"), "{record}");
}

// What the narrowed recheck holds after main moved. A change in a dependency with main moved in its dependent is
// compiled over the dependent and tests neither, as a whole check of the change would not either.
#[test]
fn a_recheck_after_main_moved_reaches_what_could_break_together() {
  let dir = service_checkout();
  let repo = repo(dir.path());
  let over = |changed: &[&str], moved: &[&str]| {
    let moved = ground(moved);
    let set = SetAsking {
      ground: Some(&moved),
      leave_browser: false,
    };

    plan_over(&repo, &files(changed), set).unwrap()
  };

  // One crate, two of its files.
  assert_eq!(over(&["part/src/lib.rs"], &["part/src/other.rs"]).touched.tested_crates, ["part"]);
  // The change in the dependent, main in what it stands on.
  assert_eq!(over(&["src/lib.rs"], &["part/src/lib.rs"]).touched.tested_crates, ["service"]);

  // The change in the dependency, main in the dependent: the dependent is compiled over it, and no tests are
  // owed that a whole check of the change would not owe.
  let above = over(&["part/src/lib.rs"], &["src/lib.rs"]);

  assert_eq!(above.touched.checked_crates, ["service"]);
  assert!(above.touched.tested_crates.is_empty());
  assert!(above.partial);

  // A new edge is read off the tree as it stands: a member that comes to stand on a moved crate is tested.
  let manifest = |dependencies: &str| {
    let text =
      format!("[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{dependencies}");

    write(dir.path(), "other/Cargo.toml", &text);
  };
  let root = std::fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();

  write(
    dir.path(),
    "Cargo.toml",
    &root.replace("members = [\"part\"]", "members = [\"part\", \"other\"]"),
  );
  write(dir.path(), "other/src/lib.rs", "pub fn two() -> u8 {\n  2\n}\n");
  manifest("");

  let apart = over(&["other/src/lib.rs"], &["part/src/lib.rs"]);

  assert!(apart.touched.tested_crates.is_empty(), "{:?}", apart.touched);

  manifest("\n[dependencies]\npart = { path = \"../part\" }\n");

  let joined = over(&["other/src/lib.rs"], &["part/src/lib.rs"]);

  assert_eq!(joined.touched.tested_crates, ["other"]);

  let change = ["src/lib.rs"];
  let unnarrowed = SetAsking {
    ground: None,
    leave_browser: false,
  };
  let whole = plan_over(&repo, &files(&change), unnarrowed).unwrap().steps;

  for moved in ["Cargo.lock", "Cargo.toml", "rust-toolchain.toml", ".cargo/config.toml", "testbed.toml"] {
    let planned = over(&change, &[moved]);

    assert_eq!(planned.steps, whole, "{moved}");
    assert!(!planned.partial, "{moved}");
  }

  assert!(over(&change, &[]).partial);
}

#[test]
fn a_step_missing_a_program_is_not_run_rather_than_failed_and_a_failure_beside_it_fails_the_check() {
  let dir = tempfile::tempdir().unwrap();
  let root = dir.path();

  write(
    root,
    "testbed.toml",
    "testbed = 0\n\n[[check.step]]\nid = \"native\"\ncommand = \"true\"\nprograms = [\"sample-absent-program\"]\n\n[[check.step]]\nid = \"types\"\ncommand = \"test ! -e broken\"\n",
  );
  git(root, &["init", "-q", "-b", "main"]);
  git(root, &["add", "-A"]);
  git(root, &["commit", "-qm", "base"]);

  let planned = plan(&repo(root), &CheckAsk::default()).unwrap();
  let log = root.join("check.log");
  let check = || run_check(root, &planned, &log, &|root, step| run_step(root, step, &Stop::default()));
  let unrun = check();

  assert_eq!(unrun.code, NOT_RUN_EXIT_CODE);
  assert_eq!(unrun.unrun, ["native"]);
  assert!(!unrun.lines.iter().any(|line| line.starts_with("FAILED")), "{:?}", unrun.lines);
  assert!(
    unrun.lines.iter().any(|line| line.contains("sample-absent-program")),
    "{:?}",
    unrun.lines
  );

  write(root, "broken", "");

  let failed = check();

  assert_eq!(failed.code, 1);
  assert_eq!(failed.failed, ["types"]);
}

#[test]
fn a_step_that_failed_on_a_runner_is_named_with_the_address_of_its_run() {
  let (dir, base) = checkout();
  let planned = plan(
    &repo(dir.path()),
    &CheckAsk {
      since: Some(base),
      files: vec![],
    },
  )
  .unwrap();
  let url = "https://example.org/run/7";
  let said = fill_shown(&RUNNERS.words.failed_there, &[("code", &101), ("url", &url)]);
  let checked = run_check(dir.path(), &planned, &dir.path().join("check.log"), &|_, step| {
    if step.tests { ran(101, &format!("{said}\n")) } else { ran(0, "fine\n") }
  });
  let tests = &planned.steps.iter().find(|step| step.tests).unwrap().name;
  let there = |failed: &str| fill_shown(&RUNNERS.words.step_there, &[("failed", &failed), ("url", &url)]);
  let words = &SUITE.check;
  let line = fill_shown(
    &words.step,
    &[("outcome", &words.failed), ("name", tests), ("code", &101), ("ran", &1), ("waited", &0)],
  );

  assert!(checked.lines.contains(&there(&line)), "{:?}", checked.lines);
  assert_eq!(checked.failed, [there(tests)]);
}

// The plan is sent to another machine as it stands, so the build directory is set only where a step starts.
#[test]
fn a_rust_projects_step_is_planned_with_no_build_path_and_builds_only_what_changed() {
  let (dir, _) = checkout();
  let root = dir.path();

  write(
    root,
    "testbed.toml",
    "testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n\n[projects]\npaths = [\"desk\"]\n",
  );
  write(
    root,
    "desk/package.json",
    "{ \"name\": \"desk\", \"scripts\": { \"check\": \"cargo build\" } }\n",
  );
  write(
    root,
    "desk/Cargo.toml",
    "[package]\nname = \"desk\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nleaf = { path = \"leaf\" }\n\n[workspace]\n",
  );
  write(root, "desk/src/lib.rs", "");
  write(
    root,
    "desk/leaf/Cargo.toml",
    "[package]\nname = \"leaf\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
  );
  write(root, "desk/leaf/src/lib.rs", "");
  git(root, &["add", "-A"]);
  git(root, &["commit", "-qm", "a project of its own in Rust"]);

  let planned = plan(&repo(root), &files(&["desk/src/lib.rs"])).unwrap();
  let mut step = planned.steps.iter().find(|step| step.name == "desk/ check").unwrap().clone();

  assert!(step.step.env.iter().all(|(name, _)| name != "CARGO_TARGET_DIR"), "{:?}", step.step.env);
  // Run where it stands, so the test waits in no lane of the machine's.
  step.step.lane = None;

  let first = run_step(root, &step, &Stop::default());

  assert_eq!(first.code, 0, "{}", first.output);
  assert!(first.output.contains("Compiling leaf"), "{}", first.output);
  git(root, &["clean", "-qfdx"]);

  let second = run_step(root, &step, &Stop::default());

  assert_eq!(second.code, 0, "{}", second.output);
  assert!(!second.output.contains("Compiling"), "{}", second.output);
  assert!(!root.join("desk/target").exists());
  std::fs::remove_dir_all(checkout_target_dir(&repo(root).root)).unwrap();
}
