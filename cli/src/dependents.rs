//! The `dependents` verb (docs/suite.md, 「The dependents of a major change」; docs/boundary.md, 「The
//! verbs」): the checkouts whose own declarations name this repository as an upstream, listed, and with `--run`
//! each consumer's suite run in turn through the suite runner. With `--locks` it commits the mended locks of a
//! landed change's consumers instead (`consumers`), and with `--build` it builds a consumer check another
//! machine planned (`consumers_there`).

use std::process::Stdio;

use bmo_testbed_core::declaration::Repository;
use bmo_testbed_core::placement::{PLACED_HERE, PLACED_VARIABLE};
use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::NOT_RUN_EXIT_CODE;
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_suite::consumers::Changed;
use bmo_testbed_suite::dependents::{FaultKind, consumers, registry_path};
use bmo_testbed_suite::own_binary::running_testbed;
use bmo_testbed_suite::run::{SuiteAsk, run};

use crate::check::{checkout_word, read_checkouts};
use crate::consumers::{ConsumerAsk, mend_consumers};
use crate::consumers_there;
use crate::own::called_from;
use crate::placement_of;
use crate::recorded::suite_record;
use crate::words::{BINARY, DependentsArgs};

/// What `dependents` came to: its exit code, how many consumers stood, how many failed or did not run, and the
/// one line a deployment puts beside them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DependentsEnded {
  pub code: u8,
  pub consumers: usize,
  pub failed: usize,
  pub unstarted: usize,
  pub line: String,
}

impl DependentsEnded {
  fn refused(line: String) -> Self {
    Self {
      code: REFUSED_EXIT_CODE,
      line,
      ..Self::default()
    }
  }
}

/// `dependents`: its code, and every line on standard output; a suite's own lines go to standard error as the
/// suite verb writes them.
pub fn dependents(args: &DependentsArgs) -> u8 {
  // Before the repository is read: the folder a build stands in holds clones, and is no repository.
  if let Some(plan) = &args.build {
    return consumers_there::build(plan);
  }

  if args.locks {
    return locks(&args.checkouts);
  }

  let repo = match crate::suite::repository() {
    Ok(repo) => repo,
    Err(code) => return code,
  };

  ended(&repo, args.run).code
}

// `dependents --locks`: the lines of what was pushed on standard output, progress on standard error.
fn locks(words: &[String]) -> u8 {
  let base = called_from();

  if let Some(word) = words.iter().find(|word| checkout_word(word, &base).1.is_none()) {
    eprintln!("{}", fill_marks(&DEPENDENTS.locks.no_since, &[("word", word)]));
    return REFUSED_EXIT_CODE;
  }

  let read = match read_checkouts(words, &base) {
    Ok(read) => read,
    Err(line) => {
      eprintln!("{line}");
      return REFUSED_EXIT_CODE;
    }
  };
  let changed: Vec<Changed> = read
    .into_iter()
    .map(|(repo, since)| Changed {
      name: repo.name(),
      head: since.clone(),
      base: since,
      checkout: repo.root,
    })
    .collect();
  let ended = mend_consumers(&ConsumerAsk {
    changed: &changed,
    data_root: &data_root(),
    env: &bmo_testbed_core::turn::process_env(),
    say: &|line| eprintln!("{line}"),
    stop: &Stop::default(),
  });

  ended.lines.iter().for_each(|line| println!("{line}"));
  ended.code
}

// What a consumer's suite came to, its log where the run here kept one.
struct SuiteCame {
  code: u8,
  log: Option<String>,
}

impl SuiteCame {
  // The suite run as the `suite` verb in the consumer's checkout, told its work may be placed though a unit
  // started it; its lines go to standard error, and it writes its own record.
  fn from_placed(consumer: &Repository) -> Self {
    let status = std::process::Command::new(running_testbed())
      .arg("suite")
      .current_dir(&consumer.root)
      .env(PLACED_VARIABLE, PLACED_HERE)
      .stdin(Stdio::null())
      .stdout(std::io::stderr())
      .status();
    let code = status.map_or_else(
      |why| {
        eprintln!("{why}");
        Some(NOT_RUN_EXIT_CODE)
      },
      |status| status.code().and_then(|code| u8::try_from(code).ok()),
    );

    Self {
      code: code.unwrap_or(1),
      log: None,
    }
  }
}

/// The verb's work in `repo`, so a deployment's gate asks the same one without reading the checkout again.
pub fn ended(repo: &Repository, run_suites: bool) -> DependentsEnded {
  let said = &DEPENDENTS.lines;
  let root = data_root();
  let env = bmo_testbed_core::turn::process_env();
  let registry = match registry_path(&root, &env) {
    Ok(registry) => registry,
    Err(why) => {
      eprintln!("{why}");

      return DependentsEnded::refused(why);
    }
  };
  let found = match consumers(repo, &registry, &env) {
    Ok(found) => found,
    Err(fault) => {
      let line = match fault.kind {
        FaultKind::Registry => {
          fill_marks(&said.unread, &[("path", &fault.path.to_string_lossy()), ("why", &fault.why)])
        }
        FaultKind::Declaration => {
          fill_marks(&said.declaration, &[("path", &fault.path.to_string_lossy()), ("why", &fault.why)])
        }
      };

      eprintln!("{line}");

      return DependentsEnded::refused(line);
    }
  };
  let count = found.len();

  if count == 0 {
    let line =
      fill_marks(&said.none, &[("registry", &registry.to_string_lossy()), ("repository", &repo.name())]);

    println!("{line}");

    return DependentsEnded {
      line,
      ..DependentsEnded::default()
    };
  }

  println!(
    "{}",
    fill_marks(&said.heading, &[("count", &count.to_string()), ("repository", &repo.name())])
  );

  for consumer in &found {
    println!(
      "{}",
      fill_marks(&said.entry, &[("name", &consumer.name()), ("root", &consumer.root.to_string_lossy())])
    );
  }

  if !run_suites {
    return DependentsEnded {
      consumers: count,
      ..DependentsEnded::default()
    };
  }

  let mut failed = 0;
  let mut unstarted = 0;

  for consumer in &found {
    let name = consumer.name();

    eprintln!(
      "{}",
      fill_marks(&said.running, &[("name", &name), ("root", &consumer.root.to_string_lossy())])
    );

    // A placement leaving this machine out takes the consumer's suite off it, unless a caller keeps the run here.
    let kept = env.get(PLACED_VARIABLE).is_some_and(|value| !value.is_empty() && value != PLACED_HERE);
    let ended = if !kept && placement_of(&env, &consumer.root).sends_every_step() {
      SuiteCame::from_placed(consumer)
    } else {
      let ask = SuiteAsk {
        record: Some(suite_record(&root, consumer, format!("{BINARY} dependents --run"))),
        ..SuiteAsk::default()
      };
      let ended = run(consumer, &ask);

      SuiteCame {
        code: ended.code,
        log: Some(ended.log.map_or_else(String::new, |log| log.to_string_lossy().into_owned())),
      }
    };

    if ended.code == 0 {
      println!("{}", fill_marks(&said.pass, &[("name", &name)]));
    } else if ended.code == NOT_RUN_EXIT_CODE {
      unstarted += 1;
      println!("{}", fill_marks(&said.unstarted, &[("name", &name), ("code", &ended.code.to_string())]));
    } else {
      failed += 1;
      let code = ended.code.to_string();
      let marks = [("name", name.as_str()), ("code", &code)];
      let line = match &ended.log {
        Some(log) => fill_marks(&said.fail, &[marks[0], marks[1], ("log", log)]),
        None => fill_marks(&said.fail_above, &marks),
      };

      println!("{line}");
    }
  }

  let (code, line) = if failed > 0 {
    (
      1,
      fill_marks(&said.failed_some, &[("failed", &failed.to_string()), ("count", &count.to_string())]),
    )
  } else if unstarted > 0 {
    (
      NOT_RUN_EXIT_CODE,
      fill_marks(
        &said.unstarted_some,
        &[("unstarted", &unstarted.to_string()), ("count", &count.to_string())],
      ),
    )
  } else {
    (0, fill_marks(&said.passed_all, &[("count", &count.to_string())]))
  };

  println!("{line}");

  DependentsEnded {
    code,
    consumers: count,
    failed,
    unstarted,
    line,
  }
}
