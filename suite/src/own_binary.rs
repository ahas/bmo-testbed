//! The running `bmo-testbed` as what the code starts: a verb the code names as a process of its own is a verb
//! of the binary running that code, so the code naming a verb is always a binary that answers it
//! (docs/boundary.md, 「The binary」).

use std::path::PathBuf;

// The binary's name, as a person reads a line it starts.
pub(crate) const BINARY: &str = "bmo-testbed";

// The process's own link to the binary it runs.
const PROCESS_LINK: &str = "/proc/self/exe";

/// The running `bmo-testbed`: its path, or the process's own link to it where that path cannot be told or no
/// longer stands, as for a binary a deployment replaced while it ran. Never another binary of the same name.
pub fn running_testbed() -> PathBuf {
  std::env::current_exe()
    .ok()
    .filter(|path| path.exists())
    .unwrap_or_else(|| PathBuf::from(PROCESS_LINK))
}

/// A line as a person reads it, the running `bmo-testbed` written by its name rather than its path.
pub fn shown(line: &[String]) -> String {
  let running = running_testbed().to_string_lossy().into_owned();

  line
    .iter()
    .enumerate()
    .map(|(at, word)| if at == 0 && *word == running { BINARY } else { word.as_str() })
    .collect::<Vec<_>>()
    .join(" ")
}

/// The words running `words` as a verb of the running `bmo-testbed`.
pub fn testbed_line(words: &[impl AsRef<str>]) -> Vec<String> {
  std::iter::once(running_testbed().to_string_lossy().into_owned())
    .chain(words.iter().map(|word| word.as_ref().to_owned()))
    .collect()
}
