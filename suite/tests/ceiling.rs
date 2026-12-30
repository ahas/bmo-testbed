// The ceiling of the shared Cargo build directory and its enforcement (docs/deploy.md, 「The Cargo build
// directory」), over a build directory shaped as Cargo leaves it and dated by hand: shared units at the build root,
// two live checkouts' directories with units of their own, incremental state, a binary handed back and Cargo's
// lock files.

use std::collections::HashMap;
use std::fs::{File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, UNIX_EPOCH};

use bmo_testbed_core::close_line::{
  CloseLineAsk, LineOf, close_line_path, read_close_line, take_close_line,
};
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::queue::try_flock;
use bmo_testbed_suite::ceiling::{
  CEILING_VARIABLE, Ceiling, CeilingPlan, CeilingSetting, DEPLOYMENT_CEILING_VARIABLE, Enforcement, HeldBy,
  Holder, Keepers,
};
use bmo_testbed_suite::crates::{
  CHECKOUT_RECORD_NAME, CLOSE_MARK_NAME, DEPLOYMENT_MARK_NAME, checkout_target_name,
};
use bmo_testbed_suite::prune::{HOUR_MS, directory_bytes, disk_free_bytes};
use bmo_testbed_suite::superseded::CARGO_BUILD_LOCK_NAME;
use bmo_testbed_suite::taking::{self, ReadBy, Reading, Removal, TakeAsk, Taker};

use crate::stand::{git, now};

const GIGABYTE: u64 = 1_000_000_000;

// The file or directory at `path` read and changed at `at`.
fn date(path: &Path, at: i64) {
  let at = UNIX_EPOCH + Duration::from_millis(at as u64);

  File::open(path)
    .unwrap()
    .set_times(FileTimes::new().set_accessed(at).set_modified(at))
    .unwrap();
}

// A file of `size` bytes at `path`, read and changed at `at`.
fn write(path: &Path, size: usize, at: i64) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, vec![b'u'; size]).unwrap();
  date(path, at);
}

// A unit in the profile directory read last at `at`: its fingerprint directory, dated with it, and its library.
fn unit(profile: &Path, index: u64, at: i64) -> Vec<PathBuf> {
  let hash = format!("{index:016x}");
  let fingerprint = profile.join(".fingerprint").join(format!("unit{index}-{hash}"));
  let library = profile.join("deps").join(format!("libunit{index}-{hash}.rlib"));

  write(&fingerprint.join(format!("lib-unit{index}")), 16, at);
  date(&fingerprint, at);
  write(&library, 64 * 1024, at);

  vec![fingerprint, library]
}

// A unit in the profile directory that is a library alone, read last at `at`.
fn library_alone(profile: &Path, index: u64, at: i64) -> Vec<PathBuf> {
  let library = profile.join("deps").join(format!("libunit{index}-{index:016x}.rlib"));

  write(&library, 64 * 1024, at);
  vec![library]
}

fn bytes_of(paths: &[PathBuf]) -> u64 {
  paths.iter().map(|path| directory_bytes(path)).sum()
}

fn all_exist(paths: &[PathBuf]) -> bool {
  paths.iter().all(|path| path.exists())
}

fn none_exist(paths: &[PathBuf]) -> bool {
  paths.iter().all(|path| !path.exists())
}

// A build directory: shared units read long ago and lately, one a live checkout holds a link to; checkout `a`
// with a unit read before every shared one, checkout `b` with one read lately; in each checkout's profile
// directory its incremental state, a binary handed back and Cargo's lock; and the build root's own lock.
struct Built {
  root: PathBuf,
  shared_old: Vec<PathBuf>,
  shared_new: Vec<PathBuf>,
  shared_linked: Vec<PathBuf>,
  a_unit: Vec<PathBuf>,
  b_unit: Vec<PathBuf>,
  a_rest: Vec<PathBuf>,
  b_rest: Vec<PathBuf>,
  locks: Vec<PathBuf>,
  records: Vec<PathBuf>,
}

fn built(scratch: &Path) -> Built {
  let now = now();
  let root = scratch.join("build");
  let shared = root.join("debug");
  let a = root.join("checkouts").join("a-0123456789ab");
  let b = root.join("checkouts").join("b-0123456789ab");
  let shared_linked = library_alone(&shared, 1, now - 90 * HOUR_MS);
  let shared_old = unit(&shared, 2, now - 60 * HOUR_MS);
  let shared_new = unit(&shared, 3, now - 2 * HOUR_MS);
  let a_unit = unit(&a.join("debug"), 4, now - 80 * HOUR_MS);
  let b_unit = unit(&b.join("debug"), 5, now - HOUR_MS);
  let rest = |checkout: &Path, at: i64| {
    let profile = checkout.join("debug");
    let incremental = profile.join("incremental").join("crate-0abc");

    write(&incremental.join("s-one").join("dep-graph.bin"), 4096, at);
    write(&profile.join("app"), 4096, at);
    vec![profile.join("incremental"), profile.join("app")]
  };
  let mut a_rest = rest(&a, now - 70 * HOUR_MS);
  let b_rest = rest(&b, now - 3 * HOUR_MS);
  let linked_in_a = a.join("debug").join("libunit1.rlib");

  std::fs::hard_link(&shared_linked[0], &linked_in_a).unwrap();
  date(&linked_in_a, now - 90 * HOUR_MS);
  a_rest.push(linked_in_a);

  let mut locks = Vec::new();
  let mut records = Vec::new();

  for profile in [&shared, &a.join("debug"), &b.join("debug")] {
    write(&profile.join(CARGO_BUILD_LOCK_NAME), 0, now);
    std::fs::create_dir_all(profile.join(format!("{CARGO_BUILD_LOCK_NAME}.queue"))).unwrap();
    locks.push(profile.join(CARGO_BUILD_LOCK_NAME));
    locks.push(profile.join(format!("{CARGO_BUILD_LOCK_NAME}.queue")));
  }

  for checkout in [&a, &b] {
    write(&checkout.join(CHECKOUT_RECORD_NAME), 8, now);
    records.push(checkout.join(CHECKOUT_RECORD_NAME));
  }

  // The directories the files were made in are dated with what they hold, as a build leaves them.
  for (dir, at) in [
    (a.join("debug").join("deps"), now - 80 * HOUR_MS),
    (a.join("debug").join(".fingerprint"), now - 80 * HOUR_MS),
    (a.join("debug").join("incremental").join("crate-0abc").join("s-one"), now - 70 * HOUR_MS),
    (a.join("debug").join("incremental").join("crate-0abc"), now - 70 * HOUR_MS),
    (a.join("debug").join("incremental"), now - 70 * HOUR_MS),
    (b.join("debug").join("deps"), now - HOUR_MS),
    (b.join("debug").join(".fingerprint"), now - HOUR_MS),
  ] {
    date(&dir, at);
  }

  Built {
    root,
    shared_old,
    shared_new,
    shared_linked,
    a_unit,
    b_unit,
    a_rest,
    b_rest,
    locks,
    records,
  }
}

// A ceiling of `bytes` set by the environment, with the deployments' own of `deployments` where it is given, on a
// filesystem with room enough for it.
fn ceiling_of(bytes: u64, deployments: Option<u64>, held: u64) -> Ceiling {
  let ceiling = Ceiling::of(
    CeilingSetting {
      bytes,
      named: true,
      deployments,
    },
    held,
    bytes.saturating_add(PRUNE.ceiling_room_gigabytes * GIGABYTE),
    None,
  );

  // No slack, so each test sees where a rule stops at the ceiling itself.
  Ceiling {
    slack_percent: 0,
    ..ceiling
  }
}

// The enforcement over the build directory with nothing gone before it and the prune holding every lock, the
// deployments' checkouts given no ceiling of their own.
fn enforce(root: &Path, ceiling: u64, keepers: &Keepers, remove: bool) -> Enforcement {
  enforce_with(root, ceiling, None, keepers, remove)
}

// The same with the deployments' own ceiling `deployments`.
fn enforce_with(
  root: &Path,
  ceiling: u64,
  deployments: Option<u64>,
  keepers: &Keepers,
  remove: bool,
) -> Enforcement {
  let held = directory_bytes(root);

  let ceiling = ceiling_of(ceiling, deployments, held);

  enforced(
    root,
    CeilingPlan::of(root, &[], ceiling, held, now(), &[], Reading::ToTake),
    keepers,
    remove,
  )
}

// The plan enforced through a taker of its own.
fn enforced(root: &Path, plan: CeilingPlan, keepers: &Keepers, remove: bool) -> Enforcement {
  let current = || keepers.clone();

  plan.enforce(&mut Taker::new(TakeAsk {
    root,
    keepers: &current,
    delete: &taking::delete,
    remove,
  }))
}

// "On the placed machine the room is the placement floor and a margin where that is more than the 50 GB ... A build
// root holding no floor keeps the 50 GB"
#[test]
fn a_placement_floor_leaves_the_floor_and_a_margin_free() {
  let policy = CeilingSetting::of(&HashMap::new());
  let room = |floor: Option<u64>| {
    Ceiling::of(policy, 100 * GIGABYTE, 1000 * GIGABYTE, floor.map(|floor| floor * GIGABYTE)).room
      / GIGABYTE
  };

  assert_eq!([room(None), room(Some(50)), room(Some(100)), room(Some(0))], [50, 80, 130, 50]);
  assert_eq!(
    Ceiling::of(policy, 100 * GIGABYTE, 100 * GIGABYTE, Some(50 * GIGABYTE)).bytes,
    120 * GIGABYTE
  );

  let small = CeilingSetting {
    bytes: 10 * GIGABYTE,
    ..policy
  };

  assert_eq!(
    Ceiling::of(small, 100 * GIGABYTE, 100 * GIGABYTE, Some(50 * GIGABYTE)).bytes,
    small.bytes
  );
}

// "Its ceiling is a setting of the machine: BMO_CARGO_TARGET_CEILING_GB ... and 200 where the environment names
// no positive whole number"; "never more than the filesystem can hold ... the lesser of the setting and what the
// filesystem holding the build root leaves the directory with the prune policy's room ... still free"
#[test]
fn the_ceiling_is_its_setting_and_never_more_than_its_filesystem_leaves_with_the_room_free() {
  let named =
    |given: &str| CeilingSetting::of(&HashMap::from([(CEILING_VARIABLE.to_owned(), given.to_owned())]));
  let policy = CeilingSetting {
    bytes: PRUNE.ceiling_gigabytes * GIGABYTE,
    named: false,
    deployments: None,
  };
  let room = PRUNE.ceiling_room_gigabytes * GIGABYTE;

  assert_eq!(
    named("300"),
    CeilingSetting {
      bytes: 300 * GIGABYTE,
      named: true,
      deployments: None,
    }
  );

  for unread in ["0", "-5", "none", ""] {
    assert_eq!(named(unread), policy, "{unread:?}");
  }

  assert_eq!(CeilingSetting::of(&HashMap::new()), policy);

  let roomy = Ceiling::of(policy, 100 * GIGABYTE, 1000 * GIGABYTE, None);

  assert_eq!((roomy.bytes, roomy.fits, roomy.room), (policy.bytes, 1100 * GIGABYTE - room, room));
  assert_eq!(Ceiling::of(policy, 100 * GIGABYTE, 100 * GIGABYTE, None).bytes, 200 * GIGABYTE - room);
  assert_eq!(Ceiling::of(policy, 10 * GIGABYTE, 10 * GIGABYTE, None).bytes, 0);

  // On the filesystem the test stands on, however large the setting.
  let scratch = tempfile::tempdir().unwrap();
  let held = directory_bytes(scratch.path());
  let free = disk_free_bytes(scratch.path());
  let any = CeilingSetting {
    bytes: u64::MAX,
    named: true,
    deployments: None,
  };

  assert!(Ceiling::of(any, held, free, None).bytes <= (held + free).saturating_sub(room));
}

// Under its ceiling the prune removes no more than its rules do.
#[test]
fn under_its_ceiling_the_enforcement_reads_and_removes_nothing() {
  let scratch = tempfile::tempdir().unwrap();
  let built = built(scratch.path());
  let held = directory_bytes(&built.root);
  let enforcement = enforce(&built.root, held, &Keepers::default(), true);

  assert!(enforcement.rules.is_empty());
  assert_eq!((enforcement.before, enforcement.after), (held, held));
  assert!(!enforcement.over());
  assert_eq!(directory_bytes(&built.root), held);
}

// "shared units ... then live checkouts' own units ... then live checkouts' target directories ... each taking its
// own in order of least recent read"; "It stops as soon as the directory holds no more than its ceiling"; "A
// removal that frees nothing is passed over"
#[test]
fn over_its_ceiling_shared_units_go_first_then_checkouts_units_each_by_least_recent_read_until_it_is_under()
{
  let scratch = tempfile::tempdir().unwrap();
  let built = built(scratch.path());
  let held = directory_bytes(&built.root);
  let shared = bytes_of(&built.shared_old) + bytes_of(&built.shared_new);
  // Over by one byte once both shared units are gone: checkout `a`'s unit, read before either shared one, is the
  // next to go, and the last.
  let ceiling = held - shared - 1;
  let enforcement = enforce(&built.root, ceiling, &Keepers::default(), true);

  assert_eq!(enforcement.rules.len(), 2, "{enforcement:?}");
  assert_eq!((enforcement.rules[0].count, enforcement.rules[0].bytes), (2, shared));
  assert_eq!(enforcement.rules[1].count, 1);
  assert!(!enforcement.over());
  assert!(none_exist(&built.shared_old) && none_exist(&built.shared_new) && none_exist(&built.a_unit));

  // The oldest shared unit is held by checkout `a`'s link, so removing it frees nothing and it stays.
  assert!(all_exist(&built.shared_linked));
  assert!(all_exist(&built.b_unit) && all_exist(&built.a_rest) && all_exist(&built.b_rest));
  assert_eq!(directory_bytes(&built.root), enforcement.after);
}

// "live checkouts' target directories: whatever else a live checkout's profile directories hold"; "It never
// removes Cargo's lock files and their queues ... and nothing outside the profile directories"
#[test]
fn then_the_checkouts_profile_directories_are_emptied_oldest_first_but_their_locks_and_records_stay() {
  let scratch = tempfile::tempdir().unwrap();
  let built = built(scratch.path());
  let enforcement = enforce(&built.root, 0, &Keepers::default(), true);
  let third = &enforcement.rules[2];

  // No checkout here is a close bench or a deployment's, so their rules after it find nothing to take.
  assert_eq!(enforcement.rules.len(), 9);
  assert!(enforcement.rules[3..].iter().all(|rule| rule.count == 0));
  assert_eq!(third.names, ["a-0123456789ab", "b-0123456789ab"]);
  assert!(none_exist(&built.a_unit) && none_exist(&built.b_unit));
  assert!(none_exist(&built.a_rest) && none_exist(&built.b_rest));
  assert!(all_exist(&built.locks) && all_exist(&built.records));

  // Checkout `a`'s link went with its directory, so the shared units' rule, run again, takes the unit it held;
  // nothing holds what is left, which is the locks and records alone.
  assert!(none_exist(&built.shared_linked));
  assert!(enforcement.over() && enforcement.holders.is_empty());
}

// A live checkout's directory under the build root holding `count` units from `first` on, read at `at`, carrying a
// deployment's mark where `deployment` says so; its units.
fn checkout_of(
  root: &Path,
  name: &str,
  first: u64,
  count: u64,
  at: i64,
  deployment: bool,
) -> Vec<Vec<PathBuf>> {
  let dir = root.join("checkouts").join(name);

  write(&dir.join(CHECKOUT_RECORD_NAME), 8, at);

  if deployment {
    write(&dir.join(DEPLOYMENT_MARK_NAME), 0, at);
  }

  (first..first + count).map(|index| unit(&dir.join("debug"), index, at)).collect()
}

// "It bounds the deployments' checkouts too, and takes from them last ... What a running deployment builds in
// stays whatever the directory holds, and its line and its event name it": a deployment's checkout read long
// before the working one goes only after it, and a running deployment's, read longest ago, stays and holds the rest
#[test]
fn the_deployments_checkouts_go_after_the_working_ones_and_a_running_one_stays_named_as_held() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let now = now();
  let running_dir = root.join("checkouts").join("deploying-0123456789ab");
  let running = checkout_of(&root, "deploying-0123456789ab", 1, 1, now - 60 * HOUR_MS, true);
  let deployment = checkout_of(&root, "deployed-0123456789ab", 2, 2, now - 50 * HOUR_MS, true);
  let working = checkout_of(&root, "working-0123456789ab", 4, 2, now - HOUR_MS, false);
  let keepers = Keepers {
    deploying: [running_dir.clone()].into(),
    ..Keepers::default()
  };
  let enforcement = enforce(&root, 0, &keepers, true);
  let said = &VERBS.prune;

  assert!(enforcement.over(), "{enforcement:?}");
  assert!(working.iter().chain(&deployment).all(|one| none_exist(one)));
  assert!(all_exist(&running[0]));
  assert_eq!(
    enforcement.rules.iter().map(|rule| rule.words).collect::<Vec<_>>(),
    [
      said.shared_units.as_str(),
      said.checkout_units.as_str(),
      said.checkout_dirs.as_str(),
      said.passed_units.as_str(),
      said.passed_dirs.as_str(),
      said.close_units.as_str(),
      said.close_dirs.as_str(),
      said.deployment_units.as_str(),
      said.deployment_dirs.as_str(),
    ]
  );
  assert_eq!(enforcement.rules[1].count, 2);
  assert_eq!(enforcement.rules[7].count, 2);
  assert_eq!(
    enforcement
      .holders
      .iter()
      .map(|holder| (holder.path.clone(), holder.by))
      .collect::<Vec<_>>(),
    [(running_dir, HeldBy::Deployment)]
  );
}

#[test]
fn a_projects_units_count_as_its_checkouts_and_stay_while_that_checkout_deploys() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let at = now() - 60 * HOUR_MS;
  let project = |checkout: &str, profile: &str, index| {
    let dir = root.join("checkouts").join(checkout);

    unit(&dir.join("projects/app-0123456789ab").join(profile), index, at)
  };
  let running = project("deploying-0123456789ab", "debug", 1);
  let working =
    ["debug", "x86_64-pc-windows-gnu/debug"].map(|profile| project("working-0123456789ab", profile, 2));
  let keepers = Keepers {
    deploying: [root.join("checkouts").join("deploying-0123456789ab")].into(),
    ..Keepers::default()
  };

  enforce(&root, 0, &keepers, true);

  assert!(working.iter().all(|one| none_exist(one)));
  assert!(all_exist(&running));
}

// A close bench goes after a checkout that passed lately: one unit over its ceiling, the bench read longest ago
// keeps its units and the passed checkout loses one; with more over, the bench's go too.
#[test]
fn a_close_bench_is_emptied_only_after_the_checkouts_that_passed_lately() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let now = now();
  let passed_checkout = scratch.path().join("passed");
  let name = checkout_target_name(&passed_checkout);
  let passed = checkout_of(&root, &name, 1, 1, now - HOUR_MS, false);
  let bench = checkout_of(&root, "bench-0123456789ab", 2, 1, now - 60 * HOUR_MS, false);

  write(&root.join("checkouts/bench-0123456789ab").join(CLOSE_MARK_NAME), 0, now - HOUR_MS);

  let held = directory_bytes(&root);
  let ceiling = ceiling_of(held - 1, None, held);
  let plan = CeilingPlan::of(&root, &[], ceiling, held, now, &[passed_checkout], Reading::ToTake);
  let enforcement = enforced(&root, plan, &Keepers::default(), true);

  assert!(!enforcement.over(), "{enforcement:?}");
  assert!(all_exist(&bench[0]) && none_exist(&passed[0]), "{enforcement:?}");
}

// "the working checkouts that passed a check lately go after every other working one": one unit over its ceiling,
// the passed checkout read longest ago keeps its units and another loses one.
#[test]
fn a_checkout_that_passed_lately_is_emptied_only_after_the_other_working_ones() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let now = now();
  let passed_checkout = scratch.path().join("passed");
  let name = checkout_target_name(&passed_checkout);
  let passed = checkout_of(&root, &name, 1, 1, now - 60 * HOUR_MS, false);
  let idle = checkout_of(&root, "idle-0123456789ab", 2, 1, now - HOUR_MS, false);
  let held = directory_bytes(&root);
  let ceiling = ceiling_of(held - 1, None, held);
  let plan = CeilingPlan::of(&root, &[], ceiling, held, now, &[passed_checkout], Reading::ToTake);
  let enforcement = enforced(&root, plan, &Keepers::default(), true);

  assert!(!enforcement.over(), "{enforcement:?}");
  assert!(all_exist(&passed[0]) && none_exist(&idle[0]));
}

// "It never removes ... the directory of a checkout whose command holds a seat of the machine's turn, as a whole
// suite does from its build through its last crate's tests": the checkout read longest ago stays while its suite
// holds the turn, and the event names it
#[test]
fn a_checkout_whose_command_holds_the_turn_stays_however_long_ago_it_was_read() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let now = now();
  let testing_dir = root.join("checkouts").join("testing-0123456789ab");
  let testing = checkout_of(&root, "testing-0123456789ab", 1, 2, now - 60 * HOUR_MS, false);
  let idle = checkout_of(&root, "idle-0123456789ab", 3, 2, now - HOUR_MS, false);
  let keepers = Keepers {
    turns: [testing_dir.clone()].into(),
    ..Keepers::default()
  };
  let enforcement = enforce(&root, 0, &keepers, true);

  assert!(enforcement.over(), "{enforcement:?}");
  assert!(idle.iter().all(|one| none_exist(one)));
  assert!(testing.iter().all(|one| all_exist(one)));
  assert_eq!(
    enforcement
      .holders
      .iter()
      .map(|holder| (holder.path.clone(), holder.by))
      .collect::<Vec<_>>(),
    [(testing_dir, HeldBy::Turn)]
  );
}

// A ticket stood in a lock's queue for a process of the test's own, which is how a waiter other than this
// process stands there.
fn stand_waiter(lock: &Path, checkout: &Path, waiter: u32) {
  let queue = PathBuf::from(format!("{}.queue", lock.display()));
  let entry = serde_json::json!({
    "checkout": checkout, "command": "check", "asked": now(), "pid": waiter, "checked": false,
  });

  std::fs::create_dir_all(&queue).unwrap();
  std::fs::write(queue.join(format!("{:015}-000001-{waiter}", now())), entry.to_string()).unwrap();
}

// "It never removes ... the directory of a checkout whose command ... waits for one; the directory of a checkout
// whose close stands in its repository's close line": over its ceiling, the holder's, the checking close's and
// the turn waiter's stay, and only the idle checkout's goes.
#[test]
fn the_checkouts_in_a_close_line_or_waiting_for_the_turn_stay_and_only_the_idle_one_goes() {
  let scratch = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(scratch.path()).unwrap();
  let (root, data) = (dir.join("build"), dir.join("data"));
  let lane = dir.join("lane.lock");
  let env = HashMap::from([("BMO_TESTBED_LOCK".to_owned(), lane.to_string_lossy().into_owned())]);
  let built_in: Vec<_> = ["holding", "lined", "waiting", "short", "idle"]
    .into_iter()
    .zip(0..)
    .map(|(name, at)| {
      let checkout = dir.join(name);

      std::fs::create_dir_all(&checkout).unwrap();
      git(&checkout, &["init", "-q"]);

      let name = checkout_target_name(&checkout);
      let units = checkout_of(&root, &name, at * 2 + 1, 2, now() - HOUR_MS, false);

      (checkout, root.join("checkouts").join(name), units)
    })
    .collect();
  let line = close_line_path(&data, &built_in[0].0).unwrap();

  std::fs::create_dir_all(line.parent().unwrap()).unwrap();

  let held = take_close_line(&CloseLineAsk {
    lines: vec![LineOf {
      lock: line.clone(),
      repository: "holding".to_owned(),
      checkout: built_in[0].0.to_string_lossy().into_owned(),
    }],
    env: HashMap::new(),
    say: &|_| {},
    notice_seconds: None,
    poll: None,
    watch: false,
  })
  .unwrap();
  let mut waiter = Command::new("sleep").arg("600").stdin(Stdio::null()).spawn().unwrap();

  // Stood after the sleeper started, so the moment in the ticket's name is its own.
  stand_waiter(&line, &built_in[1].0, waiter.id());
  stand_waiter(&lane, &built_in[2].0, waiter.id());

  // The record a holder writes beside its seat, here the first of the short commands'.
  let short = serde_json::json!({
    "checkout": &built_in[3].0, "command": "check", "asked": now(), "pid": std::process::id(),
  });

  std::fs::write(dir.join("lane-short.lock.holder"), short.to_string()).unwrap();
  let lined = read_close_line(&line);

  assert_eq!((lined.checking.len(), lined.waiting.len()), (1, 0));

  let keepers = Keepers::read(&root, &env, &data, &[]);
  let enforcement = enforce(&root, 0, &keepers, true);

  let _ = waiter.kill();
  let _ = waiter.wait();
  drop(held);

  assert!(enforcement.over(), "{enforcement:?}");
  assert!(built_in[..4].iter().all(|(_, _, units)| units.iter().all(|one| all_exist(one))));
  assert!(built_in[4].2.iter().all(|one| none_exist(one)));

  let held_by: HashMap<_, _> = enforcement.holders.iter().map(|holder| (&holder.path, holder.by)).collect();

  assert_eq!(held_by[&built_in[0].1], HeldBy::CloseLine);
  assert_eq!(held_by[&built_in[1].1], HeldBy::CloseLine);
  assert_eq!(held_by[&built_in[2].1], HeldBy::Turn);
  assert_eq!(held_by[&built_in[3].1], HeldBy::Turn);
}

// "BMO_CARGO_TARGET_DEPLOYMENT_CEILING_GB ... the prune policy's where the environment names no positive whole
// number. The policy's is 0, which sets none"
#[test]
fn the_deployments_ceiling_is_named_in_gigabytes_and_none_where_nothing_positive_is_named() {
  let named = |given: &str| {
    CeilingSetting::of(&HashMap::from([(DEPLOYMENT_CEILING_VARIABLE.to_owned(), given.to_owned())]))
      .deployments
  };

  assert_eq!(named("50"), Some(50 * GIGABYTE));

  for unread in ["0", "-5", "none", ""] {
    assert_eq!(named(unread), None, "{unread:?}");
  }

  assert_eq!(CeilingSetting::of(&HashMap::new()).deployments, None);
}

// "Where it names one, the enforcement holds them to it ... while they hold more, it removes their rebuildable
// output by two rules of their own ... in the same order of least recent read": the directory under its own
// ceiling, the deployments' checkouts one unit over theirs lose the unit read longest ago, and nothing else goes
#[test]
fn a_deployments_ceiling_takes_their_unit_read_longest_ago_and_nothing_of_the_working_checkouts() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let now = now();
  let older = checkout_of(&root, "older-0123456789ab", 1, 2, now - 50 * HOUR_MS, true);
  let newer = checkout_of(&root, "newer-0123456789ab", 3, 1, now - 2 * HOUR_MS, true);
  let working = checkout_of(&root, "working-0123456789ab", 4, 2, now - HOUR_MS, false);
  let unit_bytes = bytes_of(&newer[0]);
  let held = directory_bytes(&root);
  let enforcement = enforce_with(&root, held, Some(2 * unit_bytes), &Keepers::default(), true);

  assert!(!enforcement.over(), "{enforcement:?}");
  assert_eq!(older.iter().filter(|one| none_exist(one)).count(), 1);
  assert!(all_exist(&newer[0]) && working.iter().all(|one| all_exist(one)));
  assert_eq!(
    enforcement.rules.iter().map(|rule| (rule.words, rule.count)).collect::<Vec<_>>(),
    [(VERBS.prune.deployment_units.as_str(), 1)]
  );
}

// "It never removes ... anything in a profile directory whose build lock the prune does not hold"; the event
// names "a profile directory a build's lock holds"
#[test]
fn a_unit_in_a_profile_directory_whose_lock_the_prune_does_not_hold_stays_and_is_named_as_held() {
  let scratch = tempfile::tempdir().unwrap();
  let built = built(scratch.path());
  let held_profile = built.root.join("checkouts").join("b-0123456789ab").join("debug");
  // A build holds checkout `b`'s lock.
  let _building = try_flock(&held_profile.join(CARGO_BUILD_LOCK_NAME)).unwrap();
  let enforcement = enforce(&built.root, 0, &Keepers::default(), true);

  assert!(all_exist(&built.b_unit) && all_exist(&built.b_rest));
  assert!(none_exist(&built.a_unit) && none_exist(&built.a_rest));
  assert!(enforcement.over());
  assert_eq!(
    enforcement.holders,
    [Holder {
      path: held_profile,
      by: HeldBy::BuildLock,
      bytes: bytes_of(&built.b_unit) + bytes_of(&built.b_rest),
    }]
  );
}

// "--dry-run says what it would remove ... what enforcing the ceiling would take"; "A dry run therefore orders
// the removals as the run would"
#[test]
fn a_dry_run_removes_nothing_and_counts_what_the_run_then_removes() {
  let scratch = tempfile::tempdir().unwrap();
  let built = built(scratch.path());
  let held = directory_bytes(&built.root);
  let ceiling = held - bytes_of(&built.shared_old) - bytes_of(&built.shared_new) - 1;
  let dry = enforce(&built.root, ceiling, &Keepers::default(), false);

  assert_eq!(directory_bytes(&built.root), held);
  assert!(all_exist(&built.shared_old) && all_exist(&built.a_unit));

  let run = enforce(&built.root, ceiling, &Keepers::default(), true);

  assert_eq!(dry, run);
}

// "what was built or read since it was chosen stays": a unit used after the reading stays, the next read longest
// ago goes in its place, and the ceiling holds.
#[test]
fn a_unit_used_since_it_was_chosen_stays_and_the_next_oldest_goes_in_its_place() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let now = now();
  let older = unit(&root.join("debug"), 1, now - 60 * HOUR_MS);
  let newer = unit(&root.join("debug"), 2, now - 50 * HOUR_MS);
  let newest = unit(&root.join("debug"), 3, now - HOUR_MS);
  let held = directory_bytes(&root);
  let ceiling = ceiling_of(held - 1, None, held);
  let plan = CeilingPlan::of(&root, &[], ceiling, held, now, &[], Reading::ToTake);

  std::fs::write(&older[1], vec![b'b'; 64 * 1024]).unwrap();

  let enforcement = enforced(&root, plan, &Keepers::default(), true);

  assert!(!enforcement.over(), "{enforcement:?}");
  assert!(all_exist(&older) && none_exist(&newer) && all_exist(&newest));
}

#[test]
fn the_slack_alone_takes_nothing_from_a_deployments_checkout() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let now = now();
  let deployment = checkout_of(&root, "deployed-0123456789ab", 1, 1, now - 50 * HOUR_MS, true);
  let working = checkout_of(&root, "working-0123456789ab", 2, 1, now - HOUR_MS, false);
  let held = directory_bytes(&root);
  // Over by a byte, and a slack no removal of a working checkout's can reach.
  let ceiling = Ceiling {
    slack_percent: 90,
    ..ceiling_of(held - 1, None, held)
  };
  let plan = CeilingPlan::of(&root, &[], ceiling, held, now, &[], Reading::ToTake);

  enforced(&root, plan, &Keepers::default(), true);

  assert!(none_exist(&working[0]) && all_exist(&deployment[0]));
}

#[test]
fn a_directory_over_before_the_prunes_rules_is_emptied_to_the_slack_though_they_brought_it_under() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let profile = root.join("debug");
  let now = now();
  let units: Vec<_> = (1..=3)
    .map(|index| unit(&profile, index, now - (40 - index as i64) * HOUR_MS))
    .collect();
  let held = directory_bytes(&root);
  let ceiling = Ceiling {
    slack_percent: 50,
    ..ceiling_of(held - 1, None, held)
  };
  let gone: Vec<&Path> = units[0].iter().map(PathBuf::as_path).collect();
  let plan = CeilingPlan::of(&root, &gone, ceiling, held, now, &[], Reading::ToTake);
  let keepers = Keepers::default;
  let mut taker = Taker::new(TakeAsk {
    root: &root,
    keepers: &keepers,
    delete: &taking::delete,
    remove: true,
  });

  // The prune's rules' removal, which alone brings the directory under its ceiling.
  taker
    .take(&Removal::read(units[0].clone(), Vec::new(), &root, ReadBy::EveryFile, Reading::ToCount))
    .unwrap();
  plan.enforce(&mut taker);

  assert!(none_exist(&units[1]) && all_exist(&units[2]));
}

#[test]
fn deployments_over_their_own_ceiling_are_emptied_to_the_slack_below_it() {
  let scratch = tempfile::tempdir().unwrap();
  let root = scratch.path().join("build");
  let now = now();
  let deployment = checkout_of(&root, "deployed-0123456789ab", 1, 3, now - 50 * HOUR_MS, true);
  let held = directory_bytes(&root);
  let theirs: u64 = deployment.iter().map(|one| bytes_of(one)).sum();
  let ceiling = Ceiling {
    slack_percent: 50,
    ..ceiling_of(held * 2, Some(theirs - 1), held)
  };
  let plan = CeilingPlan::of(&root, &[], ceiling, held, now, &[], Reading::ToTake);

  enforced(&root, plan, &Keepers::default(), true);

  assert_eq!(deployment.iter().filter(|one| all_exist(one)).count(), 1);
}
