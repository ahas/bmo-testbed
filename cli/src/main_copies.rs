//! The main copies brought up before a check or a test reads them, and held still while a bench is laid from
//! them (docs/checks.md, 「The main copies」): to the remote main, asked of it, for a close's check and a check of
//! several checkouts, else to the main git here knows. A close's check is refused where a repository it reads
//! cannot be brought up; any other run says why and goes on.

use std::cell::{OnceCell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bmo_testbed_core::close_line::{CloseEntry, close_line_path, read_close_line};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::main_copy::{CopyLock, MainCopy};
use bmo_testbed_core::missing::MACHINE_VARIABLE;
use bmo_testbed_core::placement::{kept_by_caller, runs_here};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::main_copy::MAIN_COPY;
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, stands_next};
use bmo_testbed_core::verb::data_root;
use bmo_testbed_deploy::expansion::bring_submodules;
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use bmo_testbed_suite::setup::{outdated, setup_lines};
use bmo_testbed_suite::workspace::git_lines;

use crate::check::made_ready;
use crate::read_trees::read_by;

/// The variable a check's steps are handed, so a testbed one of them starts moves no copy under the check.
pub(crate) const MAINS_VARIABLE: &str = "BMO_TESTBED_MAINS_CURRENT";

// How often a held close line is looked at again.
const LINE_LOOK: Duration = Duration::from_millis(500);

// Where each copy moved or already standing there stands, how many moved, and why each of the rest did not.
#[derive(Default)]
struct Moves {
  at: Vec<(usize, String)>,
  count: usize,
  failed: Vec<(usize, String)>,
}

/// The copies brought up, each with the commit it was brought to.
struct Brought {
  copies: Vec<MainCopy>,
  at: Vec<(usize, String)>,
  moved: usize,
  took: Duration,
}

impl Brought {
  fn say(&self, ask: Ask) {
    let words = match ask {
      Ask::Remote => &MAIN_COPY.brought,
      Ask::Known => &MAIN_COPY.brought_known,
    };

    // A command that asks no remote speaks only of a copy it moved.
    if !self.copies.is_empty() && (self.moved > 0 || matches!(ask, Ask::Remote)) {
      eprintln!(
        "{}",
        fill_marks(
          words,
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

/// The main copies as one check of the checkouts at `roots` brings them up and holds them: nothing is done
/// inside a run that has begun.
pub(crate) struct MainCopies<'a> {
  roots: &'a [PathBuf],
  pub(crate) env: &'a Env,
  // The holders of close lines this check has waited its whole wait for, never waited for again.
  given_up: RefCell<HashSet<(i64, i64)>>,
  refusal: RefCell<Option<String>>,
  // The copies as last brought up, and those moved by this check and not yet set up.
  copies: RefCell<Vec<MainCopy>>,
  moved: RefCell<Vec<MainCopy>>,
  // What a failed run is told of its branch, said once more at its end.
  behind: RefCell<Vec<String>>,
}

// Where a copy is brought to: the remote's main, asked of it, or the main this machine already knows.
#[derive(Clone, Copy)]
enum Ask {
  Remote,
  Known,
}

impl<'a> MainCopies<'a> {
  pub(crate) fn new(roots: &'a [PathBuf], env: &'a Env) -> Self {
    Self {
      roots,
      env,
      given_up: RefCell::default(),
      refusal: RefCell::default(),
      copies: RefCell::default(),
      moved: RefCell::default(),
      behind: RefCell::default(),
    }
  }

  /// Every main copy brought up; the line refusing a close's check where a repository it reads cannot be.
  pub(crate) fn bring_up(&self) -> Result<(), String> {
    if within_a_run(self.env) {
      return Ok(());
    }

    let ask = self.ask();

    self.brought(ask)?.say(ask);

    if !stands_next(self.env) {
      self.say_behind();
    }

    Ok(())
  }

  // A merge on this machine moves the main git here knows as it pushes, so only a close's check and a check of
  // several checkouts ask the remotes.
  fn ask(&self) -> Ask {
    if stands_next(self.env) || self.roots.len() > 1 { Ask::Remote } else { Ask::Known }
  }

  /// `run` in this checkout, the copies it reads that were moved set up first, and once more, with `true`, where
  /// it failed while one of them moved under it; the second answer is then the answer. The lines saying why
  /// where a moved copy could not be set up, nothing run.
  pub(crate) fn run_here<T>(
    &self,
    code_of: impl Fn(&T) -> u8,
    run: &mut dyn FnMut(bool) -> T,
  ) -> Result<T, Vec<String>> {
    self.set_up_read()?;

    let before = self.heads();
    let first = run(false);

    if matches!(code_of(&first), 0 | NOT_RUN_EXIT_CODE) {
      return Ok(first);
    }

    let under = self.read_names(
      self
        .copies
        .borrow()
        .iter()
        .zip(&before)
        .filter(|(copy, head)| copy.head() != **head)
        .map(|(copy, _)| copy),
    );

    if under.is_empty() {
      return Ok(first);
    }

    eprintln!("{}", fill_marks(&MAIN_COPY.moved_under, &[("repositories", &under.join(", "))]));

    let ask = self.ask();
    let again = self.brought(ask).map_err(|why| vec![why]).and_then(|brought| {
      brought.say(ask);
      self.set_up_read()
    });

    match again {
      Ok(()) => Ok(run(true)),
      Err(lines) => {
        lines.iter().for_each(|line| eprintln!("{line}"));
        Ok(first)
      }
    }
  }

  /// Said last where a run failed on a branch behind its main that read newer commits of another repository.
  pub(crate) fn say_end(&self, code: u8) {
    if code != 0 && code != NOT_RUN_EXIT_CODE {
      self.behind.borrow().iter().for_each(|line| eprintln!("{line}"));
    }
  }

  fn heads(&self) -> Vec<Option<String>> {
    self.copies.borrow().iter().map(MainCopy::head).collect()
  }

  // The names of those copies the checkouts read.
  fn read_names<'c>(&self, copies: impl Iterator<Item = &'c MainCopy>) -> Vec<String> {
    let read = OnceCell::new();

    copies.filter(|copy| is_read(&read, self.roots, copy)).map(name_of).collect()
  }

  /// The copies the checkouts read that were moved here, or whose setup another's move left behind, set up as a
  /// checkout is before its check.
  pub(crate) fn set_up_read(&self) -> Result<(), Vec<String>> {
    let moved = self.moved.take();
    let data = data_root();
    let read = OnceCell::new();
    let copies = self.copies.borrow();
    // The cheap questions first: what the checkouts read takes longer to tell.
    let due = each_at_once(&copies, |copy| {
      let repo = Repository::read(&copy.tree).ok()?;
      let due =
        moved.iter().any(|one| one.tree == copy.tree) || outdated(&data, &copy.tree, || setup_lines(&repo));

      (due && !setup_lines(&repo).is_empty()).then_some(repo)
    });

    for (copy, repo) in copies.iter().zip(due) {
      let Some(repo) = repo else { continue };

      if !is_read(&read, self.roots, copy) {
        continue;
      }

      if let Some(line) = made_ready(&repo, &|line| eprintln!("{line}"))? {
        eprintln!("{}: {line}", repo.name());
      }
    }

    Ok(())
  }

  // Each checkout behind its main whose reading holds newer commits than its branch's base, said now and kept
  // for the end of a failed run.
  fn say_behind(&self) {
    let copies = self.copies.borrow();

    for root in self.roots {
      let Some(behind) = behind_of(root, &copies) else { continue };
      let values = behind.values();
      let values = values.each_ref().map(|(name, value)| (*name, value.as_str()));

      eprintln!("{}", fill_marks(&MAIN_COPY.behind, &values));
      self.behind.borrow_mut().push(fill_marks(&MAIN_COPY.behind_failed, &values));
    }
  }

  /// The copies brought up again and held still until the locks are dropped; none where a close's check is
  /// refused, the line saying why kept for `say_refusal`.
  pub(crate) fn hold(&self) -> Option<Vec<CopyLock>> {
    self.held().map_err(|why| *self.refusal.borrow_mut() = Some(why)).ok()
  }

  pub(crate) fn say_refusal(&self) {
    if let Some(why) = self.refusal.take() {
      eprintln!("{why}");
    }
  }

  fn held(&self) -> Result<Vec<CopyLock>, String> {
    if within_a_run(self.env) {
      return Ok(Vec::new());
    }

    for round in 1..=MAIN_COPY.rounds {
      let ask = self.ask();
      let brought = self.brought(ask)?;

      if brought.moved > 0 {
        brought.say(ask);
      }

      let (held, locked) = self.still(&brought.copies)?;
      let stable = brought
        .at
        .iter()
        .filter(|(at, _)| locked.contains(at))
        .all(|(at, commit)| brought.copies[*at].head().as_ref() == Some(commit));

      if !stable && round == MAIN_COPY.rounds {
        refused(MAIN_COPY.moving.clone(), self.env)?;
      }

      if stable || round == MAIN_COPY.rounds {
        return Ok(held);
      }
    }

    Ok(Vec::new())
  }

  // The copies held shared, with their places; a busy one is waited for only where the check reads it.
  fn still(&self, copies: &[MainCopy]) -> Result<(Vec<CopyLock>, HashSet<usize>), String> {
    let read = OnceCell::new();
    let mut held = Vec::with_capacity(copies.len());
    let mut locked = HashSet::new();

    for (at, copy) in copies.iter().enumerate() {
      let lock = match copy.held_still(Duration::ZERO) {
        Ok(lock) => lock,
        Err(_) if !is_read(&read, self.roots, copy) => continue,
        Err(_) => match copy.held_still(Duration::from_secs(MAIN_COPY.lock_seconds)) {
          Ok(lock) => lock,
          Err(why) => {
            refused(unmoved(copy, &why), self.env)?;
            continue;
          }
        },
      };

      locked.insert(at);
      held.push(lock);
    }

    Ok((held, locked))
  }
}

fn within_a_run(env: &Env) -> bool {
  (runs_here(env) && !kept_by_caller(env))
    || [MACHINE_VARIABLE, MAINS_VARIABLE]
      .iter()
      .any(|variable| env.get(*variable).is_some_and(|value| !value.is_empty()))
}

// A checkout behind its own main, and the repositories it reads that hold commits newer than its branch's base.
struct Behind {
  repository: String,
  main: String,
  count: u64,
  newer: Vec<String>,
}

impl Behind {
  fn values(&self) -> [(&'static str, String); 4] {
    [
      ("repository", self.repository.clone()),
      ("main", self.main.clone()),
      ("count", self.count.to_string()),
      ("repositories", self.newer.join(", ")),
    ]
  }
}

// None where the checkout stands on its main, or what it reads holds nothing newer than its base.
fn behind_of(root: &Path, copies: &[MainCopy]) -> Option<Behind> {
  let repo = Repository::read(root).ok()?;
  let main = repo.declaration.check.main.clone();
  let head = MainBranch::new(root, &main).head().ok()?;
  let line = |dir: &Path, args: &[&str]| git_lines(dir, args).ok()?.into_iter().next();
  let count: u64 = line(root, &["rev-list", "--count", &format!("HEAD..{head}")])?.parse().ok()?;

  if count == 0 {
    return None;
  }

  let base = line(root, &["merge-base", "HEAD", &head])?;
  let made =
    |dir: &Path, commit: &str| line(dir, &["log", "-1", "--format=%ct", commit])?.parse::<i64>().ok();
  let since = made(root, &base)?;
  let newer = each_at_once(copies, |copy| made(&copy.tree, "HEAD").is_some_and(|at| at > since));
  let later: Vec<&MainCopy> =
    copies.iter().zip(newer).filter_map(|(copy, newer)| newer.then_some(copy)).collect();

  if later.is_empty() {
    return None;
  }

  let read = OnceCell::new();
  let roots = [root.to_path_buf()];
  let newer: Vec<String> =
    later.into_iter().filter(|copy| is_read(&read, &roots, copy)).map(name_of).collect();

  (!newer.is_empty()).then(|| Behind {
    repository: repo.name(),
    main,
    count,
    newer,
  })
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

  let bases = read_registry(&registry, env).map_err(|fault| unread(fault.to_string()))?;

  for copy in each_at_once(&bases, |base| MainCopy::of_base(base)).into_iter().flatten() {
    if !checked.contains(&copy.tree) && !copies.iter().any(|one| one.tree == copy.tree) {
      copies.push(copy);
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

// `ask` run for every item at once, each answer at its item's place.
fn each_at_once<T: Sync, R: Send>(items: &[T], ask: impl Fn(&T) -> R + Sync) -> Vec<R> {
  std::thread::scope(|scope| {
    let ask = &ask;
    let asked: Vec<_> = items.iter().map(|item| scope.spawn(move || ask(item))).collect();

    asked
      .into_iter()
      .map(|one| one.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
      .collect()
  })
}

// The trees the checkouts read; none where one cannot be told, which counts every repository as read.
fn trees_read(roots: &[PathBuf]) -> Option<HashSet<PathBuf>> {
  let mut read = HashSet::new();

  for root in roots {
    read.extend(read_by(root)?);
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
fn line_holder(data: &Path, copy: &MainCopy, roots: &[PathBuf]) -> Option<CloseEntry> {
  let holder = read_close_line(&close_line_path(data, &copy.base)?).holder?;
  let held = std::fs::canonicalize(&holder.checkout).ok();
  let own = roots.iter().any(|root| held.is_some() && std::fs::canonicalize(root).ok() == held);

  (!own).then_some(holder)
}

fn line_holders(copies: &[MainCopy], roots: &[PathBuf]) -> Vec<Option<CloseEntry>> {
  let data = data_root();

  copies.iter().map(|copy| line_holder(&data, copy, roots)).collect()
}

impl MainCopies<'_> {
  // Every remote asked, and asked again for a repository read whose close line was held before or after the
  // asking, once that line is free: a push under way then, or ended meanwhile, leaves no older answer.
  fn asked(
    &self,
    copies: &[MainCopy],
    read: &OnceCell<Option<HashSet<PathBuf>>>,
  ) -> Vec<Result<Option<String>, String>> {
    let before = line_holders(copies, self.roots);
    let mut answers = each_at_once(copies, wanted);
    let after = line_holders(copies, self.roots);
    let data = data_root();
    let limit = Duration::from_secs(MAIN_COPY.line_seconds);
    let started = Instant::now();
    let held = (0..copies.len()).filter(|&at| before[at].is_some() || after[at].is_some());

    for at in held {
      let copy = &copies[at];

      if !is_read(read, self.roots, copy) {
        continue;
      }

      while let Some(holder) = line_holder(&data, copy, self.roots) {
        let known = (holder.pid, holder.asked);

        if self.given_up.borrow().contains(&known) {
          break;
        }

        if started.elapsed() >= limit {
          self.given_up.borrow_mut().insert(known);
          let seconds = limit.as_secs().to_string();
          let values = [("repository", name_of(copy)), ("who", holder.words()), ("seconds", seconds)];
          let values = values.each_ref().map(|(name, value)| (*name, value.as_str()));

          eprintln!("{}", fill_marks(&MAIN_COPY.line_held, &values));
          break;
        }

        std::thread::sleep(LINE_LOOK);
      }

      answers[at] = wanted(copy);
    }

    answers
  }
}

// One copy moved to `commit` under its lock, waited for up to `limit`, its submodules with it; whether it
// moved. One whose submodules cannot be brought goes back, so the next try moves it again.
fn moved(copy: &MainCopy, commit: &str, limit: Duration) -> Result<bool, String> {
  if copy.head().as_deref() == Some(commit) {
    return Ok(false);
  }

  let _alone = copy.held_alone(limit)?;
  let Some(before) = copy.head() else {
    return Err(MAIN_COPY.headless.clone());
  };

  if before == commit {
    return Ok(false);
  }

  let git = |line: &[String], cwd: &Path| bmo_testbed_deploy::run::run_quiet(line, Some(cwd));
  let submodules = || bring_submodules(&copy.tree, &data_root(), &git);

  copy.check_out(commit)?;

  if let Err(why) = submodules() {
    copy.check_out(&before)?;
    let _ = submodules();
    return Err(why);
  }

  Ok(true)
}

// The main this machine already knows of a copy whose remote cannot be asked, where it lies ahead of the copy.
fn known(copy: &MainCopy) -> Option<String> {
  let repo = Repository::read(&copy.base).ok()?;
  let known = MainBranch::new(&copy.base, &repo.declaration.check.main).published_head().ok()?;

  // Most copies already stand there, which takes no git to tell.
  (copy.head().as_ref() == Some(&known) || copy.precedes(&known)).then_some(known)
}

impl MainCopies<'_> {
  // Every remote asked first and the repositories read judged, so a refusal moves nothing; then each copy moved
  // by itself.
  fn brought(&self, ask: Ask) -> Result<Brought, String> {
    let started = Instant::now();
    let copies = match copies(self.roots, self.env) {
      Ok(copies) => copies,
      Err(line) => {
        refused(line, self.env)?;
        Vec::new()
      }
    };
    let read = OnceCell::new();
    let answers = match ask {
      Ask::Remote => self.asked(&copies, &read),
      Ask::Known => each_at_once(&copies, |copy| Ok(known(copy))),
    };

    for (copy, answer) in copies.iter().zip(&answers) {
      if let Err(why) = answer
        && is_read(&read, self.roots, copy)
      {
        refused(unmoved(copy, why), self.env)?;
      }
    }

    let Moves { at, count, failed } = self.moved_all(&copies, &answers, &read);
    // A moved manifest may name a tree the checkouts did not read before.
    let read = OnceCell::new();
    let unasked = answers
      .iter()
      .enumerate()
      .filter_map(|(place, answer)| answer.as_ref().err().map(|why| (place, why.clone())))
      .filter(|_| stands_next(self.env));

    for (place, why) in failed.into_iter().chain(unasked) {
      if is_read(&read, self.roots, &copies[place]) {
        refused(unmoved(&copies[place], &why), self.env)?;
      }
    }

    *self.copies.borrow_mut() = copies.clone();

    Ok(Brought {
      copies,
      at,
      moved: count,
      took: started.elapsed(),
    })
  }

  // Each copy moved to its answer, or to the main already known where none came. A busy copy is waited for only where the check reads it.
  fn moved_all(
    &self,
    copies: &[MainCopy],
    answers: &[Result<Option<String>, String>],
    read: &OnceCell<Option<HashSet<PathBuf>>>,
  ) -> Moves {
    let limit = Duration::from_secs(MAIN_COPY.lock_seconds);
    let mut moves = Moves::default();

    for (place, (copy, answer)) in copies.iter().zip(answers).enumerate() {
      let target = match answer {
        Ok(commit) => commit.clone(),
        Err(_) => known(copy),
      };
      let Some(commit) = target else { continue };
      let tried = moved(copy, &commit, Duration::ZERO).or_else(|why| {
        if is_read(read, self.roots, copy) { moved(copy, &commit, limit) } else { Err(why) }
      });

      match tried {
        Ok(did) => {
          if did {
            self.moved.borrow_mut().push(copy.clone());
          }

          moves.count += usize::from(did);
          moves.at.push((place, commit));
        }
        Err(why) => moves.failed.push((place, why)),
      }
    }

    moves
  }
}
