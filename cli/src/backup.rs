//! `backup` (docs/boundary.md, 「The verbs」; docs/backup.md): the settings read from the data root, one run
//! of each word at a time, and an event where any step failed, its failures written at the journal's error
//! priority. The runs themselves are the backup crate's; this is the verb's side.

use std::os::fd::AsFd as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use bmo_testbed_backup::drill::drill;
use bmo_testbed_backup::media::media;
use bmo_testbed_backup::outcome::{Outcome, Voice};
use bmo_testbed_backup::policy::BACKUP;
use bmo_testbed_backup::rotation::{Rotation, rotate};
use bmo_testbed_backup::settings::{Plan, settings_path};
use bmo_testbed_backup::snapshot::{media_names, snapshot};
use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::policy::{fill_marks, fill_shown};
use bmo_testbed_core::queue::{HeldLock, LockWait, take_lock};
use bmo_testbed_core::turn::{Env, NOT_RUN_EXIT_CODE, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root, home_of};
use bmo_testbed_deploy::remove::remove_tree;

use crate::drill_watch::watch;
use crate::words::{BackupDrillArgs, BackupWord};

/// `backup <word>`: 0 where every step passed, and where no settings file stands at all, the machine
/// being set to back up nothing, 1 where any failed, 2 where the settings file does not read, 75 where
/// another run of the same word holds its lock.
pub fn backup(word: &BackupWord) -> u8 {
  let words = &BACKUP.words;
  let env = process_env();
  let root = data_root();
  let path = settings_path(&root);
  let mut say = Printed {
    journal: output_is_journal(env.get("JOURNAL_STREAM").map(String::as_str)),
  };

  // No settings file standing is the machine set to back up nothing: said once, and the run ends well.
  if !path.exists() {
    say.line(&fill_shown(&words.no_settings, &[("path", &path.display())]));
    return 0;
  }

  let home = match home_of(&env) {
    Ok(home) => home,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let plan = match Plan::read(&path, &home) {
    Ok(plan) => plan,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  match word {
    BackupWord::Drill(args) if args.clear => clear(&plan, &root),
    // The watching run holds the lock for its worker.
    BackupWord::Drill(args) if args.worker => {
      let outcome = drill(&plan, chrono::Local::now(), &mut say);

      reported(word, &outcome, &env, &mut say)
    }
    _ => locked(word, &plan, &env, &root, &mut say),
  }
}

// The lock of a word, taken without waiting; the prune takes the snapshot's, since a snapshot ends with the
// same rotation.
fn lock_of(word: &BackupWord, root: &Path) -> Option<HeldLock> {
  let (holder, lock) = holder_of(word);
  let wait = LockWait {
    holder: holder.clone(),
    ..LockWait::default()
  };
  let _ = std::fs::create_dir_all(root.join("locks"));

  take_lock(&root.join("locks").join(lock), 0.0, wait)
}

fn holder_of(word: &BackupWord) -> (&'static String, &'static str) {
  let words = &BACKUP.words;

  match word {
    BackupWord::Snapshot | BackupWord::Prune(_) => (&words.snapshot_holder, "backup-snapshot.lock"),
    BackupWord::Media => (&words.media_holder, "backup-media.lock"),
    BackupWord::Drill(_) => (&words.drill_holder, "backup-drill.lock"),
  }
}

// What a drill left removed, where none runs.
fn clear(plan: &Plan, root: &Path) -> u8 {
  let word = BackupWord::Drill(BackupDrillArgs {
    clear: true,
    worker: false,
  });
  let Some(_held) = lock_of(&word, root) else {
    return 0;
  };

  match remove_tree(&plan.staging.join(&BACKUP.names.drill), &plan.root) {
    Ok(()) => 0,
    Err(why) => {
      eprintln!("{why}");
      1
    }
  }
}

// A run of a word under its lock, its failures reported.
fn locked(word: &BackupWord, plan: &Plan, env: &Env, root: &Path, say: &mut Printed) -> u8 {
  let Some(_held) = lock_of(word, root) else {
    eprintln!("{}", fill_marks(&BACKUP.words.locked, &[("holder", holder_of(word).0)]));
    return NOT_RUN_EXIT_CODE;
  };
  let now = chrono::Local::now();
  let outcome: Outcome = match word {
    BackupWord::Snapshot => snapshot(plan, now, say),
    BackupWord::Media => media(plan, say),
    BackupWord::Drill(_) => return watched(word, plan, env, root, say),
    BackupWord::Prune(args) => {
      let media = media_names(plan);

      rotate(plan, &Rotation::of(plan, now.date_naive(), &media), args.dry_run, say)
    }
  };

  reported(word, &outcome, env, say)
}

// The drill run as a worker and watched; one that ended without its verdict is reported here, and whatever
// it left is removed.
fn watched(word: &BackupWord, plan: &Plan, env: &Env, root: &Path, say: &mut Printed) -> u8 {
  let ended = watch(plan, env, root, say);
  let dir = plan.staging.join(&BACKUP.names.drill);
  let removed = remove_tree(&dir, &plan.root);
  let mut outcome = Outcome::default();
  // The worker reports its own verdict, which its exit code says.
  let (why, verdict) = match ended {
    Ok(status) => match status.code() {
      Some(code @ (0 | 1)) => (None, u8::from(code == 1)),
      _ => (Some(fill_shown(&BACKUP.words.drill_worker_ended, &[("how", &status)])), 1),
    },
    Err(why) => (Some(why), 1),
  };

  if let Some(why) = why {
    say.failure(&why);
    outcome.fail("worker", "", why);
  }

  if let Err(why) = removed {
    say.failure(&why);
    outcome.fail("remove", &dir.display().to_string(), why);
  }

  if outcome.passed() {
    return verdict;
  }

  reported(word, &outcome, env, say)
}

// 0 where every step passed; otherwise 1, with the word's event sent.
fn reported(word: &BackupWord, outcome: &Outcome, env: &Env, say: &mut Printed) -> u8 {
  let words = &BACKUP.words;

  if outcome.passed() {
    return 0;
  }

  let (event, summary, verb) = match word {
    BackupWord::Drill(_) => ("restore-drill-failed", &words.drill_failed_summary, "drill"),
    BackupWord::Snapshot => ("data-backup-failed", &words.failed_summary, "snapshot"),
    BackupWord::Media => ("data-backup-failed", &words.failed_summary, "media"),
    BackupWord::Prune(_) => ("data-backup-failed", &words.failed_summary, "prune"),
  };
  let repo = std::env::current_dir().ok().and_then(|cwd| Repository::read(&cwd).ok());
  let summary = fill_marks(summary, &[("count", &outcome.failed.len().to_string())]);

  say.failure(&fill_marks(&words.failed_event, &[("event", event), ("summary", &summary)]));
  Hook::of(repo.as_ref(), env).send(&Event {
    name: event,
    commit: None,
    summary,
    detail: outcome.detail(verb),
  });

  1
}

/// The journal's error priority, as the prefix a line written to it carries (`sd-daemon(3)`).
const ERROR_PRIORITY: &str = "<3>";

/// The verb's voice: every line to standard output, a failure's at the journal's error priority where the
/// output is the journal.
pub struct Printed {
  pub journal: bool,
}

impl Voice for Printed {
  fn line(&mut self, line: &str) {
    println!("{line}");
  }

  fn failure(&mut self, line: &str) {
    println!("{}", failure_lines(line, self.journal));
  }
}

/// A failure as it is written: each of its lines carrying the error priority where the output is the
/// journal, which reads a prefix on every line it is handed, and as it is otherwise.
pub fn failure_lines(line: &str, journal: bool) -> String {
  if !journal {
    return line.to_owned();
  }

  line.lines().map(|one| format!("{ERROR_PRIORITY}{one}")).collect::<Vec<_>>().join("\n")
}

/// Whether standard output is the journal: the service manager names the device and inode of the stream it
/// connected in `JOURNAL_STREAM`, which standard output is where its own are the same (`systemd.exec(5)`).
/// The value is two decimal numbers joined by a colon, read as such.
pub fn output_is_journal(stream: Option<&str>) -> bool {
  let Some((device, inode)) = stream.and_then(|named| named.split_once(':')) else {
    return false;
  };
  let Ok(own) = std::io::stdout().as_fd().try_clone_to_owned() else {
    return false;
  };
  let Ok(meta) = std::fs::File::from(own).metadata() else {
    return false;
  };

  device.parse() == Ok(meta.dev()) && inode.parse() == Ok(meta.ino())
}
