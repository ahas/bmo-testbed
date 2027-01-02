//! `testbed/deploy_waiting` (docs/deploy.md, 「Every waiting main put live: `deploy_waiting`」): every repository
//! of the machine's registry whose main branch's head is not live, of those live on this machine, put live in
//! one call, each through `testbed/deploy`'s own start; every deployment started first, then each followed to
//! its end.

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::policy::deploy_tool::DEPLOY_TOOL;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_deploy::deployment::DeployPlaces;
use bmo_testbed_deploy::going_back::held_from;
use bmo_testbed_deploy::sources::{Class, Heads, Verdict, follows_only, judge};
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

// What the sources of a repository whose own head brings nothing ask, and where a follow-up is due at the next
// hourly run, the verb's word on starting it, which is not waited for; none where no source changed.
fn follows(repo: &Repository, places: &DeployPlaces, ground: &Ground, dry_run: bool) -> Option<String> {
  let said = &DEPLOY_TOOL.lines;
  let name = repo.name();
  let data = ground.data_root();
  let judged = judge(repo, places, &ground.env, Some(&data), &mut Heads::new());
  let (line, words) = match &judged {
    Ok(Some(judged)) => match judged.verdict {
      Verdict::Nothing | Verdict::Ordinary => return None,
      Verdict::Due(class) => {
        let started = (class == Class::Hourly && !dry_run).then(|| started_follow(repo, ground));
        let words = std::iter::once(judged.reason()).chain(started).collect::<Vec<_>>().join("; ");

        (&said.waiting_follow, words)
      }
      _ => (&said.waiting_source, judged.reason()),
    },
    Ok(None) => return None,
    Err(why) => (&said.waiting_source, why.clone()),
  };

  Some(fill_marks(line, &[("repository", &name), ("said", &words)]))
}

// What `deploy follow` says of starting the repository's follow-up.
fn started_follow(repo: &Repository, ground: &Ground) -> String {
  let ran = ground
    .command(&ground.testbed)
    .args(["deploy", "follow", "--repository", &repo.name()])
    .current_dir(&repo.root)
    .output();

  match ran {
    Ok(ran) => {
      let out = [ran.stdout, ran.stderr].concat();

      String::from_utf8_lossy(&out).trim().replace('\n', " ")
    }
    Err(why) => why.to_string(),
  }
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
    return Stands::Said(
      follows(&repo, &places, ground, dry_run)
        .unwrap_or_else(|| fill_marks(&said.waiting_none, &[("repository", &repository), ("head", &head)])),
    );
  }

  let carried = |later: &str, earlier: &str| carries(&repo, ground, later, earlier);

  if let Some(held) = held_from(&record, &head, &carried) {
    return Stands::Said(fill_marks(
      &said.waiting_held,
      &[("repository", &repository), ("live", &live), ("held", held), ("head", &head)],
    ));
  }

  if follows_only(&repo.root, &live, &head) {
    return Stands::Said(follows(&repo, &places, ground, dry_run).unwrap_or_else(|| {
      fill_marks(&said.waiting_lock, &[("repository", &repository), ("live", &live), ("head", &head)])
    }));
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
