//! Going back (docs/deploy.md, 「Going back: `deploy rollback`」): which releases still stand to go back to, which
//! store migrations the release being left carries that the older release cannot read, and which commit a
//! rollback holds back from being laid again.

use std::path::Path;

use bmo_testbed_core::declaration::Database;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;

use crate::release::{is_release_name, releases_dir, same_place};
use crate::tree::DeployRecord;

/// The releases standing beside the deploy tree, by name in order, the live one marked.
pub fn standing_releases(deploy_dir: &Path, live: Option<&Path>) -> Vec<String> {
  let releases = releases_dir(deploy_dir);
  let mut names: Vec<String> = std::fs::read_dir(&releases)
    .map(|entries| {
      entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| is_release_name(name))
        .collect()
    })
    .unwrap_or_default();

  names.sort();
  names
    .into_iter()
    .map(|name| {
      let is_live = live.is_some_and(|live| same_place(live, &releases.join(&name)));

      if is_live {
        fill_marks(&DEPLOY.going_back.live_mark, &[("name", &name)])
      } else {
        name
      }
    })
    .collect()
}

/// Whether a release stands under its name: a worktree, whole or not.
pub fn release_stands(release: &Path) -> bool {
  release.is_dir() && release.join(".git").exists()
}

/// The paths among those the release being left adds or changes against the older one that its store declares
/// among its migrations and does not declare an older release reads all the same, in the order given.
pub fn unreadable_migrations(changed: &[String], store: Option<&Database>) -> Vec<String> {
  let Some(store) = store else { return Vec::new() };
  let named = |globs: &[String], path: &str| globs.iter().any(|glob| glob_matches(glob, path));

  changed
    .iter()
    .filter(|path| named(&store.migrations, path) && !named(&store.rollback_safe, path))
    .cloned()
    .collect()
}

// A glob from the repository's root against a path from it, read the way the suite reads the declaration's
// globs: case counts, and `*` stops at a separator.
fn glob_matches(pattern: &str, path: &str) -> bool {
  glob::Pattern::new(pattern).is_ok_and(|glob| {
    glob.matches_with(
      path,
      glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
      },
    )
  })
}

/// The commit a rollback holds that a deployment of `commit` would lay again: the record's held commit, where
/// `commit` is that one or one it carries. `carries(later, earlier)` says whether `later` carries `earlier`.
pub fn held_from<'a>(
  record: &'a DeployRecord,
  commit: &str,
  carries: &dyn Fn(&str, &str) -> bool,
) -> Option<&'a str> {
  let from = record.rolled_back_from.as_str();

  (!from.is_empty() && (from == commit || carries(from, commit))).then_some(from)
}

/// The commit a rollback to `target` holds from the record it replaces: the one an earlier rollback still holds,
/// else the commit live; none where `target` is that commit or carries it, since nothing newer is left behind.
pub fn held_after(previous: &DeployRecord, target: &str, carries: &dyn Fn(&str, &str) -> bool) -> String {
  let from = if previous.rolled_back_from.is_empty() {
    &previous.commit
  } else {
    &previous.rolled_back_from
  };

  if from.is_empty() || from == target || carries(target, from) {
    String::new()
  } else {
    from.clone()
  }
}
