//! The `runner-tools` verb (docs/boundary.md, 「`runner-tools`」): the release archives a repository names,
//! each unpacked only where its hash is the named one and its programs linked into `~/.local/bin`, and the
//! Rust targets it names.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use bmo_testbed_core::declaration::Tool;
use bmo_testbed_core::digest::file_sha256;
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;

use crate::data_root;
use crate::runner::{read_declaration, read_plan};
use crate::words::RunnerToolsArgs;

// Where the unpacked archives stand under the data root, each in a folder named by its hash.
const TOOLS_DIR: &str = "testbed/runner-tools";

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

  match installed(&wanted(&test.tool, &plan.programs)).and_then(|()| targets_added(&test.rust_targets)) {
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
  let client = reqwest::Client::builder()
    .user_agent(&RUNNERS.github.agent)
    .timeout(Duration::from_secs(RUNNERS.send.tool_seconds))
    .build()
    .map_err(|why| why.to_string())?;

  for tool in tools {
    let failed = |words: &str, why: &str| fill_shown(words, &[("url", &tool.url), ("why", &why)]);
    let unfetched = |why: String| failed(&RUNNERS.words.unfetched, &why);
    let held = tempfile::tempdir().map_err(|why| unfetched(why.to_string()))?;
    let archive = held.path().join("archive");

    runtime.block_on(download(&client, &tool.url, &archive)).map_err(unfetched)?;

    let found = file_sha256(&archive).unwrap_or_default();

    if found != tool.sha256 {
      let marks = [("url", &tool.url), ("found", &found), ("named", &tool.sha256)];

      return Err(fill_shown(&RUNNERS.words.other_hash, &marks.map(|(mark, value)| (mark, value as _))));
    }

    let unpacked = data_root().join(TOOLS_DIR).join(&tool.sha256);

    unpack(&archive, &unpacked).map_err(|why| failed(&RUNNERS.words.not_unpacked, &why))?;
    linked(tool, &unpacked, &bin)?;
  }

  Ok(())
}

async fn download(client: &reqwest::Client, url: &str, to: &Path) -> Result<(), String> {
  let mut answer = client
    .get(url)
    .send()
    .await
    .and_then(reqwest::Response::error_for_status)
    .map_err(|why| why.without_url().to_string())?;
  let mut file = std::fs::File::create(to).map_err(|why| why.to_string())?;

  while let Some(part) = answer.chunk().await.map_err(|why| why.without_url().to_string())? {
    file.write_all(&part).map_err(|why| why.to_string())?;
  }

  Ok(())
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
