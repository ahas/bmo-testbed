//! The lock commit of `dependents --locks` in its repository's close line (docs/boundary.md, 「`dependents`」):
//! made on the commit of the closes ahead it can stand on, and pushed once it is first and the remote's main is
//! what it was made over.

use bmo_testbed_core::close_line::{CloseStand, LineOf, Notice, look_interval};
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::process::process_alive;
use bmo_testbed_core::queue::now_ms;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Env, harness_pid};

use crate::consumers::Pushed;

/// What making the commit over one base came to.
pub(crate) enum Made {
  /// A commit over it, and what is said once it is pushed.
  Commit { commit: String, pushed: Pushed },
  /// Nothing to push over it, and what that comes to where it is main's.
  Ends(Pushed),
}

// The commit, if one was needed, made over `base`; `behind` where a close stood ahead as it was made.
struct Built {
  base: String,
  behind: bool,
  commit: Option<(String, Pushed)>,
}

/// Stands in `line` and pushes what `make` commits over the base it is handed, with the checkout holding that
/// base where a close ahead does. A push main refused, or a main moved from outside the line, is made again up to
/// the policy's attempts.
pub(crate) fn push_in_line(
  line: LineOf,
  env: &Env,
  stop: &Stop,
  say: &dyn Fn(&str),
  main: &MainBranch<'_>,
  mut make: impl FnMut(&str, Option<&str>) -> Result<Made, String>,
) -> Result<Pushed, String> {
  let words = &DEPENDENTS.locks;
  let job = harness_pid(env);
  let came = now_ms();
  let mut notice = Notice::every(None);
  let mut stand = CloseStand::follow(&[line], env, Some(false));
  let mut built: Option<Built> = None;
  let mut attempts = 0;

  loop {
    if stop.raised() || job.is_some_and(|job| !process_alive(job)) {
      return Ok(Pushed::NotRun);
    }

    if let Some(made) = built.take_if(|_| stand.try_hold()) {
      main.fetch()?;

      if main.published_head()? == made.base {
        // With nothing to push over a commit that has landed, main is looked at again.
        let Some((commit, pushed)) = made.commit else { continue };
        let Err(why) = main.push(&commit) else { return Ok(pushed) };

        attempts += 1;
        // A push no other commit got ahead of would be refused again.
        if attempts >= words.attempts || main.fetch().is_err() || main.published_head()? == made.base {
          return Ok(Pushed::Left(why));
        }
      // A close ahead that landed moved main as the line allows.
      } else if !made.behind {
        attempts += 1;

        if attempts >= words.attempts {
          return Ok(Pushed::Left(words.moved.clone()));
        }
      }

      continue;
    }

    let onto = stand.onto(0).filter(|onto| match &built {
      None => true,
      Some(made) => onto.commit.as_ref().is_some_and(|commit| *commit != made.base),
    });

    if let Some(onto) = onto {
      let ahead = onto.commit.is_some();
      let behind = stand.behind();
      let base = match &onto.commit {
        Some(commit) => commit.clone(),
        None => {
          main.fetch()?;
          main.published_head()?
        }
      };
      let commit = match make(&base, onto.from.as_deref()) {
        Ok(Made::Commit { commit, pushed }) => Some((commit, pushed)),
        Ok(Made::Ends(Pushed::NotRun)) => return Ok(Pushed::NotRun),
        Ok(Made::Ends(ends)) if !ahead => return Ok(ends),
        // The close ahead may give up, so nothing is settled over its commit.
        Ok(Made::Ends(_)) => None,
        // The close ahead left while its commit was read.
        Err(_) if ahead && stand.onto(0).is_none_or(|now| now.commit != onto.commit) => continue,
        Err(why) => return Err(why),
      };

      stand.stands(0, commit.as_ref().map_or_else(|| base.clone(), |(commit, _)| commit.clone()));
      stand.checked();
      built = Some(Built {
        base,
        behind,
        commit,
      });
      continue;
    }

    if notice.due() {
      say(&stand.waiting_words(came));
    }

    std::thread::sleep(look_interval());
  }
}
