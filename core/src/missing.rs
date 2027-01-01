//! A command that was not there, said on one line naming the machine it is missing on (docs/testbed.md, 「The
//! result」): made where the command was run, and read back out of its output by that line's opening.

use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};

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

fn opening(template: &'static str) -> &'static str {
  template.split("{machine}").next().unwrap_or_default()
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

  Some(if said.starts_with(opening(&LANES.run.missing)) {
    said.to_owned()
  } else {
    line(machine, said)
  })
}

/// The line for a program that could not be started in `cwd` because it is not there.
pub fn unstarted_line(program: &str, why: &std::io::Error, cwd: &Path, machine: &str) -> Option<String> {
  (why.kind() == ErrorKind::NotFound && cwd.is_dir()).then(|| line(machine, &format!("{program}: {why}")))
}

/// Every such line of a log, each once.
pub fn missing_lines(log: &str) -> Vec<String> {
  lines_opening(log, opening(&LANES.run.missing))
}

/// The line for a check whose input was not handed to this machine, which says nothing of the code.
pub fn not_read_line(why: &str, machine: &str) -> String {
  fill_marks(&LANES.run.not_read, &[("machine", machine), ("why", why)])
}

/// Every such line of a log, each once.
pub fn not_read_lines(log: &str) -> Vec<String> {
  lines_opening(log, opening(&LANES.run.not_read))
}

fn lines_opening(log: &str, opening: &str) -> Vec<String> {
  let mut seen: Vec<String> = Vec::new();

  for line in log.lines().filter(|line| line.starts_with(opening)) {
    if !seen.iter().any(|one| one == line) {
      seen.push(line.to_owned());
    }
  }

  seen
}

/// Every program `output` says a shell or a runtime could not find, each once: a bare name, none that is a path.
pub fn unfound_programs(output: &str) -> Vec<String> {
  let mut seen: Vec<String> = Vec::new();

  for name in output.lines().filter_map(|line| unfound_program(line.trim_end())) {
    let bare =
      !name.is_empty() && !name.contains(|one: char| one.is_whitespace() || "/\\'\"".contains(one));

    if bare && !seen.iter().any(|one| one == name) {
      seen.push(name.to_owned());
    }
  }

  seen
}

// The name in one line of dash, bash, zsh and Bun's shell, Python, Bun or Node saying it found no program.
fn unfound_program(line: &str) -> Option<&str> {
  let quoted = |mark: &str, quote: char| {
    let (_, said) = line.split_once(mark)?;

    said.strip_prefix(quote)?.strip_suffix(quote)
  };

  if let Some(name) = quoted("FileNotFoundError: [Errno 2] No such file or directory: ", '\'')
    .or_else(|| quoted("Executable not found in $PATH: ", '"'))
  {
    return Some(name);
  }

  if let Some((_, name)) = line.split_once(": command not found: ") {
    return Some(name);
  }

  if let Some(said) = line.strip_suffix(": command not found") {
    return said.rsplit_once(": ").map(|(_, name)| name);
  }

  // Dash names the line the command stood on, which tells its words from any other thing not found.
  if let Some(said) = line.strip_suffix(": not found") {
    let (before, name) = said.rsplit_once(": ")?;
    let (_, number) = before.rsplit_once(": ")?;

    return number.parse::<u32>().is_ok().then_some(name);
  }

  let (before, _) = line.split_once(" ENOENT")?;
  let (before, name) = before.rsplit_once(' ')?;

  (before.ends_with("spawn") || before.ends_with("spawnSync")).then_some(name)
}

/// Every shared library `output` says the dynamic loader could not open by name, each once: none that is a path.
pub fn unfound_libraries(output: &str) -> Vec<String> {
  let mut seen: Vec<String> = Vec::new();

  for name in output.lines().filter_map(unfound_library) {
    if !name.is_empty() && !name.contains('/') && !seen.iter().any(|one| one == name) {
      seen.push(name.to_owned());
    }
  }

  seen
}

// The name in one line carrying glibc's words for a library it did not find. Bun puts the current folder before
// the name there, so its own words are read first.
fn unfound_library(line: &str) -> Option<&str> {
  let (before, _) = line.split_once(": cannot open shared object file: No such file or directory")?;

  if let Some((_, said)) = before.split_once("Failed to open library \"") {
    return said.split_once('"').map(|(name, _)| name);
  }

  before.rsplit(|one: char| one.is_whitespace() || "\"'`([{=".contains(one)).next()
}

/// Playwright's own words for a browser it could not start, from the first line of `output` carrying them,
/// without the frame it draws around a message.
pub fn unstarted_browser(output: &str) -> Option<String> {
  const SAID: [&str; 2] =
    ["Executable doesn't exist at ", "Host system is missing dependencies to run browsers"];

  output.lines().find_map(|line| {
    let at = SAID.iter().find_map(|words| line.find(words))?;

    Some(line[at..].trim_end_matches(|one: char| one.is_whitespace() || one == '║').to_owned())
  })
}

/// A line of a command's output saying a connection was refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedLine {
  pub line: String,
  /// The port, where the line names one on this machine's loopback.
  pub port: Option<u16>,
}

/// Every line of `output` saying a connection was refused, each once.
pub fn refused_connections(output: &str) -> Vec<RefusedLine> {
  let mut seen: Vec<RefusedLine> = Vec::new();

  for line in output.lines().map(str::trim) {
    let refused = ["Connection refused", "ConnectionRefused", "ECONNREFUSED"]
      .iter()
      .any(|words| line.contains(words));

    if refused && !seen.iter().any(|one| one.line == line) {
      seen.push(RefusedLine {
        line: line.to_owned(),
        port: loopback_port(line),
      });
    }
  }

  seen
}

fn loopback_port(line: &str) -> Option<u16> {
  ["127.0.0.1:", "localhost:", "[::1]:"].iter().find_map(|host| {
    let (_, after) = line.split_once(host)?;

    after.split(|one: char| !one.is_ascii_digit()).next()?.parse().ok()
  })
}

/// A line added on a line of its own at the end of `text`.
pub fn push_line(text: &mut String, line: &str) {
  if !text.is_empty() && !text.ends_with('\n') {
    text.push('\n');
  }

  text.push_str(line);
  text.push('\n');
}
