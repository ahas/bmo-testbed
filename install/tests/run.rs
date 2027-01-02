//! The install's run (docs/install.md, 「The order of a run」), against a machine of the test's own: an index with a
//! presets file, two repositories already checked out, each with its install declaration and its testbed
//! declaration, and a data root of its own.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bmo_testbed_install::run::PORTS_FILE;
use bmo_testbed_install::run::{ARTIFACT_MARK, Outcome, STATE_FILE};
use bmo_testbed_install::{Ask, Install, Line, Machine, Mode, Ran, Services, Status};

#[derive(Default)]
pub(crate) struct Stand {
  missing: BTreeSet<String>,
  databases: RefCell<BTreeSet<String>>,
  deployed: RefCell<Vec<String>>,
  ran: RefCell<Vec<String>>,
  checked_out: RefCell<Vec<String>>,
  pub(crate) taken_port: Option<u16>,
  /// The remote's main head, the first one where none is set.
  origin_main: RefCell<String>,
  /// Each checkout's own commit, where it moved from the first one.
  heads: RefCell<BTreeMap<PathBuf, String>>,
  /// The checkouts standing on a commit alone, off any branch.
  detached: RefCell<BTreeSet<PathBuf>>,
  /// The checkouts holding changes not committed.
  dirty: BTreeSet<PathBuf>,
  /// The tags every checkout holds, each standing for `c-<tag>`.
  tags: Vec<String>,
  /// Every deployment asked: the checkout's folder and the commit.
  deployments: RefCell<Vec<(String, String)>>,
  /// Every artifact put live, by its archive.
  artifact_deploys: RefCell<Vec<String>>,
  /// Where each archive was unpacked, and the commit it holds, as the test lays them.
  unpacked_at: RefCell<BTreeMap<PathBuf, PathBuf>>,
  /// What the machine says its CPU holds, as it names them; none where it says nothing.
  cpu: Vec<String>,
  /// Whether a deployment lays its tree and ends well without writing the record, as one that failed does.
  failed_deploy: bool,
  /// A repository whose release comes up only once the other's is live at the same commit, by folder.
  waits: BTreeMap<String, String>,
  /// The repositories whose release never comes up.
  broken: BTreeSet<String>,
  /// A repository whose release comes up only once a file stands, by folder.
  needs: BTreeMap<String, PathBuf>,
  /// A repository whose release comes up owing a step, until the other is live, by folder.
  owes: BTreeMap<String, String>,
  /// Every deployment tried, by folder.
  tries: RefCell<Vec<String>>,
}

const FIRST: &str = "0123456789abcdef";

// Whether the repository beside the checkout is live at the commit.
fn other_live(checkout: &Path, other: &str, commit: &str) -> bool {
  std::fs::read_to_string(checkout.with_file_name(other).join("deploy-root/deployed.json"))
    .is_ok_and(|record| record.contains(commit))
}

fn folder(checkout: &Path) -> String {
  checkout.file_name().unwrap().to_string_lossy().into_owned()
}

impl Stand {
  // What the release at the checkout still owes, laid as a deployment from an artifact lays it.
  fn owing(&self, checkout: &Path, commit: &str) {
    let path = checkout.join("deploy-root/deploy-owed.json");
    let paid = self.owes.get(&folder(checkout)).is_none_or(|other| other_live(checkout, other, ""));

    if paid {
      let _ = std::fs::remove_file(path);
    } else {
      let owed = serde_json::json!({ "commit": commit, "healthy": true, "steps": ["tell"] });

      std::fs::write(path, owed.to_string()).unwrap();
    }
  }

  fn origin(&self) -> String {
    let set = self.origin_main.borrow().clone();

    if set.is_empty() { FIRST.to_owned() } else { set }
  }
}

impl Machine for Stand {
  fn has_program(&self, program: &str, _env: &[(String, String)]) -> bool {
    !self.missing.contains(program)
  }

  fn shell(&self, command: &str, dir: &Path, env: &[(String, String)]) -> Ran {
    self.ran.borrow_mut().push(command.to_owned());

    let output = std::process::Command::new("sh")
      .arg("-c")
      .arg(command)
      .current_dir(dir)
      .envs(env.iter().map(|(name, value)| (name, value)))
      .output()
      .unwrap();

    Ran {
      code: output.status.code().unwrap_or(-1),
      said: String::from_utf8_lossy(&output.stdout).into_owned(),
    }
  }

  fn clone_repository(&self, _url: &str, into: &Path) -> Ran {
    std::fs::create_dir_all(into.join(".git")).unwrap();
    Ran {
      code: 0,
      said: String::new(),
    }
  }

  fn fetch(&self, _checkout: &Path) -> Ran {
    Ran {
      code: 0,
      said: String::new(),
    }
  }

  fn check_out(&self, checkout: &Path, rev: &str) -> Ran {
    self.checked_out.borrow_mut().push(rev.to_owned());

    if rev == "main" {
      self.detached.borrow_mut().remove(checkout);
    } else if rev.starts_with("c-") {
      self.heads.borrow_mut().insert(checkout.to_path_buf(), rev.to_owned());
      self.detached.borrow_mut().insert(checkout.to_path_buf());
    }

    Ran {
      code: 0,
      said: String::new(),
    }
  }

  fn main_head(&self, _checkout: &Path, _main: &str) -> Option<String> {
    Some(self.origin())
  }

  fn commit_of(&self, checkout: &Path, rev: &str) -> Option<String> {
    if rev == "HEAD" {
      return Some(self.heads.borrow().get(checkout).cloned().unwrap_or_else(|| FIRST.to_owned()));
    }

    self.tags.iter().any(|tag| tag == rev).then(|| format!("c-{rev}"))
  }

  fn has_changes(&self, checkout: &Path) -> bool {
    self.dirty.contains(checkout)
  }

  fn branch(&self, checkout: &Path) -> Option<String> {
    (!self.detached.borrow().contains(checkout)).then(|| "main".to_owned())
  }

  fn tags(&self, _checkout: &Path) -> Vec<String> {
    self.tags.clone()
  }

  fn channel_file(&self, channel: &str, file: &str) -> Result<Vec<u8>, String> {
    std::fs::read(Path::new(channel).join(file)).map_err(|why| why.to_string())
  }

  fn unpack(&self, archive: &Path, into: &Path) -> Ran {
    // The test's archive is a JSON map of file names to their text, standing in for a packed release.
    let files: BTreeMap<String, String> = serde_json::from_slice(&std::fs::read(archive).unwrap()).unwrap();

    std::fs::create_dir_all(into).unwrap();

    for (name, text) in files {
      std::fs::write(into.join(name), text).unwrap();
    }

    self.unpacked_at.borrow_mut().insert(archive.to_path_buf(), into.to_path_buf());

    Ran {
      code: 0,
      said: String::new(),
    }
  }

  fn deploy_owed(&self, archive: &Path) -> Ran {
    let checkout = self.unpacked_at.borrow().get(archive).cloned().unwrap();
    let record = std::fs::read_to_string(checkout.join("deploy-root/deployed.json")).unwrap();
    let record: serde_json::Value = serde_json::from_str(&record).unwrap();

    self.owing(&checkout, record["commit"].as_str().unwrap());

    let code = i32::from(checkout.join("deploy-root/deploy-owed.json").exists());

    Ran {
      code,
      said: "tell is not there yet".to_owned(),
    }
  }

  fn deploy_artifact(&self, archive: &Path, message: &str) -> Ran {
    self.artifact_deploys.borrow_mut().push(archive.display().to_string());

    let checkout = self.unpacked_at.borrow().get(archive).cloned().unwrap();
    let mark: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(checkout.join(ARTIFACT_MARK)).unwrap()).unwrap();
    let commit = mark["commit"].as_str().unwrap().to_owned();

    self.deploy(&checkout, &commit, message).0
  }

  fn fast_forward(&self, checkout: &Path, _main: &str) -> Ran {
    self.heads.borrow_mut().insert(checkout.to_path_buf(), self.origin());
    Ran {
      code: 0,
      said: String::new(),
    }
  }

  fn database_exists(&self, name: &str) -> Result<bool, String> {
    Ok(self.databases.borrow().contains(name))
  }

  fn create_database(&self, name: &str) -> Ran {
    self.databases.borrow_mut().insert(name.to_owned());
    Ran {
      code: 0,
      said: String::new(),
    }
  }

  fn port_free(&self, port: u16) -> bool {
    self.taken_port != Some(port)
  }

  fn cpu_features(&self) -> Vec<String> {
    self.cpu.clone()
  }

  fn random(&self, bytes: usize) -> Result<Vec<u8>, String> {
    Ok(vec![7; bytes])
  }

  // A deployment lays the deploy tree's link and the record naming the commit, as the deploy verb does, and refuses
  // a data root that does not stand, as it does too.
  fn deploy(&self, checkout: &Path, commit: &str, _message: &str) -> (Ran, Option<String>) {
    let root = checkout.join("deploy-root");

    if !checkout.join("data").is_dir() {
      return (
        Ran {
          code: 1,
          said: "the data root does not exist".to_owned(),
        },
        None,
      );
    }

    std::fs::create_dir_all(root.join("deploy-releases/one")).unwrap();

    let name = folder(checkout);

    self.tries.borrow_mut().push(name.clone());

    let waiting = self.waits.get(&name).is_some_and(|other| !other_live(checkout, other, commit));

    let lacking = self.needs.get(&name).is_some_and(|file| !file.exists());

    if waiting || lacking || self.broken.contains(&name) {
      return (
        Ran {
          code: 1,
          said: format!("{name} did not answer its health"),
        },
        None,
      );
    }

    // A deployment that failed after its build: the tree is made ready, and nothing is recorded live.
    if self.failed_deploy {
      self
        .deployments
        .borrow_mut()
        .push((checkout.file_name().unwrap().to_string_lossy().into_owned(), commit.to_owned()));

      return (
        Ran {
          code: 0,
          said: String::new(),
        },
        Some("bmo-deploy-1".to_owned()),
      );
    }
    let _ = std::fs::remove_file(root.join("deploy"));
    std::os::unix::fs::symlink(root.join("deploy-releases/one"), root.join("deploy")).unwrap();
    self
      .deployments
      .borrow_mut()
      .push((checkout.file_name().unwrap().to_string_lossy().into_owned(), commit.to_owned()));
    std::fs::write(root.join("deployed.json"), format!("{{\"commit\":\"{commit}\"}}")).unwrap();
    self.owing(checkout, commit);
    self
      .deployed
      .borrow_mut()
      .push(checkout.file_name().unwrap().to_string_lossy().into_owned());
    (
      Ran {
        code: 0,
        said: String::new(),
      },
      Some("bmo-deploy-1".to_owned()),
    )
  }
}

const PRESETS: &str = r#"
presets = 1

[[repository]]
name = "one"
folder = "services/one"
url = "https://example.invalid/one.git"

[[repository]]
name = "two"
folder = "services/two"
url = "https://example.invalid/two.git"
features = ["study"]

[preset.solo]
summary = "Both."
units = ["one", "two"]
features = []

[preset.group]
summary = "Both, with teams."
extends = "solo"
features = ["teams"]
"#;

const ONE: &str = r#"
install = 1
restart = "touch restarted"
report = "http://127.0.0.1:{{port.one.web}}/"

[[needs]]
program = "git"
what = "git, from the system's packages"

[[port]]
name = "one.web"
number = 4100

[[token]]
name = "one.service"
file = "env/one.token"

[[input]]
name = "one.owner"
what = "The owner's name, which the person chooses"
file = "env/one-owner"

[[input]]
name = "one.language"
what = "The language"
file = "install/one-language"
default = "en"

[[database]]
name = "one"

[[settings]]
file = "env/one.toml"
text = "token = \"{{token.one.service}}\"\nlanguage = \"{{input.one.language}}\"\nfrom = \"{{file.env/two.minted}}\"\n"

[[settings]]
file = "env/console.env"
text = "PORT={{port.one.web}}\n"

[[after]]
id = "first-account"
run = "cat \"$BMO_INPUT_ONE_OWNER\" > made-for && printf %s \"$USER $LOGNAME\" > made-by && printf %s \"$PGHOST $PGPORT\" > made-on && touch account"
done = "test -f account"
inputs = ["one.owner"]
"#;

const TWO: &str = r#"
install = 1

[[token]]
name = "two.console"
file = "env/two-console.token"
encoding = "base64"

[[line]]
file = "env/console.env"
key = "TWO_ADDRESS"
value = "http://127.0.0.1:4200 {{token.two.console}}"

[[settings]]
file = "env/two-from-one.toml"
text = "made = \"{{file.prefix:services/one/made-for}}\"\n"

[[verify]]
id = "hello"
run = "true"
what = "a message is read back"
"#;

fn testbed(checkout: &Path) -> String {
  format!(
    "testbed = 0\nname = \"x\"\n\n[deploy]\nroot = \"{}\"\ndata_root = \"{}\"\n",
    checkout.join("deploy-root").display(),
    checkout.join("data").display()
  )
}

struct Ground {
  _dir: tempfile::TempDir,
  index: PathBuf,
  data_root: PathBuf,
  home: PathBuf,
}

fn ground() -> Ground {
  let dir = tempfile::tempdir().unwrap();
  let index = dir.path().join("index");
  let data_root = dir.path().join("data");
  let home = dir.path().join("home");

  std::fs::create_dir_all(&index).unwrap();
  std::fs::write(index.join("presets.toml"), PRESETS).unwrap();

  for (name, declaration) in [("one", ONE), ("two", TWO)] {
    let checkout = index.join("services").join(name);

    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    std::fs::write(checkout.join("install.toml"), declaration).unwrap();
    std::fs::write(checkout.join("testbed.toml"), testbed(&checkout)).unwrap();
  }

  Ground {
    index,
    data_root,
    home,
    _dir: dir,
  }
}

fn ask(ground: &Ground, mode: Mode, dry_run: bool) -> Ask {
  Ask {
    mode,
    index: Some(ground.index.clone()),
    data_root: ground.data_root.clone(),
    home: ground.home.clone(),
    user: "tester".to_owned(),
    dry_run,
    cwd: ground.index.clone(),
    prefix: ground.index.clone(),
    services: Services::default(),
    checkouts: ground.data_root.join("testbed/checkouts.toml"),
    artifacts: None,
  }
}

fn solo() -> Mode {
  Mode::Preset {
    name: "solo".to_owned(),
    with: Vec::new(),
  }
}

fn run(ground: &Ground, machine: &Stand, mode: Mode, dry_run: bool) -> (Outcome, Vec<Line>) {
  let mut lines = Vec::new();
  let mut say = |line: &Line| lines.push(line.clone());
  let outcome = Install::new(ask(ground, mode, dry_run), machine, &mut say).run();

  (outcome, lines)
}

fn status_of<'a>(lines: &'a [Line], step: &str) -> Option<&'a Line> {
  lines.iter().find(|line| line.step == step)
}

#[test]
fn a_required_input_not_given_stops_the_run_before_anything_is_written() {
  let ground = ground();
  let machine = Stand::default();
  let (outcome, lines) = run(&ground, &machine, solo(), false);

  assert_eq!(outcome, Outcome::Waiting);

  let needed = status_of(&lines, "input:one.owner").unwrap();

  assert_eq!(needed.status, Status::NeedsInput);
  assert_eq!(needed.detail, "The owner's name, which the person chooses");
  assert_eq!(needed.next, "bmo install --set one.owner");
  assert_eq!(status_of(&lines, "input:one.language").unwrap().status, Status::Ok);
  assert!(!ground.data_root.join("env/one.token").exists());
  assert!(machine.deployed.borrow().is_empty());
  assert_eq!(lines.last().unwrap().step, "done");
  assert_eq!(lines.last().unwrap().status, Status::NeedsInput);
}

#[test]
fn a_dry_run_says_the_whole_plan_and_changes_nothing() {
  let ground = ground();
  let machine = Stand::default();
  let (outcome, lines) = run(&ground, &machine, solo(), true);

  // The input is still asked for; everything else that would act says planned.
  assert_eq!(outcome, Outcome::Waiting);
  assert_eq!(status_of(&lines, "token:one.service").unwrap().status, Status::Planned);
  assert_eq!(status_of(&lines, "database:one").unwrap().status, Status::Planned);
  assert_eq!(status_of(&lines, "deploy:one").unwrap().status, Status::Planned);
  assert_eq!(status_of(&lines, "verify:two:hello").unwrap().status, Status::Planned);
  assert!(!ground.data_root.exists());
  assert!(machine.deployed.borrow().is_empty());
  assert!(!ground.index.join("services/one/data").exists());
  assert!(machine.databases.borrow().is_empty());
}

#[test]
fn a_whole_run_makes_writes_deploys_and_continues_where_it_stopped() {
  let ground = ground();
  let machine = Stand::default();

  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();

  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  // The settings file naming a file the second repository makes waits, and nothing makes it, so it fails at the
  // end; everything before stands.
  assert_eq!(outcome, Outcome::Failed, "{printed:#?}");
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("env/one.token")).unwrap(),
    format!("sk-bmo-{}\n", "07".repeat(32))
  );
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("env/two-console.token"))
      .unwrap()
      .trim()
      .len(),
    44
  );
  assert!(machine.databases.borrow().contains("one"));
  assert_eq!(*machine.deployed.borrow(), ["one", "two"]);
  assert!(ground.index.join("services/one/data").is_dir());
  // A file under the install prefix that the first repository's after-step made is read before the second deploys.
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("env/two-from-one.toml")).unwrap(),
    "made = \"owner\"\n"
  );
  let registry = std::fs::read_to_string(ground.data_root.join("testbed/checkouts.toml")).unwrap();
  for name in ["one", "two"] {
    let path = std::fs::canonicalize(ground.index.join("services").join(name)).unwrap();
    assert_eq!(registry.matches(&format!("path = \"{}\"", path.display())).count(), 1, "{registry}");
  }
  assert_eq!(std::fs::read_to_string(ground.index.join("services/one/made-for")).unwrap(), "owner\n");
  assert_eq!(
    std::fs::read_to_string(ground.index.join("services/one/made-by")).unwrap(),
    "tester tester"
  );
  // The step's own database client is handed the install's PostgreSQL, never the one its caller's environment names.
  assert_eq!(
    std::fs::read_to_string(ground.index.join("services/one/made-on")).unwrap(),
    "/var/run/postgresql 5432"
  );

  let console = std::fs::read_to_string(ground.data_root.join("env/console.env")).unwrap();

  assert!(console.starts_with("PORT=4100\nTWO_ADDRESS=http://127.0.0.1:4200 "), "{console}");
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("env/console-features.toml"))
      .unwrap()
      .lines()
      .skip(1)
      .collect::<Vec<_>>(),
    ["study = true", "teams = false"]
  );
  assert!(ground.data_root.join(STATE_FILE).exists());

  // The file the settings wait for stands now: the next run writes them, restarts the repository already live,
  // and deploys and makes nothing twice.
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert_eq!(*machine.deployed.borrow(), ["one", "two"]);
  assert!(
    std::fs::read_to_string(ground.data_root.join("env/one.toml"))
      .unwrap()
      .contains("from = \"minted\"")
  );
  assert!(ground.index.join("services/one/restarted").exists());
  assert_eq!(
    status_of(&lines, "after:one:first-account").unwrap().detail,
    "first-account already stands"
  );
  assert_eq!(status_of(&lines, "deploy:one").unwrap().detail, "one is live already");
  assert_eq!(status_of(&lines, "checkouts").unwrap().status, Status::Ok);
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("testbed/checkouts.toml")).unwrap(),
    registry,
    "a rerun names no checkout twice"
  );
  assert_eq!(console, std::fs::read_to_string(ground.data_root.join("env/console.env")).unwrap());

  let done = lines.last().unwrap();

  assert_eq!(done.status, Status::Ok);
  assert_eq!(done.next, "open http://127.0.0.1:4100/");
}

#[test]
fn the_registry_of_checkouts_keeps_what_it_named_and_gains_the_install_s() {
  let ground = ground();
  let machine = Stand::default();
  let registry = ground.data_root.join("testbed/checkouts.toml");
  let elsewhere = ground.home.join("elsewhere");
  let one = std::fs::canonicalize(ground.index.join("services/one")).unwrap();

  std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
  std::fs::write(
    &registry,
    format!("# kept\ncheckouts = [\"{}\", \"{}\"]\n", elsewhere.display(), one.display()),
  )
  .unwrap();

  let (_, lines) = run(&ground, &machine, solo(), true);

  assert_eq!(status_of(&lines, "checkouts").unwrap().status, Status::Planned);
  assert!(!std::fs::read_to_string(&registry).unwrap().contains("[[checkout]]"));

  run(&ground, &machine, solo(), false);

  let text = std::fs::read_to_string(&registry).unwrap();
  let two = std::fs::canonicalize(ground.index.join("services/two")).unwrap();

  assert!(text.starts_with("# kept\n"), "{text}");
  assert_eq!(text.matches(&one.display().to_string()).count(), 1, "{text}");
  assert!(text.contains(&format!("[[checkout]]\npath = \"{}\"", two.display())), "{text}");
}

#[test]
fn a_missing_program_stops_the_run_naming_it() {
  let ground = ground();
  let machine = Stand {
    missing: ["git".to_owned()].into(),
    ..Stand::default()
  };
  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let missing = status_of(&lines, "needs:git").unwrap();

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(missing.status, Status::Failed);
  assert!(missing.detail.contains("git, from the system's packages"));
  assert!(status_of(&lines, "input:one.owner").is_none());
}

/// The first repository's declaration with one more need, a tool built from its source by `build`.
fn needing_a_tool(ground: &Ground, build: &str) {
  let declaration = ground.index.join("services/one/install.toml");
  let mut text = std::fs::read_to_string(&declaration).unwrap();

  text.push_str(&format!(
    r#"
[[needs]]
check = "test -x \"$BMO_DATA_DIR/bin/tool\""
what = "the tool, a terminal host published as source alone"

[needs.source]
name = "tool"
repository = "https://example.invalid/tool.git"
rev = "v1"
build = '''{build}'''
"#
  ));
  std::fs::write(declaration, text).unwrap();
}

const BUILDS_THE_TOOL: &str = r#"mkdir -p "$BMO_DATA_DIR/bin" && printf '#!/bin/sh\n' > "$BMO_DATA_DIR/bin/tool" && chmod +x "$BMO_DATA_DIR/bin/tool""#;

#[test]
fn a_missing_program_with_a_source_is_built_from_it_once() {
  let ground = ground();
  let machine = Stand::default();

  needing_a_tool(&ground, BUILDS_THE_TOOL);

  let (_, lines) = run(&ground, &machine, solo(), false);
  let built = status_of(&lines, "needs:test -x \"$BMO_DATA_DIR/bin/tool\"").unwrap();

  assert_eq!(built.status, Status::Ok, "{built:?}");
  assert_eq!(
    built.detail,
    "test -x \"$BMO_DATA_DIR/bin/tool\" was missing and is built from https://example.invalid/tool.git at v1"
  );
  assert!(ground.data_root.join("install/sources/tool/.git").exists());
  assert_eq!(*machine.checked_out.borrow(), ["v1"]);
  // The run goes on past the programs, to the input only the person has.
  assert_eq!(status_of(&lines, "input:one.owner").unwrap().status, Status::NeedsInput);

  // Once it stands, a rerun builds nothing.
  let (_, lines) = run(&ground, &machine, solo(), false);
  let stands = status_of(&lines, "needs:test -x \"$BMO_DATA_DIR/bin/tool\"").unwrap();

  assert_eq!(stands.status, Status::Ok);
  assert!(stands.detail.ends_with(" stands"), "{stands:?}");
  assert_eq!(machine.checked_out.borrow().len(), 1);
}

#[test]
fn a_source_whose_build_fails_stops_the_run_with_what_it_said() {
  let ground = ground();
  let machine = Stand::default();

  needing_a_tool(&ground, "echo the compiler is too old; exit 3");

  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let failed = status_of(&lines, "needs:test -x \"$BMO_DATA_DIR/bin/tool\"").unwrap();

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(failed.status, Status::Failed);
  assert!(failed.detail.contains("the compiler is too old"), "{failed:?}");
  assert!(status_of(&lines, "input:one.owner").is_none());
}

#[test]
fn a_dry_run_plans_a_source_build_and_clones_nothing() {
  let ground = ground();
  let machine = Stand::default();

  needing_a_tool(&ground, BUILDS_THE_TOOL);

  let (_, lines) = run(&ground, &machine, solo(), true);
  let planned = status_of(&lines, "needs:test -x \"$BMO_DATA_DIR/bin/tool\"").unwrap();

  assert_eq!(planned.status, Status::Planned);
  assert!(!ground.data_root.join("install/sources").exists());
  assert!(machine.checked_out.borrow().is_empty());
}

#[test]
fn a_port_another_program_holds_moves_to_the_next_free_one_which_is_kept() {
  let ground = ground();
  let machine = Stand {
    taken_port: Some(4100),
    ..Stand::default()
  };

  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let (_, lines) = run(&ground, &machine, solo(), false);
  let moved = status_of(&lines, "port:one.web").unwrap();

  assert_eq!(moved.status, Status::Ok);
  assert_eq!(moved.detail, "one.web listens on 4101, since 4100 is taken on this machine");
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("env/console.env"))
      .unwrap()
      .lines()
      .next(),
    Some("PORT=4101")
  );
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join(PORTS_FILE))
      .unwrap()
      .replace(char::is_whitespace, ""),
    "{\"one.web\":4101}"
  );

  // The next run reads the number kept, whatever the machine answers now.
  let (_, lines) = run(&ground, &Stand::default(), solo(), false);

  assert_eq!(
    status_of(&lines, "port:one.web").unwrap().detail,
    "one.web listens on 4101, as the install chose before"
  );
}

#[test]
fn a_repository_placed_outside_the_prefix_is_said() {
  let ground = ground();
  let mut asked = ask(&ground, solo(), true);

  asked.prefix = ground.home.join("elsewhere");

  let mut lines = Vec::new();
  let mut say = |line: &Line| lines.push(line.clone());
  let _ = Install::new(asked, &Stand::default(), &mut say).run();

  assert_eq!(status_of(&lines, "place:one").unwrap().status, Status::Failed);
}

#[test]
fn a_repository_with_no_install_declaration_fails() {
  let ground = ground();

  std::fs::remove_file(ground.index.join("services/two/install.toml")).unwrap();

  let (outcome, lines) = run(&ground, &Stand::default(), solo(), false);

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(status_of(&lines, "declaration:two").unwrap().status, Status::Failed);
}

#[test]
fn a_repository_not_checked_out_is_cloned() {
  let ground = ground();

  std::fs::remove_dir_all(ground.index.join("services/two")).unwrap();

  let (_, lines) = run(&ground, &Stand::default(), solo(), false);

  assert_eq!(
    status_of(&lines, "clone:two").unwrap().detail.split(" cloned from ").next(),
    Some("two")
  );
}

#[test]
fn an_input_is_set_from_standard_input_where_its_declaration_keeps_it() {
  // The value is read from the process's standard input, which a test cannot hand; the refusal for an input no
  // declaration names stands for the reading.
  let ground = ground();
  let (outcome, _) = run(&ground, &Stand::default(), Mode::Set("ghost".to_owned()), false);

  assert!(matches!(outcome, Outcome::Refused(why) if why.contains("ghost")));
}

#[test]
fn a_hexadecimal_token_opens_with_the_platform_prefix_and_a_base64_key_stands_bare() {
  let ground = ground();
  let machine = Stand::default();

  installed(&ground, &machine);

  let token = std::fs::read_to_string(ground.data_root.join("env/one.token")).unwrap();
  let digits = token.trim_end().strip_prefix("sk-bmo-").unwrap();
  let key = std::fs::read_to_string(ground.data_root.join("env/two-console.token")).unwrap();

  assert_eq!(digits.len(), 64);
  assert!(digits.chars().all(|digit| digit.is_ascii_hexdigit()), "{token}");
  assert!(!key.starts_with("sk-"), "{key}");

  let redacted = bmo_secret_shapes::redact(token.trim_end(), bmo_secret_shapes::MARKER);

  assert_eq!(
    redacted.found,
    [bmo_secret_shapes::Found {
      shape: "sk-key",
      runs: 1
    }]
  );
  assert_eq!(redacted.text, bmo_secret_shapes::MARKER, "the shape takes the whole token");
}

// An install laid before tokens carried the prefix: the token and the settings copying it hold a bare value.
fn installed_before_the_prefix(ground: &Ground, machine: &Stand) -> String {
  installed(ground, machine);

  let old = "ab".repeat(32);
  let settings = ground.data_root.join("env/one.toml");
  let text = std::fs::read_to_string(&settings).unwrap();

  std::fs::write(ground.data_root.join("env/one.token"), format!("{old}\n")).unwrap();
  std::fs::write(&settings, text.replace(&format!("sk-bmo-{}", "07".repeat(32)), &old)).unwrap();
  std::fs::remove_file(ground.index.join("services/one/restarted")).ok();
  old
}

#[test]
fn rotating_a_token_writes_it_anew_carries_it_into_every_copy_and_restarts_its_reader() {
  let ground = ground();
  let machine = Stand::default();
  let old = installed_before_the_prefix(&ground, &machine);
  let deployed_copy = ground.data_root.join("env/one.env");
  let earlier_copy = ground.data_root.join("secrets/ONE_TOKEN");

  std::fs::create_dir_all(ground.data_root.join("secrets")).unwrap();
  std::fs::write(&deployed_copy, format!("ONE_TOKEN={old}\nPORT=1\n")).unwrap();
  std::fs::write(&earlier_copy, format!("{old}\n")).unwrap();

  let (outcome, lines) = run(&ground, &machine, Mode::Rotate("one.service".to_owned()), false);
  let printed: Vec<String> = lines.iter().map(Line::json).collect();
  let new = format!("sk-bmo-{}", "07".repeat(32));
  let settings = std::fs::read_to_string(ground.data_root.join("env/one.toml")).unwrap();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("env/one.token")).unwrap(),
    format!("{new}\n")
  );
  assert!(settings.contains(&format!("token = \"{new}\"")), "{settings}");
  assert!(!settings.contains(&old), "{settings}");
  assert!(settings.contains("language = \"en\""), "{settings}");
  assert_eq!(std::fs::read_to_string(&deployed_copy).unwrap(), format!("ONE_TOKEN={new}\nPORT=1\n"));
  assert_eq!(std::fs::read_to_string(&earlier_copy).unwrap(), format!("{new}\n"));
  assert_eq!(status_of(&lines, "rotate:one.service").unwrap().status, Status::Ok);
  assert_eq!(status_of(&lines, "restart:one").unwrap().status, Status::Ok, "{printed:#?}");
  assert!(ground.index.join("services/one/restarted").exists());
}

#[test]
fn a_dry_rotation_names_the_copies_and_changes_nothing() {
  let ground = ground();
  let machine = Stand::default();
  let old = installed_before_the_prefix(&ground, &machine);
  let settings = ground.data_root.join("env/one.toml").display().to_string();
  let (outcome, lines) = run(&ground, &machine, Mode::Rotate("one.service".to_owned()), true);

  assert_eq!(outcome, Outcome::Done);
  assert_eq!(status_of(&lines, "rotate:one.service").unwrap().status, Status::Planned);
  assert_eq!(status_of(&lines, &format!("copy:{settings}")).unwrap().status, Status::Planned);
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("env/one.token")).unwrap(),
    format!("{old}\n")
  );
  assert!(!ground.index.join("services/one/restarted").exists());
}

#[test]
fn rotating_needs_a_declared_token_whose_file_stands() {
  let ground = ground();
  let (outcome, _) = run(&ground, &Stand::default(), Mode::Rotate("ghost".to_owned()), false);

  assert!(matches!(outcome, Outcome::Refused(why) if why.contains("ghost")));

  let (outcome, _) = run(&ground, &Stand::default(), Mode::Rotate("one.service".to_owned()), false);

  assert!(matches!(outcome, Outcome::Refused(why) if why.contains("no file")));
}

#[test]
fn adding_needs_an_install_to_add_to() {
  let ground = ground();
  let (outcome, _) = run(&ground, &Stand::default(), Mode::Add("two".to_owned()), false);

  assert!(matches!(outcome, Outcome::Refused(why) if why.contains("holds no install")));
}

#[test]
fn the_status_names_each_repository_and_whether_it_is_live() {
  let ground = ground();
  let machine = Stand::default();

  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();
  assert_eq!(run(&ground, &machine, solo(), false).0, Outcome::Done);

  let (outcome, lines) = run(&ground, &machine, Mode::Status, false);

  assert_eq!(outcome, Outcome::Done);
  assert!(status_of(&lines, "status:one").unwrap().detail.contains("live 0123456789abcdef"));
  assert_eq!(
    status_of(&lines, "port:one.web").unwrap().detail,
    "one.web listens on 4100, as the install chose before"
  );
}

// An install laid whole, as the tests of `upgrade` start from (docs/install.md, 「Upgrading: `upgrade`」).
fn installed(ground: &Ground, machine: &Stand) {
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();
  assert_eq!(run(ground, machine, solo(), false).0, Outcome::Done);
  machine.deployments.borrow_mut().clear();
}

fn nightly() -> Mode {
  Mode::Upgrade { nightly: true }
}

#[test]
fn the_nightly_upgrade_moves_every_checkout_forward_and_deploys_each_repository() {
  let ground = ground();
  let machine = Stand::default();

  installed(&ground, &machine);
  *machine.origin_main.borrow_mut() = "fedcba9876543210".to_owned();

  let (outcome, lines) = run(&ground, &machine, nightly(), false);
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert_eq!(lines.first().unwrap().step, "target");
  assert!(status_of(&lines, "checkout:one").unwrap().detail.contains("moved to the head of main"));
  assert_eq!(status_of(&lines, "deploy:two").unwrap().status, Status::Ok);
  assert_eq!(
    *machine.deployments.borrow(),
    vec![
      ("one".to_owned(), "fedcba9876543210".to_owned()),
      ("two".to_owned(), "fedcba9876543210".to_owned()),
    ],
    "each repository deployed once, in the install's order"
  );
  assert_eq!(lines.last().unwrap().detail, "repositories upgraded: 2");

  // Run again with nothing newer, nothing moves and nothing is deployed again.
  let (outcome, lines) = run(&ground, &machine, nightly(), false);

  assert_eq!(outcome, Outcome::Done);
  assert!(status_of(&lines, "checkout:one").unwrap().detail.contains("already"));
  assert!(status_of(&lines, "deploy:one").unwrap().detail.contains("already"));
  assert_eq!(machine.deployments.borrow().len(), 2);
}

#[test]
fn a_checkout_holding_changes_stops_the_upgrade_before_anything_is_deployed() {
  let ground = ground();
  let machine = Stand {
    dirty: BTreeSet::from([ground.index.join("services/two")]),
    ..Stand::default()
  };

  installed(&ground, &machine);
  *machine.origin_main.borrow_mut() = "fedcba9876543210".to_owned();

  let (outcome, lines) = run(&ground, &machine, nightly(), false);
  let stopped = status_of(&lines, "checkout:two").unwrap();

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(stopped.status, Status::Failed);
  assert!(stopped.detail.contains("changes not committed"), "{}", stopped.detail);
  assert_eq!(stopped.next, "mend what the detail names, then run bmo upgrade --nightly again");
  assert!(status_of(&lines, "deploy:one").is_none());
  assert!(machine.deployments.borrow().is_empty());
}

#[test]
fn the_release_upgrade_checks_out_the_newest_release_tag() {
  let ground = ground();
  let machine = Stand {
    tags: vec!["v1.0.0-alpha.3".to_owned(), "v1.0.0-beta.1".to_owned(), "upstream-9".to_owned()],
    ..Stand::default()
  };

  installed(&ground, &machine);

  let (outcome, lines) = run(&ground, &machine, Mode::Upgrade { nightly: false }, false);
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert!(status_of(&lines, "checkout:one").unwrap().detail.contains("v1.0.0-beta.1"));
  assert!(machine.checked_out.borrow().contains(&"c-v1.0.0-beta.1".to_owned()));
  assert_eq!(machine.deployments.borrow()[0], ("one".to_owned(), "c-v1.0.0-beta.1".to_owned()));

  // From the release, the nightly brings the checkout back onto its main branch first.
  *machine.origin_main.borrow_mut() = "fedcba9876543210".to_owned();
  assert_eq!(run(&ground, &machine, nightly(), false).0, Outcome::Done);
  assert!(machine.checked_out.borrow().contains(&"main".to_owned()));
  assert_eq!(machine.deployments.borrow().last().unwrap().1, "fedcba9876543210");
}

#[test]
fn a_dry_upgrade_plans_every_move_and_deployment_and_changes_nothing() {
  let ground = ground();
  let machine = Stand::default();

  installed(&ground, &machine);
  *machine.origin_main.borrow_mut() = "fedcba9876543210".to_owned();

  let (outcome, lines) = run(&ground, &machine, nightly(), true);

  assert_eq!(outcome, Outcome::Done);
  assert_eq!(status_of(&lines, "checkout:one").unwrap().status, Status::Planned);
  assert_eq!(status_of(&lines, "deploy:one").unwrap().status, Status::Planned);
  assert!(machine.heads.borrow().is_empty());
  assert!(machine.deployments.borrow().is_empty());
}

#[test]
fn an_upgrade_needs_an_install_to_move() {
  let ground = ground();
  let machine = Stand::default();
  let (outcome, _) = run(&ground, &machine, nightly(), false);

  assert!(matches!(outcome, Outcome::Refused(_)));
}

// A channel laid as the test's own folder: the presets file, and for each repository its manifest and its archive,
// the archive holding the repository's declarations for the folder it will be unpacked into.
fn channel(ground: &Ground) -> PathBuf {
  let channel = ground.data_root.parent().unwrap().join("channel");
  let index = ground.data_root.join("install/index");

  std::fs::create_dir_all(&channel).unwrap();
  std::fs::write(channel.join("presets.toml"), PRESETS).unwrap();

  for (name, declaration) in [("one", ONE), ("two", TWO)] {
    let unpacked = index.join("services").join(name);
    let files = serde_json::json!({ "install.toml": declaration, "testbed.toml": testbed(&unpacked) });
    let file = format!("{name}-1.0.0-x86_64.tar.zst");

    std::fs::write(channel.join(&file), files.to_string()).unwrap();
    std::fs::write(
      channel.join(format!("{name}.json")),
      serde_json::json!({ "name": name, "version": "1.0.0", "commit": format!("c0ffee{name}"), "file": file }).to_string(),
    )
    .unwrap();
  }

  channel
}

#[test]
fn an_install_from_a_channel_unpacks_each_artifact_and_deploys_it_with_nothing_cloned_or_built() {
  let ground = ground();
  let machine = Stand::default();
  let channel = channel(&ground);

  // The repositories stand nowhere but in the channel.
  std::fs::remove_dir_all(ground.index.join("services")).unwrap();
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let mut asked = ask(&ground, solo(), false);

  asked.index = None;
  asked.prefix = ground.data_root.join("install/index");
  asked.artifacts = Some(channel.display().to_string());

  let mut lines = Vec::new();
  let mut say = |line: &Line| lines.push(line.clone());
  let outcome = Install::new(asked, &machine, &mut say).run();
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert!(ground.data_root.join("install/index/presets.toml").is_file());
  assert!(ground.data_root.join("install/index/services/one").join(ARTIFACT_MARK).is_file());
  assert!(
    ground.data_root.join("install/artifacts/one-1.0.0-x86_64.json").is_file(),
    "the manifest kept beside"
  );
  assert_eq!(machine.artifact_deploys.borrow().len(), 2, "each repository deployed from its artifact");
  assert_eq!(
    *machine.deployments.borrow(),
    vec![("one".to_owned(), "c0ffeeone".to_owned()), ("two".to_owned(), "c0ffeetwo".to_owned()),]
  );
}

#[test]
fn an_install_from_a_channel_clones_a_library_the_channel_packs_no_artifact_of() {
  let ground = ground();
  let machine = Stand::default();
  let channel = channel(&ground);
  // A base library the preset only checks out: the channel holds no manifest of it.
  let presets = PRESETS.replace(
    "[preset.solo]\nsummary = \"Both.\"\n",
    "[[repository]]\nname = \"library\"\nfolder = \"base/library\"\nurl = \"https://example.invalid/library.git\"\n\n[preset.solo]\nsummary = \"Both.\"\nclone = [\"library\"]\n",
  );

  assert_ne!(presets, PRESETS);
  std::fs::write(channel.join("presets.toml"), presets).unwrap();
  std::fs::remove_dir_all(ground.index.join("services")).unwrap();
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let ran = |mode: Mode| {
    let mut asked = ask(&ground, mode, false);

    asked.index = None;
    asked.prefix = ground.data_root.join("install/index");
    asked.artifacts = Some(channel.display().to_string());

    let mut lines = Vec::new();
    let mut say = |line: &Line| lines.push(line.clone());
    let outcome = Install::new(asked, &machine, &mut say).run();

    (outcome, lines)
  };

  let (outcome, lines) = ran(solo());
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert_eq!(status_of(&lines, "clone:library").unwrap().status, Status::Ok);
  assert!(
    ground.data_root.join("install/index/base/library/.git").is_dir(),
    "cloned from its address"
  );
  assert!(ground.data_root.join("install/index/services/one").join(ARTIFACT_MARK).is_file());

  // The upgrade moves the library by git and the units by the channel.
  let (outcome, lines) = ran(Mode::Upgrade { nightly: true });
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert_ne!(status_of(&lines, "checkout:library").unwrap().status, Status::Failed);
}

#[test]
fn an_upgrade_from_a_channel_moves_each_artifact_to_the_channel_s_commit_and_deploys_it() {
  let ground = ground();
  let machine = Stand::default();
  let channel = channel(&ground);

  std::fs::remove_dir_all(ground.index.join("services")).unwrap();
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let from = |mode: Mode| {
    let mut asked = ask(&ground, mode, false);

    asked.index = None;
    asked.prefix = ground.data_root.join("install/index");
    asked.artifacts = Some(channel.display().to_string());
    asked
  };
  let ran = |mode: Mode| {
    let mut lines = Vec::new();
    let mut say = |line: &Line| lines.push(line.clone());
    let outcome = Install::new(from(mode), &machine, &mut say).run();

    (outcome, lines)
  };

  assert_eq!(ran(solo()).0, Outcome::Done);

  // Nothing newer in the channel: nothing moves.
  let (outcome, lines) = ran(Mode::Upgrade { nightly: true });

  assert_eq!(outcome, Outcome::Done);
  assert!(status_of(&lines, "checkout:one").unwrap().detail.contains("already"));

  // The channel's manifest of one names a newer commit: one is unpacked again and deployed at it.
  let manifest = channel.join("one.json");
  let mut read: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();

  read["commit"] = serde_json::json!("c0ffeenew");
  std::fs::write(&manifest, read.to_string()).unwrap();
  machine.deployments.borrow_mut().clear();

  let (outcome, lines) = ran(Mode::Upgrade { nightly: true });
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert!(status_of(&lines, "checkout:one").unwrap().detail.contains("moved"));
  assert_eq!(*machine.deployments.borrow(), vec![("one".to_owned(), "c0ffeenew".to_owned())]);
}

#[test]
fn the_manifest_kept_beside_a_standing_archive_follows_the_channel_s() {
  let ground = ground();
  let machine = Stand::default();
  let channel = channel(&ground);

  std::fs::remove_dir_all(ground.index.join("services")).unwrap();
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let ran = |mode: Mode, dry_run: bool| {
    let mut asked = ask(&ground, mode, dry_run);

    asked.index = None;
    asked.prefix = ground.data_root.join("install/index");
    asked.artifacts = Some(channel.display().to_string());
    Install::new(asked, &machine, &mut |_: &Line| {}).run()
  };
  let named = channel.join("one.json");
  let kept = ground.data_root.join("install/artifacts/one-1.0.0-x86_64.json");
  let read = |path: &Path| std::fs::read_to_string(path).unwrap();
  let signed_again = |signature: &str| {
    let mut manifest: serde_json::Value = serde_json::from_str(&read(&named)).unwrap();

    manifest["signatures"] = serde_json::json!([signature]);
    std::fs::write(&named, manifest.to_string()).unwrap();
  };

  assert_eq!(ran(solo(), false), Outcome::Done);
  signed_again("first");

  let before = read(&kept);

  ran(Mode::Upgrade { nightly: true }, true);
  assert_eq!(read(&kept), before, "a dry run writes nothing");
  assert_eq!(ran(Mode::Upgrade { nightly: true }, false), Outcome::Done);
  assert_eq!(read(&kept), read(&named));

  signed_again("second");
  assert_eq!(ran(solo(), false), Outcome::Done);
  assert_eq!(read(&kept), read(&named));
}

#[test]
fn an_install_from_a_channel_deploys_over_a_tree_whose_record_is_not_the_fetched_artifact() {
  let ground = ground();
  let machine = Stand::default();
  let channel = channel(&ground);

  std::fs::remove_dir_all(ground.index.join("services")).unwrap();
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let ran = || {
    let mut asked = ask(&ground, solo(), false);

    asked.index = None;
    asked.prefix = ground.data_root.join("install/index");
    asked.artifacts = Some(channel.display().to_string());

    let mut lines = Vec::new();
    let mut say = |line: &Line| lines.push(line.clone());
    let outcome = Install::new(asked, &machine, &mut say).run();

    (outcome, lines)
  };

  assert_eq!(ran().0, Outcome::Done);

  // One's tree stands, but its record names a release other than the fetched artifact's, as a first release
  // that never came up leaves it.
  let record = ground.data_root.join("install/index/services/one/deploy-root/deployed.json");
  std::fs::write(&record, serde_json::json!({ "commit": "0ldc0mm1t" }).to_string()).unwrap();
  machine.deployments.borrow_mut().clear();

  let (outcome, lines) = ran();
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert_eq!(*machine.deployments.borrow(), vec![("one".to_owned(), "c0ffeeone".to_owned())]);
}

fn hold(repository: &str, held: bool) -> Mode {
  Mode::Hold {
    repository: repository.to_owned(),
    held,
  }
}

fn kept_state(ground: &Ground) -> serde_json::Value {
  serde_json::from_str(&std::fs::read_to_string(ground.data_root.join(STATE_FILE)).unwrap()).unwrap()
}

#[test]
fn a_held_repository_stays_as_it_is_through_the_upgrade_until_it_is_let_go() {
  let ground = ground();
  let machine = Stand::default();

  installed(&ground, &machine);

  let (outcome, lines) = run(&ground, &machine, hold("one", true), false);

  assert_eq!(outcome, Outcome::Done);
  assert!(status_of(&lines, "hold:one").unwrap().detail.contains("is held"));
  assert_eq!(kept_state(&ground)["held"], serde_json::json!(["one"]));

  *machine.origin_main.borrow_mut() = "fedcba9876543210".to_owned();

  let (outcome, lines) = run(&ground, &machine, nightly(), false);
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert!(status_of(&lines, "checkout:one").unwrap().detail.contains("held"));
  assert!(status_of(&lines, "deploy:one").is_none());
  assert_eq!(
    *machine.deployments.borrow(),
    vec![("two".to_owned(), "fedcba9876543210".to_owned())],
    "only the repository not held moves"
  );

  // The status says which is held.
  let (_, lines) = run(&ground, &machine, Mode::Status, false);

  assert!(status_of(&lines, "status:one").unwrap().detail.ends_with(", held"));
  assert!(!status_of(&lines, "status:two").unwrap().detail.contains("held"));

  // Let go, it moves with the rest again.
  assert_eq!(run(&ground, &machine, hold("one", false), false).0, Outcome::Done);
  assert!(kept_state(&ground).get("held").is_none());
  assert_eq!(run(&ground, &machine, nightly(), false).0, Outcome::Done);
  assert_eq!(machine.deployments.borrow().last().unwrap().0, "one");
}

#[test]
fn holding_needs_a_repository_the_install_deploys() {
  let ground = ground();
  let machine = Stand::default();

  assert!(matches!(run(&ground, &machine, hold("one", true), false).0, Outcome::Refused(_)));

  installed(&ground, &machine);

  assert!(matches!(run(&ground, &machine, hold("nothing", true), false).0, Outcome::Refused(_)));
  assert!(kept_state(&ground).get("held").is_none());

  // A dry hold says what it would do and keeps nothing.
  let (outcome, lines) = run(&ground, &machine, hold("one", true), true);

  assert_eq!(outcome, Outcome::Done);
  assert_eq!(status_of(&lines, "hold:one").unwrap().status, Status::Planned);
  assert!(kept_state(&ground).get("held").is_none());
}

#[test]
fn naming_the_preset_again_keeps_what_the_install_holds() {
  let ground = ground();
  let machine = Stand::default();

  installed(&ground, &machine);
  assert_eq!(run(&ground, &machine, hold("two", true), false).0, Outcome::Done);
  assert_eq!(run(&ground, &machine, solo(), false).0, Outcome::Done);
  assert_eq!(kept_state(&ground)["held"], serde_json::json!(["two"]));
}

#[test]
fn an_install_from_a_channel_leaves_a_held_repository_s_live_release_as_it_stands() {
  let ground = ground();
  let machine = Stand::default();
  let channel = channel(&ground);

  std::fs::remove_dir_all(ground.index.join("services")).unwrap();
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let ran = |mode: Mode| {
    let mut asked = ask(&ground, mode, false);

    asked.index = None;
    asked.prefix = ground.data_root.join("install/index");
    asked.artifacts = Some(channel.display().to_string());

    let mut lines = Vec::new();
    let mut say = |line: &Line| lines.push(line.clone());
    let outcome = Install::new(asked, &machine, &mut say).run();

    (outcome, lines)
  };

  assert_eq!(ran(solo()).0, Outcome::Done);

  // One is live from a build of the person's own, and held.
  let record = ground.data_root.join("install/index/services/one/deploy-root/deployed.json");
  std::fs::write(&record, serde_json::json!({ "commit": "0wnbu1ld" }).to_string()).unwrap();
  assert_eq!(ran(hold("one", true)).0, Outcome::Done);
  machine.deployments.borrow_mut().clear();

  let (outcome, lines) = ran(solo());
  let printed: Vec<String> = lines.iter().map(Line::json).collect();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert!(status_of(&lines, "deploy:one").unwrap().detail.contains("0wnbu1ld"));
  assert!(machine.deployments.borrow().is_empty(), "the held build is not deployed over");

  // The channel moves on: the upgrade leaves the held one where it stands.
  let manifest = channel.join("one.json");
  let mut read: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(&manifest).unwrap()).unwrap();

  read["commit"] = serde_json::json!("c0ffeenew");
  std::fs::write(&manifest, read.to_string()).unwrap();

  assert_eq!(ran(Mode::Upgrade { nightly: false }).0, Outcome::Done);
  assert!(machine.deployments.borrow().is_empty());
}

#[test]
fn an_input_whose_file_holds_only_a_line_end_is_asked_again() {
  let ground = ground();
  let machine = Stand::default();
  let channel = channel(&ground);

  std::fs::remove_dir_all(ground.index.join("services")).unwrap();
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  // An answer left empty writes a file of one line end, which gives nothing.
  std::fs::write(ground.data_root.join("env/one-owner"), "\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let mut asked = ask(&ground, solo(), false);

  asked.index = None;
  asked.prefix = ground.data_root.join("install/index");
  asked.artifacts = Some(channel.display().to_string());

  let mut lines = Vec::new();
  let mut say = |line: &Line| lines.push(line.clone());
  let outcome = Install::new(asked, &machine, &mut say).run();

  assert_eq!(outcome, Outcome::Waiting);
  assert!(
    lines
      .iter()
      .any(|line| line.status == Status::NeedsInput && line.step.starts_with("input:"))
  );
}

/// The first repository's declaration with one more table: a CPU feature its build needs.
fn needing_a_feature(ground: &Ground, feature: &str) {
  let declaration = ground.index.join("services/one/install.toml");
  let mut text = std::fs::read_to_string(&declaration).unwrap();

  text.push_str(&format!(
    r#"
[[cpu]]
feature = "{feature}"
what = "the native module its bundle links against assumes it"
"#
  ));
  std::fs::write(declaration, text).unwrap();
}

#[test]
fn the_machine_says_which_cpu_features_it_holds_and_one_it_lacks_stops_the_run() {
  let ground = ground();
  let machine = Stand {
    cpu: ["sse4_2".to_owned(), "avx".to_owned()].into(),
    ..Stand::default()
  };

  needing_a_feature(&ground, "avx2");

  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let said = status_of(&lines, "machine:cpu").unwrap();

  assert_eq!(said.status, Status::Ok);
  assert_eq!(said.detail, "this machine's CPU holds sse4_2, avx");

  let lack = status_of(&lines, "cpu:avx2").unwrap();

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(lack.status, Status::Failed);
  assert!(
    lack.detail.contains("one needs a CPU holding avx2, which this machine does not hold"),
    "{lack:?}"
  );
  assert!(lack.detail.contains("the native module"), "{lack:?}");
  assert_eq!(
    lack.next,
    "run the install on a machine whose CPU holds avx2, or install from an artifact channel, which builds nothing"
  );
  // Nothing was written, made or deployed once the machine was found wanting.
  assert!(status_of(&lines, "deploy:one").is_none());
  assert!(status_of(&lines, "token:one.service").is_none());
  assert!(machine.deployed.borrow().is_empty());
}

#[test]
fn a_cpu_feature_the_machine_holds_passes_and_the_run_goes_on() {
  let ground = ground();
  let machine = Stand {
    cpu: ["avx".to_owned(), "avx2".to_owned()].into(),
    ..Stand::default()
  };

  needing_a_feature(&ground, "avx2");

  let (_, lines) = run(&ground, &machine, solo(), false);
  let stands = status_of(&lines, "cpu:avx2").unwrap();

  assert_eq!(stands.status, Status::Ok);
  assert_eq!(stands.detail, "one needs a CPU holding avx2, and this machine holds it");
  assert_eq!(status_of(&lines, "input:one.owner").unwrap().status, Status::NeedsInput);
}

#[test]
fn a_machine_that_says_nothing_of_its_cpu_refuses_no_feature() {
  let ground = ground();

  needing_a_feature(&ground, "avx2");

  let machine = Stand::default();
  let (_, lines) = run(&ground, &machine, solo(), false);
  let said = status_of(&lines, "machine:cpu").unwrap();

  assert_eq!(said.detail, "this machine says nothing of its CPU's features, so none is asked");
  assert!(status_of(&lines, "cpu:avx2").is_none());
  assert_eq!(status_of(&lines, "input:one.owner").unwrap().status, Status::NeedsInput);
}

/// The first repository's checkout made a real git one, so manifests count as a checkout's.
fn as_git_checkout(checkout: &Path) {
  std::fs::remove_dir_all(checkout.join(".git")).unwrap();

  let done = std::process::Command::new("git")
    .args(["init", "-q"])
    .current_dir(checkout)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_SYSTEM", "/dev/null")
    .stdin(std::process::Stdio::null())
    .output()
    .unwrap();

  assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

/// The first repository's checkout made a real git one holding a manifest that names a sibling it builds
/// against, by a path leading outside the repository.
fn building_against(ground: &Ground, path: &str) {
  let checkout = ground.index.join("services/one");

  as_git_checkout(&checkout);
  std::fs::write(
    checkout.join("Cargo.toml"),
    format!("[package]\nname = \"one\"\n[dependencies]\nsister = {{ path = \"{path}\" }}\n"),
  )
  .unwrap();
}

/// The first repository's checkout made a real git one whose workspace manifest holds the path of a
/// sibling a member crate takes, the way a workspace-shared dependency is written.
fn building_against_through_the_workspace(ground: &Ground, path: &str) {
  let checkout = ground.index.join("services/one");

  as_git_checkout(&checkout);
  std::fs::write(
    checkout.join("Cargo.toml"),
    format!(
      "[workspace]\nmembers = [\"member\"]\n\n[workspace.dependencies]\nsister = {{ path = \"{path}\" }}\n"
    ),
  )
  .unwrap();
  std::fs::create_dir_all(checkout.join("member")).unwrap();
  std::fs::write(
    checkout.join("member/Cargo.toml"),
    "[package]\nname = \"member\"\n\n[dependencies]\nsister = { workspace = true }\n",
  )
  .unwrap();
}

#[test]
fn a_build_that_reads_a_missing_sibling_fails_before_anything_is_deployed() {
  let ground = ground();

  building_against(&ground, "../../sister/crates/service");

  let machine = Stand::default();
  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let miss = status_of(&lines, "builds-against:one").unwrap();

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(miss.status, Status::Failed);
  assert!(miss.detail.contains("../../sister/crates/service"), "{miss:?}");
  assert!(miss.detail.contains("Cargo.toml"), "{miss:?}");
  assert!(miss.next.contains("run the install again"), "{miss:?}");
  assert_eq!(
    status_of(&lines, "builds-against:two").unwrap().detail,
    "two builds against no repository outside its own checkout"
  );
  assert!(status_of(&lines, "deploy:one").is_none());

  // The sibling standing where the manifest names it is all the run was waiting for.
  std::fs::create_dir_all(ground.index.join("sister/crates/service")).unwrap();

  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let stands = status_of(&lines, "builds-against:one").unwrap();

  assert_eq!(stands.status, Status::Ok);
  assert_eq!(stands.detail, "every repository one builds against outside its own checkout stands");
  assert_eq!(outcome, Outcome::Waiting, "the run is back to asking the person for their value");
}

#[test]
fn a_workspace_inherited_sibling_is_asked_where_the_workspace_manifest_reads_it() {
  let ground = ground();

  building_against_through_the_workspace(&ground, "../../sister/crates/service");

  let machine = Stand::default();
  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let miss = status_of(&lines, "builds-against:one").unwrap();

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(miss.status, Status::Failed);
  // The path is named by the workspace manifest and looked for where that manifest reads it:
  // beside the repository, not below the member crate that only takes the entry.
  assert!(miss.detail.contains("../../sister/crates/service"), "{miss:?}");
  assert!(!miss.detail.contains("member/"), "{miss:?}");
  assert!(miss.next.contains("run the install again"), "{miss:?}");

  std::fs::create_dir_all(ground.index.join("sister/crates/service")).unwrap();

  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let stands = status_of(&lines, "builds-against:one").unwrap();

  assert_eq!(stands.status, Status::Ok);
  assert_eq!(outcome, Outcome::Waiting);
}

#[test]
fn a_first_release_that_did_not_go_live_says_what_its_deployment_ended_on() {
  let ground = ground();

  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let deploy_root = ground.index.join("services/one/deploy-root");

  std::fs::create_dir_all(&deploy_root).unwrap();
  std::fs::write(
    deploy_root.join("deploy-progress.json"),
    format!(
      "{{\"unit\":\"bmo-deploy-1\",\"pid\":7,\"commit\":\"{FIRST}\",\"startedAt\":0,\
       \"ending\":{{\"outcome\":\"failed\",\"at\":1,\
       \"why\":\"the build failed at cargo-release (exit 1): CPU lacks AVX support\"}}}}"
    ),
  )
  .unwrap();

  let machine = Stand {
    failed_deploy: true,
    ..Stand::default()
  };
  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let failed = status_of(&lines, "deploy:one").unwrap();

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(failed.status, Status::Failed);
  assert!(failed.detail.contains("its deployment ended failed"), "{failed:?}");
  assert!(failed.detail.contains("CPU lacks AVX support"), "{failed:?}");
  assert_eq!(failed.next, "journalctl --user -u bmo-deploy-1");
}

#[test]
fn a_failed_release_whose_deployment_left_no_record_says_only_that() {
  let ground = ground();

  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();

  let machine = Stand {
    failed_deploy: true,
    ..Stand::default()
  };
  let (_, lines) = run(&ground, &machine, solo(), false);
  let failed = status_of(&lines, "deploy:one").unwrap();

  assert_eq!(failed.status, Status::Failed);
  assert_eq!(failed.detail, "one's first release did not go live: no deployment record names it");
}

// Both repositories live, each release holding the declaration it was deployed from.
fn both_live(ground: &Ground, machine: &Stand) {
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();
  run(ground, machine, solo(), false);
  run(ground, machine, solo(), false);

  for name in ["one", "two"] {
    let checkout = ground.index.join("services").join(name);

    std::fs::copy(checkout.join("install.toml"), checkout.join("deploy-root/deploy/install.toml")).unwrap();
  }

  let _ = std::fs::remove_file(ground.index.join("services/one/restarted"));
  machine.deployments.borrow_mut().clear();
}

fn declare_more(ground: &Ground, name: &str, more: &str) {
  let file = ground.index.join("services").join(name).join("install.toml");
  let text = std::fs::read_to_string(&file).unwrap();

  std::fs::write(file, format!("{text}\n{more}")).unwrap();
}

const NEW_FILE: &str = r#"
[[token]]
name = "one.extra"
file = "env/one-extra.token"

[[settings]]
file = "env/extra.env"
text = "K={{token.one.extra}}\n"
"#;

const NEEDS_INPUT: &str = r#"
[[input]]
name = "two.key"
what = "A key the person holds"
file = "env/two-key"

[[settings]]
file = "env/two-key.env"
text = "K={{input.two.key}}\n"
"#;

fn upgrading() -> Mode {
  Mode::Upgrade { nightly: true }
}

#[test]
fn an_upgrade_writes_a_new_file_and_restarts_a_repository_at_its_target_already() {
  let ground = ground();
  let machine = Stand::default();

  both_live(&ground, &machine);
  declare_more(&ground, "one", NEW_FILE);

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);
  let printed: Vec<String> = lines.iter().map(Line::json).collect();
  let token = std::fs::read_to_string(ground.data_root.join("env/one-extra.token")).unwrap();

  assert_eq!(outcome, Outcome::Done, "{printed:#?}");
  assert_eq!(
    std::fs::read_to_string(ground.data_root.join("env/extra.env")).unwrap(),
    format!("K={token}")
  );
  assert!(ground.index.join("services/one/restarted").exists(), "{printed:#?}");
  assert!(machine.deployments.borrow().is_empty());
}

#[test]
fn an_upgrade_rewrites_an_absent_file_of_an_unchanged_repository_and_restarts_it() {
  let ground = ground();
  let machine = Stand::default();

  both_live(&ground, &machine);

  let file = ground.data_root.join("env/console.env");

  std::fs::remove_file(&file).unwrap();

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert!(file.exists());
  assert!(ground.index.join("services/one/restarted").exists(), "{lines:?}");
  assert!(machine.deployments.borrow().is_empty());
}

#[test]
fn an_upgrade_missing_an_input_deploys_nothing_unless_its_repository_is_held() {
  let ground = ground();
  let machine = Stand::default();

  both_live(&ground, &machine);
  declare_more(&ground, "one", NEW_FILE);
  declare_more(&ground, "two", NEEDS_INPUT);
  *machine.origin_main.borrow_mut() = "1111111111111111".to_owned();

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Failed);
  assert!(machine.deployments.borrow().is_empty());
  assert!(!ground.data_root.join("env/extra.env").exists());
  assert!(lines.iter().any(|line| line.detail.contains("bmo install --set two.key")), "{lines:?}");

  let held = Mode::Hold {
    repository: "two".to_owned(),
    held: true,
  };

  run(&ground, &machine, held, false);

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!(machine.deployments.borrow().len(), 1);
  // Redeployed with no binary of its own changed as far as the upgrade knows, so it is restarted onto its file.
  assert!(ground.index.join("services/one/restarted").exists());
}

// The repository's declaration with more at its end, and the machine lacking `tool`.
fn declaring(ground: &Ground, name: &str, more: &str) {
  let declaration = ground.index.join("services").join(name).join("install.toml");
  let text = std::fs::read_to_string(&declaration).unwrap();

  std::fs::write(declaration, format!("{text}{more}")).unwrap();
}

// `two` left for later where it must be: its declaration allows it and `more` stands at its end.
fn two_later(ground: &Ground, more: &str) {
  declaring(ground, "two", more);

  let declaration = ground.index.join("services/two/install.toml");
  let text = std::fs::read_to_string(&declaration).unwrap();

  std::fs::write(declaration, text.replacen("install = 1\n", "install = 1\nlater = true\n", 1)).unwrap();
}

fn lacking(program: &str) -> Stand {
  Stand {
    missing: [program.to_owned()].into(),
    ..Stand::default()
  }
}

fn answered(ground: &Ground) {
  std::fs::create_dir_all(ground.data_root.join("env")).unwrap();
  std::fs::write(ground.data_root.join("env/one-owner"), "owner\n").unwrap();
  std::fs::write(ground.data_root.join("env/two.minted"), "minted\n").unwrap();
}

fn state(ground: &Ground) -> String {
  std::fs::read_to_string(ground.data_root.join(STATE_FILE)).unwrap()
}

#[test]
fn an_optional_program_missing_rests_its_feature_and_says_what_brings_it() {
  let ground = ground();

  declaring(
    &ground,
    "one",
    "\n[[needs]]\nprogram = \"office\"\nname = \"an office suite\"\noptional = true\nmend = \"apt install office\"\nwhat = \"office files are opened\"\n",
  );
  answered(&ground);

  let (outcome, lines) = run(&ground, &lacking("office"), solo(), false);
  let rests = status_of(&lines, "needs:an office suite").unwrap();

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!(rests.status, Status::Ok);
  assert!(rests.detail.contains("office files are opened"), "{rests:?}");
  assert_eq!(rests.next, "apt install office");
}

#[test]
fn a_required_program_missing_names_what_brings_it_never_its_check() {
  let ground = ground();

  declaring(
    &ground,
    "one",
    "\n[[needs]]\ncheck = \"false\"\nname = \"the thing\"\nwhat = \"get the thing\"\n",
  );

  let (_, lines) = run(&ground, &Stand::default(), solo(), false);
  let missing = status_of(&lines, "needs:the thing").unwrap();

  assert_eq!(missing.status, Status::Failed);
  assert_eq!(missing.next, "get the thing");
}

#[test]
fn a_program_with_a_get_command_is_brought_by_the_install_and_asked_again() {
  let ground = ground();

  declaring(
    &ground,
    "one",
    "\n[[needs]]\ncheck = \"test -f \\\"$BMO_DATA_DIR/got\\\"\"\nname = \"the tool\"\nget = \"mkdir -p \\\"$BMO_DATA_DIR\\\" && touch \\\"$BMO_DATA_DIR/got\\\"\"\nwhat = \"a tool\"\n",
  );

  let (_, lines) = run(&ground, &Stand::default(), solo(), false);

  assert_eq!(status_of(&lines, "needs:the tool").unwrap().status, Status::Ok, "{lines:?}");
  assert!(ground.data_root.join("got").exists());
}

#[test]
fn a_program_in_the_account_s_own_folder_is_found() {
  let ground = ground();
  let bin = ground.home.join(".local/bin");

  std::fs::create_dir_all(&bin).unwrap();
  std::fs::write(bin.join("only-here"), "#!/bin/sh\n").unwrap();
  std::fs::set_permissions(bin.join("only-here"), std::os::unix::fs::PermissionsExt::from_mode(0o755))
    .unwrap();
  declaring(
    &ground,
    "one",
    "\n[[needs]]\ncheck = \"command -v only-here\"\nname = \"own\"\nwhat = \"own\"\n",
  );

  let (_, lines) = run(&ground, &Stand::default(), solo(), false);

  assert_eq!(status_of(&lines, "needs:own").unwrap().status, Status::Ok, "{lines:?}");

  let path = [("PATH".to_owned(), format!("{}:/usr/bin:/bin", bin.display()))];
  let host = bmo_testbed_install::Host::new("", "");

  assert!(Machine::has_program(&host, "only-here", &path));
}

#[test]
fn a_value_its_pattern_refuses_is_asked_again_until_its_repository_is_live() {
  let ground = ground();
  let machine = Stand::default();
  let pattern = |ground: &Ground| {
    let declaration = ground.index.join("services/one/install.toml");
    let text = std::fs::read_to_string(&declaration).unwrap();
    let ruled = text.replacen(
      "file = \"env/one-owner\"\n",
      "file = \"env/one-owner\"\npattern = \".{8,}\"\nrule = \"eight characters or more\"\n",
      1,
    );

    std::fs::write(declaration, ruled).unwrap();
  };

  answered(&ground);
  assert_eq!(run(&ground, &machine, solo(), false).0, Outcome::Done);
  pattern(&ground);

  // The live repository's kept value is left alone.
  assert_eq!(run(&ground, &machine, solo(), false).0, Outcome::Done);

  std::fs::remove_file(ground.index.join("services/one/deploy-root/deploy")).unwrap();

  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let asked = status_of(&lines, "input:one.owner").unwrap();

  assert_eq!(outcome, Outcome::Waiting);
  assert!(asked.detail.contains("eight characters or more"), "{asked:?}");
  assert_eq!(asked.later, None);
}

#[test]
fn a_repository_lacking_a_required_program_leaves_itself_until_it_is_added() {
  let ground = ground();

  two_later(
    &ground,
    "\n[[needs]]\nprogram = \"gpu\"\nmend = \"apt install gpu\"\nwhat = \"a card\"\n",
  );
  answered(&ground);

  let machine = lacking("gpu");
  let (outcome, lines) = run(&ground, &machine, solo(), false);
  let left = status_of(&lines, "later:two").unwrap();

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!(left.next, "apt install gpu; then bmo extension add two");
  assert_eq!(*machine.deployed.borrow(), ["one"]);
  assert!(status_of(&lines, "verify:two:hello").is_none());
  assert!(state(&ground).contains("left"));
  let features = std::fs::read_to_string(ground.data_root.join("env/console-features.toml")).unwrap();
  assert!(features.contains("study = false"), "{features}");

  // Named again, the preset keeps it left, still says what brings the program, and the status passes it over.
  let (_, lines) = run(&ground, &machine, solo(), false);

  assert_eq!(
    status_of(&lines, "later:two").unwrap().next,
    "apt install gpu; then bmo extension add two"
  );

  let (_, lines) = run(&ground, &Stand::default(), solo(), false);

  assert_eq!(status_of(&lines, "later:two").unwrap().next, "bmo extension add two");
  assert!(status_of(&lines, "deploy:two").is_none());
  assert!(status_of(&run(&ground, &machine, Mode::Status, false).1, "status:two").is_none());

  // Added while the program is still missing it fails, and is not quietly left again.
  let (outcome, lines) = run(&ground, &machine, Mode::Add("two".to_owned()), false);

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(status_of(&lines, "needs:gpu").unwrap().status, Status::Failed);

  let (outcome, _) = run(&ground, &Stand::default(), Mode::Add("two".to_owned()), false);

  assert_eq!(outcome, Outcome::Done);
  assert!(!state(&ground).contains("left"));
}

#[test]
fn a_program_a_repository_that_stays_needs_too_stops_the_run() {
  let ground = ground();
  let need = "\n[[needs]]\nprogram = \"gpu\"\nwhat = \"a card\"\n";

  declaring(&ground, "one", need);
  two_later(&ground, need);
  answered(&ground);

  let (outcome, lines) = run(&ground, &lacking("gpu"), solo(), false);

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(status_of(&lines, "needs:gpu").unwrap().status, Status::Failed);
  assert!(status_of(&lines, "later:two").is_none());
}

#[test]
fn a_missing_value_offers_to_leave_its_repository_and_a_live_one_is_not_left() {
  let ground = ground();
  let machine = Stand::default();

  two_later(&ground, "\n[[input]]\nname = \"two.key\"\nwhat = \"A key\"\nfile = \"env/two.key\"\n");
  answered(&ground);

  let (outcome, lines) = run(&ground, &machine, solo(), false);

  assert_eq!(outcome, Outcome::Waiting);
  assert_eq!(status_of(&lines, "input:two.key").unwrap().later.as_deref(), Some("two"));

  assert_eq!(run(&ground, &machine, Mode::Later("two".to_owned()), false).0, Outcome::Done);
  assert_eq!(run(&ground, &machine, solo(), false).0, Outcome::Done);
  assert_eq!(*machine.deployed.borrow(), ["one"]);

  // `one` does not say it may be left, and is live besides.
  let refused = |ground: &Ground, name: &str| {
    matches!(run(ground, &machine, Mode::Later(name.to_owned()), false).0, Outcome::Refused(_))
  };

  assert!(refused(&ground, "one"));
  std::fs::write(ground.data_root.join("env/two.key"), "key\n").unwrap();
  assert_eq!(run(&ground, &machine, Mode::Add("two".to_owned()), false).0, Outcome::Done);
  assert!(refused(&ground, "two"));
}

#[test]
fn an_optional_check_that_fails_rests_and_a_silent_failure_says_where_to_look() {
  let ground = ground();

  declaring(
    &ground,
    "two",
    "\n[[verify]]\nid = \"proxy\"\nrun = \"exit 7\"\nwhat = \"the proxy answers\"\noptional = true\nmend = \"start the proxy\"\n",
  );
  answered(&ground);

  let (outcome, lines) = run(&ground, &Stand::default(), solo(), false);
  let rests = status_of(&lines, "verify:two:proxy").unwrap();

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!((rests.status, rests.next.as_str()), (Status::Ok, "start the proxy"));
  assert!(rests.detail.contains("code 7"), "{rests:?}");
  assert!(rests.detail.contains("journalctl"), "{rests:?}");
}

fn failed<'a>(lines: &'a [Line], step: &str) -> Vec<&'a Line> {
  lines.iter().filter(|line| line.step == step && line.status == Status::Failed).collect()
}

fn pair(one: &str, other: &str) -> BTreeMap<String, String> {
  [(one.to_owned(), other.to_owned())].into()
}

#[test]
fn a_repository_that_waits_for_a_later_one_goes_live_in_the_same_run() {
  let ground = ground();
  let machine = Stand {
    waits: pair("one", "two"),
    ..Stand::default()
  };

  // `two` goes live before the file its settings wait for stands, so it is restarted onto them.
  let declaration = ground.index.join("services/two/install.toml");
  let text = std::fs::read_to_string(&declaration).unwrap();

  std::fs::write(declaration, text.replacen("install = 1\n", "install = 1\nrestart = \"true\"\n", 1))
    .unwrap();
  answered(&ground);

  let (outcome, lines) = run(&ground, &machine, solo(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!(*machine.tries.borrow(), ["one", "two", "one"]);
  assert!(failed(&lines, "deploy:one").is_empty(), "{lines:?}");

  // The upgrade's releases wait on each other the same way.
  *machine.origin_main.borrow_mut() = "1111111111111111".to_owned();
  machine.tries.borrow_mut().clear();

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!(*machine.tries.borrow(), ["one", "two", "one"]);
}

// A third repository in the preset, declared as `declaration` says.
fn three(ground: &Ground, declaration: &str) {
  let presets = PRESETS.replace("units = [\"one\", \"two\"]", "units = [\"one\", \"two\", \"three\"]").replace(
    "[preset.solo]",
    "[[repository]]\nname = \"three\"\nfolder = \"services/three\"\nurl = \"https://example.invalid/three.git\"\n\n[preset.solo]",
  );
  let checkout = ground.index.join("services/three");

  std::fs::write(ground.index.join("presets.toml"), presets).unwrap();
  std::fs::create_dir_all(checkout.join(".git")).unwrap();
  std::fs::write(checkout.join("install.toml"), declaration).unwrap();
  std::fs::write(checkout.join("testbed.toml"), testbed(&checkout)).unwrap();
}

#[test]
fn a_repository_that_never_comes_up_is_tried_once_more_and_said_once_after_the_others() {
  let ground = ground();
  let machine = Stand {
    broken: ["one".to_owned()].into(),
    ..Stand::default()
  };

  three(&ground, "install = 1\n");
  answered(&ground);

  let (outcome, lines) = run(&ground, &machine, solo(), false);

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(*machine.tries.borrow(), ["one", "two", "three", "one"]);
  assert_eq!(failed(&lines, "deploy:one").len(), 1, "{lines:?}");
  assert_eq!(status_of(&lines, "deploy:three").unwrap().status, Status::Ok);
}

#[test]
fn an_after_step_that_passes_on_a_later_try_brings_those_that_waited_for_it() {
  let ground = ground();
  let told = ground.data_root.join("told");
  let machine = Stand {
    needs: [("one".to_owned(), told.clone())].into(),
    ..Stand::default()
  };

  three(&ground, "install = 1\n");
  declaring(
    &ground,
    "two",
    &format!(
      "\n[[after]]\nid = \"tell\"\nrun = \"test -f {0} && touch {1}\"\ndone = \"test -f {1}\"\n",
      ground.index.join("services/three/deploy-root/deployed.json").display(),
      told.display()
    ),
  );
  answered(&ground);

  let (outcome, lines) = run(&ground, &machine, solo(), false);

  assert!(failed(&lines, "deploy:one").is_empty(), "{outcome:?} {lines:?}");
  assert_eq!(*machine.tries.borrow(), ["one", "two", "three", "one", "one"]);
}

#[test]
fn a_live_repository_s_new_setting_may_name_a_token_of_one_taken_in() {
  let ground = ground();
  let machine = Stand::default();

  only_one_live(&ground, &machine);
  declaring(&ground, "two", "\n[[token]]\nname = \"two.new\"\nfile = \"env/two-new.token\"\n");
  declare_more(
    &ground,
    "one",
    "[[settings]]\nfile = \"env/uses-two.env\"\ntext = \"K={{token.two.new}}\\n\"\n",
  );

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert!(ground.data_root.join("env/uses-two.env").exists());
}

#[test]
fn a_release_that_never_passed_its_health_is_deployed_again_though_it_is_at_the_target() {
  let ground = ground();
  let machine = Stand::default();

  both_live(&ground, &machine);

  let owed = serde_json::json!({ "commit": FIRST, "healthy": false, "steps": [] });

  std::fs::write(ground.index.join("services/one/deploy-root/deploy-owed.json"), owed.to_string()).unwrap();

  let (_, lines) = run(&ground, &machine, Mode::Status, false);

  assert_eq!(status_of(&lines, "status:one").unwrap().status, Status::Failed, "{lines:?}");
  assert_eq!(status_of(&lines, "status:two").unwrap().status, Status::Ok);

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!(*machine.deployments.borrow(), [("one".to_owned(), FIRST.to_owned())]);
}

#[test]
fn an_owed_step_is_run_again_once_another_repository_went_live_and_said_where_it_stays() {
  let ground = ground();
  let mut machine = Stand {
    owes: pair("one", "two"),
    ..Stand::default()
  };
  let channel = channel(&ground);
  let install = |machine: &Stand, mode: Mode| {
    let mut asked = ask(&ground, mode, false);

    asked.index = None;
    asked.prefix = ground.data_root.join("install/index");
    asked.artifacts = Some(channel.display().to_string());

    let mut lines = Vec::new();
    let mut say = |line: &Line| lines.push(line.clone());
    let outcome = Install::new(asked, machine, &mut say).run();

    (outcome, lines)
  };

  std::fs::remove_dir_all(ground.index.join("services")).unwrap();
  answered(&ground);

  let (outcome, lines) = install(&machine, solo());

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!(status_of(&lines, "owed:one").unwrap().status, Status::Ok);

  // A step that stays owed fails the run and the status.
  machine.owes = pair("one", "nobody");

  let owed = serde_json::json!({ "commit": "c0ffeeone", "healthy": true, "steps": ["tell"] });
  let root = ground.data_root.join("install/index/services/one/deploy-root");

  std::fs::write(root.join("deploy-owed.json"), owed.to_string()).unwrap();

  let (outcome, lines) = install(&machine, Mode::Upgrade { nightly: true });

  assert_eq!(outcome, Outcome::Failed);
  assert_eq!(failed(&lines, "owed:one").len(), 1, "{lines:?}");
  assert_eq!(
    status_of(&install(&machine, Mode::Status).1, "status:one").unwrap().status,
    Status::Failed
  );
}

// Both live, then `two` taken off as though it had never gone live.
fn only_one_live(ground: &Ground, machine: &Stand) {
  both_live(ground, machine);
  std::fs::remove_dir_all(ground.index.join("services/two/deploy-root")).unwrap();
}

#[test]
fn an_upgrade_takes_in_a_repository_never_live_which_another_waits_for() {
  let ground = ground();
  let mut machine = Stand::default();

  only_one_live(&ground, &machine);
  *machine.origin_main.borrow_mut() = "1111111111111111".to_owned();
  machine.waits = pair("one", "two");

  // Its after-step fails the first time, and the run after runs it.
  let there = ground.data_root.join("there");

  declaring(
    &ground,
    "two",
    &format!(
      "\n[[after]]\nid = \"told\"\nrun = \"test -f {0} && touch told\"\ndone = \"test -f told\"\n",
      there.display()
    ),
  );

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Failed, "{lines:?}");
  assert_eq!(failed(&lines, "after:two:told").len(), 1, "{lines:?}");
  assert!(failed(&lines, "deploy:one").is_empty(), "{lines:?}");

  std::fs::write(there, "").unwrap();

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert!(ground.index.join("services/two/told").exists());
}

#[test]
fn an_upgrade_leaves_a_repository_never_live_that_lacks_a_value() {
  let ground = ground();
  let machine = Stand::default();

  only_one_live(&ground, &machine);
  declare_more(&ground, "two", NEEDS_INPUT);

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert_eq!(status_of(&lines, "deploy:two").unwrap().status, Status::Ok);
  assert!(!ground.index.join("services/two/deploy-root").exists());
}

#[test]
fn an_upgrade_runs_the_after_step_an_install_stopped_at() {
  let ground = ground();
  let machine = Stand::default();

  both_live(&ground, &machine);
  std::fs::remove_file(ground.index.join("services/one/account")).unwrap();

  let (outcome, lines) = run(&ground, &machine, upgrading(), false);

  assert_eq!(outcome, Outcome::Done, "{lines:?}");
  assert!(ground.index.join("services/one/account").exists(), "{lines:?}");
  assert!(machine.deployments.borrow().is_empty());
}
