//! The `identity` verb (docs/boundary.md, 「`identity`」): a key made once in the platform's token form, readable by
//! its owner alone, and left as it is where it stands.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use crate::stand::{checkout, ran, testbed};

// The folder the test stands in, kept until the test ends, the checkout the verb runs in and the data root.
fn scene() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
  let held = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(held.path()).unwrap();
  let repo = dir.join("repo");
  let data = dir.join("data");

  checkout(&repo, "testbed = 0\n");

  (held, repo, data)
}

fn key(data: &Path, namespace: &str) -> std::path::PathBuf {
  data.join("env/identity").join(format!("{namespace}.token"))
}

// "makes the key ... `sk-bmo-` and its bytes in lowercase hexadecimal, readable by its owner alone"
#[test]
fn a_key_is_made_in_the_token_form_for_its_owner_alone() {
  let (_held, repo, data) = scene();
  let made = ran(&mut testbed(&repo, &data, &["identity", "agent-a"]));

  assert_eq!(made.code, 0, "{}", made.err);
  assert!(made.out.starts_with("identity agent-a made at "), "{}", made.out);

  let file = key(&data, "agent-a");
  let text = std::fs::read_to_string(&file).unwrap();
  let digits = text.trim_end().strip_prefix("sk-bmo-").expect("the platform's prefix");

  assert!(text.ends_with('\n'));
  assert_eq!(digits.len(), 64, "{text}");
  assert!(
    digits.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
    "{text}"
  );
  assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
}

// "a key already standing there is left as it is"
#[test]
fn a_key_that_stands_is_not_rewritten() {
  let (_held, repo, data) = scene();
  let file = key(&data, "agent-a");

  std::fs::create_dir_all(file.parent().unwrap()).unwrap();
  std::fs::write(&file, "kept-as-it-was\n").unwrap();
  std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();

  let again = ran(&mut testbed(&repo, &data, &["identity", "agent-a"]));

  assert_eq!(again.code, 0, "{}", again.err);
  assert!(again.out.starts_with("identity agent-a stands at "), "{}", again.out);
  assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept-as-it-was\n");
  assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o640);
}

// "--json: made, true where this run made the key, and the path"; each namespace has a key of its own
#[test]
fn the_json_answer_says_whether_this_run_made_the_key() {
  let (_held, repo, data) = scene();
  let first = ran(&mut testbed(&repo, &data, &["identity", "agent-a", "--json"]));
  let second = ran(&mut testbed(&repo, &data, &["identity", "agent-a", "--json"]));
  let other = ran(&mut testbed(&repo, &data, &["identity", "agent-b", "--json"]));
  let read = |said: &crate::stand::Ran| serde_json::from_str::<serde_json::Value>(said.out.trim()).unwrap();

  assert_eq!(read(&first)["made"], true);
  assert_eq!(read(&first)["path"], key(&data, "agent-a").display().to_string());
  assert_eq!(read(&second)["made"], false);
  assert_eq!(read(&other)["made"], true);
  assert_ne!(
    std::fs::read_to_string(key(&data, "agent-a")).unwrap(),
    std::fs::read_to_string(key(&data, "agent-b")).unwrap()
  );
}

// "a namespace is lowercase letters, digits and hyphens, starting with a letter": a word that could name a file
// outside the folder is refused as words that do not read, and nothing is made
#[test]
fn a_namespace_that_could_leave_the_folder_is_refused() {
  let (_held, repo, data) = scene();

  for word in ["../agent-a", "Agent", "a/b", "1agent", "-agent", "agent.token", ""] {
    let refused = ran(&mut testbed(&repo, &data, &["identity", word]));

    assert_eq!(refused.code, 2, "{word}: {}", refused.err);
  }

  assert!(!data.join("env").exists());
}
