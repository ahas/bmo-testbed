//! `install` and `upgrade` (docs/install.md): the words read into what the run is asked, the run made against this
//! machine, and each step's line printed as it comes.

use std::path::PathBuf;

use bmo_testbed_core::account::account_name;
use bmo_testbed_core::policy::install::INSTALL;
use bmo_testbed_core::turn::process_env;
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root, home};
use bmo_testbed_install::run::find_index;
use bmo_testbed_install::{Ask, Host, Install, Line, Mode, Services, exit_code};
use bmo_testbed_suite::dependents::registry_path;

use crate::words::{ExtensionArgs, InstallArgs, UpgradeArgs};

/// Where a package lays its guided install (docs/artifacts.md, 「The guided install」).
const GUIDED: &str = "/usr/lib/bmo/bmo-install";

pub fn extension(args: &ExtensionArgs) -> u8 {
  let words: Vec<&str> =
    std::iter::once("--extension").chain(args.words.iter().map(String::as_str)).collect();

  guided(&words, &INSTALL.refusal.no_package)
}

// The package's guided install run with the words; refused with `absent` where no package stands.
fn guided(words: &[&str], absent: &str) -> u8 {
  if !std::path::Path::new(GUIDED).is_file() {
    eprintln!("{absent}");
    return 2;
  }

  match std::process::Command::new(GUIDED).args(words).status() {
    Ok(status) => u8::try_from(status.code().unwrap_or(1)).unwrap_or(1),
    Err(why) => {
      eprintln!("{GUIDED}: {why}");
      1
    }
  }
}

pub fn install(args: &InstallArgs) -> u8 {
  // Named with no mode, the install is a person's: the package's guided install where one stands.
  if args.preset.is_none()
    && args.add.is_none()
    && args.later.is_none()
    && args.set.is_none()
    && args.rotate.is_none()
    && args.hold.is_none()
    && args.unhold.is_none()
    && !args.status
  {
    let words: &[&str] = if args.nightly { &["--nightly"] } else { &[] };

    return guided(words, &INSTALL.refusal.words);
  }

  let mode = match (&args.preset, &args.add, &args.set) {
    (Some(name), _, _) => Mode::Preset {
      name: name.clone(),
      with: args.with.clone(),
    },
    (None, Some(repository), _) => Mode::Add(repository.clone()),
    (None, None, Some(input)) => Mode::Set(input.clone()),
    (None, None, None) if args.later.is_some() => Mode::Later(args.later.clone().unwrap_or_default()),
    (None, None, None) => match (&args.rotate, &args.hold, &args.unhold) {
      (Some(token), _, _) => Mode::Rotate(token.clone()),
      (None, Some(repository), _) => Mode::Hold {
        repository: repository.clone(),
        held: true,
      },
      (None, None, Some(repository)) => Mode::Hold {
        repository: repository.clone(),
        held: false,
      },
      (None, None, None) => Mode::Status,
    },
  };
  let (home, user, cwd) = match standing() {
    Ok(standing) => standing,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let prefix = args.prefix.clone().unwrap_or_else(|| home.join(".local/share"));
  let services = Services::named(
    [args.postgres_host.clone(), args.postgres_port.clone(), args.valkey.clone()],
    |name| std::env::var(name).ok(),
  );
  let data_root = args.data_root.clone().unwrap_or_else(data_root);
  let checkouts = match registry_path(&data_root, &process_env()) {
    Ok(checkouts) => checkouts,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let mut ask = Ask {
    mode,
    index: args.index.clone(),
    data_root,
    home,
    user,
    dry_run: args.dry_run,
    cwd,
    prefix,
    services: services.clone(),
    checkouts,
    artifacts: args.from.clone(),
  };

  // Outside an index, an install made from a channel is still reached through the channel it came from, so the
  // commands its lines name work from any folder.
  if ask.artifacts.is_none() && find_index(&ask).is_none() {
    ask.artifacts = kept_channel(&ask.data_root, args.nightly);
  }

  let host = Host::new(&services.postgres_host, &services.postgres_port);
  let mut say = |line: &Line| println!("{}", line.json());
  let outcome = Install::new(ask, &host, &mut say).run();

  if let bmo_testbed_install::run::Outcome::Refused(why) = &outcome {
    eprintln!("{why}");
  }

  exit_code(&outcome)
}

/// `upgrade` (docs/install.md, 「Upgrading: `upgrade`」): the install the data root holds moved forward, on the
/// install's own places, where the services reach their servers as the install left them.
pub fn upgrade(args: &UpgradeArgs) -> u8 {
  let (home, user, cwd) = match standing() {
    Ok(standing) => standing,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let prefix = args.prefix.clone().unwrap_or_else(|| home.join(".local/share"));
  let services = Services::default();
  let data_root = args.data_root.clone().unwrap_or_else(data_root);
  let kept_root = data_root.clone();
  let checkouts = match registry_path(&data_root, &process_env()) {
    Ok(checkouts) => checkouts,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let ask = Ask {
    mode: Mode::Upgrade {
      nightly: args.nightly,
    },
    index: args.index.clone(),
    data_root,
    home,
    user,
    dry_run: args.dry_run,
    cwd,
    prefix,
    services: services.clone(),
    checkouts,
    artifacts: args.from.clone().or_else(|| kept_channel(&kept_root, args.nightly)),
  };
  let host = Host::new(&services.postgres_host, &services.postgres_port);
  let mut say = |line: &Line| println!("{}", line.json());
  let outcome = Install::new(ask, &host, &mut say).run();

  if let bmo_testbed_install::run::Outcome::Refused(why) = &outcome {
    eprintln!("{why}");
  }

  exit_code(&outcome)
}

// The artifact channel an install from a package came from, kept by the guided install under the data root, the
// nightly one of the same host where `--nightly` is named; none for an install from source.
fn kept_channel(data_root: &std::path::Path, nightly: bool) -> Option<String> {
  let kept = std::fs::read_to_string(data_root.join("install/channel")).ok()?;
  let kept = kept.trim().trim_end_matches('/');

  if !nightly {
    return Some(kept.to_owned());
  }

  let base = kept.rsplit_once('/').map_or(kept, |(base, _)| base);

  Some(format!("{base}/nightly"))
}

// Where an install stands: the account's home and name, and the directory the verb runs in; the line saying which
// of them nothing names.
fn standing() -> Result<(PathBuf, String, PathBuf), String> {
  let home = home()?;
  let user = account_name()?;
  let cwd = std::env::current_dir().map_err(|why| why.to_string())?;

  Ok((home, user, cwd))
}
