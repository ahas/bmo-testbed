//! What would go up, checked before any push: the path of every file a commit adds to what GitHub's main holds,
//! every line it adds to one, and the words sent beside it; a line the public version of a file holds is public
//! already. Any finding keeps the run on this machine. A finding names the place and the kind, never what was
//! found.

use std::collections::HashSet;
use std::path::Path;

use bmo_secret_shapes::{MARKER, Shape};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_suite::quick::personal_data::personal_data_in;

use super::{Snapshot, git};

/// A snapshot nothing was found in, the one thing a push takes.
#[derive(Debug)]
pub struct Cleared(Snapshot);

impl Cleared {
  pub fn snapshot(&self) -> &Snapshot {
    &self.0
  }
}

/// What no push may hold, beside the personal data and secret shapes every one is read for.
#[derive(Debug)]
pub struct Screen {
  names: Vec<String>,
}

impl Screen {
  /// With the names of the file the settings name, one to a line, blank lines and `#` lines aside; a file named
  /// and not read is why nothing is sent.
  pub fn reading(names_file: Option<&Path>) -> Result<Self, String> {
    let text = match names_file {
      Some(file) => std::fs::read_to_string(file)
        .map_err(|why| fill_marks(&RUNNERS.words.no_names, &[("why", &why.to_string())]))?,
      None => String::new(),
    };
    let names = text
      .lines()
      .map(str::trim)
      .filter(|line| !line.is_empty() && !line.starts_with('#'))
      .map(str::to_lowercase)
      .collect();

    Ok(Self { names })
  }

  // What the text holds, each finding naming `place`; `allowed` is what the repository declares no personal
  // data.
  fn read(&self, place: &str, text: &str, allowed: &[String], digests: bool) -> Vec<String> {
    let words = &RUNNERS.words;
    let mut findings = personal_data_in(place, text, allowed);
    let taken = |shape: &Shape| !digests || shape.name() != RUNNERS.clean.digest_shape;
    let shapes = bmo_secret_shapes::redact_shapes(text, MARKER, taken).found;

    findings.extend(
      shapes
        .iter()
        .map(|found| fill_marks(&words.secret, &[("place", place), ("kind", found.shape)])),
    );

    let lower = text.to_lowercase();

    if self.names.iter().any(|name| lower.contains(name)) {
      findings.push(fill_marks(&words.name, &[("place", place)]));
    }

    findings
  }

  /// The snapshot cleared to go up, with the `beside` texts sent along, each under the label it is named by;
  /// else every finding.
  pub fn clear(
    &self,
    snapshot: Snapshot,
    allowed: &[String],
    beside: &[(&str, &str)],
  ) -> Result<Cleared, Vec<String>> {
    let mut findings: Vec<String> =
      beside.iter().flat_map(|(place, text)| self.read(place, text, allowed, false)).collect();

    match self.changed(&snapshot, allowed) {
      Ok(found) => findings.extend(found),
      Err(why) => findings.push(why),
    }

    if findings.is_empty() { Ok(Cleared(snapshot)) } else { Err(findings) }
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
      let in_path = if added { self.read(&words.a_path, path, allowed, false) } else { Vec::new() };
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

      findings.extend(self.read(place, &new.join("\n"), allowed, digests));
    }

    Ok(findings)
  }
}
