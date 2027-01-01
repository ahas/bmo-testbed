//! The settings and what they lay there: the units a release marks for the machine laid in its user units, their
//! timers started there and that account's linger turned on so they stand past the connection, the disk floor, the
//! order read by name and a destination or a home that is missing.

use super::*;
use std::time::Instant;

// A stand-in `ssh` whose far side is a home of its own under the directory given, with `systemctl` and
// `loginctl` there that write down each line they are asked and answer 0.
pub(super) fn far_home(dir: &Path) -> std::path::PathBuf {
  let ssh = dir.join("far-ssh");
  let bin = dir.join("far-bin");

  std::fs::create_dir_all(&bin).unwrap();
  install(
    &format!(
      "#!/bin/sh\nexport HOME='{home}'\nexport PATH='{bin}':\"$PATH\"\nexport STAND_SYSTEMCTL=1\nexec '{ssh}' \"$@\"\n",
      home = dir.join("far-home").display(),
      bin = bin.display(),
      ssh = dir.join("ssh").display(),
    ),
    &ssh,
  );
  install(SSH, &dir.join("ssh"));
  install(
    &format!("#!/bin/sh\necho \"$*\" >> '{}'\n", dir.join("systemctl.log").display()),
    &bin.join("systemctl"),
  );
  install(
    &format!("#!/bin/sh\necho \"$*\" >> '{}'\n", dir.join("loginctl.log").display()),
    &bin.join("loginctl"),
  );
  ssh
}

// "written whole under that machine's ~/.config/systemd/user/ and renamed over whatever stood at its name
// there, then that machine's user service manager reloaded and each laid timer enabled and started"
#[test]
fn the_units_marked_for_the_machine_are_laid_in_its_user_units_and_their_timers_started_there() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let mut machine = released(&dir, None, None);
  let units_there = dir.join("far-home/.config/systemd/user");
  let units = [
    ("sweep.timer".to_owned(), "[Timer]\nOnCalendar=daily\n".to_owned()),
    ("sweep.service".to_owned(), "[Service]\nType=oneshot\n".to_owned()),
  ];

  machine.settings.ssh = vec![far_home(&dir).to_string_lossy().into_owned()];
  std::fs::create_dir_all(&units_there).unwrap();
  std::os::unix::fs::symlink(dir.join("elsewhere.timer"), units_there.join("sweep.timer")).unwrap();

  assert_eq!(machine.lay_units(&units, &["sweep.timer".to_owned()]), Ok(()));

  for (name, text) in &units {
    let at = units_there.join(name);

    assert!(!std::fs::symlink_metadata(&at).unwrap().file_type().is_symlink(), "{name}");
    assert_eq!(&std::fs::read_to_string(at).unwrap(), text);
  }

  assert_eq!(
    std::fs::read_to_string(dir.join("systemctl.log")).unwrap(),
    "--user daemon-reload\n--user enable --now sweep.timer\n"
  );
  assert_eq!(std::fs::read_to_string(dir.join("loginctl.log")).unwrap(), "enable-linger\n");

  // Where linger cannot be turned on, the units are laid and the timers started all the same.
  install(
    "#!/bin/sh\necho 'Interactive authentication required.' >&2\nexit 1\n",
    &dir.join("far-bin/loginctl"),
  );
  std::fs::remove_file(dir.join("systemctl.log")).unwrap();

  assert_eq!(machine.lay_units(&units, &["sweep.timer".to_owned()]), Ok(()));
  assert!(dir.join("systemctl.log").exists(), "linger failing stopped the timers");

  let refusing = dir.join("refusing-ssh");

  install("#!/bin/sh\necho 'no route to stand' >&2\nexit 255\n", &refusing);
  machine.settings.ssh = vec![refusing.to_string_lossy().into_owned()];

  assert_eq!(machine.lay_units(&units, &[]), Err("no route to stand".to_owned()));
}

// "disk_free_gigabytes: 50, the prune policy's ... Not negative"
#[test]
fn the_disk_floor_is_the_policy_s_unless_the_settings_name_one_and_a_negative_one_does_not_read() {
  let dir = tempfile::tempdir().unwrap();
  let settings = |text: &str| {
    std::fs::create_dir_all(dir.path().join("env")).unwrap();
    std::fs::write(dir.path().join("env/placement.toml"), text).unwrap();
    PlacementSettings::read(dir.path())
      .unwrap()
      .map(|settings| settings.machines[0].clone())
  };
  let named =
    settings("destination = \"stand\"\ndisk_free_gigabytes = 2.5\ndisk_paths = [\"/mnt/c\"]\n").unwrap();

  assert_eq!(named.disk_floor_bytes(), 2_500_000_000);
  assert_eq!(named.disk_paths(), ["~/.local/share/bmo/cargo-target", "/mnt/c"]);
  assert_eq!(
    settings("destination = \"stand\"\n").unwrap().disk_floor_bytes(),
    (PRUNE.placed_disk_free_gigabytes * 1e9) as u64
  );
  assert!(
    settings("destination = \"stand\"\ndisk_free_gigabytes = -1\n")
      .unwrap_err()
      .contains(&LANES.placed.negative_floor)
  );
}

// "the settings put the machines in order, the placed machine by its label and this machine as `local`; none
// named is the placed machine, then this one; an empty order, a machine named twice or one that is neither does
// not read"
#[test]
fn the_order_reads_by_name_and_refuses_an_empty_a_repeated_or_an_unknown_machine() {
  let dir = tempfile::tempdir().unwrap();
  let settings = |order: &str| {
    std::fs::create_dir_all(dir.path().join("env")).unwrap();
    std::fs::write(
      dir.path().join("env/placement.toml"),
      format!("machine = \"machine-2\"\ndestination = \"stand\"\n{order}"),
    )
    .unwrap();
    PlacementSettings::read(dir.path()).unwrap().map(|settings| settings.order().unwrap())
  };
  let here = &LANES.placed.here;

  assert_eq!(settings("").unwrap(), [Ordered::Placed(0), Ordered::Here]);
  assert_eq!(
    settings(&format!("order = [\"{here}\", \"machine-2\"]\n")).unwrap(),
    [Ordered::Here, Ordered::Placed(0)]
  );
  assert_eq!(settings("order = [\"machine-2\"]\n").unwrap(), [Ordered::Placed(0)]);
  assert!(settings("order = []\n").unwrap_err().contains(&LANES.placed.order_empty));
  assert!(
    settings(&format!("order = [\"{here}\", \"{here}\"]\n"))
      .unwrap_err()
      .contains(&fill_marks(&LANES.placed.order_twice, &[("name", here)]))
  );
  assert!(settings("order = [\"stand\"]\n").unwrap_err().contains(&fill_marks(
    &LANES.placed.order_unknown,
    &[("name", "stand"), ("machine", "machine-2"), ("here", here)]
  )));
}

// The placed machine's benches stand under the account's home: settings naming a machine where no `HOME` is named
// are the line naming it, and settings naming none ask for no home.
#[test]
fn a_placed_machine_with_no_home_named_is_refused_naming_home() {
  let dir = tempfile::tempdir().unwrap();

  std::fs::create_dir_all(dir.path().join("env")).unwrap();
  std::fs::write(
    dir.path().join("env/placement.toml"),
    "machine = \"machine-2\"\ndestination = \"stand\"\n",
  )
  .unwrap();

  let refused = PlacedMachines::named(dir.path(), &Env::new()).unwrap().err().unwrap();

  assert!(refused.contains("HOME"), "{refused}");

  let home = Env::from([("HOME".to_owned(), dir.path().display().to_string())]);

  assert_eq!(PlacedMachines::named(dir.path(), &home).unwrap().unwrap().machines[0].home, dir.path());
}

// "A file that names no `destination` pauses placement. It reads as no placed machine ... The rest of the file is
// read all the same ... `order` and `combined_order` may name `local` alone"; "`placement` ... `paused`": a machine
// taken out with its lines commented out, as the settings file keeps it.
#[test]
fn a_file_naming_no_destination_pauses_placement_and_reads_the_rest() {
  let dir = tempfile::tempdir().unwrap();
  let here = &LANES.placed.here;
  let write = |text: &str| {
    std::fs::create_dir_all(dir.path().join("env")).unwrap();
    std::fs::write(dir.path().join("env/placement.toml"), text).unwrap();
  };

  write(&format!(
    "# machine = \"machine-2\"\n# destination = \"stand\"\ndisk_paths = [\"/mnt/c\"]\norder = [\"{here}\"]\n"
  ));

  let paused = PlacementSettings::read(dir.path()).unwrap().unwrap();

  assert!(paused.paused());
  assert_eq!(paused.own.disk_paths(), ["~/.local/share/bmo/cargo-target", "/mnt/c"]);
  assert_eq!(paused.order().unwrap(), [Ordered::Here]);
  assert_eq!(paused.combined_order().unwrap(), [Ordered::Here], "none named is this machine alone");
  assert!(PlacedMachines::named(dir.path(), &Env::new()).is_none(), "no machine is placed");
  assert_eq!(PlacementState::of(dir.path()), PlacementState::Paused);
  assert!(
    PlacementState::of(dir.path())
      .line(dir.path())
      .is_some_and(|line| line.contains("placement.toml"))
  );

  // Naming the machine that is out is refused, and the rest of the file still has to read.
  write("machine = \"machine-2\"\norder = [\"machine-2\"]\n");
  assert!(
    PlacementSettings::read(dir.path())
      .unwrap()
      .unwrap_err()
      .contains(&fill_marks(&LANES.placed.order_paused, &[("name", "machine-2"), ("here", here)]))
  );
  assert_eq!(PlacementState::of(dir.path()), PlacementState::Unread);
  write("disk_free_gigabytes = -1\n");
  assert!(PlacementSettings::read(dir.path()).unwrap().is_err());
}

// One more table is one more machine beside those already named: the top-level destination is the first, each
// `[[machines]]` table one more with its own road and disks, and every one stands in both orders where none is
// named.
#[test]
fn any_number_of_machines_are_read_each_with_its_own_road_and_disks() {
  let dir = tempfile::tempdir().unwrap();

  std::fs::create_dir_all(dir.path().join("env")).unwrap();

  for (count, top_level) in [(1, true), (2, true), (5, true), (1, false), (5, false)] {
    let text: String = (0..count)
      .map(|at| {
        let header = if at == 0 && top_level { "" } else { "[[machines]]\n" };

        format!(
          "{header}machine = \"machine-{at}\"\ndestination = \"stand-{at}\"\nssh = [\"ssh-{at}\"]\n\
           disk_free_gigabytes = {at}\ndisk_paths = [\"/mnt/{at}\"]\n"
        )
      })
      .collect();

    std::fs::write(dir.path().join("env/placement.toml"), text).unwrap();

    let settings = PlacementSettings::read(dir.path()).unwrap().unwrap();
    let every: Vec<Ordered> = (0..count).map(Ordered::Placed).collect();

    assert_eq!(settings.machines.len(), count);
    assert_eq!(settings.combined_order().unwrap(), every);
    assert_eq!(settings.order().unwrap(), [every, vec![Ordered::Here]].concat());

    for (at, machine) in settings.machines.iter().enumerate() {
      assert_eq!(machine.label(), format!("machine-{at}"));
      assert_eq!(machine.ssh, [format!("ssh-{at}")]);
      assert_eq!(machine.disk_floor_bytes(), at as u64 * 1_000_000_000);
      assert_eq!(machine.disk_paths()[1], format!("/mnt/{at}"));
      assert_eq!(machine.listed, at > 0 || !top_level);
    }
  }
}

#[test]
fn machines_that_cannot_be_told_apart_or_reached_do_not_read() {
  let dir = tempfile::tempdir().unwrap();
  let here = &LANES.placed.here;
  let refused = |text: &str| {
    std::fs::create_dir_all(dir.path().join("env")).unwrap();
    std::fs::write(dir.path().join("env/placement.toml"), text).unwrap();
    PlacementSettings::read(dir.path()).unwrap().unwrap_err()
  };

  let twice = refused("destination = \"stand\"\n[[machines]]\ndestination = \"stand\"\n");

  assert!(
    twice.contains(&fill_marks(&LANES.placed.machine_twice, &[("name", "stand")])),
    "{twice}"
  );

  let taken = refused(&format!("[[machines]]\nmachine = \"{here}\"\ndestination = \"stand\"\n"));

  assert!(taken.contains(&fill_marks(&LANES.placed.machine_here, &[("here", here)])), "{taken}");

  let nowhere = refused("destination = \"stand\"\n[[machines]]\nmachine = \"machine-2\"\n");

  assert!(nowhere.contains(&LANES.placed.machine_unreachable), "{nowhere}");
  // A key of the whole file is no key of one machine.
  assert!(refused("[[machines]]\ndestination = \"stand\"\nbalance = \"even\"\n").contains("balance"));
}

fn read_settings(dir: &Path, text: &str) -> Result<PlacementSettings, String> {
  std::fs::create_dir_all(dir.join("env")).unwrap();
  std::fs::write(dir.join("env/placement.toml"), text).unwrap();
  PlacementSettings::read(dir).unwrap()
}

// "No [runners] table, no runners: the file reads as it did, and `runners` in an order is an unknown name"
#[test]
fn no_runners_table_places_as_before() {
  let dir = tempfile::tempdir().unwrap();
  let read = read_settings(dir.path(), "destination = \"stand\"\n").unwrap();

  assert_eq!(read.runners, None);
  assert_eq!(read.order().unwrap(), [Ordered::Placed(0), Ordered::Here]);
  assert!(
    read_settings(dir.path(), "destination = \"stand\"\norder = [\"local\", \"runners\"]\n").is_err()
  );
  assert!(read_settings(dir.path(), "destination = \"stand\"\nmachine = \"runners\"\n").is_ok());
  assert!(read_settings(dir.path(), "").unwrap().paused());
}

// "with the table and no order, every machine, this one, then the runners; a set never walks them"
#[test]
fn the_runners_table_adds_the_runners_after_this_machine() {
  let dir = tempfile::tempdir().unwrap();
  let read = read_settings(dir.path(), "destination = \"stand\"\n[runners]\n").unwrap();
  let runners = read.runners.clone().unwrap();

  assert_eq!((runners.concurrent, runners.after_seconds), (20, 30));
  assert_eq!(read.order().unwrap(), [Ordered::Placed(0), Ordered::Here, Ordered::Runners]);
  assert_eq!(read.combined_order().unwrap(), [Ordered::Placed(0)]);
  assert!(!read.set_steps_move());

  let left_out =
    read_settings(dir.path(), "destination = \"stand\"\norder = [\"local\"]\n[runners]\n").unwrap();

  assert_eq!(left_out.order().unwrap(), [Ordered::Here]);

  for refused in [
    "destination = \"stand\"\nmachine = \"runners\"\n[runners]\n",
    "[runners]\nconcurrent = 0\n",
    "[runners]\nunknown = 1\n",
  ] {
    assert!(read_settings(dir.path(), refused).is_err(), "{refused}");
  }
}

// "with no other machine, `local` and `runners` is placement all the same: a set runs here, its steps going on"
#[test]
fn the_runners_alone_beside_this_machine_are_placement() {
  let dir = tempfile::tempdir().unwrap();

  for text in ["[runners]\n", "order = [\"local\", \"runners\"]\n[runners]\n"] {
    let read = read_settings(dir.path(), text).unwrap();

    assert!(!read.paused(), "{text}");
    assert_eq!(read.combined_order().unwrap(), [Ordered::Here]);
    assert!(read.set_steps_move(), "{text}");

    let env = home_env(dir.path());
    let placed = PlacedMachines::named(dir.path(), &env).unwrap().unwrap();

    assert!(placed.machines.is_empty());
    assert!(placed.moves() && placed.moves_set());
    // Nothing is placed elsewhere: the run is this machine's.
    assert_eq!(placed.place(&ask(dir.path(), &env)), None);

    let mut ran = 0;

    assert_eq!(placed.place_moving(&ask(dir.path(), &env), &mut |_| ran += 1), None);
    assert_eq!(ran, 1, "{text}");
  }

  assert!(read_settings(dir.path(), "order = [\"local\"]\n[runners]\n").unwrap().paused());
}

fn home_env(dir: &Path) -> Env {
  let mut env = data_env(dir);

  env.insert("HOME".to_owned(), dir.to_string_lossy().into_owned());
  env
}

fn ask<'a>(dir: &Path, env: &'a Env) -> PlaceAsk<'a> {
  PlaceAsk {
    asked: Instant::now(),
    command: &[],
    adapter: Some("plain"),
    lane: Lane::Wide,
    programs: &[],
    cwd: dir.to_path_buf(),
    env,
    turn: None,
    invocation: None,
    begun: None,
    build: None,
  }
}

// "`wait` ... needs `local` or a placed machine in `order`"; "an order leaves this machine out where it does not
// name `local` and names `runners` or `last_resort` is `wait`"
#[test]
fn last_resort_and_an_order_say_whether_this_machine_is_left_out() {
  let dir = tempfile::tempdir().unwrap();
  let left_out = |text: &str| {
    let read = read_settings(dir.path(), text).unwrap();

    PlacementSettings::leaves_here_out(&read.order().unwrap(), read.last_resort())
  };
  let machine = "destination = \"stand\"\n";

  assert!(!left_out(machine));
  assert!(!left_out(&format!("{machine}order = [\"stand\"]\n")));
  assert!(left_out(&format!("{machine}order = [\"stand\"]\nlast_resort = \"wait\"\n")));
  assert!(left_out(&format!("{machine}order = [\"stand\", \"runners\"]\n[runners]\n")));
  assert!(!left_out(&format!("{machine}last_resort = \"wait\"\n")));
  assert!(!left_out(&format!("{machine}order = [\"runners\", \"local\"]\n[runners]\n")));

  for refused in [
    "order = [\"runners\"]\nlast_resort = \"wait\"\n[runners]\n",
    "destination = \"stand\"\nlast_resort = \"never\"\n",
  ] {
    let why = read_settings(dir.path(), refused).unwrap_err();

    assert!(why.contains("last_resort"), "{why}");
  }
}

// "`runners` may stand in `combined_order`; named nowhere, it is added where `order` names the runners and not
// `local`"
#[test]
fn a_set_takes_the_runners_as_named_and_by_default_only_where_this_machine_is_left_out() {
  let dir = tempfile::tempdir().unwrap();
  let set = |text: &str| {
    let text = format!("destination = \"stand\"\n{text}[runners]\n");

    read_settings(dir.path(), &text).unwrap().combined_order().unwrap()
  };

  assert_eq!(set(""), [Ordered::Placed(0)]);
  assert_eq!(set("order = [\"stand\", \"runners\"]\n"), [Ordered::Placed(0), Ordered::Runners]);
  assert_eq!(
    set("combined_order = [\"runners\", \"stand\", \"local\"]\n"),
    [Ordered::Runners, Ordered::Placed(0), Ordered::Here]
  );

  let alone = read_settings(dir.path(), "order = [\"runners\"]\n[runners]\n").unwrap();

  assert_eq!(alone.combined_order().unwrap(), [Ordered::Here], "with no machine placed");
}

#[test]
fn an_order_splits_around_the_runners_only_where_a_place_follows_them() {
  let dir = tempfile::tempdir().unwrap();
  let around = |order: &str| {
    let text = format!("destination = \"stand\"\n{order}[runners]\n");
    let order = read_settings(dir.path(), &text).unwrap().order().unwrap();

    PlacementSettings::around_runners(&order).map(|(before, after)| (before.to_vec(), after.to_vec()))
  };
  let (stand, here) = (Ordered::Placed(0), Ordered::Here);

  assert_eq!(
    around("order = [\"runners\", \"stand\", \"local\"]\n"),
    Some((vec![], vec![stand, here]))
  );
  assert_eq!(around("order = [\"stand\", \"runners\", \"local\"]\n"), Some((vec![stand], vec![here])));

  for order in [
    "order = [\"stand\", \"runners\"]\n",
    "order = [\"runners\"]\n",
    "order = [\"local\"]\n",
    "",
  ] {
    assert_eq!(around(order), None, "{order}");
  }
}
