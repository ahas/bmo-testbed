//! Going back to an earlier release (docs/deploy.md, 「Going back: `deploy rollback`」) with no gate or build, and
//! what refuses it.

use super::*;

// Going back (docs/deploy.md, 「Going back: `deploy rollback`」): a repository whose declaration builds two
// binaries, `app` saying the version and `side` the same in every commit, each run by a unit of its own.
impl Scene {
  fn with_two_binaries(database: &str) -> Self {
    let scene = Self::empty();

    scene.write(
      "units/app.service",
      "[Service]\nExecStart=%h/live/deploy/bin/app\n\n[Install]\nX-BMO-Deploy=bot\n",
    );
    scene.write(
      "units/side.service",
      "[Service]\nExecStart=%h/live/deploy/bin/side\n\n[Install]\nX-BMO-Deploy=binary\n",
    );
    scene.declare_two("v1", database);
    scene.push("first");
    scene
  }

  // The declaration of the two binaries, `app` saying `version`, with the `[test.database]` given beneath it.
  fn declare_two(&self, version: &str, database: &str) {
    self.write(
      "testbed.toml",
      &format!(
        r#"testbed = 0
name = "sample"

[build]
binaries = ["app", "side"]

[[build.step]]
id = "make"
command = "mkdir -p target/release && printf 'echo {version}\n' > target/release/app && printf 'echo side\n' > target/release/side"

[deploy]
root = "{live}"
data_root = "{data}"
health = "true"

[deploy.backup]
{database}"#,
        live = self.at("live").display(),
        data = self.at("data").display(),
      ),
    );
  }

  // A deployment of the head, on a clock that moves only while it waits.
  fn put_live(&self, hands: &Hands) -> u8 {
    self.run_paused_through(
      &DeployAsk {
        record: Some(self.at("testbed-data")),
        ..DeployAsk::default()
      },
      &Told(true),
      hands,
    )
  }

  // `deploy rollback` to the commit given, its gate one that would fail were it asked.
  fn go_back(&self, commit: &str, hands: &Hands) -> u8 {
    self.run_paused_through(
      &DeployAsk {
        record: Some(self.at("testbed-data")),
        commit: Some(commit.to_owned()),
        message: Some("the newer release breaks".to_owned()),
        no_check: true,
        rollback: Some(DeploymentRollback {
          by: "tester".to_owned(),
          why: "the newer release breaks".to_owned(),
        }),
        ..DeployAsk::default()
      },
      &Told(false),
      hands,
    )
  }

  fn live_commit(&self) -> String {
    read_deploy_record(&self.at("live/deployed.json")).unwrap().commit
  }
}

// "takes a repository back to a release that still stands: without a build when the release is whole, moving
// every unit of the repository together ... recorded in the deployment history as rollback with who asked and why"
#[test]
fn a_repository_goes_back_to_its_whole_release_with_no_gate_or_build_every_unit_restarted_and_recorded() {
  let scene = Scene::with_two_binaries("");
  let first = must(&["rev-parse", "HEAD"], &scene.source).trim().to_owned();

  assert_eq!(scene.put_live(&Hands::default()), 0);
  scene.declare_two("v2", "");
  let second = scene.push("second");
  assert_eq!(scene.put_live(&Hands::default()), 0);

  let back = Hands::default();

  assert_eq!(scene.go_back(&first, &back), 0, "{}", said(&back));

  let release = release_dir(&scene.deploy_dir(), &first);

  assert_eq!(
    std::fs::canonicalize(scene.deploy_dir()).unwrap(),
    std::fs::canonicalize(&release).unwrap()
  );
  assert_eq!(std::fs::read_to_string(release.join("bin/app")).unwrap(), "echo v1\n");
  assert!(
    said(&back).contains("so it is flipped onto as it stands, with no build"),
    "{}",
    said(&back)
  );
  assert!(!said(&back).contains("prepared"), "{}", said(&back));

  let written = read_deploy_record(&scene.at("live/deployed.json")).unwrap();

  assert_eq!(
    (written.commit.as_str(), written.rolled_back_from.as_str()),
    (first.as_str(), second.as_str())
  );

  // The unchanged `side` binary is restarted with `app`, so nothing keeps running from the release left.
  let systemctl = back.systemctl.borrow();

  for asked in ["restart app", "restart side.service"] {
    assert!(systemctl.iter().any(|one| one == asked), "{asked}: {systemctl:?}");
  }

  let progress =
    read_deploy_progress(std::fs::read_to_string(scene.at("live/deploy-progress.json")).ok().as_deref())
      .unwrap();

  assert!(
    !progress
      .plan
      .iter()
      .any(|stage| matches!(stage, Stage::Check | Stage::Tree | Stage::Build)),
    "{:?}",
    progress.plan
  );

  let record = Record::open(&scene.at("testbed-data")).unwrap();
  let deployment = record
    .deployments(&PageQuery::default())
    .unwrap()
    .items
    .into_iter()
    .find(|one| one.rollback.is_some())
    .unwrap();

  assert_eq!(deployment.commit.as_deref(), Some(first.as_str()));
  assert_eq!(
    deployment.rollback,
    Some(DeploymentRollback {
      by: "tester".to_owned(),
      why: "the newer release breaks".to_owned(),
    })
  );
  assert_eq!(scene.events().last().unwrap()["detail"]["rollback"]["by"], "tester");

  let log = std::fs::read_to_string(scene.at("live/deployed.log")).unwrap();

  assert!(
    log.lines().last().is_some_and(|line| line
      .ends_with(&format!("rollback from {} by tester: the newer release breaks", short(&second)))),
    "{log}"
  );
}

// A release that went live once is gone back to though its commit stands outside main.
#[test]
fn a_repository_goes_back_to_a_release_of_a_commit_outside_main() {
  let scene = Scene::with_two_binaries("");

  assert_eq!(scene.put_live(&Hands::default()), 0);
  scene.declare_two("v2", "");
  must(&["commit", "--quiet", "-am", "outside main"], &scene.source);
  let outside = must(&["rev-parse", "HEAD"], &scene.source);
  let worded = DeployAsk {
    record: Some(scene.at("testbed-data")),
    local_commit: true,
    ..DeployAsk::default()
  };

  assert_eq!(scene.run_paused_through(&worded, &Told(true), &Hands::default()), 0);
  must(&["reset", "--quiet", "--hard", "origin/main"], &scene.source);
  scene.declare_two("v3", "");
  scene.push("third");
  assert_eq!(scene.put_live(&Hands::default()), 0);

  let back = Hands::default();

  assert_eq!(scene.go_back(&outside, &back), 0, "{}", said(&back));
  assert_eq!(scene.live_commit(), outside);
}

// "A rolled-back repository stays where it was taken, a later flush or waiting deployment laying only a newer
// commit, never the pre-rollback one"
#[test]
fn a_repository_taken_back_lays_only_a_commit_newer_than_the_one_it_left() {
  let scene = Scene::with_two_binaries("");
  let first = must(&["rev-parse", "HEAD"], &scene.source).trim().to_owned();

  assert_eq!(scene.put_live(&Hands::default()), 0);
  scene.declare_two("v2", "");
  let second = scene.push("second");
  assert_eq!(scene.put_live(&Hands::default()), 0);
  assert_eq!(scene.go_back(&first, &Hands::default()), 0);

  let again = Hands::default();

  assert_eq!(scene.put_live(&again), 2, "{}", said(&again));
  assert!(
    said(&again).contains(&format!(
      "{} is not laid down: a rollback took the repository back to {} from {}",
      short(&second),
      short(&first),
      short(&second)
    )),
    "{}",
    said(&again)
  );
  assert_eq!(scene.live_commit(), first);

  scene.declare_two("v3", "");
  let third = scene.push("third");

  assert_eq!(scene.put_live(&Hands::default()), 0);

  let written = read_deploy_record(&scene.at("live/deployed.json")).unwrap();

  assert_eq!((written.commit.as_str(), written.rolled_back_from.as_str()), (third.as_str(), ""));
}

// "a release that stands no more is refused, naming the ones that still stand"
#[test]
fn going_back_to_a_release_that_stands_no_more_is_refused_naming_the_ones_that_still_stand() {
  let scene = Scene::with_two_binaries("");
  let first = must(&["rev-parse", "HEAD"], &scene.source).trim().to_owned();

  assert_eq!(scene.put_live(&Hands::default()), 0);
  scene.declare_two("v2", "");
  let second = scene.push("second");
  assert_eq!(scene.put_live(&Hands::default()), 0);
  std::fs::remove_dir_all(release_dir(&scene.deploy_dir(), &first)).unwrap();

  let back = Hands::default();

  assert_eq!(scene.go_back(&first, &back), 2, "{}", said(&back));
  assert!(
    said(&back).contains(&format!(
      "{} has no release that still stands, so nothing is taken back; the releases that still stand: {} (live)",
      short(&first),
      short(&second)
    )),
    "{}",
    said(&back)
  );
  assert_eq!(scene.live_commit(), second);
  assert!(back.systemctl.borrow().is_empty(), "{:?}", back.systemctl.borrow());
}

// "refuses, naming which, when the release being left carried a store migration the older release cannot read
// unless the store declared it safe"
#[test]
fn going_back_past_a_migration_the_older_release_cannot_read_is_refused_until_it_is_declared_safe() {
  let database = "\n[test.database]\nmigrations = [\"migrations/*.sql\"]\nmigrate = \"true\"\n";
  // A first release live, then a second adding two migrations, its store declaring `safe` beneath it.
  let left_with_migrations = |safe: &str| {
    let scene = Scene::with_two_binaries(database);
    let first = must(&["rev-parse", "HEAD"], &scene.source).trim().to_owned();

    assert_eq!(scene.put_live(&Hands::default()), 0);
    scene.write("migrations/002.sql", "alter table notes add column tag text;\n");
    scene.write("migrations/003.sql", "create table tags (name text);\n");
    scene.declare_two("v2", &format!("{database}{safe}"));
    let second = scene.push("second");
    assert_eq!(scene.put_live(&Hands::default()), 0);
    (scene, first, second)
  };
  let (scene, first, second) = left_with_migrations("");
  let refused = Hands::default();

  assert_eq!(scene.go_back(&first, &refused), 2, "{}", said(&refused));
  assert!(
    said(&refused).contains(&format!(
      "{}, the release being left, carries store migrations {} cannot read: migrations/002.sql, migrations/003.sql;",
      short(&second),
      short(&first)
    )),
    "{}",
    said(&refused)
  );
  assert_eq!(scene.live_commit(), second);

  let (scene, first, _) =
    left_with_migrations("rollback_safe = [\"migrations/002.sql\", \"migrations/003.sql\"]\n");
  let back = Hands::default();

  assert_eq!(scene.go_back(&first, &back), 0, "{}", said(&back));
  assert_eq!(scene.live_commit(), first);
}
