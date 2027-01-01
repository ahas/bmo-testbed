//! A run as the runners are handed it: its words, its shares and the repositories placed under the bench,
//! each at the path that lets a checkout reach its siblings by the paths it names them by here.

use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest as _, Sha256};

use bmo_testbed_core::declaration::{Declaration, Repository};
use bmo_testbed_core::languages::LANGUAGES;
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::turn::Env;
use bmo_testbed_core::turn_runs::TurnRun;
use bmo_testbed_core::verb::BINARY;
use bmo_testbed_deploy::expansion::{Reach, normalize, outside_trees};
use bmo_testbed_suite::quick::shared_versions::checkout_shared_text;
use bmo_testbed_suite::setup::setup_lines;
use bmo_testbed_suite::shared_units::sourced_packages;
use bmo_testbed_suite::workspace::own_projects;

use super::{PlanTools, git, git_line};
use crate::placement::named_paths::{bound, spellings};
use crate::placement::{laid, reads};
use crate::shell::{basename, expanded, program_of, script_of, split};

/// Whether the words name an absolute path of this machine, the checkout's own among them: the runners are
/// handed the words as they stand, so none such may go.
pub fn names_a_path(words: &[String], top: &Path, home: &Path) -> bool {
  !spellings(words, top).is_empty() || bound(words, top, home.to_str()).is_some()
}

/// Whether the words split into shares: the testbed's own `cargo test` and `suite`, wrapped or not, since
/// they alone read the share they are handed.
pub fn splits(words: &[String]) -> bool {
  let Some(words) = unwrapped(words) else { return false };

  match words {
    [first, verb, ..] if first == BINARY && verb == "suite" => true,
    [first, verb, sub, rest @ ..] if first == BINARY && verb == "cargo" => {
      (sub == "test" || sub == "t")
        && !rest
          .iter()
          .take_while(|word| *word != "--")
          .any(|word| word == "--doc" || word == "--no-run")
    }
    _ => false,
  }
}

// The words past the testbed's `run` and `step` wrapping them; none where one hands no command.
fn unwrapped(mut words: &[String]) -> Option<&[String]> {
  while let [first, verb, rest @ ..] = words {
    if first != BINARY || !["step", "run"].contains(&verb.as_str()) {
      break;
    }

    let at = rest.iter().position(|word| word == "--")?;

    words = &rest[at + 1..];
  }

  Some(words)
}

/// How many shares a split run is given by the mean time of its past runs.
pub fn shares(mean: Option<f64>) -> u64 {
  mean
    .map_or(1.0, |mean| (mean / RUNNERS.send.share_seconds as f64).ceil())
    .clamp(1.0, RUNNERS.send.most_shares as f64) as u64
}

/// Every version of `package` a lockfile tracked at `commit` locks, each once and sorted; a lockfile of an
/// installed package aside.
pub fn locked_at(checkout: &Path, commit: &str, package: &str) -> Result<Vec<String>, String> {
  let listed = git_line(checkout, &["ls-tree", "-r", "-z", "--name-only", commit])?;
  let mut versions = BTreeSet::new();

  for path in listed.split('\0').map(Path::new) {
    if path.components().any(|part| part.as_os_str() == "node_modules") {
      continue;
    }

    let name = path.file_name().and_then(|name| name.to_str());
    let language = LANGUAGES.iter().find(|language| name.is_some() && language.lockfile() == name);

    if let Some(language) = language {
      let text = git(checkout, &["show", &format!("{commit}:{}", path.display())], &[])?;

      versions.extend(language.locked_versions(&String::from_utf8_lossy(&text), package));
    }
  }

  Ok(versions.into_iter().collect())
}

/// The mean time the past runs ran; none where there is none.
pub fn mean_seconds(past: &[TurnRun]) -> Option<f64> {
  let total: f64 = past.iter().map(|run| run.ran_seconds).sum();

  (!past.is_empty()).then(|| total / past.len() as f64)
}

/// One repository placed under the bench.
#[derive(Clone, Debug)]
pub struct Tree {
  /// The repository holding its objects.
  pub top: PathBuf,
  /// What goes up in place of the working tree at `top`: a close's bench holds a copy of it that is no
  /// repository.
  pub laid: Option<Content>,
  /// The commit that goes up in place of the working tree.
  pub commit: Option<String>,
  /// Its folder under the bench.
  pub at: String,
  pub origin: String,
  /// What its declaration says is no personal data.
  pub allowed: Vec<String>,
}

/// A copy of a repository's folders.
#[derive(Clone, Debug)]
pub struct Content {
  /// The folder standing for the repository's top.
  pub root: PathBuf,
  /// The folders under it that were copied, from the top; empty where the whole repository was.
  pub paths: Vec<String>,
}

// A repository to place: where its objects are, the path its top is named by here, and its copy.
struct Placed {
  top: PathBuf,
  at: PathBuf,
  laid: Option<Content>,
}

/// The checkout and every tree outside it a run reads, the checkout first. A layout that would take a folder
/// above the home into the bench is refused.
pub fn trees(checkout: &Path, home: &Path) -> Result<Vec<Tree>, String> {
  let mut named = laid::outside(checkout).unwrap_or_else(|| {
    outside_trees(checkout, checkout, Reach::Chained).map_err(|why| laid::one_line(&why))
  })?;

  if let Ok(repo) = Repository::read(checkout) {
    named.extend(reads::sibling_trees(&repo.declaration, checkout)?);
  }

  placed_trees(checkout, &named, home)
}

/// The checkout and the repositories of the `named` paths beside it, placed as `trees` places them.
pub fn placed_trees(checkout: &Path, named: &[PathBuf], home: &Path) -> Result<Vec<Tree>, String> {
  let records = laid::read(checkout);
  // Each tree's repository, at the path it is named by here, a link among them left as it is.
  let mut tops = vec![Placed {
    top: checkout.to_path_buf(),
    at: checkout.to_path_buf(),
    laid: None,
  }];

  for named in named.iter().map(|tree| normalize(tree)) {
    let unread = |why: std::io::Error| format!("{}: {why}", named.display());
    let real = std::fs::canonicalize(&named).map_err(unread)?;
    // Asked before git, which would take a copy that is no repository for one around it.
    let copied = laid::source_of(&records, &real).filter(|(at, _)| *at != checkout);
    let (top, source) = match copied {
      Some((at, from)) => {
        let top = PathBuf::from(git_line(from, &["rev-parse", "--show-toplevel"])?);

        (top, from.join(real.strip_prefix(at).map_err(|why| why.to_string())?))
      }
      None => (PathBuf::from(git_line(&real, &["rev-parse", "--show-toplevel"])?), real.clone()),
    };

    if copied.is_none() && top == checkout {
      continue;
    }

    let within = source.strip_prefix(&top).map_err(|why| why.to_string())?.components().count();
    let at = named.ancestors().nth(within).unwrap_or(&named).to_path_buf();
    let laid = match copied {
      Some((copy, from)) => {
        let path = from.strip_prefix(&top).map_err(|why| why.to_string())?;

        // A link into a repository is copied under a name its folders there do not end with, where its files
        // would be taken for deleted.
        if !copy.ends_with(path) {
          return Err(fill_marks(&RUNNERS.words.linked_within, &[("path", &named.display().to_string())]));
        }

        let path = path.to_string_lossy();

        Some(Content {
          root: real.ancestors().nth(within).unwrap_or(&real).to_path_buf(),
          paths: Some(path.into_owned()).filter(|path| !path.is_empty()).into_iter().collect(),
        })
      }
      None => None,
    };
    let Some(placed) = tops.iter_mut().find(|placed| placed.at == at) else {
      tops.push(Placed { top, at, laid });
      continue;
    };

    // Two folders copied from one repository go up together.
    if let (Some(known), Some(more)) = (&mut placed.laid, laid)
      && placed.top == top
    {
      if more.paths.is_empty() {
        known.paths.clear();
      } else if !known.paths.is_empty() {
        known.paths.extend(more.paths);
        known.paths.sort();
        known.paths.dedup();
      }
    }
  }

  let mut shared = checkout.parent().unwrap_or(checkout).to_path_buf();

  for Placed { at, .. } in &tops {
    while !at.parent().unwrap_or(at).starts_with(&shared) {
      shared.pop();
    }
  }

  if home.starts_with(&shared) && home != shared {
    return Err(RUNNERS.words.far_apart.clone());
  }

  tops
    .into_iter()
    .map(
      |Placed {
         top,
         at: named,
         laid,
       }| {
        let at = named.strip_prefix(&shared).map_err(|why| why.to_string())?;
        let at = at
          .components()
          .filter_map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
          })
          .collect::<Vec<_>>()
          .join("/");
        let origin = origin_of(&top)?;
        let allowed = Repository::read(&top)
          .map(|repo| repo.declaration.check.personal_data_allowed)
          .unwrap_or_default();

        Ok(Tree {
          top,
          laid,
          commit: None,
          at,
          origin,
          allowed,
        })
      },
    )
    .collect()
}

// The folder under the bench the shared versions' repository is placed in, under the name declared for it.
const SHARED_AT: &str = "shared";

/// The shared versions a check of a sent run reads: their checkout here and the commit of its main branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Baseline {
  pub root: PathBuf,
  pub head: String,
}

impl Baseline {
  /// The checkout at `root` at its main branch's head, its remote asked first.
  pub fn of(root: &Path) -> Result<Self, String> {
    let repo = Repository::read(root).map_err(|refusal| refusal.0)?;
    let main = MainBranch::new(root, &repo.declaration.check.main);
    // A remote that cannot be asked leaves the head to what this machine already knows of it.
    let _ = main.fetch();

    Ok(Self {
      root: root.to_path_buf(),
      head: main.head()?,
    })
  }
}

/// `trees`, the checkout first, with the repository of the shared versions the declaration names, at its main
/// branch's commit, which is what a gate here reads; none where it names none. A close's bench holds it as a copy
/// that is no repository, which goes up as it was laid, with no commit answered. A tree already going under that
/// name stands for it, and refuses the run where its shared versions are not the ones read here, since the check
/// there would read them.
pub fn with_shared(
  trees: &mut Vec<Tree>,
  declaration: &Declaration,
  env: &Env,
) -> Result<Option<Baseline>, String> {
  let Some((name, there)) = reads::shared_repository(declaration, env)? else {
    return Ok(None);
  };

  if !matches!(Path::new(&name).components().collect::<Vec<_>>()[..], [Component::Normal(_)]) {
    return Err(fill_marks(&RUNNERS.words.shared_name, &[("repository", &name)]));
  }

  let records = trees.first().map_or_else(Vec::new, |own| laid::read(&own.top));
  let (top, laid, baseline) = match laid::copy_of(&records, &there.root) {
    Some(copy) => (copy.top, Some(copy.content), None),
    None => {
      let baseline = Baseline::of(&there.root)?;
      let top = PathBuf::from(git_line(&there.root, &["rev-parse", "--show-toplevel"])?);

      (top, None, Some(baseline))
    }
  };
  let going = trees.iter().find(|tree| {
    let root = tree.laid.as_ref().map_or(&tree.top, |content| &content.root);

    Repository::read(root).is_ok_and(|repo| repo.name() == name)
  });
  let Some(going) = going else {
    trees.push(Tree {
      origin: origin_of(&top)?,
      at: format!("{SHARED_AT}/{name}"),
      allowed: there.declaration.check.personal_data_allowed,
      laid,
      commit: baseline.as_ref().map(|read| read.head.clone()),
      top,
    });
    return Ok(baseline);
  };
  let file = &QUICK_CHECKS.shared_versions.file;
  let sent = match (&going.commit, &going.laid) {
    (Some(commit), _) => git(&going.top, &["show", &format!("{commit}:{file}")], &[]).ok(),
    (None, laid) => {
      std::fs::read(laid.as_ref().map_or(&going.top, |content| &content.root).join(file)).ok()
    }
  };

  if sent != Some(checkout_shared_text(&there, env)?.into_bytes()) {
    return Err(fill_marks(&RUNNERS.words.shared_moved, &[("repository", &name)]));
  }

  Ok(baseline)
}

// A close's bench names no remote of its own: the repository it was laid from does.
fn origin_of(top: &Path) -> Result<String, String> {
  let records = laid::read(top);
  let from = laid::source_of(&records, top).map_or(top, |(_, from)| from);

  git_line(from, &["config", "--get", "remote.origin.url"])
}

/// The programs a runner needs for the repository beside those of `asked`: those its declaration names for its
/// tests or gives with a tool, and those its setup lines and `commands` run. Where a command runs the suite, or
/// a deployment's `gate` asks, the projects' check scripts are read too.
pub fn needed_programs(
  repo: &Repository,
  asked: &[String],
  commands: &[Vec<String>],
  gate: bool,
) -> Vec<String> {
  let test = &repo.declaration.test;
  let given = test.tool.iter().flat_map(|tool| tool.programs.keys());
  let mut programs: BTreeSet<String> = asked.iter().chain(&test.programs).chain(given).cloned().collect();
  let mut run = Ran {
    programs: BTreeSet::new(),
    suite: gate,
  };

  for line in setup_lines(repo) {
    run.line(&line);
  }

  for words in commands {
    run.words(words);
  }

  let projects = own_projects(repo);
  let mut scripted = Ran {
    programs: BTreeSet::new(),
    suite: false,
  };

  if run.suite {
    for project in &projects {
      if let Some(script) = check_script(repo, &project.dir) {
        scripted.line(&script);
      }
    }
  }

  // A project's own package gives a program by its name in its scripts, which no runner has to.
  let folders: Vec<PathBuf> = std::iter::once(repo.root.clone())
    .chain(projects.iter().map(|project| repo.root.join(&project.dir)))
    .collect();
  let packaged =
    |program: &str| folders.iter().any(|folder| folder.join("node_modules/.bin").join(program).exists());

  let found = |program: &str| installed(&repo.root, program).filter(|_| !packaged(program));
  // A script also finds what its project's packages give, so a name an npm package gives here is one of those.
  let of_a_package = |file: &Path| {
    std::fs::canonicalize(file)
      .is_ok_and(|file| file.components().any(|part| part.as_os_str() == "node_modules"))
  };

  programs.extend(run.programs.into_iter().filter(|program| found(program).is_some()));
  programs.extend(
    scripted
      .programs
      .into_iter()
      .filter(|program| found(program).is_some_and(|file| !of_a_package(&file))),
  );
  programs.into_iter().collect()
}

fn check_script(repo: &Repository, project: &str) -> Option<String> {
  let manifest = std::fs::read_to_string(repo.root.join(project).join("package.json")).ok()?;
  let manifest: serde_json::Value = serde_json::from_str(&manifest).ok()?;

  manifest["scripts"][&repo.declaration.projects.check_script].as_str().map(str::to_owned)
}

// What command lines and words run by name, and whether one of them is the testbed's suite.
struct Ran {
  programs: BTreeSet<String>,
  suite: bool,
}

impl Ran {
  fn line(&mut self, line: &str) {
    for command in split(line).commands {
      let words: Vec<String> =
        command.words.iter().flat_map(|word| expanded(word, &HashMap::new())).collect();

      self.words(&words);
    }
  }

  fn words(&mut self, words: &[String]) {
    let Some(words) = unwrapped(words) else { return };
    let Some(run) = program_of(words) else { return };

    // `command -v` asks after a program and runs none.
    if words
      .windows(2)
      .any(|pair| pair[0] == "command" && ["-v", "-V"].contains(&pair[1].as_str()))
    {
      return;
    }

    if let Some(script) = script_of(&run) {
      self.line(&script);
      return;
    }

    if run.program == BINARY {
      match run.args.split_first() {
        Some((verb, _)) if verb == "suite" => self.suite = true,
        Some((verb, rest)) if verb == "cargo" => self.cargo(rest),
        _ => {}
      }

      return;
    }

    // A program a line names by a path is the checkout's own.
    let named = words.iter().find(|word| basename(word) == run.program);

    if named.is_some_and(|word| !word.contains('/')) {
      if run.program == "cargo" {
        self.cargo(&run.args);
      }

      self.programs.insert(run.program);
    }
  }

  // Cargo runs a plugin as a program of its own.
  fn cargo(&mut self, args: &[String]) {
    let verb = args.iter().find(|word| !word.starts_with(['-', '+']));

    self.programs.extend(verb.map(|verb| format!("cargo-{verb}")));
  }
}

// The file this machine's shell finds the name as, none where it is no program of its own: a word of the
// shell's own, `cd` or `export`, is answered by its name alone.
fn installed(checkout: &Path, program: &str) -> Option<PathBuf> {
  let done = Command::new("sh")
    .args(["-c", "command -v -- \"$1\"", "sh", program])
    .current_dir(checkout)
    .stdin(Stdio::null())
    .output()
    .ok()
    .filter(|done| done.status.success() && done.stdout.starts_with(b"/"))?;

  Some(PathBuf::from(String::from_utf8_lossy(&done.stdout).trim_end()))
}

/// The tools of this machine the runner installs, and the dependency cache's key.
pub fn tools(checkout: &Path) -> Result<(PlanTools, String), String> {
  let version = |program: &str| {
    let done = Command::new(program)
      .arg("--version")
      .current_dir(checkout)
      .stdin(Stdio::null())
      .output()
      .ok()
      .filter(|done| done.status.success())?;

    Some(String::from_utf8_lossy(&done.stdout).trim().to_owned())
  };
  let rust = version("rustc")
    .and_then(|said| said.split_whitespace().nth(1).map(str::to_owned))
    .ok_or_else(|| RUNNERS.words.no_rust.clone())?;
  let bun = version("bun").unwrap_or_else(|| "latest".to_owned());
  // The outside crates alone: a version of the repository's own packages moving leaves the cache standing.
  let mut hash = Sha256::new();

  hash.update(format!("{:?}", sourced_packages(checkout).unwrap_or_default()));

  let cache = format!("runner-{rust}-{}", &format!("{:x}", hash.finalize())[..16]);

  Ok((PlanTools { rust, bun }, cache))
}
