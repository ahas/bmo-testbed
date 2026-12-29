//! A second run of a failed step: it goes back to the machine its first ran on, into the bench as that run left
//! it, and by the order only where that machine cannot take it.

use super::order::{Both, far_apart, holding};
use super::*;

fn order(both: &Both, names: &str) {
  let file = both.dir.join("env/placement.toml");
  let text = std::fs::read_to_string(&file).unwrap();
  let kept: String = text
    .lines()
    .filter(|line| !line.starts_with("order"))
    .flat_map(|line| [line, "\n"])
    .collect();

  std::fs::write(&file, format!("{kept}order = {names}\n")).unwrap();
}

// The marking run, sent back on `back` where one is named.
fn marked(both: &Both, back: Option<&str>) -> Ran {
  let mut command =
    testbed(&both.repo, &both.dir, &["run", "--adapter", "plain", "--", "sh", "-c", &both.marking()]);

  command
    .env("HOME", &both.dir)
    .env("BMO_TESTBED_SEATS", "1")
    .env("BMO_TESTBED_TIMES", both.dir.join("times"));

  if let Some(back) = back {
    command.env(BACK_ON_VARIABLE, back);
  }

  let done = ran(&mut command);

  assert_eq!(done.code, 0, "{}\n{}", done.out, done.err);
  done
}

fn machines(both: &Both) -> Vec<Option<String>> {
  read_turn_times(&both.dir.join("times")).into_iter().map(|one| one.machine).collect()
}

fn far() -> String {
  far_apart("unset BMO_TESTBED_TIMES")
}

#[test]
fn a_second_run_goes_back_to_the_machine_its_first_ran_on_though_it_is_loaded() {
  let loaded = far_apart("unset BMO_TESTBED_TIMES; export BMO_TESTBED_LOADED_PERCENT=0");

  // This machine has a seat free and stands first, and the machine gone back to takes no run of the order.
  for ssh in [far(), loaded] {
    let both = Both::new([&LANES.placed.here, "machine-2"], &ssh);
    let done = marked(&both, Some("machine-2"));

    assert!(done.err.contains(&both.running_there()), "{}", done.err);
    assert_eq!(both.ran_lines(), 1);
    assert_eq!(machines(&both), [Some("machine-2".to_owned())]);
  }
}

#[test]
fn a_second_run_goes_by_the_order_where_the_machine_does_not_answer() {
  let both = Both::new([&LANES.placed.here, "machine-2"], &far_apart("exit 255"));
  let done = marked(&both, Some("machine-2"));

  assert!(!done.err.contains(&both.running_there()), "{}", done.err);
  assert_eq!(both.ran_lines(), 1);
  assert_eq!(machines(&both), [None]);
}

#[test]
fn a_second_run_whose_connection_breaks_after_it_went_back_runs_here_once() {
  let breaks = far_apart(&format!(
    "unset BMO_TESTBED_TIMES; case \"$*\" in *\" placed \"*) echo \"{}\" >&2; read go; exit 255 ;; esac",
    LANES.placed.turn_came
  ));
  let both = Both::new([&LANES.placed.here, "machine-2"], &breaks);
  let done = marked(&both, Some("machine-2"));
  let broke = fill_marks(&LANES.placed.broke_passed_on, &[("machine", "machine-2")]);

  assert!(done.err.contains(&broke), "{}", done.err);
  assert_eq!(both.ran_lines(), 1);
  // The last line says where the run came to its end.
  assert_eq!(machines(&both), [Some("machine-2".to_owned()), None]);
}

#[test]
fn a_second_run_whose_first_ran_here_stays_though_the_order_names_another_machine_first() {
  let both = Both::new(["machine-2", &LANES.placed.here], &far());
  let done = marked(&both, Some(&LANES.placed.here));

  assert!(!done.err.contains(&both.running_there()), "{}", done.err);
  assert_eq!(both.ran_lines(), 1);
}

#[test]
fn a_run_sent_straight_to_a_placed_machine_writes_its_line_with_no_wait() {
  let both = Both::new(["machine-2", &LANES.placed.here], &far());

  order(&both, "[\"machine-2\"]");
  marked(&both, None);

  let times = read_turn_times(&both.dir.join("times"));

  assert_eq!(times.len(), 1, "{times:?}");
  assert_eq!((times[0].machine.as_deref(), times[0].waited_seconds), (Some("machine-2"), 0.0));
}

#[test]
fn a_second_run_waiting_for_the_machine_it_goes_back_to_says_so_and_waits_there() {
  let both = Both::new([&LANES.placed.here, "machine-2"], &far());
  let far_seat = holding(&both.far_lock(), Lane::Wide);
  let mut run =
    testbed(&both.repo, &both.dir, &["run", "--adapter", "plain", "--", "sh", "-c", &both.marking()])
      .env("HOME", &both.dir)
      .env("BMO_TESTBED_SEATS", "1")
      .env(STANDING_VARIABLE, "50")
      .env(BACK_ON_VARIABLE, "machine-2")
      .spawn()
      .expect("the binary starts");
  let errors = run.stderr.take().unwrap();
  let (heard, lines) = std::sync::mpsc::channel::<String>();
  let reading = std::thread::spawn(move || {
    for line in std::io::BufRead::lines(std::io::BufReader::new(errors)).map_while(Result::ok) {
      let _ = heard.send(line);
    }
  });
  let waiting = fill_marks(
    LANES.placed.still_running.split("{seconds}").next().unwrap(),
    &[("machine", "machine-2")],
  );

  // Said while the seat there is still held, though one here is free.
  while !lines
    .recv_timeout(Duration::from_secs(60))
    .expect("a line while it waits")
    .starts_with(&waiting)
  {}

  assert_eq!(both.ran_lines(), 0);
  drop(far_seat);

  let done = finished(run);

  reading.join().unwrap();
  assert_eq!((done.code, both.ran_lines()), (0, 1), "{}", done.out);
}

// What an open file of the checkout became on the bench is left as the first run laid it, the setup not run
// again, until the checkout moves.
#[test]
fn a_second_run_writes_nothing_in_the_bench_again_and_sets_nothing_up_there() {
  let both = Both::new(["machine-2", &LANES.placed.here], &far());
  let declare = |note: &str| {
    let text =
      format!("testbed = 0\n# {note}\n\n[test]\nsetup = [\"echo set >> \\\"$BMO_DATA_DIR/set\\\"\"]\n");

    std::fs::write(both.repo.join("testbed.toml"), text).unwrap();
  };
  let bench = both.dir.join("bench/repo/testbed.toml");
  let written = || std::fs::metadata(&bench).unwrap().modified().unwrap();
  let set_up = || std::fs::read_to_string(both.dir.join("set")).unwrap().lines().count();

  declare("open");
  marked(&both, None);

  let first = written();

  marked(&both, Some("machine-2"));
  assert_eq!((written(), set_up(), both.ran_lines()), (first, 1, 2));

  declare("moved");
  marked(&both, Some("machine-2"));
  assert!(std::fs::read_to_string(&bench).unwrap().contains("# moved"));
  assert_eq!(set_up(), 2);
}
