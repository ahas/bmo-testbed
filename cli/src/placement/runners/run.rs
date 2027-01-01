//! One run waiting here sent to the runners as well (docs/boundary.md, 「GitHub Actions' runners」): made into
//! commits and a plan, checked, pushed, and claimed once every job is at its command. Whatever fails before
//! that leaves the run waiting as it was; whatever fails after it runs it again from its beginning here.

use std::cell::{Cell, RefCell};
use std::io::Write as _;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use bmo_testbed_core::call_runs;
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::events::Hook;
use bmo_testbed_core::missing::RefusedLine;
use bmo_testbed_core::placement::{PlaceAsk, PlacedRun};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::runners::{BENCH_WORKFLOW_PATH, RUNNERS};
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Env, PlaceReason, Race, Side};
use bmo_testbed_core::turn_runs::TurnRuns;
use bmo_testbed_core::verb::BINARY;
use bmo_testbed_deploy::deployment::BuiltAhead;
use bmo_testbed_deploy::release::{built_from, live_release_real};
use bmo_testbed_suite::crates::{library_here, on_path};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::runtime::Runtime;

use super::holds;
use super::left::{cleared, trimmed};
use super::plan::{
  Tree, locked_at, mean_seconds, names_a_path, needed_programs, shares, splits, tools, trees, with_shared,
};
use super::{
  BINARY_ASSET, Cleared, Fault, Github, JobStands, Mark, Plan, PlanJob, PlanRepository, PlanTestbed,
  PlanTools, Pushed, Rest, Run, Screen, Seats, Slug, Snapshot, Unbuilt, Uploaded, alone, ended_by,
  failed_build, from_now, git_line, held_commit, kept, note_start, released, rest, rest_late, rest_of,
  resting, set_aside, snapshot, snapshot_laid, start, tag_of, url,
};
use crate::placement::{BENCH_BRANCH, LetGo, Raced, RunnerSettings, standing, words_there};
use crate::runner::{JobResult, redacted};

/// The runners as `status` reads them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunnersState {
  #[serde(rename = "seatsHeld")]
  pub seats_held: u64,
  pub concurrent: u64,
  pub resting: Vec<Rest>,
}

impl RunnersState {
  /// The lines `status` says of them.
  pub fn lines(&self) -> Vec<String> {
    let words = &RUNNERS.words;
    let held = self.seats_held.to_string();
    let concurrent = self.concurrent.to_string();
    let mut lines = vec![fill_marks(&words.status_line, &[("held", &held), ("concurrent", &concurrent)])];

    lines.extend(self.resting.iter().map(|rest| {
      let why = rest
        .repository
        .as_ref()
        .map_or_else(|| rest.why.clone(), |name| format!("{name}: {}", rest.why));

      fill_marks(&words.status_resting, &[("until", &rest.ends()), ("why", &why)])
    }));
    lines
  }
}

/// How this machine sends runs to the runners.
#[derive(Clone, Debug)]
pub struct RunnerPlacement {
  pub concurrent: u64,
  /// How long a run waits here before it is sent.
  pub after: Duration,
  pub look: Duration,
  /// How often a run waiting for the testbed's binary asks whether it stands.
  pub release_look: Duration,
  /// How long every job is waited for to reach its command.
  pub start_limit: Duration,
  /// How long a run sent ahead of the other places of its order is theirs to wait for.
  pub lead: Duration,
  /// The same for one whose jobs are only late in preparing.
  pub preparing: Duration,
  pub names_file: Option<PathBuf>,
  pub token_file: Option<PathBuf>,
  pub data_root: PathBuf,
  pub home: PathBuf,
  /// The testbed's own deploy tree, whose live release the runners run; none where it runs from none.
  pub deploy_tree: Option<PathBuf>,
  pub api: String,
  pub hook: Hook,
  /// Takes the line saying why a run of an order the runners stand ahead in did not go to them.
  pub say: Say,
}

/// Where a line about a run goes.
#[derive(Clone)]
pub struct Say(pub Arc<dyn Fn(&str) + Send + Sync>);

impl std::fmt::Debug for Say {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.write_str("Say")
  }
}

/// How the thread beside the line here stands to the run's order.
pub(crate) struct Stance {
  /// The runners' place in the race.
  pub at: usize,
  /// Whether it looks again once a rest ends.
  pub outlasts_rests: bool,
  /// Whether the runners stand ahead of another place, the caller then saying why a run does not go.
  pub ahead: bool,
}

/// Where a run stands with the runners, as their sender tells it. `Passed` says it goes to them no sooner
/// than the other places; the sender may still look on and tell `Sent` afterwards, and tells `Passed` again
/// where that send comes to nothing.
#[derive(Clone, Debug)]
pub enum RunnersStep {
  Trying,
  /// Pushed there at this moment.
  Sent(Instant),
  /// How the jobs of the run pushed at this moment stand, told as that changes.
  Stands(Instant, JobStands),
  Passed(PlaceReason),
}

// Tells a run's steps to `to`, `Passed` among them however the sender returns while the run is unsettled.
struct Told<'a> {
  race: &'a Race,
  to: &'a dyn Fn(RunnersStep),
  // Whether the sender says no line of its own why the run does not go.
  quiet: bool,
  begun: Cell<bool>,
  passed: Cell<bool>,
  // Whether the send just followed was given up for starting too late.
  late: Cell<bool>,
  // When the send just followed was pushed, and how its jobs were last seen to stand.
  pushed: Cell<Instant>,
  jobs: RefCell<JobStands>,
}

impl<'a> Told<'a> {
  fn new(race: &'a Race, to: &'a dyn Fn(RunnersStep), quiet: bool) -> Self {
    Self {
      race,
      to,
      quiet,
      begun: Cell::new(false),
      passed: Cell::new(false),
      late: Cell::new(false),
      pushed: Cell::new(Instant::now()),
      jobs: RefCell::default(),
    }
  }

  fn trying(&self) {
    if !self.begun.replace(true) {
      (self.to)(RunnersStep::Trying);
    }
  }

  // A run of `total` jobs pushed, none of them taken by a runner yet.
  fn sent(&self, total: usize) {
    let now = Instant::now();

    self.passed.set(false);
    self.pushed.set(now);
    self.jobs.take();
    (self.to)(RunnersStep::Sent(now));
    self.stands(JobStands::unstarted(total));
  }

  fn stands(&self, jobs: JobStands) {
    if *self.jobs.borrow() != jobs {
      self.jobs.replace(jobs.clone());
      (self.to)(RunnersStep::Stands(self.pushed.get(), jobs));
    }
  }

  fn passed(&self, why: PlaceReason) {
    if !self.passed.replace(true) {
      (self.to)(RunnersStep::Passed(why));
    }
  }

  fn unsendable(&self, why: &str) {
    self.passed(PlaceReason::Unsendable {
      why: why.to_owned(),
    });
  }
}

impl Drop for Told<'_> {
  fn drop(&mut self) {
    if self.race.side().is_none() {
      self.passed(not_sent());
    }
  }
}

// What the thread beside the line here keeps between its sends.
struct Beside<'a> {
  race: &'a Race,
  outlasts_rests: bool,
  pause: Duration,
  note: &'a (dyn Fn(PlaceReason) + Sync),
  told: Told<'a>,
}

// Waits out a rest ending at `until_ms` that no start lifts, or until the run is settled.
fn wait_out(until_ms: i64, pause: Duration, race: &Race) {
  while race.side().is_none() && now_ms() < until_ms {
    std::thread::sleep(pause);
  }
}

// Why the runners took a run that is not theirs to take.
fn not_sent() -> PlaceReason {
  PlaceReason::Unsendable {
    why: LANES.placed.not_sent.clone(),
  }
}

// Why a run did not go.
enum Unsent {
  /// It stays here for this run.
  Held(String),
  /// The runners rest, `repository` alone where one is named.
  Rest(Option<Slug>, String),
  /// It stays here for this run, with no line said of it.
  Unsaid(String),
  /// No seat is free now.
  Full,
  /// The repository rests until this moment, in milliseconds.
  Resting(i64),
  /// The runners' testbed binary is not released yet.
  Unbuilt(Box<Awaited>),
}

impl Unsent {
  // Why the runners took no run, as the run's line keeps it; none while their binary is awaited.
  fn reason(&self) -> Option<PlaceReason> {
    match self {
      Self::Held(why) | Self::Unsaid(why) => Some(PlaceReason::Unsendable { why: why.clone() }),
      Self::Rest(..) => {
        let rest_ms = RUNNERS.send.rest_seconds.saturating_mul(1000);
        let until_ms = now_ms().saturating_add(i64::try_from(rest_ms).unwrap_or(i64::MAX));

        Some(PlaceReason::Resting { until_ms })
      }
      Self::Full => Some(PlaceReason::Full),
      Self::Resting(until_ms) => Some(PlaceReason::Resting {
        until_ms: *until_ms,
      }),
      Self::Unbuilt(_) => None,
    }
  }
}

// The binary a run waits for.
struct Awaited {
  github: Github,
  testbed: Slug,
  commit: String,
  tag: String,
}

// What stands of the runners' binary.
enum Build {
  Stands,
  Awaited,
  /// Its build failed and the runners rest.
  Failed,
}

impl From<String> for Unsent {
  fn from(why: String) -> Self {
    Self::Held(why)
  }
}

impl From<Fault> for Unsent {
  fn from(fault: Fault) -> Self {
    match fault {
      Fault::Refused(403 | 429) | Fault::Unreached(_) => Self::Rest(None, fault.to_string()),
      _ => Self::Held(fault.to_string()),
    }
  }
}

// What a push to the runners stands on.
struct Ready {
  github: Github,
  testbed: PlanTestbed,
  tools: PlanTools,
  cache: String,
  trees: Vec<Tree>,
  slugs: Vec<Slug>,
}

/// Commands run over commits that stand on GitHub's main, as a deployment's gate asks them.
#[derive(Clone, Debug)]
pub struct CommitAsk {
  /// The checkout the commit is taken from.
  pub checkout: PathBuf,
  /// Every repository placed, the checkout first, with the commit each stands at.
  pub placed: Vec<(Tree, String)>,
  /// The revision the commands compare with.
  pub since: Option<String>,
  pub programs: Vec<String>,
  /// How long the commands ran before, on the mean.
  pub mean: Option<f64>,
  /// Each a job of its own.
  pub whole: Vec<Vec<String>>,
  /// The command split into shares after them, where one is.
  pub split: Option<Vec<String>>,
}

// A run started there.
struct Sent {
  slug: Slug,
  commit: String,
  plan: Plan,
  limit: Duration,
  // Held while the run stands, as is what follows; none where it could not be written.
  record: Option<Pushed>,
  _seats: Seats,
  _uploaded: Vec<Uploaded>,
}

impl RunnerPlacement {
  pub fn of(settings: &RunnerSettings, data_root: &Path, home: &Path, hook: Hook) -> Self {
    let expanded =
      |file: &String| file.strip_prefix("~/").map_or_else(|| PathBuf::from(file), |rest| home.join(rest));

    Self {
      concurrent: settings.concurrent,
      after: Duration::from_secs(settings.after_seconds),
      look: Duration::from_secs(RUNNERS.github.look_seconds),
      release_look: Duration::from_secs(RUNNERS.send.release_look_seconds),
      start_limit: Duration::from_secs(RUNNERS.send.start_seconds),
      lead: Duration::from_secs(RUNNERS.send.lead_seconds),
      preparing: Duration::from_secs(RUNNERS.send.preparing_seconds),
      names_file: settings.names_file.as_ref().map(expanded),
      token_file: settings.token_file.as_ref().map(expanded),
      data_root: data_root.to_path_buf(),
      home: home.to_path_buf(),
      deploy_tree: crate::placement::running_deploy_tree(),
      api: RUNNERS.github.api.clone(),
      hook,
      say: Say(Arc::new(|line| eprintln!("{line}"))),
    }
  }

  /// Their seats and rests as they stand now.
  pub fn state(&self) -> RunnersState {
    RunnersState {
      seats_held: Seats::held(&self.data_root, self.concurrent),
      concurrent: self.concurrent,
      resting: resting(&self.data_root),
    }
  }

  /// The line saying why a run that `why` passes on did not go to the runners.
  pub(crate) fn passed_line(&self, why: &PlaceReason) -> String {
    let words = &RUNNERS.words;
    let held = |why: &str| fill_marks(&words.held, &[("why", why)]);

    match why {
      PlaceReason::Unsendable { why } => held(why),
      PlaceReason::Resting { until_ms } => {
        match resting(&self.data_root).into_iter().find(|rest| rest.until == *until_ms) {
          Some(rest) => fill_marks(&words.off, &[("why", &rest.why)]),
          None => held(&why.words()),
        }
      }
      why => held(&why.words()),
    }
  }

  /// The thread beside the line here: once `waits` says the run has waited long enough, it is sent, and
  /// claimed for its place in the race. Why it is not sent goes to `note`, and where it stands to `tell`.
  pub(crate) fn follow(
    &self,
    stance: Stance,
    ask: &PlaceAsk<'_>,
    race: &Race,
    waits: &(dyn Fn(Duration) -> bool + Sync),
    note: &(dyn Fn(PlaceReason) + Sync),
    tell: &dyn Fn(RunnersStep),
  ) -> Raced {
    let Stance {
      at,
      outlasts_rests,
      ahead,
    } = stance;
    let beside = Beside {
      race,
      outlasts_rests,
      pause: Stop::look_every().min(self.look),
      note,
      told: Told::new(race, tell, ahead),
    };
    let mut runtime = None;
    let mut built_by = None;

    while race.side().is_none() {
      if let Some(rest) = rest_of(&self.data_root, None) {
        let resting = PlaceReason::Resting {
          until_ms: rest.until,
        };

        note(resting.clone());
        beside.told.passed(resting);

        if !outlasts_rests {
          return Raced::Stayed;
        }

        self.outstand(rest.until, beside.pause, race);
        continue;
      }

      if !waits(self.after) {
        std::thread::sleep(beside.pause);
        continue;
      }

      let runtime = match &runtime {
        Some(runtime) => runtime,
        None => match tokio::runtime::Builder::new_current_thread().enable_all().build() {
          Ok(built) => runtime.insert(built),
          Err(why) => {
            let why = PlaceReason::Unsendable {
              why: why.to_string(),
            };

            note(why.clone());
            beside.told.passed(why);
            return Raced::Stayed;
          }
        },
      };

      let let_go = {
        let race = race.clone();

        LetGo::when(move || race.side().is_some())
      };

      beside.told.trying();

      match ended_by(let_go, || self.send(ask, race, runtime)) {
        // Whatever failed once the run was settled elsewhere failed for that.
        Err(_) if race.side().is_some() => return Raced::Stayed,
        Ok(Some((github, sent))) => {
          beside.told.sent(sent.plan.jobs.len());

          let went = self.followed(at, ask, race, runtime, &github, &sent, &beside.told);
          let late = beside.told.late.take();

          if went == Raced::Stayed && race.side().is_none() {
            // A rest it began is waited out and a late start is sent again; a run called off, which rests
            // nothing, is not.
            if outlasts_rests && (late || rest_of(&self.data_root, Some(&sent.slug)).is_some()) {
              continue;
            }

            note(not_sent());
          }

          return went;
        }
        Ok(None) => return Raced::Stayed,
        Err(unsent) => {
          if !self.looks_on(unsent, &beside, runtime, &mut built_by) {
            return Raced::Stayed;
          }
        }
      }
    }

    Raced::Stayed
  }

  // Waits while the rest standing until `until_ms` stands, which a start may lift, or until the run is settled.
  fn outstand(&self, until_ms: i64, pause: Duration, race: &Race) {
    while race.side().is_none() && resting(&self.data_root).iter().any(|rest| rest.until == until_ms) {
      std::thread::sleep(pause);
    }
  }

  // What a send that did not go leaves the thread to do: whether it looks again.
  fn looks_on(
    &self,
    unsent: Unsent,
    beside: &Beside<'_>,
    runtime: &Runtime,
    built_by: &mut Option<Instant>,
  ) -> bool {
    let rests_until = self.reason_of(&unsent).and_then(|why| {
      let until = match why {
        PlaceReason::Resting { until_ms } => Some(until_ms),
        _ => None,
      };

      (beside.note)(why.clone());
      beside.told.passed(why);
      until
    });

    match unsent {
      Unsent::Full => std::thread::sleep(self.look),
      Unsent::Unbuilt(binary) => {
        beside.told.unsendable(&self.waiting_line(&binary.commit));

        if !self.released_later(&binary, beside.race, runtime, built_by, beside.told.quiet) {
          if beside.outlasts_rests && rest_of(&self.data_root, None).is_some() {
            *built_by = None;
            return true;
          }

          if beside.race.side().is_none() {
            (beside.note)(not_sent());
          }

          return false;
        }
      }
      unsent => {
        // A rest this send began is no late start's, and one that could not be written stands nowhere.
        let began = matches!(unsent, Unsent::Rest(..));

        if !began {
          self.stays(unsent, beside.told.quiet);
        }

        let Some(until) = rests_until.filter(|_| beside.outlasts_rests) else {
          return false;
        };

        if began {
          wait_out(until, beside.pause, beside.race);
        } else {
          self.outstand(until, beside.pause, beside.race);
        }
      }
    }

    true
  }

  // Why a send did not go, a rest it calls for begun first so the reason names the one that stands.
  fn reason_of(&self, unsent: &Unsent) -> Option<PlaceReason> {
    let Unsent::Rest(repository, why) = unsent else { return unsent.reason() };

    self.rest(repository.as_ref(), why, RUNNERS.send.rest_seconds);
    self.rested(repository.as_ref()).or_else(|| unsent.reason())
  }

  // The rest standing for `repository`, as a reason.
  fn rested(&self, repository: Option<&Slug>) -> Option<PlaceReason> {
    rest_of(&self.data_root, repository).map(|rest| PlaceReason::Resting {
      until_ms: rest.until,
    })
  }

  // Why a run that will not be sent stays here, said; the runners rested where that is why.
  fn stays(&self, unsent: Unsent, quiet: bool) {
    match unsent {
      Unsent::Held(why) if !quiet => eprintln!("{}", fill_marks(&RUNNERS.words.held, &[("why", &why)])),
      Unsent::Held(_) => {}
      Unsent::Rest(repository, why) => self.rest(repository.as_ref(), &why, RUNNERS.send.rest_seconds),
      Unsent::Unsaid(_) | Unsent::Full | Unsent::Resting(_) | Unsent::Unbuilt(_) => {}
    }
  }

  // Waits for the binary's release, `until` being when the wait that began it is given up; false where the run
  // is not to be sent any more.
  fn released_later(
    &self,
    binary: &Awaited,
    race: &Race,
    runtime: &Runtime,
    until: &mut Option<Instant>,
    quiet: bool,
  ) -> bool {
    let words = &RUNNERS.words;
    let seconds = RUNNERS.send.binary_seconds;
    let until = *until.get_or_insert_with(|| {
      if !quiet {
        eprintln!("{}", self.waiting_line(&binary.commit));
      }

      Instant::now() + Duration::from_secs(seconds)
    });
    let mut next = Instant::now() + self.release_look;

    while race.side().is_none() {
      if let Some(rest) = rest_of(&self.data_root, None) {
        if !quiet {
          eprintln!("{}", fill_marks(&words.off, &[("why", &rest.why)]));
        }

        return false;
      }

      if Instant::now() >= until {
        self.stays(
          Unsent::Held(fill_marks(&words.binary_late, &[("seconds", &seconds.to_string())])),
          quiet,
        );
        return false;
      }

      if Instant::now() >= next {
        let asked = async {
          if binary.github.release_asset(&binary.testbed, &binary.tag, BINARY_ASSET).await? {
            return Ok::<_, Fault>(Some(true));
          }

          let failed = self.build_failed(&binary.github, &binary.testbed, &binary.commit).await?;

          Ok(failed.then_some(false))
        };

        match unless_settled(runtime, race, asked) {
          Ok(Ok(Some(stands))) => return stands,
          Ok(Ok(None)) => next = Instant::now() + self.release_look,
          Ok(Err(fault)) => {
            self.stays(fault.into(), quiet);
            return false;
          }
          Err(_) => return false,
        }
      }

      std::thread::sleep(Stop::look_every().min(self.release_look));
    }

    false
  }

  // Why the run waits for the binary of `commit`.
  fn waiting_line(&self, commit: &str) -> String {
    let words = &RUNNERS.words;
    let line = fill_marks(&words.unbuilt, &[("commit", commit.get(..12).unwrap_or(commit))]);

    match Mark::of(&self.data_root, commit).and_then(|mark| mark.why) {
      Some(why) => fill_marks(&words.unbuilt_why, &[("line", &line), ("why", &why)]),
      None => line,
    }
  }

  // Whether the build of the binary of `commit` ended with no release; the runners are rested where it did.
  async fn build_failed(&self, github: &Github, testbed: &Slug, commit: &str) -> Result<bool, Fault> {
    let Some((pushed, run)) = failed_build(github, testbed, commit, &self.data_root).await? else {
      return Ok(false);
    };
    let what = &RUNNERS.words.binary_failed;
    let why = self.failure(github, testbed, run, what, Some("binary")).await;

    // Kept whatever settles this run meanwhile.
    ended_by(LetGo::default(), || {
      // Taken before the rest begins, so another build may start as soon as that ends.
      let next = from_now(Duration::from_secs(RUNNERS.send.rest_seconds));

      self.rest(None, &why, RUNNERS.send.rest_seconds);

      if let Err(error) = set_aside(&self.data_root, commit, &pushed, next) {
        eprintln!("{error}");
      }
    });
    Ok(true)
  }

  fn rest(&self, repository: Option<&Slug>, why: &str, seconds: u64) {
    rest(&self.data_root, &self.hook, repository, why, Duration::from_secs(seconds));
  }

  /// The binary of the testbed release of `commit`, not live yet, built ahead of its going live from the
  /// trees at `tree`: the build is started where none was, once more where it failed, and looked at
  /// otherwise. `commit` is the whole one the release's `built-from` will name. No rest is begun here.
  pub async fn build_ahead(&self, tree: &Path, commit: &str) -> BuiltAhead {
    self.looked_ahead(tree, commit).await.unwrap_or_else(BuiltAhead::Failed)
  }

  async fn looked_ahead(&self, tree: &Path, commit: &str) -> Result<BuiltAhead, String> {
    let live = self
      .deploy_tree
      .as_deref()
      .and_then(live_release_real)
      .and_then(|release| built_from(&release));

    // The live release's mark is its own: a new tag there would leave its runs waiting.
    if live.as_deref() == Some(commit) {
      return Ok(BuiltAhead::Ready);
    }

    let repositories = trees(tree, &self.home)?;
    let origin = &repositories[0].origin;
    let testbed = Slug::of(origin).ok_or_else(|| RUNNERS.words.elsewhere.clone())?;
    let (tools, _) = tools(tree)?;
    let planned = PlanTestbed {
      commit: commit.to_owned(),
      release: String::new(),
    };
    let mut plan = binary_plan(&repositories, planned, tools)?;
    let tag = ahead_tag(commit, &plan.repositories[1..]);

    plan.testbed.release = url(&testbed, &tag);
    plan.keep = live.iter().map(|live| tag_of(&self.data_root, live)).collect();

    let token = Github::token(self.token_file.as_deref()).map_err(|fault| fault.to_string())?;
    let github = Github::new(&self.api, token);
    let unwritten = |why: std::io::Error| why.to_string();
    let _alone = alone(&self.data_root, "runners-binary").map_err(unwritten)?;
    let mut mark = Mark::of(&self.data_root, commit).unwrap_or_default();

    if mark.tag.as_ref().is_some_and(|known| *known != tag) {
      // Built from other siblings, so it must not pass for this release's, whatever fails below.
      Mark::forget(&self.data_root, commit).map_err(unwritten)?;
      mark = Mark::default();
    }

    let stands = github.release_asset(&testbed, &tag, BINARY_ASSET).await;

    if stands.map_err(|fault| fault.to_string())? {
      mark.tag = Some(tag);
      mark.plan = Some(serde_json::to_string(&plan).map_err(|why| why.to_string())?);
      mark.why = None;
      mark.keep(&self.data_root, commit).map_err(unwritten)?;
      return Ok(BuiltAhead::Ready);
    }

    if let Some(why) = mark.why {
      return Ok(BuiltAhead::Failed(why));
    }

    if mark.tag.is_some() && mark.pushed.is_some() {
      let failed = failed_build(&github, &testbed, commit, &self.data_root).await;
      let Some((_, run)) = failed.map_err(|fault| fault.to_string())? else {
        return Ok(BuiltAhead::Going);
      };

      if mark.tries >= 2 {
        let what = &RUNNERS.words.binary_failed;
        let why = self.failure(&github, &testbed, run, what, Some("binary")).await;

        // The live release may build at once.
        mark.pushed = None;
        mark.next = from_now(Duration::ZERO);
        mark.why = Some(why.clone());
        mark.keep(&self.data_root, commit).map_err(unwritten)?;
        return Ok(BuiltAhead::Failed(why));
      }
    }

    let remotes: Vec<&str> = repositories.iter().map(|tree| tree.origin.as_str()).collect();

    github.all_public(&remotes).await.map_err(|fault| fault.to_string())?;

    let text = serde_json::to_string(&plan).map_err(|why| why.to_string())?;
    let found = Screen::reading(self.names_file.as_deref())?.read_plan(&text, &repositories[0].allowed);

    if !found.is_empty() {
      return Err(found.join("; "));
    }

    let pushed = start(&repositories[0].top, origin, &text)?;

    Mark {
      next: from_now(Duration::from_secs(RUNNERS.send.binary_seconds)),
      pushed: Some(pushed),
      tag: Some(tag),
      plan: Some(text),
      tries: mark.tries + 1,
      why: None,
    }
    .keep(&self.data_root, commit)
    .map_err(unwritten)?;
    Ok(BuiltAhead::Going)
  }

  // The run pushed to the runners; none where this side or another took it meanwhile.
  fn send(
    &self,
    ask: &PlaceAsk<'_>,
    race: &Race,
    runtime: &Runtime,
  ) -> Result<Option<(Github, Sent)>, Unsent> {
    let words = words_there(BINARY, ask);

    // A runner's output is one stream.
    if words.iter().take_while(|word| *word != "--").any(|word| word == "--json") {
      return Err(Unsent::Unsaid(RUNNERS.words.one_stream.clone()));
    }

    let checkout = PathBuf::from(git_line(&ask.cwd, &["rev-parse", "--show-toplevel"])?);

    if names_a_path(&words, &checkout, &self.home) {
      return Err(Unsent::Held(RUNNERS.words.local_path.clone()));
    }

    let within = git_line(&ask.cwd, &["rev-parse", "--show-prefix"])?;
    let within = Some(within.trim_end_matches('/').to_owned()).filter(|dir| !dir.is_empty());
    // Its past runs are kept under the name it waits by, which it may not stand in a line under yet.
    let name = ask.turn.map_or_else(|| ask.command.join(" "), str::to_owned);
    let past =
      TurnRuns::of(ask.env, &ask.cwd.to_string_lossy(), &name).map_or_else(Vec::new, |runs| runs.runs());
    let wanted = if splits(&words) { shares(mean_seconds(&past)) } else { 1 };
    let seats = Seats::take(&self.data_root, self.concurrent, wanted).ok_or(Unsent::Full)?;
    let repo = Repository::read(&checkout).map_err(|refusal| Unsent::Held(refusal.0))?;
    let mut trees = trees(&checkout, &self.home)?;

    with_shared(&mut trees, &repo.declaration, ask.env)?;

    let ready = self.ready(race, runtime, &checkout, trees)?;
    let programs = needed_programs(&repo, ask.programs, std::slice::from_ref(&words), false);

    self.all_held(&repo, &programs)?;

    let snapshots = ready
      .trees
      .iter()
      .map(|tree| match (&tree.commit, &tree.laid) {
        (Some(commit), _) => held_commit(&tree.top, &tree.origin, commit),
        (None, Some(content)) => snapshot_laid(&tree.top, &tree.origin, content),
        (None, None) => snapshot(&tree.top, &tree.origin),
      })
      .collect::<Result<Vec<Snapshot>, String>>()?;

    if let Some(rev) = since(&words)
      && !snapshots[0].holds(&rev)
    {
      return Err(Unsent::Held(fill_marks(&RUNNERS.words.unpushed_since, &[("rev", &rev)])));
    }

    let count = seats.count();
    let jobs = (1..=count)
      .map(|index| PlanJob {
        command: pinned(&words, &checkout),
        share: (count > 1).then(|| format!("{index}/{count}")),
        dir: within.clone(),
      })
      .collect();
    let sent =
      self.pushed(race, &ready, snapshots, jobs, &programs, mean_seconds(&past), seats, Some(ask.env))?;

    Ok(sent.map(|sent| (ready.github, sent)))
  }

  // Refuses a run needing what no runner has or can be given, which would fail there.
  fn all_held(&self, repo: &Repository, programs: &[String]) -> Result<(), Unsent> {
    let lacking = holds::lacking(&self.data_root, &repo.declaration.test, programs);

    if lacking.is_empty() {
      return Ok(());
    }

    let names = lacking.join(", ");

    Err(Unsent::Held(fill_marks(&RUNNERS.words.lacks_needed, &[("names", &names)])))
  }

  // What a push of `trees` stands on, the testbed's binary among it.
  fn ready(
    &self,
    race: &Race,
    runtime: &Runtime,
    checkout: &Path,
    trees: Vec<Tree>,
  ) -> Result<Ready, Unsent> {
    let main = &trees[0];
    let slug = Slug::of(&main.origin).ok_or_else(|| RUNNERS.words.elsewhere.clone())?;

    if let Some(rest) = rest_of(&self.data_root, Some(&slug)) {
      return Err(Unsent::Resting(rest.until));
    }

    let release = self
      .deploy_tree
      .as_deref()
      .and_then(live_release_real)
      .ok_or_else(|| RUNNERS.words.unreleased.clone())?;
    let testbed_commit = built_from(&release).ok_or_else(|| RUNNERS.words.unreleased.clone())?;
    let testbed_origin = git_line(&release, &["config", "--get", "remote.origin.url"])?;
    let github = Github::new(&self.api, Github::token(self.token_file.as_deref())?);
    let remotes: Vec<&str> =
      trees.iter().map(|tree| tree.origin.as_str()).chain([testbed_origin.as_str()]).collect();
    let mut slugs = unless_settled(runtime, race, github.all_public(&remotes))??;
    let testbed = slugs.pop().ok_or_else(|| RUNNERS.words.unreleased.clone())?;
    let (tools, cache) = tools(checkout)?;
    let screen = Screen::reading(self.names_file.as_deref())?;
    let tag = tag_of(&self.data_root, &testbed_commit);
    let planned_testbed = PlanTestbed {
      commit: testbed_commit.clone(),
      release: url(&testbed, &tag),
    };

    let build = self.built(
      race,
      runtime,
      &github,
      &testbed,
      &release,
      (&testbed_origin, &planned_testbed, &tools),
      &screen,
      main,
    )?;

    match build {
      Build::Stands => {}
      Build::Failed => return Err(Unsent::Unsaid(RUNNERS.words.binary_failed.clone())),
      Build::Awaited => {
        return Err(Unsent::Unbuilt(Box::new(Awaited {
          github,
          testbed,
          commit: testbed_commit,
          tag,
        })));
      }
    }

    Ok(Ready {
      github,
      testbed: planned_testbed,
      tools,
      cache,
      trees,
      slugs,
    })
  }

  // The plan of `jobs` cleared and pushed with the snapshots it names; none where the run was settled
  // meanwhile. A call `env` names keeps the run as started from here: its start there cannot be ruled out.
  #[allow(clippy::too_many_arguments)]
  fn pushed(
    &self,
    race: &Race,
    ready: &Ready,
    snapshots: Vec<Snapshot>,
    jobs: Vec<PlanJob>,
    programs: &[String],
    mean: Option<f64>,
    seats: Seats,
    env: Option<&Env>,
  ) -> Result<Option<Sent>, Unsent> {
    let main = &ready.trees[0];
    let slug = ready.slugs[0].clone();
    let repositories = ready
      .trees
      .iter()
      .zip(&snapshots)
      .zip(&ready.slugs)
      .map(|((tree, snapshot), slug)| PlanRepository {
        url: slug.url(),
        commit: snapshot.commit.clone(),
        at: tree.at.clone(),
      })
      .collect();
    let plan = Plan {
      testbed: PlanTestbed {
        commit: ready.testbed.commit.clone(),
        release: ready.testbed.release.clone(),
      },
      repositories,
      main: main.at.clone(),
      cache: ready.cache.clone(),
      tools: PlanTools {
        rust: ready.tools.rust.clone(),
        bun: ready.tools.bun.clone(),
      },
      programs: programs.to_vec(),
      holds: holds::wanted(&self.data_root),
      browsers: locked_at(&snapshots[0].checkout, &snapshots[0].commit, &RUNNERS.send.browser_package)?,
      jobs,
      keep: Vec::new(),
    };
    let text = serde_json::to_string(&plan).map_err(|why| why.to_string())?;
    let screen = Screen::reading(self.names_file.as_deref())?;
    let mut cleared = Vec::with_capacity(ready.trees.len());

    for (at, (tree, snapshot)) in ready.trees.iter().zip(snapshots).enumerate() {
      let plan = (at == 0).then_some(text.as_str());

      cleared.push(screen.clear(snapshot, &tree.allowed, plan, &[]).map_err(|found| found.join("; "))?);
    }

    if race.side().is_some() {
      return Ok(None);
    }

    if let Some(env) = env {
      call_runs::started(env);
    }

    let pushed = |why: String| Unsent::Rest(None, why);
    let mut uploaded = Vec::new();

    for (tree, cleared) in ready.trees.iter().zip(&cleared).skip(1) {
      uploaded.extend(Uploaded::of(cleared, &tree.origin).map_err(pushed)?);
    }

    let commit = {
      let _alone = alone(&self.data_root, &format!("runner-bench-{}", slug.to_string().replace('/', "_")))
        .map_err(|why| Unsent::Held(why.to_string()))?;

      Cleared::start(&cleared[0], &main.origin).map_err(pushed)?
    };
    // The run is there already: without a record only the sweep misses it, so it goes on and says why.
    let record = Pushed::record(&self.data_root, &slug, &commit).map_err(|why| eprintln!("{why}")).ok();
    let limit = Duration::from_secs_f64(
      (mean.unwrap_or_default() * 3.0).max(RUNNERS.send.least_limit_seconds as f64),
    );

    Ok(Some(Sent {
      slug,
      commit,
      plan,
      limit,
      record,
      _seats: seats,
      _uploaded: uploaded,
    }))
  }

  // What stands of the runners' binary of the live testbed release; its build is started where none does.
  #[allow(clippy::too_many_arguments)]
  fn built(
    &self,
    race: &Race,
    runtime: &Runtime,
    github: &Github,
    testbed: &Slug,
    release: &Path,
    (origin, planned, tools): (&str, &PlanTestbed, &PlanTools),
    screen: &Screen,
    from: &Tree,
  ) -> Result<Build, Unsent> {
    let (tag, commit) = (tag_of(&self.data_root, &planned.commit), &planned.commit);
    let asked = async {
      if github.release_asset(testbed, &tag, BINARY_ASSET).await? {
        return Ok::<_, Fault>(Some(Build::Stands));
      }

      Ok(self.build_failed(github, testbed, commit).await?.then_some(Build::Failed))
    };

    // The testbed's trees are read only where a build has to be asked for.
    if let Some(build) = unless_settled(runtime, race, asked)?? {
      return Ok(build);
    }

    // The plan the release that deployed this one left, else one of the trees as they stand.
    let (text, allowed) = match Mark::of(&self.data_root, commit).and_then(|mark| mark.plan) {
      Some(text) => {
        let repo = Repository::read(release).map_err(|refusal| Unsent::Held(refusal.0))?;

        (text, repo.declaration.check.personal_data_allowed)
      }
      None => {
        let repositories = trees(release, &self.home)?;
        let testbed = PlanTestbed {
          commit: planned.commit.clone(),
          release: planned.release.clone(),
        };
        let tools = PlanTools {
          rust: tools.rust.clone(),
          bun: tools.bun.clone(),
        };
        let plan = binary_plan(&repositories, testbed, tools)?;
        let text = serde_json::to_string(&plan).map_err(|why| why.to_string())?;

        (text, repositories[0].allowed.clone())
      }
    };
    let found = screen.read_plan(&text, &allowed);

    if !found.is_empty() {
      return Err(Unsent::Held(found.join("; ")));
    }

    let asked = released(github, testbed, commit, &self.data_root, (&from.top, origin, &text));

    let stands = runtime.block_on(asked).map_err(|unbuilt| match unbuilt {
      Unbuilt::Github(fault) => fault.into(),
      Unbuilt::Push(why) => Unsent::Rest(None, why),
    })?;

    Ok(if stands { Build::Stands } else { Build::Awaited })
  }
}

// The plan a build of the testbed's binary is pushed with, over `repositories`, the testbed's own first, each
// at its HEAD.
fn binary_plan(repositories: &[Tree], testbed: PlanTestbed, tools: PlanTools) -> Result<Plan, String> {
  let placed = repositories
    .iter()
    .map(|tree| {
      let slug = Slug::of(&tree.origin).ok_or_else(|| RUNNERS.words.elsewhere.clone())?;

      Ok(PlanRepository {
        url: slug.url(),
        commit: git_line(&tree.top, &["rev-parse", "HEAD"])?,
        at: tree.at.clone(),
      })
    })
    .collect::<Result<Vec<_>, String>>()?;

  Ok(Plan {
    testbed,
    main: repositories[0].at.clone(),
    repositories: placed,
    cache: String::new(),
    tools,
    programs: Vec::new(),
    holds: false,
    browsers: Vec::new(),
    jobs: Vec::new(),
    keep: Vec::new(),
  })
}

// The tag of a release built ahead: the testbed's commit, and a digest of the siblings built into it.
fn ahead_tag(commit: &str, siblings: &[PlanRepository]) -> String {
  let mut built: Vec<String> = siblings.iter().map(|one| format!("{} {}\n", one.url, one.commit)).collect();

  built.sort();

  let digest = format!("{:x}", Sha256::digest(built.concat()));

  format!("runner-{commit}-{}", &digest[..12])
}

// What GitHub answers, given up once the run is settled.
fn unless_settled<T>(runtime: &Runtime, race: &Race, asked: impl Future<Output = T>) -> Result<T, Unsent> {
  runtime.block_on(async {
    let settled = async {
      while race.side().is_none() {
        tokio::time::sleep(Stop::look_every()).await;
      }
    };

    tokio::select! {
      answered = asked => Ok(answered),
      () = settled => Err(Unsent::Held(String::new())),
    }
  })
}

// The first line a job's log marks as an error, after the line above it where that one stands outside every
// group: a group lists a step's script and environment.
fn errors_of(log: &str) -> Vec<&str> {
  let mut above = None;
  let mut grouped = false;

  for line in log.lines().map(unstamped) {
    if let Some(error) = line.strip_prefix("##[error]") {
      return above.into_iter().chain([error]).collect();
    }

    if line.starts_with("##[group]") {
      grouped = true;
      above = None;
    } else if line.starts_with("##[endgroup]") {
      grouped = false;
      above = None;
    } else if !grouped {
      above = Some(line).filter(|line| !line.is_empty());
    }
  }

  Vec::new()
}

// A line of a job's log without the time GitHub opens it with.
fn unstamped(line: &str) -> &str {
  let line = line.trim_start_matches('\u{feff}');

  line
    .split_once(' ')
    .filter(|(stamp, _)| chrono::DateTime::parse_from_rfc3339(stamp).is_ok())
    .map_or(line, |(_, said)| said)
}

// The words with a `--since` naming a revision here replaced by the commit it names.
fn pinned(words: &[String], checkout: &Path) -> Vec<String> {
  let commit = |rev: &str| {
    git_line(checkout, &["rev-parse", "--verify", &format!("{rev}^{{commit}}")])
      .unwrap_or_else(|_| rev.to_owned())
  };
  let mut after_since = false;

  words
    .iter()
    .map(|word| {
      if std::mem::replace(&mut after_since, word == "--since") {
        return commit(word);
      }

      word
        .strip_prefix("--since=")
        .map_or_else(|| word.clone(), |rev| format!("--since={}", commit(rev)))
    })
    .collect()
}

// The revision the words are compared since, where they name one.
fn since(words: &[String]) -> Option<String> {
  words.iter().enumerate().find_map(|(at, word)| {
    if word == "--since" {
      words.get(at + 1).cloned()
    } else {
      word.strip_prefix("--since=").map(str::to_owned)
    }
  })
}

fn cancelled(conclusion: Option<&str>) -> bool {
  conclusion == Some("cancelled")
}

// What following a run there came to.
enum Lost {
  Quiet(String),
  Rest(Option<Slug>, String, u64),
}

impl From<Fault> for Lost {
  fn from(fault: Fault) -> Self {
    match fault {
      Fault::Refused(403 | 429) => Self::Rest(None, fault.to_string(), RUNNERS.send.rest_seconds),
      _ => Self::Quiet(fault.to_string()),
    }
  }
}

impl RunnerPlacement {
  // The run there looked at until every job is at its command; none, called off, where it does not get there
  // or `race` is settled first.
  fn at_command(
    &self,
    race: &Race,
    runtime: &Runtime,
    github: &Github,
    sent: &Sent,
    told: &Told<'_>,
  ) -> Option<Run> {
    let began = Instant::now();
    let sent_ms = now_ms();
    let mut found = None;

    loop {
      if race.side().is_some() {
        self.called_off(runtime, github, sent, found);
        return None;
      }

      match runtime.block_on(self.started(github, sent)) {
        Ok((run, jobs)) => {
          found = run.as_ref().map(|run| run.id);

          if jobs.all_at_command()
            && let Some(run) = run
          {
            note_start(&self.data_root);
            return Some(run);
          }

          if let Some(run) = run.as_ref().filter(|run| run.status == "completed") {
            if !told.quiet {
              eprintln!("{}", fill_marks(&RUNNERS.words.held, &[("why", &RUNNERS.words.ended_early)]));
            }

            told.unsendable(&RUNNERS.words.ended_early);
            runtime.block_on(self.emptied(github, sent, run.id));

            // One called off on GitHub says nothing about the repository.
            if !cancelled(run.conclusion.as_deref()) {
              let early = &RUNNERS.words.ended_early;
              let why = runtime.block_on(self.failure(github, &sent.slug, run.id, early, None));

              self.rest(Some(&sent.slug), &why, RUNNERS.send.rest_seconds);
            }

            return None;
          }

          if let (Some(run), Some(job)) = (found, jobs.failed.first()) {
            self.failed_early(runtime, github, sent, run, job, told);
            return None;
          }

          told.stands(jobs);
        }
        Err(Lost::Rest(repository, why, seconds)) => {
          self.rest(repository.as_ref(), &why, seconds);

          if let Some(resting) = self.rested(repository.as_ref()) {
            told.passed(resting);
          }

          self.called_off(runtime, github, sent, found);
          return None;
        }
        Err(Lost::Quiet(_)) => {}
      }

      if began.elapsed() >= self.start_limit {
        self.late(sent_ms, told);
        self.called_off(runtime, github, sent, found);
        return None;
      }

      std::thread::sleep(self.look);
    }
  }

  // A run one of whose jobs failed before its command, given up at once: it goes on here and its repository
  // rests.
  fn failed_early(
    &self,
    runtime: &Runtime,
    github: &Github,
    sent: &Sent,
    run: u64,
    job: &str,
    told: &Told<'_>,
  ) {
    let words = &RUNNERS.words;
    let what = &words.failed_early;
    let said = fill_marks(&words.early_job, &[("why", what), ("job", job)]);

    if !told.quiet {
      eprintln!("{}", fill_marks(&words.held, &[("why", &said)]));
    }

    told.unsendable(&said);
    self.called_off(runtime, github, sent, Some(run));

    let why = runtime.block_on(self.failure(github, &sent.slug, run, what, Some(job)));

    self.rest(Some(&sent.slug), &why, RUNNERS.send.rest_seconds);
  }

  // A run sent at `sent_ms` whose jobs did not reach their command in time: where they are not only late, the
  // runners rest unless another run has started since.
  fn late(&self, sent_ms: i64, told: &Told<'_>) {
    let jobs = told.jobs.borrow().clone();
    let words = &RUNNERS.words;
    let why = jobs.over_line(self.start_limit, &words.slow_start, &words.preparing_late);
    let rested = !jobs.late_only() && rest_late(&self.data_root, &self.hook, sent_ms, &why);

    if !rested && !told.quiet {
      eprintln!("{}", fill_marks(&words.held, &[("why", &why)]));
    }

    told.late.set(true);
    told.unsendable(&why);
  }

  // Why a run failed, `what` saying how: the failed step of the job named, else of its first failed job, with
  // that job's log kept on this machine, or as much of it as GitHub gave.
  async fn failure(
    &self,
    github: &Github,
    slug: &Slug,
    run: u64,
    what: &str,
    named: Option<&str>,
  ) -> String {
    let words = &RUNNERS.words;
    let jobs = match github.jobs(slug, run).await {
      Ok(jobs) => jobs,
      Err(fault) => {
        return fill_marks(&words.jobs_unread, &[("why", what), ("error", &fault.to_string())]);
      }
    };
    let failed = |conclusion: &Option<String>| conclusion.as_deref() == Some("failure");
    let Some(job) = jobs
      .iter()
      .find(|job| named.map_or_else(|| failed(&job.conclusion), |name| job.name == name))
    else {
      return what.to_owned();
    };
    let why = match job.steps.iter().find(|step| failed(&step.conclusion)) {
      Some(step) => {
        fill_marks(&words.early_step, &[("why", what), ("step", &step.name), ("job", &job.name)])
      }
      None if failed(&job.conclusion) => fill_marks(&words.early_job, &[("why", what), ("job", &job.name)]),
      None => what.to_owned(),
    };
    let log = match self.job_log(github, slug, job.id).await {
      Ok(log) => redacted(&log),
      Err(fault) => {
        return fill_marks(&words.log_unread, &[("why", &why), ("error", &fault.to_string())]);
      }
    };
    let why = errors_of(&log)
      .into_iter()
      .fold(why, |why, said| fill_marks(&words.early_said, &[("why", &why), ("said", said)]));
    let record = format!("run: {run}\nrepository: {slug}\njob: {}\nwhy: {why}\nlog:\n{log}", job.name);

    kept(&self.data_root, &why, &record)
  }

  // GitHub may not hold the log of a job just ended yet.
  async fn job_log(&self, github: &Github, slug: &Slug, job: u64) -> Result<String, Fault> {
    for _ in 0..RUNNERS.send.log_retries {
      match github.job_log(slug, job).await {
        Err(Fault::Refused(404)) => tokio::time::sleep(self.look).await,
        answered => return answered,
      }
    }

    github.job_log(slug, job).await
  }

  // The run followed for the place `at` in the race, its output printed.
  #[allow(clippy::too_many_arguments)]
  fn followed(
    &self,
    at: usize,
    ask: &PlaceAsk<'_>,
    race: &Race,
    runtime: &Runtime,
    github: &Github,
    sent: &Sent,
    told: &Told<'_>,
  ) -> Raced {
    let Some(run) = self.at_command(race, runtime, github, sent, told) else {
      return Raced::Stayed;
    };

    if !race.claim(Side::There(at)) {
      self.called_off(runtime, github, sent, Some(run.id));
      return Raced::Stayed;
    }

    eprintln!("{}", fill_marks(&RUNNERS.words.sent, &[("url", &run.html_url)]));

    let checkout =
      git_line(&ask.cwd, &["rev-parse", "--show-toplevel"]).map_or_else(|_| ask.cwd.clone(), PathBuf::from);
    // The entry in the line names the run there, for whoever reads the line.
    let placed = PlacedRun::stand(ask, &checkout, &format!("GitHub {}", run.html_url));

    placed.turn_came();

    let heard = AtomicU64::new(0);
    let came =
      standing("GitHub", &heard, &|| true, || self.ended(runtime, github, sent, run.id, &|| false));

    match came.map_err(|lost| self.lost(lost)) {
      Ok(jobs) => {
        let mut stdout = std::io::stdout().lock();
        let code = jobs.iter().filter_map(|(result, _)| result.code).find(|code| *code != 0).unwrap_or(0);

        for (_, said) in &jobs {
          let _ = stdout.write_all(said.as_bytes());
        }

        let _ = stdout.flush();

        if code != 0 {
          let values = [("code", code.to_string()), ("url", run.html_url.clone())];
          let values = values.each_ref().map(|(mark, value)| (*mark, value.as_str()));

          eprintln!("{}", fill_marks(&RUNNERS.words.failed_there, &values));
        }

        Raced::Ended(u8::try_from(code).unwrap_or(1))
      }
      Err(()) => Raced::Broken,
    }
  }

  // A claimed run that came to no result, said.
  fn lost(&self, lost: Lost) {
    let why = match lost {
      Lost::Quiet(why) => why,
      Lost::Rest(repository, why, seconds) => {
        self.rest(repository.as_ref(), &why, seconds);
        why
      }
    };

    eprintln!("{}", fill_marks(&RUNNERS.words.lost, &[("why", &why)]));
  }

  /// The commands run over the commits, claimed on `race` once every job is at its command: each job's
  /// result and output, the whole commands first. None where they did not go or came to no whole result,
  /// which leaves them to be run here; `off` cancels a claimed run, and `tell` hears where the run stands.
  #[allow(clippy::too_many_arguments)]
  pub fn run_commits(
    &self,
    ask: &CommitAsk,
    race: &Race,
    off: &dyn Fn() -> bool,
    tell: &dyn Fn(RunnersStep),
  ) -> Option<Vec<(JobResult, String)>> {
    let told = Told::new(race, tell, false);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
    let let_go = {
      let race = race.clone();

      LetGo::when(move || race.side().is_some())
    };
    let mut built_by = None;
    let (github, sent) = loop {
      if race.side().is_some() {
        return None;
      }

      if let Some(rest) = rest_of(&self.data_root, None) {
        told.passed(PlaceReason::Resting {
          until_ms: rest.until,
        });
        return None;
      }

      told.trying();

      match ended_by(let_go.clone(), || self.send_commits(ask, race, &runtime)) {
        // A run already pushed goes on to be called off.
        Err(_) if race.side().is_some() => return None,
        Ok(Some(sent)) => break sent,
        Ok(None) => return None,
        Err(Unsent::Full) => {
          told.passed(PlaceReason::Full);
          std::thread::sleep(self.look);
        }
        Err(Unsent::Unbuilt(binary)) => {
          told.unsendable(&self.waiting_line(&binary.commit));

          if !self.released_later(&binary, race, &runtime, &mut built_by, false) {
            return None;
          }
        }
        Err(unsent) => {
          if let Some(why) = self.reason_of(&unsent) {
            told.passed(why);
          }

          if !matches!(unsent, Unsent::Rest(..)) {
            self.stays(unsent, false);
          }

          return None;
        }
      }
    };

    told.sent(sent.plan.jobs.len());

    let run = self.at_command(race, &runtime, &github, &sent, &told)?;

    if !race.claim(Side::There(0)) {
      self.called_off(&runtime, &github, &sent, Some(run.id));
      return None;
    }

    eprintln!("{}", fill_marks(&RUNNERS.words.sent, &[("url", &run.html_url)]));
    self.ended(&runtime, &github, &sent, run.id, off).map_err(|lost| self.lost(lost)).ok()
  }

  // As `send`, for commands over commits.
  fn send_commits(
    &self,
    ask: &CommitAsk,
    race: &Race,
    runtime: &Runtime,
  ) -> Result<Option<(Github, Sent)>, Unsent> {
    let wanted = ask.split.as_ref().map_or(0, |_| shares(ask.mean));
    let whole = ask.whole.len() as u64;
    let seats = Seats::take(&self.data_root, self.concurrent, whole + wanted).ok_or(Unsent::Full)?;
    let split = seats.count().saturating_sub(whole);

    if ask.split.is_some() && split == 0 || seats.count() < whole {
      return Err(Unsent::Full);
    }

    let trees = ask.placed.iter().map(|(tree, _)| tree.clone()).collect();
    let ready = self.ready(race, runtime, &ask.checkout, trees)?;
    let repo = Repository::read(&ask.checkout).map_err(|refusal| Unsent::Held(refusal.0))?;

    self.all_held(&repo, &ask.programs)?;
    let snapshots = ask
      .placed
      .iter()
      .map(|(tree, commit)| held_commit(&tree.top, &tree.origin, commit))
      .collect::<Result<Vec<Snapshot>, String>>()?;

    if let Some(rev) = &ask.since
      && !snapshots[0].holds(rev)
    {
      return Err(Unsent::Held(fill_marks(&RUNNERS.words.unpushed_since, &[("rev", rev)])));
    }

    let job = |command: &Vec<String>, share: Option<String>| PlanJob {
      command: command.clone(),
      share,
      dir: None,
    };
    let jobs = ask
      .whole
      .iter()
      .map(|command| job(command, None))
      .chain(ask.split.iter().flat_map(|command| {
        (1..=split).map(move |index| job(command, (split > 1).then(|| format!("{index}/{split}"))))
      }))
      .collect();
    let sent = self.pushed(race, &ready, snapshots, jobs, &ask.programs, ask.mean, seats, None)?;

    Ok(sent.map(|sent| (ready.github, sent)))
  }

  // The run of the push where GitHub lists it, and how its jobs stand.
  async fn started(&self, github: &Github, sent: &Sent) -> Result<(Option<Run>, JobStands), Lost> {
    let total = sent.plan.jobs.len();
    let found = github.run_of(&sent.slug, &sent.commit, BENCH_BRANCH, BENCH_WORKFLOW_PATH).await?;
    let Some(run) = found else { return Ok((None, JobStands::unstarted(total))) };
    let jobs = github.jobs(&sent.slug, run.id).await?;

    Ok((Some(run), JobStands::of(&jobs, total)))
  }

  // A run no longer wanted, cancelled; one GitHub does not list yet is looked for a few times.
  fn called_off(&self, runtime: &Runtime, github: &Github, sent: &Sent, run: Option<u64>) {
    let listed = run.or_else(|| {
      (0..RUNNERS.send.cancel_looks).find_map(|_| {
        std::thread::sleep(self.look);

        let asked = github.run_of(&sent.slug, &sent.commit, BENCH_BRANCH, BENCH_WORKFLOW_PATH);

        runtime.block_on(asked).ok().flatten().map(|run| run.id)
      })
    });

    if let Some(run) = listed
      && let Err(why) = runtime.block_on(github.cancel(&sent.slug, run))
    {
      eprintln!("{why}");
    }
  }

  // The claimed run waited for to its end, and each job's result and output in the plan's order.
  fn ended(
    &self,
    runtime: &Runtime,
    github: &Github,
    sent: &Sent,
    run: u64,
    off: &dyn Fn() -> bool,
  ) -> Result<Vec<(JobResult, String)>, Lost> {
    let claimed = Instant::now();
    let overdue = || {
      let seconds = sent.limit.as_secs().to_string();

      Lost::Quiet(fill_marks(&RUNNERS.words.overdue, &[("seconds", &seconds)]))
    };

    let conclusion = loop {
      match runtime.block_on(github.run(&sent.slug, run)) {
        Ok(found) if found.status == "completed" => break found.conclusion,
        Ok(_) | Err(Fault::Unreached(_)) => {}
        Err(fault) => {
          let _ = runtime.block_on(github.cancel(&sent.slug, run));

          return Err(fault.into());
        }
      }

      if off() {
        let _ = runtime.block_on(github.cancel(&sent.slug, run));

        return Err(Lost::Quiet(RUNNERS.words.off.clone()));
      }

      if claimed.elapsed() >= sent.limit {
        let _ = runtime.block_on(github.cancel(&sent.slug, run));

        return Err(overdue());
      }

      std::thread::sleep(self.look);
    };

    let judged = runtime.block_on(self.results(github, sent, run, conclusion.as_deref()));

    runtime.block_on(self.emptied(github, sent, run));
    judged
  }

  // An ended run's artifacts removed, whatever they came to, and its record once none is left; then the
  // repository's caches past their room.
  async fn emptied(&self, github: &Github, sent: &Sent, run: u64) {
    match cleared(github, &sent.slug, run).await {
      Ok(()) => {
        if let Some(record) = &sent.record {
          record.forget();
        }
      }
      Err(why) => eprintln!("{why}"),
    }

    if let Err(why) = trimmed(github, &sent.slug).await {
      eprintln!("{why}");
    }
  }

  // Why a job's runner ran no command, `unsaid` where it gave no reason, with all it said kept on this machine.
  fn unrun(
    &self,
    sent: &Sent,
    run: u64,
    index: usize,
    result: &JobResult,
    said: &str,
    why: &str,
  ) -> String {
    let record = format!(
      "run: {run}\nrepository: {}\njob: bench {index}\nwhy: {why}\nresult: {}\noutput:\n{said}",
      sent.slug,
      serde_json::json!(result),
    );

    kept(&self.data_root, why, &record)
  }

  // A job's code stands where its result is of the commits, share and testbed the plan sent.
  async fn results(
    &self,
    github: &Github,
    sent: &Sent,
    run: u64,
    conclusion: Option<&str>,
  ) -> Result<Vec<(JobResult, String)>, Lost> {
    let artifacts = github.artifacts(&sent.slug, run).await?;
    let commits: Vec<(String, String)> =
      sent.plan.repositories.iter().map(|one| (one.at.clone(), one.commit.clone())).collect();
    let mut jobs = Vec::new();

    for (index, job) in sent.plan.jobs.iter().enumerate() {
      let name = format!("result-{index}");
      let Some(artifact) = artifacts.iter().find(|one| one.name == name) else {
        let incomplete = &RUNNERS.words.incomplete;

        // One called off on GitHub says nothing about the repository.
        if cancelled(conclusion) {
          return Err(Lost::Quiet(incomplete.clone()));
        }

        let job = format!("bench {index}");
        let why = self.failure(github, &sent.slug, run, incomplete, Some(&job)).await;

        return Err(Lost::Rest(Some(sent.slug.clone()), why, RUNNERS.send.rest_seconds));
      };
      let (result, said, list) = github.result(&sent.slug, artifact.id).await?;

      if sent.plan.holds
        && let Some(list) = list
      {
        holds::keep(&self.data_root, &list);
      }

      if result.lacks_program {
        let lacking = result.why.as_deref().unwrap_or(&RUNNERS.words.lacking);
        let why = self.unrun(sent, run, index, &result, &said, lacking);

        return Err(Lost::Rest(Some(sent.slug.clone()), why, RUNNERS.send.unfit_rest_seconds));
      }

      // A test that found no program this machine has failed for the runner's want of it.
      if let Some(program) = result.unfound.iter().find(|program| on_path(program).is_some()) {
        let unsaid = fill_marks(&RUNNERS.words.no_program, &[("program", program)]);
        let why = self.unrun(sent, run, index, &result, &said, result.why.as_deref().unwrap_or(&unsaid));

        return Err(Lost::Rest(Some(sent.slug.clone()), why, RUNNERS.send.unfit_rest_seconds));
      }

      // The same for a library, named whatever else the job said: a failed setup says only that it failed.
      if let Some(library) = result.unfound_libraries.iter().find(|library| library_here(library)) {
        let unopened = fill_marks(&RUNNERS.words.no_library, &[("library", library)]);
        let why = self.unrun(sent, run, index, &result, &said, &unopened);

        return Err(Lost::Rest(Some(sent.slug.clone()), why, RUNNERS.send.unfit_rest_seconds));
      }

      if let Some((refused, rest_seconds)) = refused_there(&result.refused) {
        let why = self.unrun(sent, run, index, &result, &said, &refused);

        return Err(Lost::Rest(Some(sent.slug.clone()), why, rest_seconds));
      }

      // A runner that could not run the repository would fail its next run the same way.
      if !result.ran {
        let incomplete = result.why.as_deref().unwrap_or(&RUNNERS.words.incomplete);
        let why = self.unrun(sent, run, index, &result, &said, incomplete);

        return Err(Lost::Rest(Some(sent.slug.clone()), why, RUNNERS.send.rest_seconds));
      }

      let ours = result.share == job.share
        && result.commits == commits
        && result.testbed == sent.plan.testbed.commit;

      if !(ours && result.code.is_some()) {
        return Err(Lost::Quiet(result.why.unwrap_or_else(|| RUNNERS.words.incomplete.clone())));
      }

      jobs.push((result, said));
    }

    Ok(jobs)
  }
}

// What a runner's refused connections say of it, with how long the repository rests from the runners: a port
// that answers here is the runner's want; a line naming no port of its loopback may be, so another machine
// judges the run; a port that refuses here too leaves the failure standing.
fn refused_there(refused: &[RefusedLine]) -> Option<(String, u64)> {
  let said = &RUNNERS.words;
  let quoted = |words: &str, one: &RefusedLine| fill_marks(words, &[("line", &one.line)]);

  if let Some(one) = refused.iter().find(|one| one.port.is_some_and(answers_here)) {
    return Some((quoted(&said.refused_answering, one), RUNNERS.send.unfit_rest_seconds));
  }

  let unplaced = refused.iter().find(|one| one.port.is_none())?;

  Some((quoted(&said.refused_unplaced, unplaced), RUNNERS.send.rest_seconds))
}

fn answers_here(port: u16) -> bool {
  let wait = Duration::from_millis(RUNNERS.send.answer_millis);
  let loopbacks = [
    SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
    SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
  ];

  loopbacks.iter().any(|address| TcpStream::connect_timeout(address, wait).is_ok())
}
