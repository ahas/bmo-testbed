//! The `runner-tools` verb (docs/boundary.md, 「`runner-tools`」): the release archives a repository names,
//! each kept under its hash, unpacked only where its hash is the named one and its programs linked into `~/.local/bin`, and the
//! Rust targets it names.

use std::collections::HashSet;
use std::fmt::Display;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use bmo_testbed_core::declaration::Tool;
use bmo_testbed_core::digest::{digest_of, file_sha256};
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;
use futures_util::future::join_all;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, RANGE};

use crate::data_root;
use crate::runner::{read_declaration, read_plan};
use crate::words::RunnerToolsArgs;

// Where the unpacked archives stand under the data root, each in a folder named by its hash.
const TOOLS_DIR: &str = "testbed/runner-tools";

// The folder beside them holding the archives as downloaded, each named by its hash, which a runner's cache
// carries to the next one.
const ARCHIVES_DIR: &str = "archives";

/// `runner-tools`: 0 once everything named stands, 1 where one did not, 2 where the plan or the declaration
/// does not read.
pub(crate) fn runner_tools(args: &RunnerToolsArgs) -> u8 {
  let said = &RUNNERS.words;

  let plan = match read_plan(&args.plan) {
    Ok(plan) => plan,
    Err(why) => {
      eprintln!("{}", fill_shown(&said.unread_plan, &[("path", &args.plan.display()), ("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };

  let test = match read_declaration(&args.declaration) {
    Ok(declaration) => declaration.test,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };

  let tools = wanted(&test.tool, &plan.programs);

  if args.key {
    println!("key={}", key_of(&tools));
    return 0;
  }

  match installed(&tools).and_then(|()| targets_added(&test.rust_targets)) {
    Ok(()) => 0,
    Err(why) => {
      eprintln!("{why}");
      1
    }
  }
}

// The repository's own tools, and each of the policy's that gives a program of the plan and none the
// repository's give.
fn wanted<'a>(own: &'a [Tool], programs: &[String]) -> Vec<&'a Tool> {
  let given = |name: &String| own.iter().any(|tool| tool.programs.contains_key(name));
  let called = RUNNERS.tool.iter().filter(|tool| {
    tool.programs.keys().any(|name| programs.contains(name)) && !tool.programs.keys().any(given)
  });

  own.iter().chain(called).collect()
}

// One key for one set of archives, whatever order they are named in; empty where there is none.
fn key_of(tools: &[&Tool]) -> String {
  let mut hashes: Vec<&str> = tools.iter().map(|tool| tool.sha256.as_str()).collect();

  hashes.sort_unstable();
  hashes.dedup();

  if hashes.is_empty() {
    return String::new();
  }

  let all = digest_of(hashes.join("\n").as_bytes()).map(|digest| digest.sha256);

  format!("tools-{}", all.unwrap_or_default())
}

fn installed(tools: &[&Tool]) -> Result<(), String> {
  if tools.is_empty() {
    return Ok(());
  }

  let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
  let bin = PathBuf::from(home.ok_or_else(|| RUNNERS.words.no_home.clone())?).join(".local/bin");
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .map_err(|why| why.to_string())?;
  let archives = data_root().join(TOOLS_DIR).join(ARCHIVES_DIR);
  let mut named = HashSet::new();
  let distinct = tools.iter().filter(|tool| named.insert(tool.sha256.as_str()));

  std::fs::create_dir_all(&archives).map_err(|why| why.to_string())?;

  // Every download is waited for, so a failure's line is the last one said.
  let failures: Vec<String> = runtime
    .block_on(join_all(distinct.map(|tool| fetched(tool, &archives))))
    .into_iter()
    .filter_map(Result::err)
    .collect();

  if !failures.is_empty() {
    return Err(failures.join("\n"));
  }

  for tool in tools {
    let failed = |words: &str, why: &str| fill_shown(words, &[("url", &tool.url), ("why", &why)]);
    let unpacked = data_root().join(TOOLS_DIR).join(&tool.sha256);

    unpack(&archives.join(&tool.sha256), &unpacked)
      .map_err(|why| failed(&RUNNERS.words.not_unpacked, &why))?;
    linked(tool, &unpacked, &bin)?;
  }

  pruned(&archives, &named);

  Ok(())
}

// The tool's archive standing under its hash: the one kept where it still has that hash, else downloaded.
async fn fetched(tool: &Tool, archives: &Path) -> Result<(), String> {
  let said = &RUNNERS.words;
  let kept = archives.join(&tool.sha256);

  if kept.is_file() {
    if file_sha256(&kept).as_ref() == Some(&tool.sha256) {
      eprintln!("{}", fill_shown(&said.tool_kept, &[("url", &tool.url)]));
      return Ok(());
    }

    std::fs::remove_file(&kept).map_err(|why| why.to_string())?;
  }

  let part = archives.join(format!("{}.part", tool.sha256));
  let begun = Instant::now();
  let mut tried = 1;

  let _ = std::fs::remove_file(&part);
  eprintln!("{}", fill_shown(&said.tool_fetching, &[("url", &tool.url)]));

  while let Err(stopped) = attempted(&tool.url, &part).await {
    if stopped.last || tried >= RUNNERS.send.tool_tries {
      return Err(fill_shown(&said.unfetched, &[("url", &tool.url), ("why", &stopped.why)]));
    }

    let seconds = format!("{:.1}", begun.elapsed().as_secs_f64());
    let bytes = length(&part);
    let marks: [(&str, &dyn Display); 5] = [
      ("url", &tool.url),
      ("try", &tried),
      ("seconds", &seconds),
      ("bytes", &bytes),
      ("why", &stopped.why),
    ];

    eprintln!("{}", fill_shown(&said.tool_again, &marks));
    tried += 1;
  }

  let found = file_sha256(&part).unwrap_or_default();

  if found != tool.sha256 {
    let marks = [("url", &tool.url), ("found", &found), ("named", &tool.sha256)];
    let _ = std::fs::remove_file(&part);

    return Err(fill_shown(&said.other_hash, &marks.map(|(mark, value)| (mark, value as _))));
  }

  let seconds = format!("{:.1}", begun.elapsed().as_secs_f64());
  let bytes = length(&part);
  let marks: [(&str, &dyn Display); 3] = [("url", &tool.url), ("seconds", &seconds), ("bytes", &bytes)];

  std::fs::rename(&part, &kept).map_err(|why| why.to_string())?;
  eprintln!("{}", fill_shown(&said.tool_fetched, &marks));

  Ok(())
}

fn length(file: &Path) -> u64 {
  std::fs::metadata(file).map_or(0, |held| held.len())
}

// Why one try stopped, `last` where another would be answered the same.
struct Stopped {
  why: String,
  last: bool,
}

impl Stopped {
  fn here(why: impl Display) -> Self {
    Self {
      why: why.to_string(),
      last: false,
    }
  }

  fn over_the_road(why: reqwest::Error) -> Self {
    if why.is_timeout() {
      let seconds = RUNNERS.send.tool_seconds;

      return Self::here(fill_shown(&RUNNERS.words.tool_overdue, &[("seconds", &seconds)]));
    }

    Self::here(why.without_url())
  }
}

// One try over a connection of its own, going on from what `to` already holds.
async fn attempted(url: &str, to: &Path) -> Result<(), Stopped> {
  let client = reqwest::Client::builder()
    .user_agent(&RUNNERS.github.agent)
    .timeout(Duration::from_secs(RUNNERS.send.tool_seconds))
    .build()
    .map_err(Stopped::here)?;
  let held = length(to);
  let mut request = client.get(url);

  if held > 0 {
    request = request.header(RANGE, format!("bytes={held}-"));
  }

  let answer = request.send().await.map_err(Stopped::over_the_road)?;
  let status = answer.status();
  let resumed = status == StatusCode::PARTIAL_CONTENT;
  let from = answer.headers().get(CONTENT_RANGE).and_then(|value| value.to_str().ok());

  // What is held cannot be gone on from, so the next try starts over.
  if (status == StatusCode::RANGE_NOT_SATISFIABLE && held > 0)
    || (resumed && !from.is_some_and(|from| from.starts_with(&format!("bytes {held}-"))))
  {
    std::fs::remove_file(to).map_err(Stopped::here)?;
    return Err(Stopped::here(status));
  }

  let mut answer = answer.error_for_status().map_err(|why| Stopped {
    why: why.without_url().to_string(),
    last: status.is_client_error()
      && ![StatusCode::REQUEST_TIMEOUT, StatusCode::TOO_MANY_REQUESTS].contains(&status),
  })?;
  let mut file = std::fs::OpenOptions::new()
    .create(true)
    .write(true)
    .append(resumed)
    .truncate(!resumed)
    .open(to)
    .map_err(Stopped::here)?;

  while let Some(part) = answer.chunk().await.map_err(Stopped::over_the_road)? {
    file.write_all(&part).map_err(Stopped::here)?;
  }

  Ok(())
}

// The archives no tool of this run names are removed, so what is kept does not grow; one that stays costs
// only its room.
fn pruned(archives: &Path, named: &HashSet<&str>) {
  let Ok(entries) = std::fs::read_dir(archives) else {
    return;
  };

  for entry in entries.flatten() {
    if !entry.file_name().to_str().is_some_and(|name| named.contains(name)) {
      let _ = std::fs::remove_file(entry.path());
    }
  }
}

fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
  std::fs::create_dir_all(into).map_err(|why| why.to_string())?;

  let done = Command::new("tar")
    .arg("-xf")
    .arg(archive)
    .arg("-C")
    .arg(into)
    .stdin(Stdio::null())
    .output()
    .map_err(|why| why.to_string())?;

  if done.status.success() {
    Ok(())
  } else {
    let said = String::from_utf8_lossy(&done.stderr);

    Err(said.lines().next().unwrap_or_default().to_owned())
  }
}

// Every path is looked for before any program is linked.
fn linked(tool: &Tool, unpacked: &Path, bin: &Path) -> Result<(), String> {
  if let Some(path) = tool.programs.values().find(|path| !unpacked.join(path).is_file()) {
    return Err(fill_shown(&RUNNERS.words.not_inside, &[("url", &tool.url), ("path", path)]));
  }

  for (name, path) in &tool.programs {
    std::fs::create_dir_all(bin)
      .and_then(|()| std::os::unix::fs::symlink(unpacked.join(path), bin.join(name)))
      .map_err(|why| fill_shown(&RUNNERS.words.unlinked, &[("program", name), ("why", &why)]))?;
  }

  Ok(())
}

fn targets_added(targets: &[String]) -> Result<(), String> {
  if targets.is_empty() {
    return Ok(());
  }

  let failed = |why: &str| fill_shown(&RUNNERS.words.no_targets, &[("why", &why)]);
  let done = Command::new("rustup")
    .args(["target", "add"])
    .args(targets)
    .stdin(Stdio::null())
    .status()
    .map_err(|why| failed(&why.to_string()))?;

  if done.success() { Ok(()) } else { Err(failed(&done.to_string())) }
}
