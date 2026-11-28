//! A repository's deployment taken off the machine it runs on (docs/deploy.md, 「Taking a repository off:
//! `deploy remove`」): the live release's removal steps, the unit links into the deploy tree, and the deploy
//! tree, planned by default and made only when asked.

use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::{Declaration, Phase, Repository};
use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;

use crate::deployment::DeployPlaces;
use crate::remove::remove_tree;
use crate::run::{Ran, shell_words};
use crate::tree::unit_links;

/// One act of a removal, in the order it is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
  /// A removal step of the live release, run from it.
  Step {
    id: String,
    command: String,
    cwd: PathBuf,
  },
  /// A unit link into the deploy tree: the unit stopped and disabled, then the link taken away.
  Unit { name: String, link: PathBuf },
  /// The service manager reloaded once the units are gone.
  Reload,
  /// The deploy root and everything under it.
  Tree { path: PathBuf },
}

impl Act {
  /// The act as its plan line names it.
  pub fn line(&self) -> String {
    let said = &DEPLOY.removal;

    match self {
      Act::Step { id, command, .. } => fill_marks(&said.step, &[("id", id), ("command", command.trim())]),
      Act::Unit { name, .. } => fill_marks(&said.unit, &[("name", name)]),
      Act::Reload => said.reload.clone(),
      Act::Tree { path } => fill_marks(&said.tree, &[("path", &path.to_string_lossy())]),
    }
  }
}

/// How a removal reaches the machine: a command run to its end in a directory, and a line said.
pub trait RemovalHands {
  fn run(&self, words: &[String], cwd: &Path) -> Ran;
  fn say(&self, line: &str);
}

/// The live release's declaration, or none where no live release stands; a declaration that does not read is
/// said and none.
pub fn live_declaration(places: &DeployPlaces, hands: &dyn RemovalHands) -> Option<Declaration> {
  if !places.deploy_dir.join(&DECLARATION.file).is_file() {
    hands.say(&fill_marks(&DEPLOY.removal.no_live, &[("path", &places.deploy_dir.to_string_lossy())]));
    return None;
  }

  match Repository::read(&places.deploy_dir) {
    Ok(repo) => Some(repo.declaration),
    Err(refusal) => {
      hands.say(&refusal.to_string());
      None
    }
  }
}

/// The acts a removal makes: the live declaration's removal steps, then every unit link into the deploy tree, a
/// reload where any was, and the deploy root where it stands.
pub fn acts(places: &DeployPlaces, live: Option<&Declaration>) -> Vec<Act> {
  let steps = live.into_iter().flat_map(|declaration| {
    declaration
      .deploy
      .steps
      .iter()
      .filter(|step| step.phase == Phase::Removal)
      .map(|step| Act::Step {
        id: step.id.clone(),
        command: step.command.clone(),
        cwd: places.deploy_dir.clone(),
      })
  });
  let units: Vec<Act> = unit_links(&places.unit_dir)
    .into_iter()
    .filter(|link| link.target.starts_with(&places.deploy_root))
    .map(|link| Act::Unit {
      link: places.unit_dir.join(&link.name),
      name: link.name,
    })
    .collect();
  let reload = (!units.is_empty()).then_some(Act::Reload);
  let tree = places.deploy_root.exists().then(|| Act::Tree {
    path: places.deploy_root.clone(),
  });

  steps.chain(units).chain(reload).chain(tree).collect()
}

/// The acts said, and made where `yes` asks it; the code the removal ends with: 0 once every act ran, a step that
/// failed among them, and 1 where the guarded removal refused the deploy root.
pub fn remove(acts: &[Act], yes: bool, places: &DeployPlaces, hands: &dyn RemovalHands) -> u8 {
  let said = &DEPLOY.removal;
  let mut code = 0;

  for act in acts {
    let shown = if yes { &said.doing } else { &said.planned };

    hands.say(&fill_marks(shown, &[("act", &act.line())]));

    if yes && !made(act, places, hands) {
      code = 1;
    }
  }

  if yes {
    hands.say(&fill_marks(&said.done, &[("data", &places.data_root.to_string_lossy())]));
  } else {
    hands.say(&said.planned_only);
  }

  code
}

// One act made; false only where the deploy root was refused, since every other failure is said and passed over.
fn made(act: &Act, places: &DeployPlaces, hands: &dyn RemovalHands) -> bool {
  let said = &DEPLOY.removal;

  match act {
    Act::Step { id, command, cwd } => {
      let ran = hands.run(&shell_words(command), cwd);

      if !ran.ok {
        let code = ran.code.map_or_else(|| "-".to_owned(), |code| code.to_string());

        hands.say(&fill_marks(&said.step_failed, &[("id", id), ("code", &code), ("said", &ran.out)]));
      }

      true
    }
    Act::Unit { name, link } => {
      let ran = hands.run(&systemctl(&["disable", "--now", name]), &places.source);
      let why = if ran.ok { unlink(link).err() } else { Some(ran.out) };

      if let Some(why) = why {
        hands.say(&fill_marks(&said.unit_failed, &[("name", name), ("said", &why)]));
      }

      true
    }
    Act::Reload => {
      hands.run(&systemctl(&["daemon-reload"]), &places.source);
      true
    }
    Act::Tree { path } => match remove_tree(path, &places.data_root) {
      Ok(()) => true,
      Err(why) => {
        hands.say(&fill_marks(&said.tree_refused, &[("why", &why)]));
        false
      }
    },
  }
}

// A command on the user's own service manager.
fn systemctl(args: &[&str]) -> Vec<String> {
  ["systemctl", "--user"]
    .into_iter()
    .chain(args.iter().copied())
    .map(str::to_owned)
    .collect()
}

// A unit link taken away; one already gone is no fault.
fn unlink(link: &Path) -> Result<(), String> {
  match std::fs::remove_file(link) {
    Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(why.to_string()),
    _ => Ok(()),
  }
}
