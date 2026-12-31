//! What a stopped compile leaves in a build directory, thrown away before the next build trusts it
//! (docs/deploy.md, 「The Cargo build directory」). rustc links the files of its last finished incremental
//! session into the next one and writes some of them in place (rust-lang/rust#81280), so a compile that is
//! stopped changes the finished session.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::policy::fill_shown;
use crate::policy::suite::SUITE;
use crate::slow_library::FINGERPRINT_DIR;

/// The lock every Cargo run holds in a profile directory of its build directory for its whole build.
pub const CARGO_BUILD_LOCK_NAME: &str = ".cargo-build-lock";
pub const INCREMENTAL_DIR_NAME: &str = "incremental";
/// The file in a profile directory saying that every build in it since was checked for left state.
pub const MARK_NAME: &str = ".left-state";

/// The code Cargo exits with where what it was asked to build does not build.
pub const CARGO_FAILED_CODE: i64 = 101;

// Written by rustc as the last file of a session.
const LAST_WRITTEN_NAME: &str = "work-products.bin";
// The state the writes in place change.
const IN_PLACE_SUFFIX: &str = ".pre-lto.bc";
// The mark goes first and the incremental state last, so that a throwing away that is stopped is done again.
const THROWN_AWAY: [&str; 5] = [FINGERPRINT_DIR, "deps", "build", "examples", INCREMENTAL_DIR_NAME];
// Cargo's record of what a unit's compile said.
const OUTPUT_PREFIX: &str = "output-";
// A file's time comes from the kernel's coarse clock, which stands a little behind the one asked.
const CLOCK_SLACK: Duration = Duration::from_millis(100);

/// The time and the random part of an incremental session's or session lock's name, and what follows them in
/// a session's: `s-<time>-<random>-<hash>` once finished, `…-working` while rustc writes it.
pub fn session_name(name: &str) -> Option<(u128, String, Option<&str>)> {
  let mut parts = name.strip_prefix("s-")?.trim_end_matches(".lock").splitn(3, '-');
  let time = parts.next()?;
  let random = parts.next()?;

  Some((u128::from_str_radix(time, 36).ok()?, format!("s-{time}-{random}"), parts.next()))
}

/// How a guarded run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
  Passed,
  /// It failed by its own account, which the records of its compiles explain.
  Failed,
  /// It was not started, was ended by a signal or was ended as hung: never run again.
  Stopped,
}

/// A guarded build: told whether it is the run made once more, and where to say what it has to.
pub type Run<'a, T> = dyn FnMut(bool, &mut dyn FnMut(&str)) -> (T, Ended) + 'a;

/// The build `run` makes in the profile directories `profiles`, after what a stopped compile left there is
/// thrown away. One that fails on left state and not on the code has the directories emptied and is run once
/// more, `run` told so by `true`. What was thrown away, and why, is said through `say`.
pub fn guarded<T>(profiles: &[PathBuf], say: &mut dyn FnMut(&str), run: &mut Run<'_, T>) -> T {
  let unmade: Vec<&PathBuf> = profiles.iter().filter(|profile| !profile.is_dir()).collect();

  for profile in profiles {
    check(profile, say);
  }

  let since = SystemTime::now();
  let (mut answer, ended) = run(false, say);

  if ended == Ended::Failed
    && let Some(why) = left_state_failure(profiles, since)
  {
    for profile in profiles.iter().filter(|profile| profile.is_dir()) {
      let _held = build_lock(profile);

      say(&fill_shown(
        &SUITE.left_state.again,
        &[("mark", &SUITE.left_state.mark), ("why", &why), ("profile", &profile.display())],
      ));
      throw_away(profile, say);
    }

    answer = run(true, say).0;
  }

  // A directory the build itself made holds nothing from before the check.
  for profile in unmade.into_iter().filter(|profile| profile.is_dir()) {
    mark(profile);
  }

  answer
}

/// Throws away what a stopped compile left in the profile directory `profile`: once, everything where its
/// incremental state is from before builds were checked; after that, the state of each crate whose latest
/// finished session was written to after rustc finished it.
pub fn check(profile: &Path, say: &mut dyn FnMut(&str)) {
  if !profile.is_dir() {
    return;
  }

  let incremental = profile.join(INCREMENTAL_DIR_NAME);
  let marked = profile.join(MARK_NAME).exists();

  if !incremental.is_dir() {
    return mark(profile);
  }

  let _held = build_lock(profile);
  let words = &SUITE.left_state;

  if !marked && dirs_in(&incremental).iter().any(|krate| holds_in_place_state(krate)) {
    say(&fill_shown(&words.once, &[("mark", &words.mark), ("profile", &profile.display())]));
    throw_away(profile, say);

    return;
  }

  let mut changed = Vec::new();

  for krate in dirs_in(&incremental).iter().filter(|krate| written_after_finishing(krate)) {
    match std::fs::remove_dir_all(krate) {
      Ok(()) => changed.push(crate_name(krate)),
      Err(why) => say_kept(krate, &why, say),
    }
  }

  if !changed.is_empty() {
    changed.sort();
    say(&fill_shown(&words.changed, &[("mark", &words.mark), ("crates", &changed.join(", "))]));
  }

  mark(profile);
}

/// Why the build in `profiles` that started at `since` failed, where what its compiles said puts it on left
/// state; none where it is the code's.
pub fn left_state_failure(profiles: &[PathBuf], since: SystemTime) -> Option<String> {
  let since = since.checked_sub(CLOCK_SLACK).unwrap_or(since);

  profiles
    .iter()
    .flat_map(|profile| entries(&profile.join(FINGERPRINT_DIR)))
    .flat_map(|unit| entries(&unit))
    .filter(|file| {
      let named = file.file_name().is_some_and(|name| name.to_string_lossy().starts_with(OUTPUT_PREFIX));

      named && modified(file).is_some_and(|at| at >= since)
    })
    .filter_map(|file| std::fs::read(file).ok())
    .find_map(|said| String::from_utf8_lossy(&said).lines().find_map(left_state_line))
}

/// Whether a line of a build's output is one of this module's notices.
pub fn names_left_state(line: &str) -> bool {
  line.starts_with(&SUITE.left_state.mark)
}

// What a line of a compile's record says of left state.
fn left_state_line(line: &str) -> Option<String> {
  let words = &SUITE.left_state;
  let Ok(said) = serde_json::from_str::<Value>(line) else {
    return line.contains(&words.panicked).then(|| words.compiler_stopped.clone());
  };
  let level = said.get("level").and_then(Value::as_str)?;

  if !level.starts_with("error") {
    return None;
  }

  let message = said.get("message").and_then(Value::as_str).unwrap_or_default();

  if level.contains(&words.internal) || message.contains(&words.internal) {
    return Some(words.compiler_stopped.clone());
  }

  if let Some(code) = said.pointer("/code/code").and_then(Value::as_str) {
    return words.codes.iter().any(|one| one == code).then(|| code.to_owned());
  }

  if said.get("spans").and_then(Value::as_array).is_some_and(|spans| !spans.is_empty()) {
    return None;
  }

  let children = said.get("children").and_then(Value::as_array).into_iter().flatten();
  let texts = std::iter::once(&said)
    .chain(children)
    .flat_map(|one| ["message", "rendered"].map(|key| one.get(key).and_then(Value::as_str)));

  texts.flatten().flat_map(str::lines).find_map(|line| {
    let symbol = words
      .symbol_errors
      .iter()
      .find_map(|opening| Some(line.split_once(opening.as_str())?.1))?;
    let symbol = symbol.trim_start_matches(['`', ' ']).trim_end_matches(['\'', ' ']);

    compiler_made(symbol).then(|| fill_shown(&words.symbol, &[("symbol", &symbol)]))
  })
}

fn compiler_made(symbol: &str) -> bool {
  let words = &SUITE.left_state;

  words.symbol_holds.iter().any(|part| symbol.contains(part.as_str()))
    || words.symbol_opens.iter().any(|opening| symbol.starts_with(opening.as_str()))
}

// Cargo's lock of the profile directory, waited for as a build of it would be; none where it cannot be opened.
fn build_lock(profile: &Path) -> Option<File> {
  let path = profile.join(CARGO_BUILD_LOCK_NAME);
  let file = File::options().create(true).append(true).open(path).ok()?;

  file.lock().ok()?;
  Some(file)
}

fn throw_away(profile: &Path, say: &mut dyn FnMut(&str)) {
  let _ = std::fs::remove_file(profile.join(MARK_NAME));

  for name in THROWN_AWAY {
    let path = profile.join(name);

    if let Err(why) = std::fs::remove_dir_all(&path)
      && why.kind() != std::io::ErrorKind::NotFound
    {
      say_kept(&path, &why, say);

      return;
    }
  }

  mark(profile);
}

fn say_kept(path: &Path, why: &std::io::Error, say: &mut dyn FnMut(&str)) {
  let words = &SUITE.left_state;

  say(&fill_shown(
    &words.kept,
    &[("mark", &words.mark), ("path", &path.display()), ("why", why)],
  ));
}

fn mark(profile: &Path) {
  let path = profile.join(MARK_NAME);

  if !path.exists() {
    // Not written, it is asked again by the next build.
    let _ = File::create(path);
  }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
  std::fs::read_dir(dir)
    .map(|read| read.flatten().map(|entry| entry.path()).collect())
    .unwrap_or_default()
}

fn dirs_in(incremental: &Path) -> Vec<PathBuf> {
  entries(incremental).into_iter().filter(|path| path.is_dir()).collect()
}

fn crate_name(krate: &Path) -> String {
  let name = krate.file_name().unwrap_or_default().to_string_lossy().into_owned();

  name.rsplit_once('-').map_or(name.clone(), |(name, _)| name.to_owned())
}

fn modified(path: &Path) -> Option<SystemTime> {
  std::fs::metadata(path).and_then(|file| file.modified()).ok()
}

fn holds_in_place_state(krate: &Path) -> bool {
  dirs_in(krate)
    .iter()
    .flat_map(|session| entries(session))
    .any(|file| file.to_string_lossy().ends_with(IN_PLACE_SUFFIX))
}

// An earlier session stands beside later ones that wrote to the files it shares, so the latest alone says.
fn written_after_finishing(krate: &Path) -> bool {
  let latest = dirs_in(krate)
    .into_iter()
    .filter_map(|session| {
      let name = session.file_name()?.to_string_lossy().into_owned();
      let (time, _, rest) = session_name(&name)?;

      rest.is_some_and(|rest| rest != "working").then_some((time, session))
    })
    .max();
  let Some((_, session)) = latest else { return false };
  let Some(finished) = modified(&session.join(LAST_WRITTEN_NAME)) else { return false };

  entries(&session).iter().any(|file| modified(file).is_some_and(|at| at > finished))
}
