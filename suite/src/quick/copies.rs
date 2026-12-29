//! Code repeated across repositories (docs/checks.md, 「Code repeated across repositories」): a run of the
//! policy's count of lines standing in two or more of them, read off the main branch of every checkout the
//! machine's registry lists. A change is told the runs it adds; the report measures them all.
//!
//! Lines are compared as text, their blanks, comments and imports dropped: a parser for each language would
//! read a structure the comparison never uses.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use bmo_testbed_core::declaration::{Repository, glob_matches};
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::{CopiesWords, CopyLanguage, QUICK_CHECKS};
use bmo_testbed_core::turn::Env;
use bmo_testbed_core::verb::data_root_of;
use regex::Regex;
use serde::Serialize;

use super::files::read_text;
use super::shared_versions::git_fed;
use crate::dependents::{read_registry, registry_path};
use crate::files::{checkout_files, submodule_paths};

const SYMLINK_MODE: &str = "120000";

fn words() -> &'static CopiesWords {
  &QUICK_CHECKS.copies
}

struct Patterns {
  skip: Regex,
  test: Regex,
  generated: Regex,
  imports: Vec<(Regex, Regex, Regex)>,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
  let words = words();
  let of = |pattern: &str| {
    Regex::new(pattern).unwrap_or_else(|why| panic!("the testbed's policy of copies does not read: {why}"))
  };

  Patterns {
    skip: of(&words.skip),
    test: of(&words.test),
    generated: of(&words.generated),
    imports: words
      .languages
      .iter()
      .map(|one| (of(&one.import), of(&one.import_whole), of(&one.import_end)))
      .collect(),
  }
});

// The place of a path's language among the policy's, none for a file that is not compared.
pub(super) fn language(path: &str) -> Option<usize> {
  if PATTERNS.skip.is_match(path) {
    return None;
  }

  let extension = Path::new(path).extension()?.to_str()?;

  words()
    .languages
    .iter()
    .position(|one| one.extensions.iter().any(|known| known == extension))
}

// The lines of a file that are compared, each with its number.
pub(super) fn compared(language: usize, text: &str) -> Vec<(u32, String)> {
  let words = words();
  let CopyLanguage { comments, .. } = &words.languages[language];
  let (import, whole, end) = &PATTERNS.imports[language];
  let header: String = text.chars().take(words.header_chars).collect();

  if PATTERNS.generated.is_match(&header) {
    return Vec::new();
  }

  let mut lines = Vec::new();
  let mut in_comment = false;
  let mut in_import = false;

  for (number, line) in (1..).zip(text.split('\n')) {
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let closes = words.block_closes.iter().any(|close| line.contains(close.as_str()));

    if line.is_empty() {
      continue;
    }

    if in_comment || words.block_opens.iter().any(|open| line.starts_with(open.as_str())) {
      in_comment = !closes;
    } else if comments.iter().any(|start| line.starts_with(start.as_str())) {
    } else if in_import {
      in_import = !end.is_match(&line);
    } else if import.is_match(&line) {
      in_import = !whole.is_match(&line);
    } else {
      lines.push((number, line));
    }
  }

  lines
}

/// One file as it is compared.
struct Source {
  repository: String,
  path: String,
  numbers: Vec<u32>,
  lines: Vec<u32>,
}

// The lines as numbers, so a window is compared and hashed without copying it.
#[derive(Default)]
struct Lines {
  known: HashMap<String, u32>,
  long: Vec<bool>,
}

impl Lines {
  fn source(&mut self, repository: &str, path: &str, language: usize, text: &str) -> Source {
    let (mut numbers, mut lines) = (Vec::new(), Vec::new());

    for (number, line) in compared(language, text) {
      let long = line.chars().count() > words().long_chars;
      let next = self.long.len() as u32;
      let id = *self.known.entry(line).or_insert(next);

      if id == next {
        self.long.push(long);
      }

      numbers.push(number);
      lines.push(id);
    }

    Source {
      repository: repository.to_owned(),
      path: path.to_owned(),
      numbers,
      lines,
    }
  }

  // Every window of a file that says enough to count, with where it starts.
  fn windows<'a>(&self, lines: &'a [u32]) -> impl Iterator<Item = (usize, &'a [u32])> {
    let words = words();

    lines.windows(words.window).enumerate().filter(move |(_, window)| {
      window.iter().filter(|line| self.long[**line as usize]).count() >= words.long_lines
    })
  }
}

// Files by path, each with its text.
pub(super) type Files = Vec<(String, String)>;

// Every compared file a commit of the checkout holds, by path, with its text.
pub(super) fn committed(repository: &Repository, commit: &str) -> Result<Files, String> {
  let root = &repository.root;
  let exclude = left_out(repository);
  let listed = git_fed(root, &["ls-tree", "-r", "-z", commit], None)?;
  let listed = String::from_utf8_lossy(&listed);
  let mut paths = Vec::new();
  let mut objects = String::new();

  for entry in listed.split('\0') {
    let Some((meta, path)) = entry.split_once('\t') else {
      continue;
    };
    let mut meta = meta.split(' ');
    let (Some(mode), Some("blob"), Some(object)) = (meta.next(), meta.next(), meta.next()) else {
      continue;
    };

    if mode != SYMLINK_MODE
      && language(path).is_some()
      && !exclude.iter().any(|glob| glob_matches(glob, path))
    {
      paths.push(path.to_owned());
      objects.push_str(object);
      objects.push('\n');
    }
  }

  let batch = git_fed(root, &["cat-file", "--batch"], Some(objects.as_bytes()))?;
  let mut rest = batch.as_slice();
  let mut files = Vec::with_capacity(paths.len());

  // Each object is a head line naming its size, its bytes, and a newline.
  for path in paths {
    let short = || format!("git cat-file answered short at {path}");
    let end = rest.iter().position(|byte| *byte == b'\n').ok_or_else(short)?;
    let head = String::from_utf8_lossy(&rest[..end]);
    let size: usize = head.rsplit(' ').next().and_then(|size| size.parse().ok()).ok_or_else(short)?;
    let body = rest.get(end + 1..end + 1 + size).ok_or_else(short)?;
    let text = String::from_utf8_lossy(body).into_owned();

    rest = rest.get(end + size + 2..).unwrap_or_default();
    files.push((path, text));
  }

  Ok(files)
}

// The globs a checkout's declaration leaves unread, a fork's upstream folders among them.
fn left_out(repository: &Repository) -> &[String] {
  repository
    .declaration
    .check
    .shared_versions
    .as_ref()
    .map_or(&[], |declared| declared.exclude.as_slice())
}

// Those of `paths` that are compared and stand in the tree as files of the checkout's own.
pub(super) fn standing(repository: &Repository, paths: Vec<String>) -> Files {
  let root = &repository.root;
  let submodules = submodule_paths(root);
  let exclude = left_out(repository);

  paths
    .into_iter()
    .filter(|path| {
      language(path).is_some()
        && !exclude.iter().any(|glob| glob_matches(glob, path))
        && !submodules.iter().any(|one| {
          path
            .strip_prefix(one.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        && std::fs::symlink_metadata(root.join(path)).is_ok_and(|held| held.is_file())
    })
    .map(|path| {
      let text = read_text(root, &path);

      (path, text)
    })
    .collect()
}

fn main_files(repository: &Repository) -> Result<Files, String> {
  let head = MainBranch::new(&repository.root, &repository.declaration.check.main).head()?;

  committed(repository, &head)
}

// Every repository the registry lists, one checkout to a name, and the checkouts whose declaration does not
// read; why where no registry can be read.
fn registered(env: &Env) -> Result<(BTreeMap<String, Repository>, Vec<String>), String> {
  let registry = registry_path(&data_root_of(env)?, env)?;
  let shown = registry.to_string_lossy();

  if !registry.is_file() {
    return Err(fill_marks(&words().no_registry, &[("registry", &shown)]));
  }

  let mut checkouts = read_registry(&registry, env)
    .map_err(|fault| fill_marks(&words().unread_registry, &[("registry", &shown), ("why", &fault.why)]))?;
  let mut repositories = BTreeMap::new();
  let mut unread = Vec::new();

  checkouts.sort();

  for checkout in checkouts {
    match Repository::read(&checkout) {
      Ok(repository) => {
        repositories.entry(repository.name()).or_insert(repository);
      }
      Err(refusal) => unread.push(format!("{}: {refusal}", checkout.to_string_lossy())),
    }
  }

  Ok((repositories, unread))
}

/// Lines compared and how many of them stand in another repository too.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Count {
  pub repeated: usize,
  pub total: usize,
}

/// One file holding a group, with the first and last of its lines that do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
  pub repository: String,
  pub path: String,
  pub from: u32,
  pub to: u32,
}

/// Lines the same files repeat.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Group {
  pub lines: usize,
  pub test: bool,
  pub places: Vec<Place>,
}

/// What `--report` came to: the counts of product and test lines, the largest groups first, and the
/// checkouts that could not be read.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
  pub product: Count,
  pub test: Count,
  pub groups: Vec<Group>,
  /// The groups an answer leaves out, the smallest.
  pub left: usize,
  pub unread: Vec<String>,
}

/// The lines repeated across every repository of the machine's registry, or why it cannot be read.
pub fn copies_report(env: &Env) -> Result<Report, String> {
  let (repositories, mut unread) = registered(env)?;
  let mut lines = Lines::default();
  let mut sources = Vec::new();

  for (name, repository) in &repositories {
    match main_files(repository) {
      Ok(files) => {
        for (path, text) in files {
          if let Some(language) = language(&path) {
            sources.push(lines.source(name, &path, language, &text));
          }
        }
      }
      Err(why) => unread.push(format!("{name}: {why}")),
    }
  }

  Ok(grouped(&lines, &sources, unread))
}

fn grouped(lines: &Lines, sources: &[Source], unread: Vec<String>) -> Report {
  let mut held: HashMap<&[u32], Vec<(usize, usize)>> = HashMap::new();

  for (file, source) in sources.iter().enumerate() {
    for (start, window) in lines.windows(&source.lines) {
      held.entry(window).or_default().push((file, start));
    }
  }

  let window = words().window;
  let mut marked: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); sources.len()];
  let mut groups: BTreeMap<Vec<usize>, BTreeMap<usize, BTreeSet<usize>>> = BTreeMap::new();

  for places in held.values() {
    let first = &sources[places[0].0].repository;

    if places.iter().all(|(file, _)| &sources[*file].repository == first) {
      continue;
    }

    let mut files: Vec<usize> = places.iter().map(|(file, _)| *file).collect();

    files.sort_unstable();
    files.dedup();

    let group = groups.entry(files).or_default();

    for &(file, start) in places {
      marked[file].extend(start..start + window);
      group.entry(file).or_default().extend(start..start + window);
    }
  }

  let is_test = |file: usize| PATTERNS.test.is_match(&sources[file].path);
  let mut report = Report {
    unread,
    ..Report::default()
  };

  for (file, source) in sources.iter().enumerate() {
    let count = if is_test(file) { &mut report.test } else { &mut report.product };

    count.total += source.lines.len();
    count.repeated += marked[file].len();
  }

  report.groups = groups
    .into_iter()
    .map(|(files, covered)| Group {
      lines: covered.values().next().map_or(0, BTreeSet::len),
      test: files.iter().all(|file| is_test(*file)),
      places: covered
        .into_iter()
        .map(|(file, at)| {
          let source = &sources[file];
          let number = |at: Option<&usize>| at.map_or(0, |at| source.numbers[*at]);

          Place {
            repository: source.repository.clone(),
            path: source.path.clone(),
            from: number(at.first()),
            to: number(at.last()),
          }
        })
        .collect(),
    })
    .collect();
  report
    .groups
    .sort_by_key(|group| std::cmp::Reverse((group.lines * group.places.len(), group.lines)));

  report
}

/// A checkout under check and the commit its change is read since.
pub struct Change<'a> {
  pub repository: &'a Repository,
  pub since: &'a str,
}

// The files a change took or added, as they stand.
pub(super) fn changed(change: &Change<'_>) -> Result<Files, String> {
  let root = &change.repository.root;
  let diff = [
    "diff",
    "--name-only",
    "-z",
    "--relative",
    "--no-renames",
    "--diff-filter=d",
    change.since,
  ];
  let new = ["ls-files", "-z", "--others", "--exclude-standard"];
  let mut paths = BTreeSet::new();

  for args in [&diff[..], &new[..]] {
    let listed = git_fed(root, args, None)?;

    paths.extend(
      String::from_utf8_lossy(&listed)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned),
    );
  }

  Ok(standing(change.repository, paths.into_iter().collect()))
}

// A file of a change with the starts of the windows its repository did not hold before it.
struct Added {
  source: Source,
  starts: Vec<usize>,
}

fn added(lines: &mut Lines, change: &Change<'_>) -> Result<Vec<Added>, String> {
  let name = change.repository.name();
  let mut files = Vec::new();

  for (path, text) in changed(change)? {
    if let Some(language) = language(&path) {
      let source = lines.source(&name, &path, language, &text);
      let starts: Vec<usize> = lines.windows(&source.lines).map(|(start, _)| start).collect();

      if !starts.is_empty() {
        files.push(Added { source, starts });
      }
    }
  }

  if files.is_empty() {
    return Ok(files);
  }

  let before: Vec<Source> = committed(change.repository, change.since)?
    .into_iter()
    .filter_map(|(path, text)| language(&path).map(|one| lines.source(&name, &path, one, &text)))
    .collect();
  let held: HashSet<&[u32]> = before
    .iter()
    .flat_map(|source| lines.windows(&source.lines).map(|(_, window)| window))
    .collect();
  let window = words().window;

  for file in &mut files {
    file.starts.retain(|&start| !held.contains(&file.source.lines[start..start + window]));
  }

  files.retain(|file| !file.starts.is_empty());

  Ok(files)
}

// The first file of another repository holding each window looked for, and every repository holding it.
type Found = HashMap<Vec<u32>, BTreeMap<String, String>>;

// Looks every window of a repository's files up among those looked for.
fn looked_up(lines: &Lines, name: &str, files: Files, found: &mut Found) {
  let window = words().window;

  for (path, text) in files {
    let Some(language) = language(&path) else {
      continue;
    };
    // A line no change holds ends every window it stands in.
    let numbered: Vec<u32> = compared(language, &text)
      .into_iter()
      .map(|(_, line)| lines.known.get(&line).copied().unwrap_or(u32::MAX))
      .collect();

    for held in numbered.windows(window) {
      if let Some(places) = found.get_mut(held) {
        places.entry(name.to_owned()).or_insert_with(|| path.clone());
      }
    }
  }
}

// One line for each run of added lines another repository holds.
fn told(files: &[Added], found: &Found) -> Vec<String> {
  let window = words().window;
  let mut told = Vec::new();

  for file in files {
    let own = &file.source.repository;
    // Each run as its first start, the line after its last, and where it was first found.
    let mut runs: Vec<(usize, usize, &str, &str)> = Vec::new();

    for &start in &file.starts {
      let held = &file.source.lines[start..start + window];
      let Some((repository, path)) =
        found.get(held).and_then(|places| places.iter().find(|(name, _)| *name != own))
      else {
        continue;
      };

      match runs.last_mut() {
        Some(run) if start <= run.1 => run.1 = start + window,
        _ => runs.push((start, start + window, repository, path)),
      }
    }

    told.extend(runs.into_iter().map(|(start, end, repository, path)| {
      fill_marks(
        &words().told,
        &[
          ("own", own),
          ("file", &file.source.path),
          ("from", &file.source.numbers[start].to_string()),
          ("to", &file.source.numbers[end - 1].to_string()),
          ("lines", &(end - start).to_string()),
          ("repository", repository),
          ("path", path),
        ],
      )
    }));
  }

  told
}

/// The lines telling of each run a change adds that another repository already holds: on its main branch, or,
/// for one changed beside it, as that checkout stands. It refuses nothing, so what keeps it from looking is
/// said as a line too.
pub fn added_copies(changes: &[Change<'_>], env: &Env) -> Vec<String> {
  let unlooked = |why: &str| fill_marks(&words().unlooked, &[("why", why)]);
  let mut lines = Lines::default();
  let mut files = Vec::new();
  let mut said = Vec::new();

  for change in changes {
    match added(&mut lines, change) {
      Ok(found) => files.extend(found),
      Err(why) => said.push(unlooked(&why)),
    }
  }

  if files.is_empty() {
    return said;
  }

  let window = words().window;
  let mut found: Found = files
    .iter()
    .flat_map(|file| {
      file
        .starts
        .iter()
        .map(|&start| (file.source.lines[start..start + window].to_vec(), BTreeMap::new()))
    })
    .collect();
  let (repositories, _) = match registered(env) {
    Ok(registered) => registered,
    Err(why) => {
      said.push(unlooked(&why));
      return said;
    }
  };
  let beside: BTreeMap<String, &Repository> =
    changes.iter().map(|change| (change.repository.name(), change.repository)).collect();
  let names: BTreeSet<&str> = repositories.keys().chain(beside.keys()).map(String::as_str).collect();
  let read: Vec<(&str, Result<Files, String>)> = std::thread::scope(|scope| {
    let reading: Vec<_> = names
      .into_iter()
      .map(|name| {
        let (beside, repositories) = (&beside, &repositories);
        let files = scope.spawn(move || match beside.get(name) {
          Some(checkout) => Ok(standing(checkout, checkout_files(&checkout.root))),
          None => repositories.get(name).map_or_else(|| Ok(Vec::new()), main_files),
        });

        (name, files)
      })
      .collect();

    reading
      .into_iter()
      .map(|(name, files)| {
        (name, files.join().unwrap_or_else(|_| Err("its reading ended early".to_owned())))
      })
      .collect()
  });

  for (name, files) in read {
    match files {
      Ok(files) => looked_up(&lines, name, files, &mut found),
      Err(why) => said.push(unlooked(&format!("{name}: {why}"))),
    }
  }

  let mut runs = told(&files, &found);
  let most = words().most_told;

  if runs.len() > most {
    let more = (runs.len() - most).to_string();

    runs.truncate(most);
    runs.push(fill_marks(&words().more_told, &[("count", &more)]));
  }

  said.extend(runs);

  said
}
