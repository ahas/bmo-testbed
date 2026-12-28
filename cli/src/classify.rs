//! The `classify` verb (docs/boundary.md, 「The verbs」): whether a shell line holds a heavy command started
//! outside the testbed, and the line that runs it there. Whether a command is heavy is each language's own
//! answer (docs/testbed.md, 「Languages」); this reads the line the way the shell splits it, and a package
//! script the names say nothing of by its text, and asks the testbed's languages.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bmo_testbed_core::languages::{FrontEnd, Language, node_package_script};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_suite::own_binary::running_testbed;
use serde::Serialize;

use crate::package_script::{moved, script_text};
use crate::shell::{basename, expanded, is_assignment, program_of, script_of, split};

// The testbed's own binary, whose run holds whatever follows it.
const TESTBED_BINARY: &str = "bmo-testbed";

/// A command the caller names as one that takes the turn itself: its program and the words it opens with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakesTurn(Vec<String>);

impl TakesTurn {
  /// The command a shell line names, or none where the line holds no words the shell reads.
  pub fn read(line: &str) -> Option<Self> {
    shlex::split(line).filter(|words| !words.is_empty()).map(Self)
  }

  // Whether a command opens this way: the same program, its first words past its flags the ones named.
  fn opens(&self, program: &str, args: &[String]) -> bool {
    let Some((first, rest)) = self.0.split_first() else { return false };

    basename(first) == program
      && args.iter().filter(|word| !word.starts_with('-')).take(rest.len()).eq(rest.iter())
  }
}

/// A heavy command a line holds: the language that claims it, and its words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heavy {
  pub language: &'static str,
  pub command: Vec<String>,
  /// What each heavy command it holds is, itself or those of the package script it runs: a type check, a
  /// front-end build or neither.
  pub holds: Vec<Option<FrontEnd>>,
}

impl Heavy {
  // Whether all it holds are front-end commands, which the narrow lane is for.
  fn narrow(&self) -> bool {
    self.holds.iter().all(Option::is_some)
  }
}

// Whether a command is a run of the testbed itself, or of a command that takes the turn itself.
fn through_testbed(program: &str, args: &[String], takes_turn: &[TakesTurn]) -> bool {
  let running = running_testbed();
  let own = running.file_name().and_then(|name| name.to_str());

  program == TESTBED_BINARY || own == Some(program) || takes_turn.iter().any(|one| one.opens(program, args))
}

// The variables a command of assignments alone gives the commands after it, `export` and its kin among them.
fn assign(words: &[String], assigned: &mut HashMap<String, String>) {
  let given = match words.first().map(String::as_str) {
    Some("export" | "local" | "readonly" | "typeset" | "declare") => &words[1..],
    _ if words.iter().all(|word| is_assignment(word)) => words,
    _ => return,
  };

  for word in given.iter().filter(|word| is_assignment(word)) {
    if let Some((name, value)) = word.split_once('=') {
      assigned.insert(name.trim_end_matches('+').to_owned(), value.to_owned());
    }
  }
}

// The folder each command of a line runs in, a subshell's `cd` left behind with it.
struct Folders {
  now: Option<PathBuf>,
  // The subshells the last command stood in, each with the folder it opened in.
  open: Vec<(usize, Option<PathBuf>)>,
}

impl Folders {
  fn enter(&mut self, subshells: &[usize]) {
    let shared = self.open.iter().zip(subshells).take_while(|((open, _), next)| open == *next).count();

    for (_, before) in self.open.drain(shared..).rev() {
      self.now = before;
    }

    self.open.extend(subshells[shared..].iter().map(|one| (*one, self.now.clone())));
  }
}

// What a line is read with, wherever in it a command stands.
struct Reading<'a> {
  languages: &'a [&'a dyn Language],
  takes_turn: &'a [TakesTurn],
}

impl Reading<'_> {
  // The heavy commands one command's words hold, run in `folder`.
  fn words(&self, words: &[String], folder: Option<&Path>, depth: usize) -> Vec<Heavy> {
    let Some(run) = program_of(words) else {
      return vec![];
    };

    // A run of the testbed holds whatever follows it, so nothing after it in the same command is read.
    if through_testbed(&run.program, &run.args, self.takes_turn) {
      return vec![];
    }

    let command = || [vec![run.program.clone()], run.args.clone()].concat();

    if let Some(language) = self.languages.iter().find(|one| one.claims(&run.program, &run.args)) {
      return vec![Heavy {
        language: language.name(),
        command: command(),
        holds: vec![language.front_end(&run.program, &run.args)],
      }];
    }

    if let Some(script) = script_of(&run) {
      return self.line(&script, folder.map(Path::to_path_buf), depth + 1);
    }

    let Some((text, owner)) =
      node_package_script(&run.program, &run.args).and_then(|call| script_text(&call, folder))
    else {
      return vec![];
    };
    let within = self.line(&text, Some(owner), depth + 1);

    // The command is the one to run in the testbed, whatever its script holds.
    within
      .first()
      .map(|first| Heavy {
        language: first.language,
        command: command(),
        holds: within.iter().flat_map(|one| one.holds.clone()).collect(),
      })
      .into_iter()
      .collect()
  }

  // The heavy commands a shell line holds, begun in `folder`: its commands' in order, then its substitutions'.
  fn line(&self, text: &str, folder: Option<PathBuf>, depth: usize) -> Vec<Heavy> {
    if depth > VERBS.classify.depth_most {
      return vec![];
    }

    let read = split(text);
    let mut assigned = HashMap::new();
    let mut folders = Folders {
      now: folder,
      open: vec![],
    };
    let mut stood = vec![];
    let mut found = vec![];

    for command in &read.commands {
      let words: Vec<String> = command.words.iter().flat_map(|word| expanded(word, &assigned)).collect();

      assign(&words, &mut assigned);
      folders.enter(&command.subshells);
      stood.push(folders.now.clone());

      match program_of(&words) {
        Some(run) if run.program == "cd" || run.program == "pushd" => {
          folders.now = moved(folders.now.as_deref(), &run.args);
        }
        Some(run) if run.program == "popd" => folders.now = None,
        _ => found.extend(self.words(&words, folders.now.as_deref(), depth)),
      }
    }

    for inner in &read.inner {
      let folder = stood.get(inner.command).unwrap_or(&folders.now).clone();

      found.extend(self.line(&inner.text, folder, depth + 1));
    }

    found
  }
}

/// The first heavy command a shell line begun in `folder` holds outside the testbed, or none.
pub fn heavy_command(
  line: &str,
  languages: &[&dyn Language],
  takes_turn: &[TakesTurn],
  folder: Option<&Path>,
) -> Option<Heavy> {
  let reading = Reading {
    languages,
    takes_turn,
  };

  reading.line(line, folder.map(Path::to_path_buf), 0).into_iter().next()
}

/// Whether a command already split into its words, run in `folder`, holds a front-end build anywhere.
pub fn holds_build(command: &[String], languages: &[&dyn Language], folder: &Path) -> bool {
  let reading = Reading {
    languages,
    takes_turn: &[],
  };

  reading
    .words(command, Some(folder), 0)
    .iter()
    .any(|heavy| heavy.holds.contains(&Some(FrontEnd::Build)))
}

/// The line that runs a heavy command in the testbed: the running binary's `run --` and its words, in the
/// narrow lane where all it holds are front-end commands.
pub fn instead(heavy: &Heavy) -> String {
  let quoted =
    |word: &str| shlex::try_quote(word).map_or_else(|_| word.to_owned(), |word| word.into_owned());
  let words: Vec<String> = heavy.command.iter().map(|word| quoted(word)).collect();

  let line = if heavy.narrow() { &VERBS.classify.instead_narrow } else { &VERBS.classify.instead };

  fill_marks(
    line,
    &[("testbed", &quoted(&running_testbed().to_string_lossy())), ("words", &words.join(" "))],
  )
}

// What `classify --json` prints.
#[derive(Serialize)]
struct Answer {
  heavy: bool,
  language: Option<&'static str>,
  command: Option<Vec<String>>,
  instead: Option<String>,
}

/// What `classify` answers for a line, thin or as JSON, and the code it ends with: 0 for light, 1 for heavy.
pub fn answer(heavy: Option<&Heavy>, json: bool) -> (String, u8) {
  let said = &VERBS.classify;
  let code = u8::from(heavy.is_some());

  if json {
    let answer = Answer {
      heavy: heavy.is_some(),
      language: heavy.map(|heavy| heavy.language),
      command: heavy.map(|heavy| heavy.command.clone()),
      instead: heavy.map(instead),
    };

    return (serde_json::to_string(&answer).unwrap_or_default(), code);
  }

  match heavy {
    None => (said.light.clone(), code),
    Some(heavy) => (
      format!("{}\n{}", fill_marks(&said.heavy, &[("language", heavy.language)]), instead(heavy)),
      code,
    ),
  }
}
