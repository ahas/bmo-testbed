//! The deploy history (docs/deploy.md, 「The deploy history: `deploy_history`」; docs/boundary.md, `deploy`): the
//! machine's deployments as the testbed's record keeps them, newest first, one a line: when each started, its
//! repository, its commit, how it stands, who asked a rollback and why, and the sentence beside its outcome. The
//! record is the system's, so nothing here writes it.

use bmo_testbed_client::{Deployment, DeploymentState, PageQuery};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_record::Record;
use chrono::{DateTime, Local};

/// The most lines one read answers, and how many it answers where none is asked.
pub const MOST: usize = 200;
pub const SOME: usize = 20;

// How many deployments one page of the record is read in.
const PAGE: i64 = 100;

// A repository's name without the set's prefix.
fn bare(name: &str) -> &str {
  name.trim().trim_start_matches("bmo-")
}

/// The lines of the deployments of the repository named, or of every repository, newest first, as many as
/// `limit` asks within the bounds; why the record could not be read.
pub fn history_lines(
  record: &Record,
  repository: Option<&str>,
  limit: Option<usize>,
) -> Result<Vec<String>, String> {
  let wanted = limit.unwrap_or(SOME).clamp(1, MOST);
  let named = repository.map(bare);
  let mut lines = Vec::new();
  let mut after = None;

  // The record pages newest first; a repository named is picked out of the pages until enough stand.
  while lines.len() < wanted {
    let page = record.deployments(&PageQuery {
      after,
      limit: Some(PAGE),
    })?;
    let Some(last) = page.items.last().map(|deployment| deployment.id) else { break };

    lines.extend(
      page
        .items
        .iter()
        .filter(|deployment| named.is_none_or(|name| repository_of(deployment) == name))
        .map(line_of),
    );

    if !page.more {
      break;
    }

    after = Some(last);
  }

  lines.truncate(wanted);
  Ok(lines)
}

/// The line said where no deployment stands, of the repository named where one is.
pub fn none_line(repository: Option<&str>) -> String {
  let said = &VERBS.history;
  let of = repository
    .map(|name| fill_marks(&said.of, &[("repository", bare(name))]))
    .unwrap_or_default();

  fill_marks(&said.none, &[("of", &of)])
}

// A deployment's repository as the record names it, without the set's prefix.
fn repository_of(deployment: &Deployment) -> &str {
  bare(deployment.repository_name.as_deref().unwrap_or("?"))
}

/// One deployment as a line: when it started, its repository, its commit, how it ended, and why.
pub fn line_of(deployment: &Deployment) -> String {
  let started = DateTime::from_timestamp_millis(deployment.started_at)
    .map(|at| at.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
    .unwrap_or_default();
  let commit: String = deployment.commit.as_deref().unwrap_or("?").chars().take(9).collect();
  let said = &VERBS.history;
  let state = match deployment.state {
    DeploymentState::Running => &said.running,
    DeploymentState::Live if deployment.contained_in.is_some() => &said.nothing_laid,
    DeploymentState::Live => &said.live,
    DeploymentState::RolledBack => &said.rolled_back,
    DeploymentState::Failed => &said.failed,
    DeploymentState::Stopped => &said.stopped,
    DeploymentState::Gone => &said.gone,
    DeploymentState::Killed => &said.killed,
    DeploymentState::Lost => &said.lost,
  };
  let rollback = deployment
    .rollback
    .as_ref()
    .map(|asked| fill_marks(&said.rollback, &[("by", &asked.by), ("why", &asked.why)]))
    .unwrap_or_default();
  let reason = deployment
    .reason
    .as_deref()
    .filter(|reason| !reason.is_empty())
    .map(|reason| format!(" · {reason}"))
    .unwrap_or_default();

  format!("{started} {} {commit} {state}{rollback}{reason}", repository_of(deployment))
}
