//! This machine's lane settings (docs/testbed.md, 「This machine's lane settings」): each key the file names stands
//! over the lane policy's, a missing file or key is the policy's, a variable of the run's environment stands over
//! both, a calm machine opens its calm seats beside its own, and a lane's fill is read as its share of its seats.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use bmo_testbed_core::lane_settings::{LaneSettings, calm};
use bmo_testbed_core::placement::{Fill, loaded_percent};
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::{end_tree, process_alive};
use bmo_testbed_core::turn::{Env, Lane};

use crate::stand::{TakenDown, until};

// An environment whose data root is `data`, with the settings file holding `text` where one is given.
fn env_with(data: &Path, text: Option<&str>) -> Env {
  if let Some(text) = text {
    std::fs::create_dir_all(data.join("env")).unwrap();
    std::fs::write(data.join("env/lanes.toml"), text).unwrap();
  }

  HashMap::from([("BMO_DATA_DIR".to_owned(), data.to_string_lossy().into_owned())])
}

// "a run's environment naming no data root, neither `BMO_DATA_DIR` nor `HOME`, is refused on the line naming
// both": no settings are read anywhere in its place, and a lane asked for its seats stops on that line
#[test]
fn an_environment_naming_no_data_root_is_refused() {
  let why = LaneSettings::of(&Env::new()).expect_err("no data root is named");

  assert!(why.contains("BMO_DATA_DIR") && why.contains("HOME"), "{why}");
  assert!(
    LaneSettings::of(&Env::from([("BMO_DATA_DIR".to_owned(), String::new())])).is_err(),
    "an empty data root names none"
  );
}

#[test]
#[should_panic(expected = "BMO_DATA_DIR")]
fn a_lane_s_seats_are_not_read_where_no_data_root_is_named() {
  Lane::Wide.seats(&Env::new());
}

#[test]
fn the_settings_stand_over_the_policy_and_a_missing_or_unreadable_file_is_the_policy() {
  let data = tempfile::tempdir().unwrap();

  assert_eq!(LaneSettings::named(&env_with(data.path(), None)), LaneSettings::default());
  assert_eq!(LaneSettings::named(&env_with(data.path(), None)).seats(), LANES.numbers.seats.max(1));

  let named = LaneSettings::named(&env_with(
    data.path(),
    Some("seats = 5\ncalm_percent = 20\ncalm_seats = 2\nloaded_percent = 80\nhold_minutes = 90\n"),
  ));

  assert_eq!(named.seats(), 5);
  assert_eq!(named.calm_percent(), 20);
  assert_eq!(named.calm_seats(), 2);
  assert_eq!(named.loaded_percent(), 80);
  assert_eq!(named.hold_ms(), Some(90 * 60_000));

  let fresh = tempfile::tempdir().unwrap();
  let unreadable = LaneSettings::named(&env_with(fresh.path(), Some("seats = \"many\"\n")));

  assert_eq!(unreadable, LaneSettings::default(), "a file never read is the policy's");
  assert_eq!(LaneSettings::default().hold_ms(), None, "no hold limit by default");
}

#[test]
fn a_file_that_stops_reading_keeps_what_was_last_read_and_an_emptied_one_only_while_it_settles() {
  let data = tempfile::tempdir().unwrap();
  let file = data.path().join("env/lanes.toml");
  let seats = |text: &str| LaneSettings::named(&env_with(data.path(), Some(text))).seats();

  assert_eq!(seats("seats = 1\n"), 1);
  assert_eq!(seats("seats = \"many\"\n"), 1);
  assert_eq!(seats("seats = 2\n"), 2);
  assert_eq!(seats(""), 2);

  std::fs::remove_file(&file).unwrap();

  assert_eq!(LaneSettings::at(&file).seats(), 2);
  assert_eq!(LaneSettings::at_settling(&file, Duration::ZERO), LaneSettings::default());
  assert_eq!(
    LaneSettings::at(&file),
    LaneSettings::default(),
    "what was forgotten does not come back"
  );
}

#[test]
fn the_wide_lane_s_seats_are_the_variable_s_else_the_settings_with_the_calm_seats_while_calm() {
  let data = tempfile::tempdir().unwrap();
  let never_calm = env_with(data.path(), Some("seats = 4\ncalm_percent = 0\ncalm_seats = 3\n"));

  assert_eq!(Lane::Wide.seats(&never_calm), 4, "a machine never calm opens no calm seats");
  assert_eq!(Lane::Narrow.seats(&never_calm), LANES.numbers.narrow_seats);

  let always_calm = env_with(data.path(), Some("seats = 4\ncalm_percent = 100000000\ncalm_seats = 3\n"));

  assert_eq!(Lane::Wide.seats(&always_calm), 7, "a calm machine opens its calm seats beside its own");

  let mut named = always_calm.clone();

  named.insert("BMO_TESTBED_SEATS".to_owned(), "2".to_owned());
  assert_eq!(Lane::Wide.seats(&named), 2, "the variable stands over the settings");
}

#[test]
fn the_loaded_share_is_the_variable_s_else_the_settings_else_the_policy() {
  let data = tempfile::tempdir().unwrap();

  assert_eq!(loaded_percent(&env_with(data.path(), None)), LANES.numbers.loaded_percent);

  let settings = env_with(data.path(), Some("loaded_percent = 90\n"));

  assert_eq!(loaded_percent(&settings), 90);

  let mut named = settings.clone();

  named.insert("BMO_TESTBED_LOADED_PERCENT".to_owned(), "75".to_owned());
  assert_eq!(loaded_percent(&named), 75);
}

#[test]
fn a_machine_is_calm_below_its_share_and_never_on_a_load_it_cannot_read() {
  assert!(calm(Some(3.0), 12, 34), "3 of 12 threads is below 34 percent");
  assert!(!calm(Some(4.08), 12, 34), "at the share is not calm");
  assert!(!calm(None, 12, 34), "a load that does not read is not calm");
}

#[test]
fn a_fill_is_read_off_its_line_and_weighed_as_its_share_of_its_own_seats() {
  let full = Fill {
    taken: 3,
    seats: 3,
    memory: None,
    holds: false,
  };
  let half = Fill {
    taken: 3,
    seats: 6,
    memory: None,
    holds: false,
  };

  assert_eq!(Fill::read(&full.said()), Some(full));
  assert_eq!(Fill::read("2"), None);
  // A machine that tells no memory is read for its seats; one that does is read for both.
  assert_eq!(Fill::read("1 3").and_then(|fill| fill.memory), None);
  assert_eq!(Fill::read("1 3 4096").and_then(|fill| fill.memory), Some(4096));
  assert_eq!(Fill::read("2 0"), None, "a lane of no seats is no lane");
  assert!(half.less_than(&full), "three of six stands less full than three of three");
  assert!(!full.less_than(&half));
  assert!(
    !full.less_than(&Fill {
      taken: 1,
      seats: 1,
      memory: None,
      holds: false,
    }),
    "equally full is not less"
  );
}

#[test]
fn a_tree_ended_takes_the_process_and_every_one_below_it() {
  let mut parent = TakenDown(
    std::process::Command::new("sh")
      .args(["-c", "sleep 600 & sleep 600 & wait"])
      .spawn()
      .unwrap(),
  );
  let pid = i64::from(parent.0.id());
  let mut children: Vec<i64> = Vec::new();

  until("two sleeps under the shell", || {
    children = std::fs::read_dir(format!("/proc/{pid}/task"))
      .unwrap()
      .flatten()
      .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
      .flat_map(|children| {
        children.split_whitespace().filter_map(|child| child.parse().ok()).collect::<Vec<i64>>()
      })
      .collect();
    children.len() == 2
  });

  end_tree(pid);
  let _ = parent.0.wait();

  until("every process below it to be gone", || {
    children.iter().all(|child| !process_alive(*child))
  });
}
