//! The gate before the compile cache, over a stand-in cache that marks each call it was handed.

use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bmo_testbed_suite::compile_cache::{close_gate, place_wrapper};

const BOUND: Duration = Duration::from_secs(30);

struct Stand {
  scratch: tempfile::TempDir,
  gate: PathBuf,
  wrapper: PathBuf,
}

impl Stand {
  fn new() -> Self {
    let scratch = tempfile::tempdir().unwrap();
    let gate = scratch.path().join("gate");
    let wrapper = place_wrapper(&gate);

    install("#!/bin/bash -p\necho call >>\"$CALLS\"\nexec \"$@\"\n", &scratch.path().join("sccache"));

    Self {
      scratch,
      gate,
      wrapper,
    }
  }

  // A compiler call through the wrapper, `script` standing in for the compiler. The wrapper is handed to the
  // shell its first line names, since executing a file this process has just written can be refused as busy.
  fn compile(&self, script: &str) -> Command {
    self.compiler(&["sh", "-c", script])
  }

  fn compiler(&self, line: &[&str]) -> Command {
    let path = std::env::var("PATH").unwrap();
    let text = std::fs::read_to_string(&self.wrapper).unwrap();
    let mut shell = text.lines().next().unwrap().strip_prefix("#!").unwrap().split_whitespace();
    let mut command = Command::new(shell.next().unwrap());

    command
      .args(shell)
      .arg(&self.wrapper)
      .args(line)
      .env("PATH", format!("{}:{path}", self.scratch.path().display()))
      .env("CALLS", self.scratch.path().join("calls"));
    command
  }

  fn cache_calls(&self) -> usize {
    std::fs::read_to_string(self.scratch.path().join("calls")).map_or(0, |calls| calls.lines().count())
  }

  // Compiles until one goes through the cache, or past it, as asked: a lock just taken is not seen at once, and
  // one just let go can stand a moment longer in a process another test is starting.
  fn compiles_until(&self, cached: bool) {
    let deadline = Instant::now() + BOUND;

    loop {
      let before = self.cache_calls();

      assert_eq!(self.compile("exit 0").status().unwrap().code(), Some(0));

      if (self.cache_calls() > before) == cached {
        return;
      }

      assert!(Instant::now() < deadline, "no compile went as asked, cached: {cached}");
    }
  }

  fn assert_compile(&self, cached: bool) {
    let before = self.cache_calls();

    assert_eq!(self.compile("exit 7").status().unwrap().code(), Some(7));
    assert_eq!(self.cache_calls() - before, usize::from(cached));
  }
}

// Written by another process, so that no descriptor of this one holds it open for writing when it is run.
fn install(script: &str, at: &Path) {
  let source = at.with_extension("source");

  std::fs::write(&source, script).unwrap();
  assert!(
    Command::new("install")
      .args(["-m", "755"])
      .arg(&source)
      .arg(at)
      .status()
      .unwrap()
      .success()
  );
}

#[test]
fn a_compile_onto_a_shared_output_writes_a_file_of_its_own() {
  let stand = Stand::new();
  let out = stand.scratch.path().join("deps");
  let (shared, kept) = (out.join("libdep-00aa.rlib"), stand.scratch.path().join("linked.rlib"));
  let writable = out.join("libdep-00aa.rmeta");

  std::fs::create_dir_all(&out).unwrap();
  std::fs::write(&kept, "old").unwrap();
  std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o444)).unwrap();
  std::fs::hard_link(&kept, &shared).unwrap();
  std::fs::write(&writable, "standing").unwrap();

  let mut compile = stand.compiler(&["sh", "-c", "printf new >\"$OUTPUT\"", "sh"]);

  compile
    .args(["--out-dir", &out.to_string_lossy(), "--crate-name", "dep", "-C", "extra-filename=-00aa"])
    .env("OUTPUT", &shared);

  assert_eq!(compile.status().unwrap().code(), Some(0));
  assert_eq!(std::fs::read_to_string(&shared).unwrap(), "new");
  assert_eq!(std::fs::read_to_string(&kept).unwrap(), "old");
  assert_eq!(std::fs::read_to_string(&writable).unwrap(), "standing");
}

#[test]
fn a_closing_waits_for_the_running_compile_and_compiles_meanwhile_go_past_the_cache() {
  let stand = Stand::new();
  let mut running = stand
    .compile("echo started; read line; exit 0")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
  let mut started = String::new();

  BufReader::new(running.stdout.take().unwrap()).read_line(&mut started).unwrap();

  assert!(close_gate(&stand.gate, Duration::ZERO).is_none());
  // A closing that gave up leaves the gate open.
  stand.compiles_until(true);

  let closed = std::thread::scope(|scope| {
    let closing = scope.spawn(|| close_gate(&stand.gate, BOUND));

    stand.compiles_until(false);
    stand.assert_compile(false);
    assert!(!closing.is_finished());
    drop(running.stdin.take());
    closing.join().unwrap()
  });

  assert!(running.wait().unwrap().success());
  assert!(closed.is_some());
  stand.assert_compile(false);

  drop(closed);

  stand.compiles_until(true);
  stand.assert_compile(true);
}

#[test]
fn the_wrapper_is_an_executable_under_the_caches_name_and_is_not_written_again_while_it_stands() {
  let stand = Stand::new();
  let placed = std::fs::metadata(&stand.wrapper).unwrap();

  // Not the gate's own `sccache`, which a binary of an earlier version writes over.
  assert_eq!(stand.wrapper, stand.gate.join("sharing/sccache"));
  assert_ne!(placed.permissions().mode() & 0o111, 0);
  assert_eq!(place_wrapper(&stand.gate), stand.wrapper);
  assert_eq!(std::fs::metadata(&stand.wrapper).unwrap().ino(), placed.ino());

  std::fs::write(&stand.wrapper, "stale").unwrap();
  place_wrapper(&stand.gate);
  assert!(std::fs::read_to_string(&stand.wrapper).unwrap().starts_with("#!"));
}

// Cargo names a test's binary `CARGO_BIN_EXE_<name>`, hyphens and all, and `env!` reads it from the compiler.
#[test]
fn a_variable_no_shell_can_name_reaches_the_compiler_through_the_cache_and_past_it() {
  let stand = Stand::new();

  for cached in [true, false] {
    let closed = (!cached).then(|| close_gate(&stand.gate, BOUND).unwrap());

    stand.compiles_until(cached);

    let compiled = stand.compiler(&["env"]).env("CARGO_BIN_EXE_a-b", "built").output().unwrap();

    assert!(
      String::from_utf8_lossy(&compiled.stdout)
        .lines()
        .any(|line| line == "CARGO_BIN_EXE_a-b=built")
    );
    drop(closed);
  }
}
