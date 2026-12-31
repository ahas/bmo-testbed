//! The package's guided install (docs/artifacts.md, 「The guided install」), run from a copy of its scripts whose
//! package folder is the test's own, with a stand-in testbed and stand-ins for every program that reaches the
//! machine, so nothing is installed.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::stand::{install, testbed};

// Says one value is waited for, and keeps every call with what a `--set` was given.
const TESTBED: &str = r#"#!/bin/sh
echo "$*" >> "$HOME/calls"
case "$*" in
  *"--set "*) cat > "$HOME/given" ;;
  *)
    printf '%s\n' '{"step":"input:one.owner","status":"needs-input","detail":"The owner","next":"bmo install --set one.owner","later":"one"}'
    printf '%s\n' '{"step":"done","status":"needs-input","detail":"waiting","next":""}'
    exit 3
    ;;
esac
"#;

// Each program the scripts reach the machine with, and what its stand-in does.
const STAND_INS: [(&str, &str); 12] = [
  ("sudo", "exit 99"),
  ("apt-get", "exit 99"),
  ("systemctl", "exit 99"),
  ("curl", "exit 22"),
  ("pipx", "exit 99"),
  ("redis-server", "echo 'Redis server v=7.0.0'"),
  ("redis-cli", "echo PONG"),
  ("pg_isready", "exit 0"),
  ("psql", "exit 0"),
  ("loginctl", "echo yes"),
  ("litellm", "exit 0"),
  ("claude", "exit 0"),
];

struct Package {
  dir: tempfile::TempDir,
}

impl Package {
  fn new() -> Self {
    let dir = tempfile::tempdir().unwrap();
    let [package, stubs, channel, data] =
      ["package", "stubs", "channel", "data"].map(|name| dir.path().join(name));

    for folder in [&package, &stubs, &channel, &data] {
      std::fs::create_dir_all(folder).unwrap();
    }

    for (name, script) in STAND_INS {
      install(&format!("#!/bin/sh\n{script}\n"), &stubs.join(name));
    }

    install(TESTBED, &package.join("bmo-testbed"));
    std::fs::write(channel.join("presets.toml"), "presets = 1\n[preset.all-in-one]\nsummary = \"x\"\n")
      .unwrap();

    for script in ["bmo", "bmo-install"] {
      let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging").join(script);
      let text = std::fs::read_to_string(source)
        .unwrap()
        .replace("/usr/lib/bmo", &package.to_string_lossy())
        // The browser stands, whatever this machine holds.
        .replace("/usr/bin/google-chrome", "/bin/sh");

      install(&text, &package.join(script));
    }

    Self { dir }
  }

  fn path(&self, name: &str) -> PathBuf {
    self.dir.path().join(name)
  }

  // The script run with the input piped to it: its exit code and everything it said.
  fn run(&self, script: &str, args: &[&str], input: &str) -> (i32, String) {
    // The system's folders alone beside the stand-ins, so no program of the account's own is reached.
    let path = format!("{}:/usr/bin:/bin", self.path("stubs").display());
    let mut child = Command::new("sh")
      .arg(self.path("package").join(script))
      .args(args)
      .env("HOME", self.dir.path())
      .env("BMO_DATA_DIR", self.path("data"))
      .env("BMO_CHANNEL", self.path("channel"))
      .env("PATH", path)
      .env("LANG", "C")
      .env_remove("LC_ALL")
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .spawn()
      .unwrap();

    // A script that stops before reading leaves the pipe closed.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());

    let out = child.wait_with_output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));

    (out.status.code().unwrap_or(-1), said)
  }

  fn calls(&self) -> String {
    std::fs::read_to_string(self.path("calls")).unwrap_or_default()
  }
}

#[test]
fn an_input_that_ends_says_which_answer_is_waited_for() {
  let package = Package::new();
  let (code, said) = package.run("bmo-install", &[], "");

  assert_eq!(code, 3, "{said}");
  assert!(said.contains("waits for which install"), "{said}");
  assert_eq!(package.calls(), "");
}

#[test]
fn lines_left_in_a_pipe_are_never_taken_as_values() {
  let package = Package::new();
  let (code, said) = package.run("bmo-install", &[], "1\n1\nleftover\n");

  assert_eq!(code, 3, "{said}");
  assert!(said.contains("bmo install --set one.owner"), "{said}");
  assert!(said.contains("bmo install --later one"), "{said}");
  assert!(!package.calls().contains("--set"), "{}", package.calls());

  // The command it prints reaches the verb, with the value from standard input, before `bmo` stands.
  let (code, said) = package.run("bmo", &["install", "--set", "one.owner"], "owner\n");

  assert_eq!(code, 0, "{said}");
  assert!(package.calls().contains("install --set one.owner --from"), "{}", package.calls());
  assert_eq!(std::fs::read_to_string(package.path("given")).unwrap(), "owner\n");
}

#[test]
fn a_program_the_script_cannot_bring_names_where_it_stopped() {
  let package = Package::new();

  std::fs::remove_file(package.path("stubs").join("litellm")).unwrap();

  let (code, said) = package.run("bmo-install", &[], "");

  assert_eq!(code, 99, "{said}");
  assert!(said.contains("stopped at: installing LiteLLM's proxy"), "{said}");
  assert!(said.contains("bmo install"), "{said}");
}

// The verb those commands reach, outside an index: it reads the channel the install came from, and keeps nothing
// of a value its declaration refuses.
#[test]
fn a_value_set_from_any_folder_is_judged_by_its_declaration() {
  let dir = tempfile::tempdir().unwrap();
  let [channel, data, elsewhere] = ["channel", "data", "elsewhere"].map(|name| dir.path().join(name));
  let checkout = data.join("install/index/one");

  for folder in [&channel, &checkout, &elsewhere] {
    std::fs::create_dir_all(folder).unwrap();
  }

  std::fs::write(
    channel.join("presets.toml"),
    "presets = 1\n[[repository]]\nname = \"one\"\nfolder = \"one\"\nurl = \"x\"\n",
  )
  .unwrap();
  std::fs::write(data.join("install/channel"), channel.to_string_lossy().as_bytes()).unwrap();
  std::fs::write(
    checkout.join("install.toml"),
    "install = 1\n[[input]]\nname = \"one.owner\"\nwhat = \"The owner\"\nfile = \"env/one-owner\"\n\
     pattern = \".{8,}\"\nrule = \"eight characters or more\"\n",
  )
  .unwrap();

  let set = |value: &str| {
    let mut child = testbed(&elsewhere, &data, &["install", "--set", "one.owner", "--data-root"])
      .arg(&data)
      .env("HOME", dir.path())
      .env_remove("BMO_INDEX")
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .spawn()
      .unwrap();

    child.stdin.take().unwrap().write_all(value.as_bytes()).unwrap();

    let out = child.wait_with_output().unwrap();

    (out.status.code(), String::from_utf8_lossy(&out.stderr).into_owned())
  };

  for refused in ["\n", "short\n"] {
    let (code, said) = set(refused);

    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("eight characters or more"), "{said}");
    assert!(!data.join("env/one-owner").exists());
  }

  assert_eq!(set("long enough\n").0, Some(0));
  assert_eq!(std::fs::read_to_string(data.join("env/one-owner")).unwrap(), "long enough\n");
}
