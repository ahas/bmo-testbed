//! A deployment's gate run on GitHub Actions' runners while the deployment waits for its seat of the line
//! (docs/boundary.md, 「GitHub Actions' runners」): the static check one job and the suite split into shares, over
//! the commits the gate in line would judge. Whatever does not come to a whole result leaves the gate to the line.
//! Under an order naming a place after the runners, the gate is sent to them at once and waited for.

use bmo_testbed_deploy::deployment::BuiltThere;
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bmo_testbed_client::{CommandRun, LongTest, PageQuery, PartTime};
use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::deploy_steps::DeployStep as OwnStep;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::measures::MEASURES;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Env, PlaceReason, Race, Side};
use bmo_testbed_core::turn_runs::{TurnRun, TurnRuns};
use bmo_testbed_core::verb::{BINARY, DATA_ROOT_VARIABLE};
use bmo_testbed_deploy::deployment::{
  Ahead, AheadAsk, BuildAsk, BuildFallback, BuiltAhead, Gate, GateAsk, GateFault, GateFooting, GateOutcome,
  GateStep, LaidUnits,
};
use bmo_testbed_deploy::expansion::{committed_head, outside_roots_ahead};
use bmo_testbed_deploy::run::run_quiet;
use bmo_testbed_record::Record;

use super::{gate_commands, gate_programs, logged_reason, suite_reason};
use crate::kept_here;
use crate::placement::runners::{
  Awaiting, Baseline, CommitAsk, JobResult, RunnerPlacement, RunnersStep, Tree, mean_seconds,
  needed_programs, placed_trees, with_shared,
};
use crate::placement::{Ordered, PlacedMachines, reads};

// How many passed runs of the suite its mean time is read from.
const PAST_RUNS: usize = 5;

// The name the suite's times on the runners are kept under.
const SUITE_TIMES: &str = "gate suite on the runners";

/// The runners a deployment's gate may go to: the settings' own where their order names them, and none for a
/// repository whose declaration keeps its runs here.
pub fn runners_of(
  placed: Option<&PlacedMachines>,
  repo: &Repository,
  env: &Env,
) -> Option<RunnerPlacement> {
  placed
    .filter(|placed| placed.order.contains(&Ordered::Runners))
    .and_then(|placed| placed.runners.clone())
    .filter(|_| matches!(kept_here(env, Some(repo)), Ok(None)))
}

/// `inner` with its check and suite also run ahead on the runners.
pub struct RunnersGate<'a> {
  pub inner: &'a dyn Gate,
  pub runners: RunnerPlacement,
  /// Where the checkouts of this machine are looked up.
  pub env: Env,
  /// The deployed repository's name.
  pub repository: String,
  /// Whether the deployment puts live the testbed whose releases the runners run.
  pub deploys_runners: bool,
  /// Whether the order names a place after the runners, the gate then being theirs first.
  pub first: bool,
}

impl Gate for RunnersGate<'_> {
  fn ahead(&self, ask: &AheadAsk<'_>) -> Option<Box<dyn Ahead>> {
    let mut runners = self.runners.clone();

    if self.first {
      runners.after = Duration::ZERO;
    }

    let stands: Arc<Mutex<Option<RunnersStep>>> = Arc::default();
    let waited = self.first.then(|| First {
      runners: runners.clone(),
      stands: Arc::clone(&stands),
    });
    let job = Job {
      runners,
      env: self.env.clone(),
      repository: self.repository.clone(),
      root: ask.root.to_path_buf(),
      commit: ask.commit.to_owned(),
      since: ask.since.map(str::to_owned),
      suite: ask.suite,
      declaration: ask.declaration.clone(),
    };
    let race = Race::default();
    let off = Arc::new(AtomicBool::new(false));
    let came: Arc<Mutex<Option<Came>>> = Arc::default();
    let thread = {
      let (race, off, came) = (race.clone(), Arc::clone(&off), Arc::clone(&came));

      std::thread::spawn(move || {
        let tell = |step| {
          if let Ok(mut stands) = stands.lock() {
            *stands = Some(step);
          }
        };
        let ran = job.run(&race, &|| off.load(Ordering::Relaxed), &tell);

        if let Ok(mut came) = came.lock() {
          *came = ran;
        }
      })
    };

    Some(Box::new(Running {
      race,
      off,
      came,
      root: ask.root.to_path_buf(),
      thread: Mutex::new(Some(thread)),
      standing: OnceCell::new(),
      first: waited,
    }))
  }

  fn pass(&self, ask: &GateAsk<'_>) -> GateOutcome {
    self.inner.pass(ask)
  }

  // The runners' binary of the release, looked at on a thread of its own: the deployment asks from inside its
  // runtime.
  fn build_ahead(&self, tree: &Path, commit: &str) -> Option<BuiltAhead> {
    if !self.deploys_runners {
      return None;
    }

    let runners = &self.runners;
    let look = || match tokio::runtime::Builder::new_current_thread().enable_all().build() {
      Ok(runtime) => runtime.block_on(runners.build_ahead(tree, commit)),
      Err(why) => BuiltAhead::Failed(why.to_string()),
    };
    let looked = std::thread::scope(|scope| scope.spawn(look).join());

    Some(looked.unwrap_or_else(|_| BuiltAhead::Failed(RUNNERS.words.ahead_lost.clone())))
  }

  fn start_at(&self, seat: usize) {
    self.inner.start_at(seat);
  }

  fn machines(&self) -> Vec<String> {
    self.inner.machines()
  }

  fn build(&self, ask: &BuildAsk<'_>) -> Option<Result<BuiltThere, GateFault>> {
    self.inner.build(ask)
  }

  fn build_fallback(&self) -> BuildFallback {
    self.inner.build_fallback()
  }

  fn lay_units(&self, laid: &LaidUnits<'_>) -> Vec<(String, Result<(), String>)> {
    self.inner.lay_units(laid)
  }

  fn bring_testbed(&self, release: &Path, commit: &str) -> Vec<(String, Result<Vec<String>, String>)> {
    self.inner.bring_testbed(release, commit)
  }

  fn here(&self) -> Option<&dyn Gate> {
    self.inner.here()
  }

  fn dependents(&self, ask: &GateAsk<'_>) -> GateOutcome {
    self.inner.dependents(ask)
  }
}

/// The gate asked of the runners at once, where no machine judged it; none where they come to no whole result.
pub(super) fn judged_now(
  runners: &RunnerPlacement,
  env: &Env,
  repository: &str,
  ask: &GateAsk<'_>,
) -> Option<GateOutcome> {
  let job = Job {
    runners: RunnerPlacement {
      after: Duration::ZERO,
      ..runners.clone()
    },
    env: env.clone(),
    repository: repository.to_owned(),
    root: ask.root.to_path_buf(),
    commit: ask.commit.to_owned(),
    since: ask.since.map(str::to_owned),
    suite: ask.suite,
    declaration: ask.declaration.clone(),
  };

  // On a thread of its own: the runners' client blocks on a runtime, and the caller stands inside one.
  std::thread::scope(|scope| scope.spawn(move || job.run(&Race::default(), &|| false, &|_| {})).join())
    .unwrap_or_else(|why| std::panic::resume_unwind(why))
    .filter(|came| !came.moved())
    .map(|came| came.outcome)
}

struct Came {
  outcome: GateOutcome,
  /// The trees the commit's manifests and declaration name outside the checkout.
  roots: Vec<PathBuf>,
  /// The shared versions it was judged against, where the declaration names any.
  shared: Option<Baseline>,
}

impl Came {
  // Whether the shared versions' main branch left the commit the runners read, so the gate here judges again.
  fn moved(&self) -> bool {
    self
      .shared
      .as_ref()
      .is_some_and(|read| !Baseline::of(&read.root).is_ok_and(|now| now.head == read.head))
  }
}

// The gate under way on its own thread.
struct Running {
  race: Race,
  off: Arc<AtomicBool>,
  came: Arc<Mutex<Option<Came>>>,
  root: PathBuf,
  thread: Mutex<Option<JoinHandle<()>>>,
  // Whether its failure stood when first seen.
  standing: OnceCell<bool>,
  first: Option<First>,
}

// What a gate the runners have first is waited for by.
struct First {
  runners: RunnerPlacement,
  // Where its sender last said it stands.
  stands: Arc<Mutex<Option<RunnersStep>>>,
}

impl Running {
  fn join(&self) {
    if let Ok(mut thread) = self.thread.lock()
      && let Some(thread) = thread.take()
    {
      let _ = thread.join();
    }
  }

  fn ended(&self) -> bool {
    self
      .thread
      .lock()
      .is_ok_and(|thread| thread.as_ref().is_none_or(JoinHandle::is_finished))
  }

  // Waits until the runners claim the gate, pass it on or are late, and then calls them off, saying why. A gate
  // not yet pushed is given their lead to get there.
  fn awaited(&self, first: &First) {
    let runners = &first.runners;
    let began = Instant::now();
    let mut waiting_said = false;
    let why = loop {
      if self.race.side().is_some() {
        return;
      }

      let ended = self.ended();
      let step = first.stands.lock().ok().and_then(|stands| stands.clone());

      match step {
        // Why one that cannot be sent stays is said by its sender.
        Some(RunnersStep::Passed(why @ (PlaceReason::Full | PlaceReason::Resting { .. }))) => {
          break Some(runners.passed_line(&why));
        }
        Some(RunnersStep::Passed(_)) => break None,
        _ if ended => break None,
        Some(RunnersStep::Stands(at, jobs)) => match runners.awaiting(at.elapsed(), &jobs) {
          Awaiting::Over(line) => break Some(line),
          Awaiting::On(Some(line)) if !waiting_said => {
            (runners.say.0)(&line);
            waiting_said = true;
          }
          Awaiting::On(_) => {}
        },
        // Its jobs' stand is told right after.
        Some(RunnersStep::Sent(_)) => {}
        _ if began.elapsed() >= runners.lead => {
          let seconds = runners.lead.as_secs().to_string();

          break Some(fill_marks(&RUNNERS.words.unsent_over, &[("seconds", &seconds)]));
        }
        _ => {}
      }

      std::thread::sleep(Stop::look_every().min(Duration::from_millis(100)));
    };

    // Claimed there meanwhile, their result is waited for and nothing is said.
    if self.race.claim(Side::Here)
      && let Some(why) = why
    {
      (first.runners.say.0)(&why);
    }
  }
}

impl Ahead for Running {
  fn failed(&self) -> bool {
    if let Some(stood) = self.standing.get() {
      return *stood;
    }

    let Ok(came) = self.came.lock() else { return false };
    let Some(came) = came.as_ref() else { return false };
    let Came { outcome, roots, .. } = came;

    if outcome.passed {
      return false;
    }

    // A sibling that moved since may be what mends it, so the gate in line judges that.
    *self.standing.get_or_init(|| {
      let now = roots
        .iter()
        .map(|root| committed_head(root, &self.root).map(|(_, head)| head))
        .collect::<Result<BTreeSet<_>, _>>();
      let judged: Option<BTreeSet<String>> =
        outcome.footing.as_ref().map(|footing| footing.heads.iter().cloned().collect());

      !came.moved() && now.ok() == judged
    })
  }

  fn seat_came(&self) {
    // One the runners have first is waited for once its outcome is asked.
    if self.first.is_none() {
      self.race.claim(Side::Here);
    }
  }

  fn outcome(&self) -> Option<GateOutcome> {
    if let Some(first) = &self.first {
      self.awaited(first);
    }

    // Unclaimed, it is called off and nothing is waited for.
    if !matches!(self.race.side(), Some(Side::There(_))) {
      return None;
    }

    self.join();

    let came = self.came.lock().ok()?;
    let came = came.as_ref()?;

    // A failure already seen to stand has left the line, whatever moved since.
    (self.standing.get() == Some(&true) || !came.moved()).then(|| came.outcome.clone())
  }
}

impl Drop for Running {
  fn drop(&mut self) {
    self.race.claim(Side::Here);
    self.off.store(true, Ordering::Relaxed);
    self.join();
  }
}

// What the thread is asked, owned by it.
struct Job {
  runners: RunnerPlacement,
  env: Env,
  repository: String,
  root: PathBuf,
  commit: String,
  since: Option<String>,
  suite: bool,
  declaration: Declaration,
}

// Each tree as it goes up, with the commit it goes up at.
type Sent = Vec<(Tree, String)>;

// Each tree the commit's manifests and declaration name, its repository and the head it is laid at.
struct Laid {
  root: PathBuf,
  top: PathBuf,
  head: String,
}

impl Job {
  // As the gate in line lays them; a list that cannot be read sends nothing, since a runner lacking a sibling
  // would fail the commit for it.
  fn laid(&self) -> Result<Vec<Laid>, String> {
    let run = |line: &[String], cwd: &Path| run_quiet(line, Some(cwd));

    outside_roots_ahead("ahead", &self.root, &self.commit, &self.runners.data_root, &run)?
      .into_iter()
      .chain(reads::sibling_trees(&self.declaration, &self.root)?)
      .map(|root| committed_head(&root, &self.root).map(|(top, head)| Laid { root, top, head }))
      .collect()
  }

  // What the gate came to once the line has been waited for long enough; none where it is left to the line.
  fn run(&self, race: &Race, off: &dyn Fn() -> bool, tell: &dyn Fn(RunnersStep)) -> Option<Came> {
    let began = Instant::now();

    while began.elapsed() < self.runners.after {
      if race.side().is_some() || off() {
        return None;
      }

      std::thread::sleep(Stop::look_every().min(Duration::from_millis(100)));
    }

    let said = |why: String| eprintln!("{why}");
    let laid = self.laid().map_err(said).ok()?;
    let (ask, shared) = self.commit_ask(&laid).map_err(said).ok()?;
    let jobs = self.runners.run_commits(&ask, race, off, tell)?;
    let heads = laid.iter().map(|one| one.head.clone()).collect();

    if let Some(settled) = race.settled_at() {
      self.keep_suite_time(&jobs, settled.duration_since(began));
    }

    Some(Came {
      outcome: outcome(&jobs, heads, &self.log_dir(), &self.commit),
      roots: laid.into_iter().map(|one| one.root).collect(),
      shared,
    })
  }

  // The suite's time as its shares add up, which the deployment's own record, holding the longest, does not say.
  fn keep_suite_time(&self, jobs: &[(JobResult, String)], waited: Duration) {
    let shares = jobs.get(1..).unwrap_or_default();

    if shares.is_empty() || shares.iter().any(|(result, _)| result.code != Some(0)) {
      return;
    }

    if let Some(times) = suite_times(&self.runners.data_root, &self.root) {
      times.keep(TurnRun {
        waited_seconds: waited.as_secs_f64(),
        ran_seconds: shares.iter().map(|(result, _)| result.run_seconds).sum(),
        short: false,
        ended: now_ms(),
        checkout: self.root.to_string_lossy().into_owned(),
        ..TurnRun::default()
      });
    }
  }

  // The suite's mean time: from its shares' where the runners have run it, else from past deployments.
  fn mean_suite(&self) -> Option<f64> {
    let kept = suite_times(&self.runners.data_root, &self.root).map_or_else(Vec::new, |times| times.runs());

    mean_seconds(&kept).or_else(|| deployed_suite(&self.runners.data_root, &self.repository))
  }

  fn log_dir(&self) -> PathBuf {
    self.runners.data_root.join("testbed")
  }

  // Every repository that goes up at its commit: the checkout, the trees beside it and the shared versions'.
  fn placed(&self, laid: &[Laid]) -> Result<(Sent, Option<Baseline>), String> {
    let named: Vec<PathBuf> = laid.iter().map(|one| one.root.clone()).collect();
    let mut trees = placed_trees(&self.root, &named, &self.runners.home)?;

    for (at, tree) in trees.iter_mut().enumerate() {
      tree.commit = Some(if at == 0 {
        self.commit.clone()
      } else if let Some(one) = laid.iter().find(|one| one.top == tree.top) {
        one.head.clone()
      } else {
        committed_head(&tree.top, &self.root)?.1
      });
    }

    let shared = with_shared(&mut trees, &self.declaration, &self.env)?;
    let placed = trees
      .into_iter()
      .filter_map(|tree| tree.commit.clone().map(|commit| (tree, commit)))
      .collect();

    Ok((placed, shared))
  }

  fn commit_ask(&self, laid: &[Laid]) -> Result<(CommitAsk, Option<Baseline>), String> {
    let (placed, shared) = self.placed(laid)?;
    let since = self.since.iter().flat_map(|since| ["--since".to_owned(), since.clone()]);
    let words = |verb: &[&str]| {
      std::iter::once(BINARY)
        .chain(verb.iter().copied())
        .map(str::to_owned)
        .chain(since.clone())
        .collect::<Vec<_>>()
    };
    let repo = Repository {
      root: self.root.clone(),
      declaration: self.declaration.clone(),
    };

    let commands = gate_commands(&repo, self.since.as_deref());
    let asked = gate_programs(&repo, self.since.as_deref());

    let ask = CommitAsk {
      checkout: self.root.clone(),
      placed,
      since: self.since.clone(),
      programs: needed_programs(&repo, &asked, &commands, true),
      mean: self.mean_suite(),
      whole: vec![words(&["check", "static", "--deploying", "--json"])],
      split: self.suite.then(|| words(&["suite", "--again", "--json"])),
    };

    Ok((ask, shared))
  }
}

fn suite_times(data_root: &Path, root: &Path) -> Option<TurnRuns> {
  let data = data_root.to_string_lossy().into_owned();
  let env = Env::from([(DATA_ROOT_VARIABLE.to_owned(), data)]);

  TurnRuns::of(&env, &root.to_string_lossy(), SUITE_TIMES)
}

// The mean time of the suite in the repository's newest deployments whose tests passed, which the record holds
// wherever their gate ran; none where it holds none.
fn deployed_suite(data_root: &Path, repository: &str) -> Option<f64> {
  let query = PageQuery {
    limit: Some(200),
    ..PageQuery::default()
  };
  let deployments = Record::open(data_root).and_then(|record| record.deployments(&query)).ok()?;
  let took: Vec<f64> = deployments
    .items
    .iter()
    .filter(|one| one.repository_name.as_deref() == Some(repository))
    .flat_map(|one| &one.steps)
    .filter(|step| step.name == OwnStep::Tests.name() && step.exit_code == Some(0))
    .filter_map(|step| step.spent_ms.map(|spent| spent as f64 / 1000.0))
    .take(PAST_RUNS)
    .collect();

  (!took.is_empty()).then(|| took.iter().sum::<f64>() / took.len() as f64)
}

// The parts of jobs that ran beside one another: a part takes its longest time, and the long tests of every
// job, since the tests of one part are shared out among them.
fn merged_parts(jobs: &[(JobResult, String)]) -> Vec<PartTime> {
  let mut parts: Vec<PartTime> = Vec::new();

  for (_, said) in jobs {
    let run = said.lines().rev().find_map(|line| serde_json::from_str::<CommandRun>(line).ok());

    for mut part in run.into_iter().flat_map(|run| run.parts) {
      let tests = std::mem::take(&mut part.long_tests);
      let at = parts.iter().position(|held| held.name == part.name).unwrap_or_else(|| {
        parts.push(part.clone());
        parts.len() - 1
      });

      parts[at].millis = parts[at].millis.max(part.millis);
      keep_longest(&mut parts[at].long_tests, tests);
    }
  }

  parts
}

// The tests added to those held, one of each name at its longer time, the longest the policy keeps standing.
fn keep_longest(held: &mut Vec<LongTest>, more: Vec<LongTest>) {
  for test in more {
    match held.iter_mut().find(|one| one.name == test.name) {
      Some(one) => one.seconds = one.seconds.max(test.seconds),
      None => held.push(test),
    }
  }

  held.sort_by_key(|one| std::cmp::Reverse(one.seconds));
  held.truncate(MEASURES.numbers.long_tests_kept);
}

// The gate's answer from its jobs: the static check's first, then the suite's shares.
fn outcome(jobs: &[(JobResult, String)], heads: Vec<String>, log_dir: &Path, commit: &str) -> GateOutcome {
  let step = |name: &str, jobs: &[(JobResult, String)]| GateStep {
    name: name.to_owned(),
    code: jobs
      .iter()
      .filter_map(|(result, _)| result.code)
      .find(|code| *code != 0)
      .unwrap_or(0)
      .into(),
    waited_seconds: 0.0,
    ran_seconds: jobs
      .iter()
      .map(|(result, _)| result.prepare_seconds + result.run_seconds)
      .fold(0.0, f64::max),
  };
  let (check, suite) = jobs.split_at(jobs.len().min(1));
  let mut steps = vec![step("check", check)];
  // The check's failure comes first, as in line, where its failure leaves the suite unrun.
  let failed_check = steps[0].code != 0;

  if !failed_check && !suite.is_empty() {
    steps.push(step(OwnStep::Tests.name(), suite));
  }

  let code = steps.iter().map(|step| step.code).find(|code| *code != 0).unwrap_or(0);
  // The failing job's output kept here, which the reason names.
  let log = jobs.iter().position(|(result, _)| result.code != Some(0)).and_then(|at| {
    let file = log_dir.join(format!("runners-gate-{}-{at}.log", &commit[..commit.len().min(12)]));
    let written = std::fs::create_dir_all(log_dir).and_then(|()| std::fs::write(&file, &jobs[at].1));

    written.map_err(|why| eprintln!("{why}")).ok().map(|()| file)
  });
  let reason = if failed_check {
    logged_reason(fill_marks(&DEPLOY.run.gate_check, &[("code", &code.to_string())]), log.as_deref())
  } else {
    suite_reason(code, log.as_deref())
  };
  let parts = merged_parts(jobs);

  let mut toolchains: Vec<String> = jobs
    .iter()
    .flat_map(|(result, _)| &result.tools)
    .map(|(_, said)| said.clone())
    .collect();

  toolchains.sort();
  toolchains.dedup();

  GateOutcome {
    passed: code == 0,
    reason,
    flaky: jobs.iter().flat_map(|(result, _)| result.flaky.iter().cloned()).collect(),
    steps,
    parts,
    footing: Some(GateFooting {
      heads,
      toolchains: toolchains.join("\n"),
      machine: Some("GitHub".to_owned()),
    }),
    ..GateOutcome::default()
  }
}
