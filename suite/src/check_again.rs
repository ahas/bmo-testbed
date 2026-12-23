//! What a failed test step of the change check runs once more (docs/suite.md, 「What failed runs once
//! more」): only what its output names whole, and nothing of a test file the change itself edits.

use std::path::Path;

use bmo_testbed_core::languages::{Cargo, LANGUAGES, Language as _};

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

/// The second run of a step that failed with `output`, where `changed` are the paths of the change; none where
/// the failures cannot all be named, or one stands in a test file the change edits.
pub fn second_run(
  again: &Again,
  command: &[String],
  output: &str,
  changed: &[String],
) -> Option<SecondRun> {
  match again {
    Again::Never => None,
    Again::Cargo => cargo_again(command, output, changed),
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
fn cargo_again(command: &[String], output: &str, changed: &[String]) -> Option<SecondRun> {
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

  if changed.iter().any(|path| edits_a_failed_test(path, &names, &failed_binaries)) {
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

// Whether a changed path is a test file holding one of the failed tests: the source of a failed target of its
// own, or a module of a harness that a failed test's name passes through.
fn edits_a_failed_test(path: &str, names: &[String], failed_binaries: &[&str]) -> bool {
  let path = Path::new(path);

  if path.extension().is_none_or(|one| one != "rs") || !path.iter().any(|part| part == "tests") {
    return false;
  }

  let folder = path.parent().and_then(Path::file_name).and_then(|name| name.to_str());
  let stem = match path.file_stem().and_then(|stem| stem.to_str()) {
    // `tests/<dir>/main.rs` is the root of the target `<dir>`, `tests/main.rs` of the target `main`.
    Some("main") => folder.filter(|name| *name != "tests").or(Some("main")),
    Some("mod") => folder,
    stem => stem,
  };
  let Some(stem) = stem else { return false };
  let target = format!("--test {stem}`");

  failed_binaries.iter().any(|line| line.ends_with(&target))
    || names.iter().any(|name| {
      let mut parts = name.split("::").collect::<Vec<_>>();

      parts.pop();
      parts.contains(&stem)
    })
}
