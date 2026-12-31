//! The main copies brought up to their remote main before a check reads them, and held still while a bench is
//! laid from them (docs/checks.md, 「The main copies」). A close's check is refused where a repository it reads
//! cannot be brought up; any other check says why and goes on.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bmo_testbed_core::close_line::{close_line_path, read_close_line};
use bmo_testbed_core::declaration::{Repository, root_of};
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::main_copy::{CopyLock, MainCopy};
use bmo_testbed_core::missing::MACHINE_VARIABLE;
use bmo_testbed_core::placement::{kept_by_caller, runs_here};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::main_copy::MAIN_COPY;
use bmo_testbed_core::turn::{Env, stands_next};
use bmo_testbed_core::verb::data_root;
use bmo_testbed_deploy::expansion::{Reach, bring_submodules, outside_trees};
use bmo_testbed_suite::dependents::{read_registry, registry_path};

// How often a held close line is looked at again.
const LINE_LOOK: Duration = Duration::from_millis(500);

/// The copies brought up, each with the commit it was brought to.
struct Brought {
  copies: Vec<MainCopy>,
  at: Vec<(usize, String)>,
  moved: usize,
  took: Duration,
}

impl Brought {
  fn say(&self) {
    if !self.copies.is_empty() {
      eprintln!(
        "{}",
        fill_marks(
          &MAIN_COPY.brought,
          &[
            ("moved", &self.moved.to_string()),
            ("count", &self.copies.len().to_string()),
            ("seconds", &format!("{:.1}", self.took.as_secs_f64())),
          ]
        )
      );
    }
  }
}

/// Every main copy brought up to its remote main for a check of the checkouts at `roots`; the line refusing a
/// close's check where a repository it reads cannot be. Nothing is done inside a run that has begun.
pub(crate) fn bring_up(roots: &[PathBuf], env: &Env) -> Result<(), String> {
  if within_a_run(env) {
    return Ok(());
  }

  brought(roots, env)?.say();
  Ok(())
}

/// The copies brought up again and held still until the locks are dropped; the line refusing a close's check
/// where they cannot be.
pub(crate) fn hold(roots: &[PathBuf], env: &Env) -> Result<Vec<CopyLock>, String> {
  if within_a_run(env) {
    return Ok(Vec::new());
  }

  let limit = Duration::from_secs(MAIN_COPY.lock_seconds);

  for round in 1..=MAIN_COPY.rounds {
    let brought = brought(roots, env)?;

    if brought.moved > 0 {
      brought.say();
    }

    let mut held = Vec::with_capacity(brought.copies.len());

    for copy in &brought.copies {
      match copy.held_still(limit) {
        Ok(lock) => held.push(lock),
        Err(why) => refused(unmoved(copy, &why), env)?,
      }
    }

    let stable = brought
      .at
      .iter()
      .all(|(at, commit)| brought.copies[*at].head().as_ref() == Some(commit));

    if !stable && round == MAIN_COPY.rounds {
      refused(MAIN_COPY.moving.clone(), env)?;
    }

    if stable || round == MAIN_COPY.rounds {
      return Ok(held);
    }
  }

  Ok(Vec::new())
}

fn within_a_run(env: &Env) -> bool {
  (runs_here(env) && !kept_by_caller(env)) || env.get(MACHINE_VARIABLE).is_some_and(|name| !name.is_empty())
}

// A close's check ends on the line; any other says it and goes on.
fn refused(line: String, env: &Env) -> Result<(), String> {
  if stands_next(env) {
    return Err(line);
  }

  eprintln!("{line}");
  Ok(())
}

fn unmoved(copy: &MainCopy, why: &str) -> String {
  fill_marks(&MAIN_COPY.unmoved, &[("repository", &name_of(copy)), ("why", why)])
}

fn name_of(copy: &MainCopy) -> String {
  Repository::read(&copy.base).map_or_else(|_| copy.tree.display().to_string(), |repo| repo.name())
}

// The marked copies of every checkout the registry names, a checkout under check left out.
fn copies(roots: &[PathBuf], env: &Env) -> Result<Vec<MainCopy>, String> {
  let unread = |why: String| fill_marks(&MAIN_COPY.unreadable, &[("why", &why)]);
  let registry = registry_path(&data_root(), env).map_err(unread)?;
  let checked: Vec<PathBuf> = roots.iter().filter_map(|root| std::fs::canonicalize(root).ok()).collect();
  let mut copies: Vec<MainCopy> = Vec::new();

  for base in read_registry(&registry, env).map_err(|fault| unread(fault.to_string()))? {
    for copy in MainCopy::of_base(&base) {
      if !checked.contains(&copy.tree) && !copies.iter().any(|one| one.tree == copy.tree) {
        copies.push(copy);
      }
    }
  }

  Ok(copies)
}

// The commit a copy is to stand at, fetched where this machine lacks it; none where it follows no remote.
fn wanted(copy: &MainCopy) -> Result<Option<String>, String> {
  let repo = Repository::read(&copy.base).map_err(|refusal| refusal.0)?;
  let main = MainBranch::new(&copy.base, &repo.declaration.check.main);
  let Some(mut asked) = main.remote_commit()? else {
    return Ok(None);
  };

  for _ in 0..MAIN_COPY.rounds {
    if main.published_head().is_ok_and(|known| known == asked) {
      break;
    }

    main.fetch()?;

    if main.published_head()? == asked {
      break;
    }

    // The remote moved between the asking and the fetch, or a stale answer was given.
    let Some(again) = main.remote_commit()? else { break };

    asked = again;
  }

  main.published_head().map(Some)
}

// Every remote asked at once, each answer at its copy's place.
fn all_wanted(copies: &[MainCopy]) -> Vec<Result<Option<String>, String>> {
  std::thread::scope(|scope| {
    let asked: Vec<_> = copies.iter().map(|copy| scope.spawn(move || wanted(copy))).collect();

    asked
      .into_iter()
      .map(|one| one.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
      .collect()
  })
}

// The trees the checkouts read outside themselves, by their repositories' tops; none where they cannot be
// told, which counts every repository as read.
fn trees_read(roots: &[PathBuf]) -> Option<HashSet<PathBuf>> {
  let mut read = HashSet::new();

  for root in roots {
    let repo = Repository::read(root).ok()?;
    let built = outside_trees(root, root, Reach::Chained).ok()?;
    let declared = repo.declaration.test.sibling_trees.iter().map(|tree| root.join(tree));

    read.extend(
      built
        .into_iter()
        .chain(declared)
        .filter_map(|tree| std::fs::canonicalize(tree).ok())
        .filter_map(|tree| std::fs::canonicalize(root_of(&tree)?).ok()),
    );
  }

  Some(read)
}

fn is_read(read: &OnceCell<Option<HashSet<PathBuf>>>, roots: &[PathBuf], copy: &MainCopy) -> bool {
  read
    .get_or_init(|| trees_read(roots))
    .as_ref()
    .is_none_or(|trees| trees.contains(&copy.tree))
}

// Who holds the close line of the copy's repository, one of the checkouts under check aside.
fn line_holder(data: &Path, copy: &MainCopy, roots: &[PathBuf]) -> Option<String> {
  let holder = read_close_line(&close_line_path(data, &copy.base)?).holder?;
  let held = std::fs::canonicalize(&holder.checkout).ok();
  let own = roots.iter().any(|root| held.is_some() && std::fs::canonicalize(root).ok() == held);

  (!own).then(|| holder.words())
}

// The close lines of the repositories read waited for, so a push under way ends, and their remotes asked again.
fn after_lines(
  copies: &[MainCopy],
  answers: &mut [Result<Option<String>, String>],
  roots: &[PathBuf],
  read: &OnceCell<Option<HashSet<PathBuf>>>,
) {
  let data = data_root();
  let held: Vec<usize> = (0..copies.len())
    .filter(|&at| line_holder(&data, &copies[at], roots).is_some() && is_read(read, roots, &copies[at]))
    .collect();
  let limit = Duration::from_secs(MAIN_COPY.line_seconds);
  let started = Instant::now();

  for at in held {
    let copy = &copies[at];

    while let Some(who) = line_holder(&data, copy, roots) {
      if started.elapsed() >= limit {
        eprintln!(
          "{}",
          fill_marks(
            &MAIN_COPY.line_held,
            &[("repository", &name_of(copy)), ("who", &who), ("seconds", &limit.as_secs().to_string())]
          )
        );
        break;
      }

      std::thread::sleep(LINE_LOOK);
    }

    answers[at] = wanted(copy);
  }
}

// One copy moved to `commit` under its lock, its submodules with it; whether it moved.
fn moved(copy: &MainCopy, commit: &str) -> Result<bool, String> {
  if copy.head().as_deref() == Some(commit) {
    return Ok(false);
  }

  let _alone = copy.held_alone(Duration::from_secs(MAIN_COPY.lock_seconds))?;

  if copy.head().as_deref() == Some(commit) {
    return Ok(false);
  }

  let git = |line: &[String], cwd: &Path| bmo_testbed_deploy::run::run_quiet(line, Some(cwd));

  copy.check_out(commit)?;
  bring_submodules(&copy.tree, &data_root(), &git)?;
  Ok(true)
}

// The main this machine already knows of a copy whose remote cannot be asked, where it lies ahead of the copy.
fn known(copy: &MainCopy) -> Option<String> {
  let repo = Repository::read(&copy.base).ok()?;
  let known = MainBranch::new(&copy.base, &repo.declaration.check.main).published_head().ok()?;
  copy.precedes(&known).then_some(known)
}

// Every remote asked first and the repositories read judged, so a refusal moves nothing; then each copy moved
// by itself.
fn brought(roots: &[PathBuf], env: &Env) -> Result<Brought, String> {
  let started = Instant::now();
  let copies = match copies(roots, env) {
    Ok(copies) => copies,
    Err(line) => {
      refused(line, env)?;
      Vec::new()
    }
  };
  let mut answers = all_wanted(&copies);
  let read = OnceCell::new();

  after_lines(&copies, &mut answers, roots, &read);

  for (copy, answer) in copies.iter().zip(&answers) {
    if let Err(why) = answer
      && is_read(&read, roots, copy)
    {
      refused(unmoved(copy, why), env)?;
    }
  }

  let mut at = Vec::new();
  let mut count = 0;
  let mut failed = Vec::new();

  for (place, (copy, answer)) in copies.iter().zip(&answers).enumerate() {
    let target = match answer {
      Ok(commit) => commit.clone(),
      Err(_) => known(copy),
    };
    let Some(commit) = target else { continue };

    match moved(copy, &commit) {
      Ok(did) => {
        count += usize::from(did);
        at.push((place, commit));
      }
      Err(why) => failed.push((place, why)),
    }
  }

  // A moved manifest may name a tree the checkouts did not read before.
  let read = OnceCell::new();
  let unasked = answers
    .iter()
    .enumerate()
    .filter_map(|(place, answer)| answer.as_ref().err().map(|why| (place, why.clone())));

  for (place, why) in failed.into_iter().chain(unasked.filter(|_| stands_next(env))) {
    if is_read(&read, roots, &copies[place]) {
      refused(unmoved(&copies[place], &why), env)?;
    }
  }

  Ok(Brought {
    copies,
    at,
    moved: count,
    took: started.elapsed(),
  })
}
