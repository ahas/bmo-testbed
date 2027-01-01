//! `check` (docs/boundary.md, 「The verbs」): the check a change owes, its quick checks before anything else,
//! or one of the quick checks the declaration enables run alone (docs/checks.md). The plan, the steps and the
//! checks are the suite crate's; this is the verb's side of them.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use bmo_testbed_client::{SeenCheckout, TestRunKind};
use bmo_testbed_core::answer::{Cut, cap_items};
use bmo_testbed_core::declaration::{QuickCheck, Repository, root_of};
use bmo_testbed_core::logs::{logs_dir, prune_logs};
use bmo_testbed_core::placement::{
  PLACED_HERE, PLACED_VARIABLE, PlaceAsk, Placement, SetAsk, kept_by_caller, runs_here,
};
use bmo_testbed_core::policy::deploy_steps::DeployStep;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Env, Lane, NOT_RUN_EXIT_CODE, Race, StaysKind, process_env, stands_next};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_core::witness::{
  LongSeen, Marked, RunBegun, RunEnded, RunVerdict, RunWitness, StepSeen, TELL_VARIABLE, marker_line,
};
use bmo_testbed_record::{Record, say_unwritten};
use bmo_testbed_suite::built;
use bmo_testbed_suite::check::{
  CheckAsk, CheckPlan, DATABASE_VARIABLE, PassedGround, SetAsking, SetMember, Step, StepTime, default_log,
  default_set_log, default_since, passed_ground, plan, plan_over, run_check_saying, run_set, run_standing,
  run_step_apart, run_step_under,
};
use bmo_testbed_suite::consumers::Changed;
use bmo_testbed_suite::crates::missing_programs;
use bmo_testbed_suite::own_binary::running_testbed;
use bmo_testbed_suite::quick::copies::{
  Change, Count, Group, Report as CopiesReport, added_copies, copies_report,
};
use bmo_testbed_suite::quick::language::{language_report, settle};
use bmo_testbed_suite::quick::shared_versions::{
  SET_SHARED_VARIABLE, moves_shared_versions, shared_versions_report,
};
use bmo_testbed_suite::quick::tailored::{Line as TailoredLine, added_tailored, tailored_report};
use bmo_testbed_suite::quick::{
  Checked, enabled_checks, function_length_check, language_check_whole, quick_check,
};
use bmo_testbed_suite::setup::{Ready, Readying, ready_checkout, run_setup_line, setup_lines};
use bmo_testbed_suite::static_check::{
  CheckStep, OwnPackages, TimedRun, cargo_format, cargo_lint, check_steps, deploying_steps,
  run_static_check, spawn_step,
};
use bmo_testbed_suite::test_server::test_server_settled;
use bmo_testbed_suite::toolchain::{toolchain_text, toolchains};
use bmo_testbed_suite::workspace::git_lines;

use crate::consumers::{ConsumerRun, ConsumersChecked, worse};
use crate::main_copies::{MAINS_VARIABLE, MainCopies};
use crate::own::{called_from, run_own};
use crate::placement::close_here;
use crate::recorded::{Recorded, Standing, command_run, earlier_times, keep_times, part_times};
use crate::said::Said;
use crate::seen_outside::{Located, commit_named, located, outside_since, seen_trees};
use crate::suite::repository;
use crate::words::{BINARY, CheckArgs, CheckPart, SetupArgs};
use crate::{kept_in_place, placement_of, set_placement_of};
use bmo_testbed_suite::check::Checked as Ran;
use bmo_testbed_suite::check::SetChecked;

/// `check`: the code the call ends with.
pub fn check(args: CheckArgs) -> u8 {
  run_own(|code| fill_marks(&VERBS.own.unchecked, &[("code", &code.to_string())]));

  let repo = match repository() {
    Ok(repo) => repo,
    Err(code) => return code,
  };
  let env = process_env();

  match args.part {
    Some(part) => checked_part(part, &repo, &env, &called_from()).print(),
    None if !args.checkouts.is_empty() => {
      let scope = SetScope {
        whole: args.whole,
        handed: args.ground,
        shared_from: args.shared_from,
        leave_browser: args.leave_browser,
      };

      set_change(&args.checkouts, &scope, args.log, args.json, &env)
    }
    None => single_change(args, &repo, &env),
  }
}

// The change check of the checkout the call stands in, the main copies brought up before anything reads them.
fn single_change(args: CheckArgs, repo: &Repository, env: &Env) -> u8 {
  let roots = [repo.root.clone()];
  let mains = MainCopies::new(&roots, env);

  if let Err(why) = mains.bring_up() {
    eprintln!("{why}");
    return NOT_RUN_EXIT_CODE;
  }

  let since = args.since.clone().unwrap_or_else(|| default_since(repo));

  // A since that names no commit is refused by the check itself.
  if let Some(since) = commit_named(&repo.root, &since) {
    tell_added(
      &[Change {
        repository: repo,
        since: &since,
      }],
      args.json,
      env,
    );
  }

  let refused = quick_refusal(repo, env, &since, args.json, false);
  // A change the quick checks refuse is checked here: sending it elsewhere would only delay the answer.
  let placed = refused
    .is_none()
    .then(|| placed_change(args.since.as_deref(), &args.files, args.json, repo, env))
    .flatten();
  let code =
    placed.unwrap_or_else(|| change((args.since, args.files), args.log, args.json, repo, refused, &mains));

  mains.say_end(code);
  code
}

// What the changes add that another repository already holds, and their lines tailored to one, said by the call
// the job made: a placed machine holds neither the registry nor the other checkouts.
fn tell_added(changes: &[Change<'_>], json: bool, env: &Env) {
  if env.get(PLACED_VARIABLE).is_some_and(|value| !value.is_empty()) {
    return;
  }

  added_copies(changes, env)
    .iter()
    .chain(&added_tailored(changes))
    .for_each(|line| say_line(line, json));
}

// What the quick checks and the function-length check of the change since `since` say where they find a fault,
// read before anything else of a change check is done; `language` takes the language check in, declared or
// not. Where they pass, their notices are said here, by the call the job made.
fn quick_refusal(repo: &Repository, env: &Env, since: &str, json: bool, language: bool) -> Option<String> {
  let part = CheckPart::Quick {
    all: false,
    since: None,
    language,
  };

  let said = checked_part(part, repo, env, &called_from());
  let lengths = function_length_check(repo, since);

  // A check not run for want of an input is left to the quick step, which says so.
  if ![0, NOT_RUN_EXIT_CODE].contains(&said.code) || lengths.faulted {
    return Some([said.out, lengths.lines].concat().join("\n"));
  }

  if env.get(PLACED_VARIABLE).is_none_or(|value| value.is_empty()) {
    lengths
      .lines
      .iter()
      .filter(|line| line.starts_with("notice: "))
      .for_each(|line| say_line(line, json));
  }

  None
}

// The change check placed whole where the machine's placement sends it elsewhere (docs/testbed.md, 「A run on
// another machine」): the code it ended with there, or none where it runs here.
fn placed_change(
  since: Option<&str>,
  files: &[String],
  json: bool,
  repo: &Repository,
  env: &Env,
) -> Option<u8> {
  if kept_by_caller(env) {
    placement_of(env, &repo.root).say_stays(StaysKind::Caller, &LANES.placed.stays_caller);
  }

  if runs_here(env) {
    return None;
  }

  let mut command = vec![BINARY.to_owned(), "check".to_owned()];

  // The commit named here, as the commit itself: the bench there holds none of this checkout's references.
  if let Some(since) = since {
    command.extend(["--since".to_owned(), resolved_commit(&repo.root, since)]);
  }

  if json {
    command.push("--json".to_owned());
  }

  command.extend(files.iter().cloned());

  let place = placement_of(env, &repo.root);

  // Checked here where its heavy steps may move, each on its own.
  if place.moves() {
    return None;
  }

  let declared = repo.declaration.check.steps.iter().any(|step| !step.programs.is_empty());
  // A change that does not read asks for no program: the check it is placed as says why it does not.
  let programs = declared
    .then(|| {
      let ask = CheckAsk {
        since: since.map(str::to_owned),
        files: named_files(files),
      };

      plan(repo, &ask).ok().map(|plan| programs_of([&plan]))
    })
    .flatten()
    .unwrap_or_default();

  let build = built::whole_build(&repo.root, env);

  place.place(&PlaceAsk {
    asked: Instant::now(),
    command: &command,
    adapter: None,
    lane: Lane::Wide,
    programs: &programs,
    cwd: called_from(),
    env,
    turn: Some(&LANES.choice.check_command),
    invocation: None,
    begun: None,
    build: build.as_deref(),
  })
}

// The files named as a plan reads them.
fn named_files(files: &[String]) -> Vec<String> {
  files.iter().map(|file| file.trim_start_matches("./").to_owned()).collect()
}

// The programs the steps these plans will run need, each once: a step left out runs nothing.
fn programs_of<'a>(plans: impl IntoIterator<Item = &'a CheckPlan>) -> Vec<String> {
  let programs: BTreeSet<&String> = plans
    .into_iter()
    .flat_map(|plan| &plan.steps)
    .filter(|step| step.step.left_out.is_none())
    .flat_map(|step| &step.step.programs)
    .collect();

  programs.into_iter().cloned().collect()
}

// The commit a name resolves to in the checkout; the name as given where it resolves to none, which the check it
// is handed to then refuses.
fn resolved_commit(root: &Path, named: &str) -> String {
  commit_named(root, named).unwrap_or_else(|| named.to_owned())
}

/// A `--checkout` word read from `base` (docs/checks.md, 「The change check over several checkouts」): a word
/// naming a directory that stands is a path with no since; any other is split at its first `@`, the path
/// before it and the since after it.
pub fn checkout_word<'a>(word: &'a str, base: &Path) -> (&'a str, Option<&'a str>) {
  if base.join(word).is_dir() {
    return (word, None);
  }

  match word.split_once('@') {
    Some((path, since)) => (path, Some(since)),
    None => (word, None),
  }
}

// Every `--checkout` read before anything runs: its repository at its top level and the commit its change is
// read since, the since named or its merge base with its declared main; the line saying which word does not
// read where one does not.
pub(crate) fn read_checkouts(words: &[String], base: &Path) -> Result<Vec<(Repository, String)>, String> {
  let said = &VERBS.check;
  let mut read: Vec<(Repository, String)> = Vec::with_capacity(words.len());

  for word in words {
    let (path, since) = checkout_word(word, base);
    let Some(root) = root_of(&base.join(path)) else {
      return Err(fill_marks(&said.no_checkout, &[("word", word)]));
    };
    let repo = Repository::read(&root).map_err(|refusal| refusal.to_string())?;

    if read.iter().any(|(known, _)| known.root == repo.root) {
      return Err(fill_marks(&said.twice, &[("word", word)]));
    }

    let named = since.map_or_else(|| default_since(&repo), str::to_owned);
    let Some(commit) = commit_named(&repo.root, &named) else {
      return Err(fill_marks(&said.no_commit, &[("word", word), ("since", &named)]));
    };

    // A placed bench holds the history of the checkout's HEAD alone, so a since off it could never be read there.
    if git_lines(&repo.root, &["merge-base", "--is-ancestor", &commit, "HEAD"]).is_err() {
      return Err(fill_marks(&said.not_ancestor, &[("word", word), ("since", &named)]));
    }

    read.push((repo, commit));
  }

  Ok(read)
}

/// How far a set may narrow: not at all where it is asked whole, and by the ground handed to it where the
/// machine that placed it read one.
pub struct SetScope {
  pub whole: bool,
  pub handed: Option<String>,
  /// The places of the checkouts that moved the shared versions, where the machine that placed the run read
  /// them.
  pub shared_from: Vec<usize>,
  /// Whether the browser test files owed are left for a later check.
  pub leave_browser: bool,
}

// What each checkout's last pass in this machine's record leaves to check, in the order of the set; none for a
// checkout with no pass to stand on, which is checked whole.
fn recorded_grounds(
  read: &[(Repository, String)],
  seen: &[SeenCheckout],
  outside: &[Option<Vec<Located>>],
) -> Vec<Option<PassedGround>> {
  let record = Record::open(&data_root()).map_err(|why| say_unwritten(&why)).ok();

  read
    .iter()
    .zip(seen.iter().zip(outside))
    .map(|((repo, since), (now, located))| {
      let checkout = repo.root.to_string_lossy();
      let pass = record
        .as_ref()?
        .last_passed_check(&repo.name(), &checkout)
        .map_err(|why| say_unwritten(&why))
        .ok()??;

      // A pass under other toolchains, or one that recorded none, is nothing to stand on.
      if pass.toolchains.is_none() || pass.toolchains != now.toolchains {
        return None;
      }

      let outside = outside_since(repo, &pass, now, located.as_deref())?;
      let left = pass.left.unwrap_or_default();

      passed_ground(&repo.root, since, &pass.head, &pass.since, left, outside)
    })
    .collect()
}

// The ground of each checkout of the set: none asked whole; the one handed where the run was placed, and none
// on a placed machine handed none, whose record is not the one that knows this checkout; else the record's.
fn grounds(
  read: &[(Repository, String)],
  seen: &[SeenCheckout],
  outside: &[Option<Vec<Located>>],
  scope: &SetScope,
  env: &Env,
) -> Vec<Option<PassedGround>> {
  let none = || vec![None; read.len()];
  let placed = env.get(PLACED_VARIABLE).is_some_and(|value| !value.is_empty());

  match &scope.handed {
    _ if scope.whole => none(),
    Some(word) => serde_json::from_str::<Vec<Option<PassedGround>>>(word)
      .ok()
      .filter(|grounds| grounds.len() == read.len())
      .unwrap_or_else(none),
    None if placed => none(),
    None => recorded_grounds(read, seen, outside),
  }
}

// The places in the set of the checkouts whose commit moved the shared versions: those handed by the machine
// that placed the run, since a bench holds no main branch to judge by, else as read here.
fn shared_movers(read: &[(Repository, String)], handed: &[usize], env: &Env) -> Vec<usize> {
  let placed = env.get(PLACED_VARIABLE).is_some_and(|value| !value.is_empty());

  match handed {
    [] if placed => Vec::new(),
    [] => (0..read.len()).filter(|&at| moves_shared_versions(&read[at].0)).collect(),
    handed => handed.to_vec(),
  }
}

// The value naming the checkouts at `movers` to the quick checks; none where no checkout moved them.
fn set_shared_word(read: &[(Repository, String)], movers: &[usize]) -> Result<Option<String>, String> {
  let roots: Vec<&Path> = movers
    .iter()
    .filter_map(|&at| read.get(at))
    .map(|(repo, _)| repo.root.as_path())
    .collect();

  if roots.is_empty() {
    return Ok(None);
  }

  std::env::join_paths(roots)
    .map_err(|why| why.to_string())?
    .into_string()
    .map(Some)
    .map_err(|word| word.to_string_lossy().into_owned())
}

// Every plan's quick step, which runs as a process of its own, handed the checkouts that moved the shared
// versions.
fn name_set_shared(plans: &mut [CheckPlan], word: Option<&str>) {
  let Some(word) = word else {
    return;
  };

  for step in plans.iter_mut().flat_map(|plan| &mut plan.steps) {
    if step.step.id == DeployStep::Quick.name() {
      step.step.env.push((SET_SHARED_VARIABLE.to_owned(), word.to_owned()));
    }
  }
}

// Every plan's steps told the main copies are as this check brought them, so none moves one under it.
fn name_mains_current<'a>(plans: impl IntoIterator<Item = &'a mut CheckPlan>) {
  for step in plans.into_iter().flat_map(|plan| &mut plan.steps) {
    step.step.env.push((MAINS_VARIABLE.to_owned(), "1".to_owned()));
  }
}

// The words handing each checkout's ground on to the machine a set is placed on; none where no checkout has
// one, or where they are too long to hand on, and the set is then checked whole there.
fn ground_words(grounds: &[Option<PassedGround>]) -> Vec<String> {
  if grounds.iter().all(Option::is_none) {
    return Vec::new();
  }

  match serde_json::to_string(grounds) {
    Ok(word) if word.len() <= SUITE.numbers.handed_ground_bytes => vec!["--ground".to_owned(), word],
    _ => Vec::new(),
  }
}

// The words naming each checkout with its since, as a `--checkout` of the change check over several checkouts.
fn checkout_words<'a>(paths: impl IntoIterator<Item = (String, &'a String)>, json: bool) -> Vec<String> {
  let mut words = vec!["check".to_owned()];

  for (path, since) in paths {
    words.extend(["--checkout".to_owned(), format!("{path}@{since}")]);
  }

  if json {
    words.push("--json".to_owned());
  }

  words
}

// The set as one run asked about, its times kept under its first checkout's repository.
fn set_run<'a>(
  command: &'a [String],
  programs: &'a [String],
  roots: &[PathBuf],
  base: &Path,
  env: &'a Env,
) -> PlaceAsk<'a> {
  PlaceAsk {
    asked: Instant::now(),
    command,
    adapter: None,
    lane: Lane::Wide,
    programs,
    cwd: roots.first().map_or(base, PathBuf::as_path).to_path_buf(),
    env,
    turn: Some(&LANES.choice.set_command),
    invocation: None,
    begun: None,
    build: None,
  }
}

// The run there is recorded there alone, and a reader here asks this machine's record.
fn record_set_elsewhere(
  read: &[(Repository, String)],
  command: &str,
  (seen, stood): (Vec<SeenCheckout>, Vec<Standing>),
  followed: Followed,
  (started_at, code): (i64, u8),
  env: &Env,
) {
  let mut rows = followed.rows.into_inner().unwrap_or_else(PoisonError::into_inner);

  for ((repo, _), stood) in read.iter().zip(stood) {
    let record = elsewhere_record(repo, &seen);

    match rows.remove(&repo.name()) {
      Some(id) => record.closed_elsewhere(id, code),
      None => record.ended_elsewhere(&begun_elsewhere(repo, command, started_at, env), stood, code),
    }
  }
}

// The change check over several checkouts (docs/checks.md, 「The change check over several checkouts」): every
// checkout read first, the set placed as one run where the machine's placement sends it elsewhere or refuses
// it, and otherwise run here in one wide turn.
fn set_change(words: &[String], scope: &SetScope, log: Option<PathBuf>, json: bool, env: &Env) -> u8 {
  let base = called_from();
  let read = match read_checkouts(words, &base) {
    Ok(read) => read,
    Err(line) => {
      eprintln!("{line}");
      return REFUSED_EXIT_CODE;
    }
  };
  let roots: Vec<PathBuf> = read.iter().map(|(repo, _)| repo.root.clone()).collect();

  let mains = MainCopies::new(&roots, env);

  // Before anything reads them: what the change check narrows to is read from the trees as they then stand.
  if let Err(why) = mains.bring_up() {
    eprintln!("{why}");
    return NOT_RUN_EXIT_CODE;
  }

  let changes: Vec<Change<'_>> =
    read.iter().map(|(repository, since)| Change { repository, since }).collect();

  tell_added(&changes, json, env);

  // Read over every checkout given, before the refusals cut the set.
  let shared = match set_shared_word(&read, &shared_movers(&read, &scope.shared_from, env)) {
    Ok(word) => word,
    Err(why) => {
      eprintln!("{}", fill_marks(&VERBS.check.unread, &[("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };
  let mut quick_env = env.clone();

  if let Some(word) = &shared {
    quick_env.insert(SET_SHARED_VARIABLE.to_owned(), word.clone());
  }

  // Where the quick checks refuse a checkout, the set is those it refuses, checked here by their quick checks.
  let mut refusals = Vec::new();
  let mut clean = Vec::new();
  let mut refused = Vec::new();

  for (repo, since) in read {
    match quick_refusal(&repo, &quick_env, &since, json, true) {
      Some(said) => {
        refusals.push(said);
        refused.push((repo, since));
      }
      None => clean.push((repo, since)),
    }
  }

  let read = if refused.is_empty() { clean } else { refused };

  let looked = match look(&read, scope, env) {
    Ok(looked) => RefCell::new(looked),
    Err(why) => {
      eprintln!("{}", fill_marks(&VERBS.check.unread, &[("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };

  if !refusals.is_empty() {
    let Looked {
      seen, mut plans, ..
    } = looked.into_inner();

    for ((plan, (repo, _)), said) in plans.iter_mut().zip(&read).zip(refusals) {
      plan.refuse(repo, true, said);
    }

    name_set_shared(&mut plans, shared.as_deref());

    return set_here(read, plans, seen, None, log, json, &mains);
  }

  // The consumers are built on the machine holding the registry, beside the set wherever that runs.
  let consumers =
    (!env.contains_key(PLACED_VARIABLE)).then(|| consumer_run(&read, &looked.borrow().seen, json, env));

  if kept_by_caller(env) {
    let roots: Vec<PathBuf> = read.iter().map(|(repo, _)| repo.root.clone()).collect();

    set_placement_of(env, &roots).say_stays(StaysKind::Caller, &LANES.placed.stays_caller);
  }

  // A set run in a bench for another is never placed whole again, though its steps may move.
  if !runs_here(env) && !env.contains_key(PLACED_VARIABLE) {
    // A close's check is laid once its bench is free, however long that took, so what it is handed and what
    // is recorded of it are read again as it is laid.
    let close = stands_next(env);
    let roots: Vec<PathBuf> = read.iter().map(|(repo, _)| repo.root.clone()).collect();
    let sinces: Vec<&String> = read.iter().map(|(_, since)| since).collect();
    let command: Vec<String> = std::iter::once(BINARY.to_owned())
      .chain(checkout_words(
        read.iter().map(|(repo, since)| (repo.root.display().to_string(), since)),
        json,
      ))
      .collect();
    let followed = Followed::default();
    let far = |paths: &[String]| {
      // Each laying begins its runs afresh: what an earlier one saw stood on that machine's ground.
      followed.leave(&read);

      if close {
        match look(&read, scope, env) {
          Ok(again) => *looked.borrow_mut() = again,
          Err(why) => {
            eprintln!("{}", fill_marks(&VERBS.check.unread, &[("why", &why)]));
            looked.borrow_mut().stand_on_nothing();
          }
        }
      }

      let mut words = checkout_words(paths.iter().cloned().zip(sinces.iter().copied()), json);

      words.extend(ground_words(&looked.borrow().grounds));

      // Read again as the set is laid, since a close may wait long for its bench.
      for at in shared_movers(&read, &scope.shared_from, env) {
        words.extend(["--shared-from".to_owned(), at.to_string()]);
      }

      if scope.leave_browser {
        words.push("--leave-browser".to_owned());
      }

      {
        let looked = looked.borrow();

        *followed.stood.lock().unwrap_or_else(PoisonError::into_inner) =
          (looked.seen.clone(), looked.stood.clone());
      }

      words
    };
    let started = command.join(" ");
    let heard = |marked: Marked| followed.heard(&read, &started, env, marked);
    let stops = consumers.as_ref().map(ConsumerRun::stops).unwrap_or_default();
    let programs = programs_of(&looked.borrow().plans);
    let hold = || mains.hold();
    let ask = SetAsk {
      hold: &hold,
      heard: &heard,
      run: set_run(&command, &programs, &roots, &base, env),
      checkouts: &roots,
      words: &far,
      stop: &stops.set,
    };
    let started_at = now_ms();
    let elsewhere = set_placement_of(env, &roots)
      .place_set(&ask)
      .or_else(|| {
        // A checkout kept here by a file of its own may hold what a bench would not, so its set stays in place.
        (close && !stops.set.raised() && !kept_in_place(env, &roots))
          .then(|| close_here(&data_root(), &ask))
          .flatten()
      })
      // A set let go before it started anywhere starts nowhere.
      .or_else(|| stops.set.raised().then_some(NOT_RUN_EXIT_CODE));

    if let Some(placed) = elsewhere {
      if stops.set.raised() && placed != 0 {
        say_line(&SUITE.check.set_ended, json);
      }

      let code = consumers.map_or(placed, |run| {
        if placed != 0 {
          run.stops().failed.raise();
        }

        worse(placed, said_consumers(run.finish(), json))
      });

      // Said after all else, since a close reads the last line as why it was refused.
      mains.say_refusal();
      mains.say_end(code);

      let Looked { seen, stood, .. } = looked.into_inner();

      record_set_elsewhere(&read, &command.join(" "), (seen, stood), followed, (started_at, code), env);
      return code;
    }

    // Runs begun for one that came to no end elsewhere end before this machine writes its own.
    followed.leave(&read);
  }

  let Looked {
    seen, mut plans, ..
  } = looked.into_inner();

  name_set_shared(&mut plans, shared.as_deref());
  set_here(read, plans, seen, consumers, log, json, &mains)
}

// Whether this run is for a caller that keeps its runs too: run on a placed machine, or in a bench for a
// caller that asked.
fn tells(env: &Env) -> bool {
  env.contains_key(TELL_VARIABLE)
    || env.get(PLACED_VARIABLE).is_some_and(|value| !value.is_empty() && value != PLACED_HERE)
}

// The record of one checkout's run elsewhere.
fn elsewhere_record(repo: &Repository, seen: &[SeenCheckout]) -> Recorded {
  Recorded {
    data_root: data_root(),
    kind: TestRunKind::Check,
    repository_name: Some(repo.name()),
    set: Some(seen.to_vec()),
  }
}

fn begun_elsewhere<'a>(
  repo: &'a Repository,
  command: &'a str,
  started_at: i64,
  env: &'a Env,
) -> RunBegun<'a> {
  RunBegun {
    command,
    checkout: &repo.root,
    log: Path::new(""),
    started_at,
    env,
    whole: true,
  }
}

// The runs a set placed elsewhere is followed by here: what each checkout stood on as it was laid, and the
// run begun for each repository the far side has told of.
#[derive(Default)]
struct Followed {
  stood: Mutex<(Vec<SeenCheckout>, Vec<Standing>)>,
  rows: Mutex<HashMap<String, i64>>,
}

impl Followed {
  fn heard(&self, read: &[(Repository, String)], command: &str, env: &Env, marked: Marked) {
    let stood = self.stood.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(name) = marked.repository else { return };
    let Some(at) = read.iter().position(|(repo, _)| repo.name() == name) else { return };
    let Some(standing) = stood.1.get(at) else { return };
    let record = elsewhere_record(&read[at].0, &stood.0);
    let mut rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
    let id = rows.get(&name).copied().or_else(|| {
      let begun = begun_elsewhere(&read[at].0, command, now_ms(), env);
      let id = record.began_elsewhere(&begun, standing.clone())?;

      rows.insert(name, id);
      Some(id)
    });

    if let Some(id) = id {
      record.progressed(id, &marked.steps, &marked.long_tests);
    }
  }

  fn leave(&self, read: &[(Repository, String)]) {
    let mut rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner);

    for (repo, _) in read {
      if let Some(id) = rows.remove(&repo.name()) {
        elsewhere_record(repo, &[]).closed_elsewhere(id, NOT_RUN_EXIT_CODE);
      }
    }
  }
}

// The consumer check of the set's changes, started beside it.
fn consumer_run(
  read: &[(Repository, String)],
  seen: &[SeenCheckout],
  json: bool,
  env: &Env,
) -> ConsumerRun {
  let changed = read
    .iter()
    .zip(seen)
    .map(|((repo, since), seen)| Changed {
      name: repo.name(),
      checkout: repo.root.clone(),
      base: since.clone(),
      head: seen.head.clone(),
    })
    .collect();

  ConsumerRun::start(changed, data_root(), env.clone(), move |line| say_line(line, json))
}

// The consumer check's closing lines said, and the code it ended with.
fn said_consumers(checked: ConsumersChecked, json: bool) -> u8 {
  checked.lines.iter().for_each(|line| say_line(line, json));
  checked.code
}

// The record of a checkout's run beside a consumer check: a pass is held back until that check has ended.
struct Deferred {
  record: Arc<Recorded>,
  passed: Option<HeldPasses>,
  // The repository a placed run tells its caller of; none where no caller follows it.
  told: Option<String>,
}

type HeldPasses = Arc<Mutex<Vec<(Arc<Recorded>, i64, RunEnded)>>>;

impl RunWitness for Deferred {
  fn began(&self, run: &RunBegun<'_>) -> Option<i64> {
    if let Some(repository) = &self.told {
      eprintln!("{}", marker_line(Some(repository), &[], &[]));
    }

    self.record.began(run)
  }

  fn progressed(&self, id: i64, steps: &[StepSeen], long_tests: &[LongSeen]) {
    if let Some(repository) = &self.told {
      eprintln!("{}", marker_line(Some(repository), steps, long_tests));
    }

    self.record.progressed(id, steps, long_tests);
  }

  fn ended(&self, id: i64, run: &RunEnded) {
    match &self.passed {
      Some(held) if run.verdict == RunVerdict::Passed => {
        held
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .push((Arc::clone(&self.record), id, *run));
      }
      _ => self.record.ended(id, run),
    }
  }
}

// The held passes written, each as the consumer check's end leaves it.
fn write_passes(held: &HeldPasses, consumers: u8) {
  for (record, id, run) in held.lock().unwrap_or_else(PoisonError::into_inner).drain(..) {
    let verdict = match consumers {
      0 => run.verdict,
      NOT_RUN_EXIT_CODE => RunVerdict::NotRun,
      _ => RunVerdict::Failed,
    };

    record.ended(id, &RunEnded { verdict, ..run });
  }
}

// What a set reads of its checkouts before it runs: what each saw, what its last pass leaves to check, and
// its plan.
struct Looked {
  seen: Vec<SeenCheckout>,
  grounds: Vec<Option<PassedGround>>,
  plans: Vec<CheckPlan>,
  // What each checkout stood on as it was read, which a run placed elsewhere is recorded with.
  stood: Vec<Standing>,
}

impl Looked {
  // Nothing to narrow by, now or for a later check.
  fn stand_on_nothing(&mut self) {
    self.grounds.fill_with(|| None);

    for one in &mut self.seen {
      one.trees = None;
      one.outside = None;
    }
  }
}

fn look(read: &[(Repository, String)], scope: &SetScope, env: &Env) -> Result<Looked, String> {
  let outside: Vec<Option<Vec<Located>>> = read.iter().map(|(repo, _)| located(repo)).collect();
  let stood = read.iter().map(|(repo, _)| Standing::read(&repo.root)).collect();
  let mut seen = seen_checkouts(read, &outside);
  let grounds = grounds(read, &seen, &outside, scope, env);
  // Planned here even where the run is placed: what a check leaves out is this machine's record to keep.
  let plans = set_plans(read, &grounds, scope.leave_browser)?;

  for (now, plan) in seen.iter_mut().zip(&plans) {
    now.left = (!plan.left.is_empty()).then(|| plan.left.clone());
  }

  Ok(Looked {
    seen,
    grounds,
    plans,
    stood,
  })
}

// Every checkout's plan, each narrowed by its ground; the line saying which one does not read.
fn set_plans(
  read: &[(Repository, String)],
  grounds: &[Option<PassedGround>],
  leave_browser: bool,
) -> Result<Vec<CheckPlan>, String> {
  read
    .iter()
    .zip(grounds)
    .map(|((repo, since), ground)| {
      let ask = CheckAsk {
        since: Some(since.clone()),
        files: vec![],
      };
      let set = SetAsking {
        ground: ground.as_ref(),
        leave_browser,
      };

      plan_over(repo, &ask, set)
        .map_err(|why| fill_shown(&SUITE.check.set_line, &[("repository", &repo.name()), ("line", &why)]))
    })
    .collect()
}

// What a set sees, by repository name and the commits it stands on: every checkout's run is kept with it, so a
// later close can tell what a pass was read against (docs/checks.md, 「The change check over several
// checkouts」).
fn seen_checkouts(read: &[(Repository, String)], outside: &[Option<Vec<Located>>]) -> Vec<SeenCheckout> {
  read
    .iter()
    .zip(outside)
    .map(|((repo, since), located)| SeenCheckout {
      head: commit_named(&repo.root, "HEAD").unwrap_or_default(),
      repository: repo.name(),
      since: since.clone(),
      left: None,
      trees: seen_trees(&repo.root),
      outside: located.as_ref().map(|all| all.iter().map(|one| one.record.clone()).collect()),
      toolchains: Some(toolchain_text(&toolchains(&repo.root))),
    })
    .collect()
}

// Every checkout of a set with its plan, its own log and the command it is kept under.
fn set_members(
  read: Vec<(Repository, String)>,
  plans: Vec<CheckPlan>,
  data: &Path,
  started_ms: i64,
) -> Vec<SetMember> {
  let mut members = Vec::with_capacity(read.len());

  for ((repo, since), mut plan) in read.into_iter().zip(plans) {
    plan.flaky_record = Some(data.to_path_buf());

    if !plan.partial {
      plan.earlier = earlier_times(data, &repo, &plan.since);
    }

    name_mains_current([&mut plan]);
    members.push(SetMember {
      command: checkout_words([(repo.root.display().to_string(), &since)], false).join(" "),
      log: default_log(data, &repo.root, started_ms),
      repo,
      plan,
    });
  }

  members
}

// The set run here: every checkout planned by its own declaration, every checkout's steps that read the tree
// alone run first, then their steps that run part of it one checkout to a worker up to the machine's wide
// seats, and each checkout kept as one test run of kind `check`.
fn set_here(
  read: Vec<(Repository, String)>,
  plans: Vec<CheckPlan>,
  seen: Vec<SeenCheckout>,
  mut consumers: Option<ConsumerRun>,
  log: Option<PathBuf>,
  json: bool,
  mains: &MainCopies<'_>,
) -> u8 {
  let env = mains.env;
  let started = Instant::now();
  let started_ms = now_ms();
  let data = data_root();

  prune_logs(&logs_dir(&data), SystemTime::now());
  let members = set_members(read, plans, &data, started_ms);

  for member in members
    .iter()
    .filter(|member| member.plan.refused.is_none() && !member.plan.steps.is_empty())
  {
    let named = |line: &String| {
      fill_shown(&SUITE.check.set_line, &[("repository", &member.repo.name()), ("line", line)])
    };
    let standing = |line: &str| eprintln!("{}", named(&line.to_owned()));

    match made_ready(&member.repo, &standing) {
      Ok(made) => made.iter().for_each(|line| say_line(&named(line), json)),
      Err(lines) => {
        let code = not_ready(&lines.iter().map(named).collect::<Vec<_>>(), json, started);

        return consumers.map_or(code, |run| {
          run.stops().failed.raise();
          worse(code, said_consumers(run.finish(), json))
        });
      }
    }
  }

  let planned = members.iter().map(|member| &member.plan).filter(|plan| plan.refused.is_none());

  if let Some(line) = server_stops(planned) {
    let code = not_ready(&[line], json, started);

    return consumers.map_or(code, |run| {
      run.stops().failed.raise();
      worse(code, said_consumers(run.finish(), json))
    });
  }

  let roots: Vec<PathBuf> = members.iter().map(|member| member.repo.root.clone()).collect();
  let named = log.map(|log| called_from().join(log));
  let mut log = named.clone().unwrap_or_else(|| default_set_log(&data, &roots, started_ms));

  if let Some(dir) = log.parent() {
    let _ = std::fs::create_dir_all(dir);
  }

  eprintln!(
    "{}",
    fill_shown(
      &SUITE.check.set_open,
      &[("count", &members.len()), ("seats", &Lane::Wide.seats(env).max(1))]
    )
  );

  // Every step says it still runs under its repository's name, and every heavy command under it waits for its
  // own seat in the machine's line.
  // What each checkout stands on as its check begins, which its times are kept on.
  let stood: Vec<Standing> = roots.iter().map(|root| Standing::read(root)).collect();
  let every = Duration::from_secs(SUITE.numbers.check_standing_seconds);
  let names: Vec<(PathBuf, String)> =
    members.iter().map(|member| (member.repo.root.clone(), member.repo.name())).collect();
  let passes: Option<HeldPasses> = consumers.is_some().then(HeldPasses::default);
  let placeable = !runs_here(env);
  let place = placeable.then(|| set_placement_of(env, &roots));
  let moves = place.as_ref().is_some_and(|place| place.moves_set());
  let kept = stays_of(env, place.as_deref(), || set_placement_of(env, &roots));
  let every_step = place.is_some_and(|place| place.sends_every_step());
  let hands = step_hands(placeable, moves, every_step, kept);
  let ran = mains.run_here(|checked: &SetChecked| checked.code, &mut |again| {
    if again {
      // What the first run's passes stood on has moved, and the consumer check it cut is begun anew.
      if let Some(held) = &passes {
        write_passes(held, NOT_RUN_EXIT_CODE);
      }

      consumers = consumers.take().map(ConsumerRun::again);

      // The failed run's log is kept beside the second one's.
      if named.is_none() {
        log = default_set_log(&data, &roots, now_ms());
      }
    }

    let stops = consumers.as_ref().map(ConsumerRun::stops).unwrap_or_default();

    run_set(
      &members,
      &log,
      env,
      &stops,
      &|root, step, stop| {
        let step = step.clone();
        let repository =
          names.iter().find(|(known, _)| known == root).map_or("", |(_, name)| name.as_str());
        let standing = |line: &str| {
          eprintln!(
            "{}",
            fill_shown(&SUITE.check.set_line, &[("repository", &repository), ("line", &line)])
          );
        };

        run_standing(&step, every, &standing, || hands(root, &step, stop))
      },
      &|repo| {
        Box::new(Deferred {
          record: Arc::new(Recorded {
            data_root: data.clone(),
            kind: TestRunKind::Check,
            repository_name: Some(repo.name()),
            set: Some(seen.clone()),
          }),
          passed: passes.clone(),
          told: tells(env).then(|| repo.name()),
        })
      },
      &mut |line| say_line(line, json),
    )
  });
  let checked = match ran {
    Ok(checked) => checked,
    Err(lines) => {
      let code = not_ready(&lines, json, started);

      return consumers.map_or(code, |run| {
        run.stops().failed.raise();
        worse(code, said_consumers(run.finish(), json))
      });
    }
  };

  if checked.code == 0 {
    for ((member, stood), times) in members.iter().zip(&stood).zip(&checked.times) {
      if !member.plan.partial {
        keep_times(&data, &member.repo, stood, times);
      }
    }
  }

  let code = consumers.map_or(checked.code, |run| {
    let consumers = said_consumers(run.finish(), json);

    if let Some(held) = &passes {
      write_passes(held, consumers);
    }

    worse(checked.code, consumers)
  });

  if json {
    let seconds = started.elapsed().as_secs_f64();

    println!("{}", command_run(code, Some(&log), checked.waited_seconds, seconds, None, Vec::new()));
  }

  mains.say_end(code);
  code
}

// Why the steps a check runs in this process stay on a machine the order leaves out: `place` is where the run
// may be placed. It is none where the run is here already, and `placement` is read only where the caller's own
// variable kept it.
fn stays_of(
  env: &Env,
  place: Option<&dyn Placement>,
  placement: impl FnOnce() -> Box<dyn Placement>,
) -> Option<StaysKind> {
  match place {
    None => (kept_by_caller(env) && placement().leaves_here_out()).then_some(StaysKind::Caller),
    Some(place) => place.leaves_here_out().then_some(if place.moves() {
      StaysKind::NoPlace
    } else {
      StaysKind::LocalNeed
    }),
  }
}

// One step of a change check: where the run may be placed, and its heavy steps may move or this machine lacks a
// program of the step, as the `step` verb of this binary, which takes one that waits for a lane's turn to the
// machine that has it; otherwise in this process, staying for `kept`. `every_step` sends those naming no lane
// too.
fn step_hands(
  placeable: bool,
  moves: bool,
  every_step: bool,
  kept: Option<StaysKind>,
) -> impl Fn(&Path, &Step, &Stop) -> TimedRun + Sync {
  let testbed = placeable.then(running_testbed);

  move |root, step, stop| match &testbed {
    Some(testbed) if moves || !missing_programs(&step.step.programs).is_empty() => {
      run_step_apart(testbed, root, step, every_step, stop)
    }
    // A race of each step's own: the first seat had settles it.
    _ => run_step_under(root, step, stop, &kept.map_or_else(Race::default, Race::kept)),
  }
}

// The close's pre-check (docs/checks.md, 「The close's pre-check: `check quick --all`」): every enabled
// quick check and the language check over the whole tree, the function-length check of the change since the
// base, then the Cargo workspace's own formatting and lints — no declared steps and no tests, and the
// changed-paths filter nowhere else: the whole branch stands judged. 1 where anything failed.
fn quick_all(repo: &Repository, env: &Env, since: Option<&str>) -> Said {
  let mut checks = enabled_checks(repo, env);

  if !repo.declaration.check.quick.contains(&QuickCheck::Language) {
    checks.push(language_check_whole(repo, env));
  }

  let since = since.map_or_else(|| default_since(repo), str::to_owned);

  checks.push(function_length_check(repo, &since));

  let mut answer = printed(&checks);

  let workspace = repo.root.join("Cargo.toml").exists().then(|| OwnPackages::of(&repo.root));

  if let Some(own) = workspace.filter(OwnPackages::any) {
    let toolchain = repo.declaration.check.format_toolchain.as_deref();
    let steps = vec![cargo_format(&own, toolchain), cargo_lint(&own)];
    let failed =
      run_static_check(&repo.root, &steps, &mut |text| eprint!("{text}"), &spawn_step, &mut |_| {});

    if failed.is_some() {
      answer.code = 1;
    }
  }

  answer
}

// The static check a deployment's gate passes, alone: the steps the change since the commit reaches, each run
// to its end and said as it ends; 1 where one failed.
fn static_alone(repo: &Repository, steps: &[CheckStep], json: bool) -> Said {
  let started = Instant::now();
  let mut waited = 0.0;
  let mut times = Vec::new();
  let failed =
    run_static_check(&repo.root, steps, &mut |text| eprint!("{text}"), &spawn_step, &mut |done| {
      waited += done.waited_seconds;
      times.push(StepTime {
        step: done.id.clone(),
        took: Duration::try_from_secs_f64(done.waited_seconds + done.ran_seconds).unwrap_or_default(),
        long_tests: done.long_tests.clone(),
      });
    });
  let code = failed.as_ref().map_or(0, |fell| if fell.unprovided { NOT_RUN_EXIT_CODE } else { 1 });

  if !json {
    return Said {
      out: failed.into_iter().map(|fell| fell.line).collect(),
      code,
      ..Said::default()
    };
  }

  // Standard output holds the one command run alone.
  let answer = command_run(code, None, waited, started.elapsed().as_secs_f64(), None, part_times(&times));

  Said {
    out: vec![answer],
    err: failed.into_iter().map(|fell| fell.line).collect(),
    code,
  }
}

// The change check over the files named, or every path changed since the commit named.
fn change(
  (since, files): (Option<String>, Vec<String>),
  log: Option<PathBuf>,
  json: bool,
  repo: &Repository,
  refused: Option<String>,
  mains: &MainCopies<'_>,
) -> u8 {
  let said = &VERBS.check;
  let started = Instant::now();
  let ask = CheckAsk {
    since,
    files: named_files(&files),
  };
  let mut plan = match plan(repo, &ask) {
    Ok(plan) => plan,
    Err(why) => {
      eprintln!("{}", fill_marks(&said.unread, &[("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };

  if let Some(said) = refused {
    plan.refuse(repo, false, said);
  }

  if plan.refused.is_none() && !plan.steps.is_empty() {
    match made_ready(repo, &|line| eprintln!("{line}")) {
      Ok(made) => made.iter().for_each(|line| say_line(line, json)),
      Err(lines) => return not_ready(&lines, json, started),
    }
  }

  if plan.refused.is_none()
    && let Some(line) = server_stops([&plan])
  {
    return not_ready(&[line], json, started);
  }

  let data = data_root();

  prune_logs(&logs_dir(&data), SystemTime::now());
  plan.flaky_record = Some(data.clone());

  let named = log.map(|log| called_from().join(log));
  let mut log = named.clone().unwrap_or_else(|| default_log(&data, &repo.root, now_ms()));

  if let Some(dir) = log.parent() {
    let _ = std::fs::create_dir_all(dir);
  }

  name_mains_current([&mut plan]);
  plan.earlier = earlier_times(&data, repo, &plan.since);

  let stood = Standing::read(&repo.root);
  let every = Duration::from_secs(SUITE.numbers.check_standing_seconds);
  let env = process_env();
  let placeable = !runs_here(&env);
  let place = placeable.then(|| placement_of(&env, &repo.root));
  let moves = place.as_ref().is_some_and(|place| place.moves());
  let kept = stays_of(&env, place.as_deref(), || placement_of(&env, &repo.root));
  let every_step = place.is_some_and(|place| place.sends_every_step());
  let hands = step_hands(placeable, moves, every_step, kept);
  let ran = mains.run_here(|checked: &Ran| checked.code, &mut |again| {
    // The failed run's log is kept beside the second one's.
    if again && named.is_none() {
      log = default_log(&data, &repo.root, now_ms());
    }

    run_check_saying(
      &repo.root,
      &plan,
      &log,
      &|root, step| {
        run_standing(step, every, &|line| eprintln!("{line}"), || hands(root, step, &Stop::default()))
      },
      &mut |line| say_line(line, json),
    )
  });
  let checked = match ran {
    Ok(checked) => checked,
    Err(lines) => return not_ready(&lines, json, started),
  };

  if checked.code == 0 {
    keep_times(&data, repo, &stood, &checked.times);
  }

  if json {
    let seconds = started.elapsed().as_secs_f64();

    println!(
      "{}",
      command_run(checked.code, Some(&log), checked.waited_seconds, seconds, None, Vec::new())
    );
  }

  checked.code
}

/// `setup`: the checkout the call stands in made ready by its setup, as a change check makes it ready
/// (docs/boundary.md, 「`setup`」): 0 ready, 75 where it could not be made ready.
pub fn setup(args: &SetupArgs) -> u8 {
  let repo = match repository() {
    Ok(repo) => repo,
    Err(code) => return code,
  };
  let words = &SUITE.setup;
  let readying = Readying {
    root: &repo.root,
    lines: &setup_lines(&repo),
    data_root: &data_root(),
    always: args.always,
  };
  let say = |line: &str| println!("{line}");

  match ready_checkout(&readying, &|line| run_setup_line(&repo.root, line, &say)) {
    Ok(Ready::Made(count)) => println!("{}", fill_shown(&words.made, &[("count", &count)])),
    Ok(Ready::Already) => println!("{}", words.ready),
    Ok(Ready::Nothing) => println!("{}", words.none),
    Err(not_ready) => {
      for line in not_ready.lines() {
        eprintln!("{line}");
      }

      return NOT_RUN_EXIT_CODE;
    }
  }

  0
}

// The checkout made ready before its steps run (docs/checks.md, 「The checkout's setup」): the line saying its
// setup ran, where it ran; the lines saying why it could not be made ready, where it could not.
pub(crate) fn made_ready(
  repo: &Repository,
  say: &(dyn Fn(&str) + Sync),
) -> Result<Option<String>, Vec<String>> {
  let readying = Readying {
    root: &repo.root,
    lines: &setup_lines(repo),
    data_root: &data_root(),
    always: false,
  };

  match ready_checkout(&readying, &|line| run_setup_line(&repo.root, line, say)) {
    Ok(Ready::Made(count)) => Ok(Some(fill_shown(&SUITE.setup.made, &[("count", &count)]))),
    Ok(_) => Ok(None),
    Err(not_ready) => Err(not_ready.lines()),
  }
}

// The tests of these plans stand on the suite's own database server, which a run that finds it down starts. The
// line saying it did not stand, where a step is handed its address, as a declaring repository's are; where only
// crates' tests would reach it, that is said and the check goes on.
fn server_stops<'a>(plans: impl IntoIterator<Item = &'a CheckPlan>) -> Option<String> {
  let (mut handed, mut tested) = (false, false);

  for plan in plans {
    handed |= plan
      .steps
      .iter()
      .any(|one| one.step.env.iter().any(|(name, _)| name == DATABASE_VARIABLE));
    tested |= !plan.touched.tested_crates.is_empty();
  }

  if !handed && !tested {
    return None;
  }

  let why = test_server_settled().err()?;
  let line = fill_marks(&VERBS.check.server_down, &[("why", &why)]);

  if handed {
    return Some(line);
  }

  eprintln!("{line}");
  None
}

// A check whose checkout could not be made ready: nothing tested, the lines saying why on standard error, and
// with `--json` the command run on standard output; not run.
fn not_ready(lines: &[String], json: bool, started: Instant) -> u8 {
  for line in lines {
    eprintln!("{line}");
  }

  if json {
    println!(
      "{}",
      command_run(NOT_RUN_EXIT_CODE, None, 0.0, started.elapsed().as_secs_f64(), None, Vec::new())
    );
  }

  NOT_RUN_EXIT_CODE
}

// A line of the check: on standard output, on standard error where `--json` keeps standard output for the
// command run.
fn say_line(line: &str, json: bool) {
  if json {
    eprintln!("{line}");
  } else {
    println!("{line}");
  }
}

// The checks' lines, and the code they end with: 1 where any found a fault.
fn printed(checks: &[Checked]) -> Said {
  Said {
    out: checks.iter().flat_map(|check| check.lines.iter().cloned()).collect(),
    code: if checks.iter().any(|check| check.faulted) {
      1
    } else if checks.iter().any(|check| check.unread) {
      NOT_RUN_EXIT_CODE
    } else {
      0
    },
    ..Said::default()
  }
}

/// One part of the quick checks over the repository, a path among its words read from `base`; a check the
/// declaration does not enable is refused.
pub fn checked_part(part: CheckPart, repo: &Repository, env: &Env, base: &Path) -> Said {
  let named = match &part {
    CheckPart::Quick {
      all: false,
      language,
      ..
    } => {
      let mut checks = enabled_checks(repo, env);

      if *language && !repo.declaration.check.quick.contains(&QuickCheck::Language) {
        checks.push(language_check_whole(repo, env));
      }

      return printed(&checks);
    }
    CheckPart::Quick { since, .. } => return quick_all(repo, env, since.as_deref()),
    CheckPart::Copies { json, .. } => return measured(env, *json),
    CheckPart::Tailored { json, .. } => return listed(repo, *json),
    CheckPart::Static {
      since,
      deploying,
      json,
    } => {
      let steps = if *deploying { deploying_steps } else { check_steps };

      return static_alone(repo, &steps(repo, since.as_deref()), *json);
    }
    CheckPart::Wording => QuickCheck::Wording,
    CheckPart::Layout => QuickCheck::Layout,
    CheckPart::Dependencies => QuickCheck::Dependencies,
    CheckPart::Language { .. } => QuickCheck::Language,
    CheckPart::CargoProfile => QuickCheck::CargoProfile,
    CheckPart::PersonalData => QuickCheck::PersonalData,
    CheckPart::Rules => QuickCheck::Rules,
    CheckPart::Names => QuickCheck::Names,
    CheckPart::Plugged => QuickCheck::Plugged,
    CheckPart::SharedVersions { .. } => QuickCheck::SharedVersions,
    CheckPart::Dashes { .. } => QuickCheck::Dashes,
  };

  if !repo.declaration.check.quick.contains(&named) {
    return Said {
      err: vec![fill_marks(&VERBS.check.not_enabled, &[("part", named.name())])],
      code: REFUSED_EXIT_CODE,
      ..Said::default()
    };
  }

  match part {
    CheckPart::Language { settle: true, .. } => settled(repo, env),
    CheckPart::Language { kinds, prefix, .. } if kinds || prefix.is_some() => Said {
      out: language_report(&repo.root, prefix.as_deref(), &repo.declaration.check.people_text),
      ..Said::default()
    },
    CheckPart::Dashes { files, write } => dashes(&files, base, write),
    CheckPart::SharedVersions { report: true } => reported(repo, env),
    _ => printed(&[quick_check(named, repo, env)]),
  }
}

// The lines repeated across the machine's repositories: the counts, then the largest groups with their files,
// as many as fit under the ceiling and the rest counted.
fn measured(env: &Env, json: bool) -> Said {
  let words = &bmo_testbed_core::policy::quick_checks::QUICK_CHECKS.copies;
  let mut report = match copies_report(env) {
    Ok(report) => report,
    Err(why) => {
      return Said {
        err: vec![why],
        code: REFUSED_EXIT_CODE,
        ..Said::default()
      };
    }
  };
  let all = report.groups.len();
  let ceiling = Cut::new("", "");
  let out = if json {
    let written = |groups: &[Group]| serde_json::to_string(groups).unwrap_or_default();
    let kept = cap_items(&report.groups, written, ceiling).kept.len();

    report.groups.truncate(kept);
    report.left = all - kept;

    vec![serde_json::to_string(&report).unwrap_or_default()]
  } else {
    let blocks: Vec<String> = report.groups.iter().take(words.most_groups).map(group_lines).collect();
    let kept = cap_items(&blocks, |kept: &[String]| kept.join("\n"), ceiling).kept;
    let mut out = count_lines(&report);

    out.extend_from_slice(kept);

    if all > kept.len() {
      out.push(fill_shown(&words.report_left, &[("count", &(all - kept.len()))]));
    }

    out
  };

  Said {
    out,
    ..Said::default()
  }
}

// The checkout's lines comparing a name with fixed text, as many as fit under the ceiling and the rest counted.
fn listed(repo: &Repository, json: bool) -> Said {
  let words = &bmo_testbed_core::policy::quick_checks::QUICK_CHECKS.tailored;
  let lines = tailored_report(repo);
  let ceiling = Cut::new("lines", "");
  let out = if json {
    let written = |lines: &[TailoredLine]| serde_json::to_string(lines).unwrap_or_default();
    let capped = cap_items(&lines, written, ceiling);
    let err = capped.note.into_iter().collect();

    return Said {
      out: vec![written(capped.kept)],
      err,
      ..Said::default()
    };
  } else {
    let written: Vec<String> = lines
      .iter()
      .map(|line| {
        fill_shown(&words.report_line, &[("file", &line.path), ("line", &line.line), ("text", &line.text)])
      })
      .collect();
    let capped = cap_items(&written, |kept: &[String]| kept.join("\n"), ceiling);
    let mut out = vec![fill_shown(&words.report_total, &[("count", &lines.len())])];

    out.extend_from_slice(capped.kept);
    out.extend(capped.note);
    out
  };

  Said {
    out,
    ..Said::default()
  }
}

fn count_lines(report: &CopiesReport) -> Vec<String> {
  let words = &bmo_testbed_core::policy::quick_checks::QUICK_CHECKS.copies;
  let total = |kind: &str, count: &Count| {
    fill_shown(
      &words.report_total,
      &[("kind", &kind), ("repeated", &count.repeated), ("total", &count.total)],
    )
  };
  let mut lines =
    vec![total(&words.report_product, &report.product), total(&words.report_test, &report.test)];

  lines.extend(report.unread.iter().map(|what| fill_marks(&words.report_unread, &[("what", what)])));

  lines
}

// One group's line and a line for each of its files.
fn group_lines(group: &Group) -> String {
  let words = &bmo_testbed_core::policy::quick_checks::QUICK_CHECKS.copies;
  let kind = if group.test { &words.report_test } else { &words.report_product };
  let head = fill_shown(
    &words.report_group,
    &[("lines", &group.lines), ("kind", kind), ("count", &group.places.len())],
  );
  let mut lines = vec![head];

  lines.extend(group.places.iter().take(words.most_places).map(|place| {
    fill_shown(
      &words.report_place,
      &[
        ("repository", &place.repository),
        ("path", &place.path),
        ("from", &place.from),
        ("to", &place.to),
      ],
    )
  }));

  if group.places.len() > words.most_places {
    let more = group.places.len() - words.most_places;

    lines.push(fill_shown(&words.report_more_places, &[("count", &more)]));
  }

  lines.join("\n")
}

// Every checkout of the machine's registry held to the shared versions: a line each, cut to whole lines
// under the ceiling, and the count of those that differ; 1 where any differs.
fn reported(repo: &Repository, env: &Env) -> Said {
  let words = &bmo_testbed_core::policy::quick_checks::QUICK_CHECKS.shared_versions;

  match shared_versions_report(repo, env) {
    Ok(report) => {
      let render = |kept: &[String]| kept.join("\n");
      let capped = cap_items(&report.rows, render, Cut::new(&words.report_unit, &words.report_how));
      let mut out: Vec<String> = capped.kept.to_vec();

      out.extend(capped.note);
      out.push(fill_marks(
        &words.report_total,
        &[
          ("differs", &report.differs.to_string()),
          ("all", &report.all.to_string()),
          ("file", &words.file),
        ],
      ));

      Said {
        out,
        code: u8::from(report.differs > 0),
        ..Said::default()
      }
    }
    Err(why) => Said {
      err: vec![why],
      code: 1,
      ..Said::default()
    },
  }
}

// The language ledger lowered to what each file holds now; refused where the declaration names none.
fn settled(repo: &Repository, env: &Env) -> Said {
  let said = &VERBS.check;
  let refused = |why: String| Said {
    err: vec![why],
    code: REFUSED_EXIT_CODE,
    ..Said::default()
  };
  let Some(named) = repo.declaration.check.language_ledger.clone() else {
    let no_input = &bmo_testbed_core::policy::quick_checks::QUICK_CHECKS.no_input;

    return refused(fill_marks(no_input, &[("input", "language_ledger")]));
  };
  let ledger = match repo.path(&named, env) {
    Ok(ledger) => ledger,
    Err(why) => return refused(why),
  };

  match settle(&repo.root, &ledger, &named.to_string_lossy()) {
    Ok(settled) => Said {
      out: vec![fill_marks(
        &said.settled,
        &[
          ("ledger", &named.to_string_lossy()),
          ("lowered", &settled.lowered.to_string()),
          ("kept", &settled.kept.to_string()),
        ],
      )],
      ..Said::default()
    },
    Err(why) => Said {
      err: vec![fill_marks(&said.unsettled, &[("why", &why)])],
      code: 1,
      ..Said::default()
    },
  }
}

/// The dashes between words of the markdown files named, read from `base`: each line that would change shown
/// before and after, and written only where `write` says so.
pub fn dashes(paths: &[String], base: &Path, write: bool) -> Said {
  let said = &VERBS.dashes;
  let full = |path: &str| base.join(path);
  let missing: Vec<&str> = paths.iter().map(String::as_str).filter(|path| !full(path).exists()).collect();

  if !missing.is_empty() {
    return Said {
      err: vec![fill_marks(&said.missing, &[("paths", &missing.join(", "))])],
      code: 1,
      ..Said::default()
    };
  }

  let mut answer = Said::default();
  let mut changed = 0;

  for path in paths {
    let before = match std::fs::read_to_string(full(path)) {
      Ok(text) => text,
      Err(why) => {
        answer
          .err
          .push(fill_marks(&said.unreadable, &[("path", path), ("why", &why.to_string())]));
        answer.code = 1;
        return answer;
      }
    };
    let after = bmo_text::dashes::without_dashes(&before, true);

    if after == before {
      continue;
    }

    let old: Vec<&str> = before.split('\n').collect();
    let lines: Vec<&str> = after.split('\n').collect();
    let moved: Vec<usize> = (0..lines.len()).filter(|at| old.get(*at) != Some(&lines[*at])).collect();

    changed += moved.len();
    answer
      .out
      .push(fill_marks(&said.file, &[("path", path), ("count", &moved.len().to_string())]));

    for at in moved {
      let line = (at + 1).to_string();

      answer.out.push(fill_marks(
        &said.before,
        &[("line", &line), ("text", old.get(at).copied().unwrap_or_default())],
      ));
      answer.out.push(fill_marks(&said.after, &[("line", &line), ("text", lines[at])]));
    }

    if write && let Err(why) = std::fs::write(full(path), &after) {
      answer
        .err
        .push(fill_marks(&said.unreadable, &[("path", path), ("why", &why.to_string())]));
      answer.code = 1;
      return answer;
    }
  }

  answer.out.push(match (changed, write) {
    (0, _) => said.none.clone(),
    (_, true) => fill_marks(&said.written, &[("count", &changed.to_string())]),
    (_, false) => fill_marks(&said.can, &[("count", &changed.to_string())]),
  });
  answer.code = u8::from(changed > 0 && !write);
  answer
}
