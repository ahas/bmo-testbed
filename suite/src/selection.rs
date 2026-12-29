//! Which packages a change reaches, and so which test files a run starts (docs/checks.md, 「Which tests a
//! change runs」). The packages and what each declares are read from the checkout's own package files and its
//! declaration; this module holds the rule and no list of packages.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};

use bmo_testbed_core::declaration::{Repository, glob_matches};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::suite::SUITE;

use crate::crates::{CrateDeclaration, is_cargo_path, is_workspace_path, owning_crate, workspace_crates};
use crate::files::checkout_files;
use crate::resolution::{ImportGraph, WorkspacePackage};
use crate::run::file_languages;
use crate::tool_checks::{CheckedTool, checked_tool_of, checked_tools};
use crate::touched::narrowed_tests;
use crate::workspace::{
  OwnProject, PackageDeclaration, git_lines, own_project_of, own_projects, owning_package,
  projects_marked_by, workspace_declarations,
};

/// The packages a run chooses among, the projects of their own beside them, the workspace's crates and the
/// tools checked by their manifest.
#[derive(Clone, Debug, Default)]
pub struct Layout {
  pub packages: Vec<PackageDeclaration>,
  pub projects: Vec<OwnProject>,
  pub crates: Vec<CrateDeclaration>,
  pub tools: Vec<CheckedTool>,
  /// The root's own configuration, which every package stands on: the files each declared language names.
  pub root_configuration: Vec<&'static str>,
  /// The folders below the root where a declared language's runner reads its configuration, each the
  /// folder its test files run from.
  pub runner_dirs: Vec<String>,
  /// The globs naming the test files the declared languages run: the declaration's own, or else each
  /// language's own naming.
  pub test_naming: Vec<String>,
  /// The workspace packages each project of its own lists in its own manifest, by their directories from
  /// the root, which an import names as it names one of the root's.
  pub project_packages: Vec<WorkspacePackage>,
}

impl Layout {
  /// The layout the repository's own package files and its declaration declare.
  pub fn of_checkout(repo: &Repository) -> Result<Self, String> {
    Ok(Self::of_parts(repo, workspace_crates(&repo.root)?))
  }

  /// The layout the repository's own package files and its declaration declare beside these crates: the
  /// tools checked by their manifest are those none of them holds.
  pub fn of_parts(repo: &Repository, crates: Vec<CrateDeclaration>) -> Self {
    let packages = workspace_declarations(&repo.root);
    let projects = own_projects(repo);
    let tools = checked_tools(repo, &packages, &projects, &crates);
    let mut root_configuration: Vec<&'static str> = repo
      .declaration
      .test
      .languages()
      .into_iter()
      .flat_map(|language| language.root_configuration().iter().copied())
      .collect();

    root_configuration.sort_unstable();
    root_configuration.dedup();

    let project_packages = projects
      .iter()
      .flat_map(|project| {
        workspace_declarations(&repo.root.join(&project.dir))
          .into_iter()
          .map(|one| WorkspacePackage {
            dir: format!("{}/{}", project.dir, one.dir),
            name: one.name,
          })
      })
      .collect();
    let test = &repo.declaration.test;
    let languages = file_languages(test);
    let configurations: Vec<String> = languages
      .iter()
      .filter_map(|language| language.configuration_file())
      .map(|name| format!("/{name}"))
      .collect();
    let mut runner_dirs: Vec<String> = if configurations.is_empty() {
      Vec::new()
    } else {
      checkout_files(&repo.root)
        .into_iter()
        .filter(|path| !path.starts_with("node_modules/") && !path.contains("/node_modules/"))
        .filter_map(|path| {
          configurations
            .iter()
            .find_map(|name| path.strip_suffix(name.as_str()).map(str::to_owned))
        })
        .collect()
    };

    runner_dirs.sort();
    runner_dirs.dedup();

    let test_naming = test.files.clone().unwrap_or_else(|| {
      languages
        .iter()
        .flat_map(|language| language.test_naming().iter().map(|naming| (*naming).to_owned()))
        .collect()
    });

    Self {
      packages,
      projects,
      crates,
      tools,
      root_configuration,
      runner_dirs,
      test_naming,
      project_packages,
    }
  }

  /// The package a path belongs to.
  pub fn owner_of(&self, path: &str) -> Option<&PackageDeclaration> {
    owning_package(&self.packages, path)
  }

  /// Whether a unit other than a crate holds a path: a project of its own, a workspace package, the root's
  /// configuration a declared language names, a tool checked by its manifest, a folder below the root where
  /// a declared language's runner reads its configuration, or a test file a declared language runs. What
  /// none of them holds, nor another crate's directory, is the crate standing at the workspace's root.
  pub fn held_beside_crates(&self, path: &str) -> bool {
    own_project_of(&self.projects, path).is_some()
      || self.root_configuration.contains(&path)
      || self.owner_of(path).is_some()
      || checked_tool_of(&self.tools, path).is_some()
      || self.runner_dirs.iter().any(|dir| path.starts_with(&format!("{dir}/")))
      || self.test_naming.iter().any(|glob| glob_matches(glob, path))
  }

  // Whether a path is a document no unit with a folder of its own holds.
  fn is_document(&self, path: &str) -> bool {
    SUITE.reach.documents.iter().any(|glob| glob_matches(glob, path))
      && owning_crate(&self.crates, path).is_none()
      && own_project_of(&self.projects, path).is_none()
      && self.owner_of(path).is_none()
      && checked_tool_of(&self.tools, path).is_none()
  }

  // Every `reads` glob a package, a crate or a project of its own declares.
  fn declared_reads(&self) -> impl Iterator<Item = &String> {
    self
      .packages
      .iter()
      .flat_map(|one| &one.reads)
      .chain(self.crates.iter().flat_map(|one| &one.reads))
      .chain(self.projects.iter().flat_map(|one| &one.reads))
  }

  fn is_read(&self, path: &str) -> bool {
    self.declared_reads().any(|glob| glob_matches(glob, path))
  }

  // Whether something says what a path reaches, asked where no package claims every path left over.
  fn says_what_reaches(&self, path: &str) -> bool {
    is_workspace_path(&self.crates, path)
      || self.held_beside_crates(path)
      || self.is_read(path)
      || (self.crates.iter().any(|one| one.dir.is_empty())
        && SUITE.reach.root_crate.iter().any(|glob| glob_matches(glob, path)))
  }
}

/// What a change's paths come to once its documents are read for who names them.
#[derive(Clone, Debug, Default)]
pub struct Reach {
  /// The paths that mark units: every changed path but the documents, then the files naming one.
  pub paths: Vec<String>,
  /// The changed documents a `reads` matches, which mark those readers alone.
  pub documents: Vec<String>,
  /// The first path nothing says the reach of, in a checkout declaring no workspace package.
  pub unknown: Option<String>,
}

// The tracked files holding a string that ends in a document's file name, which is how code opening it spells
// it.
fn files_naming(root: &Path, document: &str) -> Result<Vec<String>, String> {
  let name = document.rsplit('/').next().unwrap_or(document);
  let done = Command::new("git")
    .args(["grep", "-lF", "-e", &format!("{name}\""), "--", "."])
    .args(&SUITE.reach.unsearched)
    .current_dir(root)
    .stdin(Stdio::null())
    .output()
    .map_err(|why| why.to_string())?;

  // git grep ends with 1 where nothing matches.
  match done.status.code() {
    Some(0 | 1) => Ok(String::from_utf8_lossy(&done.stdout).lines().map(str::to_owned).collect()),
    _ => Err(String::from_utf8_lossy(&done.stderr).into_owned()),
  }
}

/// What the changed paths reach: a document stands for the files naming it, and one whose names could not be
/// searched for stays an ordinary path.
pub fn reach(root: &Path, layout: &Layout, changed: &[String]) -> Reach {
  let mut reach = Reach::default();
  let mut naming = Vec::new();
  let mut unsearched = None;

  for path in changed {
    if !layout.is_document(path) {
      reach.paths.push(path.clone());
      continue;
    }

    match files_naming(root, path) {
      Ok(files) => {
        naming.extend(files);

        if layout.is_read(path) {
          reach.documents.push(path.clone());
        }
      }
      Err(_) => {
        unsearched.get_or_insert_with(|| path.clone());
        reach.paths.push(path.clone());
      }
    }
  }

  reach.paths.append(&mut naming);

  if layout.packages.is_empty() {
    reach.unknown =
      unsearched.or_else(|| reach.paths.iter().find(|path| !layout.says_what_reaches(path)).cloned());
  }

  reach
}

/// Why a package or a crate was marked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkReason {
  Owner { path: String },
  Root { path: String },
  Reads { path: String, glob: String },
  Unclaimed { path: String },
  Runs { launched: String, path: String },
  Dependent { on: String },
  Always,
}

impl MarkReason {
  /// The reason, as a selected run says it.
  pub fn text(&self) -> String {
    let said = &SUITE.reasons;

    match self {
      Self::Owner { path } => fill_marks(&said.owner, &[("path", path)]),
      Self::Root { path } => fill_marks(&said.root, &[("path", path)]),
      Self::Reads { path, glob } => fill_marks(&said.reads, &[("path", path), ("glob", glob)]),
      Self::Unclaimed { path } => fill_marks(&said.unclaimed, &[("path", path)]),
      Self::Runs { launched, path } if launched == path => {
        fill_marks(&said.runs, &[("launched", launched)])
      }
      Self::Runs { launched, path } => {
        fill_marks(&said.runs_loading, &[("launched", launched), ("path", path)])
      }
      Self::Dependent { on } => fill_marks(&said.dependent, &[("on", on)]),
      Self::Always => said.always.clone(),
    }
  }
}

/// What a set of changed paths marks.
#[derive(Clone, Debug, Default)]
pub struct Selection {
  /// Every marked package by name, with each reason it was marked for, the first one first.
  pub marked: BTreeMap<String, Vec<MarkReason>>,
  /// Every marked project of its own by directory, with the first changed path inside it.
  pub projects: BTreeMap<String, String>,
  /// Every marked tool checked by its manifest by directory, with why.
  pub tools: BTreeMap<String, ToolReason>,
  /// Every marked crate by name, with each reason it was marked for, the first one first.
  pub crates: BTreeMap<String, Vec<MarkReason>>,
  /// The path nothing says the reach of, which leaves nothing to select: everything runs.
  pub unknown: Option<String>,
}

/// Why a tool checked by its manifest was marked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolReason {
  /// A changed path inside its folder.
  Holds(String),
  /// A marked crate its check runs Cargo over.
  Runs(String),
}

/// What a range comes to: the paths it changed, or word that its base is no commit this checkout's history
/// holds, where nothing can be narrowed.
#[derive(Debug, PartialEq, Eq)]
pub enum ChangedPaths {
  /// The base is in this checkout's history, and these paths changed since it.
  Paths(Vec<String>),
  /// The base is no commit this checkout can read, such as another repository's last live commit.
  CommitNotInHistory,
}

/// Every path a range and the working tree changed: the commits from `since` to HEAD, the tracked files
/// modified since HEAD whether staged or not, and the files not yet tracked. A rename counts as both of its
/// paths, since the package the file left is changed as well as the one it went to. A base the checkout
/// cannot read as a commit answers `CommitNotInHistory` rather than failing.
pub fn changed_paths(root: &Path, since: &str) -> Result<ChangedPaths, String> {
  if git_lines(root, &["rev-parse", "--verify", "--quiet", &format!("{since}^{{commit}}")]).is_err() {
    return Ok(ChangedPaths::CommitNotInHistory);
  }

  let mut paths: Vec<String> = git_lines(root, &["diff", "--name-only", "--no-renames", since, "HEAD"])?
    .into_iter()
    .chain(git_lines(root, &["diff", "--name-only", "--no-renames", "HEAD"])?)
    .chain(git_lines(root, &["ls-files", "--others", "--exclude-standard"])?)
    .collect::<HashSet<String>>()
    .into_iter()
    .collect();

  paths.sort();
  Ok(ChangedPaths::Paths(paths))
}

/// Every path the checkout tracks, and the files not yet tracked: what a change counts as having touched
/// where its base cannot be read.
pub fn tracked_paths(root: &Path) -> Result<Vec<String>, String> {
  let mut paths: Vec<String> = git_lines(root, &["ls-files"])?
    .into_iter()
    .chain(git_lines(root, &["ls-files", "--others", "--exclude-standard"])?)
    .collect::<HashSet<String>>()
    .into_iter()
    .collect();

  paths.sort();
  Ok(paths)
}

/// The graph of the checkout's imports, over the workspace packages the root lists and those a project of
/// its own does.
pub fn import_graph<'a>(root: &'a Path, layout: &Layout) -> ImportGraph<'a> {
  let packages = layout
    .packages
    .iter()
    .map(|one| WorkspacePackage {
      dir: one.dir.clone(),
      name: one.name.clone(),
    })
    .chain(layout.project_packages.iter().cloned())
    .collect();

  ImportGraph::new(root, packages)
}

// A mark set down: the reason kept, and the name passed on to dependents where the mark passes.
fn mark(
  marked: &mut BTreeMap<String, Vec<MarkReason>>,
  passing: &mut HashSet<String>,
  name: &str,
  reason: MarkReason,
  passes: bool,
) {
  marked.entry(name.to_owned()).or_default().push(reason);

  if passes {
    passing.insert(name.to_owned());
  }
}

// Dependents marked in turn until nothing more is marked, each from the first dependency passing it a mark.
fn mark_dependents<'a>(
  members: impl Iterator<Item = (&'a str, &'a [String])> + Clone,
  marked: &mut BTreeMap<String, Vec<MarkReason>>,
  passing: &mut HashSet<String>,
) {
  let mut grew = true;

  while grew {
    grew = false;

    for (name, dependencies) in members.clone() {
      if passing.contains(name) {
        continue;
      }

      if let Some(on) = dependencies.iter().find(|dependency| passing.contains(*dependency)) {
        let on = on.clone();

        mark(marked, passing, name, MarkReason::Dependent { on }, true);
        grew = true;
      }
    }
  }
}

// Every crate but the one named whose `reads` match the path, marked for it without passing the mark on.
fn mark_readers(
  crates: &[CrateDeclaration],
  path: &str,
  except: Option<&str>,
  marked: &mut BTreeMap<String, Vec<MarkReason>>,
  passing: &mut HashSet<String>,
) {
  for one in crates.iter().filter(|one| Some(one.name.as_str()) != except) {
    if let Some(glob) = one.reads.iter().find(|glob| glob_matches(glob, path)) {
      let reason = MarkReason::Reads {
        path: path.to_owned(),
        glob: glob.clone(),
      };

      mark(marked, passing, &one.name, reason, false);
    }
  }
}

/// The crates a set of changed paths marks: a path inside a crate marks that crate wherever the crate
/// stands, the workspace's root files mark every crate, any other path marks every other crate whose `reads`
/// match it, inside a crate or outside every crate, and a path no crate holds marks, where nothing else of
/// the layout holds it, the crate standing at the workspace's root; a crate depending on a crate marked by
/// any rule but `reads` is marked in turn.
pub fn select_crates(layout: &Layout, changed: &[String]) -> BTreeMap<String, Vec<MarkReason>> {
  marked_crates(layout, changed, &[])
}

/// The crates a change's reach marks: those its paths do, and the readers of its documents.
pub fn reached_crates(layout: &Layout, reach: &Reach) -> BTreeMap<String, Vec<MarkReason>> {
  marked_crates(layout, &reach.paths, &reach.documents)
}

fn marked_crates(
  layout: &Layout,
  changed: &[String],
  documents: &[String],
) -> BTreeMap<String, Vec<MarkReason>> {
  let crates = layout.crates.as_slice();
  let at_root = crates.iter().find(|one| one.dir.is_empty());
  let mut marked = BTreeMap::new();
  let mut passing = HashSet::new();

  for path in changed {
    if let Some(owner) = owning_crate(crates, path) {
      mark(&mut marked, &mut passing, &owner.name, MarkReason::Owner { path: path.clone() }, true);
      mark_readers(crates, path, Some(&owner.name), &mut marked, &mut passing);
      continue;
    }

    if !is_cargo_path(path) {
      mark_readers(crates, path, None, &mut marked, &mut passing);

      if let Some(owner) = at_root.filter(|_| !layout.held_beside_crates(path)) {
        mark(&mut marked, &mut passing, &owner.name, MarkReason::Owner { path: path.clone() }, true);
      }

      continue;
    }

    for one in crates {
      mark(&mut marked, &mut passing, &one.name, MarkReason::Root { path: path.clone() }, true);
    }
  }

  for path in documents {
    mark_readers(crates, path, None, &mut marked, &mut passing);
  }

  mark_dependents(
    crates.iter().map(|one| (one.name.as_str(), one.dependencies.as_slice())),
    &mut marked,
    &mut passing,
  );

  marked
}

/// The packages a set of changed paths marks, by the rule in the order the rule states it.
pub fn select_packages(repo: &Repository, layout: &Layout, changed: &[String]) -> Selection {
  let root = repo.root.as_path();
  let reach = reach(root, layout, changed);
  let mut selection = Selection {
    crates: reached_crates(layout, &reach),
    unknown: reach.unknown.clone(),
    ..Selection::default()
  };
  // The packages whose mark is passed on to their dependents: every mark but one by `reads` alone.
  let mut passing = HashSet::new();
  // The paths of this repository's own files: the Rust workspace's, a crate's folder wherever it stands
  // included, mark crates, and the rule below reads the rest.
  let own_files = |paths: &[String]| -> Vec<String> {
    paths
      .iter()
      .filter(|path| own_project_of(&layout.projects, path).is_none())
      .cloned()
      .collect()
  };
  let in_repository = own_files(&reach.paths);

  for path in reach.paths.iter().chain(&reach.documents) {
    for project in projects_marked_by(&layout.projects, path) {
      selection.projects.entry(project.dir.clone()).or_insert_with(|| path.clone());
    }
  }

  for tool in &layout.tools {
    let held = reach.paths.iter().find(|path| tool.holds(path)).cloned().map(ToolReason::Holds);
    let reason = held.or_else(|| {
      tool
        .crate_run(&layout.crates, &selection.crates)
        .map(|name| ToolReason::Runs(name.to_owned()))
    });

    if let Some(reason) = reason {
      selection.tools.insert(tool.dir.clone(), reason);
    }
  }

  // A project declaring its tests is marked by any path one of them reaches, wherever it stands.
  let mut graph = import_graph(root, layout);

  for project in &layout.projects {
    let Some(Ok(narrowing)) = &project.narrowing else { continue };

    if selection.projects.contains_key(&project.dir) {
      continue;
    }

    let mut owes =
      |paths: &[String]| !narrowed_tests(repo, layout, &mut graph, project, narrowing, paths).is_empty();

    // The whole change is asked first, so a project it owes nothing is read once and not once for every path.
    if owes(changed)
      && let Some(path) = changed.iter().find(|path| owes(std::slice::from_ref(*path)))
    {
      selection.projects.insert(project.dir.clone(), path.clone());
    }
  }

  for path in &reach.documents {
    for one in &layout.packages {
      if let Some(glob) = one.reads.iter().find(|glob| glob_matches(glob, path)) {
        let reason = MarkReason::Reads {
          path: path.clone(),
          glob: glob.clone(),
        };

        mark(&mut selection.marked, &mut passing, &one.name, reason, false);
      }
    }
  }

  for path in in_repository.iter().filter(|path| !is_workspace_path(&layout.crates, path)) {
    if let Some(owner) = layout.owner_of(path) {
      mark(
        &mut selection.marked,
        &mut passing,
        &owner.name,
        MarkReason::Owner { path: path.clone() },
        true,
      );
      continue;
    }

    if layout.root_configuration.contains(&path.as_str()) {
      for one in &layout.packages {
        mark(
          &mut selection.marked,
          &mut passing,
          &one.name,
          MarkReason::Root { path: path.clone() },
          true,
        );
      }
      continue;
    }

    let readers: Vec<(&PackageDeclaration, &String)> = layout
      .packages
      .iter()
      .filter_map(|one| one.reads.iter().find(|glob| glob_matches(glob, path)).map(|glob| (one, glob)))
      .collect();

    // A path a tool checked by its manifest holds is claimed by that tool's check, and one a project of its
    // own declares it reads by that project's.
    if readers.is_empty()
      && (checked_tool_of(&layout.tools, path).is_some()
        || layout.projects.iter().any(|one| one.reads.iter().any(|glob| glob_matches(glob, path))))
    {
      continue;
    }

    if readers.is_empty() {
      for one in &layout.packages {
        mark(
          &mut selection.marked,
          &mut passing,
          &one.name,
          MarkReason::Unclaimed { path: path.clone() },
          true,
        );
      }
      continue;
    }

    for (one, glob) in readers {
      let reason = MarkReason::Reads {
        path: path.clone(),
        glob: glob.clone(),
      };

      mark(&mut selection.marked, &mut passing, &one.name, reason, false);
    }
  }

  // A launched file is reached by a change to itself or to anything it loads, and a launched crate by a
  // change anywhere inside its directory. A launched file may open a document itself.
  let launched_over: Vec<String> = own_files(changed).into_iter().chain(in_repository.clone()).collect();

  for one in &layout.packages {
    for launched in &one.runs {
      let crate_dir = launched.trim_end_matches('/');
      let reached = match layout.crates.iter().find(|candidate| candidate.dir == crate_dir) {
        Some(found) => {
          launched_over.iter().find(|path| path.starts_with(&format!("{}/", found.dir))).cloned()
        }
        None => {
          let closure = graph.closure(launched);

          launched_over.iter().find(|path| closure.reaches(path)).cloned()
        }
      };

      if let Some(path) = reached {
        let reason = MarkReason::Runs {
          launched: launched.clone(),
          path,
        };

        mark(&mut selection.marked, &mut passing, &one.name, reason, true);
      }
    }
  }

  mark_dependents(
    layout.packages.iter().map(|one| (one.name.as_str(), one.dependencies.as_slice())),
    &mut selection.marked,
    &mut passing,
  );

  for one in layout.packages.iter().filter(|one| one.always) {
    mark(&mut selection.marked, &mut passing, &one.name, MarkReason::Always, false);
  }

  selection
}

/// The test files a selection runs: those inside a marked package, and those inside no package and no
/// project of its own, which no rule could have left out.
pub fn selected_tests(layout: &Layout, selection: &Selection, tests: &[String]) -> Vec<String> {
  tests
    .iter()
    .filter(|file| own_project_of(&layout.projects, file).is_none())
    .filter(|file| layout.owner_of(file).is_none_or(|owner| selection.marked.contains_key(&owner.name)))
    .cloned()
    .collect()
}

/// What a selected run says first: every package, marked or not, the marked ones with the reason they were
/// marked and how many more there were; then the projects of their own, the tools checked by their manifest and
/// the crates.
pub fn selection_lines(layout: &Layout, selection: &Selection) -> Vec<String> {
  let said = &SUITE.selection;
  let mut lines = Vec::new();

  if !layout.packages.is_empty() {
    lines.push(fill_marks(
      &said.heading,
      &[
        ("marked", &selection.marked.len().to_string()),
        ("packages", &layout.packages.len().to_string()),
      ],
    ));
  }

  for one in &layout.packages {
    lines.push(match selection.marked.get(&one.name) {
      None => fill_marks(&said.unmarked, &[("name", &one.name)]),
      Some(reasons) => {
        let more = if reasons.len() > 1 {
          fill_marks(&said.more, &[("count", &(reasons.len() - 1).to_string())])
        } else {
          String::new()
        };

        fill_marks(&said.marked, &[("name", &one.name), ("reason", &reasons[0].text()), ("more", &more)])
      }
    });
  }

  for one in &layout.projects {
    lines.push(match selection.projects.get(&one.dir) {
      None => fill_marks(&said.project_unmarked, &[("dir", &one.dir)]),
      Some(path) if own_project_of(&layout.projects, path).is_some_and(|holder| holder.dir == one.dir) => {
        fill_marks(&said.project_marked, &[("dir", &one.dir), ("path", path)])
      }
      Some(path) => fill_marks(&said.project_reads, &[("dir", &one.dir), ("path", path)]),
    });
  }

  for one in &layout.tools {
    lines.push(match selection.tools.get(&one.dir) {
      None => fill_marks(&said.tool_unmarked, &[("dir", &one.dir)]),
      Some(ToolReason::Holds(path)) => fill_marks(&said.tool_marked, &[("dir", &one.dir), ("path", path)]),
      Some(ToolReason::Runs(name)) => fill_marks(&said.tool_runs, &[("dir", &one.dir), ("name", name)]),
    });
  }

  for one in &layout.crates {
    lines.push(match selection.crates.get(&one.name) {
      None => fill_marks(&said.crate_unmarked, &[("dir", &one.dir)]),
      Some(reasons) => fill_marks(&said.crate_marked, &[("dir", &one.dir), ("reason", &reasons[0].text())]),
    });
  }

  lines
}
