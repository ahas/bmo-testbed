use std::path::Path;
use std::time::{Duration, SystemTime};

use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::slow_library::{names_slow_library, slow_libraries};

fn unit(profile: &Path, name: &str, invoked: SystemTime, took: u64) {
  let dir = profile.join(".fingerprint").join(format!("{name}-0123456789abcdef"));
  let library = format!("lib-{name}");
  let done = invoked + Duration::from_secs(took);

  std::fs::create_dir_all(&dir).unwrap();

  for (file, at) in [
    ("invoked.timestamp", invoked),
    (library.as_str(), done),
    (&format!("{library}.json"), done),
  ] {
    std::fs::File::create(dir.join(file)).unwrap().set_modified(at).unwrap();
  }
}

#[test]
fn only_a_library_compiled_since_the_start_and_past_the_limit_is_named() {
  let dir = tempfile::tempdir().unwrap();
  let since = SystemTime::now();
  let limit = SUITE.slow_library.seconds;

  unit(dir.path(), "slow", since, limit + 60);
  unit(dir.path(), "quick", since, limit);
  unit(dir.path(), "earlier", since - Duration::from_secs(3600), limit + 60);

  let said = slow_libraries(dir.path(), since);

  assert_eq!(said.len(), 1, "{said:?}");
  assert!(
    said[0].starts_with("notice:") && said[0].contains(" slow ") && !said[0].contains(".json"),
    "{said:?}"
  );
  assert!(names_slow_library(&said[0]));
  assert!(!names_slow_library("notice: something else"));
}
