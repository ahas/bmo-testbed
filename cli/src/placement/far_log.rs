//! What the far side of a placed run prints: the lines held back, the logs they name and their copies here.

use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use bmo_testbed_core::left_state::names_left_state;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::slow_library::names_slow_library;
use bmo_testbed_core::turn::NOT_RUN_EXIT_CODE;

// The failing logs a far run's output named as kept there, gathered as its lines pass, each once; the last
// line its standard output gave that was not blank, which a verb asked `--json` answers on; the lines naming the
// run's own log there, held back until the log is brought here and the line can name the copy; and the lines
// naming a library the build there was slow to compile or left build state it threw away.
#[derive(Debug, Default)]
pub(super) struct KeptThere {
  pub(super) reached: AtomicBool,
  paths: Mutex<Vec<String>>,
  last: Mutex<Option<String>>,
  held: Mutex<Vec<HeldLine>>,
  notices: Mutex<Vec<String>>,
}

// A line of the far run's output naming its log there: the stream it came on, the line, and the file there.
#[derive(Debug, Clone)]
pub(super) struct HeldLine {
  pub(super) out: bool,
  line: String,
  pub(super) far: String,
}

impl HeldLine {
  // The line naming the copy here where the log was brought, and the file there, said as standing on that
  // machine, where it was not; a `--json` command run names no log for one not brought, as for any run placed
  // elsewhere.
  pub(super) fn rewritten(&self, here: Option<&Path>, machine: &str) -> String {
    if let Ok(serde_json::Value::Object(mut run)) = serde_json::from_str(self.line.trim()) {
      let path = here.map_or_else(String::new, |here| here.display().to_string());

      run.insert("logPath".to_owned(), serde_json::Value::String(path));
      return serde_json::Value::Object(run).to_string();
    }

    let named = here.map_or_else(
      || fill_marks(&LANES.placed.run_log_there, &[("far", &self.far), ("machine", machine)]),
      |here| here.display().to_string(),
    );
    let line = self.line.trim_end();

    match line.rfind(&self.far) {
      Some(at) => format!("{}{named}{}", &line[..at], &line[at + self.far.len()..]),
      None => line.to_owned(),
    }
  }
}

impl KeptThere {
  // Notes the file a line names where it is a change check's `failing log kept:` line, and the line itself
  // where it names a slow library or thrown-away build state.
  pub(super) fn hear(&self, line: &[u8]) {
    let line = String::from_utf8_lossy(line);

    if names_slow_library(&line) || names_left_state(&line) {
      let mut notices = self.notices.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

      notices.push(line.trim_end().to_owned());
    }

    let Some(path) = kept_named(&line) else { return };
    let mut paths = self.paths.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

    if !paths.contains(&path) {
      paths.push(path);
    }
  }

  // Holds back a line naming the run's own log there, `out` where it came on standard output; whether it was.
  pub(super) fn hold(&self, line: &[u8], out: bool) -> bool {
    let line = String::from_utf8_lossy(line).into_owned();
    let Some(far) = run_log_named(&line) else { return false };

    self
      .held
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .push(HeldLine { out, line, far });
    true
  }

  // The lines held back, in the order they came.
  pub(super) fn held(&self) -> Vec<HeldLine> {
    self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
  }

  // Notes a line of standard output as the last one, where it is not blank.
  pub(super) fn last_said(&self, line: &[u8]) {
    let line = String::from_utf8_lossy(line).trim().to_owned();

    if !line.is_empty() {
      *self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(line);
    }
  }

  // The files noted, in the order their lines came.
  pub(super) fn paths(&self) -> Vec<String> {
    self.paths.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
  }

  // The lines naming a slow library or thrown-away build state, in the order they came.
  pub(super) fn notices(&self) -> Vec<String> {
    self.notices.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
  }

  // The last line of standard output noted.
  pub(super) fn last(&self) -> Option<String> {
    self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
  }
}

// The file a line of a change check's output names where it is its `failing log kept:` line, whatever
// repository name opens it; none for any other line.
fn kept_named(line: &str) -> Option<String> {
  let (before, after) = SUITE.check.kept.split_once("{path}")?;
  let line = line.trim_end();
  let at = line.find(before)?;
  let path = line[at + before.len()..].strip_suffix(after)?;

  (!path.is_empty()).then(|| path.to_owned())
}

// The run's own log a line of a far run's output names: a run's result line, a change check's `log:` line, or
// the `logPath` of a `--json` command run; none for any other line, or one naming no absolute path.
fn run_log_named(line: &str) -> Option<String> {
  let trimmed = line.trim();

  if trimmed.starts_with('{') {
    let run: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let path = run.get("logPath")?.as_str()?;

    return path.starts_with('/').then(|| path.to_owned());
  }

  named_after(&LANES.run.line, "{log}", trimmed)
    .or_else(|| named_after(&SUITE.check.log, "{path}", trimmed))
}

// The absolute path a line gives where the policy's `template` puts `mark`, read after the words that stand
// right before the mark in it; none where the line holds no such path.
fn named_after(template: &str, mark: &str, line: &str) -> Option<String> {
  let (before, after) = template.split_once(mark)?;
  let before = before.rsplit('}').next().unwrap_or(before);
  let at = line.rfind(before)?;
  let path = line[at + before.len()..].strip_suffix(after)?;

  path.starts_with('/').then(|| path.to_owned())
}

// The `ssh` copying a log of the placed machine into this one's copy while the run there goes. Dropped, it is
// ended at once.
pub(super) struct Copying {
  pub(super) child: Child,
  pub(super) copy: PathBuf,
}

impl Copying {
  // The run there ended over a standing connection: its input closed, the follower ends by itself, taking the
  // `tail` there with it.
  pub(super) fn ended(mut self) {
    drop(self.child.stdin.take());
    let _ = self.child.wait();
  }
}

impl Drop for Copying {
  fn drop(&mut self) {
    drop(self.child.stdin.take());
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

// A run the placed machine dropped: the line saying so, and the code of a run not run.
pub(super) fn dropped(machine: &str, said: &str) -> u8 {
  println!("{}", fill_marks(&LANES.run.dropped, &[("machine", machine), ("said", said)]));
  NOT_RUN_EXIT_CODE
}
