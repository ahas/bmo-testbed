//! `step`: one step of a change check that waits for a lane's turn, run at the checkout's top as the check runs
//! it, on whichever machine has a seat for it first (docs/boundary.md, 「`step`」).

use bmo_testbed_core::placement::{PlaceAsk, kept_by_caller, runs_here};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::short_run::Invocation;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Lane, NOT_RUN_EXIT_CODE, Race, StaysKind, process_env, record_turn_times};
use bmo_testbed_core::witness::{Progress, TELL_VARIABLE, marker_line};
use bmo_testbed_suite::check::{DATABASE_VARIABLE, step_words};
use bmo_testbed_suite::crates::missing_programs;
use bmo_testbed_suite::own_binary::running_testbed;
use bmo_testbed_suite::static_check::{CheckStep, TimedRun, spawn_step_moving};
use bmo_testbed_suite::test_server::{test_postgres, test_server_settled};
use std::time::Instant;

use crate::placement::named_paths;
use crate::placement_of;
use crate::words::{BINARY, StepArgs};

/// The step's output as it came, and its code; its wait for a turn and its run written for whoever times it.
pub fn step(args: StepArgs) -> u8 {
  let root = std::env::current_dir().unwrap_or_default();
  let lane = if args.narrow { Lane::Narrow } else { Lane::Wide };
  let mut env = process_env();

  env.extend(args.env.iter().cloned());

  // The caller's asking to be told, which is no part of what the command is handed.
  let (asked, handed): (Vec<_>, Vec<_>) =
    args.env.iter().cloned().partition(|(name, _)| name == TELL_VARIABLE);
  let mut step = CheckStep {
    id: args.name.clone(),
    dir: args.dir.clone(),
    command: args.command.clone(),
    env: handed,
    lane: Some(lane),
    heavy: true,
    retry_out_of_memory: args.retry_out_of_memory,
    watched: true,
    left_out: None,
    programs: args.programs.clone(),
    heard: (!asked.is_empty())
      .then(|| Progress::new(|_, long_tests| eprintln!("{}", marker_line(None, &[], long_tests)))),
  };

  // The words that run it elsewhere ask for the server there rather than name this machine's.
  if args.database {
    step.env.push((DATABASE_VARIABLE.to_owned(), String::new()));
  }

  let place = (!runs_here(&env)).then(|| placement_of(&env, &root));
  let mut sent = step.clone();

  // A runner has a testbed of its own under this name, and so has a placed machine on the search path of its
  // run, so running ours names no path of this machine; a placed machine is relied on for it only where this
  // machine is left out.
  if place.as_ref().is_some_and(|place| place.sends_to_runners() || place.sends_every_step())
    && let Some(first) = sent.command.first_mut()
    && *first == running_testbed().to_string_lossy()
  {
    BINARY.clone_into(first);
  }

  let words: Vec<String> =
    std::iter::once(BINARY.to_owned()).chain(step_words(&sent, &args.name, lane)).collect();
  let programs = step.programs.clone();
  // The command stands last, where a shell's line is read from.
  let named: Vec<String> = std::iter::once(step.dir.to_string_lossy().into_owned())
    .chain(step.env.iter().map(|(_, value)| value.clone()))
    .chain(sent.command.iter().cloned())
    .collect();
  let invocation = Invocation {
    words: step.command.clone(),
    dir: root.join(&step.dir),
    own_build: false,
    stands_built: None,
  };
  let mut done: Option<TimedRun> = None;
  let mut here = |race: &Race| {
    if args.database {
      if let Err(why) = test_server_settled() {
        eprintln!("{}", fill_marks(&VERBS.check.server_down, &[("why", &why)]));
        return;
      }

      step.env.retain(|(name, _)| name != DATABASE_VARIABLE);
      step.env.push((DATABASE_VARIABLE.to_owned(), test_postgres()));
    }

    done = Some(spawn_step_moving(&root, &step, &Stop::default(), race));
  };
  let elsewhere = if let Some(place) = place {
    let wanted = place.moves() || !missing_programs(&programs).is_empty();
    let held = wanted.then(|| named_paths::why_held(&named, &root, &env, place.as_ref())).flatten();

    if let Some(line) = &held {
      place.say_stays(StaysKind::AbsolutePath, line);
    }

    if wanted && held.is_none() {
      let ask = PlaceAsk {
        asked: Instant::now(),
        command: &words,
        adapter: None,
        lane,
        programs: &programs,
        cwd: root.clone(),
        env: &env,
        turn: Some(&args.name),
        invocation: Some(&invocation),
        begun: None,
        build: None,
      };

      place.place_moving(&ask, &mut here)
    } else {
      // Unwanted elsewhere only where something of this machine's keeps it: an order leaving it out moves every step.
      let why = if held.is_some() { StaysKind::AbsolutePath } else { StaysKind::LocalNeed };

      here(&place.kept_race(why));
      None
    }
  } else {
    let kept = kept_by_caller(&env).then(|| placement_of(&env, &root).kept_race(StaysKind::Caller));

    here(&kept.unwrap_or_default());
    None
  };

  if let Some(there) = elsewhere {
    return there.code;
  }

  let Some(done) = done else { return NOT_RUN_EXIT_CODE };

  print!("{}", done.output);
  record_turn_times(&env, &args.name, lane, done.waited_seconds, done.ran_seconds, None);

  if let Some(signal) = done.signal {
    end_by(signal);
  }

  u8::try_from(done.code).unwrap_or(1)
}

// This process ended by the signal that ended the step, so whoever runs the verb reads how the step ended.
fn end_by(signal: i32) {
  let _ = std::io::Write::flush(&mut std::io::stdout());

  // SAFETY: the signal's own disposition restored and the signal sent to this process alone.
  unsafe {
    libc::signal(signal, libc::SIG_DFL);
    libc::raise(signal);
  }
}
