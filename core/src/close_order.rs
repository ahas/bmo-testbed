//! Who stands on whom in the close lines and who may take them (docs/testbed.md, 「The close line」): the rules
//! alone, over what the tickets ahead of a close say.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::policy::close_line::CLOSE_LINE;

/// A close standing ahead of another in a line they share. A list of them runs oldest first and holds every close
/// ahead in any line of the one looking.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ahead {
  /// The name of its tickets.
  pub name: String,
  /// The lock of every line it stands in.
  pub lines: BTreeSet<PathBuf>,
  /// The commit it has said, by line.
  pub commits: BTreeMap<PathBuf, String>,
  /// The closes its commits stand on; none where it has written none.
  pub under: Option<Vec<String>>,
  pub doubted: bool,
  /// Its check passed.
  pub checked: bool,
  /// It passes no close.
  pub follows: bool,
  /// How many closes have passed it.
  pub passed: usize,
  /// It holds its lines.
  pub holding: bool,
}

/// Why a close waits for one ahead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
  /// It has still to say the commit that would be stood on.
  NoCommit,
  /// It is stood on, or waited behind, and has still to leave.
  Under,
  /// It has been passed as often as the line allows.
  Protected,
  /// Its check passed with nothing under it left, so it lands next.
  Landing,
  /// It holds the line.
  Held,
}

impl Why {
  /// The reason as a waiting line says it, of the close waited for.
  pub fn words(self) -> &'static str {
    let words = &CLOSE_LINE.why;

    match self {
      Self::NoCommit => &words.no_commit,
      Self::Under => &words.under,
      Self::Protected => &words.protected,
      Self::Landing => &words.landing,
      Self::Held => &words.held,
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocker {
  pub name: String,
  pub why: Why,
}

impl Blocker {
  fn new(one: &Ahead, why: Why) -> Self {
    Self {
      name: one.name.clone(),
      why,
    }
  }
}

/// Whether a close passed `passed` times is passed no further.
pub fn protected(follows: bool, passed: usize) -> bool {
  !follows && passed >= CLOSE_LINE.numbers.pass_limit
}

// Whether the closes standing under `one` in each of its lines are just those picked there.
fn stands_on(one: &Ahead, under: &[String], picked: &[&Ahead], ahead: &[Ahead]) -> bool {
  one.lines.iter().all(|line| {
    let there = |other: &&Ahead| other.lines.contains(line);
    let below = ahead.iter().filter(|other| under.contains(&other.name)).filter(there);

    picked.iter().copied().filter(there).eq(below)
  })
}

/// The closes of `ahead` a close standing in the lines `own` stands on, oldest first; or the close whose commit
/// it has to wait for.
pub fn choose(own: &BTreeSet<PathBuf>, ahead: &[Ahead]) -> Result<Vec<String>, Blocker> {
  let mut picked: Vec<&Ahead> = Vec::new();

  for (at, one) in ahead.iter().enumerate() {
    if !one.lines.is_subset(own) || (one.doubted && !one.checked) {
      continue;
    }

    let under = one.under.as_deref().unwrap_or_default();
    let waits_behind = |other: &Ahead| !other.lines.is_disjoint(&one.lines) && !under.contains(&other.name);

    if one.follows && ahead[..at].iter().any(waits_behind) {
      continue;
    }
    if one.under.is_some() && !stands_on(one, under, &picked, ahead) {
      continue;
    }
    if one.lines.iter().any(|line| !one.commits.contains_key(line)) {
      return Err(Blocker::new(one, Why::NoCommit));
    }
    // A ticket with its commits and nothing written under it does not say what they stand on.
    if one.under.is_some() {
      picked.push(one);
    }
  }

  Ok(picked.into_iter().map(|one| one.name.clone()).collect())
}

/// Whether a close whose check passed and whose commits stand on `under` may take its lines over every close of
/// `ahead`; else the oldest it waits for.
pub fn may_land(follows: bool, under: &[String], ahead: &[Ahead]) -> Result<(), Blocker> {
  let standing = |name: &String| ahead.iter().any(|one| one.name == *name);

  for one in ahead {
    let lands_next = !one.follows && one.checked && !one.under.iter().flatten().any(standing);
    let why = if one.holding {
      Why::Held
    } else if follows || under.contains(&one.name) {
      Why::Under
    } else if protected(one.follows, one.passed) {
      Why::Protected
    } else if lands_next {
      Why::Landing
    } else {
      continue;
    };

    return Err(Blocker::new(one, why));
  }

  Ok(())
}
