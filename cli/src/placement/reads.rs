//! What a repository's declaration has its checks read outside its checkout, said once for every way the checks
//! are sent.

use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::expansion::normalize;
use bmo_testbed_suite::quick::shared_versions::shared_checkout;

use super::laid;

/// The trees its tests read by a path no manifest names, each at the path it is named by, a link among them,
/// since the tests read that path; one that does not stand beside the checkout refuses.
pub fn sibling_trees(declaration: &Declaration, checkout: &Path) -> Result<Vec<PathBuf>, String> {
  declaration
    .test
    .sibling_trees
    .iter()
    .map(|sibling| {
      let named = checkout.join(sibling);

      std::fs::canonicalize(&named).map_err(|why| {
        fill_marks(
          &LANES.placed.sibling_absent,
          &[("tree", &sibling.to_string_lossy()), ("why", &why.to_string())],
        )
      })?;

      Ok(normalize(&named))
    })
    .collect()
}

/// The shared versions the declaration names, by that name and the checkout this machine's registry finds; a
/// copy a close's bench laid, which holds no git, stands for the repository it was copied from.
pub fn shared_repository(
  declaration: &Declaration,
  env: &Env,
) -> Result<Option<(String, Repository)>, String> {
  let Some(shared) = &declaration.check.shared_versions else {
    return Ok(None);
  };
  let mut there = shared_checkout(&shared.repository, env)?;
  let records = laid::read(&there.root);

  if let Some((at, from)) = laid::source_of(&records, &there.root) {
    let within = there.root.strip_prefix(at).map_err(|why| why.to_string())?;

    there = Repository::read(&from.join(within)).map_err(|refusal| refusal.0)?;
  }

  Ok(Some((shared.repository.clone(), there)))
}
