//! The live releases of the registry's checkouts, one for each deploy tree, read afresh at each call so a
//! repository put live meanwhile is read by its new release.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::turn::Env;

use crate::deployment::DeployPlaces;

/// One live release: the repository's name, its deploy tree and what the release declares.
pub struct LiveRelease {
  pub name: String,
  pub tree: PathBuf,
  pub declaration: Declaration,
}

/// What the checkouts given have live; a declaration that does not read is told to `unreadable` and left out.
pub fn live_releases(
  checkouts: &[PathBuf],
  env: &Env,
  unreadable: &mut dyn FnMut(&Path, &str),
) -> Vec<LiveRelease> {
  let mut trees = BTreeSet::new();
  let mut live = Vec::new();

  for checkout in checkouts {
    let repository = match Repository::read(checkout) {
      Ok(repository) => repository,
      Err(why) => {
        unreadable(&checkout.join(&DECLARATION.file), &why.0);
        continue;
      }
    };
    // A repository that deploys nothing has no live release.
    let Ok(places) = DeployPlaces::of(&repository, env) else {
      continue;
    };

    if !trees.insert(places.deploy_dir.clone()) {
      continue;
    }

    let file = places.deploy_dir.join(&DECLARATION.file);
    let read = match std::fs::read_to_string(&file) {
      Ok(text) => Declaration::parse(&file.to_string_lossy(), &text).map_err(|refusal| refusal.0),
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
      Err(error) => Err(error.to_string()),
    };

    match read {
      Ok(declaration) => live.push(LiveRelease {
        name: declaration.name.clone().unwrap_or_else(|| repository.name()),
        tree: places.deploy_dir,
        declaration,
      }),
      Err(why) => unreadable(&file, &why),
    }
  }

  live
}
