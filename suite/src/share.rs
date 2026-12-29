//! One share of a test run split over several machines (docs/suite.md, 「A share of a run」): the variable
//! naming it, which names fall to it, and the words Cargo and a test binary are run with for it.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::suite::SUITE;
use sha2::{Digest, Sha256};

/// The variable naming the share of a run, `<index>/<count>` from 1.
pub const SHARE_VARIABLE: &str = "BMO_TESTBED_SHARE";

// The words of `cargo test` that pick targets, none of which runs the documentation tests beside another.
const TARGET_SELECTIONS: [&str; 10] = [
  "--lib",
  "--bins",
  "--bin",
  "--tests",
  "--test",
  "--examples",
  "--example",
  "--benches",
  "--bench",
  "--all-targets",
];

// The test harness's options that take their value as the next word.
const VALUE_OPTIONS: [&str; 6] =
  ["--test-threads", "--color", "--format", "--logfile", "--shuffle-seed", "-Z"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
  index: u64,
  count: u64,
}

impl Share {
  pub fn read(text: &str) -> Option<Self> {
    let (index, count) = text.split_once('/')?;
    let share = Self {
      index: index.parse().ok()?,
      count: count.parse().ok()?,
    };

    (share.index >= 1 && share.index <= share.count).then_some(share)
  }

  /// The share the environment names, none where it names none; the line saying so where it names one that
  /// does not read.
  pub fn from_env() -> Result<Option<Self>, String> {
    match std::env::var(SHARE_VARIABLE) {
      Ok(value) if !value.is_empty() => Self::read(&value)
        .map(Some)
        .ok_or_else(|| fill_shown(&SUITE.share.unread, &[("value", &value)])),
      _ => Ok(None),
    }
  }

  pub fn first(&self) -> bool {
    self.index == 1
  }

  /// Whether a name falls to this share, by its hash, so every name falls to one share of the count.
  pub fn holds(&self, name: &str) -> bool {
    let digest = Sha256::digest(name.as_bytes());
    let head: [u8; 8] = digest[..8].try_into().unwrap_or_default();

    u64::from_be_bytes(head) % self.count == self.index - 1
  }

  /// The words Cargo is run with for this share: `cargo test` handed `runner` as its runner, and past the
  /// first share told to leave the documentation tests, which the runner cannot list, to the first. Any other
  /// command, the documentation tests asked alone, a build that runs nothing and a run naming its own runner
  /// stand as they are.
  pub fn cargo_words(&self, args: &[String], runner: &str) -> Vec<String> {
    let ours = args.first().is_some_and(|first| first == "test" || first == "t");
    let own = args.split(|word| word == "--").next().unwrap_or_default();
    let stands = !ours
      || own
        .iter()
        .any(|word| word == "--no-run" || word == "--doc" || word.contains(".runner="));

    if stands {
      return args.to_vec();
    }

    let selected = own.iter().any(|word| {
      TARGET_SELECTIONS
        .iter()
        .any(|one| word == one || word.strip_prefix(one).is_some_and(|rest| rest.starts_with('=')))
    });
    let mut words = vec![args[0].clone(), "--config".to_owned(), runner.to_owned()];

    if !self.first() && !selected {
      words.push("--tests".to_owned());
    }

    words.extend_from_slice(&args[1..]);
    words
  }

  /// The words a test binary is run with for this share, asked for its tests' names through the command
  /// `prepared` makes ready; none where the share holds nothing of it. A documentation test and a binary that
  /// lists no tests are the first share's whole.
  pub fn binary_words(
    &self,
    executable: &str,
    args: &[String],
    prepared: &dyn Fn(&mut Command),
  ) -> Option<Vec<String>> {
    let whole = || self.first().then(|| args.to_vec());

    if is_documentation_test(executable) {
      return whole();
    }

    let mut listing = Command::new(executable);

    listing
      .args(without(args, &["--format"], &["-q", "--quiet"]))
      .args(["--list", "--format", "terse"])
      .stdin(Stdio::null());
    prepared(&mut listing);

    let Some(names) = listing
      .output()
      .ok()
      .filter(|done| done.status.success())
      .and_then(|done| listed(&String::from_utf8_lossy(&done.stdout)))
    else {
      return whole();
    };
    let chosen: Vec<String> = names.into_iter().filter(|name| self.holds(name)).collect();

    if chosen.is_empty() {
      return None;
    }

    // The listing already answered the filters and skips, so the names alone are asked, whole.
    let mut words = options(args);

    words.push("--exact".to_owned());
    words.extend(chosen);
    Some(words)
  }
}

// rustdoc builds a documentation test into a temporary folder of its own, and its binary run to list would run
// the test.
fn is_documentation_test(executable: &str) -> bool {
  Path::new(executable)
    .parent()
    .and_then(Path::file_name)
    .and_then(OsStr::to_str)
    .is_some_and(|folder| folder.starts_with("rustdoctest"))
}

// The names a libtest listing in the terse format holds; none where a line of it is anything else.
fn listed(said: &str) -> Option<Vec<String>> {
  said
    .lines()
    .filter(|line| !line.is_empty())
    .map(|line| {
      line
        .strip_suffix(": test")
        .or_else(|| line.strip_suffix(": benchmark"))
        .map(str::to_owned)
    })
    .collect()
}

// The words without the named options and their values, and without the named flags.
fn without(args: &[String], valued: &[&str], flags: &[&str]) -> Vec<String> {
  let mut words = args.iter();
  let mut kept = Vec::new();

  while let Some(word) = words.next() {
    if valued.contains(&word.as_str()) {
      words.next();
    } else if !flags.contains(&word.as_str())
      && !valued
        .iter()
        .any(|one| word.strip_prefix(one).is_some_and(|rest| rest.starts_with('=')))
    {
      kept.push(word.clone());
    }
  }

  kept
}

// The harness's options of a run alone: no filter, no skip and no `--exact`.
fn options(args: &[String]) -> Vec<String> {
  let mut words = without(args, &["--skip"], &["--exact"]).into_iter();
  let mut kept = Vec::new();

  while let Some(word) = words.next() {
    if VALUE_OPTIONS.contains(&word.as_str()) {
      kept.push(word);
      kept.extend(words.next());
    } else if word.starts_with('-') {
      kept.push(word);
    }
  }

  kept
}

/// `crate-tests share`: Cargo's runner for one share of a run, running the share's tests of the binary Cargo
/// handed it; the code it ended with.
pub fn run_share(executable: &str, args: &[String]) -> u8 {
  let share = match Share::from_env() {
    Ok(share) => share,
    Err(why) => {
      eprintln!("{why}");
      return 2;
    }
  };
  let prepared = |command: &mut Command| {
    command.env_remove(SHARE_VARIABLE);
  };
  let words = match share {
    Some(share) => share.binary_words(executable, args, &prepared),
    None => Some(args.to_vec()),
  };
  let Some(words) = words else { return 0 };
  let mut command = Command::new(executable);

  command.args(words);
  prepared(&mut command);

  match command.status() {
    Ok(status) => u8::try_from(crate::crate_tests::exit_code(status)).unwrap_or(1),
    Err(why) => {
      eprintln!(
        "{}",
        fill_shown(&SUITE.crate_tests.unstarted, &[("executable", &executable), ("why", &why)])
      );
      1
    }
  }
}
