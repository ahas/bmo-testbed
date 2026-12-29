//! `nightly`: the nightly round over the machine's repositories (docs/suite.md, 「The nightly round」). It first
//! reads the main branch's head of every checkout the machine's registry names, then, one checkout at a time,
//! skips a repository whose head already has a passed whole suite in the record, and otherwise runs the whole
//! suite at that head in the repository's own tree of the daily whole run, so the gates that take a passed
//! whole suite find one; a suite that failed is run a second time. Once the round has ended, one
//! `nightly-suites-failed` event names every repository that failed, was not run or passed only on its second
//! run, sent to the machine's own hook; a round whose every run passed the first time says nothing.
//!
//! It never runs in its caller's process but with `--dry-run`: called from anywhere but its own unit, it
//! starts that unit and ends. One round at a time on a machine.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::env_file::assigned;
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::machine_hook::{MACHINE_ENV_FILE, machine_hook};
use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::nightly::NIGHTLY;
use bmo_testbed_core::queue::{LockWait, now_ms, take_lock};
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root, home_of};
use bmo_testbed_deploy::deployment::passed_suite;
use bmo_testbed_deploy::expansion::PinnedHeads;
use bmo_testbed_deploy::run::stamp_for_name;
use bmo_testbed_deploy::tree::short;
use bmo_testbed_deploy::unit::{DeployUnitStart, deploy_unit_of_process, start_deploy_unit, this_again};
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use bmo_testbed_suite::fence::SUITE_SLICE;
use bmo_testbed_suite::set::{SetRead, read_set};
use chrono::{DateTime, NaiveTime, TimeZone};
use serde_json::{Value, json};

use crate::full::{FullHands, Machine, Round, own_tree, read_start, run_full, runs_folder, write_start};
use crate::words::NightlyArgs;
use bmo_testbed_suite::static_check::Fell;

/// What a round's unit is called by where it is started by hand; the timer's service is `bmo-nightly-suites`.
pub const UNIT_PREFIX: &str = "bmo-nightly-suites-";
/// The variable naming the time of day a round is due at.
pub const AT_VARIABLE: &str = "BMO_TESTBED_NIGHTLY_AT";
/// The variable naming the set's folder, whose group folders' repositories a round reads as a release does.
pub const SET_VARIABLE: &str = "BMO_TESTBED_SET";
/// The variable naming the set's checkouts kept outside its folder, as a list of paths.
pub const SET_WITH_VARIABLE: &str = "BMO_TESTBED_SET_WITH";
/// The event a round sends where any repository did not pass at its first run.
pub const EVENT: &str = "nightly-suites-failed";
// The outcome of a repository whose second run passed.
const PASSED_AGAIN: &str = "passed-again";

/// A fresh unit name for one round started by hand.
pub fn unit_name(now_ms: i64) -> String {
  format!("{UNIT_PREFIX}{now_ms}")
}

/// The round's own folder under the data root, where its start time stands.
pub fn round_folder(data_root: &Path) -> PathBuf {
  data_root.join("testbed").join(&NIGHTLY.folder)
}

/// The time of day a round is due at: the one `BMO_TESTBED_NIGHTLY_AT` names in the environment, else in the
/// machine's testbed environment file, else the policy's; a value that is no `HH:MM` means the policy's, and
/// the line saying so comes with it.
pub fn due_at(env: &Env, data_root: &Path) -> (NaiveTime, Option<String>) {
  let policy = NaiveTime::parse_from_str(&NIGHTLY.at, "%H:%M").unwrap_or_else(|why| {
    panic!("the testbed's policy nightly.toml names `at` {} as no HH:MM: {why}", NIGHTLY.at)
  });
  let named = env
    .get(AT_VARIABLE)
    .filter(|value| !value.trim().is_empty())
    .cloned()
    .or_else(|| assigned(&data_root.join(MACHINE_ENV_FILE), AT_VARIABLE));
  let Some(named) = named else {
    return (policy, None);
  };

  match NaiveTime::parse_from_str(named.trim(), "%H:%M") {
    Ok(at) => (at, None),
    Err(_) => (policy, Some(fill_marks(&NIGHTLY.run.bad_at, &[("value", &named), ("at", &NIGHTLY.at)]))),
  }
}

/// Whether a round is due at `now`: the moment it is due since, where the clock has shown `at` within the
/// policy's window and no round started since; otherwise the line saying why none starts.
pub fn due<Tz: TimeZone>(
  at: NaiveTime,
  now: &DateTime<Tz>,
  started: Option<i64>,
) -> Result<DateTime<Tz>, String> {
  let said = &NIGHTLY.run;
  let shown = at.format("%H:%M").to_string();
  let since = crate::full::latest_due(at, now).ok_or_else(|| {
    fill_marks(&said.window_passed, &[("hours", &NIGHTLY.window_hours.to_string()), ("due", &shown)])
  })?;

  if now.clone().signed_duration_since(since.clone())
    >= chrono::Duration::hours(i64::from(NIGHTLY.window_hours))
  {
    return Err(fill_marks(
      &said.window_passed,
      &[("hours", &NIGHTLY.window_hours.to_string()), ("due", &shown)],
    ));
  }

  if let Some(started) = started.filter(|started| *started >= since.timestamp_millis()) {
    let at = DateTime::from_timestamp_millis(started).unwrap_or_default().to_rfc3339();

    return Err(fill_marks(&said.started_since, &[("started", &at), ("due", &shown)]));
  }

  Ok(since)
}

/// A checkout of the round whose declaration reads: its declared name and its root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
  pub name: String,
  pub root: PathBuf,
}

/// A checkout of the round, or the path of one whose declaration does not read and why.
pub type Checkout = Result<Member, (PathBuf, String)>;

/// What a round goes through: the set's repositories and the registry's checkouts, in that order, and the
/// folders of the set passed over with why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roster {
  pub checkouts: Vec<Checkout>,
  pub passed_over: Vec<(PathBuf, String)>,
}

/// How one repository's run that did not pass ended: its verdict, the failing setup step where that was it,
/// its log, and each failing unit with its package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Failure {
  pub verdict: String,
  pub step: Option<String>,
  pub log: Option<String>,
  pub units: Vec<(String, Option<String>)>,
}

/// What one repository's run came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Came {
  Passed,
  Failed(Failure),
  NotRun(String),
}

/// Everything a round reaches, so a test holds each path.
pub trait NightlyHands {
  /// The repositories of the set the settings name and the checkouts the machine's registry names; why where
  /// the registry does not read, with its path, or where the set's folder stands under a home no variable names,
  /// with the setting naming it.
  fn checkouts(&self) -> Result<Roster, (String, String)>;
  /// The main branch's head of a repository, the remote asked first; why where it does not read.
  fn head(&self, member: &Member) -> Result<String, String>;
  /// Whether the repository's declaration at the commit gathers a suite: it names test languages.
  fn gathers(&self, member: &Member, commit: &str) -> bool;
  /// The test run that passed the repository's whole suite on the commit, by its id; none where none did.
  fn passed(&self, member: &Member, commit: &str) -> Option<i64>;
  /// The repository's whole suite run at the commit in its own tree, each repository laid beside that tree at
  /// its commit in `heads`.
  fn run(&self, member: &Member, commit: &str, heads: &PinnedHeads) -> Came;
  /// The event sent.
  fn tell(&self, event: Event<'_>);
  fn say(&self, line: &str);
}

// One repository in the event: who, where, at what, how it came out and what failed.
struct Account {
  repository: String,
  root: PathBuf,
  commit: Option<String>,
  outcome: &'static str,
  failure: Failure,
}

fn account_entry(account: &Account) -> String {
  let said = &NIGHTLY.account;
  let units = &account.failure.units;
  let mut files: Vec<String> = units
    .iter()
    .take(NIGHTLY.files_shown)
    .map(|(file, unit)| {
      fill_marks(&said.file, &[("file", file), ("unit", unit.as_deref().unwrap_or(&said.outside))])
    })
    .collect();
  let files = if files.is_empty() {
    String::new()
  } else {
    if units.len() > NIGHTLY.files_shown {
      let more = (units.len() - NIGHTLY.files_shown).to_string();

      files.push(fill_marks(&said.more, &[("count", &more)]).trim().to_owned());
    }

    fill_marks(&said.files, &[("files", &files.join(&said.joiner))])
  };

  let verdict = account.failure.verdict.trim_end_matches('.');
  let verdict = if account.outcome == PASSED_AGAIN {
    fill_marks(&said.passed_again, &[("verdict", verdict)])
  } else {
    verdict.to_owned()
  };

  fill_marks(
    &said.entry,
    &[
      ("name", &account.repository),
      (
        "at",
        &account
          .commit
          .as_deref()
          .map_or_else(String::new, |commit| fill_marks(&said.at, &[("commit", &short(commit))])),
      ),
      ("verdict", &verdict),
      ("files", &files),
      (
        "log",
        &account
          .failure
          .log
          .as_deref()
          .map_or_else(String::new, |log| fill_marks(&said.log, &[("log", log)])),
      ),
    ],
  )
}

fn round_event(
  count: usize,
  passed: &[String],
  skipped: &[String],
  accounts: &[Account],
) -> Event<'static> {
  let said = &NIGHTLY.account;
  let entries: Vec<String> = accounts.iter().map(account_entry).collect();
  let not_passed = accounts.iter().filter(|account| account.outcome != PASSED_AGAIN).count();
  let summary = if not_passed == 0 { &said.summary_again } else { &said.summary };

  Event {
    name: EVENT,
    commit: None,
    summary: fill_marks(
      summary,
      &[
        ("count", &count.to_string()),
        ("failed", &not_passed.to_string()),
        ("again", &accounts.len().to_string()),
        ("entries", &entries.join(&said.between)),
      ],
    ),
    detail: json!({
      "repositories": count,
      "passed": passed,
      "skipped": skipped,
      "failed": accounts.iter().map(|account| json!({
        "repository": account.repository,
        "root": account.root.to_string_lossy(),
        "commit": account.commit,
        "outcome": account.outcome,
        "verdict": account.failure.verdict,
        "step": account.failure.step,
        "log": account.failure.log,
        "failures": account
          .failure
          .units
          .iter()
          .map(|(unit, package)| json!({ "unit": unit, "package": package }))
          .collect::<Vec<_>>(),
      })).collect::<Vec<_>>(),
    }),
  }
}

// A checkout of the round with its head as read, or one that does not read.
type AtHead = Result<(Member, Result<String, String>), (PathBuf, String)>;

// Every checkout's head, read again until two reads in a row agree on each, so a change merged into several
// repositories at once is not caught half way; the last read stands where the policy's count of reads ends first.
fn settled_heads(hands: &impl NightlyHands, checkouts: &[Checkout]) -> Vec<AtHead> {
  let read = || -> Vec<AtHead> {
    checkouts
      .iter()
      .map(|checkout| {
        checkout.clone().map(|member| {
          let head = hands.head(&member);

          (member, head)
        })
      })
      .collect()
  };
  let commit = |at: &AtHead| at.as_ref().ok().and_then(|(_, head)| head.as_ref().ok().cloned());
  let mut last = read();

  for _ in 1..NIGHTLY.head_reads {
    let next = read();
    let settled = next.iter().map(commit).eq(last.iter().map(commit));

    last = next;

    if settled {
      break;
    }
  }

  last
}

// The commit each repository of the round stands at, by its root's canonical path.
fn pinned_heads(checkouts: &[AtHead]) -> PinnedHeads {
  checkouts
    .iter()
    .filter_map(|at| {
      let (member, head) = at.as_ref().ok()?;
      let root = std::fs::canonicalize(&member.root).unwrap_or_else(|_| member.root.clone());

      Some((root, head.as_ref().ok()?.clone()))
    })
    .collect()
}

/// One round, in the registry's order, every head read before the first run: each repository skipped where its
/// head has a passed whole suite, said where it is a dry run, and otherwise run, a failed one a second time;
/// once every one has had its turn, one event where any did not pass at its first run. Its exit code.
pub fn run_nightly(hands: &impl NightlyHands, dry_run: bool) -> u8 {
  let said = &NIGHTLY.run;
  let roster = match hands.checkouts() {
    Ok(roster) => roster,
    Err((path, why)) => {
      hands.say(&fill_marks(&said.registry_unread, &[("path", &path), ("why", &why)]));

      if !dry_run {
        hands.tell(Event {
          name: EVENT,
          commit: None,
          summary: fill_marks(&NIGHTLY.account.unread, &[("path", &path), ("why", &why)]),
          detail: json!({ "repositories": 0, "passed": [], "skipped": [], "failed": [] }),
        });
      }

      return REFUSED_EXIT_CODE;
    }
  };
  let count = roster.checkouts.len();

  hands.say(&fill_marks(&said.begins, &[("count", &count.to_string())]));

  for (path, why) in &roster.passed_over {
    hands.say(&fill_marks(&said.passed_over, &[("path", &path.to_string_lossy()), ("why", why)]));
  }

  let mut over = roster.passed_over.len();
  let mut passed: Vec<String> = Vec::new();
  let mut skipped: Vec<String> = Vec::new();
  let mut accounts: Vec<Account> = Vec::new();

  let checkouts = settled_heads(hands, &roster.checkouts);
  let heads = pinned_heads(&checkouts);

  for checkout in checkouts {
    let (member, head) = match checkout {
      Ok(at_head) => at_head,
      Err((path, why)) => {
        hands.say(&fill_marks(&said.unread, &[("path", &path.to_string_lossy()), ("why", &why)]));
        accounts.push(Account {
          repository: path.to_string_lossy().into_owned(),
          root: path,
          commit: None,
          outcome: "failed",
          failure: Failure {
            verdict: why,
            ..Failure::default()
          },
        });
        continue;
      }
    };
    let head = match head {
      Ok(head) => head,
      Err(why) => {
        hands.say(&fill_marks(&said.failed, &[("name", &member.name), ("verdict", &why)]));
        accounts.push(Account {
          repository: member.name,
          root: member.root,
          commit: None,
          outcome: "failed",
          failure: Failure {
            verdict: why,
            ..Failure::default()
          },
        });
        continue;
      }
    };
    let at = short(&head);

    // A repository that gathers no suite has none to pass, as the release's suite gate reads it.
    if !hands.gathers(&member, &head) {
      hands.say(&fill_marks(&said.no_suite, &[("name", &member.name), ("commit", &at)]));
      over += 1;
      continue;
    }

    if let Some(id) = hands.passed(&member, &head) {
      hands.say(&fill_marks(
        &said.skip,
        &[("name", &member.name), ("commit", &at), ("id", &id.to_string())],
      ));
      skipped.push(member.name);
      continue;
    }

    if dry_run {
      hands.say(&fill_marks(&said.would_run, &[("name", &member.name), ("commit", &at)]));
      continue;
    }

    match hands.run(&member, &head, &heads) {
      Came::Passed => {
        hands.say(&fill_marks(&said.passed, &[("name", &member.name), ("commit", &at)]));
        passed.push(member.name);
      }
      Came::Failed(first) => {
        hands.say(&fill_marks(&said.again, &[("name", &member.name), ("verdict", &first.verdict)]));

        let (outcome, failure) = match hands.run(&member, &head, &heads) {
          Came::Passed => {
            hands.say(&fill_marks(&said.passed_again, &[("name", &member.name), ("commit", &at)]));
            passed.push(member.name.clone());
            (PASSED_AGAIN, first)
          }
          Came::Failed(second) => ("failed", second),
          // A second run that could not start leaves the first one's failure standing.
          Came::NotRun(why) => {
            hands.say(&fill_marks(&said.not_run, &[("name", &member.name), ("why", &why)]));
            ("failed", first)
          }
        };

        if outcome == "failed" {
          hands.say(&fill_marks(&said.failed, &[("name", &member.name), ("verdict", &failure.verdict)]));
        }

        accounts.push(Account {
          repository: member.name,
          root: member.root,
          commit: Some(head),
          outcome,
          failure,
        });
      }
      Came::NotRun(why) => {
        hands.say(&fill_marks(&said.not_run, &[("name", &member.name), ("why", &why)]));
        accounts.push(Account {
          repository: member.name,
          root: member.root,
          commit: Some(head),
          outcome: "not-run",
          failure: Failure {
            verdict: why,
            ..Failure::default()
          },
        });
      }
    }
  }

  let failed = accounts.iter().filter(|account| account.outcome == "failed").count();
  let unrun = accounts.iter().filter(|account| account.outcome == "not-run").count();

  hands.say(&fill_marks(
    &said.ended,
    &[
      ("passed", &passed.len().to_string()),
      ("skipped", &skipped.len().to_string()),
      ("failed", &failed.to_string()),
      ("unrun", &unrun.to_string()),
      ("over", &over.to_string()),
      ("count", &count.to_string()),
    ],
  ));

  if dry_run {
    return 0;
  }

  if !accounts.is_empty() {
    hands.tell(round_event(count, &passed, &skipped, &accounts));
  }

  if failed > 0 {
    1
  } else if unrun > 0 {
    NOT_RUN_EXIT_CODE
  } else {
    0
  }
}

// One repository's daily whole run's hands, held to the head the round read and to the suite alone: no static
// check, and what it would tell kept for the round's one event.
struct Pinned {
  machine: Machine,
  head: String,
  told: RefCell<Option<Value>>,
}

impl FullHands for Pinned {
  fn head(&self) -> Option<String> {
    Some(self.head.clone())
  }

  fn prepare(&self, commit: &str) -> Result<(), String> {
    self.machine.prepare(commit)
  }

  fn static_check(&self) -> Option<Fell> {
    None
  }

  fn suite(&self, only: &[String]) -> Round {
    self.machine.suite(only)
  }

  fn package_of(&self, unit: &str) -> Option<String> {
    self.machine.package_of(unit)
  }

  fn tell(&self, event: Event<'_>) {
    *self.told.borrow_mut() = Some(event.detail);
  }

  fn say(&self, line: &str) {
    self.machine.say(line);
  }
}

// What a daily whole run's event told, as one repository's failure.
fn failure_of(detail: &Value, log: &Path) -> Failure {
  let text = |key: &str| detail[key].as_str().map(str::to_owned);

  Failure {
    verdict: text("verdict").unwrap_or_default(),
    step: text("step"),
    log: text("log").or_else(|| Some(log.to_string_lossy().into_owned())),
    units: detail["failures"]
      .as_array()
      .map(|failures| {
        failures
          .iter()
          .map(|one| {
            (
              one["unit"].as_str().unwrap_or_default().to_owned(),
              one["package"].as_str().map(str::to_owned),
            )
          })
          .collect()
      })
      .unwrap_or_default(),
  }
}

// The round's hands on this machine: the registry, each checkout's main branch and tree, the record, and the
// machine's own hook.
struct Here {
  data_root: PathBuf,
  env: Env,
  registry: PathBuf,
  hook: Hook,
}

impl Here {
  fn repository(&self, member: &Member) -> Result<Repository, String> {
    Repository::read(&member.root).map_err(|refusal| refusal.to_string())
  }

  // A setting: the environment's, else the machine's testbed environment file's; none where neither names one.
  fn setting(&self, variable: &str) -> Option<String> {
    self
      .env
      .get(variable)
      .filter(|value| !value.trim().is_empty())
      .cloned()
      .or_else(|| assigned(&self.data_root.join(MACHINE_ENV_FILE), variable))
  }

  // A path as a setting writes it: under `HOME` where it begins with `~/`, as written otherwise; the line naming
  // `HOME` where it begins with `~/` and the environment names no home.
  fn expanded(&self, path: &Path) -> Result<PathBuf, String> {
    match path.strip_prefix("~") {
      Ok(under_home) => home_of(&self.env).map(|home| home.join(under_home)),
      Err(_) => Ok(path.to_path_buf()),
    }
  }

  // The set the settings name, read as the release reads it; an empty one where they name no folder.
  fn set(&self) -> Result<SetRead, String> {
    let Some(folder) = self.setting(SET_VARIABLE) else {
      return Ok(SetRead::default());
    };
    let with: Vec<PathBuf> = match self.setting(SET_WITH_VARIABLE) {
      Some(list) => std::env::split_paths(&list)
        .filter(|path| !path.as_os_str().is_empty())
        .map(|path| self.expanded(&path))
        .collect::<Result<_, _>>()?,
      None => Vec::new(),
    };

    Ok(read_set(&self.expanded(Path::new(folder.trim()))?, &with, &origin_of))
  }
}

// A checkout's `origin` remote, none where it has none.
fn origin_of(checkout: &Path) -> Option<String> {
  let done = std::process::Command::new("git")
    .args(["config", "--get", "remote.origin.url"])
    .current_dir(checkout)
    .stdin(std::process::Stdio::null())
    .output()
    .ok()?;

  Some(String::from_utf8_lossy(&done.stdout).trim().to_owned())
    .filter(|remote| done.status.success() && !remote.is_empty())
}

// A checkout of the round, by its declaration.
fn checkout_at(path: PathBuf) -> Checkout {
  match Repository::read(&path) {
    Ok(repo) => Ok(Member {
      name: repo.name(),
      root: repo.root,
    }),
    Err(refusal) => Err((path, refusal.to_string())),
  }
}

/// Whether a declaration's text gathers a suite: its `[test] languages` names at least one, as the release's
/// suite gate reads it.
pub fn gathers_suite(declaration: &str) -> bool {
  declaration
    .parse::<toml::Table>()
    .ok()
    .and_then(|table| {
      table.get("test")?.get("languages")?.as_array().map(|languages| !languages.is_empty())
    })
    .unwrap_or(false)
}

impl NightlyHands for Here {
  fn checkouts(&self) -> Result<Roster, (String, String)> {
    let paths = read_registry(&self.registry, &self.env)
      .map_err(|fault| (fault.path.to_string_lossy().into_owned(), fault.why))?;
    let set = self.set().map_err(|why| (SET_VARIABLE.to_owned(), why))?;
    let mut roster = Roster {
      passed_over: set.passed_over,
      ..Roster::default()
    };
    let mut seen_paths: Vec<PathBuf> = Vec::new();
    let mut seen_remotes: Vec<String> = Vec::new();

    for (path, remote) in set.members {
      seen_paths.push(std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone()));
      seen_remotes.push(remote);

      if path.join(&DECLARATION.file).is_file() {
        roster.checkouts.push(checkout_at(path));
      } else {
        roster.passed_over.push((path, NIGHTLY.set.no_declaration.clone()));
      }
    }

    // The registry's checkouts the set did not reach, by their folder or by a clone of the same remote.
    for path in paths {
      let same = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());

      if seen_paths.contains(&same) {
        continue;
      }

      seen_paths.push(same);

      if let Some(remote) = origin_of(&path) {
        if seen_remotes.contains(&remote) {
          continue;
        }

        seen_remotes.push(remote);
      }

      roster.checkouts.push(checkout_at(path));
    }

    Ok(roster)
  }

  fn gathers(&self, member: &Member, commit: &str) -> bool {
    let shown = std::process::Command::new("git")
      .args(["show", &format!("{commit}:{}", DECLARATION.file)])
      .current_dir(&member.root)
      .stdin(std::process::Stdio::null())
      .output();

    shown.is_ok_and(|done| done.status.success() && gathers_suite(&String::from_utf8_lossy(&done.stdout)))
  }

  fn head(&self, member: &Member) -> Result<String, String> {
    let repo = self.repository(member)?;
    let main = bmo_testbed_core::main_branch::MainBranch::new(&repo.root, &repo.declaration.check.main);

    // A remote that cannot be asked leaves the head to what this machine already knows of it.
    let _ = main.fetch();

    main.head()
  }

  fn passed(&self, member: &Member, commit: &str) -> Option<i64> {
    passed_suite(&self.data_root, &member.name, commit).map(|run| run.id)
  }

  fn run(&self, member: &Member, commit: &str, heads: &PinnedHeads) -> Came {
    let repo = match self.repository(member) {
      Ok(repo) => repo,
      Err(why) => {
        return Came::Failed(Failure {
          verdict: why,
          ..Failure::default()
        });
      }
    };
    let lock = self.data_root.join("locks").join(format!("full-{}.lock", member.name));
    let Some(_held) = take_lock(&lock, 0.0, LockWait::default()) else {
      return Came::NotRun(NIGHTLY.run.busy.clone());
    };
    let folder = runs_folder(&self.data_root, &member.name);
    let log = folder.join(format!("nightly-{}.log", stamp_for_name(now_ms())));

    let _ = std::fs::create_dir_all(&folder);
    let _ = std::fs::write(&log, "");
    self.say(&fill_marks(
      &NIGHTLY.run.running,
      &[("name", &member.name), ("commit", &short(commit)), ("log", &log.to_string_lossy())],
    ));

    let tree = match own_tree(&repo, &self.env, &self.data_root) {
      Ok(tree) => tree,
      Err(why) => {
        return Came::Failed(Failure {
          verdict: why,
          ..Failure::default()
        });
      }
    };
    let pinned = Pinned {
      machine: Machine {
        source: repo.root.clone(),
        tree,
        own: true,
        log: log.clone(),
        main: repo.declaration.check.main.clone(),
        hook: Hook::of(None, &self.env),
        heads: heads.clone(),
      },
      head: commit.to_owned(),
      told: RefCell::new(None),
    };
    let (code, _) = run_full(&pinned, &pinned.machine.main, &log.to_string_lossy());

    if code == 0 {
      return Came::Passed;
    }

    let detail = pinned.told.borrow().clone().unwrap_or(Value::Null);

    Came::Failed(failure_of(&detail, &log))
  }

  fn tell(&self, event: Event<'_>) {
    self.hook.send(&event);
  }

  fn say(&self, line: &str) {
    eprintln!("{line}");
  }
}

/// `nightly`: with `--dry-run`, what a round would run, said here; otherwise started in a unit of its own, or
/// with `--when-due` only where a round is due; inside its unit, the round, one at a time on a machine.
pub fn nightly(args: &NightlyArgs) -> u8 {
  let said = &NIGHTLY.run;
  let env = process_env();
  let root = data_root();
  let registry = match registry_path(&root, &env) {
    Ok(registry) => registry,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let here = Here {
    registry,
    hook: machine_hook(&root, &env),
    data_root: root.clone(),
    env: env.clone(),
  };

  if args.dry_run {
    return run_nightly(&here, true);
  }

  let folder = round_folder(&root);

  if args.when_due {
    let (at, bad) = due_at(&env, &root);

    if let Some(bad) = bad {
      eprintln!("{bad}");
    }

    if let Err(why) = due(at, &chrono::Local::now(), read_start(&folder)) {
      println!("{}", fill_marks(&said.not_due, &[("why", &why)]));
      return 0;
    }
  }

  if deploy_unit_of_process().is_none() {
    let now = now_ms();
    let unit = unit_name(now);
    let mut handed = vec![("BMO_DATA_DIR".to_owned(), root.to_string_lossy().into_owned())];

    for variable in [
      "BMO_TESTBED_CHECKOUTS",
      "BMO_TESTBED_EVENT_HOOK",
      "BMO_CARGO_TARGET_DIR",
      "BMO_TESTBED_LOCK",
      "BMO_TEST_POSTGRES",
    ] {
      if let Some(value) = env.get(variable).filter(|value| !value.is_empty()) {
        handed.push((variable.to_owned(), value.clone()));
      }
    }

    let cwd = match std::env::current_dir() {
      Ok(cwd) => cwd,
      Err(why) => {
        eprintln!("{}", fill_marks(&said.unit_failed, &[("unit", &unit), ("said", &why.to_string())]));
        return REFUSED_EXIT_CODE;
      }
    };
    let started = start_deploy_unit(
      &DeployUnitStart {
        unit: unit.clone(),
        slice: SUITE_SLICE.to_owned(),
        cwd,
        // The unit runs the round itself, whatever `--when-due` it was started with.
        command: vec![this_again()[0].clone(), "nightly".to_owned()],
        env: handed,
      },
      env.get("PATH").map_or("", String::as_str),
    );

    if !started.ok {
      eprintln!("{}", fill_marks(&said.unit_failed, &[("unit", &unit), ("said", &started.out)]));
      return REFUSED_EXIT_CODE;
    }

    println!("{}", fill_marks(&said.started, &[("unit", &unit)]));
    return 0;
  }

  let Some(_held) = take_lock(&root.join("locks").join(&NIGHTLY.lock), 0.0, LockWait::default()) else {
    eprintln!("{}", said.refused);
    return REFUSED_EXIT_CODE;
  };

  // The start counts as the night's round from here on, whatever the round comes to.
  write_start(&folder, now_ms());

  run_nightly(&here, false)
}
