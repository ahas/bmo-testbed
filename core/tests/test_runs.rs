use std::path::Path;

use bmo_testbed_core::memory_gate::TestsTook;
use bmo_testbed_core::test_runs::TestRunRecord;
use bmo_testbed_core::turn::Env;

fn record(env: &Env, checkout: &Path, args: &[&str]) -> TestRunRecord {
  let args: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();

  TestRunRecord::of(env, checkout, &args).unwrap()
}

#[test]
fn chosen_tests_and_a_whole_run_are_kept_apart_and_another_checkout_reads_them() {
  let dir = tempfile::tempdir().unwrap();
  let env = Env::from([("BMO_DATA_DIR".to_owned(), dir.path().to_string_lossy().into_owned())]);
  let [one, other] = ["one", "other"].map(|name| {
    let root = dir.path().join(name);

    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("testbed.toml"), "testbed = 0\nname = \"sample\"\n").unwrap();
    root
  });
  let took = |seconds, bytes| TestsTook {
    seconds,
    bytes: Some(bytes),
  };

  record(&env, &one, &["test", "a_name"]).keep(took(3.0, 100));

  assert_eq!(record(&env, &other, &["test"]).known(), None);
  assert_eq!(record(&env, &other, &["test", "a_name"]).known(), Some(took(3.0, 100)));
}
