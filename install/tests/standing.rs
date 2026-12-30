//! Values read back from standing settings files (docs/install.md, 「A settings file that is absent」).

use std::collections::BTreeMap;
use std::path::PathBuf;

use bmo_testbed_install::standing::recover;

const TEMPLATE: &str = r#"
[server]
listen = "127.0.0.1:{{port.one.server}}"
bearer = "{{token.one.service}}"

[peer]
bearer = "{{token.peer.service}}"
url = "{{value.peer.address}}/api"
"#;

fn standing(files: &[(&str, &str, &str)]) -> (tempfile::TempDir, Vec<(PathBuf, String)>) {
  let folder = tempfile::tempdir().unwrap();
  let files = files
    .iter()
    .map(|(name, template, held)| {
      let path = folder.path().join(name);

      std::fs::write(&path, held).unwrap();
      (path, (*template).to_owned())
    })
    .collect();

  (folder, files)
}

fn read(files: &[(PathBuf, String)]) -> BTreeMap<String, Option<String>> {
  let files: Vec<(PathBuf, &str)> =
    files.iter().map(|(path, template)| (path.clone(), template.as_str())).collect();
  let values = BTreeMap::from([("value.peer.address", "http://127.0.0.1:{{port.peer.server}}")]);

  recover(&files, &values)
}

#[test]
fn values_are_read_back_under_their_own_table_and_key() {
  let (_folder, files) = standing(&[
    (
      "one.toml",
      TEMPLATE,
      "[server]\nlisten=\"127.0.0.1:4100\"\nbearer = \"first\"\n\n[peer]\nbearer = \"second\"\nurl = \"http://127.0.0.1:4200/api\"\n",
    ),
    ("whole.token", "{{token.whole.service}}\n", "third\n"),
  ]);
  let found = read(&files);
  let held = |name: &str| found.get(name).cloned().flatten();

  assert_eq!(held("port.one.server").as_deref(), Some("4100"));
  assert_eq!(held("token.one.service").as_deref(), Some("first"));
  assert_eq!(held("token.peer.service").as_deref(), Some("second"));
  assert_eq!(held("port.peer.server").as_deref(), Some("4200"));
  assert_eq!(held("token.whole.service").as_deref(), Some("third"));
}

#[test]
fn files_that_differ_give_no_value_and_a_line_that_does_not_fit_gives_none() {
  let (_folder, files) = standing(&[
    ("a.env", "KEY={{token.one.service}}\n", "KEY=first\n"),
    ("b.env", "KEY={{token.one.service}}\n", "KEY=other\n"),
    ("c.env", "PORT={{port.one.server}}\n", "PORT=none\n"),
    ("d.env", "QUOTED={{token.two.service}}\n", "QUOTED=\"wrapped\"\n"),
  ]);
  let found = read(&files);

  assert_eq!(found.get("token.one.service"), Some(&None));
  assert_eq!(found.get("port.one.server"), None);
  assert_eq!(found.get("token.two.service"), None);
}
