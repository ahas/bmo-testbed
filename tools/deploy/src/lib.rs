//! The testbed's hosted deploy tool (docs/deploy.md, 「The hosted deploy tool」; docs/boundary.md, 「The
//! hosted deploy tool」): the tool host hands it one call of one of its entries, and it acts through the deploy
//! verb from outside the harness the session stands in: a commit put live and waited out, every repository's
//! waiting main put live, a waiting deployment cancelled, a repository taken back to a release that still stands,
//! or the deploy history read, and what came of it answered.

mod call;
mod cancel;
mod checkout;
mod deployment;
mod following;
mod history;
mod rollback;
mod waiting;

use bmo_testbed_core::policy::deploy_tool::DEPLOY_TOOL;
use bmo_testbed_core::policy::fill_marks;
use serde_json::{Value, json};

pub use bmo_app_call::{Answer, Asked, Content, Handed};
pub use call::read_handed;
pub use cancel::{CancelArguments, cancel, read_cancel_arguments};
pub use checkout::{find_checkout, same_name};
pub use deployment::{
  Arguments, Begun, DATA_ROOT_VARIABLE, Followed, Ground, HARNESS_VARIABLE, PLACED, Start, TESTBED, deploy,
  deploy_taken_up, outcome, read_arguments, recorded, release_testbed, start, started, unit_of,
};
pub use following::{Course, newest, of_commit, of_repository};
pub use history::{HistoryArguments, history, read_history_arguments, unchanged};
pub use rollback::{RollbackArguments, read_rollback_arguments, rollback};
pub use waiting::{WaitingArguments, deploy_waiting, deploy_waiting_taken_up, read_waiting_arguments};

// One entry's call answered: its arguments read, then acted on, or why they do not read.
fn answered<T>(
  arguments: &Value,
  read: fn(&Value) -> Result<T, String>,
  act: impl FnOnce(&T) -> Answer,
) -> Answer {
  match read(arguments) {
    Ok(arguments) => act(&arguments),
    Err(why) => Answer::refusal(why),
  }
}

/// What a request is answered with on standard output, or why it is answered with none: a kind the tool
/// does not serve, which the host takes as a failed call.
pub fn answer(handed: &Handed<Option<Value>>, ground: &Ground) -> Result<Value, String> {
  let said = &DEPLOY_TOOL.lines;
  let entries = &DEPLOY_TOOL.entries;

  match &handed.asked {
    Asked::Call {
      entry,
      arguments,
      first_asked_at,
    } => {
      let first_asked_at = first_asked_at
        .map(i64::try_from)
        .transpose()
        .map_err(|why| fill_marks(&said.request, &[("why", &why.to_string())]))?;
      // Who marks a deployment first or cancels one is the session's holder, as its record names it.
      let ground = Ground {
        asker: handed
          .session
          .as_ref()
          .and_then(|record| record["holderName"].as_str())
          .map(str::to_owned),
        ..ground.clone()
      };
      let ground = &ground;
      let answer =
        match entry.as_str() {
          asked if asked == entries.deploy => answered(arguments, read_arguments, |read| {
            match first_asked_at.filter(|_| !read.dry_run.unwrap_or(false) && !read.attach.unwrap_or(false))
            {
              Some(since) => deploy_taken_up(read, since, ground),
              None => deploy(read, ground),
            }
          }),
          asked if asked == entries.waiting => answered(arguments, read_waiting_arguments, |read| {
            match first_asked_at.filter(|_| !read.dry_run.unwrap_or(false)) {
              Some(since) => deploy_waiting_taken_up(read, since, ground),
              None => deploy_waiting(read, ground),
            }
          }),
          asked if asked == entries.cancel => {
            answered(arguments, read_cancel_arguments, |read| cancel(read, ground))
          }
          asked if asked == entries.rollback => {
            answered(arguments, read_rollback_arguments, |read| rollback(read, ground))
          }
          asked if asked == entries.history => {
            answered(arguments, read_history_arguments, |read| history(read, ground))
          }
          asked if asked == entries.history_set => unchanged("set"),
          asked if asked == entries.history_remove => unchanged("remove"),
          asked => Answer::refusal(fill_marks(
            &said.other_entry,
            &[("ours", &entries.all().join(", ")), ("asked", asked)],
          )),
        };

      serde_json::to_value(answer).map_err(|why| why.to_string())
    }
    Asked::ResourcesList => Ok(json!({ "resources": [] })),
    Asked::ResourcesRead { .. } => Ok(json!({ "error": said.no_resources })),
    Asked::Other => Err(said.other_kind.clone()),
  }
}
