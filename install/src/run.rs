//! The install's run (docs/install.md, 「The order of a run」): each stage in order, every step read from the machine
//! first so a run that stopped is taken up again, and every step said as one line.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::owed::Owed;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::install::INSTALL;
use serde::{Deserialize, Serialize};

use crate::declaration::{InstallDeclaration, Read, Token};
use crate::line::{Line, Status};
use crate::machine::{Machine, Ran};
use crate::presets::{FILE as PRESETS_FILE, PresetsFile, Refused};
use crate::template::{Values, resolve};

mod checkouts;
mod deploying;
mod filling;
mod finishing;
mod hold;
mod later;
mod putting;
mod taking_in;
mod upgrade;
mod values;

/// The variable naming the index checkout where `--index` is not given.
pub const INDEX_VARIABLE: &str = "BMO_INDEX";
/// The console features file, under the data root (docs/install.md, 「The console features」).
pub const FEATURES_FILE: &str = "env/console-features.toml";
/// What a deployment writes of itself as it runs, under the repository's deploy root (bmo-testbed's
/// docs/deploy.md, 「What a deployment says of itself as it runs」), which the install reads when a first release
/// did not go live.
const DEPLOY_PROGRESS: &str = "deploy-progress.json";
/// The install's own state, under the data root (docs/install.md, 「The install's own state」).
pub const STATE_FILE: &str = "install/preset.json";
/// The ports the install chose, by name, under the data root (docs/install.md, 「Ports」).
pub const PORTS_FILE: &str = "install/ports.json";

/// Where a missing program's source is cloned, under the data root (docs/install.md, 「A program built from its
/// source」).
pub const SOURCES_DIR: &str = "install/sources";
/// How many ports past its declared number a port is looked for at, where the declared one is taken.
const PORT_TRIES: u16 = 200;

/// What the verb is asked to do.
#[derive(Clone, Debug)]
pub enum Mode {
  Preset {
    name: String,
    with: Vec<String>,
  },
  Add(String),
  /// A repository of the preset left for later.
  Later(String),
  Status,
  Set(String),
  /// A token made anew, and every settings file and line holding its old value given the new one.
  Rotate(String),
  /// The install moved to the newest release tag, or with `nightly` to the head of every main branch.
  Upgrade {
    nightly: bool,
  },
  /// A repository of the install held, its live release left as it stands, or with `held` false let go again.
  Hold {
    repository: String,
    held: bool,
  },
}

/// The verb's words and the places it runs against.
#[derive(Clone, Debug)]
pub struct Ask {
  pub mode: Mode,
  pub index: Option<PathBuf>,
  pub data_root: PathBuf,
  pub home: PathBuf,
  pub user: String,
  pub dry_run: bool,
  /// The directory the verb runs in, whose checkout is the index where nothing else names one.
  pub cwd: PathBuf,
  /// The install prefix, under which every repository's deploy root and data root stand.
  pub prefix: PathBuf,
  /// Where the services reach PostgreSQL and Valkey: a system's own or ones a packager bundles.
  pub services: Services,
  /// The machine's registry of checkouts, which the install names every checkout it holds in.
  pub checkouts: PathBuf,
  /// The artifact channel every repository is taken from in place of a clone, a folder or an address
  /// (docs/artifacts.md); none clones and builds from source.
  pub artifacts: Option<String>,
}

/// The file an artifact unpacked in place of a checkout keeps beside it: the archive and what it holds.
pub const ARTIFACT_MARK: &str = ".artifact.json";

/// Whether a repository's folder stands: a checkout, or an artifact unpacked.
fn stands(path: &Path) -> bool {
  path.join(".git").exists() || path.join(ARTIFACT_MARK).exists()
}

/// The archive and the commit an unpacked artifact names.
pub(crate) fn artifact_of(path: &Path) -> Option<(PathBuf, String)> {
  let mark: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(path.join(ARTIFACT_MARK)).ok()?).ok()?;

  Some((PathBuf::from(mark["archive"].as_str()?), mark["commit"].as_str()?.to_owned()))
}

// The manifest kept beside an archive: `<stem>.json` for `<stem>.tar.zst`.
fn manifest_beside(archive: &Path) -> PathBuf {
  let name = archive.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();

  archive.with_file_name(format!("{}.json", name.trim_end_matches(".tar.zst")))
}

/// The servers the installed services reach, as the install's values name them (docs/install.md, 「Values」).
#[derive(Clone, Debug)]
pub struct Services {
  /// PostgreSQL's host: a socket folder or a host name.
  pub postgres_host: String,
  pub postgres_port: String,
  /// Valkey's address, with no database number.
  pub valkey: String,
}

impl Default for Services {
  fn default() -> Self {
    Self {
      postgres_host: "/var/run/postgresql".to_owned(),
      postgres_port: "5432".to_owned(),
      valkey: "redis://127.0.0.1:6379".to_owned(),
    }
  }
}

impl Services {
  /// Each server as named, else as its variable says, else the default.
  pub fn named(given: [Option<String>; 3], variable: impl Fn(&str) -> Option<String>) -> Self {
    let defaults = Self::default();
    let [host, port, valkey] = given;
    let pick = |given: Option<String>, name: &str, default: String| {
      given.or_else(|| variable(name).filter(|value| !value.is_empty())).unwrap_or(default)
    };

    Self {
      postgres_host: pick(host, "PGHOST", defaults.postgres_host),
      postgres_port: pick(port, "PGPORT", defaults.postgres_port),
      valkey: pick(valkey, "BMO_INSTALL_VALKEY", defaults.valkey),
    }
  }
}

/// The variables the servers are read from where no word names them.
pub const SERVICE_VARIABLES: [&str; 3] = ["PGHOST", "PGPORT", "BMO_INSTALL_VALKEY"];

/// How a run ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
  Done,
  Waiting,
  Failed,
  Refused(String),
}

/// The exit code of an outcome (docs/install.md, 「What it prints」).
pub fn exit_code(outcome: &Outcome) -> u8 {
  match outcome {
    Outcome::Done => 0,
    Outcome::Failed => 1,
    Outcome::Refused(_) => 2,
    Outcome::Waiting => 3,
  }
}

/// The state the install keeps: the preset, the repositories chosen, those added and those held.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct State {
  pub preset: String,
  #[serde(default)]
  pub with: Vec<String>,
  #[serde(default)]
  pub added: Vec<String>,
  /// The repositories whose live release the install and the upgrade leave as it stands (docs/install.md,
  /// 「Holding a repository」).
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub held: Vec<String>,
  /// The preset's repositories left for later (docs/install.md, 「A repository left for later」).
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub left: Vec<String>,
}

// One repository the install installs.
struct Unit {
  name: String,
  checkout: PathBuf,
  declaration: InstallDeclaration,
  testbed: Option<Declaration>,
}

impl Unit {
  // The deploy tree's link, where the repository deploys anything.
  fn deploy_tree(&self, ask: &Ask) -> Option<PathBuf> {
    let deploy = &self.testbed.as_ref()?.deploy;
    let root = deploy.root.as_ref()?;

    Some(resolve(&root.to_string_lossy(), &self.checkout, &ask.home).join(&deploy.link))
  }

  fn deploy_root(&self, ask: &Ask) -> Option<PathBuf> {
    self.deploy_tree(ask).and_then(|tree| tree.parent().map(Path::to_path_buf))
  }

  fn data_root(&self, ask: &Ask) -> Option<PathBuf> {
    let data_root = self.testbed.as_ref()?.deploy.data_root.as_ref()?;

    Some(resolve(&data_root.to_string_lossy(), &self.checkout, &ask.home))
  }

  fn deployed(&self, ask: &Ask) -> bool {
    self.deploy_tree(ask).is_some_and(|tree| tree.exists())
  }

  // The commit the repository's deployment record names as live.
  fn live_commit(&self, ask: &Ask) -> Option<String> {
    let text = std::fs::read_to_string(self.deploy_root(ask)?.join("deployed.json")).ok()?;

    serde_json::from_str::<serde_json::Value>(&text)
      .ok()?
      .get("commit")?
      .as_str()
      .map(str::to_owned)
  }

  // What the live release has not proven or done yet; none where it is whole.
  fn owed(&self, ask: &Ask) -> Option<Owed> {
    Owed::standing(&self.deploy_root(ask)?, &self.live_commit(ask)?)
  }

  // Whether the live release passed its health, as far as anything says.
  fn proven(&self, ask: &Ask) -> bool {
    self.owed(ask).is_none_or(|owed| owed.healthy)
  }

  // Whether the commit is live here and proven.
  fn stands_at(&self, ask: &Ask, commit: &str) -> bool {
    self.deployed(ask) && self.live_commit(ask).as_deref() == Some(commit) && self.proven(ask)
  }
}

// What writing a settings file or a line came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wrote {
  /// Written now.
  Now,
  /// Standing already, planned in a dry run, or failed: nothing more to do in this run.
  Settled,
  /// Put off until a file it names stands.
  Waiting,
}

// A settings file or a line put off until a file it names stands.
enum Deferred {
  Settings { unit: usize, at: usize },
  Line { unit: usize, at: usize },
}

/// One run of the verb.
pub struct Install<'a> {
  ask: Ask,
  machine: &'a dyn Machine,
  say: &'a mut dyn FnMut(&Line),
  failed: Option<String>,
  waiting: usize,
  /// The repositories the install holds, read from its state once the run reads it.
  held: Vec<String>,
  /// How many failed lines were said or kept back, and how many after-steps ran and passed.
  failures: usize,
  after_ran: usize,
  /// Where failed lines are kept back while a repository's try may still be followed by another.
  kept_back: Option<Vec<Line>>,
}

fn mark(line: &str, values: &[(&str, &str)]) -> String {
  fill_marks(line, values)
}

fn quoted(said: &str) -> String {
  let chars = INSTALL.numbers.quoted_chars;
  let count = said.chars().count();

  if count <= chars {
    said.to_owned()
  } else {
    said.chars().skip(count - chars).collect()
  }
}

// What a command said, or its exit code where it said nothing.
fn said_or_code(ran: &Ran) -> String {
  if ran.said.trim().is_empty() {
    mark(&INSTALL.detail.silent_exit, &[("code", &ran.code.to_string())])
  } else {
    quoted(&ran.said)
  }
}

// A token's new value: random bytes of its length, written as its encoding says.
pub(crate) fn fresh_value(machine: &dyn Machine, token: &Token) -> Result<String, String> {
  let bytes = machine.random(token.bytes.unwrap_or(INSTALL.numbers.token_bytes))?;

  Ok(token.encoding.text(&INSTALL.token.prefix, &bytes))
}

// The declared port number, or the first after it that is free.
pub(crate) fn free_port(declared: u16, free: impl Fn(u16) -> bool) -> Option<u16> {
  (0..PORT_TRIES)
    .filter_map(|step| declared.checked_add(step))
    .find(|number| free(*number))
}

/// A file written whole: beside its place first, then renamed over it, readable as its mode says.
pub fn write_whole(path: &Path, text: &str, mode: u32) -> Result<(), String> {
  let parent = path.parent().ok_or_else(|| "no folder".to_owned())?;

  std::fs::create_dir_all(parent).map_err(|why| why.to_string())?;

  let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
  let beside = parent.join(format!(".{name}.install"));
  let mut file = std::fs::File::create(&beside).map_err(|why| why.to_string())?;

  std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(mode))
    .map_err(|why| why.to_string())?;
  file.write_all(text.as_bytes()).map_err(|why| why.to_string())?;
  file.sync_all().map_err(|why| why.to_string())?;
  std::fs::rename(&beside, path).map_err(|why| why.to_string())
}

// A list as a line names it: its names, or `none`.
fn listed(names: &[String]) -> String {
  if names.is_empty() { "none".to_owned() } else { names.join(", ") }
}

pub(crate) fn mode_of(named: Option<&str>) -> u32 {
  named.and_then(|mode| u32::from_str_radix(mode, 8).ok()).unwrap_or(0o600)
}

// Whether an env file holds a line of the key.
fn holds_key(path: &Path, key: &str) -> bool {
  std::fs::read_to_string(path)
    .map(|text| {
      text
        .lines()
        .any(|line| line.trim_start().strip_prefix(key).is_some_and(|rest| rest.starts_with('=')))
    })
    .unwrap_or(false)
}

// The variable an input's file is handed to an after-step under.
fn input_variable(name: &str) -> String {
  let upper: String = name
    .chars()
    .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
    .collect();

  format!("BMO_INPUT_{upper}")
}

/// The index checkout: the one named, else the variable's, else the git top level of the directory the verb runs
/// in where that holds the presets file.
pub fn find_index(ask: &Ask) -> Option<PathBuf> {
  if let Some(index) = &ask.index {
    return Some(index.clone());
  }

  if let Some(named) = std::env::var_os(INDEX_VARIABLE).filter(|named| !named.is_empty()) {
    return Some(PathBuf::from(named));
  }

  let top = std::process::Command::new("git")
    .arg("-C")
    .arg(&ask.cwd)
    .args(["rev-parse", "--show-toplevel"])
    .output()
    .ok()
    .filter(|output| output.status.success())
    .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()))
    .unwrap_or_else(|| ask.cwd.clone());

  top.join(PRESETS_FILE).is_file().then_some(top)
}

impl<'a> Install<'a> {
  pub fn new(ask: Ask, machine: &'a dyn Machine, say: &'a mut dyn FnMut(&Line)) -> Self {
    Self {
      ask,
      machine,
      say,
      failed: None,
      waiting: 0,
      held: Vec::new(),
      failures: 0,
      after_ran: 0,
      kept_back: None,
    }
  }

  fn line(
    &mut self,
    step: impl Into<String>,
    status: Status,
    detail: impl Into<String>,
    next: impl Into<String>,
  ) {
    self.tell(Line::new(step, status, detail, next));
  }

  fn tell(&mut self, line: Line) {
    self.failures += usize::from(line.status == Status::Failed);

    if line.status == Status::Failed
      && let Some(kept) = &mut self.kept_back
    {
      kept.push(line);
      return;
    }

    match line.status {
      Status::Failed => {
        if self.failed.is_none() {
          self.failed = Some(line.step.clone());
        }
      }
      Status::NeedsInput => self.waiting += 1,
      Status::Ok | Status::Planned => {}
    }

    (self.say)(&line);
  }

  // Whether the run stops at the end of a stage: a real run stops where a step failed or waits for input; a dry
  // run goes on, so it says the whole plan.
  fn stops(&self) -> bool {
    !self.ask.dry_run && (self.failed.is_some() || self.waiting > 0)
  }

  fn outcome(&self) -> Outcome {
    if self.failed.is_some() {
      Outcome::Failed
    } else if self.waiting > 0 {
      Outcome::Waiting
    } else {
      Outcome::Done
    }
  }

  fn refused(line: &str) -> Outcome {
    Outcome::Refused(line.to_owned())
  }

  fn refusal(why: Refused, file: &Path) -> Outcome {
    let said = &INSTALL.refusal;
    let file = file.display().to_string();

    Self::refused(&match why {
      Refused::Unread(why) => mark(&said.presets_unread, &[("file", &file), ("why", &why)]),
      Refused::NoPreset { preset, presets } => mark(
        &said.no_preset,
        &[("preset", &preset), ("file", &file), ("presets", &presets.join(", "))],
      ),
      Refused::NoRepository(name) => mark(&said.no_repository, &[("name", &name), ("file", &file)]),
      Refused::ExtendsRing(preset) => mark(&said.extends_ring, &[("preset", &preset)]),
      Refused::ChoiceMany { what, units } => {
        mark(&said.choice_many, &[("what", &what), ("units", &units.join(", "))])
      }
    })
  }

  fn state_path(&self) -> PathBuf {
    self.ask.data_root.join(STATE_FILE)
  }

  fn read_state(&self) -> Option<State> {
    serde_json::from_str(&std::fs::read_to_string(self.state_path()).ok()?).ok()
  }

  /// The run, as its words ask.
  pub fn run(mut self) -> Outcome {
    // From a channel, the index is the install's own, its presets file the channel's.
    let index = match self.ask.artifacts.clone() {
      Some(channel) => {
        let index = self.ask.index.clone().unwrap_or_else(|| self.ask.data_root.join("install/index"));

        if !index.join(PRESETS_FILE).exists() || !self.ask.dry_run {
          match self.machine.channel_file(&channel, PRESETS_FILE) {
            Ok(bytes) => {
              if let Err(why) = std::fs::create_dir_all(&index)
                .and_then(|()| std::fs::write(index.join(PRESETS_FILE), bytes))
              {
                return Self::refused(&why.to_string());
              }
            }
            Err(why) => return Self::refused(&why),
          }
        }

        Some(index)
      }
      None => find_index(&self.ask),
    };
    let Some(index) = index else {
      return Self::refused(&mark(&INSTALL.refusal.no_index, &[("file", PRESETS_FILE)]));
    };
    let presets = match PresetsFile::read(&index) {
      Ok(presets) => presets,
      Err(why) => return Self::refusal(why, &index.join(PRESETS_FILE)),
    };

    match self.ask.mode.clone() {
      Mode::Set(name) => self.set(&index, &presets, &name),
      Mode::Rotate(name) => self.rotate(&index, &presets, &name),
      Mode::Status => self.status(&index, &presets),
      Mode::Later(repository) => self.later(&index, &presets, &repository),
      Mode::Upgrade { nightly } => self.upgrade(&index, &presets, nightly),
      Mode::Hold { repository, held } => self.hold(&index, &presets, &repository, held),
      Mode::Preset { name, with } => {
        // A preset named again keeps what the install added and holds: an install continued, or one moved onto
        // a channel, loses none of its repositories.
        let kept = self.read_state().unwrap_or_default();
        let state = State {
          preset: name,
          with,
          added: kept.added,
          held: kept.held,
          left: kept.left,
        };

        self.install(&index, &presets, state, None)
      }
      Mode::Add(repository) => {
        let Some(mut state) = self.read_state() else {
          return Self::refused(&mark(
            &INSTALL.refusal.no_install,
            &[("dir", &self.ask.data_root.display().to_string())],
          ));
        };

        if presets.repository(&repository).is_none() {
          return Self::refusal(Refused::NoRepository(repository), &index.join(PRESETS_FILE));
        }

        state.left.retain(|name| *name != repository);

        // A repository the preset brings stays the preset's, so it may be left for later again.
        let brought = presets
          .resolve(&state.preset, &state.with)
          .is_ok_and(|preset| preset.units.contains(&repository));

        if !brought && !state.added.contains(&repository) {
          state.added.push(repository.clone());
        }

        self.install(&index, &presets, state, Some(&repository))
      }
    }
  }

  fn set(&mut self, index: &Path, presets: &PresetsFile, name: &str) -> Outcome {
    let found = presets.repository.iter().find_map(|entry| {
      match InstallDeclaration::read(&index.join(&entry.folder)) {
        Read::Declared(declaration) => declaration.input.into_iter().find(|input| input.name == name),
        _ => None,
      }
    });
    let Some(input) = found else {
      return Self::refused(&mark(
        &INSTALL.refusal.no_input,
        &[("index", &index.display().to_string()), ("name", name)],
      ));
    };
    let mut value = String::new();

    if let Err(why) = std::io::Read::read_to_string(&mut std::io::stdin(), &mut value) {
      return Self::refused(&mark(
        &INSTALL.refusal.set_failed,
        &[("file", &input.file), ("said", &why.to_string())],
      ));
    }

    let value = value.strip_suffix('\n').unwrap_or(&value);
    let value = value.strip_suffix('\r').unwrap_or(value);
    let shown_rule = [("name", name), ("rule", input.rule())];

    if value.trim().is_empty() {
      return Self::refused(&mark(&INSTALL.refusal.set_empty, &shown_rule));
    }

    if input.refuses(value) {
      return Self::refused(&mark(&INSTALL.refusal.set_refused, &shown_rule));
    }

    let path = resolve(&input.file, &self.ask.data_root, &self.ask.home);
    let shown = path.display().to_string();

    if let Err(why) = write_whole(&path, &format!("{value}\n"), 0o600) {
      return Self::refused(&mark(&INSTALL.refusal.set_failed, &[("file", &shown), ("said", &why)]));
    }

    self.line(
      format!("set:{name}"),
      Status::Ok,
      mark(&INSTALL.detail.set, &[("name", name), ("file", &shown)]),
      "",
    );
    Outcome::Done
  }

  // Every repository of the index whose checkout stands with an install declaration, read without a line of its own.
  fn standing_units(index: &Path, presets: &PresetsFile) -> Vec<Unit> {
    presets
      .repository
      .iter()
      .filter_map(|entry| {
        let checkout = index.join(&entry.folder);

        if !stands(&checkout) {
          return None;
        }

        let Read::Declared(declaration) = InstallDeclaration::read(&checkout) else {
          return None;
        };
        let testbed = Repository::read(&checkout).ok().map(|repository| repository.declaration);

        Some(Unit {
          name: entry.name.clone(),
          checkout,
          declaration: *declaration,
          testbed,
        })
      })
      .collect()
  }

  // A token made anew where its file stands (docs/install.md, 「Rotating a token」): the new value written over the
  // file, every settings file and line of the install holding the old value given the new one, and every live
  // repository that reads it restarted: the one declaring it, the ones whose files took the new value, and the ones
  // whose settings name its file.
  fn rotate(&mut self, index: &Path, presets: &PresetsFile, name: &str) -> Outcome {
    let said = &INSTALL.detail;
    let units = Self::standing_units(index, presets);
    let found = units.iter().enumerate().find_map(|(at, unit)| {
      unit.declaration.token.iter().find(|token| token.name == name).map(|token| (at, token))
    });
    let Some((declaring, token)) = found else {
      return Self::refused(&mark(
        &INSTALL.refusal.no_token,
        &[("index", &index.display().to_string()), ("name", name)],
      ));
    };
    let values = Values {
      data_root: self.ask.data_root.clone(),
      home: self.ask.home.clone(),
      prefix: self.ask.prefix.clone(),
      ..Values::default()
    };
    let path = values.path(&token.file);
    let file = path.display().to_string();
    let shown = [("name", name), ("file", file.as_str())];
    let Some(old) = crate::template::read_value(&path) else {
      return Self::refused(&mark(&INSTALL.refusal.token_absent, &shown));
    };
    let step = format!("rotate:{name}");

    if self.ask.dry_run {
      self.line(step, Status::Planned, mark(&said.rotate_planned, &shown), "");
    } else {
      match fresh_value(self.machine, token) {
        Ok(new) => match write_whole(&path, &format!("{new}\n"), 0o600) {
          Ok(()) => {
            self.line(step, Status::Ok, mark(&said.rotate_done, &shown), "");
            self.carry(&values, &units, declaring, token, &old, &new);
          }
          Err(why) => self.line(
            step,
            Status::Failed,
            mark(&said.token_failed, &[("name", name), ("file", &file), ("said", &why)]),
            &INSTALL.next.mend_and_rerun,
          ),
        },
        Err(why) => self.line(
          step,
          Status::Failed,
          mark(&said.token_failed, &[("name", name), ("file", &file), ("said", &why)]),
          &INSTALL.next.mend_and_rerun,
        ),
      }

      return self.outcome();
    }

    // A dry run names the files that hold the old value and would take the new one.
    for held in Self::holding(&values, &units, &old) {
      let held = held.1.display().to_string();

      self.line(
        format!("copy:{held}"),
        Status::Planned,
        mark(&said.copy_planned, &[("name", name), ("file", &held)]),
        "",
      );
    }

    self.outcome()
  }

  // Each declared settings file and line file of the install that stands and holds the value, with its owner, then
  // each file directly in the data root's copy folders that holds it, which has no owner to restart.
  fn holding(values: &Values, units: &[Unit], value: &str) -> Vec<(Option<usize>, PathBuf)> {
    let mut files: BTreeMap<PathBuf, Option<usize>> = BTreeMap::new();

    for (at, unit) in units.iter().enumerate() {
      for settings in &unit.declaration.settings {
        files.insert(values.path(&settings.file), Some(at));
      }
    }

    for (at, unit) in units.iter().enumerate() {
      for line in &unit.declaration.line {
        files.entry(values.path(&line.file)).or_insert(Some(at));
      }
    }

    for folder in &INSTALL.token.copy_folders {
      let Ok(entries) = std::fs::read_dir(values.data_root.join(folder)) else {
        continue;
      };

      for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_file()) {
          files.entry(entry.path()).or_insert(None);
        }
      }
    }

    files
      .into_iter()
      .filter(|(file, _)| std::fs::read_to_string(file).is_ok_and(|text| text.contains(value)))
      .map(|(file, owner)| (owner, file))
      .collect()
  }

  // The new value carried into every file holding the old one, then each live repository reading it restarted.
  fn carry(
    &mut self,
    values: &Values,
    units: &[Unit],
    declaring: usize,
    token: &Token,
    old: &str,
    new: &str,
  ) {
    let said = &INSTALL.detail;
    let mut restart: BTreeMap<usize, PathBuf> = BTreeMap::new();

    restart.insert(declaring, values.path(&token.file));

    for (owner, file) in Self::holding(values, units, old) {
      let shown = file.display().to_string();
      let step = format!("copy:{shown}");
      let carried = std::fs::read_to_string(&file).map_err(|why| why.to_string()).and_then(|text| {
        let mode = std::fs::metadata(&file).map_or(0o600, |meta| meta.permissions().mode() & 0o777);

        write_whole(&file, &text.replace(old, new), mode)
      });

      match carried {
        Ok(()) => {
          self.line(
            step,
            Status::Ok,
            mark(&said.copy_done, &[("name", &token.name), ("file", &shown)]),
            "",
          );
          if let Some(owner) = owner {
            restart.insert(owner, file);
          }
        }
        Err(why) => self.line(
          step,
          Status::Failed,
          mark(&said.copy_failed, &[("name", &token.name), ("file", &shown), ("said", &why)]),
          &INSTALL.next.mend_and_rerun,
        ),
      }
    }

    // A repository whose settings name the token's file reads it there, and takes the new value once restarted.
    for (at, unit) in units.iter().enumerate() {
      let names_file = unit.declaration.settings.iter().any(|settings| settings.text.contains(&token.file))
        || unit.declaration.line.iter().any(|line| line.value.contains(&token.file));

      if names_file {
        restart.entry(at).or_insert_with(|| values.path(&token.file));
      }
    }

    for (owner, file) in restart {
      if units[owner].deployed(&self.ask) {
        self.restart(&units[owner], &file);
      }
    }
  }
}

// A path as the file system resolves it, or as given where it does not stand.
fn canonical(path: &Path) -> PathBuf {
  std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
