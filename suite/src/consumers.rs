//! The consumers of a change: the registered checkouts whose builds read, by a path, a crate the change
//! touched in another repository. Manifests are read through git, a changed repository at the change's own
//! head and every other at its main branch's head, never from a working tree.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::turn::Env;
use toml::Table;

use crate::dependents::{Fault, normalized, read_registry};
use crate::quick::dependencies::{Origin, crate_dependencies};

const MANIFEST: &str = "Cargo.toml";
const LOCK: &str = "Cargo.lock";

// The folders of a crate whose files no other repository's build reads.
const UNREAD_FOLDERS: [&str; 3] = ["tests", "benches", "examples"];

/// The variables a git hook hands its commands, which would point git at another repository than the one named.
pub const GIT_PLACE_VARIABLES: [&str; 3] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"];

/// One repository the change touches: its declared name, the checkout holding the change, and the commits
/// the change runs between, `base` an ancestor of `head` as `<path>@<base>` has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
  pub name: String,
  pub checkout: PathBuf,
  pub base: String,
  pub head: String,
}

/// One repository an affected build reads: where its registered checkout stands, which the paths naming it
/// lead to, the checkout holding the commit, and that commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
  pub name: String,
  pub root: PathBuf,
  pub checkout: PathBuf,
  pub commit: String,
}

/// A repository whose build reads a changed crate: the other repositories it reads by path, and those among
/// them whose changed crates it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Consumer {
  pub name: String,
  pub reads: Vec<String>,
  pub changed: Vec<String>,
}

/// A repository or manifest the selection could not read, so what reads it is not all known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
  pub path: PathBuf,
  pub why: String,
}

/// What a change reaches: its consumers by name, every repository their builds read, themselves among them,
/// and what could not be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reached {
  pub consumers: Vec<Consumer>,
  pub sources: Vec<Source>,
  pub unread: Vec<Unread>,
}

fn git(at: &Path, args: &[&str]) -> Command {
  let mut command = Command::new("git");

  for variable in GIT_PLACE_VARIABLES {
    command.env_remove(variable);
  }

  command.args(args).current_dir(at).stdin(Stdio::null());
  command
}

fn git_output(at: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
  let done = git(at, args).output().map_err(|why| why.to_string())?;

  if done.status.success() {
    Ok(done.stdout)
  } else {
    Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
  }
}

fn folder_of(path: &str) -> &str {
  path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

// The crate manifests of one commit by their folders, and whether a lock stands at its root.
#[derive(Default)]
struct Tree {
  manifests: BTreeMap<String, Table>,
  locked: bool,
}

impl Tree {
  fn read(checkout: &Path, commit: &str, unread: &mut Vec<Unread>) -> Result<Self, String> {
    let listed = git_output(checkout, &["ls-tree", "-r", "-z", "--full-tree", "--name-only", commit])?;
    let listed = String::from_utf8_lossy(&listed);
    let files: Vec<&str> = listed.split('\0').collect();
    let manifests: Vec<&str> =
      files.iter().copied().filter(|file| file.rsplit('/').next() == Some(MANIFEST)).collect();
    let mut tree = Self {
      manifests: BTreeMap::new(),
      locked: files.contains(&LOCK),
    };

    for (file, text) in manifests.iter().zip(blobs(checkout, commit, &manifests)?) {
      match text.parse::<Table>() {
        Ok(table) => {
          tree.manifests.insert(folder_of(file).to_owned(), table);
        }
        Err(why) => unread.push(Unread {
          path: checkout.join(file),
          why: why.to_string(),
        }),
      }
    }

    Ok(tree)
  }

  fn packages(&self) -> impl Iterator<Item = &str> {
    self
      .manifests
      .iter()
      .filter(|(_, table)| table.contains_key("package"))
      .map(|(folder, _)| folder.as_str())
  }

  // The crates of the root workspace: the root package and the members it names, less those it excludes.
  fn members(&self) -> Vec<&str> {
    let listed = |key: &str| {
      self
        .manifests
        .get("")
        .and_then(|root| root.get("workspace")?.get(key)?.as_array())
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
        .map(|one| one.trim_start_matches("./").trim_end_matches('/'))
    };
    let apart = glob::MatchOptions {
      require_literal_separator: true,
      ..glob::MatchOptions::new()
    };
    let patterns: Vec<glob::Pattern> =
      listed("members").filter_map(|one| glob::Pattern::new(one).ok()).collect();
    let excluded: Vec<&str> = listed("exclude").collect();

    self
      .packages()
      .filter(|folder| {
        folder.is_empty()
          || patterns.iter().any(|pattern| pattern.matches_with(folder, apart))
            && !excluded.iter().any(|out| Path::new(folder).starts_with(out))
      })
      .collect()
  }
}

// The text of each file as the commit holds it, read by one git process.
fn blobs(checkout: &Path, commit: &str, files: &[&str]) -> Result<Vec<String>, String> {
  if files.is_empty() {
    return Ok(Vec::new());
  }

  let asked: String = files.iter().map(|file| format!("{commit}:{file}\n")).collect();
  let mut running = git(checkout, &["cat-file", "--batch"])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|why| why.to_string())?;
  let mut input = running.stdin.take().expect("the input was asked for as a pipe");
  // Written from a thread of its own, since git answers while it is still being asked.
  let writing = std::thread::spawn(move || input.write_all(asked.as_bytes()));
  let done = running.wait_with_output().map_err(|why| why.to_string())?;

  writing.join().expect("the writer does not panic").map_err(|why| why.to_string())?;

  let mut rest = done.stdout.as_slice();
  let mut texts = Vec::new();

  // Each answer is a line naming the object and its size, the object, and a line end.
  for file in files {
    let short = || format!("{commit}:{file}: {}", String::from_utf8_lossy(&done.stderr).trim());
    let line = rest.iter().position(|byte| *byte == b'\n').ok_or_else(short)?;
    let size: usize = String::from_utf8_lossy(&rest[..line])
      .rsplit(' ')
      .next()
      .and_then(|size| size.parse().ok())
      .ok_or_else(short)?;
    let body = rest.get(line + 1..line + 1 + size).ok_or_else(short)?;

    texts.push(String::from_utf8_lossy(body).into_owned());
    rest = rest.get(line + 2 + size..).ok_or_else(short)?;
  }

  Ok(texts)
}

// The crates of a changed repository, by folder, whose change another repository's build can read.
fn changed_crates(changed: &Changed, unread: &mut Vec<Unread>) -> Result<BTreeSet<String>, String> {
  let listed = git_output(
    &changed.checkout,
    &["diff", "--no-renames", "--name-status", "-z", &changed.base, &changed.head, "--"],
  )?;
  let listed = String::from_utf8_lossy(&listed);
  let mut words = listed.split('\0');
  let mut paths = Vec::new();

  while let (Some(status), Some(path)) = (words.next(), words.next()) {
    paths.push((status, path));
  }

  if paths.is_empty() {
    return Ok(BTreeSet::new());
  }

  // Both sides, so a crate the change removes or adds is still one.
  let mut crates = BTreeSet::new();

  for commit in [&changed.base, &changed.head] {
    crates.extend(Tree::read(&changed.checkout, commit, unread)?.packages().map(str::to_owned));
  }

  if paths.iter().any(|(_, path)| *path == MANIFEST) {
    return Ok(crates);
  }

  Ok(
    paths
      .into_iter()
      .filter_map(|(status, path)| {
        let mut folder = folder_of(path);

        while !crates.contains(folder) {
          if folder.is_empty() {
            return None;
          }

          folder = folder_of(folder);
        }

        let within = Path::new(path).strip_prefix(folder).ok()?;
        let read = within == Path::new(MANIFEST)
          || !UNREAD_FOLDERS.iter().any(|one| within.starts_with(one))
            && (status == "D" || within.extension().is_some_and(|one| one == "rs"));

        read.then(|| folder.to_owned())
      })
      .collect(),
  )
}

// The repository standing at or above a path, whether or not the path itself stands yet.
fn repository_at(path: &Path) -> Option<&Path> {
  path.ancestors().find(|at| at.join(".git").exists())
}

// The repositories the selection has read, each once.
struct Sources<'a> {
  changed: &'a [Changed],
  read: BTreeMap<PathBuf, Option<(Source, Tree)>>,
  unread: Vec<Unread>,
}

impl Sources<'_> {
  // The repository whose checkout stands at `root`; none where it cannot be read, which is noted.
  fn at(&mut self, root: &Path) -> Option<&(Source, Tree)> {
    if !self.read.contains_key(root) {
      let read = self.read_at(root).unwrap_or_else(|why| {
        self.unread.push(Unread {
          path: root.to_path_buf(),
          why,
        });
        None
      });

      self.read.insert(root.to_path_buf(), read);
    }

    self.read.get(root)?.as_ref()
  }

  // A checkout with no declaration that reads is passed over.
  fn read_at(&mut self, root: &Path) -> Result<Option<(Source, Tree)>, String> {
    let Ok(repository) = Repository::read(root) else {
      return Ok(None);
    };
    let name = repository.name();
    let (checkout, commit) = match self.changed.iter().find(|one| one.name == name) {
      Some(changed) => (changed.checkout.clone(), changed.head.clone()),
      None => {
        let head = MainBranch::new(root, &repository.declaration.check.main).head()?;

        (root.to_path_buf(), head)
      }
    };
    let tree = Tree::read(&checkout, &commit, &mut self.unread)?;
    let source = Source {
      name,
      root: root.to_path_buf(),
      checkout,
      commit,
    };

    Ok(Some((source, tree)))
  }

  // The folders the build of the checkout at `root` reads in other repositories, by repository root. Its own
  // crates are followed with their development dependencies, every crate passed through without them.
  fn outside(&mut self, root: &Path) -> BTreeSet<(PathBuf, String)> {
    let mut reached = BTreeSet::new();
    let mut followed = BTreeSet::new();
    let Some((_, tree)) = self.at(root) else {
      return reached;
    };

    if !tree.locked {
      return reached;
    }

    let mut pending: Vec<(PathBuf, String)> = tree
      .members()
      .into_iter()
      .map(|folder| (root.to_path_buf(), folder.to_owned()))
      .collect();

    while let Some((at, folder)) = pending.pop() {
      // A crate of the consumer's own keeps its development dependencies, by whichever road it is reached.
      let own = at.as_path() == root;

      if !own {
        // Recorded before it is read, so a crate the change removed still counts as read.
        reached.insert((at.clone(), folder.clone()));
      }

      if !followed.insert((at.clone(), folder.clone())) {
        continue;
      }

      let Some((_, tree)) = self.at(&at) else {
        continue;
      };

      for dependency in crate_dependencies(&tree.manifests, &folder) {
        let path = match &dependency.origin {
          Origin::Inside(Some(path)) => at.join(path),
          Origin::Outside(path) => at.join(folder_of(&dependency.manifest)).join(path),
          Origin::Inside(None) | Origin::Registry | Origin::Foreign(_) => continue,
        };

        if dependency.dev && !own {
          continue;
        }

        let path = normalized(path);
        let Some(there) = repository_at(&path) else {
          self.unread.push(Unread {
            path: at.join(&dependency.manifest),
            why: fill_marks(
              &DEPENDENTS.consumers.no_repository,
              &[("manifest", &dependency.manifest), ("name", &dependency.name)],
            ),
          });
          continue;
        };
        let inside = path.strip_prefix(there).unwrap_or(Path::new("")).to_string_lossy().into_owned();

        pending.push((there.to_path_buf(), inside));
      }
    }

    reached
  }

  fn source(&self, root: &Path) -> Option<&Source> {
    self.read.get(root)?.as_ref().map(|(source, _)| source)
  }
}

/// The consumers of a change among the checkouts the registry at `registry` names. No registered checkout is
/// read where the change touches no crate another build could read.
pub fn affected_consumers(changed: &[Changed], registry: &Path, env: &Env) -> Result<Reached, Fault> {
  let mut unread = Vec::new();
  let mut touched = BTreeMap::new();

  for one in changed {
    match changed_crates(one, &mut unread) {
      Ok(crates) if crates.is_empty() => {}
      Ok(crates) => {
        touched.insert(one.name.as_str(), crates);
      }
      Err(why) => unread.push(Unread {
        path: one.checkout.clone(),
        why,
      }),
    }
  }

  let mut reached = Reached {
    unread,
    ..Reached::default()
  };

  if touched.is_empty() {
    return Ok(reached);
  }

  let mut sources = Sources {
    changed,
    read: BTreeMap::new(),
    unread: Vec::new(),
  };
  let mut consumers: BTreeMap<String, Consumer> = BTreeMap::new();
  let mut needed: BTreeMap<String, Source> = BTreeMap::new();

  for checkout in read_registry(registry, env)? {
    let Some(root) = repository_at(&checkout).map(Path::to_path_buf) else {
      continue;
    };
    let outside = sources.outside(&root);
    let Some(own) = sources.source(&root).cloned() else {
      continue;
    };
    let mut reads = BTreeSet::new();
    let mut hit = BTreeSet::new();
    let mut read = Vec::new();

    for (there, folder) in &outside {
      let Some(source) = sources.source(there) else {
        continue;
      };

      if source.name == own.name {
        continue;
      }

      if touched.get(source.name.as_str()).is_some_and(|crates| crates.contains(folder)) {
        hit.insert(source.name.clone());
      }

      reads.insert(source.name.clone());
      read.push(source.clone());
    }

    if hit.is_empty() || consumers.contains_key(&own.name) {
      continue;
    }

    for source in read.into_iter().chain([own.clone()]) {
      needed.entry(source.name.clone()).or_insert(source);
    }

    consumers.insert(
      own.name.clone(),
      Consumer {
        name: own.name,
        reads: reads.into_iter().collect(),
        changed: hit.into_iter().collect(),
      },
    );
  }

  reached.consumers = consumers.into_values().collect();
  reached.sources = needed.into_values().collect();
  reached.unread.extend(sources.unread);
  Ok(reached)
}
