//! When the drill stands still (docs/backup.md, 「The restore drill」), over looks at moments the test names,
//! and the disk pressure read from a folder laid out as the control groups are.

use std::time::Duration;

use bmo_testbed_backup::give_way::{GiveWay, Readings, Reason, outside_io_pressure};

fn at(seconds: u64) -> Duration {
  Duration::from_secs(seconds)
}

const QUIET: Readings = Readings {
  talk: false,
  memory_pressure: Some(0.0),
  io_pressure: Some(0.0),
};
const TALK: Readings = Readings {
  talk: true,
  ..QUIET
};
const FULL: Readings = Readings {
  io_pressure: Some(50.0),
  ..QUIET
};

#[test]
fn a_talk_holds_the_drill_until_thirty_quiet_seconds_have_passed() {
  let mut judge = GiveWay::new(at(600), at(600));

  assert_eq!(judge.look(at(0), &TALK), Some(Reason::Talk));
  assert_eq!(judge.look(at(5), &QUIET), Some(Reason::Talk));
  assert_eq!(judge.look(at(34), &QUIET), Some(Reason::Talk));
  assert_eq!(judge.look(at(35), &QUIET), None);
}

#[test]
fn a_reason_whose_time_is_used_up_holds_no_more() {
  let mut judge = GiveWay::new(at(60), at(600));

  assert_eq!(judge.look(at(0), &TALK), Some(Reason::Talk));
  assert_eq!(judge.look(at(59), &TALK), Some(Reason::Talk));
  assert_eq!(judge.look(at(60), &TALK), None);
  assert_eq!(judge.look(at(3600), &TALK), None);
}

#[test]
fn a_full_computer_takes_nothing_of_the_talks_time() {
  let mut judge = GiveWay::new(at(60), at(100));

  assert_eq!(judge.look(at(0), &FULL), Some(Reason::Full));
  assert_eq!(judge.look(at(100), &FULL), None);
  assert_eq!(judge.look(at(200), &TALK), Some(Reason::Talk));
  assert_eq!(judge.look(at(259), &TALK), Some(Reason::Talk));
  assert_eq!(judge.look(at(260), &TALK), None);
}

#[test]
fn a_stall_inside_the_drills_own_slice_is_not_counted() {
  let root = tempfile::tempdir().unwrap();
  let group = |path: &str, percent: u32| {
    let dir = root.path().join(path);

    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("io.pressure"), format!("some avg10={percent}.00 avg60=0.00\n")).unwrap();
  };
  let own = "/user.slice/user@1.service/bmo.slice/bmo-backup.slice/drill.service";

  group("system.slice", 3);
  group("user.slice", 99);
  group("user.slice/user@1.service", 99);
  group("user.slice/user@1.service/app.slice", 7);
  group("user.slice/user@1.service/bmo.slice", 80);
  group("user.slice/user@1.service/bmo.slice/bmo-check.slice", 90);

  assert_eq!(outside_io_pressure(root.path(), own), Some(7.0));
}
