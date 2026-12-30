//! What the suite crate's tests share: files and repositories stood in a scratch folder.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a wait on a condition goes before its test fails, saying what it waited for.
pub const PATIENCE: Duration = Duration::from_secs(240);

/// Waits for `condition`, failing on what it waited for once `PATIENCE` has passed.
pub fn until(what: &str, mut condition: impl FnMut() -> bool) {
  let began = Instant::now();

  while !condition() {
    assert!(began.elapsed() < PATIENCE, "waited in vain for {what}");
    std::thread::sleep(Duration::from_millis(5));
  }
}

/// Runs `attempt` with a limit until it answers true. It answers false where its own record shows the machine
/// broke the `premise` it rests on, and is then handed twice the limit.
pub fn retried(first: Duration, premise: &str, mut attempt: impl FnMut(Duration) -> bool) {
  let mut limit = first;

  while !attempt(limit) {
    limit *= 2;
    assert!(limit <= PATIENCE, "never held: {premise}");
  }
}

pub fn nanos() -> u128 {
  SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
}

/// The longest a command can have gone without a beat between `began` and `ended`: each beat is stamped into
/// `stamps` before it is made, so the silence before it ends lies within two stamps' span.
pub fn longest_silence(began: u128, stamps: &Path, ended: u128) -> Duration {
  let mut moments = vec![began];

  moments.extend(
    std::fs::read_to_string(stamps)
      .unwrap_or_default()
      .lines()
      .filter_map(|line| line.parse::<u128>().ok()),
  );
  moments.push(ended);

  let longest = moments.windows(3).map(|span| span[2] - span[0]).max().unwrap_or(ended - began);

  Duration::from_nanos(u64::try_from(longest).unwrap())
}

/// A file written at its path under `root`, its folders made.
pub fn write(root: &Path, file: &str, text: &str) {
  let path = root.join(file);

  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, text).unwrap();
}

/// A git command in a folder, under no settings but the test's, which must succeed; what it printed.
pub fn git(at: &Path, args: &[&str]) -> String {
  let done = Command::new("git")
    .args(args)
    .current_dir(at)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_SYSTEM", "/dev/null")
    .env("GIT_AUTHOR_NAME", "tester")
    .env("GIT_AUTHOR_EMAIL", "tester@example.com")
    .env("GIT_COMMITTER_NAME", "tester")
    .env("GIT_COMMITTER_EMAIL", "tester@example.com")
    .stdin(Stdio::null())
    .output()
    .unwrap();

  assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
  String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

/// This moment in epoch milliseconds.
pub fn now() -> i64 {
  SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

/// Words as owned strings.
pub fn words(given: &[&str]) -> Vec<String> {
  given.iter().map(|word| (*word).to_owned()).collect()
}
