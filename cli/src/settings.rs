//! The deployment's hand over a release's settings files, answered by the install crate over this machine.

use std::path::PathBuf;

use bmo_testbed_core::policy::install::FILE;
use bmo_testbed_core::turn::Env;
use bmo_testbed_core::verb::{data_root_of, home_of};
use bmo_testbed_deploy::live::live_releases;
use bmo_testbed_deploy::settings::{SettingsAsk, SettingsSaid};
use bmo_testbed_install::missing::Site;
use bmo_testbed_install::release::{Release, settle};
use bmo_testbed_install::run::INDEX_VARIABLE;
use bmo_testbed_install::{Host, Services};
use bmo_testbed_suite::dependents::registry_path;

pub fn release_settings(ask: &SettingsAsk<'_>) -> Result<SettingsSaid, String> {
  let env = ask.env;
  let data_root = data_root_of(env)?;
  let home = home_of(env)?;
  let services = Services::named([None, None, None], |name| env.get(name).cloned());
  let host = Host::new(&services.postgres_host, &services.postgres_port);
  let site = Site {
    checkouts: registry_path(&data_root, env)?,
    data_root,
    user: env.get("USER").cloned().unwrap_or_default(),
    prefix: home.join(".local/share"),
    home,
    services,
    index: env.get(INDEX_VARIABLE).filter(|index| !index.is_empty()).map(PathBuf::from),
    machine: &host,
  };
  let others = others(ask, env);
  let release = Release {
    name: ask.name,
    declared: ask.declared,
    live: ask.live,
    others: &others,
  };
  let settled = settle(&site, &release, ask.write)?;

  Ok(SettingsSaid {
    refused: settled.refused,
    warnings: settled.warnings,
    stands: settled.stands,
    written: settled.written,
  })
}

// Every other live release's install declaration, or why it could not be read.
fn others(ask: &SettingsAsk<'_>, env: &Env) -> Vec<(String, Result<String, String>)> {
  let mut unread = Vec::new();
  let live = live_releases(ask.checkouts, env, &mut |file, why| {
    unread.push((file.display().to_string(), Err(why.to_owned())));
  });

  live
    .into_iter()
    .filter(|release| release.tree != ask.deploy_dir)
    .filter_map(|release| match std::fs::read_to_string(release.tree.join(FILE)) {
      Ok(text) => Some((release.name, Ok(text))),
      Err(why) if why.kind() == std::io::ErrorKind::NotFound => None,
      Err(why) => Some((release.name, Err(why.to_string()))),
    })
    .chain(unread)
    .collect()
}
