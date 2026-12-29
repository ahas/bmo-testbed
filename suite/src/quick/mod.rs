//! The quick checks of the static check (docs/checks.md, 「The quick checks」): the steps a change forgets
//! rather than the behaviour it breaks, read off the tree of a checkout without running any of it. Each
//! runs where the repository's declaration enables it, and reads the paths the declaration names, but two
//! no declaration names: `artifact`, which every declaration with `[artifact]` owes, and `empty-line`,
//! which every repository standing on `bmo-ui` owes. Each
//! answers with what it read and a line per fault, which `report` writes the way the static check prints
//! it.

use std::path::{Path, PathBuf};

use bmo_testbed_core::artifact::pack_refusals;
use bmo_testbed_core::declaration::{QuickCheck, Repository};
use bmo_testbed_core::missing::{machine_name, not_read_line};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_core::turn::Env;

pub mod cargo_profile;
pub mod copies;
pub mod dashes;
pub mod dependencies;
pub mod empty_line;
pub mod files;
pub mod function_length;
pub mod functions;
pub mod language;
pub mod layout;
pub mod names;
pub mod personal_data;
pub mod plugged;
pub mod rules;
pub mod shared_packages;
pub mod shared_rewrite;
pub mod shared_versions;
pub mod source;
pub mod tailored;
pub mod wording;

/// What a check read and the faults it found, a line each.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Findings {
  pub paths: usize,
  pub findings: Vec<String>,
}

/// One check's lines as the static check prints them: a line naming the check and what it found, then a
/// line for each fault under it.
pub fn report(name: &str, faults: &[String], clean: &str) -> Vec<String> {
  let said = if faults.is_empty() {
    clean.to_owned()
  } else {
    fill_marks(&QUICK_CHECKS.to_fix, &[("count", &faults.len().to_string())])
  };
  let head = fill_marks(&QUICK_CHECKS.head, &[("name", name), ("said", &said)]);

  std::iter::once(head).chain(faults.iter().map(|fault| format!("  {fault}"))).collect()
}

/// One check run over a checkout: its lines as the static check prints them, and whether it found a
/// fault.
#[derive(Debug, PartialEq, Eq)]
pub struct Checked {
  pub lines: Vec<String>,
  pub faulted: bool,
  /// Whether it was not run for want of an input the machine was not handed.
  pub unread: bool,
}

impl Checked {
  fn of(name: &str, faults: &[String], clean: &str) -> Self {
    Self {
      lines: report(name, faults, clean),
      faulted: !faults.is_empty(),
      unread: false,
    }
  }
}

fn counted(line: &str, count: usize) -> String {
  fill_marks(line, &[("count", &count.to_string())])
}

// The input a check reads, as the declaration names it, where it stands and the check's name with it;
// a check whose input the declaration does not name is the fault it answers with.
fn declared_input(check: QuickCheck, repo: &Repository, env: &Env) -> Result<(PathBuf, String), Checked> {
  match check.input(&repo.declaration.check) {
    Some((_, Some(declared))) => {
      let named = declared.to_string_lossy();
      let name = fill_marks(&QUICK_CHECKS.named, &[("name", check.name()), ("input", &named)]);

      let input = repo.path(declared, env).map_err(|why| Checked::of(check.name(), &[why], ""))?;

      Ok((input, name))
    }
    Some((input, None)) => {
      let fault = fill_marks(&QUICK_CHECKS.no_input, &[("input", input)]);

      Err(Checked::of(check.name(), &[fault], ""))
    }
    None => Ok((repo.root.clone(), check.name().to_owned())),
  }
}

/// The wording check over the checkout, held to the declared document.
pub fn wording_check(repo: &Repository, env: &Env) -> Checked {
  let (document, name) = match declared_input(QuickCheck::Wording, repo, env) {
    Ok(input) => input,
    Err(checked) => return checked,
  };
  let named = repo.declaration.check.wording_document.as_deref().unwrap_or(Path::new(""));
  let files = repo.declaration.check.wording_files.as_deref();
  let (read, faults) =
    match wording::checkout_wording(&repo.root, &document, &named.to_string_lossy(), files) {
      Ok(found) => (found.paths, found.findings),
      Err(why) => (0, vec![why]),
    };

  Checked::of(&name, &faults, &counted(&QUICK_CHECKS.wording.clean, read))
}

/// The dash check over the checkout's declared people's text.
pub fn dashes_check(repo: &Repository) -> Checked {
  let found = dashes::checkout_written_dashes(&repo.root, &repo.declaration.check.people_text);

  Checked::of(
    QuickCheck::Dashes.name(),
    &found.findings,
    &counted(&QUICK_CHECKS.dashes.clean, found.paths),
  )
}

/// The lines of the checkout's code that are not English, held to the declared ledger.
pub fn language_check(repo: &Repository, env: &Env) -> Checked {
  let words = &QUICK_CHECKS.language;
  let (ledger, name) = match declared_input(QuickCheck::Language, repo, env) {
    Ok(input) => input,
    Err(checked) => return checked,
  };
  let named = repo.declaration.check.language_ledger.as_deref().unwrap_or(Path::new(""));
  let (faults, clean) =
    match language::checkout_language_in_code(&repo.root, Some(&ledger), &named.to_string_lossy()) {
      Ok(found) => {
        let clean = if found.below == 0 {
          counted(&words.clean, found.files)
        } else {
          fill_marks(
            &words.below,
            &[("count", &found.files.to_string()), ("below", &found.below.to_string())],
          )
        };

        (found.findings, clean)
      }
      Err(why) => (vec![why], String::new()),
    };

  Checked::of(&name, &faults, &clean)
}

/// The language check over the checkout, held to the declared ledger where the declaration names one
/// and to none where it names none: no ledger allows no line with a letter that is not English in any
/// file. The close's pre-check runs it so, where the plain part is refused for want of a declared
/// ledger (docs/checks.md, 「The close's pre-check」).
pub fn language_check_whole(repo: &Repository, env: &Env) -> Checked {
  let words = &QUICK_CHECKS.language;

  if repo.declaration.check.language_ledger.is_some() {
    return language_check(repo, env);
  }

  let found = match language::checkout_language_in_code(&repo.root, None, "") {
    Ok(found) => found,
    Err(why) => return Checked::of(QuickCheck::Language.name(), &[why], ""),
  };
  let clean = if found.below == 0 {
    counted(&words.clean, found.files)
  } else {
    fill_marks(
      &words.below,
      &[("count", &found.files.to_string()), ("below", &found.below.to_string())],
    )
  };

  Checked::of(QuickCheck::Language.name(), &found.findings, &clean)
}

/// The layout check over the checkout.
pub fn layout_check(repo: &Repository) -> Checked {
  let found = layout::checkout_layout(repo);

  Checked::of(
    QuickCheck::Layout.name(),
    &found.findings,
    &counted(&QUICK_CHECKS.layout.clean, found.paths),
  )
}

/// The Cargo profile check over the checkout's workspace manifest.
pub fn cargo_profile_check(repo: &Repository) -> Checked {
  let found = cargo_profile::checkout_cargo_profile(&repo.root);

  Checked::of(
    QuickCheck::CargoProfile.name(),
    &found.findings,
    &counted(&QUICK_CHECKS.cargo_profile.clean, found.paths),
  )
}

/// The shared versions check over the checkout's manifests and locks, against the shared versions its
/// declaration names.
pub fn shared_versions_check(repo: &Repository, env: &Env) -> Checked {
  if let Some(why) = shared_versions::not_handed(repo, env) {
    return Checked {
      lines: vec![not_read_line(&why, &machine_name())],
      faulted: false,
      unread: true,
    };
  }

  let found = shared_versions::checkout_shared_versions(repo, env);

  Checked::of(
    QuickCheck::SharedVersions.name(),
    &found.findings,
    &counted(&QUICK_CHECKS.shared_versions.clean, found.paths),
  )
}

/// The dependency check over the checkout, against the declared base libraries and guarded prefixes.
pub fn dependencies_check(repo: &Repository) -> Checked {
  let check = &repo.declaration.check;
  let found =
    dependencies::checkout_dependencies(&repo.root, &check.base_libraries, &check.guarded_packages);

  Checked::of(
    QuickCheck::Dependencies.name(),
    &found.findings,
    &counted(&QUICK_CHECKS.dependencies.clean, found.dependencies),
  )
}

/// The personal-data check over every file of the checkout, with what the declaration allows.
pub fn personal_data_check(repo: &Repository) -> Checked {
  let found =
    personal_data::checkout_personal_data(&repo.root, &repo.declaration.check.personal_data_allowed);

  Checked::of(
    QuickCheck::PersonalData.name(),
    &found.findings,
    &counted(&QUICK_CHECKS.personal_data.clean, found.paths),
  )
}

/// The declared code rules over the checkout's files.
pub fn rules_check(repo: &Repository) -> Checked {
  let found = rules::checkout_rules(&repo.root, &repo.declaration.check.rules);

  Checked::of(
    QuickCheck::Rules.name(),
    &found.findings,
    &counted(&QUICK_CHECKS.rules.clean, found.paths),
  )
}

/// The listed names over every text file of the checkout; where no list is named, nothing is read and the
/// check says so.
pub fn names_check(repo: &Repository, env: &Env) -> Checked {
  let words = &QUICK_CHECKS.names;
  let name = QuickCheck::Names.name();
  let Some(list) = env.get(&words.variable) else {
    let unchecked = fill_marks(&words.unchecked, &[("variable", &words.variable)]);

    return Checked::of(name, &[], &unchecked);
  };

  match names::checkout_listed_names(&repo.root, Path::new(list)) {
    Ok(found) => Checked::of(name, &found.findings, &counted(&words.clean, found.paths)),
    Err(why) => Checked::of(name, &[why], ""),
  }
}

/// The outside services' names over the checkout's code and settings; where the set's presets file does not
/// stand, no name is looked for and the check says so.
pub fn plugged_check(repo: &Repository) -> Checked {
  let words = &QUICK_CHECKS.plugged;
  let name = QuickCheck::Plugged.name();

  match plugged::checkout_plugged_names(&repo.root, &repo.declaration.check) {
    Ok(found) => {
      let clean = match &found.unchecked {
        Some(presets) => fill_marks(&words.unchecked, &[("path", presets)]),
        None => counted(&words.clean, found.read.paths),
      };

      Checked::of(name, &found.read.findings, &clean)
    }
    Err(why) => Checked::of(name, &[why], ""),
  }
}

/// One quick check over the checkout, whether or not the declaration enables it.
pub fn quick_check(check: QuickCheck, repo: &Repository, env: &Env) -> Checked {
  match check {
    QuickCheck::Wording => wording_check(repo, env),
    QuickCheck::Dashes => dashes_check(repo),
    QuickCheck::Language => language_check(repo, env),
    QuickCheck::Layout => layout_check(repo),
    QuickCheck::Dependencies => dependencies_check(repo),
    QuickCheck::CargoProfile => cargo_profile_check(repo),
    QuickCheck::SharedVersions => shared_versions_check(repo, env),
    QuickCheck::PersonalData => personal_data_check(repo),
    QuickCheck::Rules => rules_check(repo),
    QuickCheck::Names => names_check(repo, env),
    QuickCheck::Plugged => plugged_check(repo),
    QuickCheck::Tailored => Checked::of(check.name(), &[], &QUICK_CHECKS.tailored.clean),
  }
}

// What `pack` would refuse the declaration with, owed by every declaration with `[artifact]` and named by no
// `check.quick` word.
fn artifact_check(repo: &Repository) -> Option<Checked> {
  repo
    .declaration
    .artifact
    .as_ref()
    .map(|_| Checked::of("artifact", &pack_refusals(repo), &QUICK_CHECKS.artifact.clean))
}

// Where each place with nothing in it draws its own line, owed by every repository standing on `bmo-ui` and
// named by no `check.quick` word.
fn empty_line_check(repo: &Repository) -> Option<Checked> {
  let words = &QUICK_CHECKS.empty_line;
  let (faults, clean) = match empty_line::checkout_empty_lines(&repo.root) {
    Ok(None) => return None,
    Ok(Some(found)) => (found.findings, counted(&words.clean, found.paths)),
    Err(why) => (vec![why], String::new()),
  };

  Some(Checked::of(&words.name, &faults, &clean))
}

/// The functions the change since `since` added or grew past the limit of their length, and a `notice:` line for
/// what it could not read. The change check and the close's pre-check alone owe it, for every repository.
pub fn function_length_check(repo: &Repository, since: &str) -> Checked {
  let words = &QUICK_CHECKS.function_length;
  let clean = fill_marks(&words.clean, &[("limit", &words.limit.to_string())]);
  let (faults, notices) = match function_length::judge(&repo.root, since) {
    Ok(judged) => (judged.faults, judged.notices),
    Err(why) => (vec![why], Vec::new()),
  };
  let mut checked = Checked::of(&words.name, &faults, &clean);

  checked.lines.extend(notices);
  checked
}

/// Every quick check the declaration enables, in the order it names them, then the `artifact` check where it
/// has an `[artifact]` table and the `empty-line` check where the repository stands on `bmo-ui`.
pub fn enabled_checks(repo: &Repository, env: &Env) -> Vec<Checked> {
  repo
    .declaration
    .check
    .quick
    .iter()
    .map(|check| quick_check(*check, repo, env))
    .chain(artifact_check(repo))
    .chain(empty_line_check(repo))
    .collect()
}
