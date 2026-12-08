//! `pack` (docs/artifacts.md): the repository the verb runs in packed at a commit, each line it says printed as it
//! comes, the manifest printed last.

use std::path::PathBuf;

use bmo_testbed_deploy::pack::{PackAsk, pack as packed};
use bmo_testbed_suite::crates::checkout_target_dir;

use crate::words::PackArgs;

pub fn pack(args: &PackArgs) -> u8 {
  if let (Some(manifest), Some(key)) = (&args.sign, &args.key) {
    return match bmo_testbed_deploy::pack::sign_manifest(manifest, key) {
      Ok(_) => {
        println!("signed {}", manifest.display());
        0
      }
      Err(why) => {
        eprintln!("{why}");
        1
      }
    };
  }

  let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
  let home = match bmo_testbed_core::verb::home() {
    Ok(home) => home,
    Err(why) => {
      eprintln!("{why}");
      return bmo_testbed_core::verb::REFUSED_EXIT_CODE;
    }
  };
  let ask = PackAsk {
    target_dir: checkout_target_dir(&cwd).join("pack"),
    checkout: cwd.clone(),
    commit: args.commit.clone(),
    out: args.out.clone().unwrap_or(cwd),
    key: args.key.clone(),
    cache: home.join(".cache/bmo-pack"),
  };

  match packed(&ask, &|line| println!("{line}")) {
    Ok(done) => {
      println!("{}", serde_json::to_string(&done.manifest_json).unwrap_or_default());
      0
    }
    Err(why) => {
      eprintln!("{why}");
      1
    }
  }
}
