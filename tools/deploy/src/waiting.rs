//! `testbed/deploy_waiting` (docs/deploy.md, 「Every waiting main put live: `deploy_waiting`」): every repository
//! of the machine's registry whose main branch's head is not live, of those live on this machine, put live in
//! one call, each through `testbed/deploy`'s own start; every deployment started first, then each followed to
//! its end.

use bmo_testbed_core::cargo_lock::moved_externals;
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::policy::deploy_tool::DEPLOY_TOOL;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_deploy::going_back::held_from;
use bmo_testbed_deploy::tree::read_deploy_record;
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use serde::Deserialize;
use serde_json::Value;

use crate::checkout::same_name;
use crate::deployment::{Arguments, Ground, Start, asked_before, deployed_from, filled, shaped, start};
use bmo_app_call::Answer;

/// The arguments `testbed/deploy_waiting`'s schema states.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitingArguments {
  pub why: String,
  #[serde(default)]
  pub dry_run: Option<bool>,
}

/// The arguments read off a call, or why they do not read.
pub fn read_waiting_arguments(arguments: &Value) -> Result<WaitingArguments, String> {
  let read: WaitingArguments = shaped(arguments)?;

  filled(&[("why", Some(&read.why))])?;
  Ok(read)
}

// Where a repository of the registry stands: its head waiting to go live, or the line said of it.
enum Stands {
  Waits(String),
  Said(String),
}

// Whether `later` carries `earlier`, as the checkout's git reads it.
fn carries(repo: &Repository, ground: &Ground, later: &str, earlier: &str) -> bool {
  ground
    .command("git")
    .args(["merge-base", "--is-ancestor", earlier, later])
    .current_dir(&repo.root)
    .output()
    .is_ok_and(|ran| ran.status.success())
}

// Whether the root lock is all that differs between the two commits and no locked package from a registry or a
// git source moved: a lock that only followed what the repository builds against. Anything unread says no.
fn only_lock_followed(repo: &Repository, ground: &Ground, live: &str, head: &str) -> bool {
  let said = |args: &[&str]| {
    let ran = ground.command("git").args(args).current_dir(&repo.root).output().ok()?;

    ran.status.success().then(|| String::from_utf8_lossy(&ran.stdout).into_owned())
  };
  let lock = |commit: &str| said(&["show", &format!("{commit}:Cargo.lock")]);

  said(&["diff", "--name-only", "--no-renames", live, head])
    .is_some_and(|files| files.trim() == "Cargo.lock")
    && lock(live)
      .zip(lock(head))
      .and_then(|(before, after)| moved_externals(&before, &after))
      .is_some_and(|moved| moved.is_empty())
}

// Where the repository of the name stands, read from the one checkout the registry names for it.
fn stands(name: &str, ground: &Ground, dry_run: bool) -> Stands {
  let said = &DEPLOY_TOOL.lines;
  let (repo, places) = match deployed_from(name, ground) {
    Ok(found) => found,
    Err(refused) => {
      let line = fill_marks(&said.waiting_passed, &[("why", &refused.plain())]);

      return Stands::Said(fill_marks(&said.waiting_answer, &[("repository", name), ("said", &line)]));
    }
  };
  let repository = repo.name();
  let Some(record) = read_deploy_record(&places.record) else {
    return Stands::Said(fill_marks(&said.waiting_never, &[("repository", &repository)]));
  };
  let live = record.commit.clone();
  let main = MainBranch::new(&repo.root, &repo.declaration.check.main);
  // A remote that cannot be asked leaves the head as the machine knows it.
  let _ = main.fetch();
  let head = match main.head() {
    Ok(head) => head,
    Err(why) => {
      return Stands::Said(fill_marks(&said.waiting_head, &[("repository", &repository), ("why", &why)]));
    }
  };

  if head == live || carries(&repo, ground, &live, &head) {
    return Stands::Said(fill_marks(&said.waiting_none, &[("repository", &repository), ("head", &head)]));
  }

  let carried = |later: &str, earlier: &str| carries(&repo, ground, later, earlier);

  if let Some(held) = held_from(&record, &head, &carried) {
    return Stands::Said(fill_marks(
      &said.waiting_held,
      &[("repository", &repository), ("live", &live), ("held", held), ("head", &head)],
    ));
  }

  if only_lock_followed(&repo, ground, &live, &head) {
    return Stands::Said(fill_marks(
      &said.waiting_lock,
      &[("repository", &repository), ("live", &live), ("head", &head)],
    ));
  }

  if dry_run {
    return Stands::Said(fill_marks(
      &said.waiting_dry,
      &[("repository", &repository), ("live", &live), ("head", &head)],
    ));
  }

  Stands::Waits(head)
}

// The deployment of the repository a call first made at `since` is to follow, where there is one.
fn followed_since(name: &str, since: i64, ground: &Ground) -> Option<Start> {
  let (repo, places) = deployed_from(name, ground).ok()?;

  asked_before(&repo.name(), None, since, &places, ground)
    .unwrap_or_else(|unread| Some(Start::Answered(unread)))
}

/// One call: every waiting repository's deployment started, then each followed to its end, a line for each
/// repository of the registry in name order.
pub fn deploy_waiting(arguments: &WaitingArguments, ground: &Ground) -> Answer {
  put_waiting(arguments, None, ground)
}

/// A call of `testbed/deploy_waiting` the host takes up again after its restart, first made at `since`: it starts
/// nothing, follows each repository's deployment asked before and says where the others stand.
pub fn deploy_waiting_taken_up(arguments: &WaitingArguments, since: i64, ground: &Ground) -> Answer {
  put_waiting(arguments, Some(since), ground)
}

fn put_waiting(arguments: &WaitingArguments, since: Option<i64>, ground: &Ground) -> Answer {
  let said = &DEPLOY_TOOL.lines;
  let registry = match registry_path(&ground.data_root(), &ground.env) {
    Ok(registry) => registry,
    Err(why) => return Answer::refusal(why),
  };
  let path = registry.to_string_lossy();

  if !registry.exists() {
    return Answer::refusal(fill_marks(&said.no_registry, &[("path", &path)]));
  }

  let checkouts = match read_registry(&registry, &ground.env) {
    Ok(checkouts) => checkouts,
    Err(fault) => {
      return Answer::refusal(fill_marks(&said.registry, &[("path", &path), ("why", &fault.why)]));
    }
  };
  let mut names: Vec<String> = Vec::new();
  let mut unread: Vec<String> = Vec::new();

  for checkout in checkouts {
    match Repository::read(&checkout) {
      Ok(read) if !names.iter().any(|name| same_name(name, &read.name())) => names.push(read.name()),
      Ok(_) => {}
      Err(_) => unread.push(checkout.to_string_lossy().into_owned()),
    }
  }

  names.sort();

  // A call taken up again only says where a repository stands, as a dry run does.
  let dry_run = arguments.dry_run.unwrap_or(false) || since.is_some();
  let why = arguments.why.trim();
  // Every deployment is started before any is followed, so a deployment of the tool host, which ends this call
  // at the host's stop, leaves every other one started.
  let started: Vec<(String, Result<Start, String>)> = names
    .iter()
    .map(|name| {
      let followed = since.and_then(|since| followed_since(name, since, ground));
      let stood = followed.map(Ok).unwrap_or_else(|| match stands(name, ground, dry_run) {
        Stands::Waits(head) => Ok(start(
          &Arguments {
            repository: name.clone(),
            commit: head,
            why: why.to_owned(),
            dry_run: None,
            attach: None,
            first: None,
            urgent: None,
          },
          ground,
        )),
        Stands::Said(line) => Err(line),
      });

      (name.clone(), stood)
    })
    .collect();
  let mut is_error = false;
  let mut lines: Vec<String> = started
    .into_iter()
    .map(|(name, stood)| match stood {
      Ok(start) => {
        let answer = start.answer(ground);

        is_error |= answer.is_error;
        fill_marks(&said.waiting_answer, &[("repository", &name), ("said", &answer.plain())])
      }
      Err(line) => line,
    })
    .collect();

  if !unread.is_empty() {
    lines.push(fill_marks(&said.waiting_unread, &[("checkouts", &unread.join(", "))]));
  }

  if names.is_empty() {
    lines.push(fill_marks(&said.waiting_empty, &[("path", &path)]));
  }

  let text = lines.join("\n");

  if is_error { Answer::refusal(text) } else { Answer::text(text) }
}
