//! A deployment from an artifact (docs/artifacts.md, 「A deployment from an artifact」). What reaches the service
//! manager reaches a stub on the asking environment's `PATH`.

use crate::stand::PATIENCE;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use base64::Engine;
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::owed::Owed;
use bmo_testbed_core::policy::artifacts::{ARTIFACTS, Signing};
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::turn::Env;
use bmo_testbed_deploy::artifact_deploy::{
  ArtifactAsk, checked, deploy_artifact, deploy_owed, manifest_of,
};
use bmo_testbed_deploy::deployment::DeployPlaces;
use bmo_testbed_deploy::line::{DeployTicket, FirstMark, RootTurn, standing, urgent_left, waiting_tickets};
use bmo_testbed_deploy::release::release_dir;
use bmo_testbed_deploy::tree::{DeployRecord, read_deploy_record};
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

// A release of `sample` packed beside its manifest: `declared` after the deploy root and data root, and `files`.
fn release(dir: &Path, commit: &str, declared: &str, files: &[(&str, &str)]) -> PathBuf {
  let source = dir.join("source");
  let _ = std::fs::remove_dir_all(&source);

  std::fs::create_dir_all(source.join("deploy")).unwrap();
  std::fs::write(
    source.join("testbed.toml"),
    format!(
      "testbed = 0\nname = \"sample\"\n\n[deploy]\nroot = \"{}\"\ndata_root = \"{}\"\n{declared}",
      dir.join("live").display(),
      dir.join("data").display(),
    ),
  )
  .unwrap();

  for (name, text) in files {
    std::fs::write(source.join(name), text).unwrap();
  }

  let archive = dir.join("sample.tar.zst");
  let packed = std::process::Command::new("tar")
    .arg("--zstd")
    .arg("-cf")
    .arg(&archive)
    .arg("-C")
    .arg(&source)
    .arg(".")
    .status()
    .unwrap();

  assert!(packed.success());

  let digest = format!("{:x}", Sha256::digest(std::fs::read(&archive).unwrap()));
  let manifest = serde_json::json!({
    "name": "sample",
    "version": "1.0.0",
    "commit": commit,
    "sha256": digest,
    "signature": "",
    "glibc": "2.17",
  });

  std::fs::write(manifest_of(&archive), manifest.to_string()).unwrap();
  archive
}

fn packed(dir: &Path) -> PathBuf {
  release(
    dir,
    COMMIT,
    "\n[[deploy.step]]\nid = \"stop\"\ncommand = \"exit 7\"\nphase = \"before-flip\"\n",
    &[],
  )
}

// A machine of a temporary directory's own, whose service manager is a stub writing what it is asked.
struct Machine {
  dir: tempfile::TempDir,
  env: Env,
}

impl Machine {
  fn new() -> Self {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    let asked = dir.path().join("systemctl.log");

    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("systemctl"), format!("#!/bin/sh\necho \"$*\" >> {}\n", asked.display()))
      .unwrap();
    std::fs::set_permissions(bin.join("systemctl"), std::fs::Permissions::from_mode(0o755)).unwrap();

    let env = Env::from([
      ("HOME".to_owned(), dir.path().join("home").to_string_lossy().into_owned()),
      ("XDG_CONFIG_HOME".to_owned(), dir.path().join("config").to_string_lossy().into_owned()),
      ("PATH".to_owned(), format!("{}:{}", bin.display(), std::env::var("PATH").unwrap())),
      (ARTIFACTS.signing.allow_unsigned.clone(), "1".to_owned()),
    ]);

    Self { dir, env }
  }

  fn put(&self, archive: &Path, owed: bool) -> Result<String, String> {
    let ask = ArtifactAsk {
      archive: archive.to_path_buf(),
      message: None,
      dry_run: false,
      urgent: None,
      checkouts: Vec::new(),
      hold_pace: None,
      root_poll: Some(Duration::from_millis(5)),
      line: self.dir.path().join("data/locks/deploy-line.lock"),
      restart: None,
      settings: None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

    if owed {
      runtime.block_on(deploy_owed(&ask, &self.env, &|_| {}))
    } else {
      runtime.block_on(deploy_artifact(&ask, &self.env, &|_| {}))
    }
  }

  fn record(&self) -> DeployRecord {
    read_deploy_record(&self.dir.path().join("live/deployed.json")).unwrap()
  }

  fn owed(&self, commit: &str) -> Option<Owed> {
    Owed::standing(&self.dir.path().join("live"), commit)
  }
}

const NEXT: &str = "fedcba9876543210fedcba9876543210fedcba98";

#[test]
fn a_step_after_the_health_that_fails_stays_owed_on_the_live_release_until_it_succeeds() {
  let machine = Machine::new();
  let dir = machine.dir.path();
  let there = dir.join("there");
  let declared = format!(
    "\n[[deploy.step]]\nid = \"first\"\ncommand = \"true\"\nphase = \"after-health\"\n\
     \n[[deploy.step]]\nid = \"tell\"\ncommand = \"echo not yet; test -f {}\"\nphase = \"after-health\"\n\
     \n[[deploy.step]]\nid = \"last\"\ncommand = \"true\"\nphase = \"after-health\"\n",
    there.display()
  );
  let archive = release(dir, COMMIT, &declared, &[]);
  let line = machine.put(&archive, false).unwrap();

  assert!(line.contains("tell") && line.contains("not yet") && line.contains("--owed"), "{line}");
  assert_eq!(machine.record().commit, COMMIT);
  assert_eq!(machine.record().owed, ["tell", "last"]);
  assert_eq!(
    machine.owed(COMMIT).map(|owed| (owed.healthy, owed.steps)),
    Some((true, machine.record().owed))
  );
  assert!(machine.put(&archive, true).is_err());

  std::fs::write(there, "").unwrap();
  machine.put(&archive, true).unwrap();
  assert_eq!(machine.owed(COMMIT), None);
  assert!(machine.record().owed.is_empty());
}

#[test]
fn a_release_that_fails_its_health_goes_back_to_the_release_record_and_units_before_it() {
  let machine = Machine::new();
  let dir = machine.dir.path();
  let declared = "health = \"test ! -f broken\"\nhealth_wait_seconds = 1\n";
  let unit = (
    "deploy/sample.service",
    "[Service]\nExecStart=/bin/true\n\n[Install]\nX-BMO-Deploy=restart\n",
  );
  let first = release(dir, COMMIT, declared, &[unit]);

  machine.put(&first, false).unwrap();

  let before = machine.record();
  let second = release(dir, NEXT, declared, &[unit, ("broken", "")]);

  assert!(machine.put(&second, false).is_err());
  assert_eq!(machine.record(), before);
  assert_eq!(machine.owed(COMMIT), None);
  assert!(!dir.join("live/deploy/broken").exists());

  // Restarted onto the first release, onto the second, and onto the first again.
  let asked = std::fs::read_to_string(dir.join("systemctl.log")).unwrap();

  assert_eq!(asked.matches("restart sample.service").count(), 3, "{asked}");
}

#[test]
fn a_first_release_that_fails_its_health_stays_unproven() {
  let machine = Machine::new();
  let archive = release(machine.dir.path(), COMMIT, "health = \"false\"\nhealth_wait_seconds = 1\n", &[]);

  assert!(machine.put(&archive, false).is_err());
  assert_eq!(machine.owed(COMMIT).map(|owed| owed.healthy), Some(false));
  assert!(machine.put(&archive, true).is_err());
}

#[test]
fn a_deployment_from_an_artifact_waits_for_its_deploy_roots_turn_and_holds_it() {
  let temp = tempfile::tempdir().unwrap();
  let archive = packed(temp.path());
  let env = Env::from([
    ("HOME".to_owned(), temp.path().join("home").to_string_lossy().into_owned()),
    ("XDG_CONFIG_HOME".to_owned(), temp.path().join("config").to_string_lossy().into_owned()),
    ("PATH".to_owned(), std::env::var("PATH").unwrap()),
    (ARTIFACTS.signing.allow_unsigned.clone(), "1".to_owned()),
  ]);
  let declared = Repository::read(&temp.path().join("source")).unwrap();
  let places = DeployPlaces::of(&declared, &env).unwrap();
  let left = release_dir(&places.deploy_dir, COMMIT).join("left-here");

  std::fs::create_dir_all(left.parent().unwrap()).unwrap();
  std::fs::write(&left, "").unwrap();

  let line = temp.path().join("data/locks/deploy-line.lock");
  let turn = RootTurn {
    poll: Some(Duration::from_millis(5)),
    ..RootTurn::under(&places.deploy_root)
  };
  let held = turn.take(&DeployTicket::asked("sample", COMMIT, Some("bmo-deploy-1")), &|_| {});
  let ask = |dry_run: bool| ArtifactAsk {
    archive: archive.clone(),
    message: None,
    dry_run,
    urgent: (!dry_run).then(|| FirstMark::now("tester", "a fix")),
    checkouts: Vec::new(),
    hold_pace: None,
    root_poll: Some(Duration::from_millis(5)),
    line: line.clone(),
    restart: None,
    settings: None,
  };
  let run = |ask: &ArtifactAsk, say: &dyn Fn(&str)| {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();

    runtime.block_on(deploy_artifact(ask, &env, say))
  };
  let (told, heard) = mpsc::channel();
  let waiting = fill_marks(&DEPLOY.run.root_waiting, &[("seconds", "0"), ("holder", "")]);
  let waiting = waiting.split('(').next().unwrap();

  std::thread::scope(|scope| {
    let (real, turn, run) = (ask(false), &turn, &run);
    let deploying = scope.spawn(move || {
      run(&real, &|said| {
        let holder = standing(&turn.lock).holder().cloned();
        let _ = told.send((said.to_owned(), holder));
      })
    });
    let hear = |part: &str| {
      loop {
        let (said, holder) = heard.recv_timeout(PATIENCE).unwrap();

        if said.contains(part) {
          return holder;
        }
      }
    };

    hear(waiting);
    assert!(left.exists());
    assert!(urgent_left(&line, "bmo-deploy-1").is_some());
    assert_eq!(standing(&turn.lock).waiting.len(), 1);
    assert!(waiting_tickets(&turn.lock, "sample").is_empty());
    assert!(run(&ask(true), &|_| {}).is_ok());
    drop(held);

    // The release is laid under the turn: its holder is this deployment, which has no unit.
    let holder = hear("laid at").unwrap();

    assert_eq!(holder.repository.as_deref(), Some("sample"));
    assert_eq!(holder.unit, None);

    let failed = fill_marks(&ARTIFACTS.said.step_failed, &[("id", "stop"), ("code", "7"), ("said", "")]);

    assert_eq!(deploying.join().unwrap(), Err(failed));
  });

  assert!(!left.exists());
  assert!(standing(&turn.lock).holders.is_empty());
}

fn encoded(bytes: &[u8]) -> String {
  base64::engine::general_purpose::STANDARD.encode(bytes)
}

// A test key from a fixed seed.
fn key(seed: u8) -> SigningKey {
  SigningKey::from_bytes(&[seed; 32])
}

fn public(seed: u8) -> String {
  encoded(key(seed).verifying_key().as_bytes())
}

fn accepting(public_key: &str, accepted: &[&str]) -> Signing {
  Signing {
    public_key: public_key.to_owned(),
    accepted_keys: accepted.iter().map(|&one| one.to_owned()).collect(),
    allow_unsigned: ARTIFACTS.signing.allow_unsigned.clone(),
  }
}

// The archive's manifest given these signatures, each the seed's over its digest, and checked against the keys.
fn held(archive: &Path, signature: Option<u8>, further: &[u8], signing: &Signing, env: &Env) -> bool {
  let digest = Sha256::digest(std::fs::read(archive).unwrap());
  let signed = |seed: u8| encoded(&key(seed).sign(&digest).to_bytes());
  let path = manifest_of(archive);
  let mut manifest: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();

  manifest["signature"] = signature.map_or_else(String::new, signed).into();
  manifest["signatures"] = further.iter().map(|&seed| signed(seed)).collect::<Vec<_>>().into();
  std::fs::write(&path, manifest.to_string()).unwrap();
  checked(archive, signing, env).is_ok()
}

#[test]
fn a_manifest_holds_where_any_of_its_signatures_holds_against_any_accepted_key() {
  let temp = tempfile::tempdir().unwrap();
  let archive = packed(temp.path());
  let env = Env::new();
  let (old, new) = (public(1), public(2));
  let both = accepting(&new, &[&old]);

  assert!(held(&archive, Some(1), &[], &both, &env));
  assert!(held(&archive, Some(2), &[], &both, &env));
  assert!(held(&archive, None, &[2], &both, &env));
  assert!(!held(&archive, Some(3), &[3], &both, &env));
  // Signed by both, it holds for one who knows either key alone.
  assert!(held(&archive, Some(1), &[2], &accepting(&old, &[]), &env));
  assert!(held(&archive, Some(1), &[2], &accepting(&new, &[]), &env));
  // A key taken off the list holds nothing.
  assert!(!held(&archive, Some(1), &[], &accepting(&new, &[]), &env));
}

#[test]
fn a_key_or_signature_that_does_not_read_lets_nothing_through() {
  let temp = tempfile::tempdir().unwrap();
  let archive = packed(temp.path());
  let broken = accepting("not a key", &["c2hvcnQ="]);
  let mut env = Env::new();

  assert!(!held(&archive, Some(1), &[], &broken, &env));
  assert!(held(&archive, Some(1), &[], &accepting("not a key", &[&public(1)]), &env));

  // A signature that stands but does not read is no unsigned artifact, even where unsigned ones are allowed.
  env.insert(ARTIFACTS.signing.allow_unsigned.clone(), "1".to_owned());

  let path = manifest_of(&archive);
  let mut manifest: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();

  manifest["signature"] = "not a signature".into();
  manifest["signatures"] = serde_json::Value::Null;
  std::fs::write(&path, manifest.to_string()).unwrap();
  assert!(checked(&archive, &accepting(&public(1), &[]), &env).is_err());
}

#[test]
fn every_key_the_policy_names_reads_as_a_public_key() {
  let signing = &ARTIFACTS.signing;

  for (at, text) in std::iter::once(&signing.public_key).chain(&signing.accepted_keys).enumerate() {
    let read = base64::engine::general_purpose::STANDARD
      .decode(text)
      .ok()
      .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
      .is_some_and(|bytes| VerifyingKey::from_bytes(&bytes).is_ok());

    assert!(read, "the policy's key number {at} does not read");
  }
}
