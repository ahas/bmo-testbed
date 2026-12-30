//! The absent settings files of one repository being put live by a deployment (docs/install.md, 「A settings file
//! that is absent」), from the declarations as their texts.

use std::path::PathBuf;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::install::INSTALL;

use crate::declaration::InstallDeclaration;
use crate::missing::{Coming, Judged, Reach, Site, Verdict, judge, lay};

/// The repository's declarations and every other live one.
pub struct Release<'a> {
  pub name: &'a str,
  pub declared: &'a str,
  pub live: Option<&'a str>,
  /// Each other live release's name, and its declaration or why it could not be read.
  pub others: &'a [(String, Result<String, String>)],
}

/// What a deployment hears of its settings files.
#[derive(Debug, Default)]
pub struct Settled {
  /// Why the deployment may not go on.
  pub refused: Vec<String>,
  pub warnings: Vec<String>,
  /// The files a writing would make stand, where nothing was written.
  pub stands: Vec<PathBuf>,
  /// The files written and made.
  pub written: Vec<PathBuf>,
}

/// The files of the release judged, and with `write` written.
pub fn settle(site: &Site, release: &Release, write: bool) -> Result<Settled, String> {
  let mut settled = Settled::default();
  let unread =
    |name: &str, why: &str| fill_marks(&INSTALL.detail.declaration_unread, &[("name", name), ("why", why)]);
  let declared = match InstallDeclaration::parse(release.declared) {
    Ok(declared) => declared,
    Err(why) => {
      settled.refused.push(unread(release.name, &why));
      return Ok(settled);
    }
  };
  let live = match release.live.map(InstallDeclaration::parse).transpose() {
    Ok(live) => live,
    Err(why) => {
      settled.warnings.push(fill_marks(&INSTALL.missing.live_unread, &[("why", &why)]));
      return Ok(settled);
    }
  };
  let mut others = Vec::new();
  let mut broken = Vec::new();

  for (name, text) in release.others {
    match text.as_ref().map_err(String::clone).and_then(|text| InstallDeclaration::parse(text)) {
      Ok(declaration) => others.push(declaration),
      Err(why) => broken.push(unread(name, &why)),
    }
  }

  let coming = [Coming {
    declared: &declared,
    live: live.as_ref(),
  }];
  let others: Vec<&InstallDeclaration> = others.iter().collect();
  let judged = judge(site, &coming, &others, Reach::New)?;

  // A name another release declares would read as undeclared, and a `?` mark would empty it.
  // An old file is only warned of, so it refuses nothing here either.
  if !broken.is_empty() && !judged.files.is_empty() {
    let why = broken.join("; ");
    let said = fill_marks(&INSTALL.missing.others_unread, &[("why", &why)]);

    if judged.files.iter().all(|one| matches!(one.verdict, Verdict::Old(_))) {
      settled.warnings.push(said);
    } else {
      settled.refused.push(said);
    }

    return Ok(settled);
  }

  let files = if write {
    let laid = lay(site, &coming, &others, Reach::New)?;

    settled.written = laid.written.into_iter().chain(laid.tokens).collect();
    laid.judged
  } else {
    let fills = judged.files.iter().filter(|one| one.verdict == Verdict::Fill);

    settled.stands = fills.map(|one| one.file.clone()).chain(judged.tokens).collect();
    judged.files
  };
  let (refused, warned): (Vec<&Judged>, Vec<&Judged>) =
    files.iter().partition(|one| matches!(one.verdict, Verdict::Unknown(_)));

  settled.refused = refused.into_iter().filter_map(Judged::said).collect();
  settled.warnings = warned.into_iter().filter_map(Judged::said).collect();
  Ok(settled)
}
