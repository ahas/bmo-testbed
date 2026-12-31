//! The `runner-packages` verb (docs/boundary.md, 「`runner-packages`」): the distribution packages giving the
//! programs of a plan a runner lacks, read off the distribution's command index, and those the repository
//! names.

use std::path::Path;

use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::verb::REFUSED_EXIT_CODE;
use bmo_testbed_suite::crates::missing_programs;
use deb822_fast::Deb822;

use crate::runner::{read_declaration, read_plan};
use crate::words::RunnerPackagesArgs;

/// `runner-packages`: the packages one a line; 2 where the plan or the index does not read.
pub(crate) fn runner_packages(args: &RunnerPackagesArgs) -> u8 {
  let said = &RUNNERS.words;
  let plan = match read_plan(&args.plan) {
    Ok(plan) => plan,
    Err(why) => {
      eprintln!("{}", fill_shown(&said.unread_plan, &[("path", &args.plan.display()), ("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };
  let index = match read_index(&args.index) {
    Ok(index) => index,
    Err(why) => {
      eprintln!("{}", fill_shown(&said.unread_index, &[("path", &args.index.display()), ("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };

  let declared = match read_declaration(&args.declaration) {
    Ok(declaration) => declaration.test.packages,
    Err(why) => {
      eprintln!("{why}");
      return REFUSED_EXIT_CODE;
    }
  };
  let mut packages = packages(&missing_programs(&plan.programs), &index);

  for package in &declared {
    if !packages.contains(&package.as_str()) {
      packages.push(package);
    }
  }

  for package in packages {
    println!("{package}");
  }

  0
}

pub(crate) fn read_index(path: &Path) -> Result<Deb822, String> {
  let text = std::fs::read_to_string(path).map_err(|why| why.to_string())?;

  text.parse().map_err(|why: deb822_fast::Error| why.to_string())
}

// Only names the index holds are answered: a program's name is compared and never passed on.
fn packages<'index>(programs: &[String], index: &'index Deb822) -> Vec<&'index str> {
  let mut packages = Vec::new();

  for program in programs {
    let giving: Vec<&str> = index
      .iter()
      .filter(|paragraph| {
        paragraph
          .get("commands")
          .is_some_and(|commands| commands.split(',').any(|one| one.trim() == program))
      })
      .filter_map(|paragraph| paragraph.get("name"))
      .collect();
    let chosen = giving.iter().find(|name| **name == program).or_else(|| giving.first());

    if let Some(&chosen) = chosen
      && !packages.contains(&chosen)
    {
      packages.push(chosen);
    }
  }

  packages
}
