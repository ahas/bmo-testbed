//! The binary's words (docs/boundary.md, 「The binary」), read by clap into each verb's flags and arguments.
//! The usage each `--help` prints is the policy's, the binary's numbers filled in; words that do not read
//! end with clap's own line naming the one thing wrong and pointing at `--help`, and exit code 2.

use std::ffi::OsString;
use std::path::PathBuf;

use bmo_testbed_core::policy::console::CONSOLE;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::service::SERVICE;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::policy::supervise::SUPERVISE;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::policy::wait::WAIT;
use bmo_testbed_core::turn::NOT_RUN_EXIT_CODE;
use bmo_testbed_suite::template::is_database_name;
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};

use crate::wait::WRITER_GONE_EXIT_CODE;

/// The binary's name, as its usage names it.
pub use bmo_testbed_core::verb::BINARY;

#[derive(Debug, Parser)]
#[command(name = BINARY, disable_version_flag = true, subcommand_required = true, arg_required_else_help = true)]
pub struct Words {
  #[command(subcommand)]
  pub verb: Verb,
}

#[derive(Debug, Subcommand)]
pub enum Verb {
  Run(RunArgs),
  Placed(PlacedArgs),
  #[command(hide = true)]
  Runner(RunnerArgs),
  #[command(hide = true)]
  RunnerPackages(RunnerPackagesArgs),
  #[command(hide = true)]
  RunnerTools(RunnerToolsArgs),
  #[command(hide = true)]
  RunnerHolds(RunnerHoldsArgs),
  #[command(hide = true)]
  RunnerCache(RunnerCacheArgs),
  Step(StepArgs),
  CrateTests(CrateTestsArgs),
  Status(StatusArgs),
  /// The checkouts whose runs go ahead in line, the whole list replaced (docs/boundary.md, 「`ahead`」).
  Ahead(AheadArgs),
  Runs(RunsArgs),
  CloseLine(CloseLineArgs),
  CloseQueue(CloseLineArgs),
  Closes(ClosesArgs),
  Classify(ClassifyArgs),
  Call(CallArgs),
  Suite(SuiteArgs),
  Dependents(DependentsArgs),
  Passed(PassedArgs),
  Toolchain(ToolchainArgs),
  Count(CountArgs),
  Log(LogArgs),
  /// Past testbed logs under the data root removed by name, every name or none (docs/boundary.md,
  /// 「`delete-log`」).
  DeleteLog(DeleteLogArgs),
  /// The one waiting device: a run, an agency run, a log line, or a process, waited out (docs/boundary.md,
  /// 「`wait`」).
  Wait(WaitArgs),
  Template(TemplateArgs),
  /// The checkout's setup run where its ready mark does not match it (docs/boundary.md, 「`setup`」).
  Setup(SetupArgs),
  Check(CheckArgs),
  Imports(ImportsArgs),
  Cargo(CargoArgs),
  Prune(PruneArgs),
  Full(FullArgs),
  Nightly(NightlyArgs),
  Deploy(DeployArgs),
  Backups,
  Backup(BackupArgs),
  /// Identical files under a data root merged into one (docs/dedupe.md).
  Dedupe(DedupeArgs),
  /// The compile cache builds share, probed and revived (docs/deploy.md, 「The compile cache」).
  CompileCache,
  Serve(ServeArgs),
  Mcp(McpArgs),
  Notice(NoticeArgs),
  /// A unit's identity key made where the account service reads it, and left as it is where it stands
  /// (docs/boundary.md, 「`identity`」).
  Identity(IdentityArgs),
  /// The checkouts brought to the shared versions, or moved with them (docs/boundary.md,
  /// 「`shared-versions`」).
  SharedVersions(SharedVersionsArgs),
  Install(InstallArgs),
  Upgrade(UpgradeArgs),
  /// The package's `extension list` and `extension add` (docs/artifacts.md, 「Extensions」).
  Extension(ExtensionArgs),
  /// The repository's deployment taken off this machine, as `deploy remove` takes it: its removal steps, its units
  /// and its deploy tree, the data root kept.
  Remove(RemoveArgs),
  /// A repository's release built once and packed as an artifact (docs/artifacts.md).
  Pack(PackArgs),
  Supervise(SuperviseArgs),
  /// The nouns `bmo` dispatches to this binary, one a line.
  Nouns,
  /// The platform's names for the suite verbs.
  Test(TestArgs),
}

// A word that names something: not empty, and not a flag.
fn named(word: &str) -> Result<String, String> {
  if word.trim().is_empty() || word.starts_with('-') {
    Err(VERBS.words.not_named.clone())
  } else {
    Ok(word.to_owned())
  }
}

// A namespace: lowercase letters, digits and hyphens, starting with a letter, so it names one file under the
// identity folder and nothing outside it.
fn namespace(word: &str) -> Result<String, String> {
  let mut letters = word.chars();
  let starts = letters.next().is_some_and(|first| first.is_ascii_lowercase());

  if starts && letters.all(|next| next.is_ascii_lowercase() || next.is_ascii_digit() || next == '-') {
    Ok(word.to_owned())
  } else {
    Err(VERBS.words.not_namespace.clone())
  }
}

// A time of day, as a clock shows it.
fn time_of_day(word: &str) -> Result<chrono::NaiveTime, String> {
  chrono::NaiveTime::parse_from_str(word, "%H:%M").map_err(|_| VERBS.words.not_a_time.clone())
}

#[derive(Debug, Args)]
pub struct FullArgs {
  #[arg(long, value_parser = time_of_day)]
  pub due: Option<chrono::NaiveTime>,
}

/// `nightly`: the round over the machine's repositories, or with `--dry-run` what it would run.
#[derive(Debug, Args)]
pub struct NightlyArgs {
  #[arg(long)]
  pub when_due: bool,
  #[arg(long)]
  pub dry_run: bool,
}

/// `deploy`, or the platform's `deploy commit` and `deploy backups`.
#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true, disable_help_subcommand = true)]
pub struct DeployArgs {
  #[command(subcommand)]
  pub word: Option<DeployWord>,
  #[command(flatten)]
  pub flags: DeployFlags,
}

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("marked").args(["first", "urgent"]).multiple(true)))]
pub struct DeployFlags {
  #[arg(long, value_parser = named)]
  pub commit: Option<String>,
  /// Why this deploy is made, written into the record and the event; the commit's subject where none.
  #[arg(long, value_parser = named)]
  pub message: Option<String>,
  #[arg(long)]
  pub dry_run: bool,
  #[arg(long)]
  pub no_check: bool,
  #[arg(long, value_parser = named)]
  pub before_start: Option<String>,
  /// Read and given no effect: no `quiet` is asked, and every unit drains what it holds at its stop.
  #[arg(long)]
  pub force_live: bool,
  /// Put the commit live all the same though it is not merged or not pushed, said on a warning.
  #[arg(long)]
  pub local_commit: bool,
  /// Judge and write no settings file: an install or an upgrade, which fills them for every repository, asks it.
  #[arg(long)]
  pub no_settings: bool,
  /// Mark the deployment first in the deployment line, with this English reason.
  #[arg(long, value_parser = named)]
  pub first: Option<String>,
  /// Wait on no hold, for this English reason.
  #[arg(long, value_parser = named)]
  pub urgent: Option<String>,
  /// Who marks it first or urgent; the account the verb runs as where none is named.
  #[arg(long, value_parser = named, requires = "marked")]
  pub by: Option<String>,
  /// Follow the sources: build against them and deploy only where the program differs.
  #[arg(
    long,
    conflicts_with_all = ["commit", "no_check", "before_start", "force_live", "local_commit", "first", "artifact"]
  )]
  pub follow: bool,
  /// A daily follow-up the schedule started, which holds one of the daily run's places.
  #[arg(long, requires = "follow", hide = true)]
  pub daily: bool,
  /// An artifact to put live in place of a commit of the checkout (docs/artifacts.md).
  #[arg(
    long,
    conflicts_with_all = ["commit", "no_check", "before_start", "force_live", "local_commit", "first"]
  )]
  pub artifact: Option<std::path::PathBuf>,
  /// Check the artifact as a deployment of it would and change nothing.
  #[arg(long, requires = "artifact")]
  pub verify: bool,
  /// Run only the steps the repository's live release still owes after its health.
  #[arg(long, requires = "artifact", conflicts_with_all = ["verify", "dry_run"])]
  pub owed: bool,
}

/// `deploy first` and `deploy urgent`: a deployment named by its unit, raised to first in the deployment line or
/// made to wait on no hold.
#[derive(Debug, Args)]
pub struct FirstArgs {
  #[arg(value_parser = named)]
  pub unit: String,
  /// Why, in English.
  #[arg(long, value_parser = named)]
  pub why: String,
  /// Who asks it; the account the verb runs as where none is named.
  #[arg(long, value_parser = named)]
  pub by: Option<String>,
}

/// `deploy cancel`: a waiting deployment cancelled before its gate, by its unit.
#[derive(Debug, Args)]
pub struct CancelArgs {
  #[arg(value_parser = named)]
  pub unit: String,
  /// Why it is cancelled, in English.
  #[arg(long, value_parser = named)]
  pub why: String,
  /// Who cancels it; the account the verb runs as where none is named.
  #[arg(long, value_parser = named)]
  pub by: Option<String>,
}

/// `deploy rollback`: the checkout's repository taken back to the release of a commit that still stands.
#[derive(Debug, Args)]
pub struct RollbackArgs {
  #[arg(long, value_parser = named)]
  pub commit: String,
  /// Why it is taken back, in English.
  #[arg(long, value_parser = named)]
  pub why: String,
  /// Wait on no hold, for this English reason.
  #[arg(long, value_parser = named)]
  pub urgent: Option<String>,
  /// Who asks it; the account the verb runs as where none is named.
  #[arg(long, value_parser = named)]
  pub by: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum DeployWord {
  /// The deployment itself, as `deploy` runs it.
  Commit(DeployFlags),
  /// The backups a deployment took, sent away and rotated.
  Backups,
  /// A waiting deployment raised to first in the deployment line.
  First(FirstArgs),
  /// A deployment made to wait on no hold.
  Urgent(FirstArgs),
  /// A waiting deployment cancelled before its gate.
  Cancel(CancelArgs),
  /// The repository taken back to a release that still stands.
  Rollback(RollbackArgs),
  /// The machine's deployments as the record keeps them, newest first.
  History(HistoryArgs),
  /// The repository's deployment taken off this machine: its removal steps, its units and its deploy tree.
  Remove(RemoveArgs),
  /// What each deployed service was built from, and why it follows or does not.
  Sources(SourcesArgs),
  /// The follow-ups due now started, each in a unit of its own.
  Follow(FollowArgs),
}

/// `deploy sources`: every deployed service of the registry, one where named.
#[derive(Debug, Args)]
pub struct SourcesArgs {
  #[arg(long, value_parser = named)]
  pub repository: Option<String>,
  #[arg(long)]
  pub json: bool,
}

/// `deploy follow`: the follow-ups due at the hourly run, or the daily ones.
#[derive(Debug, Args)]
pub struct FollowArgs {
  #[arg(long, value_parser = named)]
  pub repository: Option<String>,
  /// The daily run's: only where its window is open, and no more at once than the policy allows.
  #[arg(long)]
  pub daily: bool,
}

/// `deploy remove`: planned by default, made with `--yes`.
#[derive(Debug, Args)]
pub struct RemoveArgs {
  #[arg(long)]
  pub yes: bool,
}

/// `deploy history`: the machine's deployments, one repository's where one is named; a change asked of it
/// refused.
#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true, disable_help_subcommand = true)]
pub struct HistoryArgs {
  #[command(subcommand)]
  pub word: Option<HistoryWord>,
  #[arg(long, value_parser = named)]
  pub repository: Option<String>,
  #[arg(long)]
  pub limit: Option<usize>,
}

/// A change asked of the deploy history, whatever it is handed: refused, since nobody may change it.
#[derive(Debug, Subcommand)]
pub enum HistoryWord {
  Set(ChangeWords),
  Remove(ChangeWords),
}

/// Whatever a change of the deploy history is handed, taken whole so the refusal is said whatever it is.
#[derive(Debug, Args)]
pub struct ChangeWords {
  #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
  pub words: Vec<String>,
}

/// `backup` and the word naming what it does (docs/backup.md).
#[derive(Debug, Args)]
#[command(disable_help_subcommand = true)]
pub struct BackupArgs {
  #[command(subcommand)]
  pub word: BackupWord,
}

#[derive(Debug, Args)]
pub struct BackupDrillArgs {
  /// Remove what a drill that was cut off left, where none runs.
  #[arg(long, conflicts_with = "worker")]
  pub clear: bool,
  /// The drill itself, as the watching run starts it.
  #[arg(long, hide = true)]
  pub worker: bool,
}

#[derive(Debug, Subcommand)]
pub enum BackupWord {
  /// The databases dumped and the data folders packed, sent and rotated.
  Snapshot,
  /// The media and the large files packed and sent.
  Media,
  /// The newest snapshot restored and counted.
  Drill(BackupDrillArgs),
  /// The rotation alone.
  Prune(BackupPruneArgs),
}

#[derive(Debug, Args)]
pub struct BackupPruneArgs {
  #[arg(long)]
  pub dry_run: bool,
}

#[derive(Debug, Args)]
pub struct DedupeArgs {
  /// Count what a run would save and change no file.
  #[arg(long)]
  pub dry_run: bool,
}

/// `crate-tests`: the suite's own two halves of a crate's tests (docs/boundary.md, 「crate-tests」).
#[derive(Debug, Args)]
#[command(disable_help_subcommand = true)]
pub struct CrateTestsArgs {
  #[command(subcommand)]
  pub word: CrateTestsWord,
}

#[derive(Debug, Subcommand)]
pub enum CrateTestsWord {
  /// Cargo's runner while the suite builds: the test binary written down, nothing run.
  Record {
    record: PathBuf,
    executable: String,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
  },
  /// Cargo's runner for one share of a run: the share's tests of the binary it is handed.
  Share {
    executable: String,
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
  },
  /// Every test binary the record holds for the package, run to its end.
  Run {
    record: PathBuf,
    #[arg(value_parser = named)]
    package: String,
  },
}

#[derive(Debug, Args)]
pub struct PlacedArgs {
  /// The checkout's setup first.
  #[arg(long)]
  pub setup: bool,
  /// Everything it runs ended once its standard input ends, which the caller holds open while it waits.
  #[arg(long)]
  pub tied: bool,
  /// The command's seat held, once had, until a line on standard input says go.
  #[arg(long, requires = "tied")]
  pub go: bool,
  /// The command handed the address of this machine's database server of the suite, started first.
  #[arg(long)]
  pub database: bool,
  /// A checkout the run knows on this machine: the bench and the trees copied beside it.
  #[arg(long = "checkout", value_name = "PATH")]
  pub checkouts: Vec<String>,
  /// The folder of the bench the command runs in, from the bench's top.
  #[arg(long, value_name = "PATH")]
  pub dir: Option<String>,
  /// A way the command spells the top of the caller's checkout, written as the bench's top.
  #[arg(long, value_name = "PATH")]
  pub from: Vec<String>,
  /// The command, after `--`.
  #[arg(last = true, required = true, num_args = 1..)]
  pub command: Vec<String>,
}

#[derive(Debug, Args)]
pub struct RunnerArgs {
  /// The plan the pushed commit holds.
  #[arg(long, value_name = "PATH")]
  pub plan: PathBuf,
  /// The job of the plan, counted from 0.
  #[arg(long, value_name = "NUMBER")]
  pub job: usize,
  /// The folder the output and the result are written to.
  #[arg(long, value_name = "PATH")]
  pub out: PathBuf,
}

#[derive(Debug, Args)]
pub struct RunnerPackagesArgs {
  /// The plan the pushed commit holds.
  #[arg(long, value_name = "PATH")]
  pub plan: PathBuf,
  /// The distribution's command index.
  #[arg(long, value_name = "PATH")]
  pub index: PathBuf,
  /// The repository's declaration as the pushed commit holds it.
  #[arg(long, value_name = "PATH")]
  pub declaration: PathBuf,
}

#[derive(Debug, Args)]
pub struct RunnerToolsArgs {
  /// Only says the key the tools' archives are kept by, downloading nothing.
  #[arg(long)]
  pub key: bool,
  /// The plan the pushed commit holds.
  #[arg(long, value_name = "PATH")]
  pub plan: PathBuf,
  /// The repository's declaration as the pushed commit holds it.
  #[arg(long, value_name = "PATH")]
  pub declaration: PathBuf,
}

#[derive(Debug, Args)]
pub struct RunnerHoldsArgs {
  /// The distribution's command index.
  #[arg(long, value_name = "PATH")]
  pub index: PathBuf,
  /// The distribution's package names, one a line.
  #[arg(long, value_name = "PATH")]
  pub packages: PathBuf,
}

#[derive(Debug, Args)]
pub struct RunnerCacheArgs {
  /// The plan the pushed commit holds.
  #[arg(long, value_name = "PATH")]
  pub plan: PathBuf,
  /// The key the run restored its cache from, empty where it restored none.
  #[arg(long, value_name = "KEY")]
  pub restored: String,
}

#[derive(Debug, Args)]
pub struct StepArgs {
  /// The name the step's turn is asked under.
  #[arg(long)]
  pub name: String,
  /// The folder of the checkout the command runs in.
  #[arg(long, value_name = "PATH")]
  pub dir: PathBuf,
  #[arg(long)]
  pub narrow: bool,
  #[arg(long)]
  pub retry_out_of_memory: bool,
  /// The command handed the address of the suite's database server on the machine it runs on.
  #[arg(long)]
  pub database: bool,
  /// A program the machine running the command needs on its `PATH`.
  #[arg(long = "program", value_name = "NAME")]
  pub programs: Vec<String>,
  #[arg(long = "env", value_name = "NAME=VALUE", value_parser = variable)]
  pub env: Vec<(String, String)>,
  /// The command, after `--`.
  #[arg(last = true, required = true, num_args = 1..)]
  pub command: Vec<String>,
}

fn variable(word: &str) -> Result<(String, String), String> {
  word
    .split_once('=')
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .ok_or_else(|| word.to_owned())
}

#[derive(Debug, Args)]
pub struct RunArgs {
  #[arg(long)]
  pub narrow: bool,
  #[arg(long)]
  pub adapter: Option<String>,
  /// Read and given no effect: a run waits for its turn and runs until it ends.
  #[arg(long, hide = true, value_name = "SECONDS")]
  pub guard: Option<u64>,
  /// Read and given no effect.
  #[arg(long, hide = true, value_name = "SECONDS")]
  pub wait: Option<u64>,
  #[arg(long)]
  pub json: bool,
  /// The command, after `--`.
  #[arg(last = true, required = true, num_args = 1..)]
  pub command: Vec<String>,
}

#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("asked").required(true).args(["checkouts", "unit"])))]
pub struct RunsArgs {
  /// A checkout whose test runs are asked for; named again for each.
  #[arg(long = "checkout", value_name = "PATH")]
  pub checkouts: Vec<String>,
  /// The deployment unit whose test runs are asked for.
  #[arg(long)]
  pub unit: Option<String>,
  /// Leave out the ended runs begun before this moment, epoch milliseconds.
  #[arg(long)]
  pub since: Option<i64>,
  #[arg(long)]
  pub json: bool,
}

#[derive(Debug, Args)]
pub struct StatusArgs {
  #[arg(long)]
  pub json: bool,
  /// Print nothing and exit 0 where a seat of the wide lane is free now with nobody waiting for one, else 1.
  #[arg(long, conflicts_with = "json")]
  pub free: bool,
  /// Print how full the wide lane stands, its seats held and waited for beside its seats, and exit 0; where the
  /// machine is loaded, say so and exit 3.
  #[arg(long, conflicts_with_all = ["json", "free"])]
  pub fill: bool,
  /// With `--free` or `--fill`, ask the narrow lane instead.
  #[arg(long)]
  pub narrow: bool,
  /// With `--fill`, say too what a build from nothing takes here of this checkout, where its build stands.
  #[arg(long, value_name = "PATH", requires_all = ["fill", "build"])]
  pub built: Option<PathBuf>,
  /// The kind of build `--built` asks about, as `check:debug`.
  #[arg(long, value_name = "KIND", requires = "built")]
  pub build: Option<String>,
}

/// `closes`: the closes the record holds, with their totals.
#[derive(Debug, Args)]
pub struct ClosesArgs {
  /// How many days back, the record's whole span where none is named.
  #[arg(long, value_parser = clap::value_parser!(i64).range(1..))]
  pub days: Option<i64>,
  #[arg(long)]
  pub json: bool,
}

/// `close-line` and `close-queue`: the checkouts whose repositories' close lines are stood in.
#[derive(Debug, Args)]
pub struct CloseLineArgs {
  /// A checkout whose repository's close line is stood in, given once for each.
  #[arg(long = "checkout", value_name = "PATH", required = true, value_parser = named)]
  pub checkouts: Vec<String>,
}

#[derive(Debug, Args)]
pub struct CallArgs {
  #[arg(long)]
  pub json: bool,
  #[arg(required = true, allow_hyphen_values = true, value_name = "ID")]
  pub ids: Vec<String>,
}

#[derive(Debug, Args)]
pub struct ClassifyArgs {
  #[arg(long)]
  pub json: bool,
  #[arg(long = "takes-turn")]
  pub takes_turn: Vec<String>,
  /// The shell line, whole as one word.
  #[arg(allow_hyphen_values = true)]
  pub line: String,
}

/// The suite's own flags, then every other word as given, for the units and the runner.
#[derive(Clone, Debug, Args)]
pub struct SuiteArgs {
  #[arg(long)]
  pub since: Option<String>,
  #[arg(long)]
  pub again: bool,
  /// Read and given no effect: every unit is started and runs until it ends, after the turn has come.
  #[arg(long, hide = true, value_name = "SECONDS")]
  pub guard: Option<u64>,
  /// Read and given no effect.
  #[arg(long, hide = true, value_name = "SECONDS")]
  pub file_guard: Option<u64>,
  /// Read and given no effect.
  #[arg(long, hide = true, value_name = "SECONDS")]
  pub turn_wait: Option<u64>,
  #[arg(long)]
  pub json: bool,
  #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
  pub words: Vec<String>,
}

/// `dependents`: the checkouts that name this repository among their upstreams, and each one's suite.
#[derive(Debug, Args)]
pub struct DependentsArgs {
  #[arg(long)]
  pub run: bool,
  /// Commit each consumer's mended lock onto its main, after the change named by `--checkout` landed.
  #[arg(long, conflicts_with = "run", requires = "checkouts")]
  pub locks: bool,
  /// A checkout of the landed change and the commit its main stood at before it; named again for each.
  #[arg(long = "checkout", value_name = "PATH@REV", requires = "locks")]
  pub checkouts: Vec<String>,
  /// Build the consumer check another machine planned in this file, over the clones in the folder stood in.
  #[arg(long, value_name = "FILE", conflicts_with_all = ["run", "locks", "checkouts"])]
  pub build: Option<String>,
}

/// `passed`: a run of the whole suite on a commit that this machine's record holds.
#[derive(Debug, Args)]
pub struct PassedArgs {
  #[arg(long)]
  pub commit: Option<String>,
  /// Ask for a change check over several checkouts rather than the repository's whole suite.
  #[arg(long)]
  pub check: bool,
  /// Ask for the newest whole suite run whatever its state, passed or not.
  #[arg(long, conflicts_with = "check")]
  pub last: bool,
  #[arg(long)]
  pub json: bool,
}

/// `toolchain`: the toolchains the checkout is built and tested with.
#[derive(Debug, Args)]
pub struct ToolchainArgs {
  #[arg(long)]
  pub json: bool,
}

#[derive(Debug, Args)]
pub struct CountArgs {
  #[arg(long)]
  pub since: Option<String>,
}

#[derive(Debug, Args)]
pub struct LogArgs {
  pub log: PathBuf,
  #[arg(long)]
  pub json: bool,
}

#[derive(Debug, Args)]
pub struct IdentityArgs {
  #[arg(value_parser = namespace)]
  pub namespace: String,
  #[arg(long)]
  pub json: bool,
}

#[derive(Debug, Args)]
pub struct DeleteLogArgs {
  #[arg(required = true, value_parser = named)]
  pub names: Vec<String>,
  #[arg(long)]
  pub json: bool,
}

/// `wait`: the one waiting device, one of four things waited out (docs/boundary.md, 「`wait`」).
#[derive(Debug, Args)]
#[command(disable_help_subcommand = true)]
pub struct WaitArgs {
  #[command(subcommand)]
  pub word: WaitWord,
}

#[derive(Debug, Subcommand)]
pub enum WaitWord {
  /// A run in this machine's record, the id the run verb's `--json` answers, waited out to its end.
  Run {
    #[arg(value_parser = named)]
    id: String,
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<u64>,
  },
  /// A run the agency service keeps in its ledger, asked over its own road until it leaves a going state.
  Agent {
    #[arg(value_parser = named)]
    id: String,
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<u64>,
  },
  /// A file's new lines: a line holding the fixed text, or a number of new lines, whichever comes first.
  Log {
    file: PathBuf,
    /// The fixed text a new line must hold; not a pattern to match.
    #[arg(long = "for", value_name = "TEXT")]
    text: Option<String>,
    /// How many new lines arriving answers ready; at least 1.
    #[arg(long, value_name = "N")]
    lines: Option<u64>,
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<u64>,
  },
  /// A process, waited out until the kernel says no process of that number stands.
  Process {
    pid: u32,
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<u64>,
  },
}

/// `test console`: the repository's browser console brought up, its files run, and the console taken
/// down again (docs/boundary.md, 「`test console`」).
#[derive(Debug, Args)]
pub struct ConsoleArgs {
  /// The checkout to run in, read from the directory the verb was given its words in; the current one
  /// where none is named.
  #[arg(long, value_name = "DIR")]
  pub checkout: Option<PathBuf>,
  /// How long each wait for the console to answer ready may last, in seconds.
  #[arg(long, value_name = "SECONDS")]
  pub timeout: Option<u64>,
  /// Take the console down and bring it up again before the files run, though it answers already.
  #[arg(long)]
  pub restart: bool,
  /// Leave the console standing once the files have run.
  #[arg(long)]
  pub keep: bool,
  /// The test files, after `--`.
  #[arg(last = true, required = true, num_args = 1..)]
  pub files: Vec<String>,
}

/// What the template verb is asked to do.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum TemplateWord {
  Make,
  Drop,
  Sweep,
}

// A template's name the verb writes into its statements.
fn database_name(name: &str) -> Result<String, String> {
  if is_database_name(name) {
    Ok(name.to_owned())
  } else {
    Err(fill_marks(&SUITE.template.bad_name, &[("name", name)]))
  }
}

#[derive(Debug, Args)]
pub struct TemplateArgs {
  #[arg(value_enum)]
  pub verb: TemplateWord,
  #[arg(value_parser = database_name)]
  pub name: String,
}

#[derive(Debug, Args)]
pub struct SetupArgs {
  /// Run the steps even where the ready mark matches the checkout.
  #[arg(long)]
  pub always: bool,
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct CheckArgs {
  #[command(subcommand)]
  pub part: Option<CheckPart>,
  #[arg(long, conflicts_with = "files")]
  pub since: Option<String>,
  /// A checkout of a change check over several checkouts, its since after an `@` where given; named again
  /// for each.
  #[arg(long = "checkout", value_name = "PATH[@REV]", conflicts_with_all = ["since", "files"])]
  pub checkouts: Vec<String>,
  /// Check every checkout's change whole, standing on no earlier pass.
  #[arg(long, requires = "checkouts")]
  pub whole: bool,
  /// Leave the browser test files owed for a later check of the checkout, which owes them whatever changed.
  #[arg(long, requires = "checkouts")]
  pub leave_browser: bool,
  /// What each checkout's last pass leaves to check, as the machine that placed the run read it.
  #[arg(long, hide = true, requires = "checkouts")]
  pub ground: Option<String>,
  /// The place among the checkouts of one whose commit moved the shared versions, as the machine that placed
  /// the run read it; named again for each.
  #[arg(long, value_name = "PLACE", hide = true, requires = "checkouts")]
  pub shared_from: Vec<usize>,
  #[arg(long)]
  pub log: Option<PathBuf>,
  #[arg(long)]
  pub json: bool,
  pub files: Vec<String>,
}

/// One of the quick checks, run alone.
#[derive(Debug, Subcommand)]
pub enum CheckPart {
  Quick {
    /// The close's pre-check: every enabled quick check, the language check, and the workspace's
    /// formatting and lints, over the whole branch, the changed-paths filter ignored.
    #[arg(long)]
    all: bool,
    /// With `--all`, the base the whole branch is read since; its merge base with the declared main by
    /// default. The checks run whole: the range narrows only the function-length check.
    #[arg(long)]
    since: Option<String>,
    /// The enabled quick checks and the language check, declared or not.
    #[arg(long, conflicts_with = "all")]
    language: bool,
  },
  /// The static check a deployment's gate passes, alone: no test runs.
  Static {
    #[arg(long)]
    since: Option<String>,
    /// Leave out a declared step the deployment's build runs next.
    #[arg(long)]
    deploying: bool,
    /// Print one command run with each step's time on standard output.
    #[arg(long)]
    json: bool,
  },
  Wording,
  Layout,
  Dependencies,
  CargoProfile,
  PersonalData,
  /// The declared code rules.
  Rules,
  /// The names the list `BMO_NAMES_LIST` names, held out of every file.
  Names,
  /// The names of the services outside the core, held out of code and settings.
  Plugged,
  /// The manifests and locks held to the shared versions; `--report` holds every checkout of the
  /// machine's registry to them instead.
  SharedVersions {
    #[arg(long)]
    report: bool,
  },
  /// The lines repeated across the repositories of the machine's registry, measured.
  Copies {
    #[arg(long, required = true)]
    report: bool,
    #[arg(long)]
    json: bool,
  },
  /// The lines of this checkout comparing a language, model, platform, user or the like with fixed text,
  /// listed.
  Tailored {
    #[arg(long, required = true)]
    report: bool,
    #[arg(long)]
    json: bool,
  },
  /// The lines that are not English; `korean` names it as well.
  #[command(alias = "korean")]
  Language {
    #[arg(long)]
    kinds: bool,
    #[arg(long, conflicts_with_all = ["kinds", "prefix"])]
    settle: bool,
    prefix: Option<String>,
  },
  Dashes {
    #[arg(required = true)]
    files: Vec<String>,
    #[arg(long)]
    write: bool,
  },
}

#[derive(Debug, Args)]
pub struct ImportsArgs {
  pub files: Vec<String>,
  #[arg(long)]
  pub fix: bool,
}

/// Cargo's own words, every one of them handed on, but `prune`, which is the testbed's own removal.
#[derive(Debug, Args)]
#[command(
  subcommand_negates_reqs = true,
  disable_help_subcommand = true,
  args_conflicts_with_subcommands = true
)]
pub struct CargoArgs {
  #[command(subcommand)]
  pub word: Option<CargoWord>,
  /// The caller reads nothing the build writes, so it may run on another machine.
  #[arg(long)]
  pub compile_only: bool,
  #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
  pub words: Vec<String>,
}

#[derive(Debug, Subcommand)]
pub enum CargoWord {
  /// What no build reads any more, removed from the shared Cargo build directory.
  Prune(PruneArgs),
}

/// The platform's names for the suite verbs: `test` followed by one of them.
#[derive(Debug, Args)]
pub struct TestArgs {
  #[command(subcommand)]
  pub word: TestWord,
}

#[derive(Debug, Subcommand)]
pub enum TestWord {
  Suite(SuiteArgs),
  /// The repository's browser console brought up, its files run, and the console taken down.
  Console(ConsoleArgs),
  Count(CountArgs),
  Log(LogArgs),
  DeleteLog(DeleteLogArgs),
  Template(TemplateArgs),
  Full(FullArgs),
}

#[derive(Debug, Args)]
pub struct AheadArgs {
  /// A checkout whose runs go ahead; none empties the list.
  #[arg(long = "checkout", value_name = "path")]
  pub checkouts: Vec<PathBuf>,
}

#[derive(Debug, Args)]
pub struct PruneArgs {
  #[arg(long, conflicts_with = "all")]
  pub when_due: bool,
  #[arg(long)]
  pub dry_run: bool,
  #[arg(long, value_name = "days", conflicts_with = "all")]
  pub older_than: Option<f64>,
  #[arg(long, value_name = "hours", conflicts_with = "all")]
  pub incremental_older_than: Option<f64>,
  #[arg(long)]
  pub all: bool,
  #[arg(long, exclusive = true)]
  pub trim: bool,
  #[arg(long, exclusive = true)]
  pub placed: bool,
}

#[derive(Debug, Args)]
pub struct ServeArgs {
  #[arg(long, value_name = "address")]
  pub listen: Option<String>,
  #[arg(long, env = "BMO_TESTBED_TOKEN", hide_env_values = true, default_value = "")]
  pub token: String,
}

#[derive(Debug, Args)]
pub struct McpArgs {
  #[arg(long, env = "BMO_TESTBED_SERVICE", value_name = "url")]
  pub service: Option<String>,
  #[arg(long, env = "BMO_TESTBED_TOKEN", hide_env_values = true, default_value = "")]
  pub token: String,
}

/// `install`: a preset installed, a repository added, the install's status, or an input kept (docs/install.md).
#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("mode").args(["preset", "add", "later", "status", "set", "rotate", "hold", "unhold"])))]
pub struct InstallArgs {
  /// With no mode, the package's guided install takes the nightly channel (docs/artifacts.md, 「The guided install」).
  #[arg(long, conflicts_with = "mode")]
  pub nightly: bool,
  #[arg(long, value_parser = named)]
  pub preset: Option<String>,
  #[arg(long, value_parser = named, requires = "preset")]
  pub with: Vec<String>,
  #[arg(long, value_parser = named)]
  pub add: Option<String>,
  /// A repository of the preset left out until `--add` names it (docs/install.md, 「A repository left for later」).
  #[arg(long, value_parser = named)]
  pub later: Option<String>,
  #[arg(long)]
  pub status: bool,
  #[arg(long, value_parser = named)]
  pub set: Option<String>,
  /// A token made anew where its file stands (docs/install.md, 「Rotating a token」).
  #[arg(long, value_parser = named)]
  pub rotate: Option<String>,
  /// A repository whose live release the install and the upgrade leave as it stands (docs/install.md, 「Holding a
  /// repository」).
  #[arg(long, value_parser = named)]
  pub hold: Option<String>,
  /// A held repository let go again.
  #[arg(long, value_parser = named)]
  pub unhold: Option<String>,
  #[arg(long)]
  pub index: Option<PathBuf>,
  #[arg(long)]
  pub data_root: Option<PathBuf>,
  #[arg(long)]
  pub prefix: Option<PathBuf>,
  #[arg(long, value_parser = named)]
  pub postgres_host: Option<String>,
  #[arg(long, value_parser = named)]
  pub postgres_port: Option<String>,
  #[arg(long, value_parser = named)]
  pub valkey: Option<String>,
  #[arg(long, conflicts_with_all = ["status", "set"])]
  pub dry_run: bool,
  /// The artifact channel every repository is taken from in place of a clone (docs/artifacts.md).
  #[arg(long, value_parser = named)]
  pub from: Option<String>,
}

#[derive(Debug, Args)]
pub struct ExtensionArgs {
  #[arg(trailing_var_arg = true, allow_hyphen_values = true, num_args = 0..)]
  pub words: Vec<String>,
}

/// `upgrade`: the install moved to the newest release tag, or with `--nightly` to the head of every main branch
/// (docs/install.md, 「Upgrading: `upgrade`」).
#[derive(Debug, Args)]
pub struct UpgradeArgs {
  #[arg(long)]
  pub nightly: bool,
  /// The artifact channel the install came from, which its repositories move to (docs/artifacts.md).
  #[arg(long)]
  pub from: Option<String>,
  #[arg(long)]
  pub index: Option<PathBuf>,
  #[arg(long)]
  pub data_root: Option<PathBuf>,
  #[arg(long)]
  pub prefix: Option<PathBuf>,
  #[arg(long)]
  pub dry_run: bool,
}

/// `pack`: the repository the verb runs in packed at a commit as an artifact (docs/artifacts.md, 「The words」).
#[derive(Debug, Args)]
pub struct PackArgs {
  #[arg(long)]
  pub commit: Option<String>,
  #[arg(long)]
  pub out: Option<PathBuf>,
}

/// `supervise`: the set's services run without systemd, and what is asked of them (docs/supervise.md).
#[derive(Debug, Args)]
#[command(disable_help_subcommand = true)]
pub struct SuperviseArgs {
  #[command(subcommand)]
  pub word: SuperviseWord,
}

#[derive(Debug, Subcommand)]
pub enum SuperviseWord {
  /// The supervisor run in the foreground until it is stopped.
  Serve {
    #[arg(long)]
    data_root: Option<PathBuf>,
    #[arg(long)]
    anyway: bool,
  },
  /// Each unit's state, main process, restarts and health.
  Status {
    #[arg(long)]
    json: bool,
    #[arg(long)]
    data_root: Option<PathBuf>,
  },
  /// The lines that put a command under the supervisor.
  Env {
    #[arg(long)]
    data_root: Option<PathBuf>,
  },
  /// Every unit stopped and the supervisor ended.
  StopAll {
    #[arg(long)]
    data_root: Option<PathBuf>,
  },
}

/// `notice`: the event a hook is handed, by its name.
#[derive(Debug, Args)]
pub struct NoticeArgs {
  #[arg(value_parser = named)]
  pub event: String,
}

// A usage of the policy with the binary's name and numbers filled in.
fn usage(text: &str) -> String {
  fill_marks(
    text.trim_start_matches('\n'),
    &[
      ("verb", BINARY),
      ("days", &PRUNE.older_than_days.to_string()),
      ("hours", &PRUNE.incremental_hours.to_string()),
      ("build_days", &PRUNE.deploy_build_days.to_string()),
      ("due_hours", &PRUNE.due_hours.to_string()),
      ("trim_hours", &PRUNE.trim_hours.to_string()),
      ("listen", &SERVICE.listen),
      ("poll_ms", &WAIT.numbers.poll_ms.to_string()),
      ("timeout_seconds", &WAIT.numbers.timeout_seconds.to_string()),
      ("timeout_code", &NOT_RUN_EXIT_CODE.to_string()),
      ("writer_gone_code", &WRITER_GONE_EXIT_CODE.to_string()),
      ("env_file", &WAIT.agency.env_file),
      ("ready_seconds", &CONSOLE.numbers.ready_seconds.to_string()),
    ],
  )
}

/// The words read, or clap's error, which says the help or the fault and the code to end on.
pub fn read(args: impl IntoIterator<Item = OsString>) -> Result<Words, clap::Error> {
  let said = &VERBS.usage;
  let check = usage(&said.check);
  let parts = [
    "quick",
    "wording",
    "layout",
    "dependencies",
    "cargo-profile",
    "personal-data",
    "rules",
    "names",
    "plugged",
    "shared-versions",
    "language",
    "dashes",
  ];
  let command = Words::command()
    .override_help(usage(&said.binary))
    .mut_subcommand("run", |verb| verb.override_help(usage(&said.run)))
    .mut_subcommand("runs", |verb| verb.override_help(usage(&said.runs)))
    .mut_subcommand("placed", |verb| verb.override_help(usage(&said.placed)))
    .mut_subcommand("runner", |verb| verb.override_help(usage(&said.runner)))
    .mut_subcommand("runner-packages", |verb| verb.override_help(usage(&said.runner_packages)))
    .mut_subcommand("runner-tools", |verb| verb.override_help(usage(&said.runner_tools)))
    .mut_subcommand("runner-holds", |verb| verb.override_help(usage(&said.runner_holds)))
    .mut_subcommand("runner-cache", |verb| verb.override_help(usage(&said.runner_cache)))
    .mut_subcommand("crate-tests", |verb| {
      ["record", "run", "share"]
        .iter()
        .fold(verb.override_help(usage(&said.crate_tests)), |verb, word| {
          verb.mut_subcommand(word, |word| word.override_help(usage(&said.crate_tests)))
        })
    })
    .mut_subcommand("status", |verb| verb.override_help(usage(&said.status)))
    .mut_subcommand("close-line", |verb| verb.override_help(usage(&said.close_line)))
    .mut_subcommand("close-queue", |verb| verb.override_help(usage(&said.close_queue)))
    .mut_subcommand("closes", |verb| verb.override_help(usage(&said.closes)))
    .mut_subcommand("classify", |verb| verb.override_help(usage(&said.classify)))
    .mut_subcommand("call", |verb| verb.override_help(usage(&said.call)))
    .mut_subcommand("suite", |verb| verb.override_help(usage(&said.suite)))
    .mut_subcommand("dependents", |verb| verb.override_help(usage(&said.dependents)))
    .mut_subcommand("passed", |verb| verb.override_help(usage(&said.passed)))
    .mut_subcommand("toolchain", |verb| verb.override_help(usage(&said.toolchain)))
    .mut_subcommand("count", |verb| verb.override_help(usage(&said.count)))
    .mut_subcommand("log", |verb| verb.override_help(usage(&said.log)))
    .mut_subcommand("delete-log", |verb| verb.override_help(usage(&said.delete_log)))
    .mut_subcommand("wait", |verb| {
      ["run", "agent", "log", "process"]
        .iter()
        .fold(verb.override_help(usage(&WAIT.words.usage)), |verb, word| {
          verb.mut_subcommand(word, |word| word.override_help(usage(&WAIT.words.usage)))
        })
    })
    .mut_subcommand("template", |verb| verb.override_help(usage(&said.template)))
    .mut_subcommand("check", |verb| {
      parts.iter().fold(verb.override_help(check.clone()), |verb, part| {
        verb.mut_subcommand(part, |part| part.override_help(check.clone()))
      })
    })
    .mut_subcommand("imports", |verb| verb.override_help(usage(&said.imports)))
    .mut_subcommand("cargo", |verb| {
      verb
        .override_help(usage(&said.cargo))
        .mut_subcommand("prune", |word| word.override_help(usage(&said.prune)))
    })
    .mut_subcommand("prune", |verb| verb.override_help(usage(&said.prune)))
    .mut_subcommand("full", |verb| verb.override_help(usage(&said.full)))
    .mut_subcommand("nightly", |verb| verb.override_help(usage(&said.nightly)))
    .mut_subcommand("deploy", |verb| {
      verb
        .override_help(usage(&said.deploy))
        .mut_subcommand("commit", |word| word.override_help(usage(&said.deploy)))
        .mut_subcommand("backups", |word| word.override_help(usage(&said.backups)))
        .mut_subcommand("first", |word| word.override_help(usage(&said.deploy_first)))
        .mut_subcommand("urgent", |word| word.override_help(usage(&said.deploy_urgent)))
        .mut_subcommand("cancel", |word| word.override_help(usage(&said.deploy_cancel)))
        .mut_subcommand("sources", |word| word.override_help(usage(&said.deploy_sources)))
        .mut_subcommand("follow", |word| word.override_help(usage(&said.deploy_follow)))
        .mut_subcommand("history", |word| word.override_help(usage(&said.deploy_history)))
    })
    .mut_subcommand("backups", |verb| verb.override_help(usage(&said.backups)))
    .mut_subcommand("backup", |verb| {
      ["snapshot", "media", "drill", "prune"]
        .iter()
        .fold(verb.override_help(usage(&said.backup)), |verb, word| {
          verb.mut_subcommand(word, |word| word.override_help(usage(&said.backup)))
        })
    })
    .mut_subcommand("dedupe", |verb| verb.override_help(usage(&said.dedupe)))
    .mut_subcommand("compile-cache", |verb| verb.override_help(usage(&said.compile_cache)))
    .mut_subcommand("serve", |verb| verb.override_help(usage(&said.serve)))
    .mut_subcommand("mcp", |verb| verb.override_help(usage(&said.mcp)))
    .mut_subcommand("notice", |verb| verb.override_help(usage(&said.notice)))
    .mut_subcommand("identity", |verb| verb.override_help(usage(&said.identity)))
    .mut_subcommand("shared-versions", |verb| {
      ["take", "move"]
        .iter()
        .fold(verb.override_help(usage(&said.shared_versions)), |verb, word| {
          verb.mut_subcommand(word, |word| word.override_help(usage(&said.shared_versions)))
        })
    })
    .mut_subcommand("install", |verb| verb.override_help(usage(&INSTALL.usage)))
    .mut_subcommand("upgrade", |verb| verb.override_help(usage(&INSTALL.upgrade_usage)))
    .mut_subcommand("extension", |verb| verb.override_help(usage(&INSTALL.extension_usage)))
    .mut_subcommand("remove", |verb| verb.override_help(usage(&said.remove)))
    .mut_subcommand("supervise", |verb| {
      ["serve", "status", "env", "stop-all"]
        .iter()
        .fold(verb.override_help(usage(&SUPERVISE.usage)), |verb, word| {
          verb.mut_subcommand(word, |word| word.override_help(usage(&SUPERVISE.usage)))
        })
    })
    .mut_subcommand("test", |verb| {
      verb
        .mut_subcommand("suite", |word| word.override_help(usage(&said.suite)))
        .mut_subcommand("console", |word| word.override_help(usage(&CONSOLE.words.usage)))
        .mut_subcommand("count", |word| word.override_help(usage(&said.count)))
        .mut_subcommand("log", |word| word.override_help(usage(&said.log)))
        .mut_subcommand("delete-log", |word| word.override_help(usage(&said.delete_log)))
        .mut_subcommand("template", |word| word.override_help(usage(&said.template)))
        .mut_subcommand("full", |word| word.override_help(usage(&said.full)))
    });
  let matches = command.try_get_matches_from(args)?;

  Words::from_arg_matches(&matches)
}

#[derive(Debug, Args)]
pub struct SharedVersionsArgs {
  #[command(subcommand)]
  pub word: SharedVersionsWord,
  #[arg(long, global = true)]
  pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum SharedVersionsWord {
  /// The listed lines and the locks brought to the shared versions.
  Take {
    #[arg(long = "checkout")]
    checkouts: Vec<String>,
  },
  /// The shared versions and every checkout that holds them moved to one new table.
  Move {
    specs: Vec<String>,
    #[arg(long)]
    without: Vec<String>,
    #[arg(long = "checkout", required = true)]
    checkouts: Vec<String>,
  },
}
