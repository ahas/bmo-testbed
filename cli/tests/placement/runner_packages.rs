//! The packages a runner installs for a plan's programs and a declaration's list (docs/boundary.md, 「`runner-packages`」).

use bmo_testbed_cli::runner::{Plan, PlanTestbed, PlanTools};

use crate::stand::{ran, testbed};

const INDEX: &str = "suite: noble
component: main
arch: amd64


name: stand-utils
version: 1
commands: stand-render,stand-probe

name: stand-other
version: 1
commands: stand-twice,a,b,sh

name: stand-twice
version: 1
commands: stand-twice
";

const DECLARED: &str = "testbed = 0\n[test]\npackages = [\"stand-twice\", \"libstand-dev\"]\n";

#[test]
fn a_runner_installs_the_listed_packages_of_the_programs_it_lacks_and_nothing_else() {
  let dir = tempfile::tempdir().unwrap();
  let programs = [
    "stand-render",
    "stand-probe",
    "stand-twice",
    "sh",
    "stand-unlisted",
    "a;b",
    "$(a)",
    "-oAPT=a",
  ];
  let plan = Plan {
    testbed: PlanTestbed {
      commit: "0".repeat(40),
      release: "https://example.org/bmo-testbed".to_owned(),
    },
    repositories: Vec::new(),
    main: "services/main".to_owned(),
    cache: "key".to_owned(),
    tools: PlanTools {
      rust: "1.0.0".to_owned(),
      bun: "1.0.0".to_owned(),
    },
    programs: programs.map(str::to_owned).to_vec(),
    browsers: Vec::new(),
    jobs: Vec::new(),
    keep: Vec::new(),
    holds: false,
  };

  std::fs::write(dir.path().join("plan.json"), serde_json::to_string(&plan).unwrap()).unwrap();
  std::fs::write(dir.path().join("index"), INDEX).unwrap();
  std::fs::write(dir.path().join("testbed.toml"), DECLARED).unwrap();

  let done = ran(&mut testbed(
    dir.path(),
    &dir.path().join("data"),
    &[
      "runner-packages",
      "--plan",
      "plan.json",
      "--index",
      "index",
      "--declaration",
      "testbed.toml",
    ],
  ));
  let listed = "stand-utils\nstand-twice\nlibstand-dev\n";

  assert_eq!((done.code, done.out.as_str()), (0, listed), "{}", done.err);
}
