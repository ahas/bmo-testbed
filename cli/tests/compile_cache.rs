//! The `compile-cache` verb (docs/boundary.md, 「`compile-cache`」) over stand-ins for the cache and the service
//! manager, their state kept as files: `active` while the unit runs, `broken` while the cache stores nothing,
//! which a start of the unit mends unless `stays-broken` stands.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bmo_testbed_core::policy::compile_cache::COMPILE_CACHE;
use bmo_testbed_core::queue::try_flock;
use bmo_testbed_suite::crates::account_home;

use crate::stand::{PATIENCE, Ran, ran, testbed};

const SYSTEMCTL: &str = r#"#!/bin/sh
shift
echo "$1" >>"$STAND/control"
case $1 in
  is-active) test -e "$STAND/active" ;;
  stop) rm -f "$STAND/active" ;;
  start)
    : >"$STAND/active"
    test -e "$STAND/stays-broken" || rm -f "$STAND/broken" "$STAND/hung"
    ;;
esac
"#;

const SCCACHE: &str = r#"#!/bin/sh
count() { cat "$STAND/$1" 2>/dev/null || echo 0; }
case $1 in
  --show-stats)
    test -e "$STAND/hung" && exec sleep 600
    printf '{"cache_location":"Local disk: \\"%s\\"","cache_size":null,"effective_cache_mode":"ReadWrite","stats":{"cache_writes":%s,"cache_hits":{"counts":{"Rust":%s}}}}\n' \
      "$STORE" "$(count writes)" "$(count hits)"
    ;;
  --stop-server) ;;
  rustc)
    for source; do :; done
    test -e "$STAND/broken" && exit 0
    if cmp -s "$source" "$STAND/stored"; then
      echo $(($(count hits) + 1)) >"$STAND/hits"
    else
      cp "$source" "$STAND/stored"
      echo $(($(count writes) + 1)) >"$STAND/writes"
    fi
    ;;
esac
"#;

// The verb has one cap over every wait of its own, so each run is handed the one its expected result needs: a
// run meant to pass waits out nothing but, where a fault is found first, the wait that finds it; a run meant to
// fail ends the same however soon its waits run out.
const FOUND_WITHIN: Duration = Duration::from_secs(20);
const FAILS_WITHIN: Duration = Duration::from_secs(2);

struct Stand {
  scratch: tempfile::TempDir,
}

impl Stand {
  fn new() -> Self {
    let scratch = tempfile::tempdir().unwrap();

    std::fs::create_dir_all(scratch.path().join("bin")).unwrap();
    install(SYSTEMCTL, &scratch.path().join("bin/systemctl"));
    install(SCCACHE, &scratch.path().join("bin/sccache"));
    install(
      "#!/bin/sh\ncat >>\"$STAND/events\"\necho >>\"$STAND/events\"\n",
      &scratch.path().join("hook"),
    );

    let stand = Self { scratch };

    stand.set("active");
    stand
  }

  fn path(&self, name: &str) -> PathBuf {
    self.scratch.path().join(name)
  }

  fn set(&self, name: &str) {
    std::fs::write(self.path(name), "").unwrap();
  }

  fn run(&self, cap: Duration) -> Ran {
    let dir = self.scratch.path();
    let path = std::env::var("PATH").unwrap();
    let mut command = testbed(dir, &self.path("data"), &["compile-cache"]);

    command
      .env("PATH", format!("{}:{path}", self.path("bin").display()))
      .env("BMO_CARGO_TARGET_DIR", self.path("target"))
      .env("BMO_TESTBED_COMPILE_CACHE_WAIT_MS", cap.as_millis().to_string())
      .env("BMO_TESTBED_EVENT_HOOK", self.path("hook"))
      .env("STAND", dir)
      .env("STORE", account_home().join(&COMPILE_CACHE.store_dir));
    ran(&mut command)
  }

  fn restarts(&self) -> usize {
    let control = std::fs::read_to_string(self.path("control")).unwrap_or_default();

    control.lines().filter(|line| *line == "start").count()
  }

  fn events(&self) -> Vec<serde_json::Value> {
    let events = std::fs::read_to_string(self.path("events")).unwrap_or_default();

    events.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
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
fn a_cache_that_stores_and_finds_is_left_running() {
  let stand = Stand::new();
  let printed = stand.run(PATIENCE);

  assert_eq!(printed.code, 0, "{}", printed.err);
  assert_eq!(stand.restarts(), 0, "{}", printed.out);
}

#[test]
fn a_stopped_unit_and_a_cache_that_stores_nothing_or_never_answers_are_restarted() {
  // Side by side, since a fault found by waiting takes its whole cap twice over.
  std::thread::scope(|scope| {
    for (fault, cap) in [("active", PATIENCE), ("broken", FOUND_WITHIN), ("hung", FOUND_WITHIN)] {
      scope.spawn(move || {
        let stand = Stand::new();

        if fault == "active" {
          std::fs::remove_file(stand.path(fault)).unwrap();
        } else {
          stand.set(fault);
        }

        let printed = stand.run(cap);

        assert_eq!(printed.code, 0, "{fault}: {}{}", printed.out, printed.err);
        assert_eq!(stand.restarts(), 1, "{fault}");
        assert!(stand.events().is_empty(), "{fault}");
      });
    }
  });
}

#[test]
fn a_compile_that_outlasts_the_wait_keeps_the_server_from_being_restarted() {
  let stand = Stand::new();

  stand.set("broken");
  std::fs::create_dir_all(stand.path("target/compile-cache")).unwrap();

  let _compiling = try_flock(&stand.path("target/compile-cache/in-use.lock")).unwrap();
  let printed = stand.run(FAILS_WITHIN);

  assert_eq!(printed.code, 1, "{}{}", printed.out, printed.err);
  assert_eq!(stand.restarts(), 0);
  assert_eq!(stand.events().len(), 1);
}

#[test]
fn what_stays_broken_is_told_once_until_it_has_been_healthy_again() {
  let stand = Stand::new();

  stand.set("broken");
  stand.set("stays-broken");

  for _ in 0..2 {
    assert_eq!(stand.run(FAILS_WITHIN).code, 1);
  }

  let events = stand.events();

  assert_eq!(events.len(), 1, "{events:?}");
  assert_eq!(events[0]["event"], "compile-cache-broken");
  assert!(!events[0]["detail"]["said"].as_str().unwrap().is_empty());

  std::fs::remove_file(stand.path("broken")).unwrap();
  assert_eq!(stand.run(PATIENCE).code, 0);
  stand.set("broken");
  assert_eq!(stand.run(FAILS_WITHIN).code, 1);
  assert_eq!(stand.events().len(), 2);
}
