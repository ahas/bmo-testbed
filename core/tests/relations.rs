//! The testbed's `relations.toml` and its own identity key: every relation line stands in the testbed's own
//! namespace under a subject of an allowed kind, the deploy declaration makes the testbed's key, and the key is
//! read where it stands and refused with the line that names it where it does not.

use std::path::Path;

use bmo_testbed_core::identity::{key_file, own_key};
use bmo_testbed_core::policy::verbs::VERBS;

const NAMESPACE: &str = "testbed";

fn root() -> &'static Path {
  Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn declared() -> toml::Table {
  let text = std::fs::read_to_string(root().join("relations.toml")).unwrap();

  text.parse().unwrap()
}

fn lawful_name(text: &str) -> bool {
  !text.is_empty()
    && text
      .chars()
      .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

// A subject is `service:<ns>`, `public:anyone`, `user:*`, `system:root` or an object of a namespace; an object stands
// in the declaring unit's own namespace.
#[test]
fn every_line_stands_in_the_testbed_s_namespace_under_a_subject_of_an_allowed_kind() {
  let lines = declared()
    .get("relation")
    .and_then(|lines| lines.as_array())
    .cloned()
    .unwrap_or_default();

  for line in &lines {
    let field = |name: &str| line.get(name).and_then(|value| value.as_str()).unwrap_or_default().to_owned();
    let (subject, object) = (field("subject"), field("object"));

    assert!(!field("why").is_empty(), "{line:?}");
    assert!(
      ["owner", "editor", "viewer", "member", "admin", "act_for"].contains(&field("relation").as_str()),
      "{line:?}"
    );

    let (namespace, rest) = object.split_once('/').unwrap_or_default();

    assert_eq!(namespace, NAMESPACE, "{line:?}");
    assert!(
      rest.split_once(':').is_some_and(|(kind, id)| lawful_name(kind) && !id.is_empty()),
      "{line:?}"
    );

    let allowed = ["public:anyone", "user:*", "system:root"].contains(&subject.as_str())
      || subject.strip_prefix("service:").is_some_and(lawful_name)
      || subject
        .split_once('/')
        .is_some_and(|(namespace, rest)| lawful_name(namespace) && rest.contains(':'));

    assert!(allowed, "{line:?}");
  }
}

// The deploy step that makes the testbed's key runs the release's own binary before the flip.
#[test]
fn the_deploy_declaration_makes_the_testbed_s_key_before_the_flip() {
  let text = std::fs::read_to_string(root().join("testbed.toml")).unwrap();
  let declaration: toml::Table = text.parse().unwrap();
  let steps = declaration["deploy"]["step"].as_array().unwrap();
  let step = steps
    .iter()
    .find(|step| step["id"].as_str() == Some("identity"))
    .expect("an identity step");

  assert_eq!(step["phase"].as_str(), Some("before-flip"));
  assert_eq!(step["command"].as_str(), Some("bin/bmo-testbed identity testbed"));
  assert_eq!(VERBS.identity.own_namespace, NAMESPACE);
}

#[test]
fn the_own_key_is_read_where_it_stands_and_refused_by_name_where_it_does_not() {
  let data = tempfile::tempdir().unwrap();
  let refused = own_key(data.path()).unwrap_err();

  assert!(
    refused.contains(&key_file(data.path(), NAMESPACE).to_string_lossy().into_owned()),
    "{refused}"
  );
  assert!(refused.contains("bmo-testbed identity testbed"), "{refused}");

  let file = key_file(data.path(), NAMESPACE);

  std::fs::create_dir_all(file.parent().unwrap()).unwrap();
  std::fs::write(&file, "key-a\n").unwrap();
  assert_eq!(own_key(data.path()).unwrap(), "key-a");
  std::fs::write(&file, "\n").unwrap();
  assert!(own_key(data.path()).is_err(), "an empty key is none");
}
