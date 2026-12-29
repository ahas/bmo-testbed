use bmo_testbed_suite::share::Share;

use crate::stand::words;

fn shares(count: u64) -> Vec<Share> {
  (1..=count).map(|index| Share::read(&format!("{index}/{count}")).unwrap()).collect()
}

#[test]
fn every_name_falls_to_exactly_one_share_of_the_count() {
  let names: Vec<String> = (0..200).map(|at| format!("module::case_{at}")).collect();

  for count in [1, 3, 8] {
    for name in &names {
      assert_eq!(shares(count).iter().filter(|share| share.holds(name)).count(), 1, "{name} of {count}");
    }
  }
}

#[test]
fn a_share_that_does_not_read_is_refused() {
  for text in ["0/2", "3/2", "1", "a/b", "1/0"] {
    assert_eq!(Share::read(text), None, "{text}");
  }
}

#[test]
fn past_the_first_share_cargo_test_leaves_the_documentation_tests_out() {
  let [first, second] = shares(2)[..] else { unreachable!() };
  let asked = words(&["test", "--workspace", "--", "--nocapture"]);

  assert_eq!(
    first.cargo_words(&asked, "runner"),
    words(&["test", "--config", "runner", "--workspace", "--", "--nocapture"])
  );
  assert_eq!(
    second.cargo_words(&asked, "runner"),
    words(&["test", "--config", "runner", "--tests", "--workspace", "--", "--nocapture"])
  );
  assert!(!second.cargo_words(&words(&["test", "--lib"]), "runner").contains(&"--tests".to_owned()));

  for stands in [words(&["test", "--doc"]), words(&["test", "--no-run"]), words(&["build"])] {
    assert_eq!(second.cargo_words(&stands, "runner"), stands);
  }
}
