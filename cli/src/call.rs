//! The `call` verb (docs/boundary.md, 「`call`」): where the runs recorded under each named call stand.

use std::path::Path;

use bmo_testbed_core::answer::{Cut, cap_items};
use bmo_testbed_core::call_runs::{CallRun, is_call_id, runs_of};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;
use serde::Serialize;

use crate::said::Said;
use crate::words::CallArgs;

#[derive(Clone, Serialize)]
struct Call {
  id: String,
  runs: Vec<CallRun>,
}

fn thin(call: &Call) -> String {
  let said = &VERBS.call;

  if call.runs.is_empty() {
    return fill_marks(&said.none, &[("id", &call.id)]);
  }

  let line = |run: &CallRun| {
    let state = serde_json::to_value(run.state).unwrap_or_default();
    let words = run.words.join(" ");

    fill_marks(
      &said.run,
      &[("id", &call.id), ("state", state.as_str().unwrap_or_default()), ("words", &words)],
    )
  };

  call.runs.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// `call`: each call's runs in the order the ids were given, a call cut for the ceiling left out whole.
pub fn call(args: &CallArgs, data_root: &Path) -> Said {
  let said = &VERBS.call;

  if let Some(word) = args.ids.iter().find(|word| !is_call_id(word)) {
    return Said {
      err: vec![fill_marks(&said.no_id, &[("word", word)])],
      code: REFUSED_EXIT_CODE,
      ..Said::default()
    };
  }

  let calls: Vec<Call> = args
    .ids
    .iter()
    .map(|id| Call {
      id: id.clone(),
      runs: runs_of(data_root, id),
    })
    .collect();
  let render = |kept: &[Call]| {
    if args.json {
      serde_json::json!({ "calls": kept }).to_string()
    } else {
      kept.iter().map(thin).collect::<Vec<_>>().join("\n")
    }
  };
  let capped = cap_items(&calls, render, Cut::new(&said.unit, &said.how));

  Said {
    out: vec![render(capped.kept)],
    err: capped.note.into_iter().collect(),
    code: 0,
  }
}
