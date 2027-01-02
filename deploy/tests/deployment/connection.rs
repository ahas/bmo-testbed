//! A gate and a build the connection to the other machine breaks under: tried again, failing the stage that keeps
//! breaking, and a build that fails there not tried again.

use super::*;

// The line naming the machine whose connection broke, as the placed gate says it.
const BROKE: &str = "the connection to machine-2 broke";

// A gate on another machine whose connection breaks under its gate and under its build the number of times given
// before each answers: the gate passing, the build bringing a binary back. How many times each was asked.
#[derive(Default)]
struct Breaking {
  gate_breaks: usize,
  build_breaks: usize,
  gates: Cell<usize>,
  builds: Cell<usize>,
}

impl Gate for Breaking {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    let asked = self.gates.get();

    self.gates.set(asked + 1);
    GateOutcome {
      passed: asked >= self.gate_breaks,
      broken: asked < self.gate_breaks,
      reason: if asked < self.gate_breaks { BROKE.to_owned() } else { String::new() },
      ..GateOutcome::default()
    }
  }

  fn build(&self, ask: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    let asked = self.builds.get();

    self.builds.set(asked + 1);

    if asked < self.build_breaks {
      return Some(Err(GateFault::Broken(BROKE.to_owned())));
    }

    std::fs::create_dir_all(ask.built).unwrap();
    std::fs::write(ask.built.join("app"), "built elsewhere").unwrap();
    Some(Ok(there("machine-2".to_owned())))
  }
}

// A gate on another machine that passes and whose build there fails with Cargo's own code.
struct FailsBuildThere;

impl Gate for FailsBuildThere {
  fn pass(&self, _: &GateAsk<'_>) -> GateOutcome {
    GateOutcome {
      passed: true,
      ..GateOutcome::default()
    }
  }

  fn build(&self, _: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    Some(Err(GateFault::Failed {
      code: Some(101),
      said: "it ran on machine-2 in the bench".to_owned(),
    }))
  }
}

// An ask whose work on the gate's machine is tried as many times as pauses are given plus one, no pause waiting.
fn retrying(pauses: usize) -> DeployAsk {
  DeployAsk {
    retry: vec![Duration::ZERO; pauses],
    ..DeployAsk::default()
  }
}

// The line saying the work is tried again: the try about to begin of every try there is.
fn retried(work: &str, next: usize, tries: usize) -> String {
  fill_marks(
    &DEPLOY.run.retrying,
    &[
      ("said", BROKE),
      ("work", work),
      ("seconds", "0"),
      ("next", &next.to_string()),
      ("tries", &tries.to_string()),
    ],
  )
}

// "where the connection breaks under one ... the deployment then says so on a line naming the machine, the work and
// the pause, waits the pause, and runs that work again from its bench: the whole gate, or the build with its
// read-back"
#[test]
fn a_gate_and_a_build_the_connection_breaks_under_are_tried_again_and_the_commit_goes_live() {
  let scene = Scene::over_an_outside_tree();
  let hands = Hands::default();
  let gate = Breaking {
    gate_breaks: 1,
    build_breaks: 2,
    ..Breaking::default()
  };
  let code = scene.run_with(&retrying(3), &gate, &hands, &scene.env());

  assert_eq!(code, 0, "{}", said(&hands));
  assert_eq!((gate.gates.get(), gate.builds.get()), (2, 3));
  assert_eq!(std::fs::read_to_string(scene.at("live/deploy/bin/app")).unwrap(), "built elsewhere");

  let lines = said(&hands);

  for line in [
    retried(&DEPLOY.run.gate_work, 2, 4),
    retried("cargo release build", 2, 4),
    retried("cargo release build", 3, 4),
  ] {
    assert!(lines.contains(&line), "{line}\n{lines}");
  }
}

// "Once the tries are spent, the stage fails naming the connection: the machine and how many tries running it
// broke on"
#[test]
fn a_connection_that_keeps_breaking_fails_the_stage_naming_it() {
  let lost = fill_marks(&DEPLOY.run.connection_lost, &[("said", BROKE), ("tries", "3")]);

  let scene = Scene::new();
  let hands = Hands::default();
  let gate = Breaking {
    gate_breaks: usize::MAX,
    ..Breaking::default()
  };
  let code = scene.run_with(&retrying(2), &gate, &hands, &scene.env());
  let head = must(&["rev-parse", "HEAD"], &scene.source);
  let failed = fill_marks(&DEPLOY.run.gate_failed, &[("commit", &head[..12]), ("reason", &lost)]);

  assert_eq!(code, 1, "{}", said(&hands));
  assert_eq!(gate.gates.get(), 3);
  assert!(said(&hands).contains(&failed), "{failed}\n{}", said(&hands));
  assert!(!scene.deploy_dir().exists(), "{}", said(&hands));

  let scene = Scene::over_an_outside_tree();
  let hands = Hands::default();
  let gate = Breaking {
    build_breaks: usize::MAX,
    ..Breaking::default()
  };
  let code = scene.run_with(&retrying(2), &gate, &hands, &scene.env());
  let unbuilt =
    fill_marks(&DEPLOY.run.build_unfinished, &[("step", "cargo release build"), ("said", &lost)]);

  assert_eq!(code, 1, "{}", said(&hands));
  assert_eq!(gate.builds.get(), 3);
  assert!(said(&hands).contains(&unbuilt), "{unbuilt}\n{}", said(&hands));
  assert!(!scene.deploy_dir().exists(), "{}", said(&hands));
}

// "A failure of the work's own is not tried again: ... a build that fails, ends its stage at once with its own exit
// code, as the build's line names it"
#[test]
fn a_build_that_fails_there_is_not_tried_again_and_names_its_own_exit_code() {
  let scene = Scene::over_an_outside_tree();
  let hands = Hands::default();
  let code = scene.run_with(&retrying(3), &FailsBuildThere, &hands, &scene.env());
  let failed = fill_marks(
    &DEPLOY.run.build_failed,
    &[
      ("step", "cargo release build"),
      ("code", "101"),
      ("said", "it ran on machine-2 in the bench"),
    ],
  );

  assert_eq!(code, 1, "{}", said(&hands));
  assert!(said(&hands).contains(&failed), "{failed}\n{}", said(&hands));
  assert!(!said(&hands).contains("trying again"), "{}", said(&hands));
}
