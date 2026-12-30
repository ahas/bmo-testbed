//! What would go up, checked before any push: the path of every file a commit adds to what GitHub's main holds,
//! every line it adds to one, and the words sent beside it; a line the public version of a file holds is public
//! already. Any finding keeps the run on this machine. A finding names the place, its line and the kind, never
//! what was found. In a file's lines alone, a value proven to be code is no finding.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use bmo_secret_shapes::{MARKER, Shape};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_suite::quick::personal_data::personal_data_in;
use regex::{Regex, RegexBuilder};

use super::code::Code;
use super::{Snapshot, git};

/// A snapshot and the plan sent with it, nothing found in either: the one thing a push takes.
#[derive(Debug)]
pub struct Cleared {
  snapshot: Snapshot,
  plan: Option<String>,
}

impl Cleared {
  pub fn snapshot(&self) -> &Snapshot {
    &self.snapshot
  }

  /// The plan's text as it was read.
  pub fn plan(&self) -> Option<&str> {
    self.plan.as_deref()
  }
}

/// What a text being read is.
#[derive(Clone, Copy)]
enum Source<'a> {
  /// A path, which has no lines.
  Path,
  /// The words sent beside the commit.
  Words,
  /// The lines a commit adds to a file, each at its own place among blank ones, with the whole file.
  File { whole: &'a str, digests: bool },
}

/// What no push may hold, beside the personal data and secret shapes every one is read for.
#[derive(Debug)]
pub struct Screen {
  names: Vec<Regex>,
}

impl Screen {
  /// With the names of the file the settings name: a pattern to a line, read without regard to case, up to a
  /// ` =>` where one is written, blank lines and `#` lines aside, ending at a section of hosts or private
  /// services. A file named and not read whole is why nothing is sent.
  pub fn reading(names_file: Option<&Path>) -> Result<Self, String> {
    let unread = |why: String| fill_marks(&RUNNERS.words.no_names, &[("why", &why)]);
    let text = match names_file {
      Some(file) => std::fs::read_to_string(file).map_err(|why| unread(why.to_string()))?,
      None => String::new(),
    };
    let names = text
      .lines()
      .map(str::trim)
      .take_while(|line| !RUNNERS.clean.name_sections.iter().any(|section| line == section))
      .filter(|line| !line.is_empty() && !line.starts_with('#'))
      .enumerate()
      .map(|(at, line)| {
        let pattern = line.split_once("=>").map_or(line, |(pattern, _)| pattern.trim_end());

        // The pattern is one of the names, so its error is not quoted.
        RegexBuilder::new(pattern)
          .case_insensitive(true)
          .build()
          .ok()
          .filter(|_| !pattern.is_empty())
          .ok_or_else(|| unread(fill_marks(&RUNNERS.words.bad_name, &[("at", &(at + 1).to_string())])))
      })
      .collect::<Result<_, _>>()?;

    Ok(Self { names })
  }

  /// What a plan sent alone holds.
  pub fn read_plan(&self, plan: &str, allowed: &[String]) -> Vec<String> {
    self.read(&RUNNERS.words.the_plan, plan, allowed, Source::Words)
  }

  // What the text holds, each finding naming `place`; `allowed` is what the repository declares no personal
  // data.
  fn read(&self, place: &str, text: &str, allowed: &[String], source: Source) -> Vec<String> {
    let mut findings = personal_data_in(place, text, allowed);

    findings.extend(secrets(place, text, source));

    let lines: BTreeSet<usize> = self
      .names
      .iter()
      .flat_map(|name| name.find_iter(text))
      .map(|found| 1 + text[..found.start()].matches('\n').count())
      .collect();
    let words = &RUNNERS.words;

    match source {
      Source::Path if !lines.is_empty() => {
        findings.push(fill_marks(&words.name_unlined, &[("place", place)]));
      }
      Source::Path => {}
      Source::Words | Source::File { .. } => findings.extend(
        lines
          .iter()
          .map(|line| fill_marks(&words.name, &[("place", place), ("line", &line.to_string())])),
      ),
    }

    findings
  }

  /// The snapshot cleared to go up, with the plan and the `beside` texts sent along, each of these under the
  /// label it is named by; else every finding.
  pub fn clear(
    &self,
    snapshot: Snapshot,
    allowed: &[String],
    plan: Option<&str>,
    beside: &[(&str, &str)],
  ) -> Result<Cleared, Vec<String>> {
    let mut findings: Vec<String> = beside
      .iter()
      .copied()
      .chain(plan.map(|plan| (RUNNERS.words.the_plan.as_str(), plan)))
      .flat_map(|(place, text)| self.read(place, text, allowed, Source::Words))
      .collect();

    match self.changed(&snapshot, allowed) {
      Ok(found) => findings.extend(found),
      Err(why) => findings.push(why),
    }

    if findings.is_empty() {
      Ok(Cleared {
        snapshot,
        plan: plan.map(str::to_owned),
      })
    } else {
      Err(findings)
    }
  }

  // Read off the commit being pushed, not the working tree, which may move on meanwhile.
  fn changed(&self, snapshot: &Snapshot, allowed: &[String]) -> Result<Vec<String>, String> {
    let words = &RUNNERS.words;
    let at = &snapshot.checkout;
    let listed = git(
      at,
      &[
        "diff-tree",
        "-r",
        "-z",
        "--no-renames",
        "--diff-filter=d",
        &snapshot.fork,
        &snapshot.commit,
      ],
      &[],
    )?;
    let mut records = listed.split(|byte| *byte == 0);
    let mut findings = Vec::new();

    while let (Some(meta), Some(path)) = (records.next(), records.next()) {
      let Ok(path) = std::str::from_utf8(path) else {
        findings.push(words.unread_path.clone());
        continue;
      };
      let meta = String::from_utf8_lossy(meta);
      // `:<old mode> <new mode> <old blob> <new blob> <status>`
      let fields: Vec<&str> = meta.split_whitespace().collect();
      let [_, mode, old, blob, status] = fields[..] else {
        return Err(words.unread_path.clone());
      };
      let added = status == "A";
      let in_path = if added { self.read(&words.a_path, path, allowed, Source::Path) } else { Vec::new() };
      // A path that is a finding itself is not repeated.
      let place = if in_path.is_empty() { path } else { words.a_file.as_str() };

      findings.extend(in_path.iter().cloned());

      let unread = || fill_marks(&words.unreadable, &[("place", place)]);

      if mode == "160000" {
        findings.push(unread());
        continue;
      }

      let content = git(at, &["cat-file", "blob", blob], &[])?;
      let Some(text) = std::str::from_utf8(&content).ok().filter(|text| !text.contains('\0')) else {
        findings.push(unread());
        continue;
      };
      let public = if added { Vec::new() } else { git(at, &["cat-file", "blob", old], &[])? };
      let public = String::from_utf8_lossy(&public);
      let public: HashSet<&str> = public.lines().collect();
      // Blanked rather than dropped, so a finding's line number is the file's.
      let new: Vec<&str> = text.lines().map(|line| if public.contains(line) { "" } else { line }).collect();
      let digests = Path::new(path)
        .file_name()
        .is_some_and(|name| RUNNERS.clean.digest_files.iter().any(|one| name == one.as_str()));

      let source = Source::File {
        whole: text,
        digests,
      };

      findings.extend(self.read(place, &new.join("\n"), allowed, source));
      findings.extend(spanning(place, text, &public));
    }

    Ok(findings)
  }
}

// The secret shapes of a text, read line by line so that each finding names its line.
fn secrets(place: &str, text: &str, source: Source) -> Vec<String> {
  let digests = matches!(source, Source::File { digests: true, .. });
  let taken = |shape: &Shape| !digests || shape.name() != RUNNERS.clean.digest_shape;
  let found = |text: &str| bmo_secret_shapes::redact_shapes(text, MARKER, taken).found;
  let whole = found(text);

  if whole.is_empty() {
    return Vec::new();
  }

  let mut findings = Vec::new();
  let mut placed = HashSet::new();
  let mut code = None;

  if !matches!(source, Source::Path) {
    for (number, line) in text.lines().enumerate() {
      let here = found(line);

      if here.is_empty() {
        continue;
      }

      placed.extend(here.iter().map(|one| one.shape));

      let judged = here.iter().all(|one| one.shape == RUNNERS.clean.code_shape);

      if let Source::File { whole, .. } = source
        && judged
        && code.get_or_insert_with(|| Code::new(whole)).holds_code_alone(number)
      {
        continue;
      }

      findings.extend(here.iter().map(|one| secret(place, Some(number + 1), one.shape)));
    }
  }

  let unplaced = whole.iter().filter(|one| !placed.contains(one.shape));

  findings.extend(unplaced.map(|one| secret(place, None, one.shape)));
  findings
}

fn secret(place: &str, line: Option<usize>, kind: &str) -> String {
  let words = &RUNNERS.words;

  match line {
    Some(line) => {
      fill_marks(&words.shape, &[("place", place), ("line", &line.to_string()), ("kind", kind)])
    }
    None => fill_marks(&words.shape_unlined, &[("place", place), ("kind", kind)]),
  }
}

// A shape over several lines is read in the whole file, a public first line may open one: found where it takes
// in a line the public version does not hold, the first such line named.
fn spanning(place: &str, text: &str, public: &HashSet<&str>) -> Option<String> {
  let spans = |shape: &Shape| RUNNERS.clean.spanning_shapes.iter().any(|one| one == shape.name());
  let read = bmo_secret_shapes::redact_shapes(text, MARKER, spans);
  let left: HashSet<&str> = read.text.lines().collect();
  let found = read.found.first()?;
  let at = text.lines().position(|line| !public.contains(line) && !left.contains(line))?;

  Some(secret(place, Some(at + 1), found.shape))
}
