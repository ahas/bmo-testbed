//! What would go up to the runners, checked before it is pushed.

use bmo_testbed_cli::placement::runners::{Screen, Uploaded, snapshot};

use super::runners_snapshot::published;
use crate::stand::git;

// "a finding keeps the run here, and names the place and the kind, never what was found"
#[test]
fn a_secret_personal_data_or_a_listed_name_clears_nothing_and_is_not_said() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let names = dir.path().join("names");

  std::fs::write(&names, "# held\n\nZeph[y]rine => a name\n[private]\nplain\n").unwrap();

  let screen = Screen::reading(Some(&names)).unwrap();
  // Put together here, so this file holds none of them.
  let token = format!("ghp_{}", "a1B2".repeat(9));
  let home = format!("/{}/{}/notes", "home", "quillon");
  let held = [
    ("file.txt", format!("key {token}\n").into_bytes(), token.clone()),
    ("file.txt", format!("see {home}\n").into_bytes(), "quillon".to_owned()),
    ("file.txt", b"for zephyrine\n".to_vec(), "zephyrine".to_owned()),
    ("zephyrine.txt", b"plain\n".to_vec(), "zephyrine".to_owned()),
    ("image.bin", vec![0, 159, 146, 150], "\u{0}".to_owned()),
  ];

  for (path, content, value) in held {
    std::fs::write(work.join(path), content).unwrap();

    let made = snapshot(&work, &remote.to_string_lossy()).unwrap();
    let findings = screen.clear(made, &[], None, &[]).unwrap_err().join("\n");

    assert!(!findings.to_lowercase().contains(&value), "{path}: {findings}");
    std::fs::remove_file(work.join(path)).unwrap();
  }

  let made = snapshot(&work, &remote.to_string_lossy()).unwrap();
  let findings = screen.clear(made, &[], None, &[("the command", &token)]).unwrap_err().join("\n");

  assert!(findings.contains("the command:1:") && !findings.contains(&token), "{findings}");

  std::fs::write(work.join("lines.txt"), "plain\nfor zephyrine\n").unwrap();

  let made = snapshot(&work, &remote.to_string_lossy()).unwrap();

  assert_eq!(screen.clear(made, &[], None, &[]).unwrap_err(), ["lines.txt:2: a listed name"]);
  assert!(Screen::reading(Some(&dir.path().join("absent"))).is_err());

  std::fs::write(&names, "one(\n").unwrap();
  assert!(Screen::reading(Some(&names)).is_err());
}

// "a cleared commit stands under a ref that is no branch while the run lasts"
#[test]
fn a_cleared_commit_is_held_under_its_own_ref_until_it_is_let_go() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let to = remote.to_string_lossy().into_owned();
  let held = || git(&remote, &["for-each-ref", "--format=%(objectname)", "refs/bmo-bench"]);
  let screen = Screen::reading(None).unwrap();
  let clean = screen.clear(snapshot(&work, &to).unwrap(), &[], None, &[]).unwrap();

  assert!(Uploaded::of(&clean, &to).unwrap().is_none(), "main holds it already");

  std::fs::write(work.join("open.txt"), "open\n").unwrap();

  let made = snapshot(&work, &to).unwrap();
  let commit = made.commit.clone();
  let cleared = screen.clear(made, &[], None, &[]).unwrap();
  let uploaded = Uploaded::of(&cleared, &to).unwrap().unwrap();

  assert_eq!(held(), commit);
  drop(uploaded);
  assert_eq!(held(), "");
}

// "a line the public version of a file holds is public already"
#[test]
fn a_changed_file_is_read_in_the_lines_it_adds() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let to = remote.to_string_lossy().into_owned();
  let token = format!("ghp_{}", "a1B2".repeat(9));
  let digest = "0f".repeat(32);
  let begin = format!("-----BEGIN {} KEY-----", "PRIVATE");

  std::fs::write(work.join("fixture.txt"), format!("{token}\nfirst\n")).unwrap();
  std::fs::write(work.join("Cargo.lock"), "first\n").unwrap();
  std::fs::write(work.join("key.txt"), format!("{begin}\n")).unwrap();
  git(&work, &["add", "."]);
  git(&work, &["commit", "-q", "-m", "public"]);
  git(&work, &["push", "-q", "origin", "main"]);

  let screen = Screen::reading(None).unwrap();
  let found = |path: &str, text: String| {
    let before = std::fs::read(work.join(path)).unwrap();

    std::fs::write(work.join(path), text).unwrap();

    let cleared = screen.clear(snapshot(&work, &to).unwrap(), &[], None, &[]);

    std::fs::write(work.join(path), before).unwrap();
    cleared.err().unwrap_or_default().join("\n")
  };

  assert_eq!(found("fixture.txt", format!("{token}\nsecond\n")), "");
  assert_eq!(found("Cargo.lock", format!("first\nchecksum = \"{digest}\"\n")), "");

  for (path, text) in [
    ("fixture.txt", format!("{token}\nfirst\nagain {token}\n")),
    ("Cargo.lock", format!("first\n{token}\n")),
    ("fixture.txt", format!("{token}\nfirst\n{digest}\n")),
    ("key.txt", format!("{begin}\nbody\n")),
  ] {
    let said = found(path, text);

    assert!(said.contains(&format!("{path}:")) && !said.contains(&token), "{path}: {said}");
  }
}

// What `files`, each a path and its text, come to when they are added to what main holds.
fn screened(files: &[(String, String)]) -> Vec<String> {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());

  for (path, text) in files {
    std::fs::write(work.join(path), text).unwrap();
  }

  let made = snapshot(&work, &remote.to_string_lossy()).unwrap();

  Screen::reading(None).unwrap().clear(made, &[], None, &[]).err().unwrap_or_default()
}

// Made-up values, the same on every run.
struct Made(u64);

impl Made {
  fn of(&mut self, letters: &str, count: usize) -> String {
    let letters: Vec<char> = letters.chars().collect();

    (0..count)
      .map(|_| {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        letters[(self.0 % letters.len() as u64) as usize]
      })
      .collect()
  }
}

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const HEX: &str = "0123456789abcdef";

// Ordinary code a value of each name is taken from, `{n}` standing for the name.
const CODE: &[&str] = &[
  "import { loadSettings, config } from \"./settings\";\nconst {n} = loadSettings(config);\n",
  "function run(incomingValue: string) {\n  const {n} = incomingValue;\n}\n",
  "import type { CredentialStore } from \"./store\";\ninterface Options {\n  {n}: CredentialStore;\n}\n",
  "const previousValue = read(fallbackValue);\nconst {n} = previousValue ? previousValue : fallbackValue;\n",
  "use crate::signing::SigningMaterial;\nfn f(raw_bytes: &[u8]) {\n  let {n} = SigningMaterial::from_bytes(raw_bytes);\n}\n",
  "const {n} = `${prefix}.${suffix}`;\nbuild(prefix, suffix);\n",
  "def load_value(source):\n    return source\n\n{n} = load_value(defaults)\n",
  "const previousValue = read(fallbackValue);\nconst {n} = previousValue ||\n  fallbackValue;\n",
  "const previousValue = read(fallbackValue);\nconst {n}: Held<Value> = previousValue\n</script>\n",
  "show(item);\n<Row\n  {n}={item.identifier}\n/>\nshow(item);\n",
  "def load_value(source):\n    return source\n\nif ready:\n    {n} = load_value(defaults)\nelse:\n    fail(\"missing-credentials\")\n",
  "# Überschrift — café\nfrom store import (read_value)\r\n{n} = read_value(defaults)\r\nread_value(1)\r\n",
];

// "a value of names the file uses elsewhere is code and keeps no run here"
#[test]
fn plain_code_under_a_secrets_name_goes_up() {
  let mut files: Vec<(String, String)> = ["api_key", "token", "PASSWORD"]
    .iter()
    .flat_map(|name| {
      CODE
        .iter()
        .enumerate()
        .map(move |(at, code)| (format!("{name}{at}.txt"), code.replace("{n}", name)))
    })
    .collect();
  let name = "key";

  files.push((
    "bound.vue".into(),
    format!(
      "<template>\n  <Row v-for=\"item in items\" :{name}=\"item.identifier\" />\n</template>\n<script setup>\nshow(item);\n</script>\n"
    ),
  ));
  files.push((
    "path.rs".into(),
    format!(
      "fn lifetime_of(session: u32) {{}}\nfn f() {{\n  let lifetime = {name}::lifetime_of(session);\n}}\n"
    ),
  ));
  // A phrase whose first word the file uses as a name reads as code does, and goes up: what the reading is.
  files.push(("phrase.js".into(), format!("correct(1);\nconst {name} = correct.horse.battery;\n")));

  assert_eq!(screened(&files), Vec::<String>::new());
}

// "a line the public version holds may prove the code of an added one"
#[test]
fn a_public_line_proves_an_added_one() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let to = remote.to_string_lossy().into_owned();
  let before = "function loadSettings() {}\n";
  let name = "token";

  std::fs::write(work.join("a.js"), before).unwrap();
  git(&work, &["add", "."]);
  git(&work, &["commit", "-q", "-m", "public"]);
  git(&work, &["push", "-q", "origin", "main"]);
  std::fs::write(work.join("a.js"), format!("{before}const {name} = loadSettings();\n")).unwrap();

  let made = snapshot(&work, &to).unwrap();

  Screen::reading(None).unwrap().clear(made, &[], None, &[]).unwrap();
}

// Each file is kept here, named with its line, and its value is not said.
fn caught(files: &[(String, String, String)]) {
  let added: Vec<(String, String)> =
    files.iter().map(|(path, text, _)| (path.clone(), text.clone())).collect();
  let findings = screened(&added);
  let said = findings.join("\n");

  for (path, text, value) in files {
    let line = 1 + text[..text.rfind(value.as_str()).unwrap()].matches('\n').count();
    let place = format!("{path}:{line}: a secret shape");

    assert!(findings.iter().any(|one| one.starts_with(&place)), "{place} missing for:\n{text}");
    assert!(!said.contains(value.as_str()), "{path} says its value");
  }
}

// "a made-up secret of every shape keeps the run here"
#[test]
fn a_secret_of_every_shape_is_kept_here() {
  let mut made = Made(0x5982);
  let marks = (':', '@', "PRIVATE");
  let samples = [
    ("pem-private-key", format!("-----BEGIN {} KEY-----", marks.2), String::new()),
    (
      "jwt",
      format!("eyJ{}.eyJ{}.{}", made.of(LETTERS, 12), made.of(LETTERS, 12), made.of(LETTERS, 20)),
      String::new(),
    ),
    ("sk-key", format!("sk-{}", made.of(LETTERS, 32)), String::new()),
    ("github-token", format!("ghp_{}", made.of(LETTERS, 36)), String::new()),
    ("slack-token", format!("xoxb-{}", made.of(LETTERS, 24)), String::new()),
    (
      "aws-access-key",
      format!("AKIA{}", made.of("ABCDEFGHJKLMNPQRSTUVWXYZ234567", 16)),
      String::new(),
    ),
    ("google-api-key", format!("AIza{}", made.of(LETTERS, 35)), String::new()),
    ("hf-token", format!("hf_{}", made.of(LETTERS, 34)), String::new()),
    ("telegram-bot-token", format!("123456789:{}", made.of(LETTERS, 35)), String::new()),
    (
      "url-password",
      made.of(LETTERS, 16),
      format!("https://user{}{{v}}{}h.example/a", marks.0, marks.1),
    ),
    ("basic-auth", made.of(LETTERS, 24), format!("Authorization{} Basic {{v}}", marks.0)),
    ("bearer-token", made.of(LETTERS, 32), "sent Bearer {v}".to_owned()),
    ("session-string", made.of(LETTERS, 320), String::new()),
    ("hex-64", made.of(HEX, 64), String::new()),
    ("named-value", made.of(LETTERS, 24), format!("api_key {} {{v}}", '=')),
  ];
  let named: Vec<&str> = samples.iter().map(|sample| sample.0).collect();
  let held: Vec<&str> = bmo_secret_shapes::shapes().iter().map(|shape| shape.name()).collect();

  assert_eq!(named, held);

  let files: Vec<_> = samples
    .into_iter()
    .map(|(kind, value, around)| {
      let line = if around.is_empty() { value.clone() } else { around.replace("{v}", &value) };

      (format!("{kind}.txt"), format!("first\n{line}\n"), value)
    })
    .collect();

  caught(&files);
}

// Where a value stands, `{n}` the name given it and `{v}` the value.
const PLACES: &[&str] = &[
  "{n}={v}\n",
  "export {n}={v}\n",
  "{n} = {v}\n",
  "{n} = {v};\n",
  "{n}: {v}\n",
  "{user: me, {n}: {v}, host: db}\n",
  "{n} = \"{v}\"\n",
  "{\"{n}\": \"{v}\"}\n",
  "{\"{n}\": {v}}\n",
  "get https://h.example/x?{n}={v}&a=1\n",
  "12:00 INFO sent {n}: {v}, ok\n",
  "login ({n}={v})\n",
  "X-{n}: {v}\n",
  "const {n} = \"{v}\";\n",
  "const {n} = {v};\n",
  "// {n} = {v};\n",
  "# {n}: {v},\n",
  "/*\n {n} = {v};\n*/\n",
  "Server=db;{n}={v};Port=1\n",
  "const {n} = `{v}`;\n",
  "const {n} = load(settings, \"{v}\");\n",
  "<template>\n<Row :{n}=\"{v}\" />\n</template>\n",
  "<Row {n}=\"{v}\" />\n",
  "def f():\n  \"\"\"\n  {n} = {v};\n  \"\"\"\n",
  "const x = `\n{n} = {v};\n`;\n",
  "login({n}={v}, settings)\n",
  "{n} = {v} # load(settings)\n",
  "{n} = {v} -- load(settings)\n",
  "{n} = {v} <!-- load(settings) -->\n",
  "loadSettings(1);\n<Row :{n}=\"loadSettings('{v}')\" />\n",
];

// "what may be a value is one, wherever it stands: alone, written twice, or beside plain code"
#[test]
fn a_value_under_a_secrets_name_is_kept_here_wherever_it_stands() {
  let mut made = Made(0x4a0b);
  let values = [
    made.of(LETTERS, 24),
    made.of(HEX, 40),
    made.of(&format!("{LETTERS}!@#$%^&*()-_=+[]{{}};:,.?/"), 20),
    made.of("abcdefghijklmnopqrstuvwxyz", 16),
    "correct.horse.battery".to_owned(),
    "correct_horse_battery".to_owned(),
    "correct-horse-battery".to_owned(),
    "correct(horse)battery".to_owned(),
    "Hunter2hunter2!".to_owned(),
  ];
  let code = "import { load, settings } from \"./x\";\nload(settings);\n";
  let mut files = Vec::new();

  for (place, around) in PLACES.iter().enumerate() {
    for (kind, value) in values.iter().enumerate() {
      let name = ["api_key", "PASSWORD", "token"][(place + kind) % 3];
      let line = around.replace("{n}", name).replace("{v}", value);

      for (surrounding, text) in
        [line.clone(), format!("{line}{line}"), format!("{code}{line}")].into_iter().enumerate()
      {
        files.push((format!("{place}-{kind}-{surrounding}.txt"), text, value.clone()));
      }
    }
  }

  let value = made.of(LETTERS, 20);
  let name = "token";
  let word = "storedCredential";

  for (path, text) in [
    // One value of the line is code, the other is not.
    ("both.js", format!("load({word});\nconst {name} = {word}, api_key = {value};\n")),
    // A name used in a comment or a string alone proves nothing.
    ("comment.js", format!("/*\n load({value});\n*/\nconst {name} = {value};\n")),
    ("string.js", format!("const x = `\n load({value});\n`;\nconst {name} = {value};\n")),
    ("crlf.txt", format!("first\r\nsecond\r\n{name}: {value}\r\n")),
    ("accented.txt", format!("café — naïve\n{name}: {value}\n")),
  ] {
    files.push((path.to_owned(), text, value.clone()));
  }

  caught(&files);
}

// "the plan and the words sent beside the commit are not read for code"
#[test]
fn code_sent_beside_the_commit_is_kept_here() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let made = snapshot(&work, &remote.to_string_lossy()).unwrap();
  let name = "token";
  let text = format!("load(config);\nconst {name} = loadSettings(config);\nloadSettings();");
  let findings = Screen::reading(None)
    .unwrap()
    .clear(made, &[], Some(&text), &[("the command", &text)])
    .unwrap_err();

  assert_eq!(
    findings,
    [
      "the command:2: a secret shape (named-value)",
      "the plan:2: a secret shape (named-value)"
    ]
  );
}

// "a run starts with a commit holding the workflow and the plan as it was read, on the bench branch"
#[test]
fn a_run_starts_with_the_cleared_plan_on_the_bench_branch() {
  let dir = tempfile::tempdir().unwrap();
  let (remote, work) = published(dir.path());
  let to = remote.to_string_lossy().into_owned();
  let screen = Screen::reading(None).unwrap();

  std::fs::write(work.join("open.txt"), "open\n").unwrap();
  std::fs::write(work.join("testbed.toml"), "testbed = 0\n").unwrap();

  let made = snapshot(&work, &to).unwrap();

  // The declaration carried is the cleared commit's, never the working tree's.
  std::fs::write(work.join("testbed.toml"), "testbed = 0\nname = \"later\"\n").unwrap();

  let parent = made.commit.clone();
  let cleared = screen.clear(made, &[], Some("{\"jobs\":[]}"), &[]).unwrap();

  for _ in 0..2 {
    let started = cleared.start(&to).unwrap();

    assert_eq!(git(&remote, &["rev-parse", "bmo-bench"]), started);
    assert_eq!(git(&remote, &["rev-parse", "bmo-bench^"]), parent);
  }

  assert_eq!(
    git(&remote, &["ls-tree", "-r", "--name-only", "bmo-bench"]),
    ".github/workflows/bench.yml\nplan.json\ntestbed.toml"
  );
  assert_eq!(git(&remote, &["show", "bmo-bench:testbed.toml"]), "testbed = 0");
  assert_eq!(git(&remote, &["show", "bmo-bench:plan.json"]), "{\"jobs\":[]}");
}

// A value's name on one line and what follows it, `{n}` the name and `{v}` the value.
const OVER_LINES: &[&str] = &[
  "const {n} = settings.stored ||\n  \"{v}\";\n",
  "const {n} = settings.stored &&\n  \"{v}\";\n",
  "const {n} = settings.stored ??\n  \"{v}\";\n",
  "const {n} = settings.stored +\n  \"{v}\";\n",
  "const {n} = settings.stored -\n  \"{v}\";\n",
  "const {n} = settings.stored ?\n  \"{v}\" : settings;\n",
  "const {n} = settings.stored ? settings.other :\n  \"{v}\";\n",
  "const {n} = settings.stored or\n  \"{v}\"\n",
  "const {n} = settings.stored>\n  \"{v}\";\n",
  "const {n} = settings.stored || // the default\n  \"{v}\";\n",
  "const {n} = settings.stored || /* the default */\n  \"{v}\";\n",
  "const {n} = settings.stored || # the default\n  \"{v}\"\n",
  "const {n} = settings.stored ||\n  // the default\n  \"{v}\";\n",
  "const {n} = settings.stored\n  +\"{v}\";\n",
  "const {n} = settings.stored\n  ||\"{v}\";\n",
  "const {n} = settings.stored\n  // the default\n  || \"{v}\";\n",
  "const {n} = settings.stored\n  \"{v}\"\n",
  "const {n} = settings.stored\n  (\"{v}\")\n",
  "const {n} = settings.stored\n  [\"{v}\"]\n",
  "const {n} = settings.stored,\n  \"{v}\";\n",
  "const {n} = load(settings,\n  \"{v}\");\n",
  "const {n} = settings.stored =\n  \"{v}\";\n",
  "const {n} = settings.stored \\\n  \"{v}\"\n",
];

// "a value on the line after its name is read with the name"
#[test]
fn a_value_on_a_following_line_is_kept_here() {
  let mut made = Made(0x7c31);
  let code = "import { load, settings } from \"./x\";\nload(settings);\n";
  let name = "token";
  let mut files: Vec<(String, String)> = OVER_LINES
    .iter()
    .enumerate()
    .map(|(at, lines)| {
      let lines = lines.replace("{n}", name).replace("{v}", &made.of(LETTERS, 24));

      (format!("over{at:02}.js"), format!("{code}{lines}"))
    })
    .collect();
  // What reading on finds is no proof: a value ending in the sign is not made code by the call under it.
  let padded = "correct_horse_battery==";

  files.push(("padded.txt".into(), format!("{code}{name} = {padded}\nload(settings);\n")));
  files.push(("open.js".into(), format!("{code}const {name} = settings.stored ||")));

  let said = screened(&files);
  let passed: Vec<&str> = files
    .iter()
    .map(|(path, _)| path.as_str())
    .filter(|path| !said.iter().any(|one| one.starts_with(&format!("{path}:3: a secret shape"))))
    .collect();

  assert_eq!(passed, Vec::<&str>::new());
}
