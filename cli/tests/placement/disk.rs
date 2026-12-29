//! The placed machine's disk and benches: the prune's reading of its free disk against the settings' floor,
//! sending `placed-disk-low` for each disk below it, as one comes below and again only each due span; the
//! prune that is no dry run, and a disk refusal just before it passes the run on, sweeping that machine's
//! superseded benches there, every tree whose place stands nowhere here taken away while standing places and a run's own
//! bench stay, a placed run's end, a dry run and a seat refusal sweeping nothing, and the sweep's read of the
//! compile cache, telling its lack once and again only each due span and forgetting it when the cache is found
//! again, and telling once a cache that stays broken there.

use super::settings::far_home;
use super::*;

// "The placement floor is laid at the placed machine's build root ... by each whole prune of the machine that places
// on it, dry runs excepted"
#[test]
fn a_whole_prune_lays_the_settings_floor_at_the_build_root_there() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let hook = writing_hook(&dir);
  let laid = dir.join("cargo-target").join(PLACED_FLOOR_NAME);
  let held = || std::fs::read_to_string(&laid).unwrap().trim().to_owned();

  machine.settings.ssh = vec![far_home(&dir).to_string_lossy().into_owned()];
  machine.settings.disk_free_gigabytes = Some(2.0);
  prune_placed(&machine, &dir, true, &hook);

  assert!(!laid.exists(), "a dry run laid the floor");

  prune_placed(&machine, &dir, false, &hook);

  assert_eq!(held(), "2000000000");

  machine.settings.disk_free_gigabytes = Some(1.0);
  prune_placed(&machine, &dir, false, &hook);

  assert_eq!(held(), "1000000000");
}

// "Then it lays the floor and sweeps only where the last sweep began the due span ago or more; every run reads"
#[test]
fn a_timed_watch_sweeps_at_first_and_within_its_span_only_reads_the_disks() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let hook = writing_hook(&dir);
  let laid = dir.join("cargo-target").join(PLACED_FLOOR_NAME);
  let held = || std::fs::read_to_string(&laid).unwrap().trim().to_owned();

  machine.settings.ssh = vec![far_home(&dir).to_string_lossy().into_owned()];
  machine.settings.disk_free_gigabytes = Some(0.002);
  let mut machines = vec![machine];

  watch_placed(&machines, &dir, &hook);

  assert_eq!(held(), "2000000");

  machines[0].settings.disk_free_gigabytes = Some(0.001);
  let read = watch_placed(&machines, &dir, &hook);

  assert_eq!(held(), "2000000", "swept again within the span");
  assert!(read.iter().any(|line| line.ends_with(" free")), "{read:?}");

  let span_ago = SystemTime::now() - Duration::from_millis((PRUNE.due_hours * HOUR_MS) as u64);

  std::fs::File::options()
    .write(true)
    .open(dir.join(PLACED_SWEPT_MARK_NAME))
    .unwrap()
    .set_modified(span_ago)
    .unwrap();
  watch_placed(&machines, &dir, &hook);

  assert_eq!(held(), "1000000");
}

// "That machine's prune is also started at once ... where its build disk is seen below the floor ... once as the disk
// comes below, again each due span it stays below"
#[test]
fn the_prune_there_starts_as_the_build_disk_comes_below_the_floor() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let started = || std::fs::read_to_string(dir.join("systemctl.log")).unwrap_or_default();
  let once = "--user start --no-block bmo-cargo-prune.service\n";

  install("#!/bin/sh\n", &dir.join("far/bin/bmo-testbed"));
  std::fs::create_dir_all(&machine.settings.cargo_target).unwrap();
  machine.settings.ssh = vec![far_home(&dir).to_string_lossy().into_owned()];
  // A floor no disk reaches.
  machine.settings.disk_free_gigabytes = Some(1e9);

  assert!(!machine.takes_run(Lane::Wide, true));
  assert_eq!(started(), once);
  assert_eq!(
    std::fs::read_to_string(dir.join("cargo-target").join(PLACED_FLOOR_NAME))
      .unwrap()
      .trim(),
    machine.settings.disk_floor_bytes().to_string()
  );

  assert!(!machine.takes_run(Lane::Wide, true));
  assert_eq!(started(), once, "started again within the span");

  machine.settings.disk_free_gigabytes = Some(0.0);

  assert!(machine.takes_run(Lane::Wide, true));

  machine.settings.disk_free_gigabytes = Some(1e9);
  machine.takes_run(Lane::Wide, true);

  assert_eq!(started(), once.repeat(2), "below again");
}

// "and not for another disk the settings name"
#[test]
fn a_low_disk_beside_the_build_disk_starts_no_prune_there() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let answering = dir.join("answering-ssh");
  let asked = dir.join("asked");

  install(
    &format!(
      "#!/bin/sh\necho \"$*\" >> '{}'\n\
       printf '%s\\n' '{{\"filesystems\": [{{\"source\": \"/dev/sdd\", \"avail\": 435000000000}}]}}'\n\
       printf '%s\\n' '{{\"filesystems\": [{{\"source\": \"C:\", \"avail\": 12000000000}}]}}'\n",
      asked.display()
    ),
    &answering,
  );
  machine.settings.ssh = vec![answering.to_string_lossy().into_owned()];
  machine.settings.disk_paths = vec!["/mnt/c".to_owned()];

  placed_disk(&machine, &dir, true, &writing_hook(&dir));

  let asked = std::fs::read_to_string(asked).unwrap();

  assert!(asked.contains("findmnt") && !asked.contains("bmo-cargo-prune"), "{asked}");
}

// "A disk below the floor sends placed-disk-low ... The event names the machine, the floor, and each disk below
// it by its path, its source ... and its free space"; "A path whose free space does not read is said on a line";
// "A dry run reads and says the free space and sends nothing"
#[test]
fn a_disk_of_the_placed_machine_below_its_floor_sends_placed_disk_low_and_one_above_it_sends_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let target = machine.settings.cargo_target.clone();
  let gone = dir.join("gone").to_string_lossy().into_owned();
  let hook = writing_hook(&dir);
  let said = &VERBS.prune;

  std::fs::create_dir_all(&target).unwrap();
  machine.settings.disk_paths = vec![gone.clone()];
  machine.settings.disk_free_gigabytes = Some(0.0);

  let above = placed_disk(&machine, &dir, true, &hook);

  assert!(above[1].starts_with(&format!("  {target} on ")), "{above:?}");
  assert!(!above[1].contains("below"), "{above:?}");
  assert_eq!(above[2], fill_marks(&said.placed_unread, &[("path", &gone)]));
  assert!(!dir.join("events").exists());

  // A floor no disk reaches.
  machine.settings.disk_free_gigabytes = Some(1e9);

  let dry = placed_disk(&machine, &dir, false, &hook);

  assert!(dry[1].ends_with(" free, below the floor"), "{dry:?}");
  assert!(!dir.join("events").exists());

  placed_disk(&machine, &dir, true, &hook);

  let payload: Value =
    serde_json::from_str(std::fs::read_to_string(dir.join("payloads")).unwrap().trim()).unwrap();

  assert_eq!(std::fs::read_to_string(dir.join("events")).unwrap(), "placed-disk-low\n");
  assert_eq!(payload["detail"]["machine"], "machine-2");
  assert_eq!(payload["detail"]["floor_bytes"], machine.settings.disk_floor_bytes());
  assert_eq!(payload["detail"]["disks"].as_array().unwrap().len(), 1);
  assert_eq!(payload["detail"]["disks"][0]["path"], target.as_str());
  assert!(payload["detail"]["disks"][0]["free_bytes"].as_u64().unwrap() > 0);
  assert!(!payload["detail"]["disks"][0]["source"].as_str().unwrap().is_empty());
}

// "It goes out once as a disk there comes to stand below the floor, and again each due span one stays below ... A
// reading that finds every disk there read and above the floor takes the mark away, so the next time one stands
// below the event goes out at once"
#[test]
fn placed_disk_low_goes_out_as_a_disk_comes_below_its_floor_and_again_only_each_due_span() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let hook = writing_hook(&dir);
  let marked = dir.join(PLACED_LOW_SENT_MARK_NAME);
  let sent = || std::fs::read_to_string(dir.join("events")).unwrap_or_default().lines().count();

  std::fs::create_dir_all(&machine.settings.cargo_target).unwrap();
  // A floor no disk reaches.
  machine.settings.disk_free_gigabytes = Some(1e9);
  placed_disk(&machine, &dir, true, &hook);
  placed_disk(&machine, &dir, true, &hook);

  assert_eq!(sent(), 1, "a second reading within the span sends nothing");

  let span_ago = SystemTime::now() - Duration::from_millis((PRUNE.due_hours * HOUR_MS) as u64);

  std::fs::File::options()
    .write(true)
    .open(&marked)
    .unwrap()
    .set_modified(span_ago)
    .unwrap();
  placed_disk(&machine, &dir, true, &hook);

  assert_eq!(sent(), 2, "its span passed");

  machine.settings.disk_free_gigabytes = Some(0.0);
  placed_disk(&machine, &dir, true, &hook);

  assert!(!marked.exists(), "every disk above its floor");

  machine.settings.disk_free_gigabytes = Some(1e9);
  placed_disk(&machine, &dir, true, &hook);

  assert_eq!(sent(), 3, "below again");
}

// "A placed machine's superseded benches go at this machine's prune ... A run does not wait for the
// sweep ... every tree under the runs' bench root, or under one repository's folder of the deployments',
// standing at a place this machine lays trees at whose counterpart no longer stands here is taken away ... A
// tree a run there could still be reading stands at a checkout or tree that stands here, so the sweep leaves
// it"; "A dry run ... sweeps nothing"
#[test]
fn the_prune_and_no_placed_run_takes_the_benches_whose_places_stand_nowhere_here() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let cache_bin = dir.join("cache-bin");
  let ssh = dir.join("ssh");

  // The search path there holds the compile cache, so the sweep removes benches and tells nothing.
  std::fs::create_dir_all(&cache_bin).unwrap();
  install("#!/bin/sh\nexit 0\n", &cache_bin.join("sccache"));
  install(
    &SSH.replacen(
      "#!/bin/sh\n",
      &format!("#!/bin/sh\nexport PATH='{bin}:/usr/bin:/bin'\n", bin = cache_bin.display()),
      1,
    ),
    &ssh,
  );
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  // A run bench whose checkout no longer stands here, one whose place still does, deployment trees beside
  // the repository's one bench, same and gone, and a close slot whose repository is gone.
  std::fs::create_dir_all(dir.join("bench/gone/.git")).unwrap();
  std::fs::create_dir_all(dir.join("bench/kept/.git")).unwrap();
  std::fs::create_dir_all(dir.join("kept")).unwrap();
  let deploy_bench = dir.join(".local/share/bmo/deploy-bench");

  std::fs::create_dir_all(deploy_bench.join("gone-repo/gone/.git")).unwrap();
  std::fs::create_dir_all(deploy_bench.join("repo/repo/.git")).unwrap();
  let slot = dir.join(".local/share/bmo/close-bench/gone/1");

  std::fs::create_dir_all(slot.join("work/gone/.git")).unwrap();

  let done = ran(
    testbed(&repo, &dir, &["run", "--adapter", "plain", "--", "true"])
      .env("HOME", &dir)
      .env_remove("BMO_TESTBED_PLACEMENT")
      .env("BMO_TESTBED_EVENT_HOOK", format!("echo {} >> '{}'", "$1", dir.join("events").display())),
  );

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(dir.join("bench/gone").exists(), "the run waited on a sweep: {}", done.err);
  assert!(deploy_bench.join("gone-repo/gone").exists(), "the run waited on a sweep: {}", done.err);
  assert!(slot.exists(), "the run waited on a sweep: {}", done.err);
  assert!(!done.err.contains("took away the benches"), "{}", done.err);

  // The stand-in `ssh` keeps the sweep in this directory's home and data root, as the machine's own roots are.
  let mut machine = released(&dir, None, None);
  let far_ssh = dir.join("far-ssh");

  install(
    &SSH.replacen(
      "#!/bin/sh\n",
      &format!(
        "#!/bin/sh\nexport HOME='{home}' BMO_DATA_DIR='{home}/data' PATH='{bin}:/usr/bin:/bin'\n",
        home = dir.display(),
        bin = cache_bin.display(),
      ),
      1,
    ),
    &far_ssh,
  );
  machine.settings.ssh = vec![far_ssh.to_string_lossy().into_owned()];
  machine.settings.bench = dir.join("bench").to_string_lossy().into_owned();
  machine.settings.deploy_bench = deploy_bench.to_string_lossy().into_owned();
  machine.settings.close_bench = dir.join(".local/share/bmo/close-bench").to_string_lossy().into_owned();
  // No disk of this machine stands below it, however full.
  machine.settings.disk_free_gigabytes = Some(0.0);
  let hook = writing_hook(&dir);

  prune_placed(&machine, &dir, true, &hook);

  assert!(dir.join("bench/gone").exists(), "a dry run swept");
  assert!(deploy_bench.join("gone-repo/gone").exists(), "a dry run swept");
  assert!(slot.exists(), "a dry run swept");

  prune_placed(&machine, &dir, false, &hook);

  assert!(!dir.join("bench/gone").exists(), "the superseded run bench stayed");
  assert!(dir.join("bench/kept").exists(), "a standing place's bench was taken");
  assert!(dir.join("bench/repo").exists(), "the run's own bench was taken");
  assert!(!deploy_bench.join("gone-repo/gone").exists(), "the superseded deployment tree stayed");
  assert!(deploy_bench.join("repo/repo").exists(), "the repository's standing bench was taken");
  assert!(!slot.exists(), "the superseded close slot stayed");
  assert!(
    !dir.join("testbed/placed-cache-missing").exists()
      && !dir.join("data/testbed/placed-cache-missing").exists(),
    "the machine with the cache was told lacking"
  );
  assert!(!dir.join("events").exists(), "an event went out: {}", done.err);
}

// "neither does one whose disk stands below the settings' free floor: ... one reading below the floor passes the
// run on, the line saying why naming the disk, its source and its free space ... Where no machine of the order
// takes the run, it runs where it was started"; "one reading below the floor first sweeps the benches there ...
// and then passes the run on" and "at this machine's prune, and when its disk turns a run away
// ... once before the caller passes a run on for a disk there reading below the settings' free floor ... the
// caller sweeps the bench roots there": the machine that took a run while its disk had room refuses the next
// one below the floor, and the refusal itself sweeps: the bench of a place that vanished goes while the one
// whose place still stands here, and the run's own bench made by that first run, stay.
#[test]
fn a_machine_turned_away_for_a_disk_below_its_floor_sweeps_its_benches_before_passing_the_run_on() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let cache_bin = dir.join("cache-bin");
  let ssh = dir.join("sweeping-ssh");
  let settings = dir.join("env/placement.toml");

  // The search path there holds the compile cache, so each sweep removes benches and tells nothing. The
  // stand-in `ssh` hands every other line to this machine's own shell, so the home and the data root the
  // sweep reads stay the test's.
  std::fs::create_dir_all(&cache_bin).unwrap();
  install("#!/bin/sh\nexit 0\n", &cache_bin.join("sccache"));
  install(
    &SSH.replacen(
      "#!/bin/sh\n",
      &format!("#!/bin/sh\nexport PATH='{bin}:/usr/bin:/bin'\n", bin = cache_bin.display()),
      1,
    ),
    &ssh,
  );
  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  // Above the floor the run goes there, and the bench it makes stands the machine's own.
  let first = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "true"]);

  assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
  assert!(dir.join("bench/repo").exists(), "the run made no bench on the machine");

  // A bench whose place no longer stands here, which no run's end takes, and one whose place still does.
  std::fs::create_dir_all(dir.join("bench/gone/.git")).unwrap();
  std::fs::create_dir_all(dir.join("bench/kept/.git")).unwrap();
  std::fs::create_dir_all(dir.join("kept")).unwrap();

  // The disk falls below the floor: the next run is turned away, and the turning sweeps.
  let below = std::fs::read_to_string(&settings).unwrap().replace("disk_free_gigabytes = 0.0\n", "")
    + &format!("disk_free_gigabytes = 1000000000.0\ndisk_paths = [\"{}\"]\n", dir.to_string_lossy());

  std::fs::write(&settings, below).unwrap();

  // The run says where it ran: a bench's folder had the machine been handed it.
  let ran_in = dir.join("ran-in");
  let says_where = format!("pwd > '{}'", ran_in.display());
  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "sh", "-c", &says_where]);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(
    done.err.contains(&format!("takes no run now (disk {}", dir.to_string_lossy())),
    "{}",
    done.err
  );
  assert!(done.err.contains(", below the "), "{}", done.err);
  assert_eq!(std::fs::read_to_string(&ran_in).unwrap().trim(), repo.to_string_lossy());
  assert!(!dir.join("bench/gone").exists(), "the disk refusal swept nothing");
  assert!(dir.join("bench/kept").exists(), "a standing place's bench was taken");
  assert!(dir.join("bench/repo").exists(), "the run's own bench was taken");
  assert!(
    done
      .err
      .contains(&fill_marks(&LANES.placed.swept, &[("machine", "machine-2"), ("names", "gone")])),
    "{}",
    done.err
  );
}

// "A machine full of seats takes the run only where it stands last in the order" and the sweep standing only
// where a disk turns a run away: the machine that answers it holds every seat of the lane passes the run on
// without sweeping, whatever benches of vanished places it holds.
#[test]
fn a_machine_turned_away_for_its_seats_sweeps_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let repo = dir.join("repo");
  let (ssh, lines) = set_ssh(&dir, "exit 1", 0);

  settle(&dir, &ssh, "stand");
  checkout(&repo, "testbed = 0\n");

  // A bench whose place no longer stands here: only a sweep would take it.
  std::fs::create_dir_all(dir.join("bench/gone/.git")).unwrap();

  let done = on_machine(&repo, &dir, &["run", "--adapter", "plain", "--", "true"]);
  let swept = LANES.placed.swept.split('{').next().unwrap();

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  assert!(!lines.exists(), "a machine full of seats was handed the run");
  assert!(
    done.err.contains(&fill_marks(
      &LANES.placed.full,
      &[("machine", "machine-2"), ("why", &LANES.placed.no_answer)]
    )),
    "{}",
    done.err
  );
  assert!(dir.join("bench/gone").exists(), "a seat refusal swept");
  assert!(!done.err.contains(swept), "{}", done.err);
}

// "Where that machine's `ssh` finds none of the cache programs the Cargo verb there names on its search path
// ... the caller says so on a line and sends `placed-compile-cache-missing` ... once as the machine comes to
// lack it and again only every two hours it stays lacking; a machine found to have it takes the mark away, so
// a later lack is told at once"
#[test]
fn a_placed_machine_lacking_the_compile_cache_is_told_once_and_anew_when_lacking_again() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let cache_bin = dir.join("cache-bin");
  let ssh = dir.join("path-ssh");

  // A far side whose whole search path is the directory the test empties and fills, so the cache question
  // answers to the stub alone; the listing's own programs stand in that directory beside it.
  std::fs::create_dir_all(&cache_bin).unwrap();

  for program in ["find", "rm"] {
    std::os::unix::fs::symlink(format!("/usr/bin/{program}"), cache_bin.join(program)).ok();
  }

  install(
    &format!(
      "#!/bin/sh\nexport PATH='{bin}'\n\
       while [ $# -gt 0 ]; do case \"$1\" in -o|-p|-i|-l|-F) shift 2 ;; -*) shift ;; *) break ;; esac; done\n\
       shift\nexec /bin/sh -c \"$*\"\n",
      bin = cache_bin.display(),
    ),
    &ssh,
  );
  machine.settings.ssh = vec![ssh.to_string_lossy().into_owned()];
  machine.hook = writing_hook(&dir);

  let marked = dir.join("data").join(CACHE_MISSING_DIR).join("machine-2");
  let sent = || std::fs::read_to_string(dir.join("events")).unwrap_or_default().lines().count();

  machine.sweep_benches();

  assert_eq!(sent(), 1, "the machine lacking the cache is told once");
  assert!(marked.exists());

  machine.sweep_benches();

  assert_eq!(sent(), 1, "the machine lacking it is not told twice within the span");

  install("#!/bin/sh\nexit 0\n", &cache_bin.join("sccache"));
  machine.sweep_benches();

  assert!(!marked.exists(), "the machine found with the cache keeps the mark");
  assert_eq!(sent(), 1);

  std::fs::remove_file(cache_bin.join("sccache")).unwrap();
  machine.sweep_benches();

  assert_eq!(sent(), 2, "a later lack is told at once");

  let payload: Value = serde_json::from_str(
    std::fs::read_to_string(dir.join("payloads")).unwrap().trim().lines().last().unwrap(),
  )
  .unwrap();

  assert_eq!(payload["event"], "placed-compile-cache-missing");
  assert_eq!(payload["detail"]["machine"], "machine-2");
  assert_eq!(payload["detail"]["program"], "sccache");
}

// "Where that machine's `compile-cache` has written `testbed/compile-cache-broken` ... the caller ... sends
// `placed-compile-cache-broken` ... once ... A sweep that finds the file gone takes the mark away"
#[test]
fn a_placed_machines_broken_compile_cache_is_told_once_and_anew_when_broken_again() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let far_data = dir.join("far-data");
  let broken = far_data.join("testbed/compile-cache-broken");
  let ssh = dir.join("data-ssh");

  std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
  install(
    &format!(
      "#!/bin/sh\nexport BMO_DATA_DIR='{far}'\n\
       while [ $# -gt 0 ]; do case \"$1\" in -o|-p|-i|-l|-F) shift 2 ;; -*) shift ;; *) break ;; esac; done\n\
       shift\nexec /bin/sh -c \"$*\"\n",
      far = far_data.display(),
    ),
    &ssh,
  );
  machine.settings.ssh = vec![ssh.to_string_lossy().into_owned()];
  machine.hook = writing_hook(&dir);

  // The broken cache's events alone: a machine running this with no cache of its own sends that lack too.
  let told = || -> Vec<Value> {
    std::fs::read_to_string(dir.join("payloads"))
      .unwrap_or_default()
      .lines()
      .filter(|line| !line.is_empty())
      .map(|line| serde_json::from_str::<Value>(line).unwrap())
      .filter(|payload| payload["event"] == "placed-compile-cache-broken")
      .collect()
  };

  machine.sweep_benches();

  assert!(told().is_empty());

  std::fs::write(&broken, "the probe compile was not stored;\nthe started server did not answer").unwrap();
  machine.sweep_benches();
  machine.sweep_benches();

  assert_eq!(told().len(), 1);
  assert_eq!(told()[0]["detail"]["machine"], "machine-2");
  assert_eq!(
    told()[0]["detail"]["said"],
    "the probe compile was not stored; the started server did not answer"
  );

  std::fs::remove_file(&broken).unwrap();
  machine.sweep_benches();
  std::fs::write(&broken, "sccache.service is not running").unwrap();
  machine.sweep_benches();

  assert_eq!(told().len(), 2, "a later fault is told at once");
}

// "Where the machine's disk is a virtual one inside a host drive, as a WSL machine's is, the settings'
// disk_paths names that drive's mount ... The host drive's figure is therefore the one that warns of a full
// host. The virtual disk's own figure is read beside it"
#[test]
fn a_host_drive_below_the_floor_warns_by_its_drive_and_figure_while_the_virtual_disk_has_room() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let answering = dir.join("answering-ssh");
  let hook = writing_hook(&dir);

  // `findmnt`'s answers for the virtual disk holding the build root and for the host drive's mount, in order.
  install(
    "#!/bin/sh\n\
     printf '%s\\n' '{\"filesystems\": [{\"source\": \"/dev/sdd\", \"avail\": 435000000000}]}'\n\
     printf '%s\\n' '{\"filesystems\": [{\"source\": \"C:\\\\\", \"avail\": \"12000000000\"}]}'\n",
    &answering,
  );
  machine.settings.ssh = vec![answering.to_string_lossy().into_owned()];
  machine.settings.disk_paths = vec!["/mnt/c".to_owned()];
  machine.settings.disk_free_gigabytes = Some(50.0);

  let lines = placed_disk(&machine, &dir, true, &hook);
  let target = machine.settings.cargo_target.clone();
  let payload: Value =
    serde_json::from_str(std::fs::read_to_string(dir.join("payloads")).unwrap().trim()).unwrap();

  assert_eq!(lines[1], format!("  {target} on /dev/sdd: 435.0 GB free"));
  assert_eq!(lines[2], "  /mnt/c on C:\\: 12.0 GB free, below the floor");
  assert_eq!(
    payload["summary"],
    "The placed machine machine-2 has less than 50.0 GB free on C:\\ at /mnt/c with 12.0 GB free."
  );
  assert_eq!(
    payload["detail"]["disks"],
    serde_json::json!([{ "path": "/mnt/c", "source": "C:\\", "free_bytes": 12_000_000_000_u64 }])
  );
}

// "a machine that cannot be reached is said on one line, its disk not read"
#[test]
fn a_placed_machine_out_of_reach_has_its_disk_said_unread_and_sends_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let refusing = dir.join("refusing-ssh");
  let hook = writing_hook(&dir);

  install("#!/bin/sh\necho 'no route to stand' >&2\nexit 255\n", &refusing);
  machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];
  machine.settings.disk_free_gigabytes = Some(1e9);

  let lines = placed_disk(&machine, &dir, true, &hook);

  assert_eq!(
    lines[1..],
    [fill_marks(&VERBS.prune.placed_unreached, &[("said", "no route to stand")])]
  );
  assert!(!dir.join("events").exists());
}

// Each machine's low disk is told on its own: one told, or found with room again, says nothing of another.
#[test]
fn placed_disk_low_is_told_and_forgotten_for_each_machine_on_its_own() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut first = released(&dir, None, None);
  let mut second = listed(&dir, "machine-3");
  let hook = writing_hook(&dir);
  let sent = || std::fs::read_to_string(dir.join("events")).unwrap_or_default().lines().count();

  std::fs::create_dir_all(&first.settings.cargo_target).unwrap();
  // A floor no disk reaches.
  first.settings.disk_free_gigabytes = Some(1e9);
  second.settings.disk_free_gigabytes = Some(1e9);

  for machine in [&first, &second, &first, &second] {
    placed_disk(machine, &dir, true, &hook);
  }

  assert_eq!(sent(), 2, "once a machine");

  first.settings.disk_free_gigabytes = Some(0.0);
  placed_disk(&first, &dir, true, &hook);
  placed_disk(&second, &dir, true, &hook);

  assert_eq!(sent(), 2, "the second's telling stands");

  first.settings.disk_free_gigabytes = Some(1e9);
  placed_disk(&first, &dir, true, &hook);

  assert_eq!(sent(), 3, "the first came below again");
}

// "Then sweeps ... every placed machine the settings name and reads its free disk, all at once, their lines in the
// settings' order": one away keeps the others from nothing, and a low disk is told of its own machine alone.
#[test]
fn a_prune_takes_every_machine_and_one_away_keeps_the_others_from_nothing() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let hook = writing_hook(&dir);
  let refusing = dir.join("refusing-ssh");
  let machines: Vec<MachinePlacement> = [("machine-2", 1e9), ("machine-3", 1e9), ("machine-4", 0.0)]
    .into_iter()
    .map(|(label, floor)| {
      let own = dir.join(label);

      std::fs::create_dir_all(&own).unwrap();

      let mut machine = released(&own, None, None);

      std::fs::create_dir_all(&machine.settings.cargo_target).unwrap();
      machine.settings.machine = Some(label.to_owned());
      machine.settings.listed = true;
      machine.settings.ssh = vec![far_home(&own).to_string_lossy().into_owned()];
      machine.settings.disk_free_gigabytes = Some(floor);
      machine.data_root = dir.join("data");
      machine
    })
    .collect();
  let mut machines = machines;

  install("#!/bin/sh\necho 'no route to stand' >&2\nexit 255\n", &refusing);
  machines[0].settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  let lines = prune_machines(&machines, &dir, false, &hook);
  let headings: Vec<&str> =
    lines.iter().filter(|line| line.starts_with("prune:")).map(String::as_str).collect();

  assert_eq!(headings.len(), 3, "{lines:?}");
  assert!(
    ["machine-2", "machine-3", "machine-4"]
      .iter()
      .zip(&headings)
      .all(|(label, line)| line.contains(label)),
    "{lines:?}"
  );

  for reached in ["machine-3", "machine-4"] {
    assert!(dir.join(reached).join("cargo-target").join(PLACED_FLOOR_NAME).exists(), "{reached}");
  }

  let (events, payload) = sent(&dir);

  assert_eq!(events, "placed-disk-low\n");
  assert_eq!(payload["detail"]["machine"], "machine-3");
}
