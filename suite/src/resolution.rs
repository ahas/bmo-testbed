//! What the names a module spells stand for in the checkout (docs/checks.md, 「Which tests a change runs」): a
//! relative path, a workspace package by its `exports`, and an alias a compiler configuration gives. The
//! reading errs towards more: a change a module could be loading must reach it. So it is no runtime's
//! resolver, which gives up where a generated configuration is not yet made: every condition of an export
//! counts, a name no file stands for keeps every path it would have been found at, and an alias the module's
//! own configuration does not answer is asked of every configuration the checkout holds.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use jsonc_parser::ParseOptions;
use serde_json::Value;

use crate::files::checkout_files;
use crate::imports::{CODE_EXTENSIONS, module_loads};

// The extensions an import may leave off, in the order a bare path is tried against them.
const LEFT_OFF: [&str; 5] = [".ts", ".tsx", ".mts", ".js", ".mjs"];

// The compiler configurations a runtime reads an alias from, the one it takes first where a folder has both.
const CONFIGURATIONS: [&str; 2] = ["tsconfig.json", "jsconfig.json"];

/// A workspace package as an import names it: its directory from the root, and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspacePackage {
  pub dir: String,
  pub name: String,
}

// A path from the checkout's root with `.` and `..` read off, or none where it leaves the checkout.
fn normalized(path: &str) -> Option<String> {
  let mut parts: Vec<&str> = Vec::new();

  for part in path.split('/') {
    match part {
      "" | "." => {}
      ".." => {
        parts.pop()?;
      }
      part => parts.push(part),
    }
  }

  Some(parts.join("/"))
}

fn joined(dir: &str, path: &str) -> Option<String> {
  normalized(&format!("{dir}/{path}"))
}

fn parent_of(file: &str) -> &str {
  file.rfind('/').map_or("", |at| &file[..at])
}

fn is_relative(spec: &str) -> bool {
  spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../")
}

// The paths a path is looked for at, the way the runtime finds it: itself, with an extension it left off, as
// a directory's index, or a `.js` spelling of a TypeScript file.
fn looked_for(path: &str) -> Vec<String> {
  let mut tries = vec![path.to_owned()];

  tries.extend(LEFT_OFF.iter().map(|extension| format!("{path}{extension}")));
  tries.extend(LEFT_OFF.iter().filter_map(|extension| joined(path, &format!("index{extension}"))));

  if let Some(stem) = path.strip_suffix(".js") {
    tries.extend([format!("{stem}.ts"), format!("{stem}.tsx")]);
  }

  tries
}

// The file standing where a path is looked for.
fn on_disk(root: &Path, path: &str) -> Option<String> {
  looked_for(path).into_iter().find(|one| root.join(one).is_file())
}

/// The checkout file a relative import names, from the checkout's root, or none where none stands there.
pub fn resolve_relative(root: &Path, file: &str, spec: &str) -> Option<String> {
  if !is_relative(spec) {
    return None;
  }

  on_disk(root, &joined(parent_of(file), spec)?)
}

// What a name comes to among the paths it may stand for: the files standing, or every path looked at.
fn standing_or_looked_for(root: &Path, paths: &[String]) -> (Vec<String>, bool) {
  let standing: Vec<String> = paths.iter().filter_map(|path| on_disk(root, path)).collect();

  if standing.is_empty() {
    (paths.iter().flat_map(|path| looked_for(path)).collect(), false)
  } else {
    (standing, true)
  }
}

fn read_jsonc(path: &Path) -> Option<Value> {
  let text = std::fs::read_to_string(path).ok()?;

  jsonc_parser::parse_to_serde_value(&text, &ParseOptions::default()).ok()
}

fn strings(value: &Value) -> Vec<&str> {
  match value {
    Value::String(one) => vec![one],
    Value::Array(many) => many.iter().flat_map(strings).collect(),
    Value::Object(many) => many.values().flat_map(strings).collect(),
    _ => Vec::new(),
  }
}

// The entry of a map of names with at most one `*` each that a name matches, the name itself before the
// longest prefix, with what the `*` took.
fn matched<'a, 'n, T>(entries: impl Iterator<Item = (&'a str, T)>, name: &'n str) -> Option<(T, &'n str)> {
  let mut best: Option<(usize, T, &str)> = None;

  for (pattern, entry) in entries {
    if pattern == name {
      return Some((entry, ""));
    }

    let Some((prefix, suffix)) = pattern.split_once('*') else { continue };
    let Some(taken) = name.strip_prefix(prefix).and_then(|rest| rest.strip_suffix(suffix)) else {
      continue;
    };

    if best.as_ref().is_none_or(|(length, ..)| prefix.len() > *length) {
      best = Some((prefix.len(), entry, taken));
    }
  }

  best.map(|(_, entry, taken)| (entry, taken))
}

// The files of a workspace package a subpath of it names, by its manifest's `exports`, its entry where it
// has none, or the path inside it.
fn package_files(root: &Path, dir: &str, subpath: &str) -> Vec<String> {
  let manifest = read_jsonc(&root.join(dir).join("package.json")).unwrap_or(Value::Null);
  let exports = &manifest["exports"];
  let asked = if subpath.is_empty() { ".".to_owned() } else { format!("./{subpath}") };
  let by_subpath = exports.as_object().filter(|map| map.keys().any(|key| key.starts_with('.')));
  let entry = match by_subpath {
    Some(map) => matched(map.iter().map(|(key, value)| (key.as_str(), value)), &asked),
    None => (subpath.is_empty() && !exports.is_null()).then_some((exports, "")),
  };
  let mut targets: Vec<String> = entry
    .map(|(entry, taken)| strings(entry).into_iter().map(|target| target.replace('*', taken)).collect())
    .unwrap_or_default();

  if targets.is_empty() && subpath.is_empty() {
    targets.extend(["module", "main"].iter().filter_map(|key| manifest[*key].as_str().map(str::to_owned)));
  }

  if targets.is_empty() {
    targets.push(subpath.to_owned());
  }

  let paths: Vec<String> = targets.iter().filter_map(|target| joined(dir, target)).collect();

  standing_or_looked_for(root, &paths).0
}

// The aliases one compiler configuration gives, its `extends` read into it, every path from the root.
#[derive(Default)]
struct Aliases {
  paths: Vec<(String, Vec<String>)>,
  base: Option<String>,
}

impl Aliases {
  // The paths a name may stand for under these aliases.
  fn paths_of(&self, name: &str) -> Vec<String> {
    let entries = self.paths.iter().map(|(pattern, targets)| (pattern.as_str(), targets));

    match matched(entries, name) {
      Some((targets, taken)) => targets
        .iter()
        .filter_map(|target| normalized(&target.replace('*', taken)))
        .filter(|path| !path.split('/').any(|part| part == "node_modules"))
        .collect(),
      None => self.base.iter().filter_map(|base| joined(base, name)).collect(),
    }
  }
}

// What a configuration and those it extends declare of the two settings aliases stand on: the base, from
// the root, and the paths with the folder of the file declaring them.
#[derive(Default)]
struct Declared {
  base: Option<String>,
  paths: Option<(serde_json::Map<String, Value>, String)>,
}

fn declared(root: &Path, config: &str, seen: &mut HashSet<String>) -> Declared {
  let mut own = Declared::default();

  if !seen.insert(config.to_owned()) {
    return own;
  }

  let Some(value) = read_jsonc(&root.join(config)) else { return own };
  let dir = parent_of(config);

  // A configuration a package ships names nothing of the checkout's, so only a path is followed.
  for extended in strings(&value["extends"]).into_iter().filter(|one| is_relative(one)) {
    let Some(path) = joined(dir, extended) else { continue };
    let path = if root.join(&path).is_file() { path } else { format!("{path}.json") };
    let parent = declared(root, &path, seen);

    own.base = parent.base.or(own.base);
    own.paths = parent.paths.or(own.paths);
  }

  let options = &value["compilerOptions"];

  if let Some(base) = options["baseUrl"].as_str() {
    own.base = joined(dir, base);
  }

  if let Some(paths) = options["paths"].as_object() {
    own.paths = Some((paths.clone(), dir.to_owned()));
  }

  own
}

fn aliases(root: &Path, config: &str) -> Aliases {
  let own = declared(root, config, &mut HashSet::new());
  let paths = own
    .paths
    .map(|(paths, dir)| {
      let against = own.base.as_deref().unwrap_or(&dir);

      paths
        .iter()
        .map(|(pattern, targets)| {
          let targets = strings(targets).into_iter().map(|one| format!("{against}/{one}")).collect();

          (pattern.clone(), targets)
        })
        .collect()
    })
    .unwrap_or_default();

  Aliases {
    paths,
    base: own.base,
  }
}

// What one module names: files, and folders whose every path it may read.
#[derive(Default)]
struct Named {
  files: Vec<String>,
  folders: Vec<String>,
}

/// What a file reaches: the files it loads or reads, itself included, and the folders it reads.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Closure {
  pub files: BTreeSet<String>,
  pub folders: BTreeSet<String>,
}

impl Closure {
  /// Whether a change of this path reaches the file.
  pub fn reaches(&self, path: &str) -> bool {
    self.files.contains(path)
      || self.folders.iter().any(|folder| {
        folder.is_empty() || path.strip_prefix(folder.as_str()).is_some_and(|rest| rest.starts_with('/'))
      })
  }
}

/// The checkout's files as they name one another, each module and configuration read once.
pub struct ImportGraph<'a> {
  root: &'a Path,
  packages: Vec<WorkspacePackage>,
  modules: HashMap<String, Rc<Named>>,
  // The aliases of the configuration nearest a folder, by the folder.
  nearest: HashMap<String, Option<Rc<Aliases>>>,
  every: Option<Rc<Vec<Aliases>>>,
}

impl<'a> ImportGraph<'a> {
  /// The graph of the checkout at `root`, its imports naming these workspace packages.
  pub fn new(root: &'a Path, packages: Vec<WorkspacePackage>) -> Self {
    Self {
      root,
      packages,
      modules: HashMap::new(),
      nearest: HashMap::new(),
      every: None,
    }
  }

  fn nearest(&mut self, dir: &str) -> Option<Rc<Aliases>> {
    if let Some(found) = self.nearest.get(dir) {
      return found.clone();
    }

    let own = CONFIGURATIONS
      .iter()
      .filter_map(|name| joined(dir, name))
      .find(|config| self.root.join(config).is_file());
    let found = match own {
      Some(config) => Some(Rc::new(aliases(self.root, &config))),
      None if dir.is_empty() => None,
      None => self.nearest(parent_of(dir)),
    };

    self.nearest.insert(dir.to_owned(), found.clone());
    found
  }

  fn every(&mut self) -> Rc<Vec<Aliases>> {
    let root = self.root;

    self
      .every
      .get_or_insert_with(|| {
        Rc::new(
          checkout_files(root)
            .into_iter()
            .filter(|path| !path.split('/').any(|part| part == "node_modules"))
            .filter(|path| {
              let name = path.rsplit('/').next().unwrap_or_default();

              (name.starts_with("tsconfig") || name.starts_with("jsconfig")) && name.ends_with(".json")
            })
            .map(|config| aliases(root, &config))
            .collect(),
        )
      })
      .clone()
  }

  /// The paths a name in a file stands for: the checkout files it names, or where none stands, every path
  /// they would be found at. A package on the registry names none.
  pub fn resolve(&mut self, file: &str, spec: &str) -> Vec<String> {
    if is_relative(spec) {
      let paths: Vec<String> = joined(parent_of(file), spec).into_iter().collect();

      return standing_or_looked_for(self.root, &paths).0;
    }

    let package = self
      .packages
      .iter()
      .filter(|one| {
        spec
          .strip_prefix(one.name.as_str())
          .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
      })
      .max_by_key(|one| one.name.len());

    if let Some(package) = package {
      let subpath = spec[package.name.len()..].trim_start_matches('/');

      return package_files(self.root, &package.dir, subpath);
    }

    let mut looked = Vec::new();

    if let Some(own) = self.nearest(parent_of(file)) {
      let (paths, standing) = standing_or_looked_for(self.root, &own.paths_of(spec));

      if standing {
        return paths;
      }

      looked = paths;
    }

    let mut found = Vec::new();

    for one in self.every().iter() {
      let (paths, standing) = standing_or_looked_for(self.root, &one.paths_of(spec));

      if standing {
        found.extend(paths);
      } else {
        looked.extend(paths);
      }
    }

    if found.is_empty() { looked } else { found }
  }

  fn named(&mut self, file: &str) -> Rc<Named> {
    if let Some(named) = self.modules.get(file) {
      return named.clone();
    }

    let text = CODE_EXTENSIONS
      .iter()
      .any(|extension| file.ends_with(extension))
      .then(|| std::fs::read_to_string(self.root.join(file)).ok())
      .flatten()
      .unwrap_or_default();
    let loads = module_loads(file, &text);
    let mut named = Named::default();

    for spec in &loads.modules {
      named.files.extend(self.resolve(file, spec));
    }

    for path in &loads.paths {
      let Some(at) = joined(parent_of(file), path) else { continue };
      let standing = self.root.join(&at);

      // A path nothing stands at may have been a folder, so it is kept as both.
      if !standing.is_file() {
        named.folders.push(at.clone());
      }

      if !standing.is_dir() && !path.ends_with('/') {
        named.files.extend(standing_or_looked_for(self.root, &[at]).0);
      }
    }

    let named = Rc::new(named);

    self.modules.insert(file.to_owned(), named.clone());
    named
  }

  /// What one file reaches, followed through every file it names. What stands in a folder it reads is not
  /// followed.
  pub fn closure(&mut self, file: &str) -> Closure {
    let mut closure = Closure::default();
    let mut waiting = vec![file.to_owned()];

    while let Some(next) = waiting.pop() {
      if !closure.files.insert(next.clone()) {
        continue;
      }

      let named = self.named(&next);

      closure.folders.extend(named.folders.iter().cloned());
      waiting.extend(named.files.iter().cloned());
    }

    closure
  }
}
