//! The settings files a commit declares (docs/deploy.md, 「What the deploy run does, in order」): judged before the
//! gate, written before the backup, and what is bound to a binary restarted onto them. The hand is a stand-in
//! reading a line of its own for each thing to answer.

use bmo_testbed_deploy::settings::{SettingsAsk, SettingsSaid};

use super::*;

fn stand_in(ask: &SettingsAsk<'_>) -> Result<SettingsSaid, String> {
  let mut said = SettingsSaid::default();

  for line in ask.declared.lines() {
    if let Some(why) = line.strip_prefix("# refuse ") {
      said.refused.push(why.to_owned());
    } else if let Some(warning) = line.strip_prefix("# warn ") {
      said.warnings.push(warning.to_owned());
    } else if let Some(file) = line.strip_prefix("# file ") {
      let file = PathBuf::from(file);

      if file.exists() {
        continue;
      }

      if ask.write {
        std::fs::write(&file, "written").unwrap();
        said.written.push(file);
      } else {
        said.stands.push(file);
      }
    }
  }

  Ok(said)
}

fn asking() -> DeployAsk {
  DeployAsk {
    settings: Some(stand_in),
    ..DeployAsk::default()
  }
}

// The scene with a unit bound to the binary beside its `bot` service.
fn bound_scene() -> Scene {
  let scene = Scene::new();

  scene.write(
    "units/side.service",
    "[Service]\nExecStart=%h/live/deploy/bin/app\n\n[Install]\nX-BMO-Deploy=binary\n",
  );
  scene.push("a unit bound to the binary");
  scene
}

// A commit declaring the file the stand-in writes, an env link to it and a step before the flip reading it.
fn declaring_a_file(scene: &Scene) -> PathBuf {
  let file = scene.at("data/new.env");
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write("install.toml", &format!("# file {}\n", file.display()));
  scene.write(
    "testbed.toml",
    &declared.replace("test -f bin/app", "test -f new.env").replace(
      "[deploy.backup]",
      "[[deploy.env_links]]\nlink = \"new.env\"\ntarget = \"new.env\"\n\n[deploy.backup]",
    ),
  );
  scene.push("declare a settings file");
  file
}

fn restarts(hands: &Hands, unit: &str) -> usize {
  let asked = format!("restart {unit}");

  hands.systemctl.borrow().iter().filter(|line| **line == asked).count()
}

#[test]
fn a_file_that_cannot_be_filled_stops_the_deployment_before_the_gate() {
  let scene = Scene::new();

  scene.write("install.toml", "# refuse env/new.env cannot be written\n");
  scene.push("a file that cannot be filled");

  let hands = Hands::default();
  let gate = Footed::on("any");

  assert_eq!(scene.run_with(&asking(), &gate, &hands, &scene.env()), 2, "{}", said(&hands));
  assert!(said(&hands).contains("env/new.env cannot be written"), "{}", said(&hands));
  assert_eq!(gate.ran.get(), 0);
  assert!(!scene.deploy_dir().exists());
  assert!(hands.systemctl.borrow().iter().all(|line| !line.starts_with("restart ")));
}

#[test]
fn a_file_left_unwritten_is_warned_of_and_the_commit_goes_live() {
  let scene = Scene::new();

  scene.write("install.toml", "# warn env/old.env is absent\n");
  scene.push("an old file that stands nowhere");

  let hands = Hands::default();

  assert_eq!(scene.run_with(&asking(), &Told(true), &hands, &scene.env()), 0, "{}", said(&hands));
  assert_eq!(said(&hands).matches("env/old.env is absent").count(), 1, "{}", said(&hands));
}

#[test]
fn a_new_file_is_written_before_the_flip_and_a_unit_with_its_binary_unchanged_is_restarted() {
  let scene = bound_scene();
  let first = Hands::default();

  assert_eq!(scene.run_with(&asking(), &Told(true), &first, &scene.env()), 0, "{}", said(&first));

  let file = declaring_a_file(&scene);
  let hands = Hands::default();

  assert_eq!(scene.run_with(&asking(), &Told(true), &hands, &scene.env()), 0, "{}", said(&hands));
  assert!(file.exists());
  assert_eq!(restarts(&hands, "side.service"), 1, "{:?}", hands.systemctl.borrow());
}

#[test]
fn a_rollback_restarts_the_units_that_were_restarted_onto_a_new_file() {
  let scene = bound_scene();
  let first = Hands::default();

  assert_eq!(scene.run_with(&asking(), &Told(true), &first, &scene.env()), 0, "{}", said(&first));

  declaring_a_file(&scene);

  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write("testbed.toml", &declared.replace("command = \"touch ", "command = \"false && touch "));
  scene.push("a step after the health that fails");

  let hands = Hands::default();

  assert_eq!(scene.run_with(&asking(), &Told(true), &hands, &scene.env()), 1, "{}", said(&hands));
  assert_eq!(restarts(&hands, "side.service"), 2, "{:?}", hands.systemctl.borrow());
}
