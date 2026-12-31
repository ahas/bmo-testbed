//! What a tied `placed` run left running once that `placed` is gone, found by the run's mark and ended
//! (docs/testbed.md, 「A holder that dies lets go」).

use std::io::Write as _;
use std::path::Path;

use crate::logs::{logs_dir, run_stamp};
use crate::policy::fill_marks;
use crate::policy::lanes::LANES;
use crate::process::{Ended, Ending, Outcome, TiedMark, end_run, tied_marks};
use crate::queue::{now_ms, try_flock};
use crate::scratch;
use crate::turn::process_env;

/// Ends what every gone `placed` of this data root left, each run logged under `logs_dir`; one sweep of a
/// data root at a time, and a call meeting one under way leaves it to that one.
pub fn sweep(data_root: &Path, ending: &Ending) {
  scratch::sweep(&scratch::machine_temp(&process_env()));

  let logs = logs_dir(data_root);
  let _ = std::fs::create_dir_all(&logs);
  let Some(_held) = try_flock(&logs.join("leftovers.lock")) else {
    return;
  };

  for tied in tied_marks() {
    if tied.data_root() == data_root && tied.gone() {
      end_left(&logs, &tied, ending);
    }
  }
}

fn end_left(logs: &Path, tied: &TiedMark, ending: &Ending) {
  let started = now_ms();
  let ended = end_run(None, Some(tied), ending);

  if ended.is_empty() {
    return;
  }

  let words = &LANES.leftover;
  let placed = tied.pid().to_string();
  let log = logs.join(format!("{}-leftover-{placed}.log", run_stamp(started)));
  let mut text = fill_marks(&words.head, &[("placed", &placed)]) + "\n";

  for one in &ended {
    text.push_str(&line_of(one));
    text.push('\n');
  }

  let count = ended.iter().filter(|one| one.outcome != Outcome::Standing).count().to_string();
  let said = match std::fs::write(&log, text) {
    Ok(()) => {
      fill_marks(&words.said, &[("count", &count), ("placed", &placed), ("log", &log.to_string_lossy())])
    }
    Err(why) => {
      fill_marks(&words.unwritten, &[("count", &count), ("placed", &placed), ("why", &why.to_string())])
    }
  };

  // The stream may have nobody reading it, which must not stop the sweep.
  let _ = writeln!(std::io::stderr(), "{said}");
}

fn line_of(ended: &Ended) -> String {
  let words = &LANES.leftover;
  let started = ended.started_ms.map_or_else(|| words.unknown.clone(), run_stamp);
  let outcome = match ended.outcome {
    Outcome::Term => &words.term,
    Outcome::Kill => &words.kill,
    Outcome::Standing => &words.standing,
  };

  fill_marks(
    &words.process,
    &[
      ("pid", &ended.pid.to_string()),
      ("started", &started),
      ("command", &ended.command),
      ("outcome", outcome),
    ],
  )
}
