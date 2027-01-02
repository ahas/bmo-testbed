//! `deploy sources` and `deploy follow` (docs/deploy.md, 「Following a source」): every deployed service of the
//! machine's registry judged against its sources, and the follow-ups due started, each in a unit of its own.

use std::fs::File;
use std::path::Path;

use bmo_testbed_core::answer::{Cut, cap_items};
use bmo_testbed_core::declaration::{Repository, same_name};
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::queue::{now_ms, try_flock};
use bmo_testbed_core::turn::{Env, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_deploy::deployment::DeployPlaces;
use bmo_testbed_deploy::line::{RootTurn, standing};
use bmo_testbed_deploy::sources::{
  Class, Heads, Judgement, Verdict, follow_state, judge, open_window, shown,
};
use bmo_testbed_deploy::unit::{DEPLOY_SLICE, DeployUnitStart, deploy_unit_name, hand_off, this_again};
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use serde_json::json;

use crate::deploy::handed;
use crate::words::{FollowArgs, SourcesArgs};

// One deployed service of the registry, judged.
struct Service {
  repo: Repository,
  places: DeployPlaces,
  judged: Result<Option<Judgement>, String>,
}

// Every repository of the registry that deploys, one where named, in name order.
fn services(named: Option<&str>, env: &Env) -> Result<Vec<Service>, String> {
  let data = data_root();
  let registry = registry_path(&data, env)?;
  let checkouts = read_registry(&registry, env).map_err(|fault| fault.why)?;
  let mut repos: Vec<Repository> = Vec::new();

  for checkout in checkouts {
    if let Ok(repo) = Repository::read(&checkout)
      && !repos.iter().any(|one| same_name(&one.name(), &repo.name()))
    {
      repos.push(repo);
    }
  }

  repos.retain(|repo| named.is_none_or(|named| same_name(named, &repo.name())));
  repos.sort_by_key(Repository::name);

  let mut heads = Heads::new();

  Ok(
    repos
      .into_iter()
      .filter_map(|repo| {
        let places = DeployPlaces::of(&repo, env).ok()?;
        let judged = judge(&repo, &places, env, Some(&data), &mut heads);

        Some(Service {
          repo,
          places,
          judged,
        })
      })
      .collect(),
  )
}

// A service's lines: what it was built from and why it follows or does not.
fn described(service: &Service) -> String {
  let said = &DEPLOY.follow;
  let name = service.repo.name();
  let judged = match &service.judged {
    Ok(Some(judged)) => judged,
    Ok(None) => return fill_marks(&said.never, &[("repository", &name)]),
    Err(why) => return fill_marks(&said.unread, &[("repository", &name), ("why", why)]),
  };
  let mut lines = vec![fill_marks(
    &said.service,
    &[
      ("repository", &name),
      ("live", &shown(Some(&judged.live))),
      ("head", &shown(Some(&judged.head))),
    ],
  )];

  if judged.unrecorded {
    lines.push(said.unrecorded.clone());
  }

  lines.extend(judged.sources.iter().map(|source| {
    let changed = if source.changed.is_empty() { said.none.clone() } else { source.changed.join(", ") };
    let built = source.same.as_deref().or(source.built.as_deref());

    fill_marks(
      &said.source,
      &[
        ("source", &source.name),
        ("built", &shown(built)),
        ("head", &shown(Some(&source.head))),
        ("live", &shown(source.live.as_deref())),
        ("changed", &changed),
      ],
    )
  }));
  lines.push(judged.said(&name));
  lines.join("\n")
}

fn refused(why: &str) -> u8 {
  eprintln!("{}", fill_marks(&DEPLOY.run.refused, &[("why", why)]));
  REFUSED_EXIT_CODE
}

pub fn sources(args: &SourcesArgs) -> u8 {
  let env = process_env();
  let found = match services(args.repository.as_deref(), &env) {
    Ok(found) => found,
    Err(why) => return refused(&why),
  };
  let cut = Cut::new("services", "name one with --repository");

  if args.json {
    let values: Vec<serde_json::Value> = found
      .iter()
      .map(|service| {
        let name = service.repo.name();

        match &service.judged {
          Ok(judged) => json!({ "repository": name, "judgement": judged }),
          Err(why) => json!({ "repository": name, "unread": why }),
        }
      })
      .collect();
    let render = |kept: &[serde_json::Value]| serde_json::Value::from(kept.to_vec()).to_string();
    let capped = cap_items(&values, render, cut);

    println!("{}", render(capped.kept));
    capped.note.into_iter().for_each(|note| eprintln!("{note}"));
  } else {
    let blocks: Vec<String> = found.iter().map(described).collect();
    let capped = cap_items(&blocks, |kept| kept.join("\n"), cut);

    println!("{}", capped.kept.join("\n"));
    capped.note.into_iter().for_each(|note| println!("{note}"));
  }

  0
}

/// The daily follow-ups' places, as many as run at once, each held by the run that has it while it lives.
pub(crate) fn daily_place(data_root: &Path) -> Option<File> {
  let locks = data_root.join("locks");
  let _ = std::fs::create_dir_all(&locks);

  (0..DEPLOY.follow.at_once).find_map(|at| try_flock(&locks.join(format!("follow-{at}.lock"))))
}

// How many places are free now.
fn free_places(data_root: &Path) -> usize {
  let mut held = Vec::new();

  while let Some(place) = daily_place(data_root) {
    held.push(place);
  }

  held.len()
}

// Whether a deployment of the repository already holds or waits for its deploy root's turn.
fn deploying(service: &Service) -> bool {
  let turn = standing(&RootTurn::under(&service.places.deploy_root).lock);

  turn
    .holders
    .iter()
    .chain(&turn.waiting)
    .any(|ticket| ticket.repository.as_deref().is_some_and(|own| same_name(own, &service.repo.name())))
}

// The follow-up of a service started in a unit of its own; whether it started.
fn start(service: &Service, daily: bool, call: u32, env: &Env) -> bool {
  let name = service.repo.name();
  let mut command = vec![this_again()[0].clone(), "deploy".to_owned(), "--follow".to_owned()];

  command.extend(daily.then(|| "--daily".to_owned()));

  let unit = DeployUnitStart {
    unit: deploy_unit_name(now_ms() + i64::from(call), std::process::id()),
    slice: DEPLOY_SLICE.to_owned(),
    cwd: service.repo.root.clone(),
    command,
    env: handed(&service.places, env),
  };
  let started = hand_off(&unit, env.get("PATH").map_or("", String::as_str), &|line| {
    println!("{}", fill_marks(&DEPLOY.follow.start_failed, &[("repository", &name), ("why", line)]));
  });

  if started == 0 {
    println!("{}", fill_marks(&DEPLOY.follow.started, &[("repository", &name), ("unit", &unit.unit)]));
  }

  started == 0
}

pub fn follow(args: &FollowArgs) -> u8 {
  let env = process_env();
  let said = &DEPLOY.follow;
  let window = args.daily.then(|| open_window(&env)).flatten();

  if args.daily && window.is_none() {
    println!("{}", said.window_closed);
    return 0;
  }

  let found = match services(args.repository.as_deref(), &env) {
    Ok(found) => found,
    Err(why) => return refused(&why),
  };
  let class = if args.daily { Class::Daily } else { Class::Hourly };
  let mut due: Vec<(&Service, &Judgement)> = Vec::new();

  for service in &found {
    let name = service.repo.name();

    match &service.judged {
      Ok(Some(judged)) if judged.verdict == Verdict::Due(class) => {
        // One daily follow-up a window.
        if window.is_none_or(|window| follow_state(&service.places.deploy_root).ran != window) {
          due.push((service, judged));
        }
      }
      Ok(Some(judged)) if args.repository.is_some() => println!("{}", judged.said(&name)),
      Err(why) => println!("{}", fill_marks(&said.unread, &[("repository", &name), ("why", why)])),
      _ => {}
    }
  }

  // Those not yet tried in this window go first, the longest waiting ahead, so one that cannot go out holds no
  // place from the others.
  due.sort_by_key(|(service, judged)| {
    let tried = window.is_some_and(|window| follow_state(&service.places.deploy_root).attempted == window);

    (tried, judged.waiting_since)
  });

  let mut free = if args.daily { free_places(&data_root()) } else { usize::MAX };
  let mut call = 0;

  for (service, _) in &due {
    if deploying(service) {
      println!("{}", fill_marks(&said.standing, &[("repository", &service.repo.name())]));
    } else if free > 0 && start(service, args.daily, call, &env) {
      free -= 1;
      call += 1;
    }
  }

  if due.is_empty() {
    println!("{}", said.nothing_due);
  }

  0
}
