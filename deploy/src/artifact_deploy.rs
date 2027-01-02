//! A deployment from an artifact (docs/artifacts.md, 「A deployment from an artifact」): the artifact checked, the
//! deploy root's turn taken, its release laid under that root, the steps before the flip, the flip and the record,
//! the units linked and restarted, the health waited for and the steps after it, and the live release flipped back
//! to where any of the last fail. Nothing is fetched, gated or built.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use base64::Engine;
use bmo_testbed_client::{DeploymentHold, DeploymentUrgent};
use bmo_testbed_core::declaration::{Deploy, Phase, Repository};
use bmo_testbed_core::owed::{OWED_FILE, Owed};
use bmo_testbed_core::policy::artifacts::{ARTIFACTS, Signing};
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::queue::HeldLock;
use bmo_testbed_core::turn::Env;
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::boot::{HealthWatch, wait_for_health};
use crate::deployment::{DeployPlaces, unit_files};
use crate::hold::{HoldPace, HoldTeller, HoldWatch, urgent_of};
use crate::line::{DeployTicket, FirstMark, RootTurn, mark_urgent_ahead};
use crate::others::{Judging, Others};
use crate::pack::version_parts;
use crate::release::{flip, live_release, put_link, release_dir};
use crate::restart_turn::{RestartTurn, Restarting};
use crate::rollback::with_waited;
use crate::run::run_quiet;
use crate::settings::{SettingsAsk, SettingsHand, declaration_of};
use crate::tree::{
  DeployRecord, UnitMark, base_name, link_units, marked_units, read_deploy_record, root_held_by_other,
  set_aside_plain_units, timer_service, unit_links, units_to_link, write_deploy_record,
};

/// What a deployment from an artifact is asked.
pub struct ArtifactAsk {
  pub archive: PathBuf,
  pub message: Option<String>,
  pub dry_run: bool,
  /// Who made it urgent and why, so it waits on no hold.
  pub urgent: Option<FirstMark>,
  /// The checkouts of the machine's registry, whose live releases declare the holds.
  pub checkouts: Vec<PathBuf>,
  /// How often a held deployment asks again; none is the policy's. A test sets it short.
  pub hold_pace: Option<HoldPace>,
  /// How often a deployment waiting for its deploy root's turn looks; none is the lanes' pace. A test sets it short.
  pub root_poll: Option<Duration>,
  /// The deployment line's lock, beside which an urgent deployment marks those ahead of it.
  pub line: PathBuf,
  /// The machine's restart turn the run holds from its steps before the flip to its end; none takes none.
  pub restart: Option<RestartTurn>,
  /// How the settings files the release declares are written; none leaves them to the caller.
  pub settings: Option<SettingsHand>,
}

// A deployment from an artifact keeps no record and has no unit, so it hears no urgent mark and says alone.
struct Saying<'a>(&'a dyn Fn(&str));

impl HoldTeller for Saying<'_> {
  fn say(&self, line: &str) {
    (self.0)(line);
  }

  fn warn(&self, line: String) {
    (self.0)(&fill_marks(&DEPLOY.run.warning, &[("warning", &line)]));
  }

  fn held(&self, _: &[DeploymentHold]) {}

  fn urgent_mark(&self) -> Option<FirstMark> {
    None
  }

  fn made_urgent(&self, _: &DeploymentUrgent) {}

  fn now_ms(&self) -> i64 {
    chrono::Utc::now().timestamp_millis()
  }

  fn unit(&self) -> Option<&str> {
    None
  }
}

fn said(line: &str, values: &[(&str, &str)]) -> String {
  fill_marks(line, values)
}

// The bytes a base64 text holds, where it holds exactly that many.
fn decoded<const N: usize>(text: &str) -> Option<[u8; N]> {
  base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()?.try_into().ok()
}

// Whether any of the signatures of a digest holds against any of the keys; one that does not read holds nothing.
fn signed_by_any(digest: &[u8], signatures: &[&str], keys: &[&str]) -> bool {
  let signatures: Vec<Signature> = signatures
    .iter()
    .filter_map(|text| decoded(text).map(|bytes| Signature::from_bytes(&bytes)))
    .collect();

  keys
    .iter()
    .filter_map(|text| VerifyingKey::from_bytes(&decoded(text)?).ok())
    .any(|key| signatures.iter().any(|signature| key.verify_strict(digest, signature).is_ok()))
}

// A command's exit code and what it said, both streams.
fn ran(command: &mut Command) -> (i32, String) {
  match command.output() {
    Ok(output) => {
      let mut text = String::from_utf8_lossy(&output.stdout).into_owned();

      text.push_str(&String::from_utf8_lossy(&output.stderr));
      (output.status.code().unwrap_or(-1), text.trim().to_owned())
    }
    Err(why) => (-1, why.to_string()),
  }
}

/// The GNU C library version this machine runs, as `2.35`.
pub fn machine_glibc() -> String {
  // SAFETY: gnu_get_libc_version returns a pointer to a static, NUL-terminated string the C library owns.
  unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) }
    .to_string_lossy()
    .into_owned()
}

/// The manifest beside an archive: `<stem>.json` for `<stem>.tar.zst`.
pub fn manifest_of(archive: &Path) -> PathBuf {
  let name = archive.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();

  archive.with_file_name(format!("{}.json", name.trim_end_matches(".tar.zst")))
}

/// The artifact and its manifest checked against each other, the accepted keys and this machine: the manifest
/// where it holds, why not where it does not.
pub fn checked(archive: &Path, signing: &Signing, env: &Env) -> Result<serde_json::Value, String> {
  let words = &ARTIFACTS.said;
  let shown = archive.display().to_string();
  let manifest_path = manifest_of(archive);
  let manifest: serde_json::Value = std::fs::read_to_string(&manifest_path)
    .map_err(|why| why.to_string())
    .and_then(|text| serde_json::from_str(&text).map_err(|why| why.to_string()))
    .map_err(|why| {
      said(&words.no_manifest, &[("file", &manifest_path.display().to_string()), ("why", &why)])
    })?;
  let field = |name: &str| manifest[name].as_str().unwrap_or_default().to_owned();
  let bytes = std::fs::read(archive).map_err(|why| format!("{shown}: {why}"))?;
  let digest = Sha256::digest(&bytes);
  let hex = format!("{digest:x}");

  if hex != field("sha256") {
    return Err(said(
      &words.digest_differs,
      &[("file", &shown), ("digest", &hex), ("expected", &field("sha256"))],
    ));
  }

  let signatures: Vec<&str> = std::iter::once(&manifest["signature"])
    .chain(manifest["signatures"].as_array().into_iter().flatten())
    .filter_map(serde_json::Value::as_str)
    .filter(|text| !text.is_empty())
    .collect();
  let keys: Vec<&str> = std::iter::once(&signing.public_key)
    .chain(&signing.accepted_keys)
    .map(String::as_str)
    .filter(|text| !text.is_empty())
    .collect();

  if signatures.is_empty() || keys.is_empty() {
    if env.get(&signing.allow_unsigned).is_none_or(|value| value != "1") {
      return Err(said(&words.unsigned, &[("file", &shown), ("variable", &signing.allow_unsigned)]));
    }
  } else if !signed_by_any(&digest, &signatures, &keys) {
    return Err(said(&words.bad_signature, &[("file", &shown)]));
  }

  let needs = field("glibc");
  let has = machine_glibc();

  if version_parts(&needs) > version_parts(&has) {
    return Err(said(&words.floor_above, &[("name", &field("name")), ("needs", &needs), ("has", &has)]));
  }

  Ok(manifest)
}

// Every file under a directory, as paths from it.
fn files_under(root: &Path) -> Vec<String> {
  let mut found = Vec::new();
  let mut dirs = vec![PathBuf::new()];

  while let Some(dir) = dirs.pop() {
    let Ok(entries) = std::fs::read_dir(root.join(&dir)) else { continue };

    for entry in entries.flatten() {
      let relative = dir.join(entry.file_name());

      if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
        dirs.push(relative);
      } else {
        found.push(relative.to_string_lossy().into_owned());
      }
    }
  }

  found.sort();
  found
}

// The `PATH` a step runs on: the runtimes the release carries first, then the caller's own.
fn step_path(release: &Path, env: &Env) -> String {
  let mut paths: Vec<String> = std::fs::read_dir(release.join("runtime"))
    .map(|entries| entries.flatten().map(|entry| entry.path().to_string_lossy().into_owned()).collect())
    .unwrap_or_default();

  paths.sort();
  paths.push(env.get("PATH").cloned().unwrap_or_default());
  paths.join(":")
}

// The service manager as the caller's `PATH` finds it.
fn systemctl(env: &Env, args: &[&str]) -> bool {
  let mut command = Command::new("systemctl");

  if let Some(path) = env.get("PATH") {
    command.env("PATH", path);
  }

  ran(command.arg("--user").args(args)).0 == 0
}

// An artifact checked and placed: what it holds and where its repository's release stands.
struct Opened {
  name: String,
  version: String,
  commit: String,
  places: DeployPlaces,
}

fn opened(ask: &ArtifactAsk, env: &Env) -> Result<Opened, String> {
  let words = &ARTIFACTS.said;
  let manifest = checked(&ask.archive, &ARTIFACTS.signing, env)?;
  let field = |name: &str| manifest[name].as_str().unwrap_or_default().to_owned();
  let (name, version, commit) = (field("name"), field("version"), field("commit"));

  // The declaration it carries, read before anything is laid, so the places are known first.
  let peek = tempdir_beside(&ask.archive)?;
  let (code, out) = ran(
    Command::new("tar")
      .arg("--zstd")
      .arg("-xf")
      .arg(&ask.archive)
      .arg("-C")
      .arg(&peek)
      .arg("./testbed.toml"),
  );

  if code != 0 {
    let _ = std::fs::remove_dir_all(&peek);
    return Err(out);
  }

  let declared = Repository::read(&peek).map_err(|why| format!("{why:?}"));
  let _ = std::fs::remove_dir_all(&peek);
  let declared = declared?;
  let declared_name = declared.declaration.name.clone().unwrap_or_default();

  if declared_name != name {
    return Err(said(&words.other_repository, &[("name", &name), ("declared", &declared_name)]));
  }

  let places = DeployPlaces::of(&declared, env)?;

  // One deploy root is one repository's, an artifact's as a source deployment's (docs/deploy.md, 「What it refuses」).
  if let Some(holder) = root_held_by_other(&places.record, &name) {
    let shown = places.deploy_root.to_string_lossy().into_owned();
    return Err(said(&DEPLOY.run.root_held, &[("root", &shown), ("holder", &holder), ("name", &name)]));
  }

  Ok(Opened {
    name,
    version,
    commit,
    places,
  })
}

// The deploy root's turn, an urgent asker's mark laid ahead of it.
fn root_turn(ask: &ArtifactAsk, opened: &Opened, teller: &Saying<'_>) -> Option<HeldLock> {
  let root = RootTurn {
    poll: ask.root_poll,
    ..RootTurn::under(&opened.places.deploy_root)
  };
  // No commit, so no other deployment lays this release down in its place.
  let ticket = DeployTicket {
    root: Some(opened.places.deploy_root.to_string_lossy().into_owned()),
    commit: None,
    ..DeployTicket::asked(&opened.name, &opened.commit, None)
  };

  if let Some(mark) = &ask.urgent
    && let Err(why) = mark_urgent_ahead(&ask.line, &root.lock, None, mark)
  {
    teller.warn(fill_marks(&DEPLOY.hold.urgent_unwritten, &[("unit", &opened.name), ("why", &why)]));
  }

  root.take(&ticket, &|line| teller.say(line))
}

// A step's command run from `cwd` with the release's runtimes first on its `PATH`.
fn run_step(id: &str, command: &str, cwd: &Path, path: &str) -> Result<(), String> {
  let (code, out) = ran(Command::new("sh").arg("-c").arg(command).current_dir(cwd).env("PATH", path));

  if code == 0 {
    Ok(())
  } else {
    Err(said(
      &ARTIFACTS.said.step_failed,
      &[("id", id), ("code", &code.to_string()), ("said", &out)],
    ))
  }
}

// The units a release marks, as its deploy tree holds them.
struct Units {
  timers: Vec<String>,
  started: Vec<String>,
  declared: Vec<String>,
}

impl Units {
  fn of(release: &Path, deploy: &Deploy, deploy_dir: &Path) -> Self {
    let files = unit_files(&files_under(release), deploy.units.as_deref());
    let read = |path: &str| std::fs::read_to_string(deploy_dir.join(path)).unwrap_or_default();
    let marked = |suffix: &str, mark: UnitMark| marked_units(&files, &read, suffix, mark);
    let bots = marked(".service", UnitMark::Bot);
    let restarted = marked(".service", UnitMark::Restart);
    let bound = marked(".service", UnitMark::Binary);
    let timers = marked(".timer", UnitMark::Timer);
    let linked_only: Vec<String> = [".service", ".slice"]
      .into_iter()
      .flat_map(|suffix| marked(suffix, UnitMark::Link))
      .collect();
    let declared = restarted
      .iter()
      .chain(&bound)
      .chain(&timers)
      .cloned()
      .chain(timers.iter().map(|timer| timer_service(timer)))
      .chain(linked_only)
      .chain(bots.iter().cloned())
      .collect();
    let started = restarted.iter().chain(&bound).chain(&bots).map(|path| base_name(path)).collect();

    Self {
      timers: timers.iter().map(|path| base_name(path)).collect(),
      started,
      declared,
    }
  }

  // The units linked among the user units, those the release no longer carries taken away, and each started as
  // its mark says.
  fn put(&self, places: &DeployPlaces, env: &Env, say: &dyn Fn(&str)) -> Result<(), String> {
    let words = &ARTIFACTS.said;

    std::fs::create_dir_all(&places.unit_dir).map_err(|why| why.to_string())?;
    set_aside_plain_units(&places.unit_dir, &self.declared);

    let installed: Vec<String> = std::fs::read_dir(&places.unit_dir)
      .map(|entries| {
        entries
          .flatten()
          .map(|entry| entry.file_name().to_string_lossy().into_owned())
          .collect()
      })
      .unwrap_or_default();
    let installs = units_to_link(&self.declared, &places.deploy_dir, &installed);

    link_units(&places.unit_dir, &installs).map_err(|why| why.to_string())?;

    for one in &installs {
      say(&said(&words.unit_linked, &[("name", &one.name)]));
    }

    // A unit link into this deploy tree whose file the release no longer carries, one a person's machine leaves
    // out, is stopped, disabled and taken away, so no link is left dangling.
    for gone in unit_links(&places.unit_dir)
      .into_iter()
      .filter(|link| link.target.starts_with(&places.deploy_root) && !link.target.exists())
    {
      systemctl(env, &["disable", "--now", &gone.name]);
      let _ = std::fs::remove_file(places.unit_dir.join(&gone.name));
      say(&said(&words.unit_taken_away, &[("name", &gone.name)]));
    }

    systemctl(env, &["daemon-reload"]);

    for timer in &self.timers {
      systemctl(env, &["enable", "--now", timer]);
    }

    for unit in &self.started {
      systemctl(env, &["enable", unit]);
      systemctl(env, &["reset-failed", unit]);

      if systemctl(env, &["restart", unit]) {
        say(&said(&words.restarted, &[("unit", unit)]));
      }
    }

    Ok(())
  }
}

// What stood before the flip, which a release that fails after it goes back to.
struct Before {
  live: Option<PathBuf>,
  record: Option<DeployRecord>,
  owed: Option<Vec<u8>>,
}

impl Before {
  fn read(places: &DeployPlaces) -> Self {
    Self {
      live: live_release(&places.deploy_dir),
      record: read_deploy_record(&places.record),
      owed: std::fs::read(places.deploy_root.join(OWED_FILE)).ok(),
    }
  }

  fn put_owed_back(&self, places: &DeployPlaces) {
    let path = places.deploy_root.join(OWED_FILE);
    let _ = match &self.owed {
      Some(bytes) => std::fs::write(path, bytes),
      None => std::fs::remove_file(path),
    };
  }

  // The live release flipped back to with its record, what it owed and its units. A first release has nothing to
  // go back to and stays, owing its health.
  fn go_back(&self, places: &DeployPlaces, env: &Env, say: &dyn Fn(&str)) {
    let Some(live) = &self.live else { return };
    let _ = flip(&places.deploy_dir, live);

    if let Some(record) = &self.record {
      let _ = write_deploy_record(&places.record, record);
    }

    self.put_owed_back(places);

    let put = Repository::read(live).map_err(|why| format!("{why:?}")).and_then(|repository| {
      Units::of(live, &repository.declaration.deploy, &places.deploy_dir).put(places, env, say)
    });

    if let Err(why) = put {
      systemctl(env, &["daemon-reload"]);
      say(&fill_marks(&DEPLOY.run.warning, &[("warning", &why)]));
    }

    say(&said(&ARTIFACTS.said.rolled_back, &[("release", &live.display().to_string())]));
  }
}

// The live release whose steps after the health are run.
struct Paying<'a> {
  places: &'a DeployPlaces,
  deploy: &'a Deploy,
  path: String,
  checkouts: &'a [PathBuf],
  env: &'a Env,
}

impl Paying<'_> {
  // Each owed step run in the declared order, dropped from what is owed once it succeeds; the first that fails
  // stops the run, it and those after it still owed. Its id and what it said, where one failed.
  async fn run(
    &self,
    owed: &mut Owed,
    record: &mut DeployRecord,
    teller: &Saying<'_>,
  ) -> Option<(String, String)> {
    let deploy_dir = &self.places.deploy_dir;
    let run = |line: &[String]| run_quiet(line, Some(deploy_dir));
    let now_ms = || teller.now_ms();
    let judging = Judging {
      run: &run,
      now_ms: &now_ms,
      say: teller.0,
    };
    let mut others = Others::new(deploy_dir, self.checkouts, self.env, &self.places.unit_dir, None);

    for one in self.deploy.steps.iter().filter(|one| one.phase == Phase::AfterHealth) {
      if !owed.steps.contains(&one.id) {
        continue;
      }

      let named = fill_marks(&DEPLOY.run.step_named, &[("step", &one.id)]);
      let ran = others
        .retried(&judging, &named, async || run_step(&one.id, &one.command, deploy_dir, &self.path))
        .await;

      if let Err(failed) = ran {
        return Some((one.id.clone(), with_waited(failed.why, failed.waited_for.as_deref())));
      }

      owed.steps.retain(|id| *id != one.id);
      self.keep(owed, record, teller);
    }

    // A step owed that the release no longer declares is owed by nothing.
    owed.steps.clear();
    self.keep(owed, record, teller);
    None
  }

  // What is owed, written to its file and to the deployment's record.
  fn keep(&self, owed: &Owed, record: &mut DeployRecord, teller: &Saying<'_>) {
    record.owed.clone_from(&owed.steps);

    let kept = owed
      .keep(&self.places.deploy_root)
      .and_then(|()| write_deploy_record(&self.places.record, record));

    if let Err(why) = kept {
      teller.warn(why.to_string());
    }
  }
}

// The line naming the step still owed, its last lines and the words that run it again.
fn owing(ask: &ArtifactAsk, record: &DeployRecord, id: &str, why: &str) -> String {
  let lines: Vec<&str> = why.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
  let last = lines[lines.len().saturating_sub(ARTIFACTS.numbers.owing_lines)..].join(" / ");

  said(
    &ARTIFACTS.said.owing,
    &[
      ("name", &record.repository),
      ("version", &record.version),
      ("id", id),
      ("steps", &record.owed.join(", ")),
      ("said", &last),
      ("file", &ask.archive.display().to_string()),
    ],
  )
}

/// The steps the live release still owes, run as a deployment runs them (docs/artifacts.md, 「What a deployment
/// still owes」); the line saying none is owed any more, or why one still is.
pub async fn deploy_owed(ask: &ArtifactAsk, env: &Env, say: &dyn Fn(&str)) -> Result<String, String> {
  let words = &ARTIFACTS.said;
  let opened = opened(ask, env)?;
  let places = &opened.places;
  let teller = Saying(say);
  let _turn = root_turn(ask, &opened, &teller);
  let named = [("name", opened.name.as_str())];
  let Some(mut record) = read_deploy_record(&places.record) else {
    return Ok(said(&words.owed_none, &named));
  };
  let Some(mut owed) = Owed::standing(&places.deploy_root, &record.commit) else {
    return Ok(said(&words.owed_none, &named));
  };

  if !owed.healthy {
    return Err(said(&words.owed_unproven, &named));
  }

  let repository = Repository::read(&places.deploy_dir).map_err(|why| format!("{why:?}"))?;
  let paying = Paying {
    places,
    deploy: &repository.declaration.deploy,
    path: step_path(&places.deploy_dir, env),
    checkouts: &ask.checkouts,
    env,
  };

  match paying.run(&mut owed, &mut record, &teller).await {
    None => Ok(said(&words.owed_paid, &[named[0], ("version", &record.version)])),
    Some((id, why)) => Err(owing(ask, &record, &id, &why)),
  }
}

/// The release the artifact holds put live, as docs/artifacts.md states; the line saying it is live, or why not.
pub async fn deploy_artifact(ask: &ArtifactAsk, env: &Env, say: &dyn Fn(&str)) -> Result<String, String> {
  let words = &ARTIFACTS.said;
  let opened = opened(ask, env)?;
  let (name, version, commit) = (opened.name.clone(), opened.version.clone(), opened.commit.clone());
  let places = &opened.places;
  let release = release_dir(&places.deploy_dir, &commit);
  let shown = release.display().to_string();

  if ask.dry_run {
    return Ok(said(&words.planned, &[("name", &name), ("version", &version), ("release", &shown)]));
  }

  let urgent = ask.urgent.as_ref().map(urgent_of);
  let teller = Saying(say);
  // Held to the end, so a rollback runs under it too.
  let _turn = root_turn(ask, &opened, &teller);

  // What is live is read before the release is laid, which may replace the live one's own folder.
  let live_installs = declaration_of(&places.deploy_dir)?;

  // The release laid afresh from the artifact, its env links made into the data root.
  let _ = std::fs::remove_dir_all(&release);
  std::fs::create_dir_all(&release).map_err(|why| format!("{shown}: {why}"))?;

  let (code, out) =
    ran(Command::new("tar").arg("--zstd").arg("-xf").arg(&ask.archive).arg("-C").arg(&release));

  if code != 0 {
    return Err(out);
  }

  let repository = Repository::read(&release).map_err(|why| format!("{why:?}"))?;
  let deploy = &repository.declaration.deploy;

  std::fs::create_dir_all(&places.data_root).map_err(|why| why.to_string())?;

  if let (Some(hand), Some(declared)) = (ask.settings, declaration_of(&release)?) {
    let settled = hand(&SettingsAsk {
      name: &name,
      declared: &declared,
      live: live_installs.as_deref(),
      deploy_dir: &places.deploy_dir,
      checkouts: &ask.checkouts,
      env,
      write: true,
    })?;

    if !settled.refused.is_empty() {
      return Err(settled.refused.join("; "));
    }

    for line in settled.warnings {
      teller.warn(line);
    }

    for file in settled.written {
      say(&fill_marks(&DEPLOY.run.settings_written, &[("file", &file.display().to_string())]));
    }
  }

  for link in &deploy.env_links {
    let target = if link.target.is_absolute() {
      link.target.clone()
    } else {
      places.data_root.join(&link.target)
    };

    if !target.exists() {
      return Err(said(&words.env_missing, &[("file", &target.display().to_string())]));
    }

    let at = release.join(&link.link);

    if let Some(parent) = at.parent() {
      std::fs::create_dir_all(parent).map_err(|why| why.to_string())?;
    }

    put_link(&at, &target).map_err(|why| why.to_string())?;
  }

  say(&said(&words.laid, &[("name", &name), ("version", &version), ("release", &shown)]));

  let path = step_path(&release, env);
  let mut holds = HoldWatch::new(&name, &ask.checkouts, env, ask.hold_pace, urgent.is_some());

  if let Some(urgent) = &urgent {
    say(&said(&DEPLOY.hold.urgent, &[("by", &urgent.by), ("why", &urgent.why)]));
  }

  let mut restarting = Restarting::new(ask.restart.as_ref());
  let restart_ticket = || DeployTicket::asked(&name, &commit, None);

  restarting.wait(&mut holds, &teller, &restart_ticket).await;

  for one in deploy.steps.iter().filter(|one| one.phase == Phase::BeforeFlip) {
    run_step(&one.id, &one.command, &release, &path)?;
  }

  restarting.wait(&mut holds, &teller, &restart_ticket).await;

  // The flip and the record, what stood before kept to go back to.
  let before = Before::read(places);
  let mut owed = Owed {
    commit: commit.clone(),
    healthy: false,
    steps: deploy
      .steps
      .iter()
      .filter(|one| one.phase == Phase::AfterHealth)
      .map(|one| one.id.clone())
      .collect(),
  };

  std::fs::create_dir_all(&places.deploy_root).map_err(|why| why.to_string())?;
  owed.keep(&places.deploy_root).map_err(|why| why.to_string())?;

  if let Err(why) = flip(&places.deploy_dir, &release) {
    before.put_owed_back(places);
    return Err(why.to_string());
  }

  say(&said(&words.flipped, &[("release", &shown)]));

  let mut record = DeployRecord {
    repository: name.clone(),
    commit: commit.clone(),
    subject: format!("{name} {version}"),
    message: ask.message.clone().unwrap_or_else(|| format!("{name} {version}")),
    version: version.clone(),
    at: chrono::Utc::now().to_rfc3339(),
    backup: String::new(),
    rolled_back_from: String::new(),
    owed: owed.steps.clone(),
  };
  let back = |why: String| -> String {
    before.go_back(places, env, say);
    why
  };

  write_deploy_record(&places.record, &record).map_err(|why| back(why.to_string()))?;

  let logged = urgent.map_or_else(
    || record.subject.clone(),
    |urgent| {
      let asked = said(&DEPLOY.hold.urgent, &[("by", &urgent.by), ("why", &urgent.why)]);

      format!("{} ({asked})", record.subject)
    },
  );
  let line = format!("{} {} {} {}\n", record.at, record.commit, record.backup, logged);
  let _ = std::fs::OpenOptions::new()
    .create(true)
    .append(true)
    .open(&places.log)
    .and_then(|mut log| std::io::Write::write_all(&mut log, line.as_bytes()));

  let deploy_dir = &places.deploy_dir;

  Units::of(&release, deploy, deploy_dir).put(places, env, say).map_err(back)?;

  // The health, then the steps after it.
  if let Some(health) = &deploy.health {
    let watch = HealthWatch::new(health, deploy_dir, deploy.health_wait_seconds);
    let waited = wait_for_health(&watch).await;

    if !waited.answered() {
      return Err(back(said(&words.health_failed, &[("name", &name), ("said", &waited.last)])));
    }
  }

  let paying = Paying {
    places,
    deploy,
    path,
    checkouts: &ask.checkouts,
    env,
  };

  owed.healthy = true;
  paying.keep(&owed, &mut record, &teller);

  Ok(match paying.run(&mut owed, &mut record, &teller).await {
    None => said(&words.live, &[("name", &name), ("version", &version)]),
    Some((id, why)) => owing(ask, &record, &id, &why),
  })
}

// A fresh directory beside the archive to read one file of it into.
fn tempdir_beside(archive: &Path) -> Result<PathBuf, String> {
  let parent = archive.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf);
  let dir = parent.join(format!(".peek-{}", std::process::id()));

  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).map_err(|why| format!("{}: {why}", dir.display()))?;
  Ok(dir)
}
