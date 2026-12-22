//! The install's run (docs/install.md, 「The order of a run」): each stage in order, every step read from the machine
//! first so a run that stopped is taken up again, and every step said as one line.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_core::turn::process_env;
use bmo_testbed_suite::dependents::read_registry;
use bmo_testbed_suite::quick::dependencies::{Origin, checkout_outside_paths};
use serde::{Deserialize, Serialize};

use crate::declaration::{InstallDeclaration, NeedSource, Read, Token};
use crate::line::{Line, Status};
use crate::machine::{Machine, Ran};
use crate::presets::{FILE as PRESETS_FILE, PresetsFile, Refused, Resolved};
use crate::template::{Absent, Source, Unfilled, Values, resolve};

mod hold;
mod upgrade;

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

fn mode_of(named: Option<&str>) -> u32 {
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
    }
  }

  fn line(
    &mut self,
    step: impl Into<String>,
    status: Status,
    detail: impl Into<String>,
    next: impl Into<String>,
  ) {
    let line = Line::new(step, status, detail, next);

    match status {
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
        };

        self.install(&index, &presets, state)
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

        if !state.added.contains(&repository) {
          state.added.push(repository);
        }

        self.install(&index, &presets, state)
      }
    }
  }

  // The preset resolved with what was added, or the refusal.
  fn resolved(presets: &PresetsFile, state: &State) -> Result<Resolved, Refused> {
    let mut resolved = presets.resolve(&state.preset, &state.with)?;

    for added in &state.added {
      if !resolved.units.contains(added) {
        resolved.units.push(added.clone());
      }

      resolved.clone.retain(|repository| repository != added);

      if let Some(entry) = presets.repository(added) {
        resolved.features.extend(entry.features.iter().cloned());
      }
    }

    Ok(resolved)
  }

  // Whether the artifact unpacked in a repository's folder is the one the channel names now, by its archive's
  // digest; a run continued after the channel moved takes the new one.
  fn channel_holds(&self, channel: &str, name: &str, path: &Path) -> bool {
    let held = std::fs::read_to_string(path.join(ARTIFACT_MARK))
      .ok()
      .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
      .and_then(|mark| mark["sha256"].as_str().map(str::to_owned));
    let named = self
      .machine
      .channel_file(channel, &format!("{name}.json"))
      .ok()
      .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
      .and_then(|manifest| manifest["sha256"].as_str().map(str::to_owned));

    held == named
  }

  // One repository's artifact taken from the channel: its manifest, `<name>.json`, then the archive it names, both
  // kept under the data root's `install/artifacts/`, the archive unpacked into the repository's folder with the
  // mark naming it.
  pub(crate) fn unpacked(&self, channel: &str, name: &str, path: &Path) -> Result<(), String> {
    let manifest_bytes = self.machine.channel_file(channel, &format!("{name}.json"))?;
    let manifest: serde_json::Value =
      serde_json::from_slice(&manifest_bytes).map_err(|why| why.to_string())?;
    let file = manifest["file"]
      .as_str()
      .ok_or_else(|| format!("{name}.json names no file"))?
      .to_owned();
    let commit = manifest["commit"].as_str().unwrap_or_default().to_owned();
    let kept = self.ask.data_root.join("install/artifacts");
    let archive = kept.join(&file);
    let beside = kept.join(format!("{}.json", file.trim_end_matches(".tar.zst")));

    std::fs::create_dir_all(&kept).map_err(|why| why.to_string())?;
    std::fs::write(&beside, &manifest_bytes).map_err(|why| why.to_string())?;

    // An archive kept from before is taken again only where its digest is the manifest's: the same name packed
    // again holds other bytes.
    let digest = manifest["sha256"].as_str().unwrap_or_default();
    let kept_whole = std::fs::read(&archive).is_ok_and(|bytes| {
      digest.is_empty() || format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes)) == digest
    });

    if !kept_whole {
      let bytes = self.machine.channel_file(channel, &file)?;

      std::fs::write(&archive, bytes).map_err(|why| why.to_string())?;
    }

    let ran = self.machine.unpack(&archive, path);

    if !ran.ok() {
      return Err(ran.said);
    }

    let mark_text = serde_json::json!({
      "archive": archive,
      "commit": commit,
      "version": manifest["version"],
      "sha256": manifest["sha256"],
    });

    std::fs::write(path.join(ARTIFACT_MARK), mark_text.to_string()).map_err(|why| why.to_string())
  }

  fn checkout_of(index: &Path, presets: &PresetsFile, name: &str) -> PathBuf {
    presets
      .repository(name)
      .map_or_else(|| index.join(name), |entry| index.join(&entry.folder))
  }

  fn install(&mut self, index: &Path, presets: &PresetsFile, state: State) -> Outcome {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;
    self.held.clone_from(&state.held);
    let resolved = match Self::resolved(presets, &state) {
      Ok(resolved) => resolved,
      Err(why) => return Self::refusal(why, &index.join(PRESETS_FILE)),
    };

    // 1. The preset.
    for choice in &resolved.open {
      let units = choice.units.join(", ");

      self.line(
        "preset",
        Status::NeedsInput,
        mark(&said.choice_open, &[("what", &choice.what), ("units", &units)]),
        mark(&next.choose, &[("preset", &state.preset), ("units", &units)]),
      );
    }

    if !resolved.open.is_empty() {
      return self.finish(index, None, &[]);
    }

    self.line(
      "preset",
      Status::Ok,
      mark(
        &said.preset,
        &[
          ("preset", &resolved.preset),
          ("units", &resolved.units.join(", ")),
          ("clone", &listed(&resolved.clone)),
        ],
      ),
      "",
    );

    if !self.ask.dry_run {
      let text = serde_json::to_string_pretty(&state).unwrap_or_default();

      if let Err(why) = write_whole(&self.state_path(), &text, 0o600) {
        self.line("preset", Status::Failed, why, &next.mend_and_rerun);
        return self.finish(index, None, &[]);
      }
    }

    let standing = self.checkouts(index, presets, &resolved);

    self.register(index, presets, &standing);

    if self.stops() {
      return self.finish(index, None, &[]);
    }

    let units = self.declarations(index, presets, &resolved, &standing);

    let values = self.values(index, presets, &units);

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    self.programs(index, &units);

    // What the machine's CPU is able of, said before anything is built: a program built for a feature the CPU
    // lacks ends on an illegal instruction, and the line tells that from a fault of the code.
    self.cpu(&units);

    // The repositories each unit builds against, asked in the same stage: an install that means to build a
    // repository finds out here, not an hour into its first release. One that takes every release as an artifact
    // builds nothing, so it has nothing to read.
    if !self.stops() && self.ask.artifacts.is_none() {
      for unit in &units {
        if unit.deploy_tree(&self.ask).is_none() || unit.deployed(&self.ask) {
          continue;
        }

        self.builds_against(unit);
      }
    }

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    // 5. The places and the ports.
    self.places(&units);

    let mut values = values;
    let chosen = self.ports(&units);

    for (name, number) in &chosen {
      values.named.insert(format!("port.{name}"), Source::Text(number.to_string()));
    }

    self.inputs(&values, &units);

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    self.tokens(&values, &units);

    self.databases(&units);

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    let (mut deferred, owners) = self.settings(&values, &units);

    // 10. The console features.
    self.features(presets, &resolved);

    if self.stops() {
      return self.finish(index, Some(&values), &units);
    }

    // 11. Each repository's first release and its after-steps.
    for at_unit in 0..units.len() {
      deferred = self.settle(&values, &units, &owners, deferred);

      let unit = &units[at_unit];

      if !self.deploy(unit) {
        return self.finish(index, Some(&values), &units);
      }

      if !self.after(&values, index, unit) {
        return self.finish(index, Some(&values), &units);
      }
    }

    deferred = self.settle(&values, &units, &owners, deferred);

    if !self.ask.dry_run {
      for left in &deferred {
        let (unit, file) = match left {
          Deferred::Settings { unit, at } => (unit, &units[*unit].declaration.settings[*at].file),
          Deferred::Line { unit, at } => (unit, &units[*unit].declaration.line[*at].file),
        };
        let shown = values.path(file).display().to_string();

        self.line(
          format!("settings:{shown}"),
          Status::Failed,
          mark(&said.settings_waiting, &[("file", &shown), ("waiting", &units[*unit].name)]),
          &next.mend_and_rerun,
        );
      }
    }

    // 12. The verifications.
    self.verify(&units);
    self.finish(index, Some(&values), &units)
  }

  // 2. The checkouts.
  fn checkouts(&mut self, index: &Path, presets: &PresetsFile, resolved: &Resolved) -> BTreeSet<String> {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    let mut standing: BTreeSet<String> = BTreeSet::new();

    for name in resolved.clone.iter().chain(&resolved.units) {
      let Some(entry) = presets.repository(name) else { continue };
      let path = index.join(&entry.folder);
      let shown = path.display().to_string();
      let step = format!("clone:{name}");
      let values = [("name", name.as_str()), ("url", entry.url.as_str()), ("path", shown.as_str())];

      // A unit is taken from the channel's artifact; a repository the preset only checks out, a base library or a
      // content set the channel packs no artifact of, is cloned from its address.
      let channel = self.ask.artifacts.clone().filter(|_| resolved.units.contains(name));

      if let Some(channel) = channel {
        let values = [("name", name.as_str()), ("url", channel.as_str()), ("path", shown.as_str())];

        if stands(&path) && self.channel_holds(&channel, name, &path) {
          standing.insert(name.clone());
          self.line(step, Status::Ok, mark(&said.clone_stands, &values), "");
        } else if self.ask.dry_run {
          self.line(step, Status::Planned, mark(&said.clone_planned, &values), "");
        } else {
          match self.unpacked(&channel, name, &path) {
            Ok(()) => {
              standing.insert(name.clone());
              self.line(step, Status::Ok, mark(&said.clone_made, &values), "");
            }
            Err(why) => self.line(
              step,
              Status::Failed,
              mark(&said.clone_failed, &[("name", name), ("url", &channel), ("said", &quoted(&why))]),
              &next.mend_and_rerun,
            ),
          }
        }
      } else if path.join(".git").exists() {
        if !self.ask.dry_run {
          let _ = self.machine.fetch(&path);
        }

        standing.insert(name.clone());
        self.line(step, Status::Ok, mark(&said.clone_stands, &values), "");
      } else if self.ask.dry_run {
        self.line(step, Status::Planned, mark(&said.clone_planned, &values), "");
      } else {
        let cloned = self.machine.clone_repository(&entry.url, &path);

        if cloned.ok() {
          standing.insert(name.clone());
          self.line(step, Status::Ok, mark(&said.clone_made, &values), "");
        } else {
          let said_by = quoted(&cloned.said);

          self.line(
            step,
            Status::Failed,
            mark(&said.clone_failed, &[("name", name), ("url", &entry.url), ("said", &said_by)]),
            &next.mend_and_rerun,
          );
        }
      }
    }

    standing
  }

  // 3. The declarations.
  fn declarations(
    &mut self,
    index: &Path,
    presets: &PresetsFile,
    resolved: &Resolved,
    standing: &BTreeSet<String>,
  ) -> Vec<Unit> {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    let mut units: Vec<Unit> = Vec::new();

    for name in &resolved.units {
      let checkout = Self::checkout_of(index, presets, name);
      let step = format!("declaration:{name}");

      if !standing.contains(name) {
        // A dry run's repository not cloned yet has nothing to read until it is.
        continue;
      }

      let declaration = match InstallDeclaration::read(&checkout) {
        Read::Declared(declaration) => *declaration,
        Read::Missing => {
          let file = checkout.join(crate::declaration::FILE).display().to_string();

          self.line(
            step,
            Status::Failed,
            mark(&said.declaration_missing, &[("name", name)]),
            mark(&next.read_declaration, &[("file", &file)]),
          );
          continue;
        }
        Read::Unread(why) => {
          self.line(
            step,
            Status::Failed,
            mark(&said.declaration_unread, &[("name", name), ("why", &why)]),
            &next.mend_and_rerun,
          );
          continue;
        }
      };
      let testbed = if checkout.join("testbed.toml").exists() {
        match Repository::read(&checkout) {
          Ok(repository) => Some(repository.declaration),
          Err(why) => {
            self.line(
              step,
              Status::Failed,
              mark(&said.testbed_unread, &[("name", name), ("why", &why.0)]),
              &next.mend_and_rerun,
            );
            continue;
          }
        }
      } else {
        None
      };

      self.line(
        step,
        Status::Ok,
        mark(
          &said.declaration,
          &[
            ("name", name),
            ("settings", &declaration.settings.len().to_string()),
            ("lines", &declaration.line.len().to_string()),
            ("inputs", &declaration.input.len().to_string()),
            ("after", &declaration.after.len().to_string()),
          ],
        ),
        "",
      );
      units.push(Unit {
        name: name.clone(),
        checkout,
        declaration,
        testbed,
      });
    }

    units
  }

  // 4. The programs.
  fn programs(&mut self, index: &Path, units: &[Unit]) {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    let mut asked: BTreeSet<String> = BTreeSet::new();

    for unit in units {
      for need in &unit.declaration.needs {
        let name = need.name();

        // A program only a build from source needs is no need of an install from artifacts.
        if need.build && self.ask.artifacts.is_some() {
          continue;
        }

        if !asked.insert(name.clone()) {
          continue;
        }

        let env = self.environment(Some(index), unit, &[]);
        let stands = |machine: &dyn Machine| match (&need.program, &need.check) {
          (Some(program), _) => machine.has_program(program),
          (None, Some(check)) => machine.shell(check, &unit.checkout, &env).ok(),
          (None, None) => true,
        };
        let step = format!("needs:{name}");

        if stands(self.machine) {
          self.line(step, Status::Ok, mark(&said.need_stands, &[("program", &name)]), "");
          continue;
        }

        let Some(source) = &need.source else {
          self.line(
            step,
            Status::Failed,
            mark(&said.need_missing, &[("program", &name), ("what", &need.what)]),
            mark(&next.install_program, &[("program", &name)]),
          );
          continue;
        };
        let shown = [
          ("program", name.as_str()),
          ("repository", source.repository.as_str()),
          ("rev", source.rev.as_str()),
        ];

        if self.ask.dry_run {
          self.line(step, Status::Planned, mark(&said.need_build_planned, &shown), "");
          continue;
        }

        let built = self.build_source(source, &env);

        if built.ok() && stands(self.machine) {
          self.line(step, Status::Ok, mark(&said.need_built, &shown), "");
        } else {
          let why = if built.ok() { quoted(&need.what) } else { quoted(&built.said) };

          self.line(
            step,
            Status::Failed,
            mark(&said.need_build_failed, &[shown[0], shown[1], shown[2], ("said", &why)]),
            &next.mend_and_rerun,
          );
        }
      }
    }
  }

  // 6. The inputs.
  fn inputs(&mut self, values: &Values, units: &[Unit]) {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    for unit in units {
      for input in &unit.declaration.input {
        let path = values.path(&input.file);
        let step = format!("input:{}", input.name);
        // A file holding nothing but white space gives nothing, as the template reads it.
        let given = crate::template::read_value(&path).is_some();

        if given {
          self.line(step, Status::Ok, mark(&said.input_given, &[("name", &input.name)]), "");
        } else if input.default.is_some() {
          self.line(step, Status::Ok, mark(&said.input_default, &[("name", &input.name)]), "");
        } else if input.optional {
          self.line(step, Status::Ok, mark(&said.input_optional, &[("name", &input.name)]), "");
        } else {
          self.line(
            step,
            Status::NeedsInput,
            mark(&said.input_needed, &[("what", &input.what)]),
            mark(&next.set, &[("name", &input.name)]),
          );
        }
      }
    }
  }

  // 7. The tokens.
  fn tokens(&mut self, values: &Values, units: &[Unit]) {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    for unit in units {
      for token in &unit.declaration.token {
        let path = values.path(&token.file);
        let file = path.display().to_string();
        let step = format!("token:{}", token.name);
        let shown = [("name", token.name.as_str()), ("file", file.as_str())];

        if path.exists() {
          self.line(step, Status::Ok, mark(&said.token_stands, &shown), "");
        } else if self.ask.dry_run {
          self.line(step, Status::Planned, mark(&said.token_planned, &shown), "");
        } else {
          let made =
            self
              .machine
              .random(token.bytes.unwrap_or(INSTALL.numbers.token_bytes))
              .and_then(|bytes| {
                let text = token.encoding.text(&INSTALL.token.prefix, &bytes);

                write_whole(&path, &format!("{text}\n"), 0o600)
              });

          match made {
            Ok(()) => self.line(step, Status::Ok, mark(&said.token_made, &shown), ""),
            Err(why) => self.line(
              step,
              Status::Failed,
              mark(&said.token_failed, &[("name", &token.name), ("file", &file), ("said", &why)]),
              &next.mend_and_rerun,
            ),
          }
        }
      }
    }
  }

  // 8. The databases.
  fn databases(&mut self, units: &[Unit]) {
    let said = &INSTALL.detail;
    let next = &INSTALL.next;

    let mut made: BTreeSet<String> = BTreeSet::new();

    for unit in units {
      for database in &unit.declaration.database {
        if !made.insert(database.name.clone()) {
          continue;
        }

        let step = format!("database:{}", database.name);
        let name = [("name", database.name.as_str())];

        match self.machine.database_exists(&database.name) {
          Ok(true) => self.line(step, Status::Ok, mark(&said.database_stands, &name), ""),
          Ok(false) if self.ask.dry_run => {
            self.line(step, Status::Planned, mark(&said.database_planned, &name), "")
          }
          Ok(false) => {
            let created = self.machine.create_database(&database.name);

            if created.ok() {
              self.line(step, Status::Ok, mark(&said.database_made, &name), "");
            } else {
              let why = quoted(&created.said);

              self.line(
                step,
                Status::Failed,
                mark(&said.database_failed, &[("name", &database.name), ("said", &why)]),
                &next.mend_and_rerun,
              );
            }
          }
          Err(why) => {
            let why = quoted(&why);

            self.line(
              step,
              Status::Failed,
              mark(&said.database_failed, &[("name", &database.name), ("said", &why)]),
              &next.mend_and_rerun,
            );
          }
        }
      }
    }
  }

  // 9. The settings and the lines.
  fn settings(&mut self, values: &Values, units: &[Unit]) -> (Vec<Deferred>, BTreeMap<PathBuf, usize>) {
    let mut deferred: Vec<Deferred> = Vec::new();
    let mut owners: BTreeMap<PathBuf, usize> = BTreeMap::new();

    for (at_unit, unit) in units.iter().enumerate() {
      for settings in &unit.declaration.settings {
        owners.insert(values.path(&settings.file), at_unit);
      }
    }

    let mut changed: BTreeMap<usize, PathBuf> = BTreeMap::new();

    for (at_unit, unit) in units.iter().enumerate() {
      for at in 0..unit.declaration.settings.len() {
        match self.write_settings(values, unit, at) {
          Wrote::Waiting => deferred.push(Deferred::Settings { unit: at_unit, at }),
          Wrote::Now => {
            changed.insert(at_unit, values.path(&unit.declaration.settings[at].file));
          }
          Wrote::Settled => {}
        }
      }
    }

    for (at_unit, unit) in units.iter().enumerate() {
      for at in 0..unit.declaration.line.len() {
        match self.write_line(values, unit, at) {
          Wrote::Waiting => deferred.push(Deferred::Line { unit: at_unit, at }),
          Wrote::Now => {
            let file = values.path(&unit.declaration.line[at].file);

            changed.insert(owners.get(&file).copied().unwrap_or(at_unit), file);
          }
          Wrote::Settled => {}
        }
      }
    }

    // A repository live already whose settings were written now is restarted onto them.
    for (owner, file) in changed {
      if units[owner].deployed(&self.ask) {
        self.restart(&units[owner], &file);
      }
    }

    (deferred, owners)
  }

  // Every checkout the install holds named in the machine's registry of checkouts (docs/suite.md, 「The dependents
  // of a major change」), which the set's later deployments read: the hosted deploy tool finds a repository's
  // checkout there, and a deployment's gate the repository holding the shared versions.
  fn register(&mut self, index: &Path, presets: &PresetsFile, standing: &BTreeSet<String>) {
    let said = &INSTALL.detail;
    let env = process_env();
    let registry = self.ask.checkouts.clone();
    let file = registry.display().to_string();
    let step = "checkouts".to_owned();
    let failed = |run: &mut Self, why: String| {
      run.line(
        step.clone(),
        Status::Failed,
        mark(&said.checkouts_failed, &[("file", &file), ("said", &why)]),
        &INSTALL.next.mend_and_rerun,
      );
    };
    let listed: Vec<PathBuf> = match read_registry(&registry, &env) {
      Ok(listed) => listed.iter().map(|path| canonical(path)).collect(),
      Err(fault) => return failed(self, fault.why),
    };
    let missing: Vec<PathBuf> = standing
      .iter()
      .filter_map(|name| presets.repository(name))
      .map(|entry| canonical(&index.join(&entry.folder)))
      .filter(|path| !listed.contains(path))
      .collect();
    let count = missing.len().to_string();
    let values = [("file", file.as_str()), ("count", count.as_str())];

    if missing.is_empty() {
      self.line(step, Status::Ok, mark(&said.checkouts_stand, &values), "");
      return;
    }

    if self.ask.dry_run {
      self.line(step, Status::Planned, mark(&said.checkouts_planned, &values), "");
      return;
    }

    // Laid onto the registry as it reads, every line of it kept.
    let text = std::fs::read_to_string(&registry).unwrap_or_default();
    let mut document: toml_edit::DocumentMut = match text.parse() {
      Ok(document) => document,
      Err(error) => return failed(self, error.to_string()),
    };
    let tables = document
      .entry("checkout")
      .or_insert_with(|| toml_edit::Item::ArrayOfTables(toml_edit::ArrayOfTables::new()));
    let Some(tables) = tables.as_array_of_tables_mut() else {
      return failed(self, "its `checkout` is not a list of tables".to_owned());
    };

    for path in &missing {
      let mut table = toml_edit::Table::new();

      table.insert("path", toml_edit::value(path.display().to_string()));
      tables.push(table);
    }

    let text = document.to_string();
    let written = registry
      .parent()
      .map_or(Ok(()), std::fs::create_dir_all)
      .and_then(|()| std::fs::write(&registry, text));

    match written {
      Ok(()) => self.line(step, Status::Ok, mark(&said.checkouts_made, &values), ""),
      Err(error) => failed(self, error.to_string()),
    }
  }

  // Every repository's deploy root and data root under the install prefix, so a packager that names one finds the
  // whole install there; one that stands elsewhere is said, never moved.
  fn places(&mut self, units: &[Unit]) {
    let said = &INSTALL.detail;
    let prefix = self.ask.prefix.display().to_string();

    for unit in units {
      let Some(deploy) = unit.testbed.as_ref().map(|testbed| &testbed.deploy) else {
        continue;
      };
      let named = [deploy.root.as_ref(), deploy.data_root.as_ref()];

      for place in named.into_iter().flatten() {
        let path = resolve(&place.to_string_lossy(), &unit.checkout, &self.ask.home);

        if !path.starts_with(&self.ask.prefix) && !path.starts_with(&self.ask.data_root) {
          let shown = path.display().to_string();

          self.line(
            format!("place:{}", unit.name),
            Status::Failed,
            mark(&said.place_outside, &[("name", &unit.name), ("place", &shown), ("prefix", &prefix)]),
            &INSTALL.next.mend_and_rerun,
          );
        }
      }
    }
  }

  // Each declared port, or where it is taken and its repository is not live, the next free one; the choices kept
  // under the data root, so every run and every packager reads the same numbers.
  fn ports(&mut self, units: &[Unit]) -> BTreeMap<String, u16> {
    let said = &INSTALL.detail;
    let path = self.ask.data_root.join(PORTS_FILE);
    let mut recorded: BTreeMap<String, u16> = std::fs::read_to_string(&path)
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default();
    let mut taken: BTreeMap<u16, String> =
      recorded.iter().map(|(name, number)| (*number, name.clone())).collect();
    let mut changed = false;

    for unit in units {
      for port in &unit.declaration.port {
        let step = format!("port:{}", port.name);

        if let Some(number) = recorded.get(&port.name) {
          let number = number.to_string();

          self.line(
            step,
            Status::Ok,
            mark(&said.port_kept, &[("name", &port.name), ("number", &number)]),
            "",
          );
          continue;
        }

        let live = unit.deployed(&self.ask);
        let free = |number: u16, taken: &BTreeMap<u16, String>, machine: &dyn Machine| {
          !taken.contains_key(&number) && (live || machine.port_free(number))
        };
        let found = (0..PORT_TRIES)
          .filter_map(|step| port.number.checked_add(step))
          .find(|number| free(*number, &taken, self.machine));

        let Some(number) = found else {
          let number = port.number.to_string();

          self.line(
            step,
            Status::Failed,
            mark(&said.port_taken, &[("name", &port.name), ("number", &number)]),
            &INSTALL.next.mend_and_rerun,
          );
          continue;
        };
        let shown = number.to_string();
        let detail = if number == port.number {
          mark(&said.port_free, &[("name", &port.name), ("number", &shown)])
        } else {
          mark(
            &said.port_moved,
            &[("name", &port.name), ("number", &shown), ("declared", &port.number.to_string())],
          )
        };

        taken.insert(number, port.name.clone());
        recorded.insert(port.name.clone(), number);
        changed = true;
        self.line(step, if self.ask.dry_run { Status::Planned } else { Status::Ok }, detail, "");
      }
    }

    if changed && !self.ask.dry_run {
      let text = serde_json::to_string_pretty(&recorded).unwrap_or_default();

      if let Err(why) = write_whole(&path, &text, 0o644) {
        let shown = path.display().to_string();

        self.line(
          "ports",
          Status::Failed,
          mark(&said.settings_failed, &[("file", &shown), ("said", &why)]),
          &INSTALL.next.mend_and_rerun,
        );
      }
    }

    recorded
  }

  // The values every template of the install reaches; a name declared twice is a failed step.
  fn values(&mut self, index: &Path, presets: &PresetsFile, units: &[Unit]) -> Values {
    let mut values = Values {
      data_root: self.ask.data_root.clone(),
      home: self.ask.home.clone(),
      prefix: self.ask.prefix.clone(),
      ..Values::default()
    };
    let mut declared_by: BTreeMap<String, String> = BTreeMap::new();
    let planned =
      |name: &str, dry: bool| if dry { Absent::Planned(name.to_owned()) } else { Absent::Missing };

    for (name, text) in [
      ("data_root", self.ask.data_root.display().to_string()),
      ("home", self.ask.home.display().to_string()),
      ("index", index.display().to_string()),
      ("user", self.ask.user.clone()),
      ("prefix", self.ask.prefix.display().to_string()),
      ("postgres.host", self.ask.services.postgres_host.clone()),
      ("postgres.port", self.ask.services.postgres_port.clone()),
      ("valkey.url", self.ask.services.valkey.clone()),
    ] {
      values.named.insert(name.to_owned(), Source::Text(text));
    }

    for entry in &presets.repository {
      values.named.insert(
        format!("checkout.{}", entry.name),
        Source::Text(index.join(&entry.folder).display().to_string()),
      );
    }

    for unit in units {
      let declared = &unit.declaration;
      let mut add = |name: String, source: Source, this: &mut Self| {
        if let Some(first) = declared_by.get(&name) {
          let first = first.clone();

          this.line(
            format!("declaration:{}", unit.name),
            Status::Failed,
            mark(
              &INSTALL.detail.name_twice,
              &[("name", &name), ("first", &first), ("second", &unit.name)],
            ),
            &INSTALL.next.mend_and_rerun,
          );
          return;
        }

        declared_by.insert(name.clone(), unit.name.clone());
        values.named.insert(name, source);
      };

      for token in &declared.token {
        let path = resolve(&token.file, &self.ask.data_root, &self.ask.home);

        add(
          format!("token.{}", token.name),
          Source::File {
            path,
            absent: planned(&token.name, self.ask.dry_run),
          },
          self,
        );
      }

      for port in &declared.port {
        add(format!("port.{}", port.name), Source::Text(port.number.to_string()), self);
      }

      for input in &declared.input {
        let path = resolve(&input.file, &self.ask.data_root, &self.ask.home);
        let absent = match (&input.default, input.optional) {
          (Some(default), _) => Absent::Text(default.clone()),
          (None, true) => Absent::Text(String::new()),
          (None, false) => planned(&input.name, self.ask.dry_run),
        };

        add(format!("input.{}", input.name), Source::File { path, absent }, self);
      }

      for value in &declared.value {
        add(format!("value.{}", value.name), Source::Template(value.value.clone()), self);
      }
    }

    values
  }

  // A settings file written where it does not stand.
  fn write_settings(&mut self, values: &Values, unit: &Unit, at: usize) -> Wrote {
    let said = &INSTALL.detail;
    let settings = &unit.declaration.settings[at];
    let path = values.path(&settings.file);
    let shown = path.display().to_string();
    let step = format!("settings:{shown}");

    if path.exists() {
      self.line(step, Status::Ok, mark(&said.settings_stands, &[("file", &shown)]), "");
      return Wrote::Settled;
    }

    match values.fill(&settings.text) {
      Ok(_) if self.ask.dry_run => {
        self.line(step, Status::Planned, mark(&said.settings_planned, &[("file", &shown)]), "")
      }
      Ok(text) => match write_whole(&path, &text, mode_of(settings.mode.as_deref())) {
        Ok(()) => {
          self.line(step, Status::Ok, mark(&said.settings_written, &[("file", &shown)]), "");
          return Wrote::Now;
        }
        Err(why) => self.line(
          step,
          Status::Failed,
          mark(&said.settings_failed, &[("file", &shown), ("said", &why)]),
          &INSTALL.next.mend_and_rerun,
        ),
      },
      Err(Unfilled::Waiting(waiting)) => {
        self.line(
          step,
          Status::Planned,
          mark(&said.settings_waiting, &[("file", &shown), ("waiting", &waiting)]),
          "",
        );
        return Wrote::Waiting;
      }
      Err(Unfilled::Unknown(name)) => self.line(
        step,
        Status::Failed,
        mark(&said.settings_unknown, &[("file", &shown), ("name", &name)]),
        &INSTALL.next.mend_and_rerun,
      ),
      Err(Unfilled::Open) => self.line(
        step,
        Status::Failed,
        mark(&said.settings_unknown, &[("file", &shown), ("name", "{{")]),
        &INSTALL.next.mend_and_rerun,
      ),
    }

    Wrote::Settled
  }

  // A line added to its file where the file holds no line of its key. It waits for its file, which its owner's
  // settings write, or for a file a service makes.
  fn write_line(&mut self, values: &Values, unit: &Unit, at: usize) -> Wrote {
    let said = &INSTALL.detail;
    let line = &unit.declaration.line[at];
    let path = values.path(&line.file);
    let shown = path.display().to_string();
    let step = format!("line:{shown}:{}", line.key);
    let named = [("key", line.key.as_str()), ("file", shown.as_str())];

    if holds_key(&path, &line.key) {
      self.line(step, Status::Ok, mark(&said.line_stands, &named), "");
      return Wrote::Settled;
    }

    let filled = values.fill(&line.value);

    if self.ask.dry_run {
      return match filled {
        Err(Unfilled::Unknown(name)) => {
          self.line(
            step,
            Status::Failed,
            mark(&said.settings_unknown, &[("file", &shown), ("name", &name)]),
            &INSTALL.next.mend_and_rerun,
          );
          Wrote::Settled
        }
        _ => {
          self.line(step, Status::Planned, mark(&said.line_planned, &named), "");
          Wrote::Settled
        }
      };
    }

    if !path.exists() {
      self.line(
        step,
        Status::Planned,
        mark(&said.line_waiting, &[("key", &line.key), ("file", &shown), ("waiting", &shown)]),
        "",
      );
      return Wrote::Waiting;
    }

    match filled {
      Ok(value) => {
        let appended = std::fs::read_to_string(&path).map_err(|why| why.to_string()).and_then(|before| {
          let joiner = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
          let mode =
            std::fs::metadata(&path).map(|meta| meta.permissions().mode() & 0o777).unwrap_or(0o600);

          write_whole(&path, &format!("{before}{joiner}{}={value}\n", line.key), mode)
        });

        match appended {
          Ok(()) => {
            self.line(step, Status::Ok, mark(&said.line_added, &named), "");
            Wrote::Now
          }
          Err(why) => {
            self.line(
              step,
              Status::Failed,
              mark(&said.settings_failed, &[("file", &shown), ("said", &why)]),
              &INSTALL.next.mend_and_rerun,
            );
            Wrote::Settled
          }
        }
      }
      Err(Unfilled::Waiting(waiting)) => {
        self.line(
          step,
          Status::Planned,
          mark(&said.line_waiting, &[("key", &line.key), ("file", &shown), ("waiting", &waiting)]),
          "",
        );
        Wrote::Waiting
      }
      Err(Unfilled::Unknown(name)) => {
        self.line(
          step,
          Status::Failed,
          mark(&said.settings_unknown, &[("file", &shown), ("name", &name)]),
          &INSTALL.next.mend_and_rerun,
        );
        Wrote::Settled
      }
      Err(Unfilled::Open) => {
        self.line(
          step,
          Status::Failed,
          mark(&said.settings_unknown, &[("file", &shown), ("name", "{{")]),
          &INSTALL.next.mend_and_rerun,
        );
        Wrote::Settled
      }
    }
  }

  // What was put off, written where it now can be; a repository live already whose file changed is restarted.
  // What still waits is handed back.
  fn settle(
    &mut self,
    values: &Values,
    units: &[Unit],
    owners: &BTreeMap<PathBuf, usize>,
    deferred: Vec<Deferred>,
  ) -> Vec<Deferred> {
    if self.ask.dry_run {
      return deferred;
    }

    let mut left = Vec::new();
    let mut restart: BTreeMap<usize, PathBuf> = BTreeMap::new();

    for item in deferred {
      let (unit, file, written) = match &item {
        Deferred::Settings { unit, at } => {
          let file = values.path(&units[*unit].declaration.settings[*at].file);
          let stood = file.exists();

          (*unit, file, !stood && self.settle_settings(values, &units[*unit], *at) == Wrote::Now)
        }
        Deferred::Line { unit, at } => {
          let file = values.path(&units[*unit].declaration.line[*at].file);

          (*unit, file, self.settle_line(values, &units[*unit], *at) == Wrote::Now)
        }
      };

      if !written {
        // An item that settled without being written, a failure said on its own line, is not kept waiting.
        let still = match &item {
          Deferred::Settings { unit, at } => {
            matches!(values.fill(&units[*unit].declaration.settings[*at].text), Err(Unfilled::Waiting(_)))
          }
          Deferred::Line { unit, at } => {
            let line = &units[*unit].declaration.line[*at];

            !values.path(&line.file).exists()
              || matches!(values.fill(&line.value), Err(Unfilled::Waiting(_)))
          }
        };

        if still {
          left.push(item);
        }

        continue;
      }

      let owner = owners.get(&file).copied().unwrap_or(unit);

      if units[owner].deployed(&self.ask) {
        restart.insert(owner, file);
      }
    }

    for (owner, file) in restart {
      self.restart(&units[owner], &file);
    }

    left
  }

  // A deferred settings file written once what it waits for stands; false while it still waits.
  fn settle_settings(&mut self, values: &Values, unit: &Unit, at: usize) -> Wrote {
    let settings = &unit.declaration.settings[at];

    if matches!(values.fill(&settings.text), Err(Unfilled::Waiting(_))) {
      return Wrote::Waiting;
    }

    self.write_settings(values, unit, at)
  }

  fn settle_line(&mut self, values: &Values, unit: &Unit, at: usize) -> Wrote {
    let line = &unit.declaration.line[at];

    if !values.path(&line.file).exists() || matches!(values.fill(&line.value), Err(Unfilled::Waiting(_))) {
      return Wrote::Waiting;
    }

    self.write_line(values, unit, at)
  }

  fn restart(&mut self, unit: &Unit, file: &Path) {
    let said = &INSTALL.detail;
    let shown = file.display().to_string();
    let step = format!("restart:{}", unit.name);
    let named = [("name", unit.name.as_str()), ("file", shown.as_str())];

    let Some(command) = &unit.declaration.restart else {
      self.line(step, Status::Failed, mark(&said.restart_none, &named), &INSTALL.next.mend_and_rerun);
      return;
    };
    let ran = self.machine.shell(command, &unit.checkout, &self.environment(None, unit, &[]));

    if ran.ok() {
      self.line(step, Status::Ok, mark(&said.restart_done, &named), "");
    } else {
      let why = quoted(&ran.said);

      self.line(
        step,
        Status::Failed,
        mark(&said.restart_failed, &[("name", &unit.name), ("file", &shown), ("said", &why)]),
        &INSTALL.next.mend_and_rerun,
      );
    }
  }

  fn features(&mut self, presets: &PresetsFile, resolved: &Resolved) {
    let said = &INSTALL.detail;
    let path = self.ask.data_root.join(FEATURES_FILE);
    let shown = path.display().to_string();
    let every = presets.every_feature();
    let mut text =
      String::from("# The console's own features this install shows, written by the install verb.\n");
    let mut listed = Vec::new();

    for feature in &every {
      let on = resolved.features.contains(feature);

      text.push_str(&format!("{feature} = {on}\n"));
      listed.push(format!("{feature} {}", if on { "on" } else { "off" }));
    }

    let listed = listed.join(", ");
    let step = "console-features";

    if std::fs::read_to_string(&path).is_ok_and(|before| before == text) {
      self.line(step, Status::Ok, mark(&said.features_stands, &[("file", &shown)]), "");
    } else if self.ask.dry_run {
      self.line(
        step,
        Status::Planned,
        mark(&said.features_planned, &[("file", &shown), ("features", &listed)]),
        "",
      );
    } else {
      match write_whole(&path, &text, 0o644) {
        Ok(()) => self.line(
          step,
          Status::Ok,
          mark(&said.features_written, &[("file", &shown), ("features", &listed)]),
          "",
        ),
        Err(why) => self.line(
          step,
          Status::Failed,
          mark(&said.settings_failed, &[("file", &shown), ("said", &why)]),
          &INSTALL.next.mend_and_rerun,
        ),
      }
    }
  }

  // The repository's first release; false where the run stops here.
  /// What the machine's CPU is able of, and every feature a unit's declaration says it needs: asked before
  /// anything is built, since a program that assumed a feature this CPU lacks ends on an illegal instruction
  /// hours later. Where the machine names no features at all nothing is refused, as it told us nothing.
  fn cpu(&mut self, units: &[Unit]) {
    let said = &INSTALL.detail;
    let held = self.machine.cpu_features();

    if held.is_empty() {
      self.line("machine:cpu", Status::Ok, said.cpu_unnamed.clone(), "");
      return;
    }

    let holds = |feature: &str| held.iter().any(|one| one == feature);
    let reported: Vec<String> =
      INSTALL.machine.reported_features.iter().filter(|named| holds(named)).cloned().collect();
    let line = if reported.is_empty() {
      mark(&said.cpu_holds_none, &[("features", &listed(&INSTALL.machine.reported_features))])
    } else {
      mark(&said.cpu_holds, &[("features", &listed(&reported))])
    };

    self.line("machine:cpu", Status::Ok, line, "");

    let mut asked = BTreeSet::new();

    for unit in units {
      for need in &unit.declaration.cpu {
        // A feature only a build from source needs is no need of an install from artifacts.
        if need.build && self.ask.artifacts.is_some() {
          continue;
        }

        if !asked.insert(need.feature.clone()) {
          continue;
        }

        let step = format!("cpu:{}", need.feature);

        if holds(&need.feature) {
          self.line(
            step,
            Status::Ok,
            mark(
              &said.cpu_needed_stands,
              &[("name", unit.name.as_str()), ("feature", need.feature.as_str())],
            ),
            "",
          );
          continue;
        }

        self.line(
          step,
          Status::Failed,
          mark(
            &said.cpu_needed_lacks,
            &[
              ("name", unit.name.as_str()),
              ("feature", need.feature.as_str()),
              ("what", need.what.as_str()),
            ],
          ),
          mark(&INSTALL.next.cpu_missing, &[("feature", need.feature.as_str())]),
        );
      }
    }
  }

  /// The repositories a unit's manifests name by a path leading outside its own checkout: the sibling checkouts
  /// its build reads, each asked once whether it stands. A preset's `clone` list is what puts them in place, so
  /// one the preset carries no repository the build reads leaves the run here rather than in its first release.
  fn builds_against(&mut self, unit: &Unit) {
    let said = &INSTALL.detail;
    let step = format!("builds-against:{}", unit.name);
    let (mut asked, mut standing) = (BTreeSet::new(), 0);
    let mut missing = Vec::new();

    for one in checkout_outside_paths(&unit.checkout) {
      // A path naming the home directory leads where only the machine can say, so it is asked of no preset.
      let Origin::Outside(named) = &one.origin else {
        continue;
      };

      if named.starts_with('~') {
        continue;
      }

      let folder = one.manifest.rsplit_once('/').map_or(Path::new("."), |(folder, _)| Path::new(folder));
      let looks = if named.starts_with('/') {
        PathBuf::from(named)
      } else {
        canonical(&unit.checkout.join(folder).join(named))
      };

      if !asked.insert(looks.display().to_string()) {
        continue;
      }

      if looks.exists() {
        standing += 1;
        continue;
      }

      missing.push((one.manifest.clone(), named.clone(), looks));
    }

    if missing.is_empty() {
      let detail = if standing == 0 {
        mark(&said.builds_none, &[("name", &unit.name)])
      } else {
        mark(&said.builds_stands, &[("name", unit.name.as_str())])
      };

      self.line(step, Status::Ok, detail, "");
      return;
    }

    for (manifest, named, looks) in missing {
      let where_ = looks.display().to_string();

      self.line(
        step.clone(),
        Status::Failed,
        mark(
          &said.builds_missing,
          &[
            ("name", unit.name.as_str()),
            ("manifest", &manifest),
            ("path", &named),
            ("where", &where_),
          ],
        ),
        mark(&INSTALL.next.builds_against, &[("where", &where_)]),
      );
    }
  }

  /// What the deployment's own progress record says of its run of this commit: its outcome and the reason beside
  /// it, none where no record stands, where it names another commit, or where its run never ended.
  fn deployment_ended(&self, unit: &Unit, commit: &str) -> Option<String> {
    let root = unit.deploy_root(&self.ask)?;
    let text = std::fs::read_to_string(root.join(DEPLOY_PROGRESS)).ok()?;
    let record: serde_json::Value = serde_json::from_str(&text).ok()?;

    if record.get("commit").and_then(serde_json::Value::as_str) != Some(commit) {
      return None;
    }

    let ending = record.get("ending")?;
    let outcome = ending.get("outcome").and_then(serde_json::Value::as_str)?;
    let why = ending
      .get("why")
      .and_then(serde_json::Value::as_str)
      .filter(|said| !said.trim().is_empty());

    Some(match why {
      Some(why) => mark(&INSTALL.detail.deploy_ended, &[("outcome", outcome), ("said", &quoted(why))]),
      None => mark(&INSTALL.detail.deploy_ended_only, &[("outcome", outcome)]),
    })
  }

  /// Why a deployment did not go live: what the deploy command said where it failed, else what the deployment
  /// said of itself, else that the record names another commit or none.
  fn deploy_said(&self, unit: &Unit, commit: &str, ran: &Ran, recorded: Option<String>) -> String {
    if !ran.ok() {
      return quoted(&ran.said);
    }

    if let Some(ended) = self.deployment_ended(unit, commit) {
      return ended;
    }

    recorded.map_or_else(
      || INSTALL.detail.deploy_no_record.clone(),
      |live| mark(&INSTALL.detail.deploy_other_record, &[("live", &live)]),
    )
  }

  fn deploy(&mut self, unit: &Unit) -> bool {
    let said = &INSTALL.detail;
    let step = format!("deploy:{}", unit.name);
    let name = [("name", unit.name.as_str())];

    if unit.deploy_tree(&self.ask).is_none() {
      self.line(step, Status::Ok, mark(&said.deploy_none, &name), "");
      return true;
    }

    // A held repository's live release stands as it is, whatever the run would put live in its place.
    if self.held.contains(&unit.name) && unit.deployed(&self.ask) {
      let live = unit.live_commit(&self.ask).unwrap_or_default();

      self.line(
        step,
        Status::Ok,
        mark(&said.deploy_held, &[("name", &unit.name), ("commit", &live)]),
        "",
      );
      return true;
    }

    // An install from a channel puts the artifact it fetched live: a tree left by a release that did not come
    // up, or by an older artifact, is deployed over.
    let fetched = artifact_of(&unit.checkout).map(|(_, commit)| commit);
    if unit.deployed(&self.ask)
      && fetched.is_none_or(|commit| unit.live_commit(&self.ask).as_deref() == Some(commit.as_str()))
    {
      self.line(step, Status::Ok, mark(&said.deploy_live, &name), "");
      return true;
    }

    let main = unit
      .testbed
      .as_ref()
      .map_or_else(|| "main".to_owned(), |testbed| testbed.check.main.clone());

    if self.ask.dry_run {
      self.line(
        step,
        Status::Planned,
        mark(&said.deploy_planned, &[("name", &unit.name), ("main", &main)]),
        "",
      );
      return true;
    }

    // The deployment refuses a data root that does not stand; on a fresh machine nothing made it yet.
    if let Some(data_root) = unit.data_root(&self.ask)
      && let Err(error) = std::fs::create_dir_all(&data_root)
    {
      let why = format!("its data root {} could not be made: {error}", data_root.display());

      self.line(
        step,
        Status::Failed,
        mark(&said.deploy_failed, &[("name", &unit.name), ("said", &why)]),
        &INSTALL.next.mend_and_rerun,
      );
      return false;
    }

    let from_artifact = artifact_of(&unit.checkout);
    let Some(commit) = from_artifact
      .as_ref()
      .map(|(_, commit)| commit.clone())
      .or_else(|| self.machine.main_head(&unit.checkout, &main))
    else {
      let why = format!("origin/{main} does not resolve");

      self.line(
        step,
        Status::Failed,
        mark(&said.deploy_failed, &[("name", &unit.name), ("said", &why)]),
        &INSTALL.next.mend_and_rerun,
      );
      return false;
    };
    let message = format!("The first install of {}", unit.name);
    let (ran, deployment) = match &from_artifact {
      Some((archive, _)) => (self.machine.deploy_artifact(archive, &message), None),
      None => self.machine.deploy(&unit.checkout, &commit, &message),
    };
    let recorded = unit
      .deploy_root(&self.ask)
      .and_then(|root| std::fs::read_to_string(root.join("deployed.json")).ok())
      .and_then(|text| {
        serde_json::from_str::<serde_json::Value>(&text)
          .ok()?
          .get("commit")?
          .as_str()
          .map(str::to_owned)
      });
    let next = deployment.as_ref().map_or_else(
      || INSTALL.next.mend_and_rerun.clone(),
      |unit| mark(&INSTALL.next.journal, &[("unit", unit)]),
    );

    if ran.ok() && recorded.as_deref() == Some(commit.as_str()) && unit.deployed(&self.ask) {
      self.line(
        step,
        Status::Ok,
        mark(&said.deploy_done, &[("name", &unit.name), ("commit", &commit)]),
        "",
      );
      return true;
    }

    let why = self.deploy_said(unit, &commit, &ran, recorded);

    self.line(
      step,
      Status::Failed,
      mark(&said.deploy_failed, &[("name", &unit.name), ("said", &why)]),
      next,
    );
    false
  }

  /// A missing program's source cloned, or fetched where its clone stands, moved onto its revision and built; what
  /// the first step that did not succeed said.
  fn build_source(&self, source: &NeedSource, env: &[(String, String)]) -> Ran {
    let clone = self.ask.data_root.join(SOURCES_DIR).join(&source.name);
    let reached = if clone.join(".git").exists() {
      self.machine.fetch(&clone)
    } else {
      self.machine.clone_repository(&source.repository, &clone)
    };

    if !reached.ok() {
      return reached;
    }

    let moved = self.machine.check_out(&clone, &source.rev);

    if !moved.ok() {
      return moved;
    }

    self.machine.shell(&source.build, &clone, env)
  }

  // The environment a need's check, a source's build, an after-step, a restart or a verification is run with.
  fn environment(
    &self,
    index: Option<&Path>,
    _unit: &Unit,
    inputs: &[(String, PathBuf)],
  ) -> Vec<(String, String)> {
    // The PostgreSQL the install made its databases on, so a step's own psql reaches that server and never another
    // one the machine also runs.
    let mut env = vec![
      ("BMO_DATA_DIR".to_owned(), self.ask.data_root.display().to_string()),
      ("BMO_INSTALL_PREFIX".to_owned(), self.ask.prefix.display().to_string()),
      ("PGHOST".to_owned(), self.ask.services.postgres_host.clone()),
      ("PGPORT".to_owned(), self.ask.services.postgres_port.clone()),
    ];

    // The account's name, which a database client takes for its role, where the install's own environment lacks
    // it, as a container's command does.
    if !self.ask.user.is_empty() {
      env.push(("USER".to_owned(), self.ask.user.clone()));
      env.push(("LOGNAME".to_owned(), self.ask.user.clone()));
    }

    if let Some(index) = index {
      env.push(("BMO_INSTALL_INDEX".to_owned(), index.display().to_string()));
    }

    for (name, path) in inputs {
      env.push((input_variable(name), path.display().to_string()));
    }

    env
  }

  // The repository's after-steps; false where one failed and the run stops.
  fn after(&mut self, values: &Values, index: &Path, unit: &Unit) -> bool {
    let said = &INSTALL.detail;

    for after in &unit.declaration.after {
      let step = format!("after:{}:{}", unit.name, after.id);
      let id = [("id", after.id.as_str())];
      let inputs: Vec<(String, PathBuf)> = after
        .inputs
        .iter()
        .map(|name| {
          let path = match values.named.get(&format!("input.{name}")) {
            Some(Source::File { path, .. }) => path.clone(),
            _ => PathBuf::new(),
          };

          (name.clone(), path)
        })
        .collect();
      let env = self.environment(Some(index), unit, &inputs);

      // A dry run asks no step's check either, since a check reaches the services it would set up.
      if self.ask.dry_run {
        self.line(step, Status::Planned, mark(&said.after_planned, &id), "");
        continue;
      }

      if let Some(done) = &after.done
        && self.machine.shell(done, &unit.checkout, &env).ok()
      {
        self.line(step, Status::Ok, mark(&said.after_done, &id), "");
        continue;
      }

      let ran: Ran = self.machine.shell(&after.run, &unit.checkout, &env);

      if ran.ok() {
        self.line(step, Status::Ok, mark(&said.after_ran, &id), "");
      } else {
        let why = quoted(&ran.said);

        self.line(
          step,
          Status::Failed,
          mark(
            &said.after_failed,
            &[("id", &after.id), ("code", &ran.code.to_string()), ("said", &why)],
          ),
          &INSTALL.next.mend_and_rerun,
        );
        return false;
      }
    }

    true
  }

  fn verify(&mut self, units: &[Unit]) {
    let said = &INSTALL.detail;

    for unit in units {
      let step = format!("verify:{}", unit.name);
      let name = [("name", unit.name.as_str())];

      if let Some(tree) = unit.deploy_tree(&self.ask) {
        let health = unit.testbed.as_ref().and_then(|testbed| testbed.deploy.health.clone());

        match health {
          _ if self.ask.dry_run => {}
          None => self.line(step.clone(), Status::Ok, mark(&said.health_none, &name), ""),
          Some(health) => {
            let dir = if tree.exists() { tree.clone() } else { unit.checkout.clone() };
            let ran = self.machine.shell(&health, &dir, &self.environment(None, unit, &[]));

            if ran.ok() {
              self.line(step.clone(), Status::Ok, mark(&said.health_ok, &name), "");
            } else {
              let why = quoted(&ran.said);

              self.line(
                step.clone(),
                Status::Failed,
                mark(&said.health_failed, &[("name", &unit.name), ("said", &why)]),
                &INSTALL.next.mend_and_rerun,
              );
            }
          }
        }
      }

      for verify in &unit.declaration.verify {
        let step = format!("verify:{}:{}", unit.name, verify.id);

        if self.ask.dry_run {
          self.line(
            step,
            Status::Planned,
            mark(&said.verify_planned, &[("id", &verify.id), ("what", &verify.what)]),
            "",
          );
          continue;
        }

        let ran = self.machine.shell(&verify.run, &unit.checkout, &self.environment(None, unit, &[]));

        if ran.ok() {
          self.line(
            step,
            Status::Ok,
            mark(&said.verify_ok, &[("id", &verify.id), ("what", &verify.what)]),
            "",
          );
        } else {
          let why = quoted(&ran.said);

          self.line(
            step,
            Status::Failed,
            mark(&said.verify_failed, &[("id", &verify.id), ("what", &verify.what), ("said", &why)]),
            &INSTALL.next.mend_and_rerun,
          );
        }
      }
    }
  }

  // The last line, and the run's outcome.
  fn finish(&mut self, _index: &Path, values: Option<&Values>, units: &[Unit]) -> Outcome {
    let said = &INSTALL.detail;
    let count = units.len().to_string();
    let address = values.and_then(|values| {
      units
        .iter()
        .find_map(|unit| unit.declaration.report.as_ref())
        .and_then(|report| values.fill(report).ok())
    });

    if let Some(step) = self.failed.clone() {
      (self.say)(&Line::new(
        "done",
        Status::Failed,
        mark(&said.done_failed, &[("step", &step)]),
        &INSTALL.next.mend_and_rerun,
      ));
    } else if self.waiting > 0 {
      let waiting = self.waiting.to_string();

      (self.say)(&Line::new(
        "done",
        Status::NeedsInput,
        mark(&said.done_waiting, &[("count", &waiting)]),
        "",
      ));
    } else if self.ask.dry_run {
      (self.say)(&Line::new("done", Status::Planned, mark(&said.done_planned, &[("count", &count)]), ""));
    } else {
      let next =
        address.map_or_else(String::new, |address| mark(&INSTALL.next.open, &[("address", &address)]));

      (self.say)(&Line::new("done", Status::Ok, mark(&said.done, &[("count", &count)]), next));
    }

    self.outcome()
  }

  fn status(&mut self, index: &Path, presets: &PresetsFile) -> Outcome {
    let said = &INSTALL.detail;
    let Some(state) = self.read_state() else {
      return Self::refused(&mark(
        &INSTALL.refusal.no_install,
        &[("dir", &self.ask.data_root.display().to_string())],
      ));
    };
    let resolved = match Self::resolved(presets, &state) {
      Ok(resolved) => resolved,
      Err(why) => return Self::refusal(why, &index.join(PRESETS_FILE)),
    };

    for name in &resolved.units {
      let checkout = Self::checkout_of(index, presets, name);
      let cloned = stands(&checkout);
      let testbed = cloned
        .then(|| Repository::read(&checkout).ok())
        .flatten()
        .map(|repository| repository.declaration);
      let unit = Unit {
        name: name.clone(),
        checkout,
        declaration: InstallDeclaration::default(),
        testbed,
      };
      let deployed = unit.deployed(&self.ask);
      let commit = unit
        .deploy_root(&self.ask)
        .and_then(|root| std::fs::read_to_string(root.join("deployed.json")).ok())
        .and_then(|text| {
          serde_json::from_str::<serde_json::Value>(&text)
            .ok()?
            .get("commit")?
            .as_str()
            .map(str::to_owned)
        });
      let shown_deployed = match (&commit, deployed) {
        (Some(commit), true) => format!("{} {commit}", said.status_deployed),
        _ => said.status_undeployed.clone(),
      };
      let mut detail = mark(
        &said.status,
        &[
          ("name", name),
          ("checkout", if cloned { &said.status_cloned } else { &said.status_absent }),
          ("deployed", &shown_deployed),
        ],
      );

      if state.held.contains(name) {
        detail.push_str(&said.status_held);
      }
      let status = if cloned && (deployed || unit.deploy_tree(&self.ask).is_none()) {
        Status::Ok
      } else {
        Status::Failed
      };

      self.line(format!("status:{name}"), status, detail, "");
    }

    // The ports the install chose, each on a line of its own, so a screen reads every service's port from here.
    let ports: BTreeMap<String, u16> = std::fs::read_to_string(self.ask.data_root.join(PORTS_FILE))
      .ok()
      .and_then(|text| serde_json::from_str(&text).ok())
      .unwrap_or_default();

    for (name, number) in &ports {
      let number = number.to_string();

      self.line(
        format!("port:{name}"),
        Status::Ok,
        mark(&said.port_kept, &[("name", name), ("number", &number)]),
        "",
      );
    }

    let rerun = mark(&INSTALL.next.rerun, &[("preset", &state.preset)]);

    if self.failed.is_some() {
      (self.say)(&Line::new(
        "done",
        Status::Failed,
        mark(&said.done_failed, &[("step", self.failed.as_deref().unwrap_or_default())]),
        rerun,
      ));
    } else {
      (self.say)(&Line::new(
        "done",
        Status::Ok,
        mark(&said.done, &[("count", &resolved.units.len().to_string())]),
        "",
      ));
    }

    self.outcome()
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
      match self.fresh_value(token) {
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

  // A token's new value: random bytes of its length, written as its encoding says.
  fn fresh_value(&self, token: &Token) -> Result<String, String> {
    let bytes = self.machine.random(token.bytes.unwrap_or(INSTALL.numbers.token_bytes))?;

    Ok(token.encoding.text(&INSTALL.token.prefix, &bytes))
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
