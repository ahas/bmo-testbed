//! What a change touches, for the change check (docs/checks.md, 「The change check」): the crates it
//! reaches, the test files it reaches, and the projects of their own, the tools checked by their manifest
//! and the packages declaring a check it reaches.
//! The rule is stated here once; a finer selection by a change's impact replaces this one function.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use bmo_testbed_core::declaration::{Repository, TestReads, glob_matches};

use crate::check::PassedGround;
use crate::crates::{CrateDeclaration, workspace_crates};
use crate::outside_change::Moved;
use crate::resolution::ImportGraph;
use crate::run::test_files;
use crate::selection::{Layout, MarkReason, import_graph, select_crates};
use crate::test_targets::{TargetTests, owed_tests};
use crate::tool_checks::{CheckedTool, package_check};
use crate::workspace::{Narrowing, OwnProject, project_test_files, projects_marked_by};

/// What a change touches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Touched {
  /// The crates owed a `cargo check`: those it reaches and every one depending on them.
  pub checked_crates: Vec<String>,
  /// The crates whose tests it owes: those a changed path belongs to or declares it reads.
  pub tested_crates: Vec<String>,
  /// The tests of the crates among them whose only changed paths are test files, each target those reach,
  /// whole or by its modules' filters; a tested crate not here owes its tests whole.
  pub targets: Vec<TargetTests>,
  /// The TypeScript test files it owes: each changed itself, loading a changed file, or declared in a
  /// `[[test.reads]]` table to read a changed path.
  pub tests: Vec<String>,
  /// The projects of their own whose check it owes, each holding a changed path, declaring it reads one, or
  /// narrowed and owing some of its tests.
  pub projects: Vec<OwnProject>,
  /// The test files each narrowed project owes, by its directory, each a path from the repository's root.
  pub project_tests: BTreeMap<String, Vec<String>>,
  /// The tools checked by their manifest whose check it owes, each holding a changed path, and the check of each
  /// package declaring one that a changed path belongs to or matches a `reads` glob of.
  pub tools: Vec<CheckedTool>,
}

// Whether any of the globs matches the path.
fn matches_any(globs: &[String], path: &str) -> bool {
  globs.iter().any(|glob| glob_matches(glob, path))
}

// Whether a changed path is one every test of a narrowed project stands on: its manifest, a declared
// language's lockfile, its runner's configuration, any compiler configuration inside it, its own path where a
// submodule's pin moved, or anything a file its runner preloads reaches.
fn moves_every_test(repo: &Repository, graph: &mut ImportGraph, dir: &str, changed: &[String]) -> bool {
  let languages = repo.declaration.test.languages();
  let own: Vec<String> = languages
    .iter()
    .flat_map(|language| language.lockfile().into_iter().chain(language.configuration_file()))
    .chain(["package.json"])
    .map(|name| format!("{dir}/{name}"))
    .collect();
  let compiler = |path: &String| {
    let name = path.rsplit('/').next().unwrap_or_default();

    path.starts_with(&format!("{dir}/"))
      && (name.starts_with("tsconfig") || name.starts_with("jsconfig"))
      && name.ends_with(".json")
  };

  if changed.iter().any(|path| path == dir || own.contains(path) || compiler(path)) {
    return true;
  }

  languages.iter().filter_map(|language| language.configuration_file()).any(|name| {
    let configuration = format!("{dir}/{name}");

    preloads(&repo.root.join(&configuration)).iter().any(|named| {
      // A path written bare names the file standing there, not a package.
      let spelled = if repo.root.join(dir).join(named).is_file() && !named.starts_with('.') {
        format!("./{named}")
      } else {
        named.clone()
      };

      graph.resolve(&configuration, &spelled).iter().any(|file| {
        let closure = graph.closure(file);

        changed.iter().any(|path| closure.reaches(path))
      })
    })
  })
}

// What a runner's configuration preloads ahead of its tests, for every run and for a test run alone.
fn preloads(configuration: &Path) -> Vec<String> {
  let Some(read) = std::fs::read_to_string(configuration)
    .ok()
    .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
  else {
    return Vec::new();
  };
  let named = |value: Option<&toml::Value>| match value {
    Some(toml::Value::String(one)) => vec![one.clone()],
    Some(toml::Value::Array(many)) => {
      many.iter().filter_map(|one| one.as_str().map(str::to_owned)).collect()
    }
    _ => Vec::new(),
  };
  let mut all = named(read.get("preload"));

  all.extend(named(read.get("test").and_then(|test| test.get("preload"))));
  all
}

// The test files a narrowed project owes: all of them where the change moves what they all stand on, or else
// each changed itself, declared to read a changed path, or loading a changed file.
pub(crate) fn narrowed_tests(
  repo: &Repository,
  layout: &Layout,
  graph: &mut ImportGraph,
  project: &OwnProject,
  narrowing: &Narrowing,
  changed: &[String],
) -> Vec<String> {
  let files = project_test_files(&repo.root, project, &layout.projects, narrowing);

  if moves_every_test(repo, graph, &project.dir, changed) {
    return files;
  }

  let reaching: Vec<Vec<String>> = narrowing
    .test_reads
    .iter()
    .filter(|one| changed.iter().any(|path| matches_any(&one.paths, path)))
    .map(|one| one.files.iter().map(|glob| format!("{}/{glob}", project.dir)).collect())
    .collect();

  files
    .into_iter()
    .filter(|file| {
      changed.contains(file) || reaching.iter().any(|globs| matches_any(globs, file)) || {
        let closure = graph.closure(file);

        changed.iter().any(|path| closure.reaches(path))
      }
    })
    .collect()
}

// Whether a crate was marked for a path of its own rather than through another crate or the workspace's
// root, which every crate's check answers for and no crate's tests do.
fn touched_itself(reasons: &[MarkReason]) -> bool {
  reasons
    .iter()
    .any(|reason| matches!(reason, MarkReason::Owner { .. } | MarkReason::Reads { .. }))
}

// The targets owing both changes: one whole in either takes the other's filters, and two filtered sets that
// share none drop the target.
fn shared_targets(owed: &[&TargetTests], within: &[&TargetTests]) -> Vec<TargetTests> {
  owed
    .iter()
    .filter_map(|one| {
      let other = within.iter().find(|other| other.target == one.target)?;
      let filters = match (one.filters.is_empty(), other.filters.is_empty()) {
        (true, _) => other.filters.clone(),
        (_, true) => one.filters.clone(),
        _ => {
          let shared: Vec<String> =
            one.filters.iter().filter(|filter| other.filters.contains(filter)).cloned().collect();

          if shared.is_empty() {
            return None;
          }

          shared
        }
      };

      Some(TargetTests {
        filters,
        ..(*one).clone()
      })
    })
    .collect()
}

// What a crate owes for the change's own test files alone: none where it changed none, else their targets,
// which are `whole` where one of those files owes the crate's tests whole; no target stands for all of them.
fn own_tests(
  repo: &Repository,
  krate: &CrateDeclaration,
  changed: &[String],
  whole: &[&TargetTests],
) -> Option<Vec<TargetTests>> {
  let dir = if krate.dir.is_empty() { "tests/".to_owned() } else { format!("{}/tests/", krate.dir) };
  let tests: Vec<String> = changed.iter().filter(|path| path.starts_with(&dir)).cloned().collect();

  (!tests.is_empty()).then(|| {
    owed_tests(&repo.root, krate, &tests)
      .unwrap_or_else(|| whole.iter().map(|one| (*one).clone()).collect())
  })
}

/// What a change of `changed` owes of `owed`, its own reading, over the ground of a pass: only what the change
/// and either the paths changed since it or what moved outside them reach. With all of it moved the crates are
/// the change's own. Where the ground is a rebase alone, a reached crate owes the change's own test files.
pub fn narrowed(repo: &Repository, owed: Touched, ground: &PassedGround, changed: &[String]) -> Touched {
  let since = ground.paths.as_slice();
  let layout = Layout::of_parts(repo, workspace_crates(&repo.root).unwrap_or_default());
  let reasons = select_crates(&layout, since);
  let within = touched(repo, since);
  let mut kept = owed.clone();

  // A moved dependency of a crate under test in another repository leaves nothing of a rebase to stand on.
  let moved = match &ground.moved {
    Moved::Reaching(crates)
      if ground.rebased && crates.iter().any(|one| owed.tested_crates.contains(one)) =>
    {
      &Moved::All
    }
    other => other,
  };
  let reached: &[String] = match moved {
    Moved::Reaching(crates) => crates,
    Moved::Nothing | Moved::All => &[],
  };

  if *moved != Moved::All {
    kept
      .checked_crates
      .retain(|name| within.checked_crates.contains(name) || reached.contains(name));
    kept.tested_crates.clear();
    kept.targets.clear();

    for name in &owed.tested_crates {
      let mine: Vec<&TargetTests> = owed.targets.iter().filter(|one| one.krate == *name).collect();

      // What a reached crate stands on moved, so it owes the change's own tests of it.
      if reached.contains(name) {
        kept.tested_crates.push(name.clone());
        kept.targets.extend(mine.into_iter().cloned());
        continue;
      }

      if !within.checked_crates.contains(name) {
        continue;
      }

      if ground.rebased {
        let own = layout.crates.iter().find(|one| one.name == *name);
        if let Some(targets) = own.and_then(|one| own_tests(repo, one, changed, &mine)) {
          kept.tested_crates.push(name.clone());
          kept.targets.extend(targets);
        }

        continue;
      }

      // Targets narrow only where nothing but the crate's own paths reached it: a changed dependency or root
      // file owes the crate whole, whatever test files changed beside it.
      // A crate marked for its own path is not marked again as a dependent, so its dependencies are asked too.
      let passes = |name: &String| {
        reasons
          .get(name)
          .is_some_and(|all| all.iter().any(|reason| !matches!(reason, MarkReason::Reads { .. })))
      };
      let own_paths_alone = reasons
        .get(name)
        .is_some_and(|all| all.iter().all(|reason| matches!(reason, MarkReason::Owner { .. })))
        && !layout.crates.iter().any(|one| one.name == *name && one.dependencies.iter().any(passes));
      let theirs: Vec<&TargetTests> =
        within.targets.iter().filter(|one| own_paths_alone && one.krate == *name).collect();
      let targets = match (mine.is_empty(), theirs.is_empty()) {
        (true, true) => Vec::new(),
        (true, false) => theirs.into_iter().cloned().collect(),
        (false, true) => mine.into_iter().cloned().collect(),
        (false, false) => {
          let shared = shared_targets(&mine, &theirs);

          if shared.is_empty() {
            continue;
          }

          shared
        }
      };

      kept.tested_crates.push(name.clone());
      kept.targets.extend(targets);
    }
  }

  kept.tests.retain(|file| within.tests.contains(file));
  kept.projects.retain(|one| within.projects.iter().any(|other| other.dir == one.dir));
  kept.project_tests.retain(|dir, files| {
    let theirs = within.project_tests.get(dir);

    files.retain(|file| theirs.is_some_and(|theirs| theirs.contains(file)));
    !files.is_empty()
  });
  kept.tools.retain(|one| within.tools.iter().any(|other| other.dir == one.dir));
  kept
}

/// What a change of these paths touches in the repository's checkout.
pub fn touched(repo: &Repository, changed: &[String]) -> Touched {
  let root = repo.root.as_path();
  let layout = Layout::of_parts(repo, workspace_crates(root).unwrap_or_default());
  let marked = select_crates(&layout, changed);
  let tools = layout
    .tools
    .iter()
    .filter(|one| changed.iter().any(|path| one.holds(path)))
    .cloned()
    .chain(
      layout
        .packages
        .iter()
        .filter(|one| {
          changed.iter().any(|path| {
            layout.owner_of(path).is_some_and(|owner| owner.name == one.name)
              || one.reads.iter().any(|glob| glob_matches(glob, path))
          })
        })
        .filter_map(package_check),
    )
    .collect();
  let changed_set: HashSet<&String> = changed.iter().collect();
  let mut graph = import_graph(root, &layout);
  let project_tests: BTreeMap<String, Vec<String>> = layout
    .projects
    .iter()
    .filter_map(|one| {
      let narrowing = one.narrowing.as_ref()?.as_ref().ok()?;
      let tests = narrowed_tests(repo, &layout, &mut graph, one, narrowing, changed);

      (!tests.is_empty()).then(|| (one.dir.clone(), tests))
    })
    .collect();
  let projects = layout
    .projects
    .iter()
    .filter(|one| {
      project_tests.contains_key(&one.dir)
        || changed
          .iter()
          .any(|path| projects_marked_by(&layout.projects, path).iter().any(|marked| marked.dir == one.dir))
    })
    .cloned()
    .collect();
  let reaching_reads: Vec<&TestReads> = repo
    .declaration
    .test
    .reads
    .iter()
    .filter(|one| changed.iter().any(|path| matches_any(&one.paths, path)))
    .collect();
  let tests = test_files(repo)
    .into_iter()
    .filter(|file| {
      changed_set.contains(file) || reaching_reads.iter().any(|one| matches_any(&one.files, file)) || {
        let closure = graph.closure(file);

        changed.iter().any(|path| closure.reaches(path))
      }
    })
    .collect();

  let tested: Vec<(&String, &Vec<MarkReason>)> =
    marked.iter().filter(|(_, reasons)| touched_itself(reasons)).collect();
  let targets = tested
    .iter()
    .filter_map(|(name, reasons)| {
      let krate = layout.crates.iter().find(|one| one.name == **name)?;
      let mut paths = Vec::new();

      for reason in reasons.iter() {
        match reason {
          MarkReason::Owner { path } => paths.push(path.clone()),
          MarkReason::Reads { .. } => return None,
          _ => {}
        }
      }

      owed_tests(root, krate, &paths)
    })
    .flatten()
    .collect();

  Touched {
    checked_crates: marked.keys().cloned().collect(),
    tested_crates: tested.iter().map(|(name, _)| (*name).clone()).collect(),
    targets,
    tests,
    projects,
    project_tests,
    tools,
  }
}
