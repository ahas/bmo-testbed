//! A held command that falls silent is ended as hung (docs/testbed.md, 「A holder whose command falls silent
//! lets go」): each test watches a command of its own with a silence of a fraction of a second, so it ends in
//! seconds.

use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::process::process_alive;
use bmo_testbed_core::silence::{HUNG_EXIT_CODE, Output, Silence, Watch, said_while_quiet};
use bmo_testbed_core::stop::Stop;

use crate::stand::{PATIENCE, TakenDown, retried, short, until};

// A shell line started with its output into `out`, heading a process group of its own where `grouped`, handed
// the watch's variable.
fn started(line: &str, out: &Path, watch: &Watch, grouped: bool) -> TakenDown {
  let file = std::fs::File::create(out).unwrap();
  let mut command = Command::new("sh");

  command
    .args(["-c", line])
    .envs(watch.variable())
    .stdin(Stdio::null())
    .stdout(file.try_clone().unwrap())
    .stderr(file);

  if grouped {
    command.process_group(0);
  }

  TakenDown(command.spawn().unwrap())
}

// The number a command wrote into `file` of the sleep it started, once that process stands as `sleep`.
fn sleeping(file: &Path) -> i64 {
  let mut pid = 0;

  until("the command's sleep", || {
    let written = std::fs::read_to_string(file).unwrap_or_default();

    written.ends_with('\n') && {
      pid = written.trim().parse().unwrap();
      std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|line| line.starts_with(b"sleep\0"))
    }
  });

  pid
}

fn nanos() -> u128 {
  SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
}

// The longest the command can have gone without a beat between `began` and `ended`: each beat is stamped before
// it is made, so the silence before it ends lies within two stamps' span.
fn longest_silence(began: u128, stamps: &Path, ended: u128) -> Duration {
  let mut moments = vec![began];

  moments.extend(
    std::fs::read_to_string(stamps)
      .unwrap_or_default()
      .lines()
      .filter_map(|line| line.parse::<u128>().ok()),
  );
  moments.push(ended);

  let longest = moments.windows(3).map(|span| span[2] - span[0]).max().unwrap_or(ended - began);

  Duration::from_nanos(u64::try_from(longest).unwrap())
}

// A command making `beat` every tenth of a second for three limits runs until it ends. It is tried again with a
// longer limit only where its own stamps show it went a limit without a beat.
fn keeps_beating(beat: &str, what: &str) {
  retried(short().limit, "a beat inside every silence limit", |limit| {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.log");
    let stamps = dir.path().join("stamps");
    let watch = Watch::new(Output::Files(vec![out.clone()]), Silence { limit, ..short() });
    let beats = limit.as_millis() * 3 / 100;
    let line = format!(
      "i=0; while [ $i -lt {beats} ]; do date +%s%N >> {}; {beat}; sleep 0.1; i=$((i+1)); done",
      stamps.display()
    );
    let started_at = Instant::now();
    let began = nanos();
    let mut child = started(&line, &out, &watch, true);
    let waited = watch.wait(&mut child.0, what);

    if waited.hung.is_some() && longest_silence(began, &stamps, nanos()) >= limit {
      return false;
    }

    assert_eq!((waited.code(), waited.hung), (Some(0), None));
    assert!(started_at.elapsed() > limit);
    true
  });
}

// "a command that writes nothing for the limit is ended as hung": it said one thing and went quiet; it ends with
// the hung code and the line naming it and what still stood under it, the sleep its shell waited on, its group and
// what it started gone with it, long before its sleep.
#[test]
fn a_command_that_writes_nothing_for_the_limit_is_ended_as_hung_with_everything_under_it() {
  let dir = tempfile::tempdir().unwrap();
  let out = dir.path().join("out.log");
  let left = dir.path().join("left");
  let watch = Watch::new(Output::Files(vec![out.clone()]), short());
  let mut child = started(
    &format!("echo once; sleep 600 & echo $! > {}; wait", left.display()),
    &out,
    &watch,
    true,
  );
  let slept = sleeping(&left);
  let waited = watch.wait(&mut child.0, "the stuck command");

  assert_eq!(waited.code(), Some(i32::from(HUNG_EXIT_CODE)));
  assert_eq!(
    waited.hung.as_deref(),
    Some(
      fill_marks(
        &LANES.silence.hung,
        &[
          ("command", "the stuck command"),
          ("output", &std::fs::canonicalize(&out).unwrap().to_string_lossy()),
          ("seconds", "0.4"),
          ("standing", &fill_marks(&LANES.silence.standing, &[("processes", "sleep 600")])),
        ],
      )
      .as_str()
    )
  );
  until("the sleep to be gone", || !process_alive(slept));
}

// "every process under it" is ended where the command heads no process group of its own.
#[test]
fn a_hung_command_heading_no_group_of_its_own_is_ended_with_every_process_under_it() {
  let dir = tempfile::tempdir().unwrap();
  let out = dir.path().join("out.log");
  let left = dir.path().join("left");
  let watch = Watch::new(Output::Files(vec![out.clone()]), short());
  let mut child = started(
    &format!("echo once; sleep 600 & echo $! > {}; wait", left.display()),
    &out,
    &watch,
    false,
  );
  let slept = sleeping(&left);
  let waited = watch.wait(&mut child.0, "the stuck command");

  assert_eq!(waited.code(), Some(i32::from(HUNG_EXIT_CODE)));
  until("the sleep to be gone", || !process_alive(slept));
}

// "its length alone never cuts it": a command that keeps writing past the limit runs until it ends.
#[test]
fn a_command_that_keeps_writing_past_the_limit_runs_until_it_ends() {
  keeps_beating("echo $i", "the busy command");
}

// "a command under it that is watched in turn speaks for it": a command writing nothing of its own but touching
// the file it was handed is not ended.
#[test]
fn a_touch_of_the_handed_file_counts_as_the_command_writing() {
  keeps_beating("touch \"$BMO_TESTBED_HEARD\"", "the quiet command");
}

// "a command that computes without a word is working": a command writing nothing, whose process under it spins
// past the limit until the test lets it end, is not ended, and ends on its own code.
#[test]
fn a_command_working_without_a_word_past_the_limit_runs_until_it_ends() {
  let dir = tempfile::tempdir().unwrap();
  let out = dir.path().join("out.log");
  let done = dir.path().join("done");
  let silence = Silence {
    limit: Duration::from_secs(2),
    ..short()
  };
  let watch = Watch::new(Output::Files(vec![out.clone()]), silence);
  let mut child = started(
    &format!("sh -c 'while [ ! -e {} ]; do :; done' & wait", done.display()),
    &out,
    &watch,
    true,
  );
  let waited = std::thread::scope(|scope| {
    scope.spawn(|| {
      std::thread::sleep(silence.limit * 3);
      std::fs::write(&done, "").unwrap();
    });
    watch.wait(&mut child.0, "the computing command")
  });

  assert_eq!((waited.code(), waited.hung), (Some(0), None));
}

// The first processor this process may run on.
fn a_processor() -> String {
  // SAFETY: an all-zero set is an empty one, which the call fills for this process within the size it is told.
  let mut allowed: libc::cpu_set_t = unsafe { std::mem::zeroed() };
  let read = unsafe { libc::sched_getaffinity(0, std::mem::size_of_val(&allowed), &raw mut allowed) };

  assert_eq!(read, 0, "{}", std::io::Error::last_os_error());

  (0..libc::CPU_SETSIZE as usize)
    // SAFETY: every number below the set's size stands inside it.
    .find(|&one| unsafe { libc::CPU_ISSET(one, &allowed) })
    .expect("a processor to run on")
    .to_string()
}

// Twenty processes spinning on one processor until the test takes them down.
fn crowd(processor: &str) -> Vec<TakenDown> {
  (0..20)
    .map(|_| {
      TakenDown(
        Command::new("taskset")
          .args(["-c", processor, "sh", "-c", "while :; do :; done"])
          .process_group(0)
          .spawn()
          .unwrap(),
      )
    })
    .collect()
}

// Whether every one of the crowd still spins, without which its processor was not crowded.
fn crowding(crowd: &mut [TakenDown]) -> bool {
  crowd.iter_mut().all(|one| one.0.try_wait().unwrap().is_none())
}

// "a process ready to run and given no processor is working": the command spins on one processor beside so many
// others that it gets far less than the working share of it, and is not ended.
#[test]
fn a_command_starved_of_the_processor_is_not_taken_for_a_silent_one() {
  let dir = tempfile::tempdir().unwrap();
  let out = dir.path().join("out.log");
  let done = dir.path().join("done");
  // A look as long as the limit, so one reading decides over a stretch in which the share is what it is.
  let silence = Silence {
    limit: Duration::from_secs(1),
    look: Duration::from_secs(1),
    ..short()
  };
  let watch = Watch::new(Output::Files(vec![out.clone()]), silence);
  let processor = a_processor();
  let mut crowd = crowd(&processor);
  let started_at = Instant::now();
  let mut child = started(
    &format!("taskset -c {processor} sh -c 'while [ ! -e {} ]; do :; done' & wait $!", done.display()),
    &out,
    &watch,
    true,
  );
  let waited = std::thread::scope(|scope| {
    scope.spawn(|| {
      std::thread::sleep(silence.limit * 3);
      std::fs::write(&done, "").unwrap();
    });
    watch.wait(&mut child.0, "the starved command")
  });

  assert!(crowding(&mut crowd), "the processor was not crowded");
  assert_eq!((waited.code(), waited.hung), (Some(0), None));
  assert!(started_at.elapsed() > silence.limit * 2, "the command did not run past the limit");
}

// "a process waiting on a child burns next to none, so a waiting command stays silent": counting the wait for a
// processor leaves a waiting command hung where its processor is crowded too.
#[test]
fn a_waiting_command_on_a_crowded_processor_is_still_ended_as_hung() {
  let dir = tempfile::tempdir().unwrap();
  let out = dir.path().join("out.log");
  let left = dir.path().join("left");
  let watch = Watch::new(Output::Files(vec![out.clone()]), short());
  let processor = a_processor();
  let mut crowd = crowd(&processor);
  let mut child = started(
    &format!("exec taskset -c {processor} sh -c 'sleep 600 & echo $! > {}; wait'", left.display()),
    &out,
    &watch,
    true,
  );
  let slept = sleeping(&left);
  let waited = watch.wait(&mut child.0, "the waiting command");

  assert!(crowding(&mut crowd), "the processor was not crowded");
  assert_eq!(waited.code(), Some(i32::from(HUNG_EXIT_CODE)), "{:?}", waited.hung);
  // Sent its kill, it ends once the crowded processor gives it a turn.
  until("what it waited on to end", || !process_alive(slept));
}

// "a command whose output is a terminal or a pipe is not watched": where any stream is not a regular file there
// is nothing to watch, and a command with nothing to watch is waited for until it ends.
#[test]
fn output_that_is_not_all_files_is_not_watched() {
  let dir = tempfile::tempdir().unwrap();
  let file = dir.path().join("out.log");

  std::fs::write(&file, "").unwrap();

  assert!(Output::files_only([file.clone(), file.clone()]).watched());
  assert!(!Output::files_only([file.clone(), PathBuf::from("/dev/null")]).watched());

  let watch = Watch::new(Output::files_only([PathBuf::from("/dev/null")]), short());
  let mut child = Command::new("sh").args(["-c", "sleep 1"]).stdout(Stdio::null()).spawn().unwrap();
  let waited = watch.wait(&mut child, "an unwatched command");

  assert!(watch.variable().is_none());
  assert_eq!((waited.code(), waited.hung), (Some(0), None));
}

// "every minute in which no byte of its output came over the connection, the caller says on standard error that
// it still runs there": a caller whose run's output keeps coming says nothing, and once it stops coming the line
// comes at the end of the next quiet stretch, naming how long the work has run.
#[test]
fn a_quiet_stretch_is_said_and_a_heard_one_is_not() {
  let heard = AtomicU64::new(0);
  let (tell, said) = std::sync::mpsc::channel::<u64>();
  let say = move |seconds: u64| {
    let _ = tell.send(seconds);
  };

  let every = Duration::from_millis(50);
  let started = Instant::now();
  // The output comes every millisecond across some four stretches; a line said meanwhile is right only where
  // the writer itself stalled for a stretch.
  let (early, longest_gap, once_quiet) = said_while_quiet(every, &heard, &say, || {
    let mut since = started;
    let mut longest_gap = Duration::ZERO;

    for _ in 0..200 {
      let before = Instant::now();

      heard.fetch_add(1, Ordering::Relaxed);
      longest_gap = longest_gap.max(since.elapsed());
      since = before;
      std::thread::sleep(Duration::from_millis(1));
    }

    let early: Vec<u64> = said.try_iter().collect();

    longest_gap = longest_gap.max(since.elapsed());

    (early, longest_gap, said.recv_timeout(PATIENCE).ok())
  });

  assert!(early.is_empty() || longest_gap >= every, "said {early:?} while the output came");

  let seconds = once_quiet.expect("the line comes once the output stops");

  assert!(seconds <= started.elapsed().as_secs(), "{seconds}s is longer than the work has run");
}

// A raised stop ends a watched command and what it started, with no silence limit anywhere near.
#[test]
fn a_raised_stop_ends_the_command_with_everything_under_it() {
  let dir = tempfile::tempdir().unwrap();
  let out = dir.path().join("out.log");
  let left = dir.path().join("left");
  let stop = Stop::default();
  let watch = Watch::new(Output::Files(Vec::new()), Silence::default()).stopped_by(&stop);
  let mut child = started(&format!("sleep 600 & echo $! > {}; wait", left.display()), &out, &watch, false);
  let slept = sleeping(&left);
  let waited = std::thread::scope(|scope| {
    scope.spawn(|| {
      std::thread::sleep(Duration::from_millis(200));
      stop.raise();
    });
    watch.wait(&mut child.0, "the stopped command")
  });

  assert!(waited.stopped);
  until("what the command started to be gone", || !process_alive(slept));
}
