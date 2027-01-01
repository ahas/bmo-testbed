//! The members the HTTP service answers (docs/boundary.md, 「Members」), each with one shape wherever it is
//! answered: alone, in a page, inside an event.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use strum::{EnumString, IntoStaticStr, VariantArray};

/// A page of a list: the items, and whether anything stands past the last of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "{T}Page")]
pub struct Page<T> {
  pub items: Vec<T>,
  pub more: bool,
}

/// Whether the service can answer, and its version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Health {
  pub ready: bool,
  /// Why it is not ready; null when it is.
  pub reason: Option<String>,
  pub version: String,
}

/// The kinds of event the stream carries, each a resource and its change.
#[derive(
  Debug,
  Clone,
  Copy,
  PartialEq,
  Eq,
  Hash,
  Serialize,
  Deserialize,
  JsonSchema,
  VariantArray,
  IntoStaticStr,
  EnumString,
)]
pub enum EventKind {
  #[serde(rename = "queue.changed")]
  #[strum(serialize = "queue.changed")]
  QueueChanged,
  #[serde(rename = "test-run.created")]
  #[strum(serialize = "test-run.created")]
  TestRunCreated,
  #[serde(rename = "test-run.ended")]
  #[strum(serialize = "test-run.ended")]
  TestRunEnded,
  #[serde(rename = "deployment.created")]
  #[strum(serialize = "deployment.created")]
  DeploymentCreated,
  #[serde(rename = "deployment.changed")]
  #[strum(serialize = "deployment.changed")]
  DeploymentChanged,
  #[serde(rename = "restart.created")]
  #[strum(serialize = "restart.created")]
  RestartCreated,
}

impl EventKind {
  /// The kind as the stream names it.
  pub fn name(self) -> &'static str {
    self.into()
  }
}

/// One event of the stream: its number, its kind, when, and the member as a `GET` answered it then.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
  pub id: i64,
  pub kind: EventKind,
  /// Epoch milliseconds.
  pub at: i64,
  #[schemars(with = "serde_json::Map<String, Value>")]
  pub data: Value,
}

/// The two lanes, by their own names.
#[derive(
  Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, VariantArray, IntoStaticStr,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum LaneName {
  Wide,
  Narrow,
}

/// One lane's line: who holds its seats and who waits behind, in the order they will be served.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
  pub name: LaneName,
  /// The lane's whole width in threads, which a holder of every seat runs on; a holder of one seat runs on
  /// its share.
  pub width: i64,
  /// Each seat's holder, one for each seat held, in the seats' order, the lane's deployment's seat last.
  #[serde(default)]
  pub holders: Vec<QueueEntry>,
  /// The first of `holders`, or null where no seat is held.
  pub holder: Option<QueueEntry>,
  pub waiting: Vec<QueueEntry>,
  /// The runs of this lane this machine placed on another and has not seen end, in the order they were placed;
  /// each names its `machine`, and its `heldAt` is null while it waits there.
  #[serde(default)]
  pub placed: Vec<QueueEntry>,
}

/// Why a waiter of a lane waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum WaitingFor {
  /// Every seat is held.
  Full,
  /// Others go first.
  Behind,
  /// The memory free does not hold it.
  Memory {
    needed_bytes: u64,
    available_bytes: u64,
    /// What the running commands may still take.
    remaining_bytes: u64,
  },
  /// The machine is thrashing.
  Thrashing { percent: u64 },
}

/// What keeps a run on a machine the placement order leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum StaysHere {
  /// It names an absolute path outside its checkout, or its shell line does not read.
  AbsolutePath,
  /// It needs a file or a variable of this machine.
  LocalNeed,
  /// It was started in a folder git ignores.
  IgnoredFolder,
  /// Its result files must stand here.
  ResultFiles,
  TestConsole,
  /// A deployment's build step.
  DeployStep,
  /// The testbed's own quick checks and a whole run's setup commands.
  OwnSteps,
  /// Its caller keeps it here.
  Caller,
  /// No other place takes it and the last resort is this machine.
  NoPlace,
}

/// A place off this machine a waiting run could not go to, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlaceWaiting {
  pub place: String,
  pub refusal: PlaceRefusal,
}

/// Why a place off this machine took no run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PlaceRefusal {
  Full,
  Loaded,
  Unreached,
  DiskLow,
  Lacking {
    programs: Vec<String>,
  },
  /// No run is sent there before this moment, epoch milliseconds.
  Resting {
    until_ms: i64,
  },
  Unsendable {
    why: String,
  },
}

/// Who stands in a lane's line, or holds its turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QueueEntry {
  /// The caller's opaque scope, which the testbed never reads.
  pub scope: Option<String>,
  /// The checkout it was started in.
  pub checkout: String,
  /// The command, as one line.
  pub command: String,
  pub pid: i64,
  /// When it asked for the turn, epoch milliseconds.
  pub asked_at: i64,
  /// When the turn came; null while it waits.
  pub held_at: Option<i64>,
  /// The label of the machine a placed run runs on; null for an entry of this machine's own seats and line.
  #[serde(default)]
  pub machine: Option<String>,
  /// Always false: a waiter waits its turn out, and no place is kept for one that left.
  pub kept: bool,
  /// Standing at the front.
  pub front: bool,
  /// Standing next after the front.
  pub next: bool,
  /// Why it waits; null for a holder, a placed run and a waiter that has not looked yet.
  #[serde(default)]
  pub waiting_for: Option<WaitingFor>,
  /// Why each place off this machine took no run, for one waiting for a place there.
  #[serde(default)]
  pub places: Vec<PlaceWaiting>,
  /// Why it runs here, under a placement order leaving this machine out; null otherwise.
  #[serde(default)]
  pub stays_here: Option<StaysHere>,
}

/// What a test run is a run of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, VariantArray)]
#[serde(rename_all = "kebab-case")]
pub enum TestRunKind {
  /// A run of the `suite` verb.
  Suite,
  /// One heavy command of the `run` verb.
  Command,
  /// One repository's part of a change check over several checkouts.
  Check,
}

/// Where a test run stands in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, VariantArray)]
#[serde(rename_all = "kebab-case")]
pub enum TestRunState {
  Running,
  Passed,
  Failed,
  NotRun,
  /// Its process went without ending it, read before the record matched it to the machine.
  Gone,
  /// Its process went while the machine stood, which ended the run where its own process could not.
  Killed,
  /// The machine restarted while the run stood, so nothing says how its process ended.
  Lost,
}

/// One repository outside a checkout that its build or its tests read, as a check saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OutsideRepository {
  /// The name its declaration gives, else its folder's.
  pub repository: String,
  /// The commit its `HEAD` stood on.
  pub commit: String,
  /// A digest of the changes and untracked files it held, none where it held neither.
  pub open: Option<String>,
}

/// One checkout a change check over several checkouts saw, as its own check was read: the repository its
/// declaration names, the commit its `HEAD` stood on, and the commit its change was read since. A pass is
/// remembered by these and never by a path, which differs between the checkouts of one repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SeenCheckout {
  pub repository: String,
  pub head: String,
  pub since: String,
  /// The browser test files its check owed and left out; none for a run written before the record held them.
  pub left: Option<Vec<String>>,
  /// The trees outside the checkout its build read by a path, each as its commit, followed by `+` and a digest
  /// where it held changes or untracked files; none where they could not be told, or where the checkout held
  /// untracked files, so that no later check stands on the run.
  pub trees: Option<Vec<String>>,
  /// The repositories of those trees and of the declared sibling trees, one each, by which a later check tells
  /// what moved in them; none for a run written before the record held them, or where one could not be told.
  pub outside: Option<Vec<OutsideRepository>>,
  /// What each language's toolchain said in the checkout, a line each; none for a run written before the record
  /// held it, which no later check stands on.
  pub toolchains: Option<String>,
}

/// One test run and its counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestRun {
  pub id: i64,
  pub kind: TestRunKind,
  pub checkout: String,
  pub repository_name: Option<String>,
  /// The checkout's `HEAD` as the run began; none where git could not tell.
  pub commit: Option<String>,
  /// Whether it was a suite run of every unit, with no range, no word naming a path and no word for the
  /// runner; none for a run written before the record held it.
  pub whole: Option<bool>,
  /// Whether the checkout's tracked files stood unchanged against its `HEAD` as the run began; none where
  /// git could not tell, or for a run written before the record held it.
  pub clean: Option<bool>,
  /// Every checkout a change check over several checkouts saw, in the order it was given, each by its
  /// repository's name and the commits it stood on; none for a run of anything else, and for a check written
  /// before the record held it.
  pub set: Option<Vec<SeenCheckout>>,
  /// The words run, as one line.
  pub command: String,
  pub scope: Option<String>,
  /// The unit it runs in, where it runs in one.
  pub unit_name: Option<String>,
  pub pid: i64,
  pub state: TestRunState,
  pub passed_count: i64,
  pub failed_count: i64,
  pub skipped_count: i64,
  pub log_path: String,
  pub started_at: i64,
  pub ended_at: Option<i64>,
  /// The steps of a change check in the order they began; empty for any other run.
  #[serde(default)]
  pub steps: Vec<TestStep>,
  /// The tests that ran long, the longest first.
  #[serde(default)]
  pub long_tests: Vec<LongTest>,
}

/// One step of a change check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestStep {
  pub name: String,
  pub state: StepState,
  pub exit_code: Option<i64>,
  pub waited_ms: Option<i64>,
  pub spent_ms: Option<i64>,
  pub started_at: Option<i64>,
  pub ended_at: Option<i64>,
}

/// One test that ran long.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LongTest {
  pub name: String,
  /// What it took, or for one still running how long it has run.
  pub seconds: i64,
  /// When a test still running began, epoch milliseconds; null once it ended.
  pub running_since: Option<i64>,
}

/// The stages a deployment passes, in the order it passes them; a rollback is never planned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, VariantArray)]
#[serde(rename_all = "kebab-case")]
pub enum StageName {
  Check,
  Backup,
  Tree,
  Build,
  Before,
  Restart,
  StayUp,
  After,
  Rollback,
}

/// The parts of the backup stage written as steps of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, VariantArray)]
#[serde(rename_all = "kebab-case")]
pub enum StepPart {
  Snapshot,
  Pack,
  Check,
}

/// Where a deployment stands in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, VariantArray)]
#[serde(rename_all = "kebab-case")]
pub enum DeploymentState {
  Running,
  Live,
  RolledBack,
  Failed,
  Stopped,
  /// Its process went without ending it, read before the record matched it to the machine.
  Gone,
  /// Its process went while the machine stood, which ended the deployment where its own process could not.
  Killed,
  /// The machine restarted while the deployment stood, so nothing says how its process ended.
  Lost,
}

/// Why a deployment did not go live: the stage it stopped in, or a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, VariantArray)]
#[serde(rename_all = "kebab-case")]
pub enum StopCode {
  Check,
  Backup,
  Tree,
  Build,
  Before,
  Restart,
  StayUp,
  Refused,
}

/// One stage a deployment reached, with when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentStage {
  pub stage: StageName,
  pub started_at: i64,
}

/// Where a deployment step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, VariantArray)]
#[serde(rename_all = "kebab-case")]
pub enum StepState {
  Ahead,
  Running,
  Ended,
}

/// One heavy step of a deployment: a check, the suite, a build, a part of the backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentStep {
  /// Its declared English id.
  pub name: String,
  pub stage: Option<StageName>,
  pub part: Option<StepPart>,
  pub state: StepState,
  pub exit_code: Option<i64>,
  pub waited_ms: Option<i64>,
  pub spent_ms: Option<i64>,
  pub started_at: Option<i64>,
  pub ended_at: Option<i64>,
}

/// One deployment: its stages, its steps and why it stopped where it did not go live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Deployment {
  pub id: i64,
  pub repository_name: Option<String>,
  /// The deployment's unit, whose journal is its log.
  pub unit_name: Option<String>,
  pub pid: i64,
  pub commit: Option<String>,
  pub state: DeploymentState,
  /// The stages it means to pass, in order.
  pub plan: Vec<StageName>,
  pub stages: Vec<DeploymentStage>,
  pub steps: Vec<DeploymentStep>,
  pub rolled_back: bool,
  /// Who asked and why, where the deployment took its repository back to a release that still stood; none for
  /// every other deployment.
  #[serde(default)]
  pub rollback: Option<DeploymentRollback>,
  /// Who made the deployment urgent and why, so it waits on no hold; none for every other deployment.
  #[serde(default)]
  pub urgent: Option<DeploymentUrgent>,
  /// The holds the deployment waits on now; empty where it waits on none.
  #[serde(default)]
  pub held: Vec<DeploymentHold>,
  /// The live commit, which already contains the deployment's own, where it laid nothing down; none for every
  /// other deployment.
  #[serde(default)]
  pub contained_in: Option<String>,
  pub stopped_for: Option<StopCode>,
  /// The sentence beside its outcome.
  pub reason: Option<String>,
  pub started_at: i64,
  pub ended_at: Option<i64>,
}

/// Who made a deployment urgent, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeploymentUrgent {
  pub by: String,
  pub why: String,
}

/// One hold a deployment waits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeploymentHold {
  /// The hold's declared id.
  pub id: String,
  /// The repository declaring it.
  pub repository: String,
  /// What its command said, or why it could not tell.
  pub said: String,
  /// Since when the deployment has waited on it, epoch milliseconds.
  pub since: i64,
}

/// Who asked a deployment that took a repository back, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeploymentRollback {
  pub by: String,
  pub why: String,
}

/// One line a deployment said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LogLine {
  pub id: i64,
  /// Epoch milliseconds.
  pub at: i64,
  pub text: String,
}

/// Why a deployment stopped a unit, for the unit to read as it starts again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Restart {
  pub id: i64,
  pub unit_name: String,
  pub deployment_id: i64,
  pub reason: String,
  /// Epoch milliseconds.
  pub at: i64,
}

/// What a run, a check or a suite came to, as its verb prints it with `--json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CommandRun {
  pub exit_code: i64,
  pub log_path: String,
  pub waited_ms: i64,
  pub spent_ms: i64,
  /// The test run it wrote; null for a check, and for a run placed elsewhere.
  pub test_run_id: Option<i64>,
  /// What each part of the run took, where the verb times its parts: a suite's units and its build before them,
  /// a static check's steps.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub parts: Vec<PartTime>,
}

/// What one named part of a run took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PartTime {
  pub name: String,
  pub millis: i64,
  /// The tests of the part that ran long, the longest first; left out where none was heard.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub long_tests: Vec<LongTest>,
}
