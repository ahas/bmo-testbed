//! What a run is expected to take on each machine, from the turns kept of its command and of others.

use bmo_testbed_core::expected::Expected;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::turn_runs::TurnRun;

const NOW: i64 = 100 * DAY_MS;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

// Runs of a command on `machine`, as many as count towards its pace.
fn reused(machine: Option<&str>, seconds: f64) -> Vec<TurnRun> {
  let run = TurnRun {
    ran_seconds: seconds,
    ended: NOW,
    machine: machine.map(str::to_owned),
    cold: Some(false),
    ..TurnRun::default()
  };

  vec![run; LANES.choice.least_runs]
}

fn cold(machine: Option<&str>, seconds: f64) -> TurnRun {
  TurnRun {
    cold: Some(true),
    ran_seconds: seconds,
    ..reused(machine, seconds).remove(0)
  }
}

// A command each machine has reused at `seconds` and one built from nothing at `from_nothing`.
fn command(
  seconds: &[(Option<&str>, f64)],
  from_nothing: &[(Option<&str>, f64)],
) -> Vec<(bool, Vec<TurnRun>)> {
  let mut runs: Vec<TurnRun> = seconds.iter().flat_map(|(machine, ran)| reused(*machine, *ran)).collect();

  runs.extend(from_nothing.iter().map(|(machine, ran)| cold(*machine, *ran)));
  vec![(true, runs)]
}

#[test]
fn a_fast_machine_without_the_build_beats_a_slow_holder_until_the_build_costs_more() {
  let speeds = [(Some("fast"), 10.0), (Some("slow"), 40.0)];
  let cheap = Expected::of(&command(&speeds, &[(Some("fast"), 20.0)]), true, NOW).unwrap();

  assert!(cheap.seconds(Some("fast"), false) < cheap.seconds(Some("slow"), true));

  let dear = Expected::of(&command(&speeds, &[(Some("fast"), 100.0)]), true, NOW).unwrap();

  assert!(dear.seconds(Some("fast"), false) > dear.seconds(Some("slow"), true));
}

#[test]
fn a_machine_with_no_record_counts_as_usual_among_one_two_or_five() {
  for count in [1, 2, 5] {
    let names: Vec<String> = (0..count).map(|at| format!("machine-{at}")).collect();
    let speeds: Vec<(Option<&str>, f64)> = names
      .iter()
      .enumerate()
      .map(|(at, name)| (Some(name.as_str()), 10.0 * (at + 1) as f64))
      .collect();
    let expected = Expected::of(&command(&speeds, &[]), false, NOW).unwrap();

    for pair in names.windows(2) {
      assert!(expected.seconds(Some(&pair[0]), true) < expected.seconds(Some(&pair[1]), true));
    }

    let unknown = expected.seconds(Some("new"), true);

    assert_eq!(unknown, expected.seconds(None, true), "{count} machines");
    assert!(unknown > 0.0);
  }
}

#[test]
fn nothing_is_said_without_a_recent_record_of_the_command_or_of_its_build() {
  let speeds = [(None, 10.0), (Some("other"), 20.0)];
  let commands = command(&speeds, &[]);

  assert!(Expected::of(&commands, true, NOW).is_none(), "no build from nothing was kept");
  assert!(Expected::of(&commands, false, NOW).is_some());

  let later = NOW + (LANES.choice.days as i64 + 1) * DAY_MS;

  assert!(Expected::of(&commands, false, later).is_none(), "records past their days are not read");
}

#[test]
fn a_machine_with_no_record_stands_between_the_two_that_have_one() {
  let speeds = [(Some("fast"), 10.0), (Some("slow"), 40.0)];
  let expected = Expected::of(&command(&speeds, &[]), false, NOW).unwrap();
  let unknown = expected.seconds(Some("new"), true);

  assert!(expected.seconds(Some("fast"), true) < unknown);
  assert!(unknown < expected.seconds(Some("slow"), true));
}

#[test]
fn a_run_not_known_to_have_built_tells_its_time_to_a_run_that_builds_nothing_alone() {
  let mut commands = command(&[(None, 10.0), (Some("other"), 40.0)], &[(None, 20.0)]);

  for run in &mut commands[0].1 {
    if run.cold == Some(false) {
      run.cold = None;
    }
  }

  assert!(Expected::of(&commands, true, NOW).is_none());

  let expected = Expected::of(&commands, false, NOW).unwrap();

  assert_eq!(
    expected.seconds(None, true),
    expected.seconds(Some("other"), true),
    "no pace is read off them"
  );
}

#[test]
fn a_pace_is_read_from_every_command_two_machines_ran() {
  let mut commands = command(&[(None, 10.0)], &[]);

  commands.push((false, [reused(None, 100.0), reused(Some("other"), 400.0)].concat()));

  let expected = Expected::of(&commands, false, NOW).unwrap();

  assert!(expected.seconds(None, true) < expected.seconds(Some("other"), true));
}

#[test]
fn a_pace_holds_across_commands_that_different_machines_ran() {
  let mut commands = command(&[(Some("fast"), 10.0), (Some("middle"), 40.0)], &[]);

  commands.push((false, [reused(Some("middle"), 40.0), reused(Some("slow"), 50.0)].concat()));

  let expected = Expected::of(&commands, false, NOW).unwrap();
  let seconds = |machine| expected.seconds(Some(machine), true);

  assert!(seconds("fast") < seconds("middle"));
  assert!(seconds("middle") < seconds("slow"));
}
