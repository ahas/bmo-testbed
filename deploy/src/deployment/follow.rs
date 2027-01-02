//! A follow-up (docs/deploy.md, 「Following a source」): the repository built again from its sources as they stand,
//! and deployed only where the program differs from the one live.

use std::path::Path;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::events::Hook;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::turn::Env;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;

use super::{
  Compiled, DeployAsk, DeployHands, DeployPlaces, Gate, HereWork, Laying, Turns, ended, laid, listed,
  place_refusal,
};
use crate::expansion::committed_trees;
use crate::line::{DeployTicket, LineHeld, RootTurn, Waited, waiting_tickets};
use crate::progress::{Outcome, Stage};
use crate::release::{primary_checkout, release_dir, same_bytes};
use crate::sources::{
  Built, BuiltSource, Class, Heads, Judgement, TRAILER, Verdict, changed, ended_failing, follow_state,
  judge, open_window, read_built, sources_read, write_built, write_follow_state,
};
use crate::tree::{DeployRecord, read_deploy_record};

/// A commit carrying a message put onto the repository's main branch over `head`, through its merge line: the
/// commit, or why none was pushed.
pub type FollowCommit = fn(&Repository, &str, &str, &Env) -> Result<String, String>;

/// A follow-up of a repository; the code it ends with as a deployment's: 0 where the new program went live or
/// nothing had to, 1 where it failed, 2 where it was refused.
pub async fn follow(
  repo: &Repository,
  places: &DeployPlaces,
  ask: &DeployAsk,
  env: &Env,
  gate: &dyn Gate,
  hands: &dyn DeployHands,
  hook: &Hook,
) -> u8 {
  let code = followed(repo, places, ask, env, gate, hands, hook).await;

  ended(places, ask);
  code
}

async fn followed(
  repo: &Repository,
  places: &DeployPlaces,
  ask: &DeployAsk,
  env: &Env,
  gate: &dyn Gate,
  hands: &dyn DeployHands,
  hook: &Hook,
) -> u8 {
  let mut run = Laying::new(repo, places, ask, env, hands, hook);
  let git = |args: &[&str], cwd: &Path| run.git(args, cwd);

  if let Some(refusal) = place_refusal(places, env) {
    return run.refused(refusal);
  }

  run.places.source = primary_checkout(&places.source, &git);

  let first = match run.due() {
    Ok(judged) => judged,
    Err(code) => return code,
  };
  let turns = match run.turns_to_follow(&first) {
    Some(turns) => turns,
    None => {
      run.say(&DEPLOY.follow.yields);
      return 0;
    }
  };
  // Read again under the turns: what is live or what the sources hold may have moved while it waited.
  let judged = match run.due() {
    Ok(judged) => judged,
    Err(code) => return code,
  };

  if judged.verdict == Verdict::Due(Class::Daily)
    && let Some(window) = open_window(env)
  {
    run.keep_state(|state| state.ran = window);
  }

  let commit = match run.compared(gate, &turns, &judged).await {
    Ok(Some(commit)) => commit,
    Ok(None) => return 0,
    Err(code) => return code,
  };
  let follow_ask = DeployAsk {
    commit: Some(commit),
    ..ask.clone()
  };
  let code = Box::pin(laid(repo, places, &follow_ask, env, gate, hands, hook, turns)).await;

  match code {
    0 => run.keep_state(|state| state.failed.clear()),
    REFUSED_EXIT_CODE => {}
    _ => run.keep_state(|state| state.failed = judged.heads()),
  }

  code
}

impl Laying<'_> {
  // The judgement where a follow-up is due; the code the run ends with, its verdict said, where none is.
  fn due(&self) -> Result<Judgement, u8> {
    let judged = judge(&self.repo, &self.places, self.env, self.ask.record.as_deref(), &mut Heads::new())
      .map_err(|why| self.refused(why))?;
    let name = self.repo.name();
    let Some(judged) = judged else {
      return Err(self.refused(fill_marks(&DEPLOY.follow.never, &[("repository", &name)])));
    };

    match judged.verdict {
      Verdict::Due(_) => Ok(judged),
      _ => {
        self.say(&judged.said(&name));
        Err(0)
      }
    }
  }

  // The deploy root's turn and then the line, taken behind everybody; none where a deployment of the repository
  // was asked for meanwhile, which goes instead.
  fn turns_to_follow(&self, judged: &Judgement) -> Option<Turns> {
    let name = self.repo.name();
    let root = RootTurn {
      poll: self.ask.root_poll,
      ..RootTurn::under(&self.places.deploy_root)
    };
    let ticket = DeployTicket {
      follow: true,
      root: Some(self.places.deploy_root.to_string_lossy().into_owned()),
      ..DeployTicket::asked(&name, &judged.head, self.ask.unit.as_deref())
    };
    let asked_for = || waiting_tickets(&root.lock, &name).iter().any(|waiting| !waiting.follow);

    if let Some(line) = &self.ask.line {
      line.enrol(&root.lock);
    }

    let say = |line: &str| self.say(line);
    let Waited::Held(held_root) = root.take_unless(&ticket, &say, &asked_for) else {
      return None;
    };
    let line: Option<LineHeld> = match &self.ask.line {
      None => None,
      Some(line) => match line.take_unless(&ticket, &say, &asked_for) {
        Waited::Held(held) => Some(held),
        Waited::Gone => return None,
        Waited::None => None,
      },
    };

    Some(Turns {
      root: Some(held_root),
      line,
    })
  }

  fn keep_state(&self, change: impl FnOnce(&mut crate::sources::FollowState)) {
    let mut state = follow_state(&self.places.deploy_root);

    change(&mut state);

    if let Err(why) = write_follow_state(&self.places.deploy_root, &state) {
      self.warn(why.to_string());
    }
  }

  // The sources built against the live version: the commit to deploy where the program differs, none where it
  // is the one live or cannot be judged yet.
  async fn compared(
    &mut self,
    gate: &dyn Gate,
    turns: &Turns,
    judged: &Judgement,
  ) -> Result<Option<String>, u8> {
    let Some(record) = read_deploy_record(&self.places.record) else {
      return Ok(None);
    };
    let release = release_dir(&self.places.deploy_dir, &record.commit);
    let before = read_built(&release);

    self.commit.clone_from(&judged.head);
    self.version.clone_from(&record.version);

    let source = &self.places.source;
    let tracked = listed(self.git(&["ls-tree", "-r", "-z", "--name-only", &self.commit], source));

    self.repo = self.declared_at(&self.commit, &tracked).map_err(|why| self.refused(why))?;

    let split;
    let gate: &dyn Gate = match (turns.line.as_ref(), gate.here()) {
      (Some(line), Some(work)) if line.here => {
        gate.start_at(line.seat);
        split = HereWork { work, rest: gate };
        &split
      }
      (line, _) => {
        gate.start_at(line.map_or(0, |held| held.seat));
        gate
      }
    };
    let prefer = before.as_ref().map(|built| &built.machine);
    let built = self
      .put_commit_tree(false)
      .and_then(|(tree, trees)| self.compile(gate, &tree, trees, prefer));
    let compiled = match built {
      Ok(compiled) => compiled,
      Err(why) if self.build_broke.get() => {
        self.say(&fill_marks(&DEPLOY.follow.compare_failed, &[("why", &why)]));
        return Err(1);
      }
      Err(why) => {
        self.keep_state(|state| state.failed = judged.heads());
        return Err(self.failed(
          Stage::Build,
          fill_marks(&DEPLOY.follow.compare_failed, &[("why", &why)]),
          Outcome::Failed,
        ));
      }
    };
    let store = committed_trees(&self.places.deploy_dir);
    let read =
      sources_read(&self.places.source, &store, &compiled.trees, &compiled.built, &compiled.binaries);

    if self.holds_unlive(judged, &read) {
      return Ok(None);
    }

    let differing: Vec<&String> = compiled
      .binaries
      .iter()
      .filter(|binary| !same_bytes(&compiled.built.join(binary), &release.join("bin").join(binary)))
      .collect();

    if differing.is_empty() {
      self.keep_same(&release, before, &compiled, read)?;
      return Ok(None);
    }

    let names: Vec<&str> = differing.into_iter().map(String::as_str).collect();

    self.say(&fill_marks(&DEPLOY.follow.differs, &[("binaries", &names.join(", "))]));
    Ok(self.commit_to_follow(&record, &read))
  }

  // Whether a deployed source was built with changed files it has not live itself, said where it was: its
  // branch moved between the judgement and the laying.
  fn holds_unlive(&self, judged: &Judgement, read: &[BuiltSource]) -> bool {
    let held: Vec<String> = judged
      .sources
      .iter()
      .filter(|source| {
        let Some(live) = &source.live else { return false };

        read.iter().any(|built| {
          built.name == source.name
            && !changed(&source.repository, live, &built.commit, &built.files).is_empty()
        })
      })
      .map(|source| source.name.clone())
      .collect();

    if !held.is_empty() {
      self.say(&fill_marks(&DEPLOY.follow.waits_source, &[("sources", &held.join(", "))]));
    }

    !held.is_empty()
  }

  // The live release's record brought to the commits found to build the same program, with the files read now.
  fn keep_same(
    &self,
    release: &Path,
    before: Option<Built>,
    compiled: &Compiled,
    read: Vec<BuiltSource>,
  ) -> Result<(), u8> {
    let sources = read
      .into_iter()
      .map(|now| {
        let earlier = before.iter().flat_map(|built| &built.sources).find(|source| source.name == now.name);

        match earlier {
          Some(earlier) => BuiltSource {
            commit: earlier.commit.clone(),
            same: Some(now.commit.clone()),
            ..now
          },
          None => now,
        }
      })
      .collect();
    let machine = before.map_or_else(|| compiled.machine.clone(), |built| built.machine);

    write_built(release, &Built { machine, sources }).map_err(|why| self.refused(why.to_string()))?;
    self.keep_state(|state| state.failed.clear());
    self.say(&DEPLOY.follow.same);
    Ok(())
  }

  // The commit a differing program is deployed by: the head as it stands where it is a new commit nothing has
  // failed on, else an empty commit over it naming the source commits, pushed through the merge line.
  fn commit_to_follow(&self, record: &DeployRecord, read: &[BuiltSource]) -> Option<String> {
    let head = &self.commit;
    let failed = self
      .ask
      .record
      .as_deref()
      .is_some_and(|data| ended_failing(data, &self.repo.name(), head));
    let held = crate::going_back::held_from(record, head, &|later, earlier| self.carries(later, earlier));

    if !self.carries(&record.commit, head) && !failed && held.is_none() {
      return Some(head.clone());
    }

    let Some(push) = self.ask.follow_commit else {
      self.say(&DEPLOY.follow.not_push);
      return None;
    };
    let trailers: Vec<String> = read
      .iter()
      .map(|source| format!("{TRAILER}: {}@{}", source.name, source.commit))
      .collect();
    let message = format!("{}\n\n{}", DEPLOY.follow.subject, trailers.join("\n"));

    match push(&self.repo, head, &message, self.env) {
      Ok(commit) => Some(commit),
      Err(why) => {
        self.say(&fill_marks(&DEPLOY.follow.busy, &[("why", &why)]));
        None
      }
    }
  }
}
