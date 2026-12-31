//! What a failed test step of the change check runs once more (docs/suite.md, 「What failed runs once
//! more」): only what its output names whole, and no test the change itself edits.

use std::path::Path;

use bmo_testbed_core::languages::{Cargo, LANGUAGES, Language as _};

use crate::crates::{CrateDeclaration, owning_crate, workspace_crates};
use crate::measures::git_bytes;
use crate::test_targets::{differ_in_module_lines_only, file_modules};

/// The change a failed step ran over: its checkout, the commit it is read since and the paths it changed.
#[derive(Clone, Copy, Debug)]
pub struct Change<'a> {
  pub root: &'a Path,
  pub since: &'a str,
  pub changed: &'a [String],
}

/// How a failed step may run once more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Again {
  /// Never: what failed is not a test that may fail now and then.
  #[default]
  Never,
  /// A crate's tests, the ones that failed run by name.
  Cargo,
  /// Test files of the named language, each as the command names it and by its path from the root.
  Files {
    language: String,
    files: Vec<(String, String)>,
  },
  /// One browser file, by its path from the root, run as it ran.
  Browser { file: String },
}

/// The second run of a failed step: its command, and what it runs, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondRun {
  pub command: Vec<String>,
  pub tests: Vec<String>,
  pub files: Vec<String>,
}

/// The second run of a step that failed with `output` over `change`; none where the failures cannot all be
/// named, or the change edits one of the failed tests.
pub fn second_run(again: &Again, command: &[String], output: &str, change: Change) -> Option<SecondRun> {
  let changed = change.changed;

  match again {
    Again::Never => None,
    Again::Cargo => cargo_again(command, output, change),
    Again::Files { language, files } => {
      let language = LANGUAGES.iter().find(|one| one.name() == language)?;
      let failed: Vec<(&String, &String)> = language
        .failed_files(output)
        .iter()
        .map(|name| {
          let name = name.trim_start_matches("./");

          files
            .iter()
            .find(|(word, _)| word.trim_start_matches("./") == name)
            .map(|(word, path)| (word, path))
        })
        .collect::<Option<_>>()?;

      if failed.is_empty() || failed.iter().any(|(_, path)| changed.contains(path)) {
        return None;
      }

      let given = |word: &str| {
        files
          .iter()
          .any(|(one, _)| one.trim_start_matches("./") == word.trim_start_matches("./"))
      };
      let kept = |word: &str| {
        failed
          .iter()
          .any(|(one, _)| one.trim_start_matches("./") == word.trim_start_matches("./"))
      };

      Some(SecondRun {
        command: command.iter().filter(|word| !given(word) || kept(word)).cloned().collect(),
        tests: Vec::new(),
        files: failed.iter().map(|(_, path)| (*path).clone()).collect(),
      })
    }
    Again::Browser { file } => (!changed.contains(file)).then(|| SecondRun {
      command: command.to_vec(),
      tests: Vec::new(),
      files: vec![file.clone()],
    }),
  }
}

/// Whether a second run that ended well ran at least the tests it was narrowed to.
pub fn ran_them(second: &SecondRun, output: &str) -> bool {
  second.tests.is_empty()
    || Cargo
      .tally(output)
      .is_some_and(|tally| tally.pass + tally.fail >= second.tests.len() as u64)
}

// The failed tests of a `cargo test` run with `--no-fail-fast`, each run by its whole name. A binary that
// ended with no result, a failure whose name is no single word, or a build that failed leaves no second run:
// running the names alone would pass over it.
fn cargo_again(command: &[String], output: &str, change: Change) -> Option<SecondRun> {
  let names = Cargo.failed_tests(output).filter(|names| !names.is_empty())?;
  let lines = || output.lines().map(str::trim_end);
  let named = lines()
    .filter(|line| {
      line
        .strip_prefix("test ")
        .and_then(|rest| rest.strip_suffix(" ... FAILED"))
        .is_some_and(|name| !name.contains(' '))
    })
    .count() as u64;
  let failed_results = lines().filter(|line| line.starts_with("test result: FAILED")).count();
  let failed_binaries: Vec<&str> = lines()
    .filter(|line| {
      line.starts_with("error: test failed, to rerun pass") || line.starts_with("error: doctest failed")
    })
    .collect();

  // Cargo's closing count of the failed targets: a run ended partway never writes it, and the targets it
  // never came to would be passed over.
  let closed = lines().any(|line| {
    line
      .strip_prefix("error: ")
      .and_then(|rest| rest.strip_suffix(" failed:"))
      .and_then(|rest| rest.strip_suffix(" targets").or_else(|| rest.strip_suffix(" target")))
      .is_some_and(|count| count.parse() == Ok(failed_binaries.len()))
  });

  if Cargo.tally(output)?.fail != named || failed_results != failed_binaries.len() || !closed {
    return None;
  }

  if edits_a_failed_test(change, &names, &failed_binaries) {
    return None;
  }

  let words = Cargo.exact_tests(&names)?;
  let kept = command.iter().position(|word| word == "--").unwrap_or(command.len());
  let mut again = command[..kept].to_vec();

  again.push("--".to_owned());
  again.extend(words);
  Some(SecondRun {
    command: again,
    tests: names,
    files: Vec::new(),
  })
}

// Whether the change edits one of the failed tests (docs/suite.md, 「What failed runs once more」): a changed
// Rust file of a failed crate's tests that holds one itself and changed in more than its module lines. Crates
// that cannot be read leave it unknown, which counts as edited.
fn edits_a_failed_test(change: Change, names: &[String], failed_binaries: &[&str]) -> bool {
  let test_files: Vec<&String> = change
    .changed
    .iter()
    .filter(|path| {
      let path = Path::new(path);

      path.extension().is_some_and(|one| one == "rs") && path.iter().any(|part| part == "tests")
    })
    .collect();

  if test_files.is_empty() {
    return false;
  }

  let Ok(crates) = workspace_crates(change.root) else {
    return true;
  };

  test_files.iter().any(|path| {
    let krate = owning_crate(&crates, path).or_else(|| crates.iter().find(|one| one.dir.is_empty()));

    krate.is_some_and(|krate| edits_one_in(change, krate, path, names, failed_binaries))
  })
}

// Whether the changed file at `path`, of `krate`, edits one of the failed tests.
fn edits_one_in(
  change: Change,
  krate: &CrateDeclaration,
  path: &str,
  names: &[String],
  failed_binaries: &[&str],
) -> bool {
  // A file of the crate's own `tests/` folder stands in its test targets alone.
  let folder = if krate.dir.is_empty() { "tests/".to_owned() } else { format!("{}/tests/", krate.dir) };
  let failed: Vec<Option<&str>> = failed_binaries
    .iter()
    .filter(|line| named_after(line, "-p").is_none_or(|name| name == krate.name))
    .map(|line| named_after(line, "--test"))
    .filter(|target| target.is_some() || !path.starts_with(&folder))
    .collect();

  if failed.is_empty() {
    return false;
  }

  // A file that is gone holds no test.
  let Ok(now) = std::fs::read_to_string(change.root.join(path)) else {
    return change.root.join(path).exists();
  };
  let source_failed = krate
    .tests
    .iter()
    .any(|target| target.path == path && failed.contains(&Some(target.name.as_str())));

  if !holds_one(path, source_failed, &file_modules(&now), names) {
    return false;
  }

  // A file new to the change, or named as changed while it stands as it did, counts as edited.
  match git_bytes(change.root, &["show", &format!("{}:{path}", change.since)]) {
    Ok(before) => {
      before == now.as_bytes() || !differ_in_module_lines_only(&String::from_utf8_lossy(&before), &now)
    }
    Err(_) => true,
  }
}

// Whether one of the failed tests stands in the file at `path` itself, inline modules included: its module path
// opens with the file's place, or the file is the source of a failed target, and what follows enters none of
// the `modules` other files hold.
fn holds_one(path: &str, source_failed: bool, modules: &[String], names: &[String]) -> bool {
  let place = Path::new(path).with_extension("");
  let mut place: Vec<&str> = place.iter().filter_map(|part| part.to_str()).collect();

  place.pop_if(|last| *last == "mod");
  names.iter().any(|name| {
    let mut test: Vec<&str> = name.split("::").collect();

    test.pop();

    let placed = (0..place.len()).filter_map(|from| test.strip_prefix(&place[from..]));

    placed
      .chain(source_failed.then_some(test.as_slice()))
      .any(|rest| !modules.iter().any(|module| rest.starts_with(&module.split("::").collect::<Vec<_>>())))
  })
}

// The word after `flag` in the command a `to rerun pass` line of Cargo's quotes.
fn named_after<'a>(line: &'a str, flag: &str) -> Option<&'a str> {
  let mut words = line.split('`').nth(1)?.split_whitespace();

  words.find(|word| *word == flag)?;
  words.next()
}
