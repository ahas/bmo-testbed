//! Whether the services the declared packages bring stand running on the runner (docs/boundary.md, 「`runner`」).

use std::path::Path;
use std::process::{Command, Stdio};

use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::runners::RUNNERS;

use crate::runner::read_declaration;

/// Every enabled system service of a `[test] packages` package stands active, a `oneshot` one and a template
/// aside; else the line naming the first that does not.
pub(crate) fn served(declaration: &Path) -> Result<(), String> {
  for package in read_declaration(declaration)?.test.packages {
    for service in services_of(&package)? {
      if down(&service)? {
        return Err(fill_shown(&RUNNERS.words.no_service, &[("service", &service)]));
      }
    }
  }

  Ok(())
}

// A name no installed package goes by, a virtual package's, lists nothing.
fn services_of(package: &str) -> Result<Vec<String>, String> {
  let listed = said("dpkg-query", &["-L", "--", package])?;

  Ok(
    listed
      .lines()
      .map(Path::new)
      .filter(|path| path.parent().is_some_and(|folder| folder.ends_with("systemd/system")))
      .filter_map(|path| path.file_name()?.to_str())
      .filter(|name| name.ends_with(".service") && !name.contains('@'))
      .map(str::to_owned)
      .collect(),
  )
}

fn down(service: &str) -> Result<bool, String> {
  let shown = said("systemctl", &["show", "--property=Type,UnitFileState,ActiveState", "--", service])?;
  let property = |name: &str| {
    shown
      .lines()
      .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
      .unwrap_or_default()
  };

  Ok(
    property("UnitFileState") == "enabled"
      && property("Type") != "oneshot"
      && property("ActiveState") != "active",
  )
}

fn said(program: &str, args: &[&str]) -> Result<String, String> {
  let done = Command::new(program)
    .args(args)
    .stdin(Stdio::null())
    .output()
    .map_err(|why| fill_shown(&RUNNERS.words.unstarted, &[("why", &format!("{program}: {why}"))]))?;

  Ok(String::from_utf8_lossy(&done.stdout).into_owned())
}
