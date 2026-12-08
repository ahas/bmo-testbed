//! `install` and `upgrade` (docs/install.md): the words read into what the run is asked, the run made against this
//! machine, and each step's line printed as it comes.

use std::path::PathBuf;

use bmo_testbed_core::account::account_name;
use bmo_testbed_core::turn::process_env;
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root, home};
use bmo_testbed_install::{Ask, Host, Install, Line, Mode, Services, exit_code};
use bmo_testbed_suite::dependents::registry_path;

use crate::words::{InstallArgs, UpgradeArgs};

/// Where a package lays its guided install (docs/artifacts.md, 「The guided install」).
const GUIDED: &str = "/usr/lib/bmo/bmo-install";

pub fn install(args: &InstallArgs) -> u8 {
  // Named with no mode, the install is a person's: the package's guided install where one stands.
  if args.preset.is_none()
    && args.add.is_none()
    && args.set.is_none()
    && args.rotate.is_none()
    && args.hold.is_none()
    && args.unhold.is_none()
    && !args.status
  {
    if !std::path::Path::new(GUIDED).is_file() {
      eprintln!("{}", bmo_testbed_core::policy::install::INSTALL.refusal.words);
      return 2;
    }

    let mut guided = std::process::Command::new(GUIDED);

    if args.nightly {
      guided.arg("--nightly");
    }

    return match guided.status() {
      Ok(status) => u8::try_from(status.code().unwrap_or(1)).unwrap_or(1),
      Err(why) => {
        eprintln!("{GUIDED}: {why}");
        1
      }
    };
  }

  let mode = match (&args.preset, &args.add, &args.set) {
    (Some(name), _, _) => Mode::Preset {
      name: name.clone(),
      with: args.with.clone(),
    },
    (None, Some(repository), _) => Mode::Add(repository.clone()),
    (None, None, Some(input)) => Mode::Set(input.clone()),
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
  let named = |given: &Option<String>, variable: &str, default: String| {
    given
      .clone()
      .or_else(|| std::env::var(variable).ok().filter(|value| !value.is_empty()))
      .unwrap_or(default)
  };
  let defaults = Services::default();
  let services = Services {
    postgres_host: named(&args.postgres_host, "PGHOST", defaults.postgres_host),
    postgres_port: named(&args.postgres_port, "PGPORT", defaults.postgres_port),
    valkey: named(&args.valkey, "BMO_INSTALL_VALKEY", defaults.valkey),
  };
  let data_root = args.data_root.clone().unwrap_or_else(data_root);
  let checkouts = match registry_path(&data_root, &process_env()) {
    Ok(checkouts) => checkouts,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let ask = Ask {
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
