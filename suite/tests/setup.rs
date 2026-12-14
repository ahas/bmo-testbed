//! A checkout made ready for its checks (docs/checks.md, 「The checkout's setup」): the lines that make it
//! ready, run where its mark does not match it, once for checks started side by side, a failing or
//! tree-changing setup said as not ready, and the mark kept outside the checkout.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_suite::setup::{
  LineEnd, Ready, Readying, kept_files, ready_checkout, run_setup_line, setup_lines,
};

const INSTALL: &str = "cd kit && install";

fn write(root: &Path, file: &str, text: &str) {
  let path = root.join(file);

  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, text).unwrap();
}

// A git command in the scratch repository, with no configuration of the account's and an author of its own.
fn git(at: &Path, args: &[&str]) -> String {
  let done = Command::new("git")
    .args(args)
    .current_dir(at)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_SYSTEM", "/dev/null")
    .env("GIT_AUTHOR_NAME", "tester")
    .env("GIT_AUTHOR_EMAIL", "tester@example.com")
    .env("GIT_COMMITTER_NAME", "tester")
    .env("GIT_COMMITTER_EMAIL", "tester@example.com")
    .stdin(Stdio::null())
    .output()
    .unwrap();

  assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
  String::from_utf8_lossy(&done.stdout).trim().to_owned()
}

// A checkout whose kit installs its packages into a folder git ignores, and a data root apart from it.
struct Stand {
  checkout: tempfile::TempDir,
  data: tempfile::TempDir,
  lines: Vec<String>,
  runs: AtomicUsize,
}

impl Stand {
  fn new() -> Self {
    let checkout = tempfile::tempdir().unwrap();
    let root = checkout.path();

    write(root, ".gitignore", "node_modules/\n");
    write(root, "kit/package.json", "{ \"name\": \"kit\" }\n");
    write(root, "kit/bun.lock", "one\n");
    write(root, "kit/index.ts", "export const one = 1;\n");
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "base"]);

    Self {
      checkout,
      data: tempfile::tempdir().unwrap(),
      lines: vec![INSTALL.to_owned()],
      runs: AtomicUsize::new(0),
    }
  }

  fn root(&self) -> &Path {
    self.checkout.path()
  }

  // The checkout made ready, each line run as an install that fills the ignored folder.
  fn ready(&self) -> Result<Ready, Vec<String>> {
    self.ready_by(&|_| {
      write(self.root(), "kit/node_modules/kit/index.js", "1\n");
      LineEnd {
        ok: true,
        end: "exit 0".to_owned(),
        said: String::new(),
      }
    })
  }

  fn ready_by(&self, run: &dyn Fn(&str) -> LineEnd) -> Result<Ready, Vec<String>> {
    let readying = Readying {
      root: self.root(),
      lines: &self.lines,
      data_root: self.data.path(),
      always: false,
    };
    let counted = |line: &str| {
      self.runs.fetch_add(1, Ordering::SeqCst);
      run(line)
    };

    ready_checkout(&readying, &counted).map_err(|not_ready| not_ready.lines())
  }

  fn runs(&self) -> usize {
    self.runs.load(Ordering::SeqCst)
  }
}

// The setup lines of a checkout declaring these languages, one setup step and the project `client/`.
fn lines_of(languages: &str, project_files: &[&str]) -> Vec<String> {
  let checkout = tempfile::tempdir().unwrap();
  let root = checkout.path();
  let declaration = format!(
    "testbed = 0\n\n[test]\nlanguages = [{languages}]\nsetup = [\"{INSTALL}\"]\n\n[projects]\npaths = [\"client\"]\n"
  );

  write(root, "testbed.toml", &declaration);

  for file in project_files {
    write(root, &format!("client/{file}"), "{}\n");
  }

  git(root, &["init", "-q", "-b", "main"]);
  setup_lines(&Repository::read(root).unwrap())
}

// "a project of its own with its language's lockfile is installed before the declared steps run"
#[test]
fn a_project_s_locked_packages_are_installed_before_the_declared_steps() {
  assert_eq!(
    lines_of("\"bun\"", &["package.json", "bun.lock"]),
    ["cd client && bun install --frozen-lockfile", INSTALL]
  );
}

// "no lockfile, or a lockfile of a language the declaration does not name, installs nothing"
#[test]
fn a_project_with_no_declared_language_s_lockfile_is_not_installed() {
  assert_eq!(lines_of("\"bun\"", &["package.json"]), [INSTALL]);
  assert_eq!(lines_of("\"cargo\"", &["package.json", "bun.lock"]), [INSTALL]);
}

// "a fresh checkout runs its declared setup once; one already ready runs nothing, and the mark stands under
// the data root while the working tree stays clean"
#[test]
fn a_fresh_checkout_is_set_up_once_and_a_ready_one_runs_nothing() {
  let stand = Stand::new();

  assert_eq!(stand.ready(), Ok(Ready::Made(1)));
  assert_eq!(stand.ready(), Ok(Ready::Already));
  assert_eq!(stand.runs(), 1);

  let (mark, _) = kept_files(stand.data.path(), stand.root());

  assert!(mark.starts_with(stand.data.path().join("testbed")), "{}", mark.display());
  assert!(mark.is_file());
  assert_eq!(git(stand.root(), &["status", "--porcelain"]), "");
}

// "no setup declared is nothing to make ready"
#[test]
fn a_checkout_with_no_setup_declared_runs_nothing() {
  let mut stand = Stand::new();

  stand.lines.clear();

  assert_eq!(stand.ready(), Ok(Ready::Nothing));
  assert_eq!(stand.runs(), 0);
}

// "the setup runs again where a lockfile changed, where its lines changed, or where what it made is gone"
#[test]
fn the_setup_runs_again_where_its_inputs_its_lines_or_its_output_changed() {
  let mut stand = Stand::new();

  stand.ready().unwrap();
  write(stand.root(), "kit/bun.lock", "two\n");
  assert_eq!(stand.ready(), Ok(Ready::Made(1)));
  assert_eq!(stand.runs(), 2);

  // A file no language's installs read changes nothing.
  write(stand.root(), "kit/index.ts", "export const one = 2;\n");
  assert_eq!(stand.ready(), Ok(Ready::Already));

  stand.lines.push("cd kit && build".to_owned());
  assert_eq!(stand.ready(), Ok(Ready::Made(2)));
  assert_eq!(stand.runs(), 4);

  std::fs::remove_dir_all(stand.root().join("kit/node_modules")).unwrap();
  assert_eq!(stand.ready(), Ok(Ready::Made(2)));
  assert_eq!(stand.runs(), 6);
}

// "two checks started side by side in one checkout run its setup once"
#[test]
fn two_checks_started_at_once_set_the_checkout_up_once() {
  let stand = Stand::new();
  let barrier = Barrier::new(2);
  let ended: Vec<Ready> = std::thread::scope(|scope| {
    let both: Vec<_> = (0..2)
      .map(|_| {
        scope.spawn(|| {
          barrier.wait();
          stand.ready().unwrap()
        })
      })
      .collect();

    both.into_iter().map(|one| one.join().unwrap()).collect()
  });

  assert_eq!(stand.runs(), 1);
  assert!(ended.contains(&Ready::Made(1)), "{ended:?}");
  assert!(ended.contains(&Ready::Already), "{ended:?}");
}

// "a failing setup names its command and how it ended, with its output's last lines under it; nothing is
// marked, so the next check runs it again"
#[test]
fn a_failing_setup_names_its_command_and_why_and_marks_nothing() {
  let stand = Stand::new();
  let failing = |_: &str| LineEnd {
    ok: false,
    end: "exit 1".to_owned(),
    said: "resolving\nerror: lockfile had changes, but lockfile is frozen\n".to_owned(),
  };

  let lines = stand.ready_by(&failing).unwrap_err();

  assert!(lines[0].contains(&format!("`{INSTALL}` exit 1")), "{lines:?}");
  assert!(lines[0].contains("nothing was tested"), "{lines:?}");
  assert_eq!(lines[1..], ["  resolving", "  error: lockfile had changes, but lockfile is frozen"]);
  assert_eq!(stand.ready(), Ok(Ready::Made(1)));
}

// "a setup that changes what git does not ignore fails, naming the path, and is not marked ready"
#[test]
fn a_setup_that_leaves_the_working_tree_changed_fails() {
  let stand = Stand::new();
  let dirtying = |_: &str| {
    write(stand.root(), "kit/package.json", "{ \"name\": \"kit\", \"version\": \"1.0.0\" }\n");
    write(stand.root(), "kit/made.txt", "made\n");
    LineEnd {
      ok: true,
      end: "exit 0".to_owned(),
      said: String::new(),
    }
  };

  let lines = stand.ready_by(&dirtying).unwrap_err();

  assert!(lines[0].contains("kit/package.json"), "{lines:?}");
  assert!(lines[0].contains("kit/made.txt"), "{lines:?}");

  git(stand.root(), &["checkout", "--", "kit/package.json"]);
  std::fs::remove_file(stand.root().join("kit/made.txt")).unwrap();
  assert_eq!(stand.ready(), Ok(Ready::Made(1)));
}

// "a setup line runs with `sh -c` at the checkout's top, its output kept and how it ended said"
#[test]
fn a_setup_line_runs_at_the_checkout_s_top_and_keeps_its_output() {
  let stand = Stand::new();

  let ended = run_setup_line(stand.root(), "cd kit && ls package.json && exit 3", &|_| {});

  assert!(!ended.ok);
  assert!(ended.end.contains('3'), "{}", ended.end);
  assert!(ended.said.contains("package.json"), "{}", ended.said);
  assert!(run_setup_line(stand.root(), "true", &|_| {}).ok);
}
