//! The sources of a service, the other repositories its build reads by a path (docs/deploy.md, 「Following a
//! source」): which of their files a release was built from, and whether the service is to be built again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bmo_testbed_client::DeploymentState;
use bmo_testbed_core::cargo_lock::moved_externals;
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::turn::Env;
use bmo_testbed_record::Record;
use chrono::{DateTime, Days, Local, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

use crate::deployment::DeployPlaces;
use crate::expansion::{CommittedTree, LaidTree, normalize, outside_roots_ahead, upward};
use crate::going_back::held_from;
use crate::release::{primary_checkout, release_dir};
use crate::run::run_quiet;
use crate::tree::{DeployRecord, read_deploy_record, short};

/// The record of a release's sources, beside the mark of the commit it was built from.
pub const SOURCES_FILE: &str = "built-sources.json";
// What follow-ups have tried, under the deploy root.
const FOLLOW_STATE: &str = "deploy-follow.json";
/// The trailer a follow commit names each source it was made for by.
pub const TRAILER: &str = "Built-From";

/// One source as a release was built from it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltSource {
  pub name: String,
  /// The source's checkout, from the service's.
  pub path: PathBuf,
  /// The commit the release was built from.
  pub commit: String,
  /// The newest commit found to build the same program, where one was.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub same: Option<String>,
  /// The files of the source the build read, from its top; a folder stands for all in it, empty for everything.
  pub files: Vec<String>,
}

/// The sources of a release and the placed machine that built it, none where this one did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Built {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub machine: Option<String>,
  pub sources: Vec<BuiltSource>,
}

/// The record of a release's sources, none where it carries none.
pub fn read_built(release: &Path) -> Option<Built> {
  serde_json::from_str(&std::fs::read_to_string(release.join("bin").join(SOURCES_FILE)).ok()?).ok()
}

/// The record written into a release's `bin/`.
pub fn write_built(release: &Path, built: &Built) -> std::io::Result<()> {
  write_json(&release.join("bin").join(SOURCES_FILE), built)
}

fn write_json(file: &Path, value: &impl Serialize) -> std::io::Result<()> {
  let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
  let staged = file.with_extension("new");

  std::fs::write(&staged, text)?;
  std::fs::rename(&staged, file)
}

/// What follow-ups of one deploy root have come to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowState {
  /// The sources a follow-up lost to its connection was for, its loss told once.
  #[serde(default)]
  pub lost: BTreeMap<String, String>,
  /// The source commits of the last follow-up that failed, by source name; empty where none stands.
  #[serde(default)]
  pub failed: BTreeMap<String, String>,
  /// The start of the daily window the last daily follow-up ran in, in epoch milliseconds.
  #[serde(default)]
  pub ran: i64,
  /// The start of the daily window a daily follow-up was last tried in, concluded or not.
  #[serde(default)]
  pub attempted: i64,
}

pub fn follow_state(deploy_root: &Path) -> FollowState {
  std::fs::read_to_string(deploy_root.join(FOLLOW_STATE))
    .ok()
    .and_then(|text| serde_json::from_str(&text).ok())
    .unwrap_or_default()
}

pub fn write_follow_state(deploy_root: &Path, state: &FollowState) -> std::io::Result<()> {
  write_json(&deploy_root.join(FOLLOW_STATE), state)
}

// The prerequisites of Cargo's dep-info, a line `target: path path`, a space inside a path written `\ `. Cargo
// publishes no reader of it, and no general format library reads it.
fn dep_paths(text: &str) -> Vec<(String, Vec<String>)> {
  text
    .lines()
    .filter_map(|line| line.split_once(": "))
    .map(|(target, rest)| {
      let mut paths = Vec::new();
      let mut path = String::new();
      let mut chars = rest.chars().peekable();

      while let Some(next) = chars.next() {
        match next {
          '\\' if chars.peek() == Some(&' ') => path.extend(chars.next()),
          ' ' => paths.extend((!path.is_empty()).then(|| std::mem::take(&mut path))),
          other => path.push(other),
        }
      }

      paths.extend((!path.is_empty()).then_some(path));
      (target.to_owned(), paths)
    })
    .collect()
}

/// A dep-info written on a machine where the build tree stands at `there`, its paths named from `here` instead:
/// the trees beside the build tree stand at the same places from it on both.
pub fn relocated(text: &str, there: &Path, here: &Path) -> String {
  let escaped = |path: &str| path.replace(' ', "\\ ");

  dep_paths(text)
    .into_iter()
    .map(|(target, paths)| {
      let moved: Vec<String> = paths
        .iter()
        .map(|path| match upward(there, Path::new(path)) {
          Some(relative) => escaped(&normalize(&here.join(relative)).to_string_lossy()),
          None => escaped(path),
        })
        .collect();

      format!("{target}: {}\n", moved.join(" "))
    })
    .collect()
}

// Every manifest above a file, up to its repository's top: dep-info names none.
fn manifests_above(file: &Path) -> impl Iterator<Item = String> + '_ {
  file
    .ancestors()
    .skip(1)
    .map(|folder| folder.join("Cargo.toml").to_string_lossy().into_owned())
}

/// The sources of a build: each tree laid beside `checkout` under `store`, with the files of it the dep-info of
/// the binaries in `built` names. A binary with no dep-info leaves every file of every source read.
pub fn sources_read(
  checkout: &Path,
  store: &Path,
  trees: &[LaidTree],
  built: &Path,
  binaries: &[String],
) -> Vec<BuiltSource> {
  let dep_infos: Vec<Option<String>> = binaries
    .iter()
    .map(|binary| std::fs::read_to_string(built.join(format!("{binary}.d"))).ok())
    .collect();
  let unread = dep_infos.iter().any(Option::is_none);
  let read: Vec<PathBuf> = dep_infos
    .iter()
    .flatten()
    .flat_map(|text| dep_paths(text))
    .flat_map(|(_, paths)| paths)
    .filter_map(|path| std::fs::canonicalize(path).ok())
    .collect();
  let mut seen = BTreeSet::new();

  trees
    .iter()
    .filter(|tree| seen.insert(tree.repository.clone()))
    .map(|tree| {
      let worktree = CommittedTree {
        repository: tree.repository.clone(),
        head: tree.commit.clone(),
        inside: PathBuf::new(),
      }
      .worktree(store);
      let worktree = std::fs::canonicalize(&worktree).unwrap_or(worktree);
      let mut files: BTreeSet<String> = BTreeSet::new();

      for path in &read {
        if let Ok(inside) = path.strip_prefix(&worktree) {
          files.insert(inside.to_string_lossy().into_owned());
          files.extend(manifests_above(inside));
        }
      }

      let name = Repository::read(&tree.repository).map(|repo| repo.name()).unwrap_or_else(|_| {
        tree
          .repository
          .file_name()
          .map(|name| name.to_string_lossy().into_owned())
          .unwrap_or_default()
      });

      BuiltSource {
        name,
        path: upward(checkout, &tree.repository).unwrap_or_else(|| tree.repository.clone()),
        commit: tree.commit.clone(),
        same: None,
        files: if unread { vec![String::new()] } else { files.into_iter().collect() },
      }
    })
    .collect()
}

// Whether a changed file is one of those read, or lies in a folder read.
fn is_read(files: &[String], changed: &str) -> bool {
  files.iter().any(|read| {
    read.is_empty()
      || changed == read
      || changed.strip_prefix(read.as_str()).is_some_and(|rest| rest.starts_with('/'))
  })
}

fn git(at: &Path, args: &[&str]) -> Option<String> {
  let line: Vec<String> = std::iter::once("git").chain(args.iter().copied()).map(str::to_owned).collect();
  let ran = run_quiet(&line, Some(at));

  ran.ok.then_some(ran.out)
}

// The files of `files` that differ between two commits; every file read where git cannot say.
pub(crate) fn changed(repository: &Path, from: &str, to: &str, files: &[String]) -> Vec<String> {
  match git(repository, &["diff", "--name-only", "--no-renames", from, to]) {
    Some(names) => names.lines().filter(|name| is_read(files, name)).map(str::to_owned).collect(),
    None => files.to_vec(),
  }
}

/// Whether a head brings nothing of the repository's own over the commit live: nothing differs, or the root lock
/// alone with no locked package from a registry or a git source moved. Anything unread says no.
pub fn follows_only(root: &Path, live: &str, head: &str) -> bool {
  let lock = |commit: &str| git(root, &["show", &format!("{commit}:Cargo.lock")]);

  git(root, &["diff", "--name-only", "--no-renames", live, head]).is_some_and(|files| match files.trim() {
    "" => true,
    "Cargo.lock" => lock(live)
      .zip(lock(head))
      .and_then(|(before, after)| moved_externals(&before, &after))
      .is_some_and(|moved| moved.is_empty()),
    _ => false,
  })
}

/// When a follow-up goes out: at the next hourly run, or with the others of the day at night.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Class {
  Hourly,
  Daily,
}

/// Why a service is or is not to follow its sources.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "of")]
pub enum Verdict {
  /// No file the release was built from has changed.
  Nothing,
  /// A deployed source's changed files are not live yet.
  WaitsSource(Vec<String>),
  /// The service's own main holds changes that are not live, so an ordinary deployment carries the sources.
  Ordinary,
  /// A follow-up failed or was rolled back and the sources have not changed since.
  Stopped,
  Due(Class),
}

/// One source as it is judged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceState {
  pub name: String,
  pub repository: PathBuf,
  /// The commit the live release was built from, none where it carries no record.
  pub built: Option<String>,
  pub same: Option<String>,
  pub head: String,
  /// The commit the source itself has live, none where it is not deployed.
  pub live: Option<String>,
  /// The files read that changed since the release was built.
  pub changed: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Judgement {
  pub live: String,
  pub head: String,
  pub verdict: Verdict,
  pub sources: Vec<SourceState>,
  /// The live release carries no record of its sources.
  pub unrecorded: bool,
  /// When the oldest change waited since, in epoch seconds.
  pub waiting_since: i64,
  /// The time of day the daily run opens at.
  pub daily_at: String,
}

impl Judgement {
  /// The line saying the verdict of a repository.
  pub fn said(&self, repository: &str) -> String {
    fill_marks(&DEPLOY.follow.of, &[("repository", repository), ("said", &self.reason())])
  }

  /// The verdict in words, a daily follow-up with the time of its run.
  pub fn reason(&self) -> String {
    let said = &DEPLOY.follow;

    match &self.verdict {
      Verdict::Nothing => said.nothing.clone(),
      Verdict::WaitsSource(names) => fill_marks(&said.waits_source, &[("sources", &names.join(", "))]),
      Verdict::Ordinary => said.ordinary.clone(),
      Verdict::Stopped => said.stopped.clone(),
      Verdict::Due(Class::Hourly) => said.due_hourly.clone(),
      Verdict::Due(Class::Daily) => fill_marks(&said.due_daily, &[("at", &self.daily_at)]),
    }
  }

  /// The source heads it was judged against, by name.
  pub fn heads(&self) -> BTreeMap<String, String> {
    self.sources.iter().map(|source| (source.name.clone(), source.head.clone())).collect()
  }
}

/// The variable naming the time of day the daily window opens at over the policy's.
pub const FOLLOW_AT_VARIABLE: &str = "BMO_TESTBED_FOLLOW_AT";

/// The time of day the daily window opens at: the one the environment names, else the policy's.
pub fn daily_at(env: &Env) -> &str {
  env
    .get(FOLLOW_AT_VARIABLE)
    .filter(|at| !at.is_empty())
    .unwrap_or(&DEPLOY.follow.daily_at)
}

/// The start of the daily window opening at `at` that `now` stands in, none outside it.
pub fn daily_window<Tz: TimeZone>(at: &str, now: &DateTime<Tz>) -> Option<i64> {
  let at = NaiveTime::parse_from_str(at, "%H:%M").ok()?;
  let hours = chrono::Duration::hours(DEPLOY.follow.daily_hours);

  [Some(now.date_naive()), now.date_naive().checked_sub_days(Days::new(1))]
    .into_iter()
    .flatten()
    .filter_map(|day| now.timezone().from_local_datetime(&day.and_time(at)).earliest())
    .find(|start| *now >= *start && now.clone().signed_duration_since(start.clone()) < hours)
    .map(|start| start.timestamp_millis())
}

/// The start of the daily window open now on the machine's clock.
pub fn open_window(env: &Env) -> Option<i64> {
  daily_window(daily_at(env), &Local::now())
}

/// The heads of the repositories already asked, so one run fetches each once.
pub type Heads = BTreeMap<PathBuf, String>;

fn main_head(repository: &Path, heads: &mut Heads) -> Result<String, String> {
  if let Some(head) = heads.get(repository) {
    return Ok(head.clone());
  }

  let read = Repository::read(repository).map_err(|refusal| refusal.0)?;
  let main = MainBranch::new(repository, &read.declaration.check.main);
  // A remote that cannot be asked leaves the head as the machine knows it.
  let _ = main.fetch();
  let head = main.head()?;

  heads.insert(repository.to_path_buf(), head.clone());
  Ok(head)
}

// The commit a deployed repository has live; none where it deploys nothing or nothing of it is live.
fn live_commit(repository: &Path, env: &Env) -> Option<String> {
  let repo = Repository::read(repository).ok()?;
  let places = DeployPlaces::of(&repo, env).ok()?;

  read_deploy_record(&places.record).map(|record| record.commit)
}

// The repositories a commit of a checkout names trees of, each with an empty record.
fn named_sources(checkout: &Path, commit: &str, places: &DeployPlaces) -> Result<Vec<BuiltSource>, String> {
  let run = |line: &[String], cwd: &Path| run_quiet(line, Some(cwd));
  let mark = format!("sources-{}", std::process::id());
  let mut roots = outside_roots_ahead(&mark, checkout, commit, &places.data_root, &run)?;
  let declared = Repository::at_commit(checkout, commit).map_err(|refused| refused.0)?;

  // The trees its tests read are laid for a deployment as a named tree is.
  roots.extend(
    declared
      .declaration
      .test
      .sibling_trees
      .iter()
      .map(|tree| normalize(&checkout.join(tree))),
  );
  let mut seen = BTreeSet::new();

  Ok(
    roots
      .iter()
      .filter_map(|root| {
        let at = std::fs::canonicalize(root).ok()?;
        let top = git(&at, &["rev-parse", "--show-toplevel"])?;

        std::fs::canonicalize(top.trim()).ok()
      })
      .filter(|top| seen.insert(top.clone()))
      .map(|top| BuiltSource {
        name: Repository::read(&top).map(|repo| repo.name()).unwrap_or_default(),
        path: upward(checkout, &top).unwrap_or_else(|| top.clone()),
        commit: String::new(),
        same: None,
        files: vec![String::new()],
      })
      .collect(),
  )
}

/// The trailers of a commit naming the source commits it was made for, by name.
fn trailers(root: &Path, commit: &str) -> BTreeMap<String, String> {
  let shown = ["--format=%(trailers:key", &format!("{TRAILER},valueonly)")].join("=");

  git(root, &["log", "-1", &shown, commit])
    .unwrap_or_default()
    .lines()
    .filter_map(|line| line.trim().rsplit_once('@'))
    .map(|(name, commit)| (name.to_owned(), commit.to_owned()))
    .collect()
}

/// Whether the newest ended deployment of a commit failed or was rolled back.
pub fn ended_failing(data_root: &Path, repository: &str, commit: &str) -> bool {
  Record::open(data_root)
    .and_then(|record| record.newest_ended_deployment(repository, commit))
    .ok()
    .flatten()
    .is_some_and(|deployment| {
      matches!(deployment.state, DeploymentState::Failed | DeploymentState::RolledBack)
    })
}

// The source commits a follow-up is not to be tried for again.
fn tried(
  root: &Path,
  places: &DeployPlaces,
  data_root: Option<&Path>,
  record: &DeployRecord,
  name: &str,
  head: &str,
) -> BTreeMap<String, String> {
  let state = follow_state(&places.deploy_root);

  if !state.failed.is_empty() {
    return state.failed;
  }

  let carries =
    |later: &str, earlier: &str| git(root, &["merge-base", "--is-ancestor", earlier, later]).is_some();
  let held = (head != record.commit).then(|| held_from(record, head, &carries)).flatten();
  let failed = held.is_some()
    || head != record.commit && data_root.is_some_and(|data| ended_failing(data, name, head));

  if !failed {
    return BTreeMap::new();
  }

  let named = trailers(root, head);

  // A follow commit whose deployment was lost to its connection is no failure of its sources.
  if !named.is_empty() && named.iter().all(|(name, commit)| state.lost.get(name) == Some(commit)) {
    return BTreeMap::new();
  }

  if !named.is_empty() {
    return named;
  }

  held
    .and_then(|held| read_built(&release_dir(&places.deploy_dir, held)))
    .map(|built| built.sources.into_iter().map(|source| (source.name, source.commit)).collect())
    .unwrap_or_default()
}

/// A repository judged against what it has live; none where nothing of it is live. `data_root` is the testbed's,
/// whose record holds the deployments that ended.
pub fn judge(
  repo: &Repository,
  places: &DeployPlaces,
  env: &Env,
  data_root: Option<&Path>,
  heads: &mut Heads,
) -> Result<Option<Judgement>, String> {
  let Some(record) = read_deploy_record(&places.record) else {
    return Ok(None);
  };
  let git_in = |args: &[&str], cwd: &Path| {
    let line: Vec<String> = std::iter::once("git").chain(args.iter().copied()).map(str::to_owned).collect();

    run_quiet(&line, Some(cwd))
  };
  let checkout = primary_checkout(&places.source, &git_in);
  let head = main_head(&checkout, heads)?;
  let live = record.commit.clone();
  let built = read_built(&release_dir(&places.deploy_dir, &live));
  let unrecorded = built.is_none();
  let listed = match built {
    Some(built) => built.sources,
    None => named_sources(&checkout, &head, places)?,
  };
  let mut sources = Vec::new();
  let mut blocked = Vec::new();
  let mut since = Vec::new();

  for source in listed {
    let repository = std::fs::canonicalize(normalize(&checkout.join(&source.path))).map_err(|why| {
      fill_marks(&DEPLOY.follow.source_gone, &[("source", &source.name), ("why", &why.to_string())])
    })?;
    let head = main_head(&repository, heads)?;
    let source_live = live_commit(&repository, env);
    let base = (!unrecorded).then(|| source.same.clone().unwrap_or_else(|| source.commit.clone()));
    let changed_files = match &base {
      Some(base) => changed(&repository, base, &head, &source.files),
      None => vec!["*".to_owned()],
    };

    if let Some(source_live) = &source_live
      && !changed_files.is_empty()
      && !changed(&repository, source_live, &head, &source.files).is_empty()
    {
      blocked.push(source.name.clone());
    }

    if let Some(base) = &base
      && !changed_files.is_empty()
    {
      let range = format!("{base}..{head}");
      let mut words = vec!["log", "--format=%ct", &range, "--"];

      words.extend(changed_files.iter().map(String::as_str));
      since.extend(
        git(&repository, &words)
          .and_then(|times| times.lines().last().and_then(|time| time.trim().parse::<i64>().ok())),
      );
    }

    sources.push(SourceState {
      built: (!unrecorded).then_some(source.commit),
      same: source.same,
      name: source.name,
      repository,
      head,
      live: source_live,
      changed: changed_files,
    });
  }

  let waiting_since = since
    .into_iter()
    .min()
    .unwrap_or_else(|| DateTime::parse_from_rfc3339(&record.at).map_or(0, |at| at.timestamp()));
  let moved: Vec<&SourceState> = sources.iter().filter(|source| !source.changed.is_empty()).collect();
  let own_ahead = head != live
    && git(&checkout, &["merge-base", "--is-ancestor", &head, &live]).is_none()
    && !follows_only(&checkout, &live, &head);
  let verdict = if own_ahead {
    Verdict::Ordinary
  } else if moved.is_empty() {
    Verdict::Nothing
  } else if !blocked.is_empty() {
    Verdict::WaitsSource(blocked)
  } else {
    let tried = tried(&checkout, places, data_root, &record, &repo.name(), &head);
    let stands = !tried.is_empty()
      && sources.iter().all(|source| {
        tried.get(&source.name).is_some_and(|commit| {
          let files = source_files(places, &live, &source.name);

          changed(&source.repository, commit, &source.head, &files).is_empty()
        })
      });

    if stands {
      Verdict::Stopped
    } else if !unrecorded && moved.iter().any(|source| source.live.is_some()) {
      Verdict::Due(Class::Hourly)
    } else {
      Verdict::Due(Class::Daily)
    }
  };

  Ok(Some(Judgement {
    live,
    head,
    verdict,
    sources,
    unrecorded,
    waiting_since,
    daily_at: daily_at(env).to_owned(),
  }))
}

// The files the live release read of the source, everything where it carries no record.
fn source_files(places: &DeployPlaces, live: &str, name: &str) -> Vec<String> {
  read_built(&release_dir(&places.deploy_dir, live))
    .and_then(|built| built.sources.into_iter().find(|source| source.name == name))
    .map_or_else(|| vec![String::new()], |source| source.files)
}

/// A commit shortened for a line.
pub fn shown(commit: Option<&str>) -> String {
  commit.map_or_else(|| DEPLOY.follow.none.clone(), short)
}
