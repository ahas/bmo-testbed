//! The declared settings files that do not stand, on an install already made (docs/install.md, 「A settings file
//! that is absent」): each judged without writing anything, and the ones every value is found for written. A file
//! that stands is only ever read.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_core::turn::process_env;
use bmo_testbed_suite::dependents::read_registry;

use crate::declaration::{InstallDeclaration, Settings, Token};
use crate::machine::Machine;
use crate::run::{PORTS_FILE, Services, free_port, fresh_value, mode_of, write_whole};
use crate::standing::{Recovered, recover};
use crate::template::{Source, Values, cut, read_value};

/// The machine and the places the install stands in.
pub struct Site<'a> {
  pub data_root: PathBuf,
  pub home: PathBuf,
  pub user: String,
  pub prefix: PathBuf,
  /// The servers as the environment names them, or the defaults.
  pub services: Services,
  /// The index checkout, where the environment names one.
  pub index: Option<PathBuf>,
  /// The machine's registry of checkouts.
  pub checkouts: PathBuf,
  pub machine: &'a dyn Machine,
}

/// A repository being put live: the declaration it moves to, and the one its live release holds, if any.
#[derive(Clone, Copy)]
pub struct Coming<'a> {
  pub declared: &'a InstallDeclaration,
  pub live: Option<&'a InstallDeclaration>,
}

/// Which absent files are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
  /// Those no live release declared, as a deployment writes.
  New,
  /// Every one, as an upgrade writes.
  All,
}

/// What an absent file comes to. Each holds names and places, never a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
  /// Every value it names is found or will be made.
  Fill,
  /// It names a file that does not stand yet.
  Waiting(String),
  /// It names values that cannot be found.
  Unknown(Vec<String>),
  /// A live release declared it already and the reach is the new ones, with what of it cannot be found.
  Old(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
  pub file: PathBuf,
  pub verdict: Verdict,
}

impl Judged {
  /// What is said of a file left unwritten, with what to do; nothing of one that is written.
  pub fn said(&self) -> Option<String> {
    let words = &INSTALL.missing;
    let (line, names, waiting) = match &self.verdict {
      Verdict::Fill => return None,
      Verdict::Waiting(waiting) => (&words.waiting, &[][..], waiting.as_str()),
      Verdict::Unknown(names) => (&words.unknown, &names[..], ""),
      Verdict::Old(names) if names.is_empty() => (&words.old, &names[..], ""),
      Verdict::Old(names) => (&words.old_unknown, &names[..], ""),
    };
    let commands: Vec<String> = names
      .iter()
      .filter_map(|name| name.strip_prefix("input."))
      .map(|name| fill_marks(&INSTALL.next.set, &[("name", name)]))
      .collect();
    let todo = if !names.is_empty() && commands.len() == names.len() {
      fill_marks(&words.set, &[("commands", &commands.join(", "))])
    } else {
      words.write.clone()
    };

    Some(fill_marks(
      line,
      &[
        ("file", &self.file.display().to_string()),
        ("names", &names.join(", ")),
        ("waiting", waiting),
        ("todo", &todo),
      ],
    ))
  }
}

/// What judging came to.
#[derive(Debug, Default)]
pub struct Judgement {
  /// Every absent settings file of the repositories coming.
  pub files: Vec<Judged>,
  /// The token files a writing would make.
  pub tokens: Vec<PathBuf>,
}

/// What writing came to: every absent file judged, and what was written, made and chosen.
#[derive(Debug, Default)]
pub struct Laid {
  pub judged: Vec<Judged>,
  /// The settings files written.
  pub written: Vec<PathBuf>,
  /// The token files made.
  pub tokens: Vec<PathBuf>,
  /// The ports chosen and recorded.
  pub ports: BTreeMap<String, u16>,
}

/// Each absent settings file of the repositories coming, judged; nothing is written. `others` are the declarations
/// of the live releases of every repository not coming.
pub fn judge(
  site: &Site,
  coming: &[Coming],
  others: &[&InstallDeclaration],
  reach: Reach,
) -> Result<Judgement, String> {
  let finder = Finder::new(site, coming, others)?;

  Ok(Judgement {
    files: finder.judge(&finder.absent(coming), reach),
    tokens: finder.to_make.keys().cloned().collect(),
  })
}

/// The new tokens and ports of the repositories coming made, and each absent file that can be written, written.
/// Nothing at all is written while a file the reach writes names a value that cannot be found.
pub fn lay(
  site: &Site,
  coming: &[Coming],
  others: &[&InstallDeclaration],
  reach: Reach,
) -> Result<Laid, String> {
  // One writer at a time on the machine: the ports file is read, added to and written back.
  let _held = locked(&site.data_root.join(LOCK_FILE))?;
  let finder = Finder::new(site, coming, others)?;
  let absent = finder.absent(coming);
  let mut laid = Laid {
    judged: finder.judge(&absent, reach),
    ..Laid::default()
  };

  if laid.judged.iter().any(|judged| matches!(judged.verdict, Verdict::Unknown(_))) {
    return Ok(laid);
  }

  for (path, token) in &finder.to_make {
    let text = fresh_value(site.machine, token).map_err(|why| failed(path, &why))?;

    write_whole(path, &format!("{text}\n"), 0o600).map_err(|why| failed(path, &why))?;
    laid.tokens.push(path.clone());
  }

  if !finder.chosen.is_empty() {
    let path = site.data_root.join(PORTS_FILE);
    let mut recorded = finder.recorded.clone();

    recorded.extend(finder.chosen.clone());

    let text = serde_json::to_string_pretty(&recorded).map_err(|why| failed(&path, &why.to_string()))?;

    write_whole(&path, &text, 0o644).map_err(|why| failed(&path, &why))?;
    laid.ports = finder.chosen.clone();
  }

  let mut pending: Vec<(&PathBuf, &Settings)> = absent
    .iter()
    .zip(&laid.judged)
    .filter(|(_, judged)| matches!(judged.verdict, Verdict::Fill | Verdict::Waiting(_)))
    .map(|((path, settings), _)| (path, *settings))
    .collect();

  // A file may name one written in this same run, so the waiting ones are tried again while any is written.
  loop {
    let before = laid.written.len();
    let mut left = Vec::new();

    for (path, settings) in pending {
      let need = finder.need(&settings.text);
      let filled = (need.unknown.is_empty() && need.waiting.is_none())
        .then(|| finder.values(need.named).fill(&settings.text).ok())
        .flatten();

      match filled {
        Some(text) if !stands(path) => {
          write_whole(path, &text, mode_of(settings.mode.as_deref())).map_err(|why| failed(path, &why))?;
          laid.written.push(path.clone());
        }
        Some(_) => {}
        None => left.push((path, settings)),
      }
    }

    pending = left;

    if laid.written.len() == before {
      break;
    }
  }

  for judged in &mut laid.judged {
    if laid.written.contains(&judged.file) {
      judged.verdict = Verdict::Fill;
    }
  }

  Ok(laid)
}

const LOCK_FILE: &str = "install/settings.lock";

fn locked(path: &Path) -> Result<File, String> {
  let open = || {
    if let Some(parent) = path.parent() {
      std::fs::create_dir_all(parent)?;
    }

    let file = File::options().create(true).truncate(false).write(true).open(path)?;

    file.lock()?;
    Ok::<_, std::io::Error>(file)
  };

  open().map_err(|why| failed(path, &why.to_string()))
}

fn failed(path: &Path, why: &str) -> String {
  fill_marks(&INSTALL.missing.failed, &[("file", &path.display().to_string()), ("said", why)])
}

// Whether anything is at the path, a link that leads nowhere and a place that cannot be looked at included.
fn stands(path: &Path) -> bool {
  !matches!(std::fs::symlink_metadata(path), Err(why) if why.kind() == ErrorKind::NotFound)
}

// What a mark's name comes to.
enum Found<'a> {
  Text(String),
  Template(&'a str),
  /// A token this run makes before any file is written.
  ToBeMade,
  /// Declared, and no value of it is found.
  Unfound,
  /// No declaration declares it.
  Undeclared,
}

// What a template needs: the names it cannot have, the file it waits for, and the values it reaches.
#[derive(Default)]
struct Need {
  unknown: BTreeSet<String>,
  waiting: Option<String>,
  named: BTreeMap<String, Source>,
}

// How deep one template may name another before it is taken for a ring.
const DEPTH: usize = 16;

struct Finder<'a> {
  site: &'a Site<'a>,
  recovered: Recovered,
  tokens: BTreeMap<String, &'a Token>,
  /// Each input's file, its default and whether it is optional.
  inputs: BTreeMap<String, (&'a str, Option<&'a str>, bool)>,
  ports: BTreeMap<String, u16>,
  declared_values: BTreeMap<String, &'a str>,
  /// The settings files a live release declares.
  old_files: BTreeSet<PathBuf>,
  /// The new tokens whose value stands nowhere, by the file each is made at.
  to_make: BTreeMap<PathBuf, &'a Token>,
  recorded: BTreeMap<String, u16>,
  /// The ports no live release declares, and the number chosen for each that stands nowhere.
  new_ports: BTreeSet<String>,
  chosen: BTreeMap<String, u16>,
}

impl<'a> Finder<'a> {
  fn new(
    site: &'a Site<'a>,
    coming: &[Coming<'a>],
    others: &[&'a InstallDeclaration],
  ) -> Result<Self, String> {
    let live: Vec<&InstallDeclaration> =
      coming.iter().filter_map(|one| one.live).chain(others.iter().copied()).collect();
    let all: Vec<&InstallDeclaration> = coming
      .iter()
      .map(|one| one.declared)
      .chain(others.iter().copied())
      .chain(live.clone())
      .collect();
    let mut finder = Self {
      site,
      recovered: Recovered::new(),
      tokens: BTreeMap::new(),
      inputs: BTreeMap::new(),
      ports: BTreeMap::new(),
      declared_values: BTreeMap::new(),
      old_files: BTreeSet::new(),
      to_make: BTreeMap::new(),
      recorded: BTreeMap::new(),
      new_ports: BTreeSet::new(),
      chosen: BTreeMap::new(),
    };

    // The first declaration of a name stands, so a coming one is read over the live release's.
    for declared in &all {
      for token in &declared.token {
        finder.tokens.entry(format!("token.{}", token.name)).or_insert(token);
      }

      for input in &declared.input {
        finder.inputs.entry(format!("input.{}", input.name)).or_insert((
          &input.file,
          input.default.as_deref(),
          input.optional,
        ));
      }

      for port in &declared.port {
        finder.ports.entry(format!("port.{}", port.name)).or_insert(port.number);
      }

      for value in &declared.value {
        finder.declared_values.entry(format!("value.{}", value.name)).or_insert(&value.value);
      }
    }

    let paths = finder.values(BTreeMap::new());

    // A file is read against the text that wrote it: the live release's where it declared the file.
    let mut standing: BTreeMap<PathBuf, &str> = BTreeMap::new();

    for declared in &live {
      for settings in &declared.settings {
        finder.old_files.insert(paths.path(&settings.file));
        standing.entry(paths.path(&settings.file)).or_insert(&settings.text);
      }
    }

    for declared in &all {
      for settings in &declared.settings {
        standing.entry(paths.path(&settings.file)).or_insert(&settings.text);
      }
    }

    let templates: Vec<(PathBuf, &str)> = standing.into_iter().collect();
    // The marks of a standing file's template are read through the values that wrote it, so the live ones lead.
    let mut values: BTreeMap<String, &str> = BTreeMap::new();

    for declared in live.iter().chain(&all) {
      for value in &declared.value {
        values.entry(format!("value.{}", value.name)).or_insert(&value.value);
      }
    }

    let values = values.iter().map(|(name, value)| (name.as_str(), *value)).collect();

    finder.recovered = recover(&templates, &values);
    finder.recorded = recorded_ports(&site.data_root.join(PORTS_FILE))?;
    finder.plan(coming, &live);

    Ok(finder)
  }

  // The tokens to make and the ports to choose: those no live release declares, where no value of one stands.
  fn plan(&mut self, coming: &[Coming<'a>], live: &[&InstallDeclaration]) {
    let paths = self.values(BTreeMap::new());
    let mut taken: BTreeSet<u16> = self.recorded.values().copied().collect();

    taken.extend(
      self
        .recovered
        .iter()
        .filter(|(name, _)| name.starts_with("port."))
        .filter_map(|(_, number)| number.as_deref()?.parse::<u16>().ok()),
    );

    for one in coming {
      for token in &one.declared.token {
        let path = paths.path(&token.file);
        let old = live.iter().any(|declared| declared.token.iter().any(|old| old.name == token.name));

        if !old && !stands(&path) && !self.recovered.contains_key(&format!("token.{}", token.name)) {
          self.to_make.insert(path, token);
        }
      }

      for port in &one.declared.port {
        let name = format!("port.{}", port.name);
        let old = live.iter().any(|declared| declared.port.iter().any(|old| old.name == port.name));

        if old {
          continue;
        }

        self.new_ports.insert(port.name.clone());

        if self.recorded.contains_key(&port.name) || self.recovered.contains_key(&name) {
          continue;
        }

        let found =
          free_port(port.number, |number| !taken.contains(&number) && self.site.machine.port_free(number));

        if let Some(number) = found {
          taken.insert(number);
          self.chosen.insert(port.name.clone(), number);
        }
      }
    }
  }

  // The settings files of the repositories coming that do not stand, each once.
  fn absent(&self, coming: &[Coming<'a>]) -> Vec<(PathBuf, &'a Settings)> {
    let paths = self.values(BTreeMap::new());
    let mut seen = BTreeSet::new();

    coming
      .iter()
      .flat_map(|one| &one.declared.settings)
      .map(|settings| (paths.path(&settings.file), settings))
      .filter(|(path, _)| !stands(path) && seen.insert(path.clone()))
      .collect()
  }

  fn judge(&self, absent: &[(PathBuf, &Settings)], reach: Reach) -> Vec<Judged> {
    absent
      .iter()
      .map(|(path, settings)| {
        let need = self.need(&settings.text);
        let unknown: Vec<String> = need.unknown.into_iter().collect();
        let verdict = if reach == Reach::New && self.old_files.contains(path) {
          Verdict::Old(unknown)
        } else if !unknown.is_empty() {
          Verdict::Unknown(unknown)
        } else if let Some(waiting) = need.waiting {
          Verdict::Waiting(waiting)
        } else {
          Verdict::Fill
        };

        Judged {
          file: path.clone(),
          verdict,
        }
      })
      .collect()
  }

  fn values(&self, named: BTreeMap<String, Source>) -> Values {
    Values {
      named,
      data_root: self.site.data_root.clone(),
      home: self.site.home.clone(),
      prefix: self.site.prefix.clone(),
    }
  }

  fn need(&self, template: &str) -> Need {
    let mut need = Need::default();

    self.walk(template, 0, &mut need);
    need
  }

  // Every mark of a template followed, so every name it cannot have is said at once.
  fn walk(&self, template: &str, depth: usize, need: &mut Need) {
    let Some((_, names)) = cut(template) else {
      need.unknown.insert("{{".to_owned());
      return;
    };

    for name in names {
      let optional = name.strip_suffix('?');
      let name = optional.unwrap_or(name);

      if let Some(file) = name.strip_prefix("file.") {
        let path = self.values(BTreeMap::new()).path(file);

        if read_value(&path).is_none() && !self.to_make.contains_key(&path) {
          need.waiting.get_or_insert_with(|| path.display().to_string());
        }

        continue;
      }

      match self.find(name) {
        Found::Text(text) => {
          need.named.insert(name.to_owned(), Source::Text(text));
        }
        Found::Template(inner) if depth < DEPTH => {
          need.named.insert(name.to_owned(), Source::Template(inner.to_owned()));
          self.walk(inner, depth + 1, need);
        }
        Found::ToBeMade => {}
        Found::Undeclared if optional.is_some() => {}
        Found::Template(_) | Found::Unfound | Found::Undeclared => {
          need.unknown.insert(name.to_owned());
        }
      }
    }
  }

  // A name's value from where it stands first. Files that hold different values make it unfound: none of them is
  // picked, and nothing stands in for it.
  fn find(&self, name: &str) -> Found<'a> {
    let site = self.site;
    let shown = |path: &Path| Found::Text(path.display().to_string());
    let recovered = |otherwise: Found<'a>| match self.recovered.get(name) {
      Some(Some(value)) => Found::Text(value.clone()),
      Some(None) => Found::Unfound,
      None => otherwise,
    };

    match name {
      "data_root" => shown(&site.data_root),
      "home" => shown(&site.home),
      "prefix" => shown(&site.prefix),
      "user" => Found::Text(site.user.clone()),
      "index" => site.index.as_deref().map_or(Found::Unfound, shown),
      "postgres.host" => recovered(Found::Text(site.services.postgres_host.clone())),
      "postgres.port" => recovered(Found::Text(site.services.postgres_port.clone())),
      "valkey.url" => recovered(Found::Text(site.services.valkey.clone())),
      _ => {
        if let Some(repository) = name.strip_prefix("checkout.") {
          self.checkout(repository)
        } else if let Some(token) = self.tokens.get(name) {
          let path = self.values(BTreeMap::new()).path(&token.file);
          let made = if self.to_make.contains_key(&path) { Found::ToBeMade } else { Found::Unfound };

          read_value(&path).map_or_else(|| recovered(made), Found::Text)
        } else if let Some((file, default, optional)) = self.inputs.get(name) {
          let otherwise = match default {
            Some(default) => Found::Template(default),
            None if *optional => Found::Text(String::new()),
            None => Found::Unfound,
          };

          read_value(&self.values(BTreeMap::new()).path(file))
            .map_or_else(|| recovered(otherwise), Found::Text)
        } else if let Some(&declared) = self.ports.get(name) {
          self.port(name, declared)
        } else if let Some(value) = self.declared_values.get(name) {
          Found::Template(value)
        } else {
          Found::Undeclared
        }
      }
    }
  }

  // A port recorded, read back or chosen now; a declared number stands only where something listens on it.
  fn port(&self, name: &str, declared: u16) -> Found<'a> {
    let bare = name.strip_prefix("port.").unwrap_or(name);

    if let Some(number) = self.recorded.get(bare) {
      return Found::Text(number.to_string());
    }

    match self.recovered.get(name) {
      Some(Some(number)) => Found::Text(number.clone()),
      Some(None) => Found::Unfound,
      None => match self.chosen.get(bare) {
        Some(number) => Found::Text(number.to_string()),
        None if !self.new_ports.contains(bare) && !self.site.machine.port_free(declared) => {
          Found::Text(declared.to_string())
        }
        None => Found::Unfound,
      },
    }
  }

  // The checkout of the registry declaring the name; unfound where two do, or the registry does not read.
  fn checkout(&self, name: &str) -> Found<'a> {
    let Ok(listed) = read_registry(&self.site.checkouts, &process_env()) else {
      return Found::Unfound;
    };
    let roots: BTreeSet<PathBuf> = listed
      .iter()
      .filter_map(|checkout| Repository::read(checkout).ok())
      .filter(|repository| repository.name() == name)
      .map(|repository| repository.root)
      .collect();

    match roots.first() {
      Some(root) if roots.len() == 1 => Found::Text(root.display().to_string()),
      Some(_) => Found::Unfound,
      None => Found::Undeclared,
    }
  }
}

fn recorded_ports(path: &Path) -> Result<BTreeMap<String, u16>, String> {
  let unread = |why: String| {
    fill_marks(&INSTALL.missing.ports_unread, &[("file", &path.display().to_string()), ("said", &why)])
  };

  match std::fs::read_to_string(path) {
    Ok(text) => serde_json::from_str(&text).map_err(|why| unread(why.to_string())),
    Err(why) if why.kind() == ErrorKind::NotFound => Ok(BTreeMap::new()),
    Err(why) => Err(unread(why.to_string())),
  }
}
