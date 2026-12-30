//! What a close waits for in its lines (docs/testbed.md, 「The close line」): the close ahead and why, how long
//! it has waited behind each, and the telling of a wait that has stood too long.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::close_line::CloseEntry;
use crate::close_order::Why;
use crate::events::Event;
use crate::machine_hook::machine_hook;
use crate::memory_held::Telling;
use crate::policy::close_line::CLOSE_LINE;
use crate::policy::fill_marks;
use crate::queue::{claim_told, ticket_path};
use crate::turn::Env;

/// The event a close kept waiting too long is told with.
pub const HELD_EVENT: &str = "close-line-held";
/// The variable naming how long one wait lasts before it is told, in milliseconds, over the policy's.
pub const HELD_MS_VARIABLE: &str = "BMO_TESTBED_CLOSE_HELD_MS";

/// The close a wait is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
  /// The name of its tickets, and the lines it stands in.
  pub ticket: String,
  pub lines: BTreeSet<PathBuf>,
  pub entry: CloseEntry,
  pub why: Why,
  /// The repositories both closes hold.
  pub repositories: Vec<String>,
}

impl Blocked {
  /// The close and why it is waited for, as a waiting line says them.
  pub fn words(&self) -> String {
    fill_marks(&CLOSE_LINE.line.blocked, &[("who", &self.entry.words()), ("why", self.why.words())])
  }
}

/// How long a close waited behind one close for one reason, as its record keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseWait {
  /// The scope and checkout of the close waited for.
  pub scope: Option<String>,
  pub checkout: String,
  /// The repositories both closes hold.
  pub repositories: Vec<String>,
  pub why: Why,
  pub waited_ms: i64,
}

// The wait under way: whose it is, when the wait behind that close began and when it was last counted.
struct Current {
  blocked: Blocked,
  behind_since: i64,
  counted: i64,
  span: usize,
}

/// A close's waits, counted look by look.
#[derive(Default)]
pub struct Waits {
  since: Option<i64>,
  current: Option<Current>,
  // Each close waited behind, by its tickets' name, one to a reason.
  spans: Vec<(String, CloseWait)>,
  settled: HashSet<String>,
}

impl Waits {
  /// What the close is kept waiting by at `now`, none where it does not wait. The time since the last look counts
  /// against what kept it then.
  pub fn look(&mut self, now: i64, blocked: Option<&Blocked>) {
    let before = self.current.take();

    if let Some(before) = &before {
      self.spans[before.span].1.waited_ms += now - before.counted;
    }

    let Some(blocked) = blocked else {
      self.since = None;
      return;
    };

    self.since.get_or_insert(now);

    let same = |(ticket, wait): &(String, CloseWait)| *ticket == blocked.ticket && wait.why == blocked.why;
    let span = self.spans.iter().position(same).unwrap_or_else(|| {
      self.spans.push((
        blocked.ticket.clone(),
        CloseWait {
          scope: blocked.entry.scope.clone(),
          checkout: blocked.entry.checkout.clone(),
          repositories: blocked.repositories.clone(),
          why: blocked.why,
          waited_ms: 0,
        },
      ));
      self.spans.len() - 1
    });
    let behind_since = before
      .filter(|before| before.blocked.ticket == blocked.ticket)
      .map_or(now, |before| before.behind_since);

    self.current = Some(Current {
      blocked: blocked.clone(),
      behind_since,
      counted: now,
      span,
    });
  }

  /// When the wait under way began.
  pub fn since(&self) -> Option<i64> {
    self.since
  }

  pub fn waited(&self) -> Vec<CloseWait> {
    self.spans.iter().map(|(_, wait)| wait.clone()).collect()
  }

  /// The wait behind one close, told once it has lasted the policy's span: by whichever waiting close first
  /// marks that close's tickets, under `gate`. `own` names who waits.
  pub(crate) fn tell(
    &mut self,
    now: i64,
    gate: &dyn Fn() -> Option<std::fs::File>,
    data_root: &Path,
    env: &Env,
    own: &CloseEntry,
  ) -> Option<Telling> {
    let limit = env
      .get(HELD_MS_VARIABLE)
      .and_then(|value| value.trim().parse::<i64>().ok())
      .unwrap_or(CLOSE_LINE.numbers.held_tell_seconds.saturating_mul(1000));
    let current = self.current.as_ref()?;
    let (blocked, since) = (&current.blocked, current.behind_since);

    if now - since < limit || !self.settled.insert(blocked.ticket.clone()) {
      return None;
    }

    let tickets: Vec<PathBuf> =
      blocked.lines.iter().map(|line| ticket_path(line, &blocked.ticket)).collect();
    let _gate = gate();

    if !claim_told(&tickets) {
      return None;
    }

    let event = Told {
      waiting: own.words(),
      blocked: blocked.clone(),
      since,
      minutes: (now - since) / 60_000,
    };
    let (data_root, env) = (data_root.to_path_buf(), env.clone());

    Some(Telling::spawn(move || event.send(&data_root, &env)))
  }
}

struct Told {
  waiting: String,
  blocked: Blocked,
  since: i64,
  minutes: i64,
}

impl Told {
  fn send(&self, data_root: &Path, env: &Env) {
    let blocking = self.blocked.entry.words();
    let summary = fill_marks(
      &CLOSE_LINE.held.summary,
      &[
        ("waiting", &self.waiting),
        ("minutes", &self.minutes.to_string()),
        ("blocking", &blocking),
        ("why", self.blocked.why.words()),
      ],
    );
    let since = DateTime::from_timestamp_millis(self.since)
      .map(|since| since.to_rfc3339_opts(SecondsFormat::Millis, true));

    machine_hook(data_root, env).send(&Event {
      name: HELD_EVENT,
      commit: None,
      summary,
      detail: json!({
        "waiting": self.waiting,
        "blocking": blocking,
        "why": self.blocked.why,
        "since": since,
        "repositories": self.blocked.repositories,
      }),
    });
  }
}
