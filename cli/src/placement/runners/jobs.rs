//! Where the jobs of a run sent there stand before their command, and how long a run sent ahead of the other
//! places is waited for by it.

use std::time::Duration;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::RUNNERS;

use super::{Job, RunnerPlacement};

// The workflow's step running a job's command.
const COMMAND_STEP: &str = "run";

/// A run's jobs, each counted once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobStands {
  pub total: usize,
  /// Those no runner has taken.
  pub unstarted: usize,
  /// Those at their command.
  pub ready: usize,
  /// Each preparing on its runner, with the step it is on.
  pub preparing: Vec<(String, String)>,
  /// Those that failed before their command.
  pub failed: Vec<String>,
}

impl JobStands {
  pub(super) fn unstarted(total: usize) -> Self {
    Self {
      total,
      unstarted: total,
      ..Self::default()
    }
  }

  pub(super) fn of(jobs: &[Job], total: usize) -> Self {
    let mut stands = Self {
      total,
      ..Self::default()
    };

    for index in 0..total {
      let name = format!("bench {index}");
      let Some(job) = jobs.iter().find(|job| job.name == name) else {
        stands.unstarted += 1;
        continue;
      };
      let at_command = job.steps.iter().any(|step| {
        step.name == COMMAND_STEP
          && ["in_progress", "completed"].contains(&step.status.as_str())
          && step.conclusion.as_deref() != Some("skipped")
      });

      if at_command {
        stands.ready += 1;
      } else if job.status == "completed" && job.conclusion.as_deref() == Some("failure") {
        stands.failed.push(name);
      } else if job.status == "in_progress" {
        let step = job
          .steps
          .iter()
          .find(|step| step.status == "in_progress")
          .or_else(|| job.steps.iter().find(|step| step.status != "completed"))
          .map_or_else(|| RUNNERS.words.unnamed_step.clone(), |step| step.name.clone());

        stands.preparing.push((name, step));
      } else {
        stands.unstarted += 1;
      }
    }

    stands
  }

  pub(super) fn all_at_command(&self) -> bool {
    self.ready == self.total
  }

  /// Every job has a runner, none failed and at least half are at their command: the rest are only late.
  pub(super) fn late_only(&self) -> bool {
    self.unstarted == 0 && self.failed.is_empty() && self.ready > 0 && self.ready * 2 >= self.total
  }

  fn late_ones(&self) -> String {
    let named: Vec<String> = self.preparing.iter().map(|(job, step)| format!("{job} ({step})")).collect();

    named.join(", ")
  }

  /// The line saying why a run not at its command after `limit` is given up on: the jobs no runner has taken
  /// in `unstarted`'s words, else those still preparing in `preparing`'s.
  pub(super) fn over_line(&self, limit: Duration, unstarted: &str, preparing: &str) -> String {
    let seconds = limit.as_secs().to_string();

    if self.unstarted == 0 && !self.preparing.is_empty() {
      let jobs = self.late_ones();

      return fill_marks(preparing, &[("jobs", &jobs), ("seconds", &seconds)]);
    }

    let (count, total) = (self.unstarted.to_string(), self.total.to_string());

    fill_marks(unstarted, &[("unstarted", &count), ("total", &total), ("seconds", &seconds)])
  }
}

/// What the other places do about a run sent ahead of them.
pub(crate) enum Awaiting {
  /// They wait on, saying this line once where there is one.
  On(Option<String>),
  /// They are looked at too, for the reason said.
  Over(String),
}

impl RunnerPlacement {
  /// What a run pushed `elapsed` ago whose jobs stand so is to the places after the runners.
  pub(crate) fn awaiting(&self, elapsed: Duration, jobs: &JobStands) -> Awaiting {
    let late = jobs.late_only();
    let limit = if late { self.preparing } else { self.lead };

    if elapsed >= limit {
      let words = &RUNNERS.words;

      return Awaiting::Over(jobs.over_line(limit, &words.lead_over, &words.preparing_over));
    }

    Awaiting::On((late && !jobs.preparing.is_empty() && elapsed >= self.lead).then(|| {
      let seconds = self.preparing.as_secs().to_string();
      let named = jobs.late_ones();

      fill_marks(&RUNNERS.words.preparing_waited, &[("jobs", &named), ("seconds", &seconds)])
    }))
  }
}
