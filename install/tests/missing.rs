//! Absent settings files judged and written on an install already made (docs/install.md, 「A settings file that is
//! absent」).

use std::path::Path;

use bmo_testbed_install::Services;
use bmo_testbed_install::declaration::InstallDeclaration;
use bmo_testbed_install::missing::{Coming, Laid, Reach, Site, Verdict, judge, lay};
use bmo_testbed_install::release::{Release, settle};
use bmo_testbed_install::run::PORTS_FILE;

use crate::run::Stand;

const PEER: &str = r#"
install = 1

[[port]]
name = "peer.server"
number = 3200

[[token]]
name = "peer.service"
file = "env/peer.token"

[[settings]]
file = "env/peer.env"
text = """
PORT={{port.peer.server}}
BEARER={{token.peer.service}}
"""
"#;

const LIVE: &str = r#"
install = 1
"#;

const NEW: &str = r#"
install = 1

[[port]]
name = "one.server"
number = 4000

[[token]]
name = "one.service"
file = "env/one.token"

[[settings]]
file = "env/one.env"
mode = "640"
text = """
LISTEN={{port.one.server}}
BEARER={{token.one.service}}
PEER_PORT={{port.peer.server}}
PEER_BEARER={{token.peer.service?}}
"""
"#;

fn listening_on(port: u16) -> Stand {
  let mut stand = Stand::default();

  stand.taken_port = Some(port);
  stand
}

fn parsed(text: &str) -> InstallDeclaration {
  InstallDeclaration::parse(text).unwrap()
}

fn site<'a>(root: &Path, machine: &'a Stand) -> Site<'a> {
  Site {
    data_root: root.to_path_buf(),
    home: root.to_path_buf(),
    user: "tester".to_owned(),
    prefix: root.to_path_buf(),
    services: Services::default(),
    index: None,
    checkouts: root.join("checkouts.toml"),
    machine,
  }
}

fn put(root: &Path, file: &str, text: &str) {
  let path = root.join(file);

  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, text).unwrap();
}

fn held(root: &Path, file: &str) -> Option<String> {
  std::fs::read_to_string(root.join(file)).ok()
}

fn laid(root: &Path, machine: &Stand, new: &str, live: &str, other: &str, reach: Reach) -> Laid {
  let (new, live, other) = (parsed(new), parsed(live), parsed(other));
  let coming = [Coming {
    declared: &new,
    live: Some(&live),
  }];

  lay(&site(root, machine), &coming, &[&other], reach).unwrap()
}

fn verdicts(laid: &Laid) -> Vec<Verdict> {
  laid.judged.iter().map(|judged| judged.verdict.clone()).collect()
}

#[test]
fn a_newly_declared_file_is_written_with_the_values_that_stand_and_no_standing_file_changes() {
  let folder = tempfile::tempdir().unwrap();
  let root = folder.path();
  let standing = "PORT=13200\nBEARER=kept-by-hand\n# kept by hand";

  put(root, "env/peer.env", standing);

  // The new port's declared number is taken, though the repository is live.
  let machine = listening_on(4000);
  let new = parsed(NEW);
  let (live, peer) = (parsed(LIVE), parsed(PEER));
  let coming = [Coming {
    declared: &new,
    live: Some(&live),
  }];
  let judged = judge(&site(root, &machine), &coming, &[&peer], Reach::New).unwrap();

  assert_eq!(judged.files[0].verdict, Verdict::Fill);
  assert_eq!(judged.tokens, [root.join("env/one.token")]);
  assert_eq!(held(root, "env/one.env"), None);
  assert_eq!(held(root, "env/one.token"), None);
  assert_eq!(held(root, PORTS_FILE), None);

  let done = laid(root, &machine, NEW, LIVE, PEER, Reach::New);
  let token = held(root, "env/one.token").unwrap();

  assert_eq!(done.written, [root.join("env/one.env")]);
  assert_eq!(done.ports.get("one.server"), Some(&4001));
  assert_eq!(
    held(root, "env/one.env").unwrap(),
    format!("LISTEN=4001\nBEARER={}\nPEER_PORT=13200\nPEER_BEARER=kept-by-hand\n", token.trim_end())
  );
  assert_eq!(held(root, "env/peer.env").unwrap(), standing);
  assert_eq!(held(root, "env/peer.token"), None);
}

#[test]
fn a_value_that_cannot_be_found_is_named_and_nothing_is_written() {
  let folder = tempfile::tempdir().unwrap();
  let root = folder.path();
  let machine = Stand::default();
  let done = laid(root, &machine, NEW, LIVE, PEER, Reach::New);

  // The peer's token was declared before, so it is not made though its file is absent, and `?` does not empty it;
  // nothing listens on the peer's declared number.
  assert_eq!(
    verdicts(&done),
    [Verdict::Unknown(vec!["port.peer.server".to_owned(), "token.peer.service".to_owned()])]
  );
  assert_eq!(held(root, "env/one.env"), None);
  assert_eq!(held(root, "env/one.token"), None);
  assert_eq!(held(root, "env/peer.token"), None);
  assert_eq!(held(root, PORTS_FILE), None);

  put(root, "env/peer.token", "put-by-hand\n");

  let listening = listening_on(3200);

  assert_eq!(verdicts(&laid(root, &listening, NEW, LIVE, PEER, Reach::New)), [Verdict::Fill]);
  assert!(held(root, "env/one.env").unwrap().contains("PEER_PORT=3200\n"));
}

#[test]
fn files_that_differ_are_not_settled_by_a_default_and_the_words_hold_no_value() {
  let folder = tempfile::tempdir().unwrap();
  let root = folder.path();
  let live = r#"
install = 1

[[input]]
name = "one.address"
what = "The address."
file = "env/one.address"
default = "http://default"

[[settings]]
file = "env/a.env"
text = "A={{input.one.address}}\n"

[[settings]]
file = "env/b.env"
text = "B={{input.one.address}}\n"
"#;
  let new =
    format!("{live}\n[[settings]]\nfile = \"env/c.env\"\ntext = \"C={{{{input.one.address}}}}\\n\"\n");

  put(root, "env/a.env", "A=http://first-kept\n");
  put(root, "env/b.env", "B=http://second-kept\n");

  let done = laid(root, &Stand::default(), &new, live, LIVE, Reach::New);
  let said = done.judged[0].said().unwrap();

  assert_eq!(verdicts(&done), [Verdict::Unknown(vec!["input.one.address".to_owned()])]);
  assert!(said.contains("bmo install --set one.address"), "{said}");
  assert!(!said.contains("-kept") && !format!("{done:?}").contains("-kept"), "{said}");
}

#[test]
fn a_file_declared_before_is_left_by_a_deployment_and_written_by_an_upgrade() {
  let folder = tempfile::tempdir().unwrap();
  let root = folder.path();
  let machine = Stand::default();

  put(root, "env/peer.token", "kept-by-hand\n");
  put(root, PORTS_FILE, "{\"peer.server\": 13200}");

  let deployed = laid(root, &machine, PEER, PEER, LIVE, Reach::New);

  assert_eq!(verdicts(&deployed), [Verdict::Old(Vec::new())]);
  assert_eq!(held(root, "env/peer.env"), None);

  let upgraded = laid(root, &machine, PEER, PEER, LIVE, Reach::All);

  assert_eq!(verdicts(&upgraded), [Verdict::Fill]);
  assert_eq!(held(root, "env/peer.env").unwrap(), "PORT=13200\nBEARER=kept-by-hand\n");
}

#[test]
fn a_standing_file_is_read_as_the_live_release_wrote_it() {
  let folder = tempfile::tempdir().unwrap();
  let root = folder.path();
  let live = r#"
install = 1

[[port]]
name = "a.server"
number = 3000

[[port]]
name = "b.server"
number = 3100

[[value]]
name = "a.address"
value = "http://host:{{port.a.server}}"

[[settings]]
file = "env/a.env"
text = "URL={{value.a.address}}\n"
"#;
  let new = r#"
install = 1

[[port]]
name = "a.server"
number = 3000

[[port]]
name = "b.server"
number = 3100

[[value]]
name = "a.address"
value = "http://host:{{port.b.server}}"

[[settings]]
file = "env/a.env"
text = "OTHER={{port.b.server}}\nURL={{value.a.address}}\n"

[[settings]]
file = "env/b.env"
text = "A={{port.a.server}}\n"
"#;

  put(root, "env/a.env", "URL=http://host:13000\n");

  let done = laid(root, &Stand::default(), new, live, LIVE, Reach::New);

  assert_eq!(done.written, [root.join("env/b.env")]);
  assert_eq!(held(root, "env/b.env").unwrap(), "A=13000\n");
}

#[test]
fn a_file_waits_for_the_file_it_names_and_is_written_once_that_is() {
  let folder = tempfile::tempdir().unwrap();
  let root = folder.path();
  let new = r#"
install = 1

[[settings]]
file = "env/first.env"
text = "A={{file.env/second}}\n"

[[settings]]
file = "env/second"
text = "from-second\n"

[[settings]]
file = "env/third.env"
text = "C={{file.env/never}}\n"
"#;
  let done = laid(root, &Stand::default(), new, LIVE, LIVE, Reach::New);
  let never = root.join("env/never").display().to_string();

  assert_eq!(held(root, "env/first.env").unwrap(), "A=from-second\n");
  assert_eq!(verdicts(&done), [Verdict::Fill, Verdict::Fill, Verdict::Waiting(never.clone())]);
  assert!(done.judged[2].said().unwrap().contains(&never));
  assert_eq!(held(root, "env/third.env"), None);
}

#[test]
fn a_declaration_that_does_not_read_stops_nothing_of_the_repository_s_own_and_everything_of_another_s() {
  let folder = tempfile::tempdir().unwrap();
  let root = folder.path();
  let machine = Stand::default();
  let new = "install = 1\n\n[[settings]]\nfile = \"env/one.env\"\ntext = \"A={{data_root}}\\n\"\n";
  let settled = |live: Option<&str>, others: &[(String, Result<String, String>)]| {
    let release = Release {
      name: "one",
      declared: new,
      live,
      others,
    };

    settle(&site(root, &machine), &release, true).unwrap()
  };

  let own = settled(Some("not a declaration"), &[]);

  assert!(own.refused.is_empty() && !own.warnings.is_empty());

  let other = settled(Some(LIVE), &[("two".to_owned(), Ok("not a declaration".to_owned()))]);

  assert_eq!(other.refused.len(), 1);
  assert_eq!(held(root, "env/one.env"), None);
  // A file the live release declared already is only warned of, whatever another release's declaration does.
  let old = settled(Some(new), &[("two".to_owned(), Ok("not a declaration".to_owned()))]);

  assert!(old.refused.is_empty() && !old.warnings.is_empty());
  assert_eq!(settled(Some(LIVE), &[]).written, [root.join("env/one.env")]);
}
