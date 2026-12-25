//! `testbed/deploy_cancel` (docs/deploy.md, 「A waiting deployment cancelled: `deploy_cancel`」): the waiting
//! deployment of a repository and commit found by its ticket, cancelled through the deploy verb's `deploy cancel`
//! outside the harness the session stands in, and its unit waited on until it has ended.

use bmo_testbed_core::policy::deploy_tool::DEPLOY_TOOL;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_deploy::line::{DeployLine, RootTurn, left_for, waiting_ticket};
use bmo_testbed_record::Record;
use serde::Deserialize;
use serde_json::Value;

use crate::deployment::{Ground, deployed_from, filled, hexadecimal, shaped, still_active, what_it_said};
use crate::following::newest;
use bmo_app_call::Answer;

/// The arguments `testbed/deploy_cancel`'s schema states.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelArguments {
  pub repository: String,
  pub commit: String,
  pub why: String,
}

/// The arguments read off a call, or why they do not read.
pub fn read_cancel_arguments(arguments: &Value) -> Result<CancelArguments, String> {
  let read: CancelArguments = shaped(arguments)?;

  filled(&[
    ("repository", Some(&read.repository)),
    ("commit", Some(&read.commit)),
    ("why", Some(&read.why)),
  ])?;
  hexadecimal(&read.commit)?;
  Ok(read)
}

/// One call: the waiting deployment cancelled, and whether it ended cancelled or had begun first.
pub fn cancel(arguments: &CancelArguments, ground: &Ground) -> Answer {
  let said = &DEPLOY_TOOL.lines;
  let (repo, places) = match deployed_from(&arguments.repository, ground) {
    Ok(found) => found,
    Err(answer) => return answer,
  };
  let repository = repo.name();
  let commit = arguments.commit.trim();
  let why = arguments.why.trim();
  let line = DeployLine::under(&ground.data_root()).lock;
  let turn = RootTurn::under(&places.deploy_root).lock;
  // The deploy root's turn is read first: a deployment that took this commit while it waited in the line stands
  // there under the commit too, and the one cancelled is the deployment that asked for it.
  let Some(unit) = waiting_ticket(&[&turn, &line], &repository, commit).and_then(|ticket| ticket.unit)
  else {
    // A commit a call left for a deployment already standing is carried by that one.
    if let Some(carrier) = left_for(&turn, commit) {
      return Answer::refusal(fill_marks(
        &said.cancel_carried,
        &[("repository", &repository), ("commit", commit), ("unit", &carrier)],
      ));
    }

    return Answer::refusal(fill_marks(
      &said.cancel_none,
      &[("repository", &repository), ("commit", commit)],
    ));
  };
  let mut verb = ground.command(&ground.testbed);

  verb
    .args(["deploy".to_owned(), "cancel".to_owned(), unit.clone(), format!("--why={why}")])
    .args(ground.asker.as_deref().map(|asker| format!("--by={asker}")))
    .current_dir(&repo.root);

  let ran = match verb.output() {
    Ok(ran) => ran,
    Err(why) => {
      return Answer::refusal(fill_marks(
        &said.not_started,
        &[("binary", &ground.testbed.to_string_lossy()), ("why", &why.to_string())],
      ));
    }
  };

  if !ran.status.success() {
    let said_there =
      what_it_said(&String::from_utf8_lossy(&ran.stdout), &String::from_utf8_lossy(&ran.stderr));

    return Answer::refusal(fill_marks(&said.cancel_refused, &[("unit", &unit), ("said", &said_there)]));
  }

  // The deployment reads the mark at its next look and ends; the unit is asked until it has.
  loop {
    match still_active(ground, &unit) {
      Ok(true) => std::thread::sleep(ground.poll),
      Ok(false) => break,
      Err(why) => return Answer::refusal(fill_marks(&said.unasked, &[("unit", &unit), ("why", &why)])),
    }
  }

  let begun = Record::open_file(&ground.record()).and_then(|record| {
    newest(&record, |deployment| deployment.unit_name.as_deref() == Some(unit.as_str()))
  });

  match begun {
    Ok(None) => Answer::text(fill_marks(
      &said.cancelled,
      &[
        ("repository", &repository),
        ("commit", commit),
        ("unit", &unit),
        ("by", ground.asker.as_deref().unwrap_or(&said.nobody)),
        ("why", why),
      ],
    )),
    Ok(Some(_)) => Answer::refusal(fill_marks(&said.cancel_begun, &[("unit", &unit)])),
    Err(why) => Answer::refusal(fill_marks(&said.cancel_unread, &[("unit", &unit), ("why", &why)])),
  }
}
