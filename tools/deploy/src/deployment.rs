//! One call of `testbed/deploy` (docs/deploy.md, 「The hosted deploy tool」): the arguments read, the
//! checkout found, the deploy verb run outside the harness the session stands in, or a deployment already
//! under way attached to, and the deployment followed through the testbed's record to what came of it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use bmo_testbed_client::{Deployment, DeploymentState};
use bmo_testbed_core::answer::{Cut, cap_items};
use bmo_testbed_core::declaration::{Repository, same_name};
use bmo_testbed_core::policy::deploy_tool::DEPLOY_TOOL;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::turn::{Env, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_deploy::deployment::DeployPlaces;
use bmo_testbed_deploy::line::{
  DeployLine, DeployTicket, RootTurn, later_left, standing, urgent_left, waiting_ticket,
};
use bmo_testbed_deploy::progress::deploy_progress_at;
use bmo_testbed_deploy::tree::{DeployRecord, read_deploy_record};
use bmo_testbed_deploy::unit::{DEPLOY_UNIT_MARKER, DEPLOY_UNIT_PREFIX};
use bmo_testbed_record::{Record, record_path};
use bmo_testbed_suite::dependents::registry_path;
use serde::Deserialize;
use serde_json::Value;

use crate::checkout::find_checkout;
use crate::following::{Course, newest, of_commit, of_repository};
use bmo_app_call::Answer;

/// The testbed's binary, found on the path where the release's own does not stand.
pub const TESTBED: &str = "bmo-testbed";

/// The folder the tool host runs a placed tool from, under the tool's folder in the release.
pub const PLACED: &str = ".placed";

// The variable naming the data root the registry stands under.
pub use bmo_testbed_core::verb::DATA_ROOT_VARIABLE;

/// The variable naming a harness's process, which the verb refuses and which is taken out of its
/// environment.
pub const HARNESS_VARIABLE: &str = "CLAUDE_PID";

// What the service manager answers of a unit that has not yet ended.
const STILL_ACTIVE: [&str; 4] = ["active", "activating", "deactivating", "reloading"];

/// The arguments the entry's input schema states.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arguments {
  pub repository: String,
  pub commit: String,
  pub why: String,
  #[serde(default)]
  pub dry_run: Option<bool>,
  #[serde(default)]
  pub attach: Option<bool>,
  /// Why the deployment goes first in the deployment line, where it does.
  #[serde(default)]
  pub first: Option<String>,
  /// Why the deployment waits on no hold, where it does not.
  #[serde(default)]
  pub urgent: Option<String>,
}

/// The arguments read off a call, or why they do not read.
pub fn read_arguments(arguments: &Value) -> Result<Arguments, String> {
  let read: Arguments = shaped(arguments)?;

  filled(&[
    ("repository", Some(&read.repository)),
    ("commit", Some(&read.commit)),
    ("why", Some(&read.why)),
    ("first", read.first.as_ref()),
    ("urgent", read.urgent.as_ref()),
  ])?;
  hexadecimal(&read.commit)?;
  Ok(read)
}

/// A call's arguments read into the shape an entry's schema states, or why they do not read.
pub fn shaped<T: serde::de::DeserializeOwned>(arguments: &Value) -> Result<T, String> {
  serde_json::from_value(arguments.clone())
    .map_err(|why| fill_marks(&DEPLOY_TOOL.lines.arguments, &[("why", &why.to_string())]))
}

/// Why one of the string arguments given, by its name, is empty; none given is passed over.
pub fn filled(arguments: &[(&str, Option<&String>)]) -> Result<(), String> {
  match arguments.iter().find(|(_, value)| value.is_some_and(|value| value.trim().is_empty())) {
    Some((argument, _)) => Err(fill_marks(&DEPLOY_TOOL.lines.empty, &[("argument", argument)])),
    None => Ok(()),
  }
}

/// Why a commit is not a commit's hexadecimal name of the policy's lengths.
pub fn hexadecimal(commit: &str) -> Result<(), String> {
  let numbers = &DEPLOY_TOOL.numbers;
  let commit = commit.trim();

  if (numbers.commit_shortest..=numbers.commit_longest).contains(&commit.len())
    && commit.chars().all(|digit| digit.is_ascii_hexdigit())
  {
    return Ok(());
  }

  Err(fill_marks(
    &DEPLOY_TOOL.lines.commit,
    &[
      ("shortest", &numbers.commit_shortest.to_string()),
      ("longest", &numbers.commit_longest.to_string()),
      ("commit", commit),
    ],
  ))
}

/// Where a call runs: its environment, the testbed binary the verb is run with, and how the unit is waited
/// on.
#[derive(Clone, Debug)]
pub struct Ground {
  /// The call's environment, which the tool host made from the session's record.
  pub env: Env,
  pub testbed: PathBuf,
  pub poll: Duration,
  /// Who the call is asked by, the session record's holder, named as who marks a deployment first.
  pub asker: Option<String>,
}

impl Ground {
  /// The ground of this process: its own environment, the release's binary where the executable runs from a
  /// release's placed folder, and the policy's waits.
  pub fn of_process() -> Self {
    let release = std::env::current_exe().ok().and_then(|exe| release_testbed(&exe));

    Self {
      env: process_env(),
      testbed: release.unwrap_or_else(|| PathBuf::from(TESTBED)),
      poll: Duration::from_secs(DEPLOY_TOOL.numbers.poll_seconds),
      asker: None,
    }
  }

  /// The testbed's data root the call reads, the variable's where the call names one.
  pub fn data_root(&self) -> PathBuf {
    self
      .env
      .get(DATA_ROOT_VARIABLE)
      .filter(|root| !root.is_empty())
      .map_or_else(data_root, PathBuf::from)
  }

  /// The testbed's record under the data root, which every deployment writes its course into.
  pub fn record(&self) -> PathBuf {
    record_path(&self.data_root())
  }

  // The verb's environment: the call's, less what would make the verb refuse it or run where it stands.
  fn verb_env(&self) -> impl Iterator<Item = (&String, &String)> {
    self
      .env
      .iter()
      .filter(|(name, _)| *name != HARNESS_VARIABLE && *name != DEPLOY_UNIT_MARKER)
  }

  /// A program run in the verb's environment, reading nothing on its standard input.
  pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);

    command.env_clear().envs(self.verb_env()).stdin(Stdio::null());
    command
  }
}

/// The testbed binary of the release an executable at `exe` was placed from, `<release>/bin/bmo-testbed`
/// beside `<release>/tools/<tool>/.placed/`, where the executable stands in such a folder and the binary
/// there.
pub fn release_testbed(exe: &Path) -> Option<PathBuf> {
  let placed = exe.parent()?;

  if placed.file_name()? != PLACED {
    return None;
  }

  let binary = placed.parent()?.parent()?.parent()?.join("bin").join(TESTBED);

  binary.is_file().then_some(binary)
}

/// The unit the verb said it runs in: the first word of its output naming a deployment's unit.
pub fn unit_of(said: &str) -> Option<String> {
  said
    .split_whitespace()
    .map(|word| {
      word.trim_matches(|character: char| !(character.is_ascii_alphanumeric() || character == '-'))
    })
    .find(|word| word.strip_prefix(DEPLOY_UNIT_PREFIX).is_some_and(|stamp| !stamp.is_empty()))
    .map(str::to_owned)
}

// What the verb wrote, its lines cut to whole ones under the answer's ceiling.
fn capped(text: &str) -> String {
  let said = &DEPLOY_TOOL.lines;
  let lines: Vec<&str> = text.trim_end().lines().collect();
  let capped = cap_items(&lines, |lines| lines.join("\n"), Cut::new(&said.said_unit, &said.said_how));
  let mut out = capped.kept.join("\n");

  if let Some(note) = capped.note {
    out.push('\n');
    out.push_str(&note);
  }

  out
}

/// What a finished verb said: standard error where it wrote there, standard output otherwise.
pub fn what_it_said(out: &str, err: &str) -> String {
  capped(if err.trim().is_empty() { out } else { err })
}

/// Whether the unit has not yet ended, as the service manager answers; why it could not be asked.
pub fn still_active(ground: &Ground, unit: &str) -> Result<bool, String> {
  let asked = ground
    .command("systemctl")
    .args(["--user", "is-active", unit])
    .stderr(Stdio::null())
    .output()
    .map_err(|why| why.to_string())?;
  let state = String::from_utf8_lossy(&asked.stdout);

  Ok(STILL_ACTIVE.contains(&state.trim()))
}

// Whether the commit live already carries the commit asked, as git answers in the checkout; not where git
// cannot tell.
fn contains(ground: &Ground, checkout: &Path, commit: &str, live: &str) -> bool {
  ground
    .command("git")
    .args(["merge-base", "--is-ancestor", commit.trim(), live])
    .current_dir(checkout)
    .stderr(Stdio::null())
    .status()
    .is_ok_and(|status| status.success())
}

// The last lines of the unit's journal, or why they could not be read.
fn journal_tail(ground: &Ground, unit: &str) -> String {
  let lines = DEPLOY_TOOL.numbers.journal_lines.to_string();
  let read = ground
    .command("journalctl")
    .args(["--user", "-u", unit, "--no-pager", "-o", "cat", "-n", &lines])
    .output();

  match read {
    Ok(read) if read.status.success() => capped(&String::from_utf8_lossy(&read.stdout)),
    Ok(read) => fill_marks(
      &DEPLOY_TOOL.lines.journal_unread,
      &[("why", String::from_utf8_lossy(&read.stderr).trim())],
    ),
    Err(why) => fill_marks(&DEPLOY_TOOL.lines.journal_unread, &[("why", &why.to_string())]),
  }
}

/// What came of a deployment the unit ran, judged by the record it left: live where it names the commit
/// asked for and is not the record read before the call.
pub fn outcome(
  commit: &str,
  unit: &str,
  before: Option<&DeployRecord>,
  after: Option<&DeployRecord>,
  journal: &dyn Fn() -> String,
  contains: &dyn Fn(&str) -> bool,
) -> Answer {
  let said = &DEPLOY_TOOL.lines;
  let asked = commit.trim().to_ascii_lowercase();
  let named = |record: &DeployRecord| record.commit.to_ascii_lowercase().starts_with(&asked);

  // The record naming a later commit that carries the one asked, or still as it stood before the call naming the
  // commit asked: this deployment laid nothing down.
  if let Some(record) =
    after.filter(|record| if named(record) { before == Some(*record) } else { contains(&record.commit) })
  {
    return unchanged(commit.trim(), Some(record), &record.commit, unit, None);
  }

  if let Some(record) = after.filter(|record| named(record)) {
    if before != Some(record) {
      return Answer::text(
        [
          fill_marks(&said.live, &[("commit", &record.commit), ("subject", &record.subject)]),
          previous_line(before),
          fill_marks(&said.message, &[("message", &record.message)]),
          fill_marks(&said.unit, &[("unit", unit)]),
        ]
        .join("\n"),
      );
    }

    return Answer::refusal(format!("{}\n{}", fill_marks(&said.not_written, &[("unit", unit)]), journal()));
  }

  let recorded = after.map_or_else(|| said.nothing_recorded.clone(), |record| record.commit.clone());

  Answer::refusal(format!(
    "{}\n{}",
    fill_marks(&said.not_live, &[("unit", unit), ("recorded", &recorded), ("commit", commit.trim())]),
    journal()
  ))
}

// What a deployment that laid nothing down answers (docs/deploy.md, 「The hosted deploy tool」): the commit asked
// already contained in the one live, which is named with its subject where the deployment record names it, the way
// back, the unit and the deployment where the record holds one.
fn unchanged(
  commit: &str,
  record: Option<&DeployRecord>,
  live: &str,
  unit: &str,
  id: Option<&str>,
) -> Answer {
  let said = &DEPLOY_TOOL.lines;
  let mut lines = vec![
    fill_marks(&said.unchanged, &[("commit", commit), ("live", live)]),
    record.map_or_else(
      || fill_marks(&said.live_bare, &[("commit", live)]),
      |record| fill_marks(&said.live, &[("commit", &record.commit), ("subject", &record.subject)]),
    ),
    said.going_back.clone(),
    fill_marks(&said.unit, &[("unit", unit)]),
  ];

  lines.extend(id.map(|id| fill_marks(&said.deployment, &[("id", id)])));
  Answer::text(lines.join("\n"))
}

// The line naming the commit live before the call began, or that none was recorded.
fn previous_line(before: Option<&DeployRecord>) -> String {
  let said = &DEPLOY_TOOL.lines;

  before.map_or_else(
    || said.no_previous.clone(),
    |previous| fill_marks(&said.previous, &[("commit", &previous.commit), ("subject", &previous.subject)]),
  )
}

/// How a call came to follow a deployment: it started it, the deployment record as the call began beside
/// it, or it attached to one the record already held.
#[derive(Clone, Copy, Debug)]
pub enum Begun<'a> {
  Started(Option<&'a DeployRecord>),
  Attached,
}

/// What came of a deployment the record followed to its end. Live where it went live: the commit's subject
/// and reason from the deployment record where that names its commit, who asked and why where it took its
/// repository back, and the commit live before the call where the call started it. Otherwise an error naming
/// its state, the stage it stopped in and why, with its journal.
pub fn recorded(
  deployment: &Deployment,
  begun: Begun<'_>,
  after: Option<&DeployRecord>,
  journal: &dyn Fn() -> String,
) -> Answer {
  let said = &DEPLOY_TOOL.lines;
  let id = deployment.id.to_string();
  let unit = deployment.unit_name.clone().unwrap_or_else(|| said.no_unit_named.clone());
  let commit = deployment.commit.clone().unwrap_or_default();

  if deployment.state != DeploymentState::Live {
    let word = |value: Option<Value>| value.and_then(|value| value.as_str().map(str::to_owned));
    let state = word(serde_json::to_value(deployment.state).ok()).unwrap_or_default();
    let stopped = word(deployment.stopped_for.and_then(|code| serde_json::to_value(code).ok()))
      .unwrap_or_else(|| said.no_stage.clone());
    let reason = deployment.reason.clone().unwrap_or_else(|| said.no_reason.clone());
    let line = fill_marks(
      &said.ended,
      &[
        ("id", &id),
        ("unit", &unit),
        ("state", &state),
        ("stopped", &stopped),
        ("reason", &reason),
      ],
    );

    return Answer::refusal(format!("{line}\n{}\n{}", said.journal_heading, journal()));
  }

  if let Some(live) = &deployment.contained_in {
    let record = after.filter(|record| record.commit.eq_ignore_ascii_case(live));

    return unchanged(&commit, record, live, &unit, Some(&id));
  }

  let written = after.filter(|record| record.commit.eq_ignore_ascii_case(&commit));
  let mut lines = vec![written.map_or_else(
    || fill_marks(&said.live_bare, &[("commit", &commit)]),
    |record| fill_marks(&said.live, &[("commit", &record.commit), ("subject", &record.subject)]),
  )];

  if let Some(asked) = &deployment.rollback {
    lines.push(fill_marks(&said.taken_back, &[("by", &asked.by), ("why", &asked.why)]));
  }

  if let Begun::Started(before) = begun {
    lines.push(previous_line(before));
  }

  if let Some(record) = written {
    lines.push(fill_marks(&said.message, &[("message", &record.message)]));
  }

  lines.push(fill_marks(&said.unit, &[("unit", &unit)]));
  lines.push(fill_marks(&said.deployment, &[("id", &id)]));
  Answer::text(lines.join("\n"))
}

// The answer of a deployment a hold keeps, where it is followed only that far.
fn held_answer(course: &Course, places: &DeployPlaces) -> Option<Answer> {
  let said = &DEPLOY_TOOL.lines;
  let (first, holds) = match course.deployment() {
    Some(deployment) => {
      let unit = deployment.unit_name.as_deref().unwrap_or(&said.no_unit_named);

      (fill_marks(&said.held, &[("unit", unit)]), deployment.held.clone())
    }
    // One with no record yet waits for its repository's turn, behind the deployment the progress record names.
    None => {
      let unit = course.unit()?;
      let ahead = deploy_progress_at(&places.progress).filter(|ahead| ahead.process_standing())?;
      let ahead_unit = ahead.unit.as_deref().filter(|ahead| *ahead != unit)?;

      (fill_marks(&said.held_behind, &[("unit", unit), ("ahead", ahead_unit)]), ahead.held)
    }
  };

  if holds.is_empty() {
    return None;
  }

  let mut lines = vec![first];

  lines.extend(holds.iter().map(|hold| {
    fill_marks(
      &said.held_on,
      &[("id", &hold.id), ("repository", &hold.repository), ("said", &hold.said)],
    )
  }));
  lines.extend([said.held_goes.clone(), said.held_urgent.clone(), said.held_attach.clone()]);
  Some(Answer::text(lines.join("\n")))
}

// The deployment followed through the record until it has ended, or, where the call does not wait out a hold,
// until a hold keeps it, and answered.
// The unit is asked each turn as well: where it has ended and the record, read once more, holds no ending of
// it, the deployment record is judged instead.
fn follow(
  mut course: Course,
  begun: Begun<'_>,
  commit: &str,
  places: &DeployPlaces,
  through_holds: bool,
  ground: &Ground,
) -> Answer {
  let said = &DEPLOY_TOOL.lines;

  loop {
    course.read();

    let journal = || course.unit().map_or_else(String::new, |unit| journal_tail(ground, unit));

    if let Some(ended) = course.ended() {
      return recorded(ended, begun, read_deploy_record(&places.record).as_ref(), &journal);
    }

    if !through_holds && let Some(held) = held_answer(&course, places) {
      return held;
    }

    let Some(unit) = course.unit().map(str::to_owned) else {
      std::thread::sleep(ground.poll);
      continue;
    };

    match still_active(ground, &unit) {
      Ok(true) => std::thread::sleep(ground.poll),
      Ok(false) => {
        course.read();

        let journal = || journal_tail(ground, &unit);

        if let Some(ended) = course.ended() {
          return recorded(ended, begun, read_deploy_record(&places.record).as_ref(), &journal);
        }

        let before = match begun {
          Begun::Started(before) => before,
          Begun::Attached => None,
        };

        let contains = |live: &str| contains(ground, &places.source, commit, live);

        return outcome(
          commit,
          &unit,
          before,
          read_deploy_record(&places.record).as_ref(),
          &journal,
          &contains,
        );
      }
      Err(why) => return Answer::refusal(fill_marks(&said.unasked, &[("unit", &unit), ("why", &why)])),
    }
  }
}

/// A deployment a call has started or found and follows to its end: its course through the record, whether the
/// call started it with the deployment record as it stood before, its commit, its places and whether the call
/// waits out a hold.
pub struct Followed {
  course: Course,
  started: Option<Option<DeployRecord>>,
  commit: String,
  places: DeployPlaces,
  through_holds: bool,
}

impl Followed {
  /// The deployment followed until it has ended, however long that takes, and what came of it; or, where a hold
  /// keeps it and the call does not wait holds out, what it waits on.
  pub fn answer(self, ground: &Ground) -> Answer {
    let begun = match &self.started {
      Some(before) => Begun::Started(before.as_ref()),
      None => Begun::Attached,
    };

    follow(self.course, begun, &self.commit, &self.places, self.through_holds, ground)
  }
}

/// What a call came to before it follows anything: a deployment to follow, or its answer already.
pub enum Start {
  Follow(Box<Followed>),
  Answered(Answer),
}

impl Start {
  /// The same, waiting out a hold where `waits` says so.
  #[must_use]
  pub fn through_holds(mut self, waits: bool) -> Self {
    if let Self::Follow(followed) = &mut self {
      followed.through_holds |= waits;
    }

    self
  }

  /// What the call answers: the deployment it follows waited out, or the answer it already has.
  pub fn answer(self, ground: &Ground) -> Answer {
    match self {
      Self::Follow(followed) => followed.answer(ground),
      Self::Answered(answer) => answer,
    }
  }
}

// A deployment the call follows, by its course, attached to or started with the record before it.
fn following(
  course: Course,
  started: Option<Option<DeployRecord>>,
  commit: &str,
  places: &DeployPlaces,
) -> Start {
  Start::Follow(Box::new(Followed {
    course,
    started,
    commit: commit.to_owned(),
    places: places.clone(),
    through_holds: false,
  }))
}

// The newest deployment of the repository and commit the record holds, to follow to its end, starting nothing; or
// why there is none to follow.
fn attach(repository: &str, commit: &str, places: &DeployPlaces, ground: &Ground) -> Start {
  let said = &DEPLOY_TOOL.lines;
  let record = ground.record();
  // Taken before the lookups, so none of a queued deployment's events is missed.
  let course = Course::before_start(&record);
  let found = Record::open_file(&record).and_then(|read| {
    newest(&read, |deployment| {
      of_repository(deployment, repository) && of_commit(deployment, commit)
    })
  });

  match found {
    Ok(Some(deployment)) => following(Course::of(&record, deployment), None, commit, places),
    // One still waiting for its turn has no record yet.
    Ok(None) => match standing_unit(repository, commit, places, ground) {
      Some(unit) => following_unit(course, &unit, commit, places),
      None => Start::Answered(Answer::refusal(fill_marks(
        &said.attach_none,
        &[("repository", repository), ("commit", commit)],
      ))),
    },
    Err(why) => Start::Answered(Answer::refusal(fill_marks(
      &said.attach_unread,
      &[("path", &record.to_string_lossy()), ("why", &why)],
    ))),
  }
}

// The repository's newest deployment in the record, where it is still running and is of the commit asked
// for: the one a call follows instead of starting another.
fn under_way(repository: &str, commit: &str, ground: &Ground) -> Option<Deployment> {
  let newest = Record::open_file(&ground.record())
    .and_then(|read| newest(&read, |deployment| of_repository(deployment, repository)))
    .ok()
    .flatten()?;

  (newest.state == DeploymentState::Running && of_commit(&newest, commit)).then_some(newest)
}

// The ticket standing for the deploy root a call taken up again follows: of the commit asked, or else one a later
// commit carrying it was left for; with no commit asked, the one asked last.
fn standing_ticket(
  repository: &str,
  asked: Option<&str>,
  places: &DeployPlaces,
  ground: &Ground,
) -> Option<DeployTicket> {
  let turn = RootTurn::under(&places.deploy_root).lock;
  let root = standing(&turn);
  let tickets: Vec<DeployTicket> = root
    .holders
    .into_iter()
    .chain(root.waiting)
    .filter(|ticket| {
      ticket.unit.is_some()
        && !ticket.rollback
        && ticket.repository.as_deref().is_some_and(|own| same_name(own, repository))
    })
    .collect();
  let Some(asked) = asked else {
    return tickets.into_iter().max_by_key(|ticket| ticket.asked_at);
  };
  let left_carries = |ticket: &&DeployTicket| {
    ticket.unit.as_deref().and_then(|unit| later_left(&turn, unit)).is_some_and(|left| {
      left.starts_with(&asked.to_ascii_lowercase()) || contains(ground, &places.source, asked, &left)
    })
  };

  tickets
    .iter()
    .find(|ticket| ticket.is_of(repository, asked))
    .or_else(|| tickets.iter().find(left_carries))
    .cloned()
}

/// The deployment a call first made at `since` asked for, or any of the repository's where it names no commit,
/// to follow to its end, starting nothing: one still standing for the deploy root, else one the record holds that
/// had not ended by then. None where there is neither; why where the record cannot be read to tell.
pub fn asked_before(
  repository: &str,
  asked: Option<&str>,
  since: i64,
  places: &DeployPlaces,
  ground: &Ground,
) -> Result<Option<Start>, Answer> {
  let record = ground.record();
  // The record's last event is taken before the tickets are read, so none of a standing deployment's is missed.
  let mut course = Course::before_start(&record);
  let ticket = standing_ticket(repository, asked, places, ground);
  let read = Record::open_file(&record);
  let unread = |why: String| {
    Answer::refusal(fill_marks(
      &DEPLOY_TOOL.lines.attach_unread,
      &[("path", &record.to_string_lossy()), ("why", &why)],
    ))
  };

  if let Some(ticket) = ticket
    && let Some(unit) = ticket.unit.as_deref()
  {
    let row = read
      .and_then(|read| newest(&read, |deployment| deployment.unit_name.as_deref() == Some(unit)))
      .ok()
      .flatten();
    let course = match row {
      Some(row) => Course::of(&record, row),
      None => {
        course.run_in(unit);
        course
      }
    };
    let commit = asked.map(str::to_owned).or(ticket.commit).unwrap_or_default();

    return Ok(Some(following(course, None, &commit, places)));
  }

  let read = read.map_err(unread)?;
  let since_then = |deployment: &Deployment| {
    of_repository(deployment, repository)
      && deployment.rollback.is_none()
      && (deployment.state == DeploymentState::Running
        || deployment.ended_at.unwrap_or(deployment.started_at) >= since)
  };
  let found = match asked {
    None => newest(&read, since_then).map_err(unread)?,
    Some(asked) => {
      let same = newest(&read, |deployment| since_then(deployment) && of_commit(deployment, asked));

      match same.map_err(unread)? {
        Some(same) => Some(same),
        None => newest(&read, |deployment| {
          since_then(deployment)
            && deployment
              .commit
              .as_deref()
              .is_some_and(|whole| contains(ground, &places.source, asked, whole))
        })
        .map_err(unread)?,
      }
    }
  };

  Ok(found.map(|deployment| {
    let commit = asked.map(str::to_owned).or_else(|| deployment.commit.clone()).unwrap_or_default();

    following(Course::of(&record, deployment), None, &commit, places)
  }))
}

// What a call taken up again answers where no deployment of its commit is found: that the commit is live already,
// or that it has to be asked again.
fn not_found(repository: &str, commit: &str, places: &DeployPlaces, ground: &Ground) -> Answer {
  let said = &DEPLOY_TOOL.lines;
  let asked = commit.to_ascii_lowercase();
  let live = read_deploy_record(&places.record).filter(|record| {
    record.commit.to_ascii_lowercase().starts_with(&asked)
      || contains(ground, &places.source, commit, &record.commit)
  });

  match live {
    Some(record) => unchanged(commit, Some(&record), &record.commit, &said.no_unit_named, None),
    None => {
      Answer::refusal(fill_marks(&said.taken_up_none, &[("repository", repository), ("commit", commit)]))
    }
  }
}

/// A call of `testbed/deploy` the host takes up again after its restart, first made at `since`: it starts nothing
/// and answers what came of the deployment it asked for.
pub fn deploy_taken_up(arguments: &Arguments, since: i64, ground: &Ground) -> Answer {
  let (repo, places) = match deployed_from(&arguments.repository, ground) {
    Ok(found) => found,
    Err(answer) => return answer,
  };
  let repository = repo.name();
  let commit = arguments.commit.trim();

  match asked_before(&repository, Some(commit), since, &places, ground) {
    Ok(Some(start)) => start
      .through_holds(arguments.attach.unwrap_or(false) || arguments.urgent.is_some())
      .answer(ground),
    Ok(None) => not_found(&repository, commit, &places, ground),
    Err(answer) => answer,
  }
}

// The deploy verb asked to raise the deployment in the unit to first, or to make it urgent; what the call
// answers where it refuses or cannot be run.
fn ask_of_unit(word: &str, unit: &str, why: &str, root: &Path, ground: &Ground) -> Result<(), Answer> {
  let said = &DEPLOY_TOOL.lines;
  let mut verb = ground.command(&ground.testbed);

  verb
    .args(["deploy".to_owned(), word.to_owned(), unit.to_owned(), format!("--why={why}")])
    .args(ground.asker.as_deref().map(|asker| format!("--by={asker}")))
    .current_dir(root);

  let ran = verb.output().map_err(|why| {
    Answer::refusal(fill_marks(
      &said.not_started,
      &[("binary", &ground.testbed.to_string_lossy()), ("why", &why.to_string())],
    ))
  })?;

  if ran.status.success() {
    return Ok(());
  }

  let said_there =
    what_it_said(&String::from_utf8_lossy(&ran.stdout), &String::from_utf8_lossy(&ran.stderr));
  let refused = if word == "urgent" { &said.not_urgent } else { &said.not_raised };

  Err(Answer::refusal(fill_marks(refused, &[("unit", unit), ("said", &said_there)])))
}

// The deployment in the unit followed from the record's last event on.
fn following_unit(mut course: Course, unit: &str, commit: &str, places: &DeployPlaces) -> Start {
  course.run_in(unit);
  following(course, None, commit, places)
}

// The unit of the deployment of the repository and commit that stands already: the one under way the record
// holds, else one waiting for its deploy root's turn or in the line.
fn standing_unit(repository: &str, commit: &str, places: &DeployPlaces, ground: &Ground) -> Option<String> {
  under_way(repository, commit, ground).and_then(|running| running.unit_name).or_else(|| {
    let line = DeployLine::under(&ground.data_root()).lock;
    let turn = RootTurn::under(&places.deploy_root).lock;

    waiting_ticket(&[&line, &turn], repository, commit).and_then(|waiting| waiting.unit)
  })
}

// The deployment standing for the commit made to wait on no hold, raised to first as well where asked so and it
// waits unmarked, and followed to its end.
fn released(
  unit: &str,
  why: &str,
  first: Option<&str>,
  repo: &Repository,
  commit: &str,
  places: &DeployPlaces,
  ground: &Ground,
) -> Start {
  // The record's last event is taken before the verb runs, so none of the deployment's is missed.
  let course = match under_way(&repo.name(), commit, ground) {
    Some(running) => Course::of(&ground.record(), running),
    None => Course::before_start(&ground.record()),
  };
  let line = DeployLine::under(&ground.data_root()).lock;
  let turn = RootTurn::under(&places.deploy_root).lock;
  let unmarked =
    waiting_ticket(&[&line, &turn], &repo.name(), commit).is_some_and(|waiting| waiting.first.is_none());

  if let Some(first) = first
    && unmarked
    && let Err(answer) = ask_of_unit("first", unit, first, &repo.root, ground)
  {
    return Start::Answered(answer);
  }

  if urgent_left(&line, unit).is_none()
    && let Err(answer) = ask_of_unit("urgent", unit, why, &repo.root, ground)
  {
    return Start::Answered(answer);
  }

  following_unit(course, unit, commit, places).through_holds(true)
}

/// One call: the commit put live from the checkout the registry names for the repository, and what came of
/// it.
pub fn deploy(arguments: &Arguments, ground: &Ground) -> Answer {
  start(arguments, ground).answer(ground)
}

/// The checkout the registry names for the repository and the places its declaration deploys into, or the
/// refusal saying why there are none.
pub fn deployed_from(repository: &str, ground: &Ground) -> Result<(Repository, DeployPlaces), Answer> {
  let registry = registry_path(&ground.data_root(), &ground.env).map_err(Answer::refusal)?;
  let repo = find_checkout(repository, &registry, &ground.env).map_err(Answer::refusal)?;
  let places = DeployPlaces::of(&repo, &ground.env).map_err(|why| {
    Answer::refusal(fill_marks(
      &DEPLOY_TOOL.lines.no_deploy,
      &[("repository", &repo.name()), ("root", &repo.root.to_string_lossy()), ("why", &why)],
    ))
  })?;

  Ok((repo, places))
}

/// The deployment a call asks for started, or the one standing for it found, to follow to its end; or what
/// the call answers instead: a refusal, a dry run, or what the verb said where it named no unit.
pub fn start(arguments: &Arguments, ground: &Ground) -> Start {
  let (repo, places) = match deployed_from(&arguments.repository, ground) {
    Ok(found) => found,
    Err(answer) => return Start::Answered(answer),
  };
  let commit = arguments.commit.trim();
  let dry_run = arguments.dry_run.unwrap_or(false);
  let first = arguments.first.as_deref().map(str::trim);
  let urgent = arguments.urgent.as_deref().map(str::trim);

  // Before anything that only follows: an urgent call on a held deployment lets it go.
  if !dry_run
    && let Some(why) = urgent
    && let Some(unit) = standing_unit(&repo.name(), commit, &places, ground)
  {
    return released(&unit, why, first, &repo, commit, &places, ground);
  }

  if arguments.attach.unwrap_or(false) {
    return attach(&repo.name(), commit, &places, ground).through_holds(true);
  }

  if !dry_run && let Some(running) = under_way(&repo.name(), commit, ground) {
    return following(Course::of(&ground.record(), running), None, commit, &places);
  }

  // A deployment of the commit already waiting, for its deploy root's turn or in the line, is raised and
  // followed rather than asked again behind itself.
  if !dry_run && let Some(why) = first {
    let line = DeployLine::under(&ground.data_root()).lock;
    let turn = RootTurn::under(&places.deploy_root).lock;

    if let Some(waiting) = waiting_ticket(&[&line, &turn], &repo.name(), commit)
      && let Some(unit) = &waiting.unit
    {
      // The record's last event is taken before the raise, so none of the deployment's is missed.
      let course = Course::before_start(&ground.record());

      // One marked first already only needs following.
      if waiting.first.is_none()
        && let Err(answer) = ask_of_unit("first", unit, why, &repo.root, ground)
      {
        return Start::Answered(answer);
      }

      return following_unit(course, unit, commit, &places);
    }
  }

  let mut verb = ground.command(&ground.testbed);

  verb
    .args([
      "deploy".to_owned(),
      format!("--commit={commit}"),
      format!("--message={}", arguments.why.trim()),
    ])
    .args(dry_run.then_some("--dry-run"))
    .args(first.map(|why| format!("--first={why}")))
    .args(urgent.map(|why| format!("--urgent={why}")))
    .args(first.or(urgent).and(ground.asker.as_deref()).map(|asker| format!("--by={asker}")))
    .current_dir(&repo.root);

  started(verb, dry_run, commit, &places, ground).through_holds(urgent.is_some())
}

/// A deployment the deploy verb was asked to start, followed from the record's last event before it ran, the
/// deployment record as it stood then beside it; or what the call answers instead: the verb's refusal, its
/// failure, a dry run's words, or what it said where it named no unit.
pub fn started(
  mut verb: Command,
  dry_run: bool,
  commit: &str,
  places: &DeployPlaces,
  ground: &Ground,
) -> Start {
  let said = &DEPLOY_TOOL.lines;
  let before = read_deploy_record(&places.record);
  // The record's last event is taken before the verb runs, so none of its deployment's is missed; a dry run
  // starts no deployment, and leaves the record alone.
  let course = (!dry_run).then(|| Course::before_start(&ground.record()));
  let ran = match verb.output() {
    Ok(ran) => ran,
    Err(why) => {
      return Start::Answered(Answer::refusal(fill_marks(
        &said.not_started,
        &[("binary", &ground.testbed.to_string_lossy()), ("why", &why.to_string())],
      )));
    }
  };
  let out = String::from_utf8_lossy(&ran.stdout).into_owned();
  let err = String::from_utf8_lossy(&ran.stderr).into_owned();
  let code = ran.status.code();

  if code == Some(i32::from(REFUSED_EXIT_CODE)) {
    return Start::Answered(Answer::refusal(fill_marks(
      &said.refused,
      &[("said", &what_it_said(&out, &err))],
    )));
  }

  if code != Some(0) {
    let code = code.map_or_else(|| said.no_code.clone(), |code| code.to_string());

    return Start::Answered(Answer::refusal(fill_marks(
      &said.failed,
      &[("code", &code), ("said", &what_it_said(&out, &err))],
    )));
  }

  let Some(mut course) = course else {
    return Start::Answered(Answer::text(capped(&out)));
  };
  let Some(unit) = unit_of(&out) else {
    return Start::Answered(Answer::refusal(fill_marks(
      &said.no_unit,
      &[("said", &what_it_said(&out, &err))],
    )));
  };

  course.run_in(&unit);
  following(course, Some(before), commit, places)
}
