//! `step`: one step of a change check that waits for a lane's turn, run at the checkout's top as the check runs
//! it, on whichever machine has a seat for it first (docs/boundary.md, 「`step`」).

use bmo_testbed_core::placement::{PlaceAsk, runs_here};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::short_run::Invocation;
use bmo_testbed_core::stop::Stop;
use bmo_testbed_core::turn::{Env, Lane, NOT_RUN_EXIT_CODE, Race, process_env, record_turn_times};
use bmo_testbed_suite::check::{DATABASE_VARIABLE, step_words};
use bmo_testbed_suite::crates::missing_programs;
use bmo_testbed_suite::static_check::{CheckStep, TimedRun, spawn_step_moving};
use bmo_testbed_suite::test_server::{test_postgres, test_server_settled};

use crate::placement_of;
use crate::words::{BINARY, StepArgs};

/// The step's output as it came, and its code; its wait for a turn and its run written for whoever times it.
pub fn step(args: StepArgs) -> u8 {
  let root = std::env::current_dir().unwrap_or_default();
  let lane = if args.narrow { Lane::Narrow } else { Lane::Wide };
  let mut env = process_env();

  env.extend(args.env.iter().cloned());

  let mut step = CheckStep {
    id: args.name.clone(),
    dir: args.dir.clone(),
    command: args.command.clone(),
    env: args.env.clone(),
    lane: Some(lane),
    heavy: true,
    retry_out_of_memory: args.retry_out_of_memory,
    watched: true,
    left_out: None,
    programs: args.programs.clone(),
  };

  // The words that run it elsewhere ask for the server there rather than name this machine's.
  if args.database {
    step.env.push((DATABASE_VARIABLE.to_owned(), String::new()));
  }

  let words: Vec<String> =
    std::iter::once(BINARY.to_owned()).chain(step_words(&step, &args.name, lane)).collect();
  let movable = !names_this_machine(&step, &env);
  let programs = step.programs.clone();
  let invocation = Invocation {
    words: step.command.clone(),
    dir: root.join(&step.dir),
    own_build: false,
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
  let elsewhere = if runs_here(&env) || !movable {
    here(&Race::default());
    None
  } else {
    let place = placement_of(&env, &root);

    if place.moves() || !missing_programs(&programs).is_empty() {
      let ask = PlaceAsk {
        command: &words,
        adapter: None,
        lane,
        programs: &programs,
        cwd: root.clone(),
        env: &env,
        turn: Some(&args.name),
        invocation: Some(&invocation),
        begun: None,
      };

      place.place_moving(&ask, &mut here)
    } else {
      here(&Race::default());
      None
    }
  };

  if let Some(there) = elsewhere {
    return there.code;
  }

  let Some(done) = done else { return NOT_RUN_EXIT_CODE };

  print!("{}", done.output);
  record_turn_times(&env, &args.name, lane, done.waited_seconds, done.ran_seconds);

  if let Some(signal) = done.signal {
    end_by(signal);
  }

  u8::try_from(done.code).unwrap_or(1)
}

// Whether a word or a variable's value names a path of this machine, which another could not read. A shell's
// line is read word by word, and one that does not read stays.
fn names_this_machine(step: &CheckStep, env: &Env) -> bool {
  let home = env.get("HOME").filter(|home| home.len() > 1);
  let words = match step.command.as_slice() {
    [shell, flag, line] if shell == "sh" && flag == "-c" => shlex::split(line),
    words => Some(words.to_vec()),
  };

  let Some(words) = words else {
    return true;
  };

  words
    .iter()
    .chain(step.env.iter().map(|(_, value)| value))
    .any(|word| absolute(word) || home.is_some_and(|home| word.contains(home.as_str())))
    || step.dir.is_absolute()
}

// Whether a word holds an absolute path, behind a redirection or a name too; every machine has its devices.
fn absolute(word: &str) -> bool {
  word
    .split(['=', '<', '>', ';', '|', '&', '('])
    .any(|part| part.starts_with('/') && !part.starts_with("/dev/"))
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
