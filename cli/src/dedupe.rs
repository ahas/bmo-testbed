//! `dedupe` (docs/boundary.md, 「The verbs」; docs/dedupe.md): the settings read from the data root, one run
//! at a time, each set's bytes before and after, and an event where anything failed. The run itself is the
//! dedupe crate's; this is the verb's side.

use std::time::{Instant, SystemTime};

use bmo_testbed_backup::outcome::Voice as _;
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::queue::{LockWait, take_lock};
use bmo_testbed_core::turn::{NOT_RUN_EXIT_CODE, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_dedupe::index::{Index, index_path};
use bmo_testbed_dedupe::pass::{Report, pass};
use bmo_testbed_dedupe::policy::DEDUPE;
use bmo_testbed_dedupe::read::Pace;
use bmo_testbed_dedupe::settings::{Plan, settings_path};

use crate::backup::{Printed, output_is_journal};
use crate::words::DedupeArgs;

/// 0 where every file was handled, and where no settings file stands at all, 1 where any failed, 2 where
/// the settings file does not read, 75 where another run holds the lock.
pub fn dedupe(args: &DedupeArgs) -> u8 {
  let words = &DEDUPE.words;
  let env = process_env();
  let root = data_root();
  let path = settings_path(&root);
  let mut say = Printed {
    journal: output_is_journal(env.get("JOURNAL_STREAM").map(String::as_str)),
  };

  if !path.exists() {
    say.line(&fill_shown(&words.no_settings, &[("path", &path.display())]));
    return 0;
  }

  let plan = match Plan::read(&path) {
    Ok(plan) => plan,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let wait = LockWait {
    holder: words.holder.clone(),
    ..LockWait::default()
  };
  let _ = std::fs::create_dir_all(root.join("locks"));
  let Some(_held) = take_lock(&root.join("locks").join(&DEDUPE.names.lock), 0.0, wait) else {
    eprintln!("{}", words.locked);
    return NOT_RUN_EXIT_CODE;
  };
  let dry_run = args.dry_run || plan.dry_run;
  let started = Instant::now();
  let mut pace = Pace::new(Some(DEDUPE.numbers.read_bytes_per_second));
  let failed = match Index::open(&index_path(&root))
    .and_then(|index| pass(&plan, &index, SystemTime::now(), &mut pace, dry_run))
  {
    Ok(report) => {
      print_counts(&report, dry_run, started.elapsed().as_secs(), &mut say);
      report.failed
    }
    Err(why) => vec![why],
  };

  if failed.is_empty() {
    return 0;
  }

  let count = failed.len();
  let mut said: Vec<String> = failed.into_iter().take(DEDUPE.numbers.failures_said).collect();

  if count > said.len() {
    said.push(fill_shown(&words.more_failures, &[("count", &(count - said.len()))]));
  }

  for line in &said {
    say.failure(line);
  }

  let summary = fill_shown(&words.failed_summary, &[("count", &count)]);

  say.failure(&fill_marks(&words.failed_event, &[("event", "dedupe-failed"), ("summary", &summary)]));

  let repo = std::env::current_dir().ok().and_then(|cwd| Repository::read(&cwd).ok());

  Hook::of(repo.as_ref(), &env).send(&Event {
    name: "dedupe-failed",
    commit: None,
    summary,
    detail: serde_json::json!({ "failures": said }),
  });

  1
}

fn print_counts(report: &Report, dry_run: bool, seconds: u64, say: &mut Printed) {
  let words = &DEDUPE.words;

  for set in &report.sets {
    say.line(&fill_shown(
      &words.set_line,
      &[
        ("name", &set.name),
        ("files", &set.files),
        ("before", &set.bytes_before),
        ("after", &set.bytes_after),
      ],
    ));
  }

  let files: usize = report.sets.iter().map(|set| set.files).sum();
  let before: u64 = report.sets.iter().map(|set| set.bytes_before).sum();
  let after: u64 = report.sets.iter().map(|set| set.bytes_after).sum();
  let total = if dry_run { &words.dry_total } else { &words.total };

  say.line(&fill_shown(
    total,
    &[
      ("files", &files),
      ("before", &before),
      ("after", &after),
      ("saved", &(before - after)),
      ("hashed", &report.hashed),
      ("seconds", &seconds),
    ],
  ));
}
