//! The removed-names check (docs/checks.md, 「The removed-names check」): a changed repository whose root
//! `package.json` declares a command for its consumers has it run where the change touches the declared
//! paths, handed every other repository this machine knows, so a name the change removed that one still uses
//! fails the check before the merge.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use bmo_testbed_core::declaration::{Repository, glob_matches};
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::memory::gigabytes;
use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::suite::SUITE;
use bmo_testbed_core::step_fence::{StepFence, Stepped, start_in};
use bmo_testbed_suite::consumers::{Changed, GIT_PLACE_VARIABLES};
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use bmo_testbed_suite::workspace::git_lines;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::check::made_ready;
use crate::consumers::{ConsumerAsk, ConsumersChecked, fetch_registered};

const PACKAGE: &str = "package.json";

/// What a repository declares under `bmo.consumers` of its `package.json`: the command, and the paths whose
/// change it is run for.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declared {
  command: Vec<String>,
  paths: Vec<String>,
}

// A changed repository whose change its own command is to judge, since the commit it left its main at.
struct Judged<'a> {
  changed: &'a Changed,
  command: Vec<String>,
  since: String,
}

#[derive(Serialize)]
struct Asked<'a> {
  since: &'a str,
  consumers: &'a [Consuming],
}

#[derive(Serialize)]
struct Consuming {
  name: String,
  checkout: String,
  commit: String,
}

/// Every changed repository's consumers command run where its change touches the declared paths.
pub fn check_removed_names(ask: &ConsumerAsk<'_>) -> ConsumersChecked {
  let mut checked = ConsumersChecked::default();

  for changed in ask.changed {
    if let Err(why) = judge(ask, changed, &mut checked) {
      checked.code = 1;
      checked.lines.push(fill_marks(&DEPENDENTS.consumers.unchecked, &[("why", &why)]));
    }
  }

  checked
}

fn judge(ask: &ConsumerAsk<'_>, changed: &Changed, checked: &mut ConsumersChecked) -> Result<(), String> {
  let named = |why: String| format!("{}: {why}", changed.name);
  let Some(judged) = judged(changed).map_err(named)? else { return Ok(()) };
  let consumers = consuming(ask, judged.changed, checked)?;
  let repository = Repository::read(&changed.checkout).map_err(|refusal| named(refusal.to_string()))?;

  match made_ready(&repository, ask.say) {
    Ok(made) => made.iter().for_each(|line| (ask.say)(line)),
    Err(lines) => return Err(named(lines.join("\n"))),
  }

  let input = serde_json::to_string(&Asked {
    since: &judged.since,
    consumers: &consumers,
  })
  .map_err(|why| named(why.to_string()))?;

  run(&judged, &input, checked).map_err(named)
}

// The repository's declaration as its head holds it, where the change since it left main touches its paths.
fn judged(changed: &Changed) -> Result<Option<Judged<'_>>, String> {
  let checkout = &changed.checkout;

  if git_lines(checkout, &["ls-tree", "--name-only", &changed.head, "--", PACKAGE])?.is_empty() {
    return Ok(None);
  }

  let text = git_lines(checkout, &["show", &format!("{}:{PACKAGE}", changed.head)])?.join("\n");
  let package: Value = serde_json::from_str(&text).map_err(|why| format!("{PACKAGE}: {why}"))?;
  let Some(declared) = package.pointer("/bmo/consumers") else { return Ok(None) };
  let declared = Declared::deserialize(declared).map_err(|why| format!("{PACKAGE}: {why}"))?;
  let repository = Repository::read(checkout).map_err(|refusal| refusal.to_string())?;
  let main = MainBranch::new(checkout, &repository.declaration.check.main).head()?;
  // A since on the branch would hide what the branch removed before it.
  let since = git_lines(checkout, &["merge-base", &changed.base, &main])?
    .into_iter()
    .next()
    .ok_or_else(|| "no merge base with main".to_owned())?;
  // Without renames, so a file moved out of a declared path still counts as touching it.
  let touched = git_lines(
    checkout,
    &[
      "-c",
      "core.quotePath=false",
      "diff",
      "--name-only",
      "--no-renames",
      &since,
      &changed.head,
    ],
  )?;
  let touches = touched.iter().any(|path| declared.paths.iter().any(|glob| glob_matches(glob, path)));

  Ok(touches.then_some(Judged {
    changed,
    command: declared.command,
    since,
  }))
}

// Every other repository: those of the set at the change's head, then the registered ones at their main's.
fn consuming(
  ask: &ConsumerAsk<'_>,
  judged: &Changed,
  checked: &mut ConsumersChecked,
) -> Result<Vec<Consuming>, String> {
  let registry = registry_path(ask.data_root, ask.env)?;

  fetch_registered(ask, &registry)?;

  let mut known = BTreeSet::from([judged.name.clone()]);
  let mut consumers: Vec<Consuming> = ask
    .changed
    .iter()
    .filter(|one| known.insert(one.name.clone()))
    .map(|one| consumer(one.name.clone(), &one.checkout, one.head.clone()))
    .collect();

  for checkout in read_registry(&registry, ask.env).map_err(|fault| fault.to_string())? {
    // A registered folder with no declaration that reads is passed over, as the selection passes it.
    let Ok(repository) = Repository::read(&checkout) else { continue };

    if known.contains(&repository.name()) {
      continue;
    }

    match MainBranch::new(&repository.root, &repository.declaration.check.main).head() {
      Ok(commit) => {
        known.insert(repository.name());
        consumers.push(consumer(repository.name(), &repository.root, commit));
      }
      Err(why) => checked.lines.push(fill_marks(
        &DEPENDENTS.consumers.unread,
        &[("path", &repository.root.display().to_string()), ("why", &why)],
      )),
    }
  }

  Ok(consumers)
}

fn consumer(name: String, checkout: &Path, commit: String) -> Consuming {
  Consuming {
    name,
    checkout: checkout.display().to_string(),
    commit,
  }
}

// The command run in the changed checkout: 0 no use, 1 a line a use, anything else that it could not tell.
fn run(judged: &Judged<'_>, input: &str, checked: &mut ConsumersChecked) -> Result<(), String> {
  let words = &DEPENDENTS.consumers;
  let (program, args) = judged.command.split_first().ok_or_else(|| words.no_command.clone())?;
  let mut command = Command::new(program);

  for variable in GIT_PLACE_VARIABLES {
    command.env_remove(variable);
  }

  command
    .args(args)
    .current_dir(&judged.changed.checkout)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

  let name = judged.changed.name.as_str();
  let fence = StepFence::open_for(name);
  let step = Stepped {
    name,
    fence: fence.as_ref(),
  };
  let mut running = start_in(&mut command, Some(step)).map_err(|why| format!("{program}: {why}"))?;

  // A command that ends without reading its input is judged by its code, so a broken pipe says nothing.
  if let Some(mut stdin) = running.stdin.take() {
    let _ = stdin.write_all(input.as_bytes());
  }

  let done = running.wait_with_output().map_err(|why| why.to_string())?;
  let out = String::from_utf8_lossy(&done.stdout);
  let uses: Vec<&str> = out.lines().filter(|line| !line.trim().is_empty()).collect();

  let ended = || done.status.code().map_or_else(|| words.signal.clone(), |code| code.to_string());

  // A command something of which was killed for memory judged nothing, however it ended.
  if let Some(reached) = fence.as_ref().and_then(StepFence::reached) {
    return Err(fill_marks(
      &words.command_over_ceiling,
      &[
        ("code", &ended()),
        ("ceiling", &gigabytes(reached.ceiling_bytes)),
        ("fence", &reached.cgroup),
      ],
    ));
  }

  match done.status.code() {
    Some(0) => Ok(()),
    // A runtime that fails on its own also ends 1, with no use written.
    Some(1) if !uses.is_empty() => {
      checked.code = 1;
      checked.lines.extend(uses.iter().map(|line| fill_marks(&words.used, &[("line", line)])));
      Ok(())
    }
    _ => {
      let err = String::from_utf8_lossy(&done.stderr);
      let said: Vec<&str> = err.lines().filter(|line| !line.trim().is_empty()).collect();
      let said = said[said.len().saturating_sub(SUITE.numbers.check_shown_lines)..].join("\n");
      Err(fill_marks(&words.command_ended, &[("code", &ended()), ("said", &said)]))
    }
  }
}
