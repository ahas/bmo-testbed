//! What a deployment from an artifact still owes, kept under the deploy root (docs/artifacts.md, 「What a
//! deployment still owes」): written before the flip, dropped once the release passed its health and every step
//! after it.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The file's name under the deploy root.
pub const OWED_FILE: &str = "deploy-owed.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owed {
  /// The release it speaks of.
  pub commit: String,
  /// Whether that release passed its health.
  pub healthy: bool,
  /// The ids of the steps after the health that have not succeeded, in the order they are declared.
  pub steps: Vec<String>,
}

impl Owed {
  /// What the root owes of the release at `commit`; none where that release is whole. A file that stands and
  /// does not read says nothing is proven.
  pub fn standing(root: &Path, commit: &str) -> Option<Self> {
    let text = match std::fs::read_to_string(root.join(OWED_FILE)) {
      Ok(text) => text,
      Err(why) if why.kind() == std::io::ErrorKind::NotFound => return None,
      Err(_) => String::new(),
    };

    match serde_json::from_str::<Self>(&text) {
      Ok(owed) => (owed.commit == commit).then_some(owed),
      Err(_) => Some(Self {
        commit: commit.to_owned(),
        healthy: false,
        steps: Vec::new(),
      }),
    }
  }

  /// The file written whole, or taken away where nothing is owed.
  pub fn keep(&self, root: &Path) -> std::io::Result<()> {
    let path = root.join(OWED_FILE);

    if self.healthy && self.steps.is_empty() {
      return match std::fs::remove_file(path) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(why),
        _ => Ok(()),
      };
    }

    let beside = root.join(format!(".{OWED_FILE}.next"));

    std::fs::write(&beside, serde_json::to_string(self).unwrap_or_default())?;
    std::fs::rename(beside, path)
  }
}
