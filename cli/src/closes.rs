//! `closes`: the closes the record holds, one line each and their totals (docs/boundary.md, 「`closes`」).

use std::collections::BTreeMap;
use std::path::Path;

use bmo_testbed_core::answer::{Cut, cap_items};
use bmo_testbed_core::close_wait::CloseWait;
use bmo_testbed_core::policy::close_line::CLOSE_LINE;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::record::RECORD;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_record::{CloseOutcome, Record, RecordedClose};
use chrono::{DateTime, Local};
use serde::Serialize;
use serde_json::json;

use crate::said::Said;
use crate::words::ClosesArgs;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

// What a close, or all of them, spent: `checked` is the checks' time less the wait for a seat inside them, and
// `outside` the rounds' time the checks' own accounts leave out.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Spent {
  checks: usize,
  checked_ms: i64,
  seat_waited_ms: i64,
  line_waited_ms: i64,
  outside_ms: i64,
}

impl Spent {
  fn of<'a>(closes: impl IntoIterator<Item = &'a RecordedClose>) -> Self {
    closes.into_iter().fold(Self::default(), |mut spent, one| {
      spent.line_waited_ms += one.close.waited_ms;

      for round in &one.close.rounds {
        let waited = round.waited_ms.unwrap_or(0);

        spent.checks += 1;
        spent.checked_ms += round.spent_ms.map_or(0, |all| all - waited);
        spent.seat_waited_ms += waited;
        spent.outside_ms += (round.ended_at - round.started_at - round.spent_ms.unwrap_or(0)).max(0);
      }

      spent
    })
  }

  // The words' marks filled with what was spent, in whole seconds.
  fn said(&self, words: &str, more: &[(&str, &str)]) -> String {
    let seconds = |ms: i64| ((ms + 500) / 1000).to_string();
    let (checks, checked) = (self.checks.to_string(), seconds(self.checked_ms));
    let (seat, line) = (seconds(self.seat_waited_ms), seconds(self.line_waited_ms));
    let outside = seconds(self.outside_ms);
    let mut marks = vec![
      ("checks", checks.as_str()),
      ("checked", &checked),
      ("seat", &seat),
      ("line", &line),
      ("outside", &outside),
    ];

    marks.extend_from_slice(more);
    fill_marks(words, &marks)
  }
}

fn row(one: &RecordedClose) -> String {
  let words = &VERBS.closes;
  let at = DateTime::from_timestamp_millis(one.at)
    .map(|at| at.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S").to_string())
    .unwrap_or_default();
  let outcome = match one.close.outcome {
    CloseOutcome::Landed => &words.landed,
    CloseOutcome::Refused => &words.refused,
    CloseOutcome::Stopped => &words.stopped,
  };
  let names: Vec<&str> = one.close.repositories.iter().map(|one| one.name.as_str()).collect();

  let row = Spent::of([one])
    .said(&words.row, &[("at", &at), ("outcome", outcome), ("repositories", &names.join(", "))]);

  match longest_wait(&one.close.waits) {
    Some((who, ms)) => {
      let seconds = ((ms + 500) / 1000).to_string();

      row + &fill_marks(&words.kept, &[("who", &who), ("seconds", &seconds)])
    }
    None => row,
  }
}

// The close waited behind the longest, over every reason, and how long.
fn longest_wait(waits: &[CloseWait]) -> Option<(String, i64)> {
  let mut behind: BTreeMap<String, i64> = BTreeMap::new();

  for wait in waits {
    let who: Vec<&str> =
      [wait.scope.as_deref(), Some(wait.checkout.as_str())].into_iter().flatten().collect();

    *behind.entry(who.join(&CLOSE_LINE.line.joiner)).or_default() += wait.waited_ms;
  }

  behind.into_iter().max_by_key(|(_, ms)| *ms)
}

/// The closes of the last `--days`, the record's whole span where none is named, newest first.
pub fn closes(args: &ClosesArgs, data_root: &Path) -> Said {
  let words = &VERBS.closes;
  let days = args.days.unwrap_or(RECORD.keep_days);
  let since = now_ms().saturating_sub(days.saturating_mul(DAY_MS));
  let closes = match Record::open(data_root).and_then(|record| record.closes(since)) {
    Ok(closes) => closes,
    Err(why) => {
      return Said {
        err: vec![fill_marks(&words.unread, &[("why", &why)])],
        code: 1,
        ..Said::default()
      };
    }
  };
  // The totals are over every close, whichever of them the ceiling keeps.
  let total = Spent::of(&closes);
  let per = format!("{:.2}", total.checks as f64 / closes.len().max(1) as f64);
  let count = closes.len().to_string();
  let cut = Cut::new(&words.unit, &words.how);

  if args.json {
    let answer = |kept: &[RecordedClose]| {
      let mut totals = json!(total);

      totals["closes"] = json!(closes.len());
      let rows: Vec<_> = kept
        .iter()
        .map(|one| {
          let mut row = json!(one);

          row["outsideMs"] = json!(Spent::of([one]).outside_ms);
          row
        })
        .collect();

      json!({ "closes": rows, "left": closes.len() - kept.len(), "totals": totals }).to_string()
    };
    let capped = cap_items(&closes, answer, cut);

    return Said {
      out: vec![answer(capped.kept)],
      ..Said::default()
    };
  }

  if closes.is_empty() {
    return Said {
      out: vec![fill_marks(&words.none, &[("days", &days.to_string())])],
      ..Said::default()
    };
  }

  let rows: Vec<String> = closes.iter().map(row).collect();
  let summary = total.said(&words.total, &[("closes", &count), ("per", &per)]);
  let capped = cap_items(&rows, |kept| format!("{}\n{summary}\n", kept.join("\n")), cut);
  let mut out = capped.kept.to_vec();

  out.extend(capped.note);
  out.push(summary);

  Said {
    out,
    ..Said::default()
  }
}
