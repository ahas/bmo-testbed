//! One call of `testbed/deploy_rollback` (docs/deploy.md, 「A repository taken back: `deploy_rollback`」): the
//! arguments read, the checkout found, `deploy rollback` run outside the harness the session stands in, and the
//! deployment it started followed to what came of it, as `testbed/deploy` follows one.

use serde::Deserialize;
use serde_json::Value;

use crate::deployment::{Ground, Start, deployed_from, filled, hexadecimal, shaped, started};
use bmo_app_call::Answer;

/// The arguments `testbed/deploy_rollback`'s schema states.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackArguments {
  pub repository: String,
  pub commit: String,
  pub why: String,
  /// Why the rollback waits on no hold, where it does not.
  #[serde(default)]
  pub urgent: Option<String>,
}

/// The arguments read off a call, or why they do not read.
pub fn read_rollback_arguments(arguments: &Value) -> Result<RollbackArguments, String> {
  let read: RollbackArguments = shaped(arguments)?;

  filled(&[
    ("repository", Some(&read.repository)),
    ("commit", Some(&read.commit)),
    ("why", Some(&read.why)),
    ("urgent", read.urgent.as_ref()),
  ])?;
  hexadecimal(&read.commit)?;
  Ok(read)
}

/// One call: the repository taken back to the release of the commit from the checkout the registry names for it,
/// who asked it the session's holder, and what came of it.
pub fn rollback(arguments: &RollbackArguments, ground: &Ground) -> Answer {
  let (repo, places) = match deployed_from(&arguments.repository, ground) {
    Ok(found) => found,
    Err(answer) => return answer,
  };
  let commit = arguments.commit.trim();
  let mut verb = ground.command(&ground.testbed);

  verb
    .args([
      "deploy".to_owned(),
      "rollback".to_owned(),
      format!("--commit={commit}"),
      format!("--why={}", arguments.why.trim()),
    ])
    .args(arguments.urgent.as_deref().map(|why| format!("--urgent={}", why.trim())))
    .args(ground.asker.as_deref().map(|asker| format!("--by={asker}")))
    .current_dir(&repo.root);

  let start: Start = started(verb, false, commit, &places, ground);

  start.through_holds(arguments.urgent.is_some()).answer(ground)
}
