//! A command that was not there, said on one line naming the machine it is missing on (docs/testbed.md, 「The
//! result」): made where the command was run, and read back out of its output by that line's opening.

use std::io::ErrorKind;
use std::path::Path;

use crate::policy::fill_marks;
use crate::policy::lanes::LANES;

/// The variable naming the machine a run was placed on, by the name the placing machine knows it by.
pub const MACHINE_VARIABLE: &str = "BMO_TESTBED_MACHINE";

// The exit code a shell ends on where it found no command.
const NO_COMMAND_CODE: i32 = 127;

/// The name this machine says a command is missing on.
pub fn machine_name() -> String {
  std::env::var(MACHINE_VARIABLE).ok().filter(|name| !name.is_empty()).unwrap_or_else(|| {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
      .unwrap_or_default()
      .trim()
      .to_owned()
  })
}

fn opening() -> &'static str {
  LANES.run.missing.split("{machine}").next().unwrap_or_default()
}

fn line(machine: &str, said: &str) -> String {
  fill_marks(&LANES.run.missing, &[("machine", machine), ("said", said)])
}

/// The line for a command that ended with `code` having written `output`: the shell's last line saying it
/// found no command, or none where it says no such thing. A line already made by a run under it stands as is.
pub fn missing_line(code: Option<i32>, output: &str, machine: &str) -> Option<String> {
  if code != Some(NO_COMMAND_CODE) {
    return None;
  }

  let said = output
    .lines()
    .map(str::trim)
    .rfind(|said| said.contains("command not found") || said.ends_with(": not found"))?;

  Some(if said.starts_with(opening()) { said.to_owned() } else { line(machine, said) })
}

/// The line for a program that could not be started in `cwd` because it is not there.
pub fn unstarted_line(program: &str, why: &std::io::Error, cwd: &Path, machine: &str) -> Option<String> {
  (why.kind() == ErrorKind::NotFound && cwd.is_dir()).then(|| line(machine, &format!("{program}: {why}")))
}

/// Every such line of a log, each once.
pub fn missing_lines(log: &str) -> Vec<String> {
  let mut seen: Vec<String> = Vec::new();

  for line in log.lines().filter(|line| line.starts_with(opening())) {
    if !seen.iter().any(|one| one == line) {
      seen.push(line.to_owned());
    }
  }

  seen
}

/// A line added on a line of its own at the end of `text`.
pub fn push_line(text: &mut String, line: &str) {
  if !text.is_empty() && !text.ends_with('\n') {
    text.push('\n');
  }

  text.push_str(line);
  text.push('\n');
}
