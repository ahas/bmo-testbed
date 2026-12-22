//! The settings file: the folder merged in, whether a run only counts, what is left out, and the sets of
//! files with how long each rests and whether it keeps its modification times. A file in no set is not
//! touched.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_core::policy::fill_shown;
use glob::{MatchOptions, Pattern};
use serde::Deserialize;

use crate::policy::DEDUPE;

/// A `*` stays within one folder; only `**` crosses folders.
const WITHIN_FOLDERS: MatchOptions = MatchOptions {
  case_sensitive: true,
  require_literal_separator: true,
  require_literal_leading_dot: false,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetSettings {
  pub files: Vec<String>,
  pub settle_minutes: u64,
  #[serde(default)]
  pub keep_times: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
  pub root: String,
  pub dry_run: bool,
  #[serde(default)]
  pub exclude: Vec<String>,
  #[serde(default)]
  pub set: Vec<SetSettings>,
}

pub struct FileSet {
  /// The set's globs as written, which a report names it by.
  pub name: String,
  files: Vec<Pattern>,
  pub settle: Duration,
  pub keep_times: bool,
}

pub struct Plan {
  pub root: PathBuf,
  pub dry_run: bool,
  exclude: Vec<Pattern>,
  pub sets: Vec<FileSet>,
}

/// Where the settings file stands under a data root.
pub fn settings_path(data_root: &Path) -> PathBuf {
  data_root.join("env").join(&DEDUPE.names.settings_file)
}

fn wrong(why: &dyn std::fmt::Display) -> String {
  fill_shown(&DEDUPE.words.settings_wrong, &[("why", why)])
}

fn patterns(globs: &[String]) -> Result<Vec<Pattern>, String> {
  globs
    .iter()
    .map(|one| Pattern::new(one).map_err(|why| wrong(&format!("{one}: {why}"))))
    .collect()
}

impl Plan {
  pub fn read(path: &Path) -> Result<Self, String> {
    let unread = |why: &dyn std::fmt::Display| {
      fill_shown(&DEDUPE.words.settings_unread, &[("path", &path.display()), ("why", why)])
    };
    let text = std::fs::read_to_string(path).map_err(|why| unread(&why))?;

    Self::of(toml::from_str(&text).map_err(|why| unread(&why.message()))?)
  }

  pub fn of(settings: Settings) -> Result<Self, String> {
    let root = PathBuf::from(&settings.root);

    if !root.is_absolute() {
      return Err(wrong(&"root is not an absolute path"));
    }

    let sets = settings
      .set
      .iter()
      .map(|one| {
        Ok(FileSet {
          name: one.files.join(", "),
          files: patterns(&one.files)?,
          settle: Duration::from_secs(one.settle_minutes.saturating_mul(60)),
          keep_times: one.keep_times,
        })
      })
      .collect::<Result<_, String>>()?;

    Ok(Self {
      root,
      dry_run: settings.dry_run,
      exclude: patterns(&settings.exclude)?,
      sets,
    })
  }

  /// Whether a path under the root is left out, a folder with all it holds: an exclude glob with no slash
  /// is matched against the name, one with a slash against the path from the root.
  pub fn excludes(&self, relative: &Path) -> bool {
    let name = relative.file_name().map(Path::new);

    self.exclude.iter().any(|one| {
      let subject = if one.as_str().contains('/') { Some(relative) } else { name };

      subject.is_some_and(|subject| one.matches_path_with(subject, WITHIN_FOLDERS))
    })
  }

  /// The first set a file's path from the root matches.
  pub fn set_of(&self, relative: &Path) -> Option<usize> {
    self
      .sets
      .iter()
      .position(|set| set.files.iter().any(|one| one.matches_path_with(relative, WITHIN_FOLDERS)))
  }
}
