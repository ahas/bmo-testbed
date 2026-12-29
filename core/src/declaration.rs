//! A repository's declaration (docs/declaration.md): the one `testbed.toml` at its checkout's root, read
//! against the schema into what every verb run in that checkout asks of it. A key the schema does not
//! name, a major of another testbed's and keys that break what they ask of each other are refused as the
//! file is read; with no file, or outside any checkout, every default stands.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::languages::{LANGUAGES, Language};
use crate::policy::declaration::DECLARATION;
use crate::policy::fill_marks;
use crate::silence::Silence;
use crate::turn::{Env, Lane};
use crate::verb::home_of;

/// The major of the declaration's schema this build reads, the one a declaration names; the set's version
/// moves it not at all.
pub fn own_major() -> u64 {
  DECLARATION.schema_major
}

/// A declaration the testbed refuses, in the words its verb answers with before ending with
/// [`crate::verb::REFUSED_EXIT_CODE`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.write_str(&self.0)
  }
}

impl std::error::Error for Refusal {}

// A table whose keys all have defaults, as it reads when the declaration leaves it out.
fn empty<T: DeserializeOwned>() -> T {
  toml::from_str("")
    .unwrap_or_else(|error| panic!("an empty table of the declaration does not read: {error}"))
}

// Whether a program's name is none the `PATH` could find.
fn unnamed(name: &&String) -> bool {
  name.is_empty() || name.contains(|one: char| one == '/' || one.is_whitespace())
}

fn yes() -> bool {
  true
}

/// The whole declaration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
  /// The major of the testbed it is written for.
  pub testbed: u64,
  /// The repository's name, when it is not the root directory's.
  pub name: Option<String>,
  /// The repositories this one builds on, by the names their declarations give them.
  #[serde(default)]
  pub upstreams: Vec<String>,
  #[serde(default)]
  pub test: Test,
  #[serde(default)]
  pub projects: Projects,
  #[serde(default)]
  pub tools: Tools,
  #[serde(default)]
  pub check: Check,
  #[serde(default)]
  pub build: Build,
  #[serde(default)]
  pub deploy: Deploy,
  /// `[console]`: the browser console the `test console` verb brings up around the files it runs; none
  /// has none, and the verb is refused.
  pub console: Option<Console>,
  #[serde(default)]
  pub runner: Runner,
  #[serde(default)]
  pub events: Events,
  /// `[artifact]`: what the release runs on, where the repository ships as an artifact (docs/artifacts.md).
  #[serde(default)]
  pub artifact: Option<Artifact>,
}

/// `[artifact]`: the paths of a release an artifact keeps beside the ones every artifact keeps, those it leaves
/// out under them, and the runtimes packed with it (docs/artifacts.md, 「The declaration」).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
  #[serde(default)]
  pub keep: Vec<String>,
  #[serde(default)]
  pub drop: Vec<String>,
  #[serde(default)]
  pub runtimes: Vec<String>,
}

impl Default for Declaration {
  /// What a repository with no declaration has: every default, at this testbed's own major.
  fn default() -> Self {
    Self {
      testbed: own_major(),
      name: None,
      upstreams: Vec::new(),
      test: Test::default(),
      projects: Projects::default(),
      tools: Tools::default(),
      check: Check::default(),
      build: Build::default(),
      deploy: Deploy::default(),
      console: None,
      runner: Runner::default(),
      events: Events::default(),
      artifact: None,
    }
  }
}

/// `[test]`: how the suite runs.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Test {
  /// The languages' names, each one a member of the language type.
  #[serde(default)]
  pub languages: Vec<String>,
  /// The test files of the file languages; none leaves each runner to its own naming.
  pub files: Option<Vec<String>>,
  #[serde(default)]
  pub browser: Vec<String>,
  /// Read and given no effect: nothing the testbed runs has a span it must end within.
  #[serde(default)]
  pub guard_seconds: Option<u64>,
  /// Read and given no effect: nothing the testbed runs has a span it must end within.
  #[serde(default)]
  pub file_guard_seconds: Option<u64>,
  /// How long one test may run before it fails; none leaves the declaration policy's limit.
  #[serde(default)]
  pub test_timeout_seconds: Option<u64>,
  /// How long a command run for the repository may write nothing before it is ended as hung; none leaves the
  /// lane policy's limit.
  #[serde(default)]
  pub silence_seconds: Option<u64>,
  #[serde(default = "Test::memory_gb")]
  pub memory_gb: u64,
  #[serde(default)]
  pub setup: Vec<String>,
  /// The trees outside the repository its tests read by a path no manifest names, each a path from the
  /// repository's root; a bench on a placed machine lays each beside it.
  #[serde(default)]
  pub sibling_trees: Vec<PathBuf>,
  /// The programs, by the names the PATH finds them by, its tests run that no setup line names.
  #[serde(default)]
  pub programs: Vec<String>,
  /// The programs no distribution package gives, each set taken from a release archive on a runner.
  #[serde(default)]
  pub tool: Vec<Tool>,
  /// The Rust targets its tests build for beside the machine's own.
  #[serde(default)]
  pub rust_targets: Vec<String>,
  /// The distribution packages its tests need that no program of theirs names, such as a library to build against.
  #[serde(default)]
  pub packages: Vec<String>,
  /// The test database, where the repository's tests use PostgreSQL.
  pub database: Option<Database>,
  /// The test files that read paths beyond their imports, each set with the paths it reads.
  #[serde(default)]
  pub reads: Vec<TestReads>,
}

impl Test {
  fn memory_gb() -> u64 {
    DECLARATION.defaults.test.memory_gb
  }

  /// The silence every watch over a command run for the repository keeps to: the declared limit, the lane
  /// policy's where none is declared.
  pub fn silence(&self) -> Silence {
    let policy = Silence::default();

    Silence {
      limit: self.silence_seconds.map_or(policy.limit, Duration::from_secs),
      ..policy
    }
  }

  /// The seconds one test may run before it fails (docs/suite.md, 「How long a unit and a test may run」): the
  /// declared limit, the declaration policy's where none is declared.
  pub fn per_test_seconds(&self) -> u64 {
    self.test_timeout_seconds.unwrap_or(DECLARATION.defaults.test.test_timeout_seconds)
  }

  /// The per-test seconds of the repository a command runs for in `dir`; the declaration policy's where the
  /// declaration does not read, since the verb reading it refuses the run on its own.
  pub fn per_test_seconds_at(dir: &Path) -> u64 {
    Repository::read(dir)
      .map_or_else(|_| Self::default().per_test_seconds(), |repo| repo.declaration.test.per_test_seconds())
  }

  /// The members the declared languages name, in the declaration's order.
  pub fn languages(&self) -> Vec<&'static dyn Language> {
    self
      .languages
      .iter()
      .filter_map(|name| LANGUAGES.into_iter().find(|language| language.name() == name))
      .collect()
  }
}

impl Default for Test {
  fn default() -> Self {
    empty()
  }
}

/// `[[test.tool]]`: a release archive holding programs no distribution package gives.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tool {
  pub url: String,
  /// The archive's SHA-256, which pins its version and is checked before it is unpacked.
  pub sha256: String,
  /// Each program's name, and its path in the archive.
  pub programs: BTreeMap<String, String>,
}

/// `[test.database]`: the test database.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Database {
  #[serde(default)]
  pub migrations: Vec<String>,
  pub migrate: Option<String>,
  #[serde(default = "Database::max_files")]
  pub max_files: u64,
  /// The migration files an older release reads all the same, as globs from the repository's root, which going
  /// back past them does not refuse (docs/deploy.md, 「Going back: `deploy rollback`」).
  #[serde(default)]
  pub rollback_safe: Vec<String>,
}

impl Database {
  fn max_files() -> u64 {
    DECLARATION.defaults.database.max_files
  }
}

/// `[[test.reads]]`: test files reading paths no import of theirs names, which a change to one of those paths
/// runs in the change check.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TestReads {
  /// The test files, as globs from the repository's root.
  pub files: Vec<String>,
  /// The paths they read, as globs from the repository's root.
  pub paths: Vec<String>,
}

/// `[projects]`: projects of their own.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Projects {
  #[serde(default = "yes")]
  pub discover: bool,
  #[serde(default)]
  pub paths: Vec<PathBuf>,
  #[serde(default = "Projects::check_script")]
  pub check_script: String,
}

impl Projects {
  fn check_script() -> String {
    DECLARATION.defaults.projects.check_script.clone()
  }
}

impl Default for Projects {
  fn default() -> Self {
    empty()
  }
}

/// `[tools]`: tools checked by their manifest.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tools {
  pub dir: Option<PathBuf>,
  #[serde(default = "Tools::manifest")]
  pub manifest: String,
  #[serde(default = "Tools::check_key")]
  pub check_key: String,
}

impl Tools {
  fn manifest() -> String {
    DECLARATION.defaults.tools.manifest.clone()
  }

  fn check_key() -> String {
    DECLARATION.defaults.tools.check_key.clone()
  }
}

impl Default for Tools {
  fn default() -> Self {
    empty()
  }
}

/// A quick check a declaration can name; `korean` names the language check as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuickCheck {
  Wording,
  Dashes,
  #[serde(alias = "korean")]
  Language,
  Layout,
  Dependencies,
  CargoProfile,
  SharedVersions,
  PersonalData,
  Rules,
  Names,
  Plugged,
  /// Refuses nothing: it turns on the notice of the lines a change adds.
  Tailored,
}

impl QuickCheck {
  /// The `[check]` key naming the input the check cannot run without, and what the declaration names
  /// there; none for a check that reads only what every repository has.
  pub fn input(self, check: &Check) -> Option<(&'static str, Option<&Path>)> {
    match self {
      Self::Wording => Some(("wording_document", check.wording_document.as_deref())),
      Self::Language => Some(("language_ledger", check.language_ledger.as_deref())),
      Self::Dashes
      | Self::Layout
      | Self::Dependencies
      | Self::CargoProfile
      | Self::SharedVersions
      | Self::PersonalData
      | Self::Rules
      | Self::Names
      | Self::Plugged
      | Self::Tailored => None,
    }
  }

  /// The check's name, as a declaration writes it.
  pub fn name(self) -> &'static str {
    match self {
      Self::Wording => "wording",
      Self::Dashes => "dashes",
      Self::Language => "language",
      Self::Layout => "layout",
      Self::Dependencies => "dependencies",
      Self::CargoProfile => "cargo-profile",
      Self::SharedVersions => "shared-versions",
      Self::PersonalData => "personal-data",
      Self::Rules => "rules",
      Self::Names => "names",
      Self::Plugged => "plugged",
      Self::Tailored => "tailored",
    }
  }
}

/// `[check]`: the static check and the quick checks.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
  #[serde(default)]
  pub quick: Vec<QuickCheck>,
  pub wording_document: Option<PathBuf>,
  /// The files `wording` holds to the document; none is every file.
  pub wording_files: Option<Vec<String>>,
  #[serde(default)]
  pub people_text: Vec<String>,
  /// The ledger of lines holding letters that are not English, which `korean_ledger` names as well; a
  /// declaration naming both is refused.
  #[serde(alias = "korean_ledger")]
  pub language_ledger: Option<PathBuf>,
  #[serde(default)]
  pub base_libraries: Vec<String>,
  /// The beginnings of the package names `dependencies` guards: one under them is a base library or the
  /// repository's own.
  #[serde(default)]
  pub guarded_packages: Vec<String>,
  /// What `personal-data` lets stand in this repository: a finding whose matched text holds one of these
  /// is none.
  #[serde(default)]
  pub personal_data_allowed: Vec<String>,
  /// `[check.plugged]`, what the `plugged` check sets aside.
  #[serde(default)]
  pub plugged: Plugged,
  /// The same upstream repositories as the top level, for a declaration that keeps its dependency words
  /// together; a declaration naming both adds them.
  #[serde(default)]
  pub upstreams: Vec<String>,
  /// What the `shared-versions` check reads: where the shared versions stand and this repository's
  /// exceptions to them.
  pub shared_versions: Option<SharedVersions>,
  #[serde(default = "Check::main")]
  pub main: String,
  /// The Rust toolchain, as rustup names it, the Cargo workspace's formatting runs on; none runs it on the
  /// account's default one.
  pub format_toolchain: Option<String>,
  /// `[[check.step]]`, in order.
  #[serde(rename = "step", default)]
  pub steps: Vec<CheckStep>,
  /// `[[check.rule]]`, what the `rules` check holds the tree to.
  #[serde(rename = "rule", default)]
  pub rules: Vec<CheckRule>,
}

impl Check {
  fn main() -> String {
    DECLARATION.defaults.check.main.clone()
  }
}

impl Default for Check {
  fn default() -> Self {
    empty()
  }
}

/// `[check.plugged]`: what the `plugged` check sets aside in this repository.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plugged {
  /// Texts taken out of a file before a name is looked for in it.
  #[serde(default)]
  pub allow: Vec<Allowance>,
  /// The files and folders the check leaves unread, from the repository's root.
  #[serde(default)]
  pub except: Vec<PathBuf>,
}

/// One text `plugged` lets stand, and why.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allowance {
  pub text: String,
  pub why: String,
}

/// `[[check.rule]]`: one code rule read off the files alone.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRule {
  pub id: String,
  /// The globs of the files the rule reads, from the repository's root.
  pub files: Vec<String>,
  /// The globs of the files among them the rule leaves alone.
  #[serde(default)]
  pub except: Vec<String>,
  /// The regular expression no line of the files may match; none refuses the files themselves.
  pub line: Option<String>,
  /// How a fault is mended.
  pub why: String,
}

/// `[check.shared_versions]`: the repository holding the shared versions, and the crates this one takes
/// otherwise.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedVersions {
  /// The repository whose root holds the shared versions, by its declared name.
  pub repository: String,
  /// `[check.shared_versions.exceptions.<crate>]`, by the crate's name.
  #[serde(default)]
  pub exceptions: BTreeMap<String, SharedException>,
  /// The globs of the manifests, locks and package manifests the check leaves unread.
  #[serde(default)]
  pub exclude: Vec<String>,
}

/// One crate a repository takes otherwise than the shared versions, and why.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedException {
  pub reason: String,
  /// The line the manifests write for the crate instead of the shared one, its key included.
  pub line: Option<String>,
  /// The versions of the crate the lock holds instead of the snapshot's.
  #[serde(default)]
  pub locked: Vec<String>,
}

/// One static step of `[[check.step]]`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckStep {
  pub id: String,
  pub command: String,
  /// Where it runs; none is the root.
  pub dir: Option<PathBuf>,
  /// The testbed's lane it takes its turn in; none runs where it stands.
  pub lane: Option<Lane>,
  /// The paths that reach it; none is every change.
  pub when: Option<Vec<String>>,
  #[serde(default)]
  pub retry_out_of_memory: bool,
  /// Whether the command reads the tree and runs none of it, so a check over several checkouts may run it
  /// before any checkout's build. A step naming a lane is never one, whatever it says here.
  #[serde(default)]
  pub reads_only: bool,
  /// The programs, by the names the PATH finds them by, a machine needs to run the step.
  #[serde(default)]
  pub programs: Vec<String>,
}

/// `[build]`: building a release.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
  /// The binaries a release carries; none is every binary target of the Cargo workspace.
  pub binaries: Option<Vec<String>>,
  #[serde(default = "Build::cargo_profile")]
  pub cargo_profile: String,
  /// `[[build.step]]`, in order.
  #[serde(rename = "step", default)]
  pub steps: Vec<BuildStep>,
}

impl Build {
  fn cargo_profile() -> String {
    DECLARATION.defaults.build.cargo_profile.clone()
  }
}

impl Default for Build {
  fn default() -> Self {
    empty()
  }
}

/// One build step of `[[build.step]]`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildStep {
  pub id: String,
  pub command: String,
  pub dir: Option<PathBuf>,
  pub lane: Option<Lane>,
}

/// `[deploy]`: putting a commit live.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deploy {
  /// Where the deploy tree stands; none deploys nothing.
  pub root: Option<PathBuf>,
  #[serde(default = "Deploy::link")]
  pub link: String,
  pub data_root: Option<PathBuf>,
  #[serde(default)]
  pub env_links: Vec<EnvLink>,
  /// Where the unit files stand; none is every tracked service and timer.
  pub units: Option<Vec<String>>,
  pub health: Option<String>,
  /// How long the wait for the health may last before the deployment rolls back; the policy's where none
  /// is declared.
  #[serde(default = "Deploy::health_wait_seconds")]
  pub health_wait_seconds: u64,
  /// Read and given no effect: nothing the testbed runs has a span it must end within.
  #[serde(default)]
  pub stay_up_seconds: Option<u64>,
  /// Read and given no effect: a deployment proceeds at once, and every unit drains what it holds at its stop.
  pub quiet: Option<String>,
  /// Read and given no effect: nothing the testbed runs has a span it must end within.
  #[serde(default)]
  pub quiet_wait_seconds: Option<u64>,
  #[serde(default = "yes")]
  pub gate: bool,
  /// `[[deploy.step]]`, in order.
  #[serde(rename = "step", default)]
  pub steps: Vec<DeployStep>,
  /// `[[deploy.hold]]`, in order.
  #[serde(rename = "hold", default)]
  pub holds: Vec<DeployHold>,
  /// `[[deploy.lean]]`, in order.
  #[serde(rename = "lean", default)]
  pub leans: Vec<DeployLean>,
  /// `[deploy.console]`: the console screen the repository brings, whose face the deployment probes; none
  /// brings none.
  pub console: Option<DeployConsole>,
  pub backup: Option<Backup>,
}

impl Deploy {
  fn link() -> String {
    DECLARATION.defaults.deploy.link.clone()
  }

  fn health_wait_seconds() -> u64 {
    DECLARATION.defaults.deploy.health_wait_seconds
  }
}

impl Default for Deploy {
  fn default() -> Self {
    empty()
  }
}

/// A link inside a release to a file under the data root.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvLink {
  pub link: PathBuf,
  pub target: PathBuf,
}

/// When a declared deploy step runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
  /// After the build, before the record and the flip; a failure stops the deployment.
  BeforeFlip,
  /// Once the `bot` service stays up and the console probe passed; a failure fails the deployment, which rolls
  /// back.
  AfterHealth,
  /// Never in a deployment: only when the repository is taken off the machine, from the live release before its
  /// units go; a failure is said and the removal goes on.
  Removal,
}

/// One declared step of `[[deploy.step]]`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployStep {
  pub id: String,
  pub command: String,
  pub phase: Phase,
  /// Read and given no effect: nothing the testbed runs has a span it must end within.
  #[serde(default)]
  pub timeout_seconds: Option<u64>,
}

/// One hold of `[[deploy.hold]]`: a command saying whether the repositories it names may not restart now.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployHold {
  pub id: String,
  pub command: String,
  pub repositories: Vec<String>,
}

/// One lean of `[[deploy.lean]]`: where this repository is in the hold named, the repositories it names are too.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployLean {
  pub hold: String,
  pub repositories: Vec<String>,
}

/// `[deploy.console]`: the console screen a repository's service brings (docs/deploy.md, 「The console
/// probe」).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployConsole {
  /// Run from the release once the service is up: answers on its standard output how a console reaches the
  /// service, its base address, the console's credential and the service's own token, as one JSON object.
  pub reach: String,
}

/// `[console]`: the repository's browser console the `test console` verb brings up, waits ready, runs the
/// files it is given through, and takes down again (docs/declaration.md, 「`[console]`」).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Console {
  /// Brings the console up, run through `sh -c` from the root; none means the console stands elsewhere and
  /// this testbed never starts or stops it.
  pub up: Option<String>,
  /// Takes the console down, run through `sh -c` from the root; named with `up`, or not at all.
  pub down: Option<String>,
  /// The URL the verb reads: it answers ready once the console answers it with a status below 400. Named
  /// instead of `ready_port`.
  pub ready_url: Option<String>,
  /// The loopback port the verb dials: it answers ready once a connection to it is accepted. Named instead
  /// of `ready_url`.
  pub ready_port: Option<u16>,
  /// Brings the console down and up again as one command; the default is `down` then `up`.
  pub restart: Option<String>,
}

impl Console {
  /// Whether the console is kept standing outside this testbed: declared with its ready read alone, so
  /// nobody here starts or stops it.
  pub fn stands_elsewhere(&self) -> bool {
    self.up.is_none()
  }
}

/// `[deploy.backup]`: the backup a deployment takes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
  /// Where the backups stand; none is `backups/` under the deploy root.
  pub dir: Option<PathBuf>,
  /// The backup file's name before its time; none is the repository's name.
  pub name: Option<String>,
  pub snapshot: Option<String>,
  pub verify: Option<String>,
  #[serde(default)]
  pub exclude: Vec<PathBuf>,
  pub remote: Option<String>,
  pub profile: Option<String>,
  #[serde(default = "Backup::keep")]
  pub keep: u64,
}

impl Backup {
  fn keep() -> u64 {
    DECLARATION.defaults.backup.keep
  }
}

/// `[runner]`: placement.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runner {
  pub placement: Option<String>,
  /// The variables naming what only the machine a run starts on reaches; one set keeps the run there.
  #[serde(default)]
  pub local_variables: Vec<String>,
  /// The files, from the root, that the checkout holds apart from git and that name what only the machine a
  /// run starts on reaches; one the checkout holds keeps the run there.
  #[serde(default)]
  pub local_files: Vec<PathBuf>,
}

/// `[events]`: where events go.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Events {
  pub hook: Option<String>,
  /// Read and given no effect: nothing the testbed runs has a span it must end within.
  #[serde(default)]
  pub timeout_seconds: Option<u64>,
}

impl Default for Events {
  fn default() -> Self {
    empty()
  }
}

/// The top level alone, read before the rest so a declaration of another major is refused as that
/// rather than for a key its own schema names.
#[derive(Deserialize)]
struct Major {
  testbed: u64,
}

// A step of a table whose steps each carry an id of their own.
trait Step {
  fn id(&self) -> &str;
}

impl Step for CheckRule {
  fn id(&self) -> &str {
    &self.id
  }
}

impl Step for CheckStep {
  fn id(&self) -> &str {
    &self.id
  }
}

impl Step for DeployHold {
  fn id(&self) -> &str {
    &self.id
  }
}

impl Step for BuildStep {
  fn id(&self) -> &str {
    &self.id
  }
}

impl Step for DeployStep {
  fn id(&self) -> &str {
    &self.id
  }
}

fn shared_id<S: Step>(steps: &[S]) -> Option<&str> {
  let mut seen = BTreeSet::new();
  steps.iter().map(Step::id).find(|id| !seen.insert(*id))
}

impl Declaration {
  /// The declaration a file's text holds, `file` naming it in a refusal.
  pub fn parse(file: &str, text: &str) -> Result<Self, Refusal> {
    let major: Major = deserialize(file, text)?;

    if major.testbed != own_major() {
      return Err(Refusal(fill_marks(
        &DECLARATION.refusal.other_major,
        &[
          ("file", file),
          ("declared", &major.testbed.to_string()),
          ("own", &own_major().to_string()),
        ],
      )));
    }

    let declaration: Self = deserialize(file, text)?;

    match declaration.broken_key() {
      Some((key, why)) => Err(Refusal(fill_marks(
        &DECLARATION.refusal.breaks,
        &[("file", file), ("key", key), ("why", &why)],
      ))),
      None => Ok(declaration),
    }
  }

  // The first thing the code rules break.
  fn broken_rule(&self) -> Option<(&'static str, String)> {
    let why = &DECLARATION.refusal.why;

    if self.check.quick.contains(&QuickCheck::Rules) && self.check.rules.is_empty() {
      return Some((
        "check.quick",
        fill_marks(&why.needs_input, &[("name", QuickCheck::Rules.name()), ("input", "check.rule")]),
      ));
    }

    if let Some(id) = shared_id(&self.check.rules) {
      return Some(("check.rule", fill_marks(&why.duplicate_rule, &[("id", id)])));
    }

    for rule in &self.check.rules {
      let globs = rule.files.iter().chain(&rule.except);
      let bad_glob = globs
        .filter_map(|glob| glob::Pattern::new(glob).err().map(|error| (glob, error.to_string())))
        .map(|(glob, error)| (&why.bad_glob, glob, error))
        .next();
      let bad_line = rule.line.as_ref().and_then(|line| {
        regex::Regex::new(line).err().map(|error| (&why.bad_line, line, error.to_string()))
      });

      if let Some((said, pattern, error)) = bad_glob.or(bad_line) {
        let marks = [("id", rule.id.as_str()), ("pattern", pattern), ("error", &error)];

        return Some(("check.rule", fill_marks(said, &marks)));
      }
    }

    None
  }

  // The first of `[test]`'s tools, Rust targets and packages that reads as none, and what it asks for. Each is
  // handed to a command as an argument, so none may open as an option does.
  fn broken_need(&self) -> Option<(&'static str, String)> {
    let why = &DECLARATION.refusal.why;
    let lower = |one: char| one.is_ascii_lowercase() || one.is_ascii_digit();

    for tool in &self.test.tool {
      let said = |words: &str, value: &str| Some(("test.tool", fill_marks(words, &[("value", value)])));

      if !(tool.url.starts_with("https://") || tool.url.starts_with("http://")) {
        return said(&why.bad_tool_url, &tool.url);
      }

      if tool.sha256.len() != 64 || !tool.sha256.chars().all(|one| matches!(one, '0'..='9' | 'a'..='f')) {
        return said(&why.bad_tool_sha256, &tool.sha256);
      }

      if tool.programs.is_empty() {
        return said(&why.no_tool_programs, &tool.url);
      }

      for (name, path) in &tool.programs {
        if unnamed(&name) || name.starts_with(['-', '.']) {
          return said(&why.bad_tool_program, name);
        }

        let inside = Path::new(path).components().all(|part| matches!(part, Component::Normal(_)));

        if path.is_empty() || !inside {
          return said(&why.bad_tool_path, path);
        }
      }
    }

    // A trailing `-` would have `apt-get install` remove the package.
    let package = |name: &str| {
      name.starts_with(lower)
        && !name.ends_with('-')
        && name.chars().all(|one| lower(one) || "+-.".contains(one))
    };
    let target =
      |name: &str| name.starts_with(lower) && name.chars().all(|one| lower(one) || "_-.".contains(one));

    if let Some(name) = self.test.packages.iter().find(|name| !package(name)) {
      return Some(("test.packages", fill_marks(&why.bad_package, &[("value", name)])));
    }

    if let Some(name) = self.test.rust_targets.iter().find(|name| !target(name)) {
      return Some(("test.rust_targets", fill_marks(&why.bad_rust_target, &[("value", name)])));
    }

    None
  }

  // The first key that breaks what the keys ask of each other, and what it asks for.
  fn broken_key(&self) -> Option<(&'static str, String)> {
    let why = &DECLARATION.refusal.why;

    if let Some(name) = self
      .test
      .languages
      .iter()
      .find(|name| !LANGUAGES.iter().any(|language| language.name() == name.as_str()))
    {
      let names = LANGUAGES.map(|language| language.name()).join(", ");
      return Some((
        "test.languages",
        fill_marks(&why.unknown_language, &[("name", name), ("names", &names)]),
      ));
    }

    if let Some(database) = &self.test.database
      && database.migrations.is_empty() != database.migrate.is_none()
    {
      return Some(("test.database", why.half_database.clone()));
    }

    if self.test.reads.iter().any(|one| one.files.is_empty() || one.paths.is_empty()) {
      return Some(("test.reads", why.half_reads.clone()));
    }

    if self.test.silence_seconds == Some(0) {
      return Some(("test.silence_seconds", why.no_silence.clone()));
    }

    if self.test.test_timeout_seconds == Some(0) {
      return Some(("test.test_timeout_seconds", why.no_test_limit.clone()));
    }

    if let Some(toolchain) = &self.check.format_toolchain
      && (toolchain.is_empty() || toolchain.contains(char::is_whitespace) || toolchain.starts_with('+'))
    {
      return Some(("check.format_toolchain", fill_marks(&why.bad_toolchain, &[("name", toolchain)])));
    }

    if let Some(broken) = self.broken_need() {
      return Some(broken);
    }

    if let Some(name) = self.test.programs.iter().find(unnamed) {
      return Some(("test.programs", fill_marks(&why.bad_test_program, &[("name", name)])));
    }

    for step in &self.check.steps {
      if let Some(name) = step.programs.iter().find(unnamed) {
        let marks = [("id", step.id.as_str()), ("name", name.as_str())];

        return Some(("check.step.programs", fill_marks(&why.bad_program, &marks)));
      }
    }

    for quick in &self.check.quick {
      if let Some((input, None)) = quick.input(&self.check) {
        return Some((
          "check.quick",
          fill_marks(&why.needs_input, &[("name", quick.name()), ("input", input)]),
        ));
      }
    }

    if self.check.quick.contains(&QuickCheck::SharedVersions) && self.check.shared_versions.is_none() {
      return Some((
        "check.quick",
        fill_marks(
          &why.needs_input,
          &[("name", QuickCheck::SharedVersions.name()), ("input", "shared_versions.repository")],
        ),
      ));
    }

    for allowance in &self.check.plugged.allow {
      if allowance.text.is_empty() {
        return Some(("check.plugged.allow", why.empty_allowance.clone()));
      }

      if allowance.why.trim().is_empty() {
        let said = fill_marks(&why.no_allowance_reason, &[("text", &allowance.text)]);

        return Some(("check.plugged.allow", said));
      }
    }

    if let Some(broken) = self.broken_rule() {
      return Some(broken);
    }

    let exceptions = self.check.shared_versions.iter().flat_map(|shared| &shared.exceptions);

    for (name, exception) in exceptions {
      if exception.reason.trim().is_empty() {
        return Some(("check.shared_versions.exceptions", fill_marks(&why.no_reason, &[("name", name)])));
      }

      if exception.line.is_none() && exception.locked.is_empty() {
        return Some((
          "check.shared_versions.exceptions",
          fill_marks(&why.empty_exception, &[("name", name)]),
        ));
      }
    }

    if self.deploy.root.is_some() && self.deploy.data_root.is_none() {
      return Some(("deploy.root", why.needs_data_root.clone()));
    }

    if let Some(console) = &self.console {
      if console.ready_url.is_none() && console.ready_port.is_none() {
        return Some(("console", why.no_ready.clone()));
      }

      if console.ready_url.is_some() && console.ready_port.is_some() {
        return Some(("console", why.two_ready.clone()));
      }

      if console.ready_port == Some(0) {
        return Some(("console", why.zero_port.clone()));
      }

      if console.up.is_some() != console.down.is_some() {
        return Some(("console", why.half_console.clone()));
      }

      if console.restart.is_some() && console.up.is_none() {
        return Some(("console", why.restart_alone.clone()));
      }
    }

    let shared = [
      ("check.step", shared_id(&self.check.steps)),
      ("build.step", shared_id(&self.build.steps)),
      ("deploy.step", shared_id(&self.deploy.steps)),
      ("deploy.hold", shared_id(&self.deploy.holds)),
    ];

    shared
      .into_iter()
      .find_map(|(key, id)| id.map(|id| (key, fill_marks(&why.duplicate_step, &[("id", id)]))))
  }
}

// The text read as `T`, a key that does not read refused naming where it stands.
fn deserialize<T: DeserializeOwned>(file: &str, text: &str) -> Result<T, Refusal> {
  let refused = |table: String, error: &toml::de::Error| {
    let table = if table == "." { DECLARATION.refusal.top_level.clone() } else { table };

    Refusal(fill_marks(
      &DECLARATION.refusal.unreadable,
      &[("file", file), ("table", &table), ("error", error.message())],
    ))
  };
  let read = toml::Deserializer::parse(text).map_err(|error| refused(".".to_owned(), &error))?;

  serde_path_to_error::deserialize(read).map_err(|error| refused(error.path().to_string(), error.inner()))
}

/// A checkout's root and the declaration standing there.
#[derive(Clone, Debug)]
pub struct Repository {
  /// The checkout's top level, as git names it, or the directory a verb was run in outside any checkout.
  pub root: PathBuf,
  pub declaration: Declaration,
}

impl Repository {
  /// The repository a verb run in `dir` stands in: the checkout's root and its declaration, every
  /// default where there is no file or no checkout.
  pub fn read(dir: &Path) -> Result<Self, Refusal> {
    let root = root_of(dir).unwrap_or_else(|| dir.to_path_buf());
    let path = root.join(&DECLARATION.file);
    let declaration = match std::fs::read_to_string(&path) {
      Ok(text) => Declaration::parse(&path.to_string_lossy(), &text)?,
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => Declaration::default(),
      Err(error) => {
        return Err(Refusal(fill_marks(
          &DECLARATION.refusal.unreadable,
          &[
            ("file", &path.to_string_lossy()),
            ("table", &DECLARATION.refusal.top_level),
            ("error", &error.to_string()),
          ],
        )));
      }
    };

    Ok(Self { root, declaration })
  }

  /// The repository the checkout `dir` stands in as the commit holds it: the checkout's root and the
  /// declaration at that commit, whatever the working tree holds, every default where the commit has no
  /// file. Refused where the commit does not read.
  pub fn at_commit(dir: &Path, commit: &str) -> Result<Self, Refusal> {
    let root = root_of(dir).unwrap_or_else(|| dir.to_path_buf());
    let named = format!("{commit}:{}", DECLARATION.file);
    let git =
      |args: &[&str]| Command::new("git").arg("-C").arg(&root).args(args).stdin(Stdio::null()).output();
    let unreadable = |error: String| {
      Refusal(fill_marks(
        &DECLARATION.refusal.unreadable,
        &[("file", &named), ("table", &DECLARATION.refusal.top_level), ("error", &error)],
      ))
    };
    let said = |done: std::io::Result<std::process::Output>| match done {
      Ok(done) if done.status.success() => Ok(String::from_utf8_lossy(&done.stdout).into_owned()),
      Ok(done) => Err(unreadable(String::from_utf8_lossy(&done.stderr).trim().to_owned())),
      Err(error) => Err(unreadable(error.to_string())),
    };
    // The tree's listing tells a commit without the file, which takes every default, from one that does not read.
    let listed = said(git(&["ls-tree", "--name-only", commit, "--", &DECLARATION.file]))?;
    let declaration = if listed.trim().is_empty() {
      Declaration::default()
    } else {
      Declaration::parse(&named, &said(git(&["show", &named]))?)?
    };

    Ok(Self { root, declaration })
  }

  /// The repository's name: the one declared, or the root directory's.
  pub fn name(&self) -> String {
    self.declaration.name.clone().unwrap_or_else(|| {
      self
        .root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
    })
  }

  /// A declared path where it stands: under `HOME` when it begins with `~/`, as written when it begins
  /// with `/`, and under the root otherwise; the line naming `HOME` where it begins with `~/` and `env`
  /// names no home.
  pub fn path(&self, declared: &Path, env: &Env) -> Result<PathBuf, String> {
    match declared.strip_prefix("~") {
      Ok(under_home) => home_of(env).map(|home| home.join(under_home)),
      Err(_) => Ok(self.root.join(declared)),
    }
  }
}

/// What a repository's name may begin with and be named without.
const NAME_PREFIX: &str = "bmo-";

/// Whether two repository names are one: the same once their ends are trimmed and a leading `bmo-` is
/// taken off each.
pub fn same_name(declared: &str, asked: &str) -> bool {
  bare(declared) == bare(asked)
}

/// The two names one repository may be written under: `name` with a leading `bmo-` and without it.
pub fn name_forms(name: &str) -> (String, String) {
  let bare = bare(name);
  (format!("{NAME_PREFIX}{bare}"), bare)
}

// A name with its ends trimmed and a leading `bmo-` taken off.
fn bare(name: &str) -> String {
  let name = name.trim();
  name.strip_prefix(NAME_PREFIX).unwrap_or(name).to_owned()
}

/// The top level of the checkout `dir` stands in, as git names it; none outside any checkout.
pub fn root_of(dir: &Path) -> Option<PathBuf> {
  let output = Command::new("git")
    .arg("-C")
    .arg(dir)
    .args(["rev-parse", "--show-toplevel"])
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .output()
    .ok()?;
  let top = String::from_utf8(output.stdout).ok()?;
  let top = top.trim_end_matches('\n');

  (output.status.success() && !top.is_empty()).then(|| PathBuf::from(top))
}

/// Whether a glob a package or a crate declares matches a path: a `*` stays inside one directory and
/// `**` crosses them.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
  glob::Pattern::new(pattern).is_ok_and(|glob| {
    glob.matches_with(
      path,
      glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
      },
    )
  })
}
