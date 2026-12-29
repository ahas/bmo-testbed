//! `runs`: the test runs the record holds for some checkouts or a deployment's unit, with their steps and long
//! tests (docs/boundary.md, 「`runs`」). It reads and changes nothing.

use std::path::Path;

use bmo_testbed_client::{Page, TestRun};
use bmo_testbed_core::declaration::root_of;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_record::Record;

use crate::own::called_from;
use crate::said::Said;
use crate::words::RunsArgs;

pub fn runs(args: &RunsArgs) -> Said {
  answered(&data_root(), args, &called_from())
}

/// What the verb says of the record under `data_root`, a checkout named read from `base`.
pub fn answered(data_root: &Path, args: &RunsArgs, base: &Path) -> Said {
  match read(data_root, args, base) {
    Ok(page) => Said {
      out: if args.json {
        vec![serde_json::to_string(&page).unwrap_or_default()]
      } else {
        lines(&page)
      },
      ..Said::default()
    },
    Err(why) => Said {
      err: vec![why],
      code: REFUSED_EXIT_CODE,
      ..Said::default()
    },
  }
}

fn read(data_root: &Path, args: &RunsArgs, base: &Path) -> Result<Page<TestRun>, String> {
  let checkouts = args
    .checkouts
    .iter()
    .map(|word| {
      root_of(&base.join(word))
        .map(|root| root.to_string_lossy().into_owned())
        .ok_or_else(|| fill_marks(&VERBS.runs.no_checkout, &[("word", word)]))
    })
    .collect::<Result<Vec<_>, _>>()?;

  Record::open(data_root)?.test_runs_of(&checkouts, args.unit.as_deref(), args.since)
}

fn lines(page: &Page<TestRun>) -> Vec<String> {
  let words = &VERBS.runs;
  let seconds = |ms: Option<i64>| ms.map_or_else(|| "-".to_owned(), |ms| (ms / 1000).to_string());
  let mut lines = Vec::new();

  for run in &page.items {
    lines.push(fill_shown(
      &words.run,
      &[
        ("id", &run.id),
        ("kind", &named(&run.kind)),
        ("state", &named(&run.state)),
        ("checkout", &run.checkout),
        ("command", &run.command),
        ("log", &run.log_path),
      ],
    ));

    for step in &run.steps {
      lines.push(fill_shown(
        &words.step,
        &[
          ("name", &step.name),
          ("state", &named(&step.state)),
          ("waited", &seconds(step.waited_ms)),
          ("ran", &seconds(step.spent_ms)),
        ],
      ));
    }

    for test in &run.long_tests {
      lines.push(fill_shown(&words.long_test, &[("name", &test.name), ("seconds", &test.seconds)]));
    }
  }

  if lines.is_empty() {
    lines.push(words.none.clone());
  }

  lines
}

// A member's variant by the name its JSON gives it.
fn named(value: &impl serde::Serialize) -> String {
  serde_json::to_value(value)
    .ok()
    .and_then(|value| value.as_str().map(str::to_owned))
    .unwrap_or_default()
}
