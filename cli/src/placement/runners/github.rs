//! GitHub as the runners' sender asks it, over its REST API: whether a repository is public, the run a push
//! started, its jobs, their logs and artifacts, and a cancellation. The token is held in memory alone.

use std::collections::HashMap;
use std::fmt;
use std::io::{Cursor, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::runners::RUNNERS;
use futures_util::StreamExt as _;
use reqwest::header::{ACCEPT, ETAG, IF_NONE_MATCH, USER_AGENT};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::runner::{JobResult, OUTPUT_NAME, RESULT_NAME};
use crate::runner_holds::HOLDS_NAME;

/// A repository on github.com.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slug(String);

impl Slug {
  /// The repository a remote names; none where it is not one of github.com's. Nothing else of the remote is
  /// kept, so no credential in it goes on.
  pub fn of(remote: &str) -> Option<Self> {
    let scp = remote.strip_prefix("git@").and_then(|rest| rest.strip_prefix("github.com:"));
    let path = match scp {
      Some(path) => path.to_owned(),
      None => {
        let url = url::Url::parse(remote).ok()?;

        if url.host_str() != Some("github.com") || !["https", "ssh"].contains(&url.scheme()) {
          return None;
        }

        url.path().trim_start_matches('/').to_owned()
      }
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let plain = |part: &str| {
      !part.is_empty()
        && part != ".."
        && part.chars().all(|one| one.is_ascii_alphanumeric() || "-_.".contains(one))
    };

    (plain(owner) && plain(name)).then(|| Self(path.to_owned()))
  }

  /// Where anyone fetches it.
  pub fn url(&self) -> String {
    format!("https://github.com/{}.git", self.0)
  }
}

impl fmt::Display for Slug {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str(&self.0)
  }
}

/// Why GitHub gave nothing to go on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
  /// No token to ask with.
  NoToken(String),
  /// A repository not confirmed public on GitHub.
  NotPublic(String),
  /// An answer other than success, a rate limit among them.
  Refused(u16),
  Unreached(String),
  /// An answer or an artifact that came only in part, or does not read.
  Unwhole(String),
}

impl fmt::Display for Fault {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    let words = &RUNNERS.words;
    let said = match self {
      Self::NoToken(why) => fill_marks(&words.no_token, &[("why", why)]),
      Self::NotPublic(repository) => fill_marks(&words.not_public, &[("repository", repository)]),
      Self::Refused(status) => fill_marks(&words.refused, &[("status", &status.to_string())]),
      Self::Unreached(why) => fill_marks(&words.unreached, &[("why", why)]),
      Self::Unwhole(why) => fill_marks(&words.unwhole, &[("why", why)]),
    };

    out.write_str(&said)
  }
}

/// A workflow run.
#[derive(Clone, Debug, Deserialize)]
pub struct Run {
  pub id: u64,
  pub status: String,
  pub conclusion: Option<String>,
  pub html_url: String,
  head_sha: String,
  head_branch: Option<String>,
  head_repository: Option<Repository>,
  event: String,
  path: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Repository {
  full_name: String,
  private: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Job {
  pub id: u64,
  pub name: String,
  pub status: String,
  pub conclusion: Option<String>,
  #[serde(default)]
  pub steps: Vec<Step>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Step {
  pub name: String,
  pub status: String,
  #[serde(default)]
  pub conclusion: Option<String>,
}

#[derive(Deserialize)]
struct Release {
  assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
  name: String,
}

#[derive(Deserialize)]
struct Runs {
  workflow_runs: Vec<Run>,
}

#[derive(Deserialize)]
struct Jobs {
  total_count: usize,
  jobs: Vec<Job>,
}

#[derive(Deserialize)]
struct Artifacts {
  total_count: usize,
  artifacts: Vec<Artifact>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Artifact {
  pub id: u64,
  pub name: String,
}

#[derive(Deserialize)]
struct Caches {
  actions_caches: Vec<DependencyCache>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DependencyCache {
  pub id: u64,
  #[serde(rename = "ref")]
  pub branch: String,
  pub key: String,
  pub size_in_bytes: u64,
}

// The most entries GitHub lists on one page.
const PAGE: usize = 100;

// The last answer to a path and its tag, answered again while GitHub says it stands.
type Seen = HashMap<String, (String, Vec<u8>)>;

/// The API asked at one address with one token.
pub struct Github {
  api: String,
  token: String,
  client: reqwest::Client,
  seen: Mutex<Seen>,
}

impl Github {
  pub fn new(api: &str, token: String) -> Self {
    let timeout = Duration::from_secs(RUNNERS.github.request_seconds);
    let client = reqwest::Client::builder().timeout(timeout).build().unwrap_or_default();

    Self {
      api: api.trim_end_matches('/').to_owned(),
      token,
      client,
      seen: Mutex::default(),
    }
  }

  /// The token of the file named, else the one `gh` is signed in with.
  pub fn token(file: Option<&Path>) -> Result<String, Fault> {
    let token = match file {
      Some(file) => std::fs::read_to_string(file).map_err(|why| Fault::NoToken(why.to_string()))?,
      None => {
        let done = Command::new("gh")
          .args(["auth", "token"])
          .stdin(Stdio::null())
          .output()
          .map_err(|why| Fault::NoToken(why.to_string()))?;

        if !done.status.success() {
          return Err(Fault::NoToken(String::from_utf8_lossy(&done.stderr).trim().to_owned()));
        }

        String::from_utf8_lossy(&done.stdout).into_owned()
      }
    };
    let token = token.trim();

    if token.is_empty() {
      Err(Fault::NoToken(RUNNERS.words.empty_token.clone()))
    } else {
      Ok(token.to_owned())
    }
  }

  async fn sent(&self, method: Method, path: &str, tag: Option<&str>) -> Result<reqwest::Response, Fault> {
    let mut request = self
      .client
      .request(method, format!("{}{path}", self.api))
      .bearer_auth(&self.token)
      .header(USER_AGENT, &RUNNERS.github.agent)
      .header(ACCEPT, "application/vnd.github+json");

    if let Some(tag) = tag {
      request = request.header(IF_NONE_MATCH, tag);
    }

    request.send().await.map_err(|why| Fault::Unreached(why.without_url().to_string()))
  }

  async fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T, Fault> {
    let kept = self.seen.lock().unwrap_or_else(PoisonError::into_inner).get(path).cloned();
    let response = self.sent(Method::GET, path, kept.as_ref().map(|(tag, _)| tag.as_str())).await?;
    let body = match kept {
      Some((_, body)) if response.status() == StatusCode::NOT_MODIFIED => body,
      _ => {
        let tag = response.headers().get(ETAG).and_then(|tag| tag.to_str().ok()).map(str::to_owned);
        let body = whole(succeeded(response)?).await?;

        if let Some(tag) = tag {
          let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);

          seen.insert(path.to_owned(), (tag, body.clone()));
        }

        body
      }
    };

    serde_json::from_slice(&body).map_err(|why| Fault::Unwhole(why.to_string()))
  }

  /// Every remote's repository, each confirmed public on GitHub; the first that is not otherwise.
  pub async fn all_public(&self, remotes: &[&str]) -> Result<Vec<Slug>, Fault> {
    let mut slugs = Vec::with_capacity(remotes.len());

    for remote in remotes {
      // A remote that is no repository of GitHub's is not named: it may hold a path or a credential.
      let slug = Slug::of(remote).ok_or_else(|| Fault::NotPublic(RUNNERS.words.elsewhere.clone()))?;
      let found: Result<Repository, Fault> = self.read(&format!("/repos/{slug}")).await;
      let public = match found {
        Ok(found) => found.private == Some(false) && found.full_name.eq_ignore_ascii_case(&slug.0),
        Err(Fault::Refused(404)) => false,
        Err(why) => return Err(why),
      };

      if !public {
        return Err(Fault::NotPublic(slug.0));
      }

      slugs.push(slug);
    }

    Ok(slugs)
  }

  /// The run the push of `commit` onto `branch` started of the workflow at `workflow`; none while GitHub
  /// lists none yet.
  pub async fn run_of(
    &self,
    slug: &Slug,
    commit: &str,
    branch: &str,
    workflow: &str,
  ) -> Result<Option<Run>, Fault> {
    let runs: Runs = self.read(&format!("/repos/{slug}/actions/runs?head_sha={commit}&event=push")).await?;

    Ok(runs.workflow_runs.into_iter().find(|run| {
      run.head_sha == commit
        && run.event == "push"
        && run.head_branch.as_deref() == Some(branch)
        && run.path.split('@').next() == Some(workflow)
        && run
          .head_repository
          .as_ref()
          .is_some_and(|from| from.full_name.eq_ignore_ascii_case(&slug.0))
    }))
  }

  /// A run by its number, as it stands now.
  pub async fn run(&self, slug: &Slug, run: u64) -> Result<Run, Fault> {
    self.read(&format!("/repos/{slug}/actions/runs/{run}")).await
  }

  pub async fn jobs(&self, slug: &Slug, run: u64) -> Result<Vec<Job>, Fault> {
    let listed: Jobs = self.read(&format!("/repos/{slug}/actions/runs/{run}/jobs?per_page=100")).await?;

    every(listed.jobs, listed.total_count)
  }

  /// What a job's log says, which GitHub answers from another address.
  pub async fn job_log(&self, slug: &Slug, job: u64) -> Result<String, Fault> {
    let path = format!("/repos/{slug}/actions/jobs/{job}/logs");
    let log = whole(succeeded(self.sent(Method::GET, &path, None).await?)?).await?;

    Ok(String::from_utf8_lossy(&log).into_owned())
  }

  pub async fn artifacts(&self, slug: &Slug, run: u64) -> Result<Vec<Artifact>, Fault> {
    let listed: Artifacts =
      self.read(&format!("/repos/{slug}/actions/runs/{run}/artifacts?per_page=100")).await?;

    every(listed.artifacts, listed.total_count)
  }

  /// What a job came to, what it said and the list it brought where it brought one, out of its artifact.
  pub async fn result(
    &self,
    slug: &Slug,
    artifact: u64,
  ) -> Result<(JobResult, String, Option<Vec<u8>>), Fault> {
    let path = format!("/repos/{slug}/actions/artifacts/{artifact}/zip");
    let archive = whole(succeeded(self.sent(Method::GET, &path, None).await?)?).await?;
    let mut archive =
      zip::ZipArchive::new(Cursor::new(archive)).map_err(|why| Fault::Unwhole(why.to_string()))?;
    // Read into memory by name, so no path of the archive's is ever written to.
    let mut entry = |name: &str| {
      let file = archive.by_name(name).map_err(|why| Fault::Unwhole(format!("{name}: {why}")))?;
      let mut bytes = Vec::new();
      let most = RUNNERS.github.most_artifact_bytes;

      file
        .take(most + 1)
        .read_to_end(&mut bytes)
        .map_err(|why| Fault::Unwhole(format!("{name}: {why}")))?;

      if bytes.len() as u64 > most {
        return Err(Fault::Unwhole(fill_marks(&RUNNERS.words.too_large, &[("what", name)])));
      }

      Ok(bytes)
    };
    let result = serde_json::from_slice(&entry(RESULT_NAME)?)
      .map_err(|why| Fault::Unwhole(format!("{RESULT_NAME}: {why}")))?;
    let output = String::from_utf8_lossy(&entry(OUTPUT_NAME)?).into_owned();
    // The list is an extra: a run stands whether or not it came.
    let list = entry(HOLDS_NAME).ok();

    Ok((result, output, list))
  }

  pub async fn remove_artifact(&self, slug: &Slug, artifact: u64) -> Result<(), Fault> {
    let path = format!("/repos/{slug}/actions/artifacts/{artifact}");

    succeeded(self.sent(Method::DELETE, &path, None).await?).map(|_| ())
  }

  /// The caches of `branch` whose key starts with `prefix`, the most recently used first.
  pub async fn caches(
    &self,
    slug: &Slug,
    branch: &str,
    prefix: &str,
  ) -> Result<Vec<DependencyCache>, Fault> {
    let mut found = Vec::new();

    for page in 1.. {
      let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("ref", &format!("refs/heads/{branch}"))
        .append_pair("key", prefix)
        .append_pair("sort", "last_accessed_at")
        .append_pair("direction", "desc")
        .append_pair("per_page", &PAGE.to_string())
        .append_pair("page", &page.to_string())
        .finish();
      let path = format!("/repos/{slug}/actions/caches?{query}");
      let listed: Caches = self.read(&path).await?;
      let more = listed.actions_caches.len() == PAGE;

      found.extend(listed.actions_caches);

      if !more {
        break;
      }
    }

    Ok(found)
  }

  pub async fn remove_cache(&self, slug: &Slug, cache: u64) -> Result<(), Fault> {
    let path = format!("/repos/{slug}/actions/caches/{cache}");

    succeeded(self.sent(Method::DELETE, &path, None).await?).map(|_| ())
  }

  /// Whether the release tagged `tag` stands with a file named `asset`.
  pub async fn release_asset(&self, slug: &Slug, tag: &str, asset: &str) -> Result<bool, Fault> {
    let found: Result<Release, Fault> = self.read(&format!("/repos/{slug}/releases/tags/{tag}")).await;

    match found {
      Ok(release) => Ok(release.assets.iter().any(|one| one.name == asset)),
      Err(Fault::Refused(404)) => Ok(false),
      Err(why) => Err(why),
    }
  }

  /// Asks a run to stop; one that has ended already needs no stopping.
  pub async fn cancel(&self, slug: &Slug, run: u64) -> Result<(), Fault> {
    let path = format!("/repos/{slug}/actions/runs/{run}/cancel");
    let response = self.sent(Method::POST, &path, None).await?;

    if response.status() == StatusCode::CONFLICT {
      return Ok(());
    }

    succeeded(response).map(|_| ())
  }
}

fn succeeded(response: reqwest::Response) -> Result<reqwest::Response, Fault> {
  if response.status().is_success() {
    Ok(response)
  } else {
    Err(Fault::Refused(response.status().as_u16()))
  }
}

// The whole body, up to the most any answer is read to.
async fn whole(response: reqwest::Response) -> Result<Vec<u8>, Fault> {
  let mut body = Vec::new();
  let mut parts = response.bytes_stream();

  while let Some(part) = parts.next().await {
    body.extend_from_slice(&part.map_err(|why| Fault::Unwhole(why.without_url().to_string()))?);

    if body.len() as u64 > RUNNERS.github.most_artifact_bytes {
      return Err(Fault::Unwhole(fill_marks(&RUNNERS.words.too_large, &[("what", "answer")])));
    }
  }

  Ok(body)
}

// A list read on one page: a longer one is not whole.
fn every<T>(listed: Vec<T>, total: usize) -> Result<Vec<T>, Fault> {
  if listed.len() < total {
    let why = fill_marks(&RUNNERS.words.partial, &[("total", &total.to_string())]);

    return Err(Fault::Unwhole(why));
  }

  Ok(listed)
}
