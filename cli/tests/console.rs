//! `test console` (docs/boundary.md, 「`test console`」): the one browser-console verb, run as a caller
//! runs it against a stand-in console the test itself serves and takes down with it. The console answers
//! through an HTTP stand on a port of its own: its ready read is a URL the stand answers with 200 while
//! a counter file the `up` and `down` commands raise and lower stands at or above a set figure. Every
//! stage the verb walks is seen on its own line, the half-start retry is counted, and nothing waits
//! beyond the bound each call names.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::stand::{Ran, checkout, ran, testbed};

// A bun test file that passes on its own.
const PASSING: &str = r#"import { expect, test } from "bun:test";

test("adds", () => {
  expect(1 + 1).toBe(2);
});
"#;

// The console stand: an HTTP server at `address`, answering 200 at `/` while the counter file holds at
// least `ready_from`; 503 otherwise.
struct ConsoleStand {
  runtime: tokio::runtime::Runtime,
  address: String,
  handle: tokio::task::JoinHandle<()>,
}

impl ConsoleStand {
  fn serving(counter: &Path, ready_from: usize) -> Self {
    use axum::http::StatusCode;
    use axum::routing::get;
    use std::fs;

    let runtime = tokio::runtime::Builder::new_multi_thread()
      .worker_threads(1)
      .enable_all()
      .build()
      .unwrap();
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let standing = counter.to_path_buf();
    let counted = Arc::new(AtomicUsize::new(0));
    let answers = Arc::clone(&counted);
    let app = axum::Router::new().route(
      "/",
      get(move || {
        let standing = standing.clone();
        let answers = Arc::clone(&answers);

        async move {
          let held = fs::read_to_string(&standing)
            .ok()
            .and_then(|one| one.trim().parse::<usize>().ok())
            .unwrap_or(0);

          if held >= ready_from {
            answers.fetch_add(1, Ordering::SeqCst);

            (StatusCode::OK, "ready")
          } else {
            (StatusCode::SERVICE_UNAVAILABLE, "not yet")
          }
        }
      }),
    );
    let handle = runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });

    Self {
      runtime,
      address,
      handle,
    }
  }

  fn stop(self) {
    self.handle.abort();
    self.runtime.shutdown_background();
  }
}

// A bun repository whose `[console]` row the test names; the counter file is raised to `start`. The
// repository stands at `dir/repo`, so the stand can be served before the checkout exists.
fn repository(
  dir: &Path,
  address: &str,
  up: &str,
  down: &str,
  restart: Option<&str>,
  start: usize,
) -> PathBuf {
  let repo = dir.join("repo");
  let declaration = match (up, down) {
    ("", "") => {
      format!("testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n\n[console]\nready_url = \"{address}/\"\n")
    }
    _ => format!(
      "testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n\n[console]\nup = \"{up}\"\ndown = \"{down}\"\nready_url = \"{address}/\"\n{}",
      restart.map(|command| format!("restart = \"{command}\"\n")).unwrap_or_default()
    ),
  };

  checkout(&repo, &declaration);
  std::fs::write(repo.join("probe.test.ts"), PASSING).unwrap();
  std::fs::write(counter_of(&repo), format!("{start}\n")).unwrap();
  repo
}

fn counter_of(repo: &Path) -> PathBuf {
  repo.join("console.count")
}

// The counter file a test's stand reads, named before the checkout stands.
fn planned_counter(dir: &Path) -> PathBuf {
  dir.join("repo/console.count")
}

// A command raising the counter by one, and one setting it to a figure.
fn raised(counter: &Path) -> String {
  let file = counter.display();

  format!(r#"sh -c 'n=$(cat {file} 2>/dev/null || echo 0); echo $((n+1)) > {file}'"#)
}

fn set_to(counter: &Path, figure: usize) -> String {
  format!("sh -c 'echo {figure} > {}'", counter.display())
}

fn read_counter(repo: &Path) -> usize {
  std::fs::read_to_string(counter_of(repo))
    .unwrap_or_default()
    .trim()
    .parse()
    .unwrap_or(0)
}

fn console_run(repo: &Path, data: &Path, flags: &[&str]) -> Ran {
  ran(&mut testbed(
    repo,
    data,
    &[&["test", "console"][..], flags, &["--", "probe.test.ts"]].concat(),
  ))
}

// The path a marked line names: absolute, and standing.
fn standing_path(out: &str, mark: &str) -> String {
  let path = out
    .lines()
    .find_map(|line| line.split_once(mark))
    .map_or_else(String::new, |(_, rest)| rest.trim().to_owned());

  assert!(path.starts_with('/'), "{mark} printed as no absolute path: {path}");
  assert!(Path::new(&path).is_file(), "{mark} names no file: {path}");
  path
}

// "up, ready, run, results, down": the console brought up answers, the file runs through the suite's own
// path, the tally and both logs print by absolute path, and the console is taken down.
#[test]
fn the_console_is_brought_up_its_files_run_and_it_is_taken_down() {
  let dir = tempfile::tempdir().unwrap();
  let counter = planned_counter(dir.path());
  let stand = ConsoleStand::serving(&counter, 1);
  let repo = repository(dir.path(), &stand.address, &set_to(&counter, 1), &set_to(&counter, 0), None, 0);

  let printed = console_run(&repo, dir.path(), &[]);

  assert_eq!(printed.code, 0, "out:\n{}\nerr:\n{}", printed.out, printed.err);
  for line in [
    "console: bringing the console up",
    "console: the console answers ready",
    "console: 1 passed, 0 failed, 0 skipped",
    "console: taking the console down",
    "console: the console is taken down",
  ] {
    assert!(printed.out.contains(line), "no `{line}` in:\n{}", printed.out);
  }

  assert_eq!(read_counter(&repo), 0, "the down command ran");
  let console_log = standing_path(&printed.out, "console log: ");
  let kept = std::fs::read_to_string(&console_log).unwrap();

  assert!(
    kept.contains("console: bringing the console up"),
    "the console log lost the call:\n{kept}"
  );
  standing_path(&printed.out, "run log: ");

  stand.stop();
}

// "a half-start is taken down and brought up once": a console whose first bring-up never answers is
// retried once and the call goes on when the retry answers; exactly the one retry happened.
#[test]
fn a_console_brought_up_but_not_answering_is_brought_up_once_more() {
  let dir = tempfile::tempdir().unwrap();
  let counter = planned_counter(dir.path());
  let stand = ConsoleStand::serving(&counter, 2);
  // The down answers nothing raises: only each up counts, so the console answers on the second up.
  let repo = repository(dir.path(), &stand.address, &raised(&counter), "true", None, 0);

  let printed = console_run(&repo, dir.path(), &["--timeout", "20"]);

  assert_eq!(printed.code, 0, "out:\n{}\nerr:\n{}", printed.out, printed.err);
  assert!(printed.out.contains("taken down and brought up once more"), "{}", printed.out);
  assert_eq!(read_counter(&repo), 2, "the up command ran exactly twice");

  stand.stop();
}

// "a console that will not answer ends the call on the ready stage": one line names the stage beside the
// console log's absolute path, and the whole call stands in that log.
#[test]
fn a_console_that_never_answers_fails_the_call_naming_the_stage() {
  let dir = tempfile::tempdir().unwrap();
  let counter = planned_counter(dir.path());
  let stand = ConsoleStand::serving(&counter, 1);
  let repo = repository(dir.path(), &stand.address, "true", "true", None, 0);

  let printed = console_run(&repo, dir.path(), &["--timeout", "1"]);

  assert_eq!(printed.code, 1, "out:\n{}", printed.out);
  assert!(printed.out.contains("console: ready failed; console log: "), "{}", printed.out);
  let kept = std::fs::read_to_string(standing_path(&printed.out, "console log: ")).unwrap();

  assert!(kept.contains("console: bringing the console up"), "the log lost the stages:\n{kept}");
  assert!(kept.contains("once more"), "the log lost the retry:\n{kept}");

  stand.stop();
}

// "--restart goes down and up though the console answers": a console standing ready is still restarted,
// by its declared restart command where it names one; "--keep" leaves it standing after the files.
#[test]
fn a_standing_console_is_restarted_on_asking_and_kept_on_asking() {
  let dir = tempfile::tempdir().unwrap();
  let counter = planned_counter(dir.path());
  let stand = ConsoleStand::serving(&counter, 1);
  let repo =
    repository(dir.path(), &stand.address, &set_to(&counter, 1), &set_to(&counter, 0), Some("true"), 1);

  let printed = console_run(&repo, dir.path(), &["--restart", "--keep"]);

  assert_eq!(printed.code, 0, "out:\n{}", printed.out);
  assert!(printed.out.contains("console: restarting the console"), "{}", printed.out);
  assert!(
    printed.out.contains("console: the console is left standing (--keep)"),
    "{}",
    printed.out
  );
  assert_eq!(read_counter(&repo), 1, "the console was left standing");

  stand.stop();
}

// "a console that stands elsewhere is only read": declared by its ready read alone, it is neither
// started nor stopped, and a restart of it is refused.
#[test]
fn a_console_that_stands_elsewhere_is_checked_but_never_moved() {
  let dir = tempfile::tempdir().unwrap();
  let counter = planned_counter(dir.path());
  let stand = ConsoleStand::serving(&counter, 1);
  let repo = repository(dir.path(), &stand.address, "", "", None, 1);

  let printed = console_run(&repo, dir.path(), &[]);

  assert_eq!(printed.code, 0, "out:\n{}", printed.out);
  assert!(printed.out.contains("stands elsewhere"), "{}", printed.out);
  assert!(!printed.out.contains("taking the console down"), "{}", printed.out);
  assert_eq!(read_counter(&repo), 1, "nobody touched the standing console");

  let refused = console_run(&repo, dir.path(), &["--restart"]);

  assert_eq!(refused.code, 2, "err:\n{}", refused.err);
  assert!(refused.err.contains("--restart restarts nothing"), "{}", refused.err);

  stand.stop();
}

// "the words and the declaration are read first": a repository with no `[console]` is refused, and files
// are demanded after the `--`.
#[test]
fn a_repository_without_the_console_table_and_a_call_without_files_are_refused() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n\n[test]\nlanguages = [\"bun\"]\n");
  std::fs::write(repo.join("probe.test.ts"), PASSING).unwrap();

  let refused = console_run(&repo, dir.path(), &[]);

  assert_eq!(refused.code, 2, "err:\n{}", refused.err);
  assert!(refused.err.contains("declares no [console]"), "{}", refused.err);

  let bare = ran(&mut testbed(&repo, dir.path(), &["test", "console"]));

  assert_eq!(bare.code, 2, "err:\n{}", bare.err);
}
