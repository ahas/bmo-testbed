//! `testbed/deploy_history` and the two entries that refuse to change it (docs/deploy.md, 「The deploy history:
//! `deploy_history`」): the machine's deployments read from the testbed's record as `deploy history` prints them,
//! and every change refused, since the record is the system's and nobody may change it.

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_deploy::history::{history_lines, none_line};
use bmo_testbed_record::Record;
use serde::Deserialize;
use serde_json::Value;

use crate::deployment::{Ground, filled, shaped};
use bmo_app_call::Answer;

/// The arguments `testbed/deploy_history`'s schema states.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryArguments {
  #[serde(default)]
  pub repository: Option<String>,
  #[serde(default)]
  pub limit: Option<usize>,
}

/// The arguments read off a call, or why they do not read.
pub fn read_history_arguments(arguments: &Value) -> Result<HistoryArguments, String> {
  // A call handed no arguments at all reads every repository's.
  let arguments = if arguments.is_null() { &Value::Object(serde_json::Map::new()) } else { arguments };
  let read: HistoryArguments = shaped(arguments)?;

  filled(&[("repository", read.repository.as_ref())])?;
  Ok(read)
}

/// The deployments the record holds, newest first, one a line; an error where the record cannot be read.
pub fn history(arguments: &HistoryArguments, ground: &Ground) -> Answer {
  let repository = arguments.repository.as_deref();
  let read = Record::open_file(&ground.record())
    .and_then(|record| history_lines(&record, repository, arguments.limit));

  match read {
    Ok(lines) if lines.is_empty() => Answer::text(none_line(repository)),
    Ok(lines) => Answer::text(lines.join("\n")),
    Err(why) => Answer::refusal(fill_marks(&VERBS.history.unread, &[("why", &why)])),
  }
}

/// A change asked of the history by the word given, `set` or `remove`: refused whatever it is handed.
pub fn unchanged(asked: &str) -> Answer {
  Answer::refusal(fill_marks(&VERBS.history.unchanged, &[("asked", asked)]))
}
