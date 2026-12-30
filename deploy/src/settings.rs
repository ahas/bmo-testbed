//! The settings files a release declares in its install declaration (docs/deploy.md, 「What the deploy run does,
//! in order」). Reading that declaration and filling a file stands behind a hand the binary answers, so this crate
//! stands on no crate of the testbed that does.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::install::FILE;
use bmo_testbed_core::turn::Env;

/// What the hand is asked of one release.
pub struct SettingsAsk<'a> {
  /// The repository's name.
  pub name: &'a str,
  /// The install declaration the release carries.
  pub declared: &'a str,
  /// The one the live release carries, if it carries one.
  pub live: Option<&'a str>,
  /// The repository's own deploy tree, which is none of the other repositories'.
  pub deploy_dir: &'a Path,
  /// The checkouts of the machine's registry, whose live releases declare what else is installed.
  pub checkouts: &'a [PathBuf],
  pub env: &'a Env,
  /// Whether the files are written, or only judged.
  pub write: bool,
}

/// What the hand answers: paths and sentences, never a value.
#[derive(Debug, Default)]
pub struct SettingsSaid {
  /// Why the deployment may not go on.
  pub refused: Vec<String>,
  pub warnings: Vec<String>,
  /// The files a writing would make stand, where nothing was written.
  pub stands: Vec<PathBuf>,
  /// The files written and made.
  pub written: Vec<PathBuf>,
}

pub type SettingsHand = fn(&SettingsAsk<'_>) -> Result<SettingsSaid, String>;

/// The install declaration a release folder holds; none where it holds none.
pub(crate) fn declaration_of(release: &Path) -> Result<Option<String>, String> {
  let path = release.join(FILE);

  match std::fs::read_to_string(&path) {
    Ok(text) => Ok(Some(text)),
    Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
    Err(why) => Err(fill_marks(
      &DEPLOY.run.settings_unread,
      &[("file", &path.display().to_string()), ("why", &why.to_string())],
    )),
  }
}
