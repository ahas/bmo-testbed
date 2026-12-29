//! The absolute paths a command names (docs/boundary.md, 「Placement」): those inside its own checkout are
//! written again for the copy it runs in on another machine, and any other keeps it on this one.

use std::path::{Component, Path};

use bmo_testbed_core::placement::Placement;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::turn::Env;

use super::bench::git;
use super::git_ignored;

// Stands for the checkout's top while the words are judged; no command line holds it.
const TOP: char = '\u{1}';

/// What keeps a command on this machine.
#[derive(Debug, PartialEq, Eq)]
pub enum Bound {
  /// A path another machine does not hold, as the word naming it reads.
  Path(String),
  /// A shell's line that does not read.
  Unread,
}

/// Why the words of a command started in `cwd` would not mean the same where `place` would run them, as the
/// line saying so; none where they would.
pub fn why_held(words: &[String], cwd: &Path, env: &Env, place: &dyn Placement) -> Option<String> {
  let found = git(cwd, &["rev-parse", "--show-toplevel"]);
  let top = if found.is_empty() { cwd } else { Path::new(&found) };
  let home = env.get("HOME").map(String::as_str).filter(|home| home.len() > 1);

  let said = &LANES.placed;
  let naming = |line: &str, path: &str| {
    let top = top.to_string_lossy();

    fill_marks(line, &[("path", &path.replace('\n', " ")), ("top", &top)])
  };

  match bound(words, top, home) {
    Some(Bound::Path(path)) => Some(naming(&said.stays_path, &path)),
    Some(Bound::Unread) => Some(said.stays_unread.clone()),
    None if place.rewrites_paths() => None,
    None => spellings(words, top).first().map(|path| naming(&said.stays_unwritten, path)),
  }
}

/// Every way the words write the checkout's top, a link to it among them.
pub fn spellings(words: &[String], top: &Path) -> Vec<String> {
  let Ok(real) = top.canonicalize() else {
    return Vec::new();
  };
  let mut spelled: Vec<String> = Vec::new();

  for word in words {
    for (start, _) in word.match_indices('/').filter(|(at, _)| starts_path(word, *at)) {
      for end in start + 1..=word.len() {
        if !word.is_char_boundary(end) || !ends_name(&word[end..]) {
          continue;
        }

        let path = &word[start..end];

        if !path.ends_with('/') && Path::new(path).canonicalize().is_ok_and(|found| found == real) {
          if !spelled.iter().any(|known| known == path) {
            spelled.push(path.to_owned());
          }

          break;
        }
      }
    }
  }

  spelled
}

/// The word with each of those spellings of the checkout's top written as `to`.
pub fn rewritten(word: &str, spellings: &[String], to: &str) -> String {
  let mut out = String::with_capacity(word.len());
  let mut kept = 0;

  for (at, _) in word.match_indices('/') {
    if at < kept || !starts_path(word, at) {
      continue;
    }

    let spelled = spellings
      .iter()
      .filter(|spelled| word[at..].strip_prefix(spelled.as_str()).is_some_and(ends_name))
      .max_by_key(|spelled| spelled.len());

    if let Some(spelled) = spelled {
      out.push_str(&word[kept..at]);
      out.push_str(to);
      kept = at + spelled.len();
    }
  }

  out.push_str(&word[kept..]);
  out
}

/// What of the words names something only this machine holds, their checkout's top being `top`; none where all
/// of it is inside that checkout. Words ending in `sh -c <line>` have the line read word by word.
pub fn bound(words: &[String], top: &Path, home: Option<&str>) -> Option<Bound> {
  let spelled = spellings(words, top);
  let mut read: Vec<String> =
    words.iter().map(|word| rewritten(word, &spelled, &TOP.to_string())).collect();

  if let [.., shell, flag, line] = read.as_slice()
    && shell == "sh"
    && flag == "-c"
  {
    let Some(split) = shlex::split(line) else {
      return Some(Bound::Unread);
    };

    read.pop();
    read.extend(split);
  }

  read
    .iter()
    .find(|word| {
      spelled.iter().any(|spelled| word.contains(spelled.as_str()))
        || home.is_some_and(|home| word.contains(home))
        || leaves(word, top)
    })
    .map(|word| Bound::Path(word.replace(TOP, &top.to_string_lossy())))
}

// Whether a path may begin at this place of a word: at its start, after what separates a path from what stands
// before it, or joined to a flag such as `-L`; a `//`, as a URL's scheme is followed by, begins none.
fn starts_path(word: &str, at: usize) -> bool {
  if word[at..].starts_with("//") {
    return false;
  }

  let before = word[..at].rsplit(separates).next().unwrap_or_default();

  before.is_empty() || (before.starts_with('-') && !before.contains('/'))
}

fn ends_name(rest: &str) -> bool {
  rest.chars().next().is_none_or(|next| next == '/' || separates(next))
}

fn separates(mark: char) -> bool {
  mark.is_whitespace() || "=<>;|&():,'\"`".contains(mark)
}

// Whether a word, the checkout's top written as `TOP`, names a path outside the checkout or a file of it that
// git ignores, behind a redirection or a name too; every machine has its devices. A word naming the top is
// read more closely, since its leading `/` no longer marks it.
fn leaves(word: &str, top: &Path) -> bool {
  let named = word.contains(TOP);
  let parts = word.split(|mark| if named { separates(mark) } else { "=<>;|&(".contains(mark) });

  parts.into_iter().any(|part| match part.split_once(TOP) {
    Some((_, below)) => !held_by_a_copy(below, top),
    // `//host/…` after a scheme's colon is no path of this machine.
    None => part.starts_with('/') && !part.starts_with("/dev/") && !(named && part.starts_with("//")),
  })
}

// Whether what stands below the checkout's top is in a copy of the checkout too: inside it, and no file git
// ignores there.
fn held_by_a_copy(below: &str, top: &Path) -> bool {
  let mut names = Vec::new();

  for part in Path::new(below.trim_start_matches('/')).components() {
    match part {
      Component::Normal(name) => names.push(name.to_string_lossy()),
      Component::ParentDir if names.pop().is_none() => return false,
      _ => {}
    }
  }

  let path = names.join("/");

  if !top.join(&path).is_file() {
    return true;
  }

  !git_ignored::ignored_in(top).is_ok_and(|ignored| {
    ignored.iter().any(|left| left == path.as_bytes()) || git_ignored::lies_in_ignored(&path, &ignored)
  })
}
