//! `cargo` and `prune` (docs/deploy.md, 「The Cargo build directory」): Cargo run over the shared build
//! directory the way every verb of the testbed runs it, and what no build reads any more removed from that
//! directory, chosen holding no lock and taken one thing at a time under Cargo's own build lock, waiting for none
//! and standing in no line, and its ceiling enforced; then the target directories of the deployments' build trees
//! that outlived their span; then the filesystem holding the build directory trimmed where its trim is due, so its
//! freed blocks go back to the drive it stands on. Its timer runs it every few minutes, and it prunes only where
//! the directory stands over its ceiling or its last prune is old enough. The invocation, the plan, the removal,
//! the enforcement and the locks are the suite crate's; this is the verbs' side of them.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use bmo_testbed_core::declaration::{Repository, root_of};
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::fence::LiveFence;
use bmo_testbed_core::languages::{cargo_compile_only, cargo_compiles, cargo_placeable};
use bmo_testbed_core::leftovers;
use bmo_testbed_core::placement::{PlaceAsk, Placement, kept_by_caller, runs_here};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::process::Ending;
use bmo_testbed_core::queue::{now_ms, try_flock};
use bmo_testbed_core::short_run::{BuiltAsk, Invocation};
use bmo_testbed_core::turn::{Env, Lane, NOT_RUN_EXIT_CODE, Race, StaysKind, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_deploy::deployment::DeployPlaces;
use bmo_testbed_deploy::expansion::{
  deployment_running, expansion_tree, idle_build_target, remove_build_target,
};
use bmo_testbed_record::{Record, say_unwritten};
use bmo_testbed_suite::built;
use bmo_testbed_suite::cargo::{run_cargo_moving, tests_stand_built, turn_name};
use bmo_testbed_suite::ceiling::{Ceiling, CeilingPlan, CeilingSetting, Enforcement, Keepers};
use bmo_testbed_suite::crates::cargo_target_root;
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use bmo_testbed_suite::fence::fence_run;
use bmo_testbed_suite::incremental::{IncrementalTrim, deployment_idle_limit, idle_limit};
use bmo_testbed_suite::prune::{
  BUILD_LOW_SENT_MARK_NAME, DAY_MS, HOUR_MS, MINUTE_MS, OVER_SENT_MARK_NAME, PLACED_LOW_SENT_MARK_NAME,
  PLACED_SWEPT_MARK_NAME, PRUNE_LOCK_NAME, PRUNED_MARK_NAME, PrunePlan, TRIM_LOCK_NAME, TRIMMED_MARK_NAME,
  directory_bytes, disk_free_bytes, disk_size_bytes, keeps_access_times, mark, marked_at, placed_floor,
  plan_clear, plan_prune,
};
use bmo_testbed_suite::shared_units::usable_units;
use bmo_testbed_suite::taking::{self, Reading, TakeAsk, Taker};
use serde_json::json;

use crate::main_copies::MainCopies;
use crate::placement::{FarDisk, MachinePlacement, PlacedMachines, PlacementSettings, named_paths};
use crate::placement_of;
use crate::said::Said;
use crate::words::{BINARY, PruneArgs};

// The words that run a Cargo command as this verb.
fn as_verb(words: &[String]) -> Vec<String> {
  [BINARY.to_owned(), "cargo".to_owned()]
    .into_iter()
    .chain(words.iter().cloned())
    .collect()
}

// The line saying what a command whose built files are read here may run instead.
fn built_stays(words: &[String]) -> String {
  if !cargo_compile_only(words) {
    return LANES.placed.stays_build.clone();
  }

  let command = [BINARY, "cargo", "--compile-only"]
    .into_iter()
    .chain(words.iter().map(String::as_str))
    .map(|word| shlex::try_quote(word).map_or_else(|_| word.to_owned(), |word| word.into_owned()))
    .collect::<Vec<_>>()
    .join(" ");

  fill_marks(&LANES.placed.stays_build_compile_only, &[("command", &command)])
}

/// Where a Cargo command goes before it asks for its turn.
pub(crate) enum Way {
  /// The machine's placement is asked about it.
  Placed,
  /// It stays on this machine, for the reason `status` tells where it has one, with the line saying why where
  /// there is one to say.
  Here(Option<StaysKind>, Option<String>),
}

/// Where a Cargo command started in the checkout at `root` goes; a command that compiles nothing stands in no
/// line, so nothing is said of it.
pub(crate) fn way_of(
  words: &[String],
  compile_only: bool,
  root: &Path,
  env: &Env,
  place: &dyn Placement,
) -> Way {
  if !cargo_compiles(words) {
    return Way::Here(None, None);
  }

  if kept_by_caller(env) {
    return Way::Here(Some(StaysKind::Caller), place.stays(&LANES.placed.stays_caller));
  }

  if runs_here(env) {
    return Way::Here(None, None);
  }

  if compile_only || cargo_placeable(words) {
    return match named_paths::why_held(&as_verb(words), root, env, place) {
      Some(line) => Way::Here(Some(StaysKind::AbsolutePath), place.stays(&line)),
      None => place
        .keeps_every_run()
        .map_or(Way::Placed, |line| Way::Here(Some(StaysKind::LocalNeed), Some(line))),
    };
  }

  Way::Here(Some(StaysKind::ResultFiles), place.stays(&built_stays(words)))
}

/// `cargo`: Cargo's own code, 75 where the turn did not come. A command that tests, checks or lints, or one its
/// caller marked `--compile-only`, is placed first where the machine's placement sends it elsewhere
/// (docs/testbed.md, 「A run on another machine」), and runs there as this same verb of that machine's testbed.
/// 2, nothing run, where the mark stands on a command whose product is more than its diagnostics.
pub fn cargo(words: &[String], compile_only: bool) -> u8 {
  if compile_only && !cargo_compile_only(words) {
    eprintln!("{}", LANES.placed.compile_only_refused);
    return REFUSED_EXIT_CODE;
  }

  fence_run(&mut LiveFence);

  let here = std::env::current_dir().unwrap_or_default();
  let root = root_of(&here).unwrap_or(here);
  let env = process_env();
  let roots = [root.clone()];
  let mains = MainCopies::new(&roots, &env);

  // What compiles reads the neighbours.
  if cargo_compiles(words)
    && let Err(why) = mains.bring_up()
  {
    eprintln!("{why}");
    return NOT_RUN_EXIT_CODE;
  }

  let code = placed_cargo(words, compile_only, &root, &env, &mains);

  mains.say_end(code);
  code
}

fn placed_cargo(
  words: &[String],
  compile_only: bool,
  root: &Path,
  env: &Env,
  mains: &MainCopies<'_>,
) -> u8 {
  let mut race = Race::default();
  // Placing the run and taking its turn share the one answer.
  let built = BuiltAsk::new(tests_stand_built);

  // Only a command that compiles stands in a line, so only one is placed or said to stay.
  if cargo_compiles(words) {
    let place = placement_of(env, root);

    match way_of(words, compile_only, root, env, place.as_ref()) {
      Way::Here(why, line) => {
        if let Some(line) = line {
          eprintln!("{line}");
        }

        race = why.map_or_else(Race::default, |why| place.kept_race(why));
      }
      Way::Placed => {
        let command = as_verb(words);
        let turn = turn_name(words);
        let target = env.get("CARGO_BUILD_TARGET").map(String::as_str);
        let build = built::kind(words, target);
        let invocation = Invocation {
          words: std::iter::once("cargo".to_owned()).chain(words.iter().cloned()).collect(),
          dir: root.to_path_buf(),
          own_build: false,
          stands_built: Some(built.clone()),
        };
        let ask = PlaceAsk {
          asked: Instant::now(),
          command: &command,
          adapter: None,
          lane: Lane::Wide,
          programs: &[],
          cwd: root.to_path_buf(),
          env,
          turn: Some(&turn),
          invocation: Some(&invocation),
          begun: None,
          build: build.as_deref(),
        };
        let mut ran = NOT_RUN_EXIT_CODE;
        let ended =
          place.place_moving(&ask, &mut |race| ran = cargo_in_place(root, words, race, &built, mains));

        return ended.map_or(ran, |there| there.code);
      }
    }
  }

  cargo_in_place(root, words, &race, &built, mains)
}

fn cargo_tests(words: &[String]) -> bool {
  words.first().is_some_and(|first| first == "test" || first == "t")
}

// Cargo in this checkout: the moved copies set up first, and a test run that failed while one moved run once
// more.
fn cargo_in_place(
  root: &Path,
  words: &[String],
  race: &Race,
  built: &BuiltAsk,
  mains: &MainCopies<'_>,
) -> u8 {
  if !cargo_compiles(words) {
    return run_cargo_moving(root, words, race, built);
  }

  let ran = if cargo_tests(words) {
    // A copy moved under the first run, so whether the build stands built is asked anew for the second.
    let anew = BuiltAsk::new(tests_stand_built);

    mains.run_here(|code| *code, &mut |again| {
      run_cargo_moving(root, words, race, if again { &anew } else { built })
    })
  } else {
    mains.set_up_read().map(|()| run_cargo_moving(root, words, race, built))
  };

  ran.unwrap_or_else(|lines| {
    lines.iter().for_each(|line| eprintln!("{line}"));
    NOT_RUN_EXIT_CODE
  })
}

pub(crate) fn gigabytes(bytes: u64) -> String {
  fill_marks(&VERBS.prune.gigabytes, &[("size", &format!("{:.1}", bytes as f64 / 1e9))])
}

// What a prune says it removed, or would.
fn said_of(
  root: &Path,
  args: &PruneArgs,
  days: f64,
  hours: f64,
  plan: &PrunePlan,
  verb: &str,
) -> Vec<String> {
  let said = &VERBS.prune;
  let checkouts: Vec<String> = plan
    .checkouts
    .iter()
    .map(|dir| dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default())
    .collect();
  let what = if args.all {
    said.everything.clone()
  } else {
    fill_marks(&said.spans, &[("days", &days.to_string()), ("hours", &hours.to_string())])
  };
  let named = if checkouts.is_empty() {
    String::new()
  } else {
    fill_marks(&said.named, &[("names", &checkouts.join(", "))])
  };
  let cleared = if args.all {
    fill_marks(&said.cleared, &[("count", &plan.cleared.len().to_string())])
  } else {
    String::new()
  };

  vec![
    fill_marks(&said.heading, &[("root", &root.to_string_lossy()), ("what", &what), ("verb", verb)]),
    fill_marks(
      &said.counts,
      &[
        ("units", &plan.units.len().to_string()),
        ("incremental", &plan.incremental.len().to_string()),
        ("loose", &plan.loose.len().to_string()),
        ("checkouts", &plan.checkouts.len().to_string()),
        ("named", &named),
        ("cleared", &cleared),
        ("stray", &plan.stray_targets.len().to_string()),
      ],
    ),
    fill_marks(&said.bytes, &[("size", &gigabytes(plan.bytes))]),
  ]
}

// What the holders of what the enforcement left say, each with about how much disk it holds.
fn holders_said(enforcement: &Enforcement) -> String {
  let said = &VERBS.prune;

  if enforcement.holders.is_empty() {
    return said.no_holder.clone();
  }

  enforcement
    .holders
    .iter()
    .map(|holder| {
      fill_marks(
        &said.holder,
        &[
          ("path", &holder.path.to_string_lossy()),
          ("by", holder.by.words()),
          ("size", &gigabytes(holder.bytes)),
        ],
      )
    })
    .collect::<Vec<_>>()
    .join("; ")
}

// What the enforcement of the ceiling says: the ceiling and how it was computed, what the directory held
// against it, and where it was over, what each rule removed, or would, and what holds what is left.
fn said_of_ceiling(enforcement: &Enforcement, verb: &str) -> Vec<String> {
  let said = &VERBS.prune;
  let ceiling = &enforcement.ceiling;
  let shown = gigabytes(ceiling.bytes);
  let set = fill_marks(
    if ceiling.setting.named { &said.ceiling_named } else { &said.ceiling_policy },
    &[("set", &gigabytes(ceiling.setting.bytes))],
  );
  let fits = fill_marks(
    if ceiling.setting.bytes <= ceiling.fits {
      &said.ceiling_within
    } else {
      &said.ceiling_lowered
    },
    &[("fits", &gigabytes(ceiling.fits)), ("room", &gigabytes(ceiling.room))],
  );
  let mut lines = vec![
    fill_marks(&said.ceiling, &[("ceiling", &shown), ("set", &set), ("fits", &fits)]),
    fill_marks(&said.held, &[("held", &gigabytes(enforcement.before)), ("ceiling", &shown)]),
  ];

  if enforcement.rules.is_empty() {
    return lines;
  }

  lines.push(fill_marks(
    &said.enforce_heading,
    &[("target", &gigabytes(enforcement.target)), ("verb", verb)],
  ));

  for rule in &enforcement.rules {
    let named = if rule.names.is_empty() {
      String::new()
    } else {
      fill_marks(&said.named, &[("names", &rule.names.join(", "))])
    };

    lines.push(fill_marks(
      &said.enforced,
      &[
        ("count", &rule.count.to_string()),
        ("rule", rule.words),
        ("named", &named),
        ("size", &gigabytes(rule.bytes)),
      ],
    ));
  }

  lines.push(fill_marks(
    &said.enforced_held,
    &[
      ("held", &gigabytes(enforcement.before)),
      ("after", &gigabytes(enforcement.after)),
      ("ceiling", &shown),
    ],
  ));

  if enforcement.over() {
    lines.push(fill_marks(
      &said.still_over,
      &[
        ("over", &gigabytes(enforcement.after - ceiling.bytes)),
        ("holders", &holders_said(enforcement)),
      ],
    ));
  }

  lines
}

// The mark at `marked` of the last time a warning went out taken away, the state it warns of gone, so the warning
// goes out at once the next time that state comes.
pub(crate) fn forget_sent(marked: &Path) {
  // A mark that stands nowhere is the state this asks for.
  let _ = std::fs::remove_file(marked);
}

// Whether a warning whose last sending the mark at `marked` records goes out at `now` for a state that stands: where
// no mark says it went out since the state last went, or the mark is the prune policy's due span old or more. The
// mark is written where it goes out.
pub(crate) fn sent_due(marked: &Path, now: i64) -> bool {
  if marked_at(marked).is_some_and(|sent| now - sent < PRUNE.due_hours * HOUR_MS) {
    return false;
  }

  mark(marked);
  true
}

// What holds what the enforcement left, as an event's `holders` names it.
fn holders_listed(enforcement: &Enforcement) -> Vec<serde_json::Value> {
  enforcement
    .holders
    .iter()
    .map(|holder| json!({ "path": holder.path, "by": holder.by.code(), "bytes": holder.bytes }))
    .collect()
}

// `cargo-target-over-ceiling` sent to the hook where the enforcement left the directory at `root` over its
// ceiling and the event is due, naming what holds what is left; its mark taken away where the enforcement left
// the directory within its ceiling.
fn send_over(root: &Path, enforcement: &Enforcement, hook: &Hook) {
  let marked = root.join(OVER_SENT_MARK_NAME);

  if !enforcement.over() {
    forget_sent(&marked);
    return;
  }

  if !sent_due(&marked, now_ms()) {
    return;
  }

  let ceiling = enforcement.ceiling.bytes;

  hook.send(&Event {
    name: "cargo-target-over-ceiling",
    commit: None,
    summary: fill_marks(
      &VERBS.prune.over,
      &[
        ("root", &root.to_string_lossy()),
        ("held", &gigabytes(enforcement.after)),
        ("ceiling", &gigabytes(ceiling)),
        ("holders", &holders_said(enforcement)),
      ],
    ),
    detail: json!({
      "bytes": enforcement.after,
      "ceiling_bytes": ceiling,
      "holders": holders_listed(enforcement),
    }),
  });
}

// The free disk a prune is to leave on the disk holding the build directory, in bytes: the floor laid at the build
// root, else the room the policy's ceiling leaves.
fn disk_floor(laid: Option<u64>) -> u64 {
  laid.unwrap_or(PRUNE.ceiling_room_gigabytes.saturating_mul(1_000_000_000))
}

// The mark of `build-disk-low` at `root` taken away where `free` stands the policy's margin or more above the floor,
// so a disk hovering about its floor is not told of anew each time it crosses.
fn forget_disk_recovered(root: &Path, free: u64, floor: u64) {
  if free >= floor.saturating_add(PRUNE.placed_disk_margin_gigabytes.saturating_mul(1_000_000_000)) {
    forget_sent(&root.join(BUILD_LOW_SENT_MARK_NAME));
  }
}

// `build-disk-low` sent to the hook where the prune of the directory at `root` left its disk with `free` below the
// floor and the event is due, saying why the prune could not make the room.
fn send_disk_low(root: &Path, enforcement: &Enforcement, free: u64, floor: u64, hook: &Hook) {
  forget_disk_recovered(root, free, floor);

  if free >= floor || !sent_due(&root.join(BUILD_LOW_SENT_MARK_NAME), now_ms()) {
    return;
  }

  let said = &VERBS.prune;
  let ceiling = enforcement.ceiling.bytes;
  let why = if enforcement.over() {
    fill_marks(&said.disk_low_held, &[("holders", &holders_said(enforcement))])
  } else {
    said.disk_low_outside.clone()
  };

  hook.send(&Event {
    name: "build-disk-low",
    commit: None,
    summary: fill_marks(
      &said.disk_low_summary,
      &[
        ("root", &root.to_string_lossy()),
        ("free", &gigabytes(free)),
        ("floor", &gigabytes(floor)),
        ("held", &gigabytes(enforcement.after)),
        ("ceiling", &gigabytes(ceiling)),
        ("why", &why),
      ],
    ),
    detail: json!({
      "path": root,
      "free_bytes": free,
      "floor_bytes": floor,
      "bytes": enforcement.after,
      "ceiling_bytes": ceiling,
      "holders": holders_listed(enforcement),
    }),
  });
}

/// The ceiling a prune holds the shared build directory to: the size it is set to, and how the free space of the
/// filesystem holding the directory is read, since the ceiling is never more than what leaves the policy's room
/// free there (docs/deploy.md, 「The Cargo build directory」).
#[derive(Clone, Copy)]
pub struct CeilingAsk<'a> {
  pub setting: CeilingSetting,
  /// What the filesystem holding a path has free for this account, in bytes.
  pub free: &'a dyn Fn(&Path) -> u64,
  /// The size of that filesystem, in bytes.
  pub size: &'a dyn Fn(&Path) -> u64,
  /// The placement floor laid at the build root, in bytes.
  pub floor: Option<u64>,
}

impl CeilingAsk<'static> {
  /// The ceiling the environment sets, against the free space the disk itself answers and the floor laid at
  /// `root`.
  pub fn of(env: &Env, root: &Path) -> Self {
    Self {
      setting: CeilingSetting::of(env),
      free: &disk_free_bytes,
      size: &disk_size_bytes,
      floor: placed_floor(root),
    }
  }
}

// The checkouts whose check passed within the policy's span before `now`, as this machine's record holds them; none
// where the record does not read.
fn passed_lately(now: i64) -> Vec<PathBuf> {
  Record::open(&data_root())
    .and_then(|record| record.passed_checkouts(now - PRUNE.passed_hours * HOUR_MS))
    .map_err(|why| say_unwritten(&why))
    .unwrap_or_default()
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

// The shared build directory pruned at `root` and, unless it is cleared whole, its ceiling enforced: what it
// says, a refusal where its disk keeps no access times.
fn prune_shared(
  args: &PruneArgs,
  root: &Path,
  (days, hours): (f64, f64),
  ceiling: CeilingAsk<'_>,
  deployments: &Deployments,
  hook: &Hook,
) -> (Said, Option<Enforcement>) {
  let CeilingAsk {
    setting,
    free: free_of,
    floor,
    ..
  } = ceiling;
  let said = &VERBS.prune;
  let shown = root.to_string_lossy();

  if !root.exists() {
    let gone = Said {
      out: vec![fill_marks(&said.gone, &[("root", &shown)])],
      ..Said::default()
    };

    return (gone, None);
  }

  if !args.all && !keeps_access_times(root) {
    let refused = Said {
      err: vec![fill_marks(&said.noatime, &[("root", &shown)])],
      code: REFUSED_EXIT_CODE,
      ..Said::default()
    };

    return (refused, None);
  }

  let keepers = || Keepers::read(root, &process_env(), &data_root(), &deployments.building());
  let before = free_of(root);
  let now = now_ms();
  // Made before anything is measured, since it first deletes what an earlier prune left half deleted.
  let mut taker = Taker::new(TakeAsk {
    root,
    keepers: &keepers,
    delete: &taking::delete,
    remove: !args.dry_run,
  });
  let reading = if args.dry_run { Reading::ToCount } else { Reading::ToTake };
  let planned = if args.all {
    plan_clear(root)
  } else {
    let older = (days * DAY_MS as f64) as i64;
    let incremental = (hours * HOUR_MS as f64) as i64;

    plan_prune(root, older, now, incremental, &deployments.building(), reading)
  };
  // What the enforcement of the ceiling may remove is read before the plan is carried out, and is read at all
  // where the directory stands over its ceiling before that.
  let enforcing = (!args.all).then(|| {
    // Read beside the free space, since builds write while the plan is made.
    let held = directory_bytes(root);
    let ceiling = Ceiling::of(setting, held, free_of(root), floor);

    CeilingPlan::of(root, &planned.paths(), ceiling, held, now, &passed_lately(now), reading)
  });
  let went = planned.apply(&mut taker);
  let enforcement = enforcing.map(|enforcing| enforcing.enforce(&mut taker));
  let verb = if args.dry_run { &said.dry } else { &said.removed };
  let mut answer = Said {
    out: said_of(root, args, days, hours, &went, verb),
    ..Said::default()
  };

  if !args.dry_run {
    answer.out.push(fill_marks(
      &said.free,
      &[("before", &gigabytes(before)), ("after", &gigabytes(free_of(root)))],
    ));
  }

  if let Some(enforcement) = &enforcement {
    answer.out.extend(said_of_ceiling(enforcement, verb));
  }

  if !args.dry_run {
    answer.out.extend(said_of_taking(&taker));

    if let Some(enforcement) = &enforcement {
      send_over(root, enforcement, hook);
    }
  }

  if !args.all {
    answer.out.push(said_of_store(root));
  }

  (answer, enforcement.filter(|_| !args.dry_run))
}

// What the removals left for builds: the profile directories a build held, the paths that could not be moved,
// how many stayed for being used since they were chosen, and the longest a build lock was held.
fn said_of_taking(taker: &Taker<'_>) -> Vec<String> {
  let said = &VERBS.prune;

  for profile in taker.locked() {
    eprintln!("{}", fill_marks(&said.locked, &[("profile", &profile.to_string_lossy())]));
  }

  let mut lines: Vec<String> = taker
    .unmoved()
    .iter()
    .map(|(path, why)| {
      fill_marks(&said.build_not_removed, &[("target", &path.to_string_lossy()), ("why", why)])
    })
    .collect();

  lines.push(fill_marks(&said.used_since, &[("count", &taker.used().to_string())]));
  lines.push(fill_marks(
    &said.held_longest,
    &[("millis", &taker.longest_hold().as_millis().to_string())],
  ));
  lines
}

// How many of the shared store's units a new checkout can be laid, as it stands now.
fn said_of_store(root: &Path) -> String {
  let (usable, held) = usable_units(root);

  fill_marks(
    &VERBS.prune.store_usable,
    &[("usable", &usable.to_string()), ("held", &held.to_string())],
  )
}

/// The deployments whose build trees the prune reads (docs/deploy.md, 「The Cargo build directory」): the
/// places of every checkout of the machine's registry whose declaration deploys, a deploy root several
/// checkouts name read once, and the line saying why none were read where the registry does not read.
#[derive(Debug, Default)]
pub struct Deployments {
  pub places: Vec<DeployPlaces>,
  pub unread: Option<String>,
}

impl Deployments {
  /// The deployments the registry at `registry` names.
  pub fn of_registry(registry: &Path, env: &Env) -> Self {
    let checkouts = match read_registry(registry, env) {
      Ok(checkouts) => checkouts,
      Err(fault) => {
        return Self {
          places: Vec::new(),
          unread: Some(fill_marks(&VERBS.prune.registry_unread, &[("why", &fault.to_string())])),
        };
      }
    };
    let mut places: Vec<DeployPlaces> = Vec::new();

    for checkout in checkouts {
      let Some(found) = Repository::read(&checkout).ok().and_then(|repo| DeployPlaces::of(&repo, env).ok())
      else {
        continue;
      };

      if !places.iter().any(|held| held.deploy_root == found.deploy_root) {
        places.push(found);
      }
    }

    Self {
      places,
      unread: None,
    }
  }

  /// The checkouts and build trees the deployments that are running build in.
  pub fn building(&self) -> Vec<PathBuf> {
    self
      .places
      .iter()
      .filter(|places| deployment_running(&places.progress))
      .flat_map(|places| [places.source.clone(), expansion_tree(&places.deploy_dir, &places.source)])
      .collect()
  }
}

// The deployments' build trees' target directories that outlived their span, removed or, in a dry run, named.
fn prune_build_targets(args: &PruneArgs, deployments: &Deployments, now: i64) -> Vec<String> {
  let said = &VERBS.prune;
  let days = PRUNE.deploy_build_days;
  let verb = if args.dry_run { &said.dry } else { &said.removed };
  let mut lines = vec![fill_marks(&said.build_heading, &[("days", &days.to_string()), ("verb", verb)])];

  if let Some(unread) = &deployments.unread {
    lines.push(unread.clone());
  }

  let mut names = Vec::new();
  let mut bytes = 0;
  let mut failed = Vec::new();

  for places in &deployments.places {
    let Some(target) = idle_build_target(places, now, days * DAY_MS) else { continue };
    let held = directory_bytes(&target);
    let removed = if args.dry_run { Ok(()) } else { remove_build_target(places, &target) };

    match removed {
      Ok(()) => {
        names.push(
          places
            .deploy_root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        );
        bytes += held;
      }
      Err(why) => failed.push(fill_marks(
        &said.build_not_removed,
        &[("target", &target.to_string_lossy()), ("why", &why)],
      )),
    }
  }

  let named = if names.is_empty() {
    String::new()
  } else {
    fill_marks(&said.named, &[("names", &names.join(", "))])
  };

  lines.push(fill_marks(
    &said.build_counts,
    &[("count", &names.len().to_string()), ("named", &named), ("size", &gigabytes(bytes))],
  ));
  lines.extend(failed);
  lines
}

/// The filesystem holding `root` trimmed with the command `trim`, `root` handed as its last word (docs/deploy.md,
/// 「The Cargo build directory」): the line saying what the command said, and, where it did not run or failed, a
/// `disk-trim-failed` event to the hook; nothing where `trim` names no command. The command takes `lock` as its
/// standard input, so the lock stays held until the trim ends, even where this process dies first.
fn trim_filesystem(root: &Path, trim: &[String], lock: File, hook: &Hook) -> Option<String> {
  let said = &VERBS.prune;
  let shown = root.to_string_lossy();
  let (program, words) = trim.split_first()?;
  let ran = Command::new(program).args(words).arg(root).stdin(Stdio::from(lock)).output();
  let failure = match &ran {
    Ok(done) if done.status.success() => {
      let told = String::from_utf8_lossy(&done.stdout).trim().to_owned();

      return Some(fill_marks(&said.trimmed, &[("path", &shown), ("said", &told)]));
    }
    Ok(done) => {
      let told = String::from_utf8_lossy(&done.stderr).trim().to_owned();

      if told.is_empty() { done.status.to_string() } else { told }
    }
    Err(why) => why.to_string(),
  };

  hook.send(&Event {
    name: "disk-trim-failed",
    commit: None,
    summary: fill_marks(&said.trim_failed_summary, &[("path", &shown), ("said", &failure)]),
    detail: json!({ "path": shown, "said": failure }),
  });

  Some(fill_marks(&said.trim_failed, &[("path", &shown), ("said", &failure)]))
}

/// The filesystem holding `root` trimmed with the command `trim` where its last trim began the prune policy's span
/// ago or more, none is recorded or `args` clears the whole directory, its mark written as the trim begins; the line
/// saying when it was last trimmed otherwise, or that a trim is running, one at a time running at a build root.
pub fn trim_when_due(args: &PruneArgs, root: &Path, trim: &[String], hook: &Hook) -> Option<String> {
  let Some(lock) = try_flock(&root.join(TRIM_LOCK_NAME)) else {
    return Some(fill_marks(&VERBS.prune.trim_running, &[("path", &root.to_string_lossy())]));
  };
  let marked = root.join(TRIMMED_MARK_NAME);
  let since = marked_at(&marked).map(|began| now_ms() - began);

  if !args.all
    && let Some(since) = since
    && since < PRUNE.trim_hours * HOUR_MS
  {
    return Some(fill_marks(
      &VERBS.prune.trim_waits,
      &[
        ("path", &root.to_string_lossy()),
        ("minutes", &(since / MINUTE_MS).to_string()),
        ("hours", &PRUNE.trim_hours.to_string()),
      ],
    ));
  }

  mark(&marked);
  trim_filesystem(root, trim, lock, hook)
}

/// Where `args` asks for a prune only where one is due and none is at `now` (docs/deploy.md, 「The Cargo build
/// directory」): the line saying what the directory at `root` holds of its ceiling under `ceiling` and how long ago
/// it was last pruned. None where the prune is to run: it was not asked to wait for its due, the directory does not
/// exist or holds no mark of a prune, its last prune ended the prune policy's span ago or more, or the directory or
/// its deployments' checkouts hold more than their ceilings.
pub fn not_due(args: &PruneArgs, root: &Path, ceiling: CeilingAsk<'_>, now: i64) -> Option<String> {
  let CeilingAsk {
    setting,
    free,
    floor,
    ..
  } = ceiling;

  if !args.when_due || !root.exists() {
    return None;
  }

  let since = now - marked_at(&root.join(PRUNED_MARK_NAME))?;

  if since >= PRUNE.due_hours * HOUR_MS {
    return None;
  }

  let held = directory_bytes(root);
  let ceiling = Ceiling::of(setting, held, free(root), floor);
  let shown = gigabytes(ceiling.bytes);
  // The deployments' checkouts are read only where the machine sets them a ceiling of their own.
  let over = held > ceiling.bytes
    || (setting.deployments.is_some()
      && CeilingPlan::of(root, &[], ceiling, held, now, &[], Reading::ToCount).is_over());

  (!over).then(|| {
    fill_marks(
      &VERBS.prune.not_due,
      &[
        ("root", &root.to_string_lossy()),
        ("held", &gigabytes(held)),
        ("ceiling", &shown),
        ("minutes", &(since / MINUTE_MS).to_string()),
      ],
    )
  })
}

// The incremental state held down (docs/deploy.md, 「The Cargo build directory」): what it says, nothing where it
// took nothing. A clear takes none, and a prune that is to be refused removes nothing.
fn trim_incremental(
  args: &PruneArgs,
  root: &Path,
  deployments: &Deployments,
  ceiling: CeilingAsk<'_>,
  now: i64,
) -> Vec<String> {
  if args.all || !root.exists() || spans_refused(args).is_some() || !keeps_access_times(root) {
    return Vec::new();
  }

  let said = &VERBS.prune;
  let verb = if args.dry_run { &said.dry } else { &said.removed };
  let keepers = || Keepers::read(root, &process_env(), &data_root(), &deployments.building());
  let mut taker = Taker::new(TakeAsk {
    root,
    keepers: &keepers,
    delete: &taking::delete,
    remove: !args.dry_run,
  });
  let trimmed = IncrementalTrim {
    root,
    now,
    idle_limit: idle_limit(),
    deployment_limit: deployment_idle_limit((ceiling.free)(root), (ceiling.size)(root), ceiling.floor),
    passed: &passed_lately(now),
  }
  .run(&mut taker);
  let mut lines = Vec::new();
  // Said only where this pass took a build lock or left something.
  let left = if !args.dry_run && (!taker.longest_hold().is_zero() || taker.used() > 0) {
    said_of_taking(&taker)
  } else {
    Vec::new()
  };

  if trimmed.superseded > 0 {
    lines.push(fill_marks(
      &said.superseded,
      &[
        ("count", &trimmed.superseded.to_string()),
        ("verb", verb),
        ("size", &gigabytes(trimmed.superseded_bytes)),
      ],
    ));
  }

  for taken in &trimmed.idle {
    let line = if taken.deployments { &said.idle_deployments } else { &said.idle };

    lines.push(fill_marks(
      line,
      &[
        ("limit", &gigabytes(taken.limit)),
        ("count", &taken.names.len().to_string()),
        ("verb", verb),
        ("names", &taken.names.join(", ")),
        ("size", &gigabytes(taken.bytes)),
      ],
    ));
  }

  lines.extend(left);
  lines
}

/// What every run of `prune` does at `now` before it is asked whether the rest is due, which `not_due` then
/// answers: the incremental state of the build directory at `root` held down, and what it says of that.
pub fn trim_then_not_due(
  args: &PruneArgs,
  root: &Path,
  deployments: &Deployments,
  ceiling: CeilingAsk<'_>,
  now: i64,
) -> (Vec<String>, Option<String>) {
  let trimmed = trim_incremental(args, root, deployments, ceiling, now);
  let waits = not_due(args, root, ceiling, now);

  // A run with nothing due ends here, so a disk that has recovered since it was told of is forgotten here.
  if waits.is_some() && !args.dry_run {
    forget_disk_recovered(root, (ceiling.free)(root), disk_floor(ceiling.floor));
  }

  (trimmed, waits)
}

fn spans(args: &PruneArgs) -> (f64, f64) {
  (
    args.older_than.unwrap_or(PRUNE.older_than_days as f64),
    args.incremental_older_than.unwrap_or(PRUNE.incremental_hours as f64),
  )
}

// Why the spans `args` names are refused, where they are.
fn spans_refused(args: &PruneArgs) -> Option<String> {
  let said = &VERBS.prune;
  let (days, hours) = spans(args);

  if !hours.is_finite() || hours <= 0.0 {
    return Some(said.no_hours.clone());
  }

  (!days.is_finite() || days <= PRUNE.relatime_days as f64)
    .then(|| fill_marks(&said.too_short, &[("days", &PRUNE.relatime_days.to_string())]))
}

/// `prune` over the build directory at `root`, its ceiling set to `ceiling`, and the build trees of `deployments`,
/// then, unless it was a dry run, its mark written and, unless `args` waits for a prune's due as the timer does, the
/// filesystem holding `root` trimmed with the command `trim` where its trim is due: what it says and the code it
/// ends with.
pub fn prune_in(
  args: &PruneArgs,
  root: &Path,
  deployments: &Deployments,
  trim: &[String],
  ceiling: CeilingAsk<'_>,
  hook: &Hook,
) -> Said {
  if let Some(line) = spans_refused(args) {
    return Said {
      err: vec![line],
      code: REFUSED_EXIT_CODE,
      ..Said::default()
    };
  }

  let (days, hours) = spans(args);
  let (mut answer, enforcement) = prune_shared(args, root, (days, hours), ceiling, deployments, hook);

  if answer.code == REFUSED_EXIT_CODE {
    return answer;
  }

  answer.out.extend(prune_build_targets(args, deployments, now_ms()));

  // Judged once everything the prune removes is gone; a clear and a dry run enforce nothing and judge nothing.
  if let Some(enforcement) = enforcement {
    send_disk_low(root, &enforcement, (ceiling.free)(root), disk_floor(ceiling.floor), hook);
  }

  if !args.dry_run && root.exists() {
    mark(&root.join(PRUNED_MARK_NAME));

    // A trim takes many minutes on a large disk, and the next timed prune does not start until this one ends.
    if !args.when_due {
      answer.out.extend(trim_when_due(args, root, trim, hook));
    }
  }

  answer
}

/// The placed machine's free disk read against its floor (docs/deploy.md, 「The Cargo build directory」): what
/// the prune says of it, and, where `send` holds, its prune there started where its build disk stands below, and
/// a `placed-disk-low` event to the hook naming each disk there below the floor where the event is due by its mark
/// at the build root `root`, the mark taken away where every disk there read and none stands below.
pub fn placed_disk(machine: &MachinePlacement, root: &Path, send: bool, hook: &Hook) -> Vec<String> {
  let said = &VERBS.prune;
  let label = machine.settings.label();
  let floor = machine.settings.disk_floor_bytes();
  let mut lines =
    vec![fill_marks(&said.placed_heading, &[("machine", label), ("floor", &gigabytes(floor))])];
  let readings = match machine.disk_free() {
    Ok(readings) => readings,
    Err(why) => {
      lines.push(fill_marks(&said.placed_unreached, &[("said", &why)]));
      return lines;
    }
  };
  if send {
    machine.keep_disk_room(&readings);
  }

  let mut low: Vec<(String, FarDisk)> = Vec::new();
  let mut every_read = true;

  for (path, disk) in readings {
    let Some(disk) = disk else {
      lines.push(fill_marks(&said.placed_unread, &[("path", &path)]));
      every_read = false;
      continue;
    };
    let shown = [
      ("path", path.as_str()),
      ("source", disk.source.as_str()),
      ("free", &gigabytes(disk.free_bytes)),
    ];

    if disk.free_bytes < floor {
      lines.push(fill_marks(&said.placed_low, &shown));
      low.push((path, disk));
    } else {
      lines.push(fill_marks(&said.placed_free, &shown));
    }
  }

  // The machine of the top-level keys keeps the plain name; a table's mark is its own.
  let marked = root.join(if machine.settings.listed {
    format!("{PLACED_LOW_SENT_MARK_NAME}-{label}")
  } else {
    PLACED_LOW_SENT_MARK_NAME.to_owned()
  });

  if send && low.is_empty() && every_read {
    forget_sent(&marked);
  }

  if send && !low.is_empty() && sent_due(&marked, now_ms()) {
    let disks = low
      .iter()
      .map(|(path, disk)| {
        fill_marks(
          &said.placed_disk,
          &[("path", path), ("source", &disk.source), ("free", &gigabytes(disk.free_bytes))],
        )
      })
      .collect::<Vec<_>>()
      .join(", ");

    hook.send(&Event {
      name: "placed-disk-low",
      commit: None,
      summary: fill_marks(
        &said.placed_low_summary,
        &[("machine", label), ("floor", &gigabytes(floor)), ("disks", &disks)],
      ),
      detail: json!({
        "machine": label,
        "floor_bytes": floor,
        "disks": low
          .iter()
          .map(|(path, disk)| json!({ "path": path, "source": disk.source, "free_bytes": disk.free_bytes }))
          .collect::<Vec<_>>(),
      }),
    });
  }

  lines
}

/// What a prune does on the placed machine once its build directory here is pruned: unless `dry_run` holds, the
/// floor laid at the build root there and the benches there whose places stand nowhere here swept; then its free
/// disk read as `placed_disk` reads it, so the reading follows what the sweep freed.
pub fn prune_placed(machine: &MachinePlacement, root: &Path, dry_run: bool, hook: &Hook) -> Vec<String> {
  if !dry_run {
    machine.lay_disk_floor();
    machine.sweep_benches();
  }

  placed_disk(machine, root, !dry_run, hook)
}

/// Every placed machine pruned at once, as `prune_placed` prunes one, their lines in the order given; unless
/// `dry_run` holds, the moment this sweep of them begins marked at the build root `root`.
pub fn prune_machines(
  machines: &[MachinePlacement],
  root: &Path,
  dry_run: bool,
  hook: &Hook,
) -> Vec<String> {
  if !dry_run {
    mark(&root.join(PLACED_SWEPT_MARK_NAME));
  }

  each_machine(machines, |machine| prune_placed(machine, root, dry_run, hook))
}

/// What `prune --placed` does with the placed machines at every run of its timer: where the last sweep of them
/// began the prune policy's due span ago or more, or none is marked at `root`, pruned as `prune_machines` prunes
/// them; otherwise their free disks read alone, as `placed_disk` reads one.
pub fn watch_placed(machines: &[MachinePlacement], root: &Path, hook: &Hook) -> Vec<String> {
  let swept = marked_at(&root.join(PLACED_SWEPT_MARK_NAME));

  if swept.is_none_or(|began| now_ms() - began >= PRUNE.due_hours * HOUR_MS) {
    return prune_machines(machines, root, false, hook);
  }

  each_machine(machines, |machine| placed_disk(machine, root, true, hook))
}

// What `ask` says of every machine, all asked at once, in the order given.
fn each_machine(
  machines: &[MachinePlacement],
  ask: impl Fn(&MachinePlacement) -> Vec<String> + Sync,
) -> Vec<String> {
  std::thread::scope(|scope| {
    let ask = &ask;
    let asked: Vec<_> = machines.iter().map(|machine| scope.spawn(move || ask(machine))).collect();

    asked
      .into_iter()
      .flat_map(|asked| asked.join().unwrap_or_else(|why| std::panic::resume_unwind(why)))
      .collect()
  })
}

// `prune --trim`: the trim of the filesystem holding the build directory at `root` where it is due, and nothing
// else of a prune.
fn trim_alone(args: &PruneArgs, root: &Path, hook: &Hook) -> Said {
  let line = if root.exists() {
    trim_when_due(args, root, &PRUNE.trim_command, hook)
  } else {
    Some(fill_marks(&VERBS.prune.trim_gone, &[("root", &root.to_string_lossy())]))
  };

  Said {
    out: line.into_iter().collect(),
    ..Said::default()
  }
}

// `prune --placed`: the placed machines the settings name watched as `watch_placed` watches them, the runners'
// unheld records swept where they are named, and nothing of this machine's build directory; a refusal where the settings do not read.
fn placed_alone(root: &Path, env: &Env, hook: &Hook) -> Said {
  let data_root = data_root();
  let named = match PlacementSettings::read(&data_root) {
    Some(Err(why)) => Err(why),
    _ => PlacedMachines::named(&data_root, env).transpose(),
  };

  match named {
    Ok(Some(placed)) => Said {
      out: watch_placed(&placed.machines, root, hook),
      err: placed.runners.as_ref().map_or_else(Vec::new, |runners| runners.sweep()),
      ..Said::default()
    },
    Ok(None) => Said {
      out: vec![VERBS.prune.no_placed.clone()],
      ..Said::default()
    },
    Err(why) => Said {
      err: vec![why],
      code: REFUSED_EXIT_CODE,
      ..Said::default()
    },
  }
}

/// `prune` over the shared build directory and the build trees of the deployments the machine's registry
/// names where it is due. Unless it waits for its due as the timer does, the filesystem holding the build directory
/// is then trimmed with the prune policy's command where its trim is due, and, unless it clears the directory whole,
/// every placed machine's benches are swept and its free disk read where the settings name any. `--trim` and
/// `--placed` run one of those two alone. One prune at a time removes from the build directory: another, a dry run
/// apart, says so and ends, with 0 where it waits for its due and as a command that did not run otherwise. Its events go to the hook the environment or the repository it is run in
/// names.
pub fn prune(args: &PruneArgs) -> u8 {
  let env = process_env();
  let root = cargo_target_root();
  let repo = Repository::read(&std::env::current_dir().unwrap_or_default()).ok();
  let hook = Hook::of(repo.as_ref(), &env);

  if args.trim {
    return trim_alone(args, &root, &hook).print();
  }

  if args.placed {
    return placed_alone(&root, &env, &hook).print();
  }

  // The timer is what looks where nobody waits for a seat.
  if args.when_due && !args.dry_run {
    leftovers::sweep(&data_root(), &Ending::default());
  }

  // Held to the end: two prunes would each free the same excess.
  let _pruning = if args.dry_run || !root.exists() {
    None
  } else {
    let Some(lock) = try_flock(&root.join(PRUNE_LOCK_NAME)) else {
      return Said {
        out: vec![fill_marks(&VERBS.prune.prune_running, &[("path", &root.to_string_lossy())])],
        code: if args.when_due { 0 } else { NOT_RUN_EXIT_CODE },
        ..Said::default()
      }
      .print();
    };

    Some(lock)
  };
  let ceiling = CeilingAsk::of(&env, &root);

  // Every placed machine's disk is pruned too where the settings name one, under the home `HOME` names there;
  // a prune that cannot name it refuses before it removes anything. A timed prune reaches no other machine, so
  // none that does not answer holds it back.
  let machine = if args.all || args.when_due {
    None
  } else {
    match PlacedMachines::named(&data_root(), &env).transpose() {
      Ok(placed) => placed,
      Err(why) => {
        eprintln!("{why}");
        return REFUSED_EXIT_CODE;
      }
    }
  };
  let registry = match registry_path(&data_root(), &env) {
    Ok(registry) => registry,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let deployments = Deployments::of_registry(&registry, &env);
  let (mut trimmed, waits) = trim_then_not_due(args, &root, &deployments, ceiling, now_ms());

  if let Some(line) = waits {
    forget_sent(&root.join(OVER_SENT_MARK_NAME));
    trimmed.push(line);

    return Said {
      out: trimmed,
      ..Said::default()
    }
    .print();
  }

  let mut answer = prune_in(args, &root, &deployments, &PRUNE.trim_command, ceiling, &hook);

  answer.out.splice(0..0, trimmed);

  if let Some(placed) = &machine {
    answer.out.extend(prune_machines(&placed.machines, &root, args.dry_run, &hook));
  }

  answer.print()
}
