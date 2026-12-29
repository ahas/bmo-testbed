//! The consumers' trees held on the placed machine (docs/boundary.md, 「`dependents`」): one clone of each
//! repository under the settings' `consumer_bench` at its path here, handed the commits it lacks and never
//! checked out, and a folder of each ask holding its plan and what the build there reads beside the clones.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bmo_testbed_core::declaration::{QuickCheck, Repository};
use bmo_testbed_core::digest::digest_of;
use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_core::queue::{HeldLock, LockWait, now_ms, take_lock};
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::expansion::mirrored;
use bmo_testbed_deploy::run::run_quiet;
use bmo_testbed_suite::consumers::Source;
use bmo_testbed_suite::quick::shared_versions::shared_text;
use bmo_testbed_suite::toolchain::{TOOLCHAIN_FILES, toolchains};
use serde_json::{Map, Value};

use super::bench::{
  far_path, laid_over, pushed, quoted, reachable_remote, reaching, said, shell_line, succeeded,
};
use super::{MachinePlacement, ReadyBench};
use crate::consumers::hold_commit;

// The folder of the consumer bench holding the asks' own folders.
const ASKS_DIR: &str = "asks";
// The plan's file in an ask's folder.
const PLAN_FILE: &str = "plan.json";
// The language whose toolchain the two machines must agree on: the consumers are compiled and nothing else.
const COMPILED_BY: &str = "cargo";

/// What the consumers' trees of one check are sent from.
pub struct ConsumerTrees<'a> {
  pub sources: &'a [Source],
  /// The names of the sources that are built, whose declarations say what else the build reads.
  pub consumers: &'a [String],
  /// The plan the build there is made from, as its file holds it.
  pub plan: &'a [u8],
  pub env: &'a Env,
  /// Whether the check is no longer wanted there, asked before each step that takes long.
  pub given_up: &'a (dyn Fn() -> bool + Sync),
}

// What an ask's folder holds beside the plan.
#[derive(Default)]
struct Beside {
  // Each file by its path in the folder.
  files: BTreeMap<String, String>,
  // The folders of shared versions, which the run there knows as checkouts.
  shared: Vec<String>,
  // Each folder of the ask a toolchain file stands in, with the checkout here holding the same.
  toolchains: Vec<(String, PathBuf)>,
}

impl Beside {
  fn of(trees: &ConsumerTrees<'_>) -> Result<Self, String> {
    let mut beside = Self::default();

    for source in trees.sources.iter().filter(|source| trees.consumers.contains(&source.name)) {
      beside.toolchain_of(source);
      beside.shared_of(source, trees.env)?;
    }

    Ok(beside)
  }

  fn toolchain_of(&mut self, source: &Source) {
    let folder = format!("toolchains/{}", source.name);
    let mut pinned = false;

    for file in TOOLCHAIN_FILES {
      let line = ["git", "show", &format!("{}:{file}", source.commit)].map(str::to_owned);
      let shown = run_quiet(&line, Some(&source.checkout));

      if shown.ok {
        self.files.insert(format!("{folder}/{file}"), shown.out);
        pinned = true;
      }
    }

    if pinned {
      self.toolchains.push((folder, source.checkout.clone()));
    }
  }

  fn shared_of(&mut self, source: &Source, env: &Env) -> Result<(), String> {
    let check = Repository::at_commit(&source.checkout, &source.commit)
      .map_err(|refused| refused.0)?
      .declaration
      .check;
    let Some(declared) =
      check.shared_versions.filter(|_| check.quick.contains(&QuickCheck::SharedVersions))
    else {
      return Ok(());
    };
    let folder = format!("shared/{}", declared.repository);

    if self.shared.contains(&folder) {
      return Ok(());
    }

    let (checkout, text) = shared_text(&declared.repository, env)?;

    self.files.insert(format!("{folder}/{}", QUICK_CHECKS.shared_versions.file), text);

    // The declaration names the repository; a folder without one is named after it all the same.
    if let Ok(declaration) = std::fs::read_to_string(checkout.root.join(&DECLARATION.file)) {
      self.files.insert(format!("{folder}/{}", DECLARATION.file), declaration);
    }

    self.shared.push(folder);
    Ok(())
  }
}

impl MachinePlacement {
  /// The consumers' trees brought to the machine and the plan laid beside them: the bench there and the words
  /// that build the plan in it; none where the check was given up on the way, and the line saying why where the
  /// trees could not be sent or the two machines compile with different toolchains.
  pub fn send_trees(&self, trees: &ConsumerTrees<'_>) -> Result<Option<(ReadyBench, Vec<String>)>, String> {
    let Some(_held) = self.trees_lock(trees.given_up)? else {
      return Ok(None);
    };
    let beside = Beside::of(trees)?;
    let root = self.settings.consumer_bench.trim_end_matches('/');
    let mut content = trees.plan.to_vec();

    for (file, text) in &beside.files {
      content.extend([file.as_bytes(), b"\0", text.as_bytes(), b"\0"].concat());
    }

    let digest = digest_of(content.as_slice()).map_err(|why| why.to_string())?.sha256;
    let ask = format!("{ASKS_DIR}/{digest}");
    let folder = format!("{root}/{ask}");

    self.make_ask_folder(root, &folder, &beside)?;

    for (file, text) in &beside.files {
      self.lay_in(&folder, file, text.as_bytes())?;
    }

    self.same_toolchains(&folder, &beside)?;

    if (trees.given_up)() || !self.send_commits(root, trees)? {
      return Ok(None);
    }

    self.lay_in(&folder, PLAN_FILE, trees.plan)?;

    let bench = ReadyBench {
      hold: None,
      path: root.to_owned(),
      checkouts: beside.shared.iter().map(|shared| format!("{folder}/{shared}")).collect(),
      heads: Vec::new(),
      within: String::new(),
      from: Vec::new(),
      stood: Vec::new(),
      close: false,
    };
    let words = vec![
      self.settings.testbed.clone(),
      "dependents".to_owned(),
      "--build".to_owned(),
      format!("{ask}/{PLAN_FILE}"),
    ];

    Ok(Some((bench, words)))
  }

  // One sending to the machine at a time, so two never make one clone at once; none where given up.
  fn trees_lock(&self, given_up: &dyn Fn() -> bool) -> Result<Option<HeldLock>, String> {
    let locks = self.data_root.join("locks");
    let poll = Stop::look_every();
    let mut wait_on = |_: Option<&str>| (!given_up()).then(|| now_ms() + poll.as_millis() as i64);

    std::fs::create_dir_all(&locks).map_err(|why| format!("{}: {why}", locks.display()))?;

    Ok(take_lock(
      &locks.join(format!("consumer-trees-{}.lock", self.settings.label())),
      0.0,
      LockWait {
        holder: std::process::id().to_string(),
        wait_on: Some(&mut wait_on),
        poll: Some(poll),
        ..LockWait::default()
      },
    ))
  }

  fn there(&self, line: &str) -> Result<String, String> {
    let done = self.ran_there(line);

    if !succeeded(&done) {
      return Err(fill_marks(&LANES.placed.failed, &[("said", &said(&done))]));
    }

    Ok(done.map(|done| String::from_utf8_lossy(&done.stdout).into_owned()).unwrap_or_default())
  }

  // The asks past their days taken away, then this one's folders made.
  fn make_ask_folder(&self, root: &str, folder: &str, beside: &Beside) -> Result<(), String> {
    let asks = far_path(&format!("{root}/{ASKS_DIR}"));
    let minutes = LANES.numbers.consumer_ask_days * 24 * 60;
    let folders = std::iter::once(folder.to_owned())
      .chain(
        beside
          .files
          .keys()
          .filter_map(|file| file.rsplit_once('/').map(|(within, _)| format!("{folder}/{within}"))),
      )
      .map(|made| far_path(&made))
      .collect::<Vec<_>>()
      .join(" ");

    self
      .there(&format!(
        "mkdir -p {asks} && find {asks} -mindepth 1 -maxdepth 1 -mmin +{minutes} -exec rm -rf {{}} + && \
         mkdir -p {folders}"
      ))
      .map(drop)
  }

  fn lay_in(&self, folder: &str, file: &str, bytes: &[u8]) -> Result<(), String> {
    let file = format!("{folder}/{file}");
    let destination = self.settings.destination();
    let laid = laid_over((&self.pauses, &self.let_go), &self.settings.ssh, destination, &file, bytes, None);

    if !succeeded(&laid) {
      return Err(fill_marks(&LANES.placed.file_unlaid, &[("file", &file), ("said", &said(&laid))]));
    }

    Ok(())
  }

  // The compiler asked on both machines, in a folder pinning none and in each that pins one: a pass there is
  // kept here only where the two answer alike.
  fn same_toolchains(&self, folder: &str, beside: &Beside) -> Result<(), String> {
    let neutral = (".".to_owned(), self.data_root.join("locks"));
    let asked: Vec<&(String, PathBuf)> = std::iter::once(&neutral).chain(&beside.toolchains).collect();
    let line = asked
      .iter()
      .map(|(within, _)| {
        let dir = far_path(&format!("{folder}/{within}"));

        format!("(cd {dir} && {} toolchain --json)", far_path(&self.settings.testbed))
      })
      .collect::<Vec<_>>()
      .join(" && ");
    let answered = self.there(&line)?;
    let mut answers = serde_json::Deserializer::from_str(&answered).into_iter::<Map<String, Value>>();

    for (_, here) in asked {
      let there = answers
        .next()
        .and_then(Result::ok)
        .and_then(|answer| answer.get(COMPILED_BY).and_then(Value::as_str).map(str::to_owned));
      let here = toolchains(here)
        .into_iter()
        .find(|one| one.language == COMPILED_BY)
        .and_then(|one| one.said);

      if here.is_none() || here != there {
        let marks = [("machine", self.settings.label())];

        return Err(fill_marks(&LANES.placed.consumer_toolchain, &marks));
      }
    }

    Ok(())
  }

  // Each source's clone made where it is missing and handed its commit where it lacks it; false where given up.
  fn send_commits(&self, root: &str, trees: &ConsumerTrees<'_>) -> Result<bool, String> {
    let mut sources: Vec<&Source> = trees.sources.iter().collect();

    // An outer clone is made before one nested in it.
    sources.sort_by(|one, other| one.root.cmp(&other.root));

    let places: Vec<String> = sources
      .iter()
      .map(|source| mirrored(Path::new(root), &source.root).to_string_lossy().into_owned())
      .collect();
    let line = sources
      .iter()
      .zip(&places)
      .enumerate()
      .map(|(at, (source, place))| {
        let path = far_path(place);
        let empty = format!("git init -q {path}");
        let remote = if self.on_this_machine() { String::new() } else { reachable_remote(&source.root) };
        let cloned = if remote.is_empty() {
          empty.clone()
        } else {
          format!("GIT_TERMINAL_PROMPT=0 git clone -q --no-checkout {} {path} || {empty}", quoted(&remote))
        };
        let commit = quoted(&format!("{}^{{commit}}", source.commit));

        format!(
          "{{ test -d {path}/.git || {{ test -d {path} && {empty}; }} || {cloned}; }} && \
           {{ git -C {path} cat-file -e {commit} 2>/dev/null || echo {at}; }}"
        )
      })
      .collect::<Vec<_>>()
      .join(" && ");
    let lacking = self.there(&line)?;
    let ssh_command = shell_line(&reaching(&self.settings.ssh, self.settings.destination()));

    for at in lacking.lines().filter_map(|at| at.parse::<usize>().ok()) {
      if (trees.given_up)() {
        return Ok(false);
      }

      let (Some(source), Some(place)) = (sources.get(at), places.get(at)) else { continue };

      hold_commit(source, &source.root, &source.commit)?;

      let bench = self.settings.as_bench(place.clone());
      let sent =
        pushed((&self.pauses, &self.let_go), &bench, &ssh_command, &source.root, &source.commit, place);

      if !succeeded(&sent) {
        return Err(fill_marks(&LANES.placed.unpushed, &[("said", &said(&sent))]));
      }
    }

    Ok(true)
  }
}
