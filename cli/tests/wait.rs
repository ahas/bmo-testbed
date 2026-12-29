//! `wait` (docs/boundary.md, 「`wait`」): the one waiting device, each form run as a caller runs it. A
//! run of the record is waited out to its end and answered with that end's code; a bound that runs out
//! says what was still waited on and ends 75; the log form answers a line the file already holds at
//! once, and where none holds it reads lines new since the call, a file written anew under the same name
//! being read again from its top at every length; the process form reads `/proc`, a process gone when
//! the call begins answering at once; the agency form asks the service's own road, found in the
//! environment or the settings file the data root holds.

use std::cmp::Ordering;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use bmo_testbed_cli::wait::{Held, Look, Stamp};
use bmo_testbed_client::TestRunState;
use bmo_testbed_core::process::{end_tree, process_alive};
use bmo_testbed_core::run::{begun_line, begun_log};
use bmo_testbed_core::turn::read_queue;
use bmo_testbed_record::Record;

use crate::stand::{PATIENCE, Ran, ReadCloses, checkout, ended, finished, ran, testbed, until};

// The wide seat of one, so a second run stands in the line while the first holds it, and a wait can see
// a run that is standing.
fn occupied_seat(repo: &Path, data: &Path, seconds: &str) -> Child {
  let mut command = testbed(repo, data, &["run", "--", "sh", "-c", &format!("sleep {seconds}")]);

  command.env("BMO_TESTBED_SEATS", "1");
  std::os::unix::process::CommandExt::process_group(&mut command, 0);
  command.spawn().unwrap()
}

// The id of the newest run of this checkout that stands running, none where none stands.
fn running_id(data: &Path, checkout_root: &Path) -> Option<i64> {
  let record = Record::open(data).unwrap();
  let page = record
    .test_runs(&bmo_testbed_client::TestRunsQuery {
      checkout: Some(checkout_root.to_string_lossy().into_owned()),
      after: None,
      limit: Some(5),
    })
    .unwrap();

  page.items.into_iter().find(|one| one.state == TestRunState::Running).map(|one| one.id)
}

// The bound of a wait that is meant to answer, as `--timeout` takes it.
fn patience() -> String {
  PATIENCE.as_secs().to_string()
}

// The waiter's answer where `writing` runs only once the waiter stands in the file `read`: it has closed it
// after taking its place at its end, after the check of the lines it holds and after its first look for new
// ones, which comes after its first look for a writer.
fn answered_while_written(waiter: &mut Command, read: &Path, writing: &str, written_to: Stdio) -> Ran {
  let gate = tempfile::tempdir().unwrap();
  let go = gate.path().join("go");
  let mut closes = ReadCloses::of(read);
  // The writer gives up with the gate's folder, so a failing test leaves none behind.
  let script = format!(
    "while [ ! -e '{}' ] && [ -d '{}' ]; do sleep 0.02; done; {writing}",
    go.display(),
    gate.path().display()
  );
  let writer = Command::new("sh").arg("-c").arg(script).stdout(written_to).spawn().unwrap();
  let waiter = waiter.spawn().unwrap();

  closes.until_seen(3);
  std::fs::write(&go, "").unwrap();

  let answered = finished(waiter);

  ended_ok(writer);
  answered
}

// The last standard output line of a `--json` run of the binary.
fn json_last(printed: &Ran) -> serde_json::Value {
  let line = printed.out.lines().last().unwrap_or_default();

  serde_json::from_str(line).unwrap_or_else(|why| panic!("not a json line: {line}: {why}"))
}

// "a run of the record is waited out and answered with its end": the `run` verb's own testRunId, its log
// path absolute, its end line and code.
#[test]
fn a_run_of_the_record_ends_the_wait_with_its_code_and_its_log_path() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let printed = ran(&mut testbed(&repo, dir.path(), &["run", "--json", "--", "sh", "-c", "echo done"]));
  let id = json_last(&printed)["testRunId"].as_i64().expect("the run kept its test run");

  let waited = ran(&mut testbed(&repo, dir.path(), &["wait", "run", &id.to_string()]));

  assert_eq!(waited.code, 0, "{}", waited.out);
  assert!(waited.out.contains(&format!("wait: run {id} ended passed")), "{}", waited.out);
  assert!(waited.out.contains("exit code 0"), "{}", waited.out);
  assert!(
    waited.out.contains(&format!("log: {}", dir.path().join("testbed").display())),
    "the log path is absolute under the data root: {}",
    waited.out
  );

  // A run that failed ends the wait 1, and the record keeps its counts.
  let failed = ran(&mut testbed(&repo, dir.path(), &["run", "--json", "--", "sh", "-c", "exit 3"]));
  let id = json_last(&failed)["testRunId"].as_i64().expect("the run kept its test run");
  let waited = ran(&mut testbed(&repo, dir.path(), &["wait", "run", &id.to_string()]));

  assert_eq!(waited.code, 1, "{}", waited.out);
  assert!(waited.out.contains("ended failed"), "{}", waited.out);
}

// "a bound that runs out names what was still waited on": a queued run's id is waited on until its bound
// passes, and ends 75 with the last state.
#[test]
fn a_wait_that_ran_out_says_still_going_and_ends_75() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let holder = occupied_seat(&repo, dir.path(), "600");
  until(
    "the running row stands in the record",
    || running_id(dir.path(), &repo).is_some(),
    PATIENCE,
  );
  let id = running_id(dir.path(), &repo).unwrap();

  let waited = ran(&mut testbed(&repo, dir.path(), &["wait", "run", &id.to_string(), "--timeout", "1"]));

  assert_eq!(waited.code, 75, "{}", waited.out);
  assert!(waited.out.contains("still running after 1s"), "{}", waited.out);

  // The holder's command stands in a group of its own, so the whole tree is ended.
  end_tree(i64::from(holder.id()));
  drop(ended(holder));
}

// "an id the record holds nothing for is a run not begun": waited on as absent, ran out ends 75; a word
// that is no id is refused 2.
#[test]
fn a_run_not_begun_is_waited_on_as_absent_and_a_bad_id_is_refused() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let waited = ran(&mut testbed(&repo, dir.path(), &["wait", "run", "987654", "--timeout", "1"]));

  assert_eq!(waited.code, 75, "{}", waited.out);
  assert!(waited.out.contains("still absent after 1s"), "{}", waited.out);

  let refused = ran(&mut testbed(&repo, dir.path(), &["wait", "run", "nope", "--timeout", "1"]));

  assert_eq!(refused.code, 2, "{}", refused.err);
  assert!(refused.err.contains("an id is a whole number"), "{}", refused.err);
}

// "a line of a log new since the call": a line holding the fixed text answers, as does a count of new
// lines; old content is not new, and a bound that runs out says so.
#[test]
fn a_new_line_holding_the_fixed_text_or_a_count_of_lines_answers() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let file = dir.path().join("server.log");
  std::fs::write(&file, "starting\n").unwrap();
  let waited = answered_while_written(
    &mut testbed(
      &repo,
      dir.path(),
      &["wait", "log", &file.display().to_string(), "--for", "ready", "--timeout", &patience()],
    ),
    &file,
    &format!("echo 'ready at the port' >> {}", file.display()),
    Stdio::inherit(),
  );

  assert_eq!(waited.code, 0, "{}", waited.out);
  assert!(waited.out.contains("ready at the port"), "{}", waited.out);

  let counted = ran(&mut testbed(
    &repo,
    dir.path(),
    &["wait", "log", &file.display().to_string(), "--lines", "2", "--timeout", "1"],
  ));

  assert_eq!(counted.code, 75, "{}", counted.out);
  assert!(counted.out.contains("new lines"), "{}", counted.out);

  let unasked = ran(&mut testbed(&repo, dir.path(), &["wait", "log", &file.display().to_string()]));

  assert_eq!(unasked.code, 2, "{}", unasked.err);
}

fn ended_ok(run: Child) {
  let done = run.wait_with_output().unwrap();

  assert!(done.status.success(), "the writer ended {}", done.status);
}

// "a log's wait ends with its writer": the bound stands far past the writer's life, so code 3 is the
// writer's end and not the bound's. A last line the writer never ended still answers.
#[test]
fn a_log_wait_ends_when_its_writer_is_gone() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  for (last, code, said) in [
    ("stopped", 3, "ended without a line holding \"ready\""),
    ("ready at last", 0, "ready at last"),
  ] {
    let file = dir.path().join("server.log");
    let written_to = std::fs::File::create(&file).unwrap();
    let mut command = testbed(
      &repo,
      dir.path(),
      &["wait", "log", &file.display().to_string(), "--for", "ready", "--timeout", &patience()],
    );

    command.env("BMO_TESTBED_WAIT_WRITER_MS", "100");
    let waited =
      answered_while_written(&mut command, &file, &format!("printf '{last}'"), written_to.into());

    assert_eq!(waited.code, code, "{}", waited.out);
    assert!(waited.out.contains(said), "{}", waited.out);
  }
}

// A file no process was ever seen writing is waited on to the bound, however many looks go by.
#[test]
fn a_log_nobody_writes_is_waited_on_to_the_bound() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let file = dir.path().join("idle.log");
  std::fs::write(&file, "starting\n").unwrap();

  let mut command = testbed(
    &repo,
    dir.path(),
    &["wait", "log", &file.display().to_string(), "--for", "ready", "--timeout", "1"],
  );
  command.env("BMO_TESTBED_WAIT_WRITER_MS", "100");

  let waited = ran(&mut command);

  assert_eq!(waited.code, 75, "{}", waited.out);
}

// "a file written anew under the same name is read again from its top": the call begun while the old
// content stood there ends on the line the new content holds, whatever length the rewriting leaves the
// file at, and whether the old file was emptied where it stood (its number left standing) or another
// file took its name.
#[test]
fn a_file_written_anew_is_read_from_its_top_at_every_length() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  // Every length a rewriting leaves the file at, against what it stood at when the call began.
  for (relation, old, new) in [
    ("longer", "run one\n", "run two passed\n"),
    ("the same length", "run one passed\n", "run two passed\n"),
    (
      "shorter",
      "run one passed, with the earlier run left standing longer\n",
      "run two passed\n",
    ),
  ] {
    assert_eq!(relation_of(old, new), relation, "{old:?} rewritten to {new:?} is not {relation}");

    for taking_the_name in [false, true] {
      let folder = tempfile::tempdir().unwrap();
      let file = folder.path().join("run.log");
      let staged = folder.path().join("staged.log");

      std::fs::write(&file, old).unwrap();
      std::fs::write(&staged, new).unwrap();

      // Emptying the file where it stands keeps the file; moving another file onto its name does not.
      let (way, writing) = if taking_the_name {
        (
          "another file taking its name",
          format!("mv -f '{}' '{}'", staged.display(), file.display()),
        )
      } else {
        ("emptied where it stood", format!("cat '{}' > '{}'", staged.display(), file.display()))
      };
      let waited = answered_while_written(
        &mut testbed(
          &repo,
          dir.path(),
          &["wait", "log", &file.display().to_string(), "--for", "run two", "--timeout", &patience()],
        ),
        &file,
        &writing,
        Stdio::inherit(),
      );

      assert_eq!(waited.code, 0, "a rewriting {relation} by {way}: {}", waited.out);
      assert!(
        waited.out.contains(new.trim_end()),
        "a rewriting {relation} by {way} prints the line it waited for: {}",
        waited.out
      );
    }
  }
}

// How a rewriting's new content stands against the content it replaces, in the words a case is named by.
fn relation_of(old: &str, new: &str) -> &'static str {
  match old.len().cmp(&new.len()) {
    Ordering::Less => "longer",
    Ordering::Equal => "the same length",
    Ordering::Greater => "shorter",
  }
}

// "a file left at the length of the last look under another change stamp is held for one look more": the
// look that finds that very length and that very stamp again tells a file emptied where it stood and
// filled again to the same length with the same bytes. One look is not enough, since a writing in
// progress shows its new stamp before its new length, and a longer length is growth, never a rewriting.
#[test]
fn a_same_length_under_a_new_stamp_is_held_one_look_more() {
  let stood = looked(15, 1);
  let rewritten = looked(15, 2);
  let grown = looked(40, 3);

  let (found, held) = Held::default().judged(stood, rewritten);
  assert!(!found, "one look at another stamp under the same length tells nothing");
  let (found, _) = held.judged(rewritten, rewritten);
  assert!(found, "the look that finds that length and stamp again tells the rewriting");

  // A file at rest, found the same twice over, is never told written anew.
  let (found, held) = Held::default().judged(stood, stood);
  assert!(!found, "the same length under the same stamp tells nothing");
  let (found, _) = held.judged(stood, stood);
  assert!(!found, "an idle file is never read from its top");

  // The held look giving way to a longer one is growth, and nothing is held past it.
  let (found, held) = Held::default().judged(stood, rewritten);
  assert!(!found, "the first look at a new stamp holds, it tells nothing");
  let (found, held) = held.judged(rewritten, grown);
  assert!(!found, "a longer length is growth, not a rewriting");
  let (found, _) = held.judged(grown, grown);
  assert!(!found, "nothing was held past the growth");
}

// A look at a file `length` bytes long whose last change stands at `seconds`.
fn looked(length: u64, seconds: i64) -> Look {
  Look {
    length,
    changed: Stamp {
      seconds,
      nanoseconds: 0,
    },
  }
}

// "the state waited for is checked before the wait": a line the file already holds answers at once, in
// the shape a line that arrives answers, and the bound never comes into it. The bound is set at its
// shortest: a call that waited would end 75 at once, and one that answers at once ends 0 — the two are
// told apart without a clock.
// "only where the state is not yet met does it wait as before": a file holding no such line waits, and
// a bound at its shortest runs out at once, ending 75 with the line naming what was still waited on. A
// file not written yet is waited for the same.
#[test]
fn a_line_already_held_answers_at_once_and_one_not_held_runs_its_bound_out() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let file = dir.path().join("run.log");

  std::fs::write(&file, "run one passed\nrun two passed\n").unwrap();

  let waited = ran(&mut testbed(
    &repo,
    dir.path(),
    &["wait", "log", &file.display().to_string(), "--for", "run two", "--timeout", "0"],
  ));

  assert_eq!(waited.code, 0, "{}", waited.out);
  assert!(
    waited.out.contains(&format!("wait: {}: run two passed", file.display())),
    "{}",
    waited.out
  );

  std::fs::write(&file, "run one passed\n").unwrap();

  let waited = ran(&mut testbed(
    &repo,
    dir.path(),
    &["wait", "log", &file.display().to_string(), "--for", "run two", "--timeout", "0"],
  ));

  assert_eq!(waited.code, 75, "{}", waited.out);
  assert!(waited.out.contains("saw no new line holding"), "{}", waited.out);

  let absent = dir.path().join("absent.log");
  let waited = ran(&mut testbed(
    &repo,
    dir.path(),
    &["wait", "log", &absent.display().to_string(), "--for", "run two", "--timeout", "0"],
  ));

  assert_eq!(waited.code, 75, "{}", waited.out);
  assert!(waited.out.contains("saw no new line holding"), "{}", waited.out);
}

// "the state waited for is checked before the wait": a process gone when the call begins answers gone at
// once, the bound never counted. The child is left uncollected so the kernel keeps its number, and is
// collected after the call.
// "only where the state is not yet met does it wait as before": a living process runs out and ends 75,
// naming the kernel's letter. The bound is the seam, set at its shortest, so the ran-out end is proved
// without the clock being waited on; what the test started is taken down with it.
#[test]
fn a_process_already_gone_answers_at_once_and_a_living_one_runs_its_bound_out() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let ended = Command::new("sleep").arg("0").spawn().unwrap();
  let pid = ended.id();
  until("the process has ended", || !process_alive(i64::from(pid)), PATIENCE);

  let gone = ran(&mut testbed(
    &repo,
    dir.path(),
    &["wait", "process", &pid.to_string(), "--timeout", "0"],
  ));

  assert_eq!(gone.code, 0, "{}", gone.out);
  assert!(gone.out.contains(&format!("wait: process {pid} is gone after")), "{}", gone.out);

  ended.wait_with_output().unwrap();

  let standing = Command::new("sleep").arg("600").spawn().unwrap();
  let waited = ran(&mut testbed(
    &repo,
    dir.path(),
    &["wait", "process", &standing.id().to_string(), "--timeout", "0"],
  ));

  assert_eq!(waited.code, 75, "{}", waited.out);
  assert!(waited.out.contains("still runs ("), "{}", waited.out);

  let group = standing.id();
  let _ = unsafe { libc::kill(group as i32, libc::SIGKILL) };
  standing.wait_with_output().unwrap();
}

// "an agency run asked over the service's own road": the road comes from the settings file the data root
// holds and the testbed's own identity key is the bearer; going states are waited through, the end state prints, a road nobody named is
// refused, and a run the ledger does not hold is waited on as absent.
#[test]
fn an_agency_run_is_asked_until_it_leaves_its_going_state() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let ending = AgencyStand::serving(2);
  write_road(dir.path(), &ending.address);
  let waited = ran(&mut testbed(&repo, dir.path(), &["wait", "agent", "7", "--timeout", &patience()]));

  assert_eq!(waited.code, 0, "{}", waited.out);
  assert!(waited.out.contains("ended closed: outcome answered"), "{}", waited.out);
  let asked_with = ending.authorizations();

  assert!(!asked_with.is_empty(), "the service was asked");
  assert!(asked_with.iter().all(|one| one == "Bearer test-token"), "{asked_with:?}");
  ending.stop();

  let going = AgencyStand::serving(usize::MAX);
  let address_gone = going.address.clone();
  write_road(dir.path(), &going.address);
  let waited = ran(&mut testbed(&repo, dir.path(), &["wait", "agent", "7", "--timeout", "1"]));

  assert_eq!(waited.code, 75, "{}", waited.out);
  assert!(waited.out.contains("still open after 1s"), "{}", waited.out);
  going.stop();

  let missing = AgencyStand::serving(0);
  write_road(dir.path(), &missing.address);
  let waited = ran(&mut testbed(&repo, dir.path(), &["wait", "agent", "7", "--timeout", "1"]));

  assert_eq!(waited.code, 75, "{}", waited.out);
  assert!(waited.out.contains("still absent after 1s"), "{}", waited.out);
  missing.stop();

  let bare = tempfile::tempdir().unwrap();
  let refused = ran(&mut testbed(&repo, bare.path(), &["wait", "agent", "7", "--timeout", "1"]));

  assert_eq!(refused.code, 2, "{}", refused.err);
  assert!(refused.err.contains("no agency road is named"), "{}", refused.err);

  let keyless = tempfile::tempdir().unwrap();

  write_road(keyless.path(), &address_gone);
  std::fs::remove_file(bmo_testbed_core::identity::key_file(keyless.path(), "testbed")).unwrap();

  let unkeyed = ran(&mut testbed(&repo, keyless.path(), &["wait", "agent", "7", "--timeout", "1"]));

  assert_eq!(unkeyed.code, 2, "{}", unkeyed.err);
  assert!(unkeyed.err.contains("identity key of testbed is not at"), "{}", unkeyed.err);
}

// "the testbed's own identity key is the bearer": an agency of a release that takes keys answers the first ask, and an
// old token the settings name is never sent
#[test]
fn an_agency_that_takes_the_key_is_asked_under_it_alone() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let agency = AgencyStand::admitting(1, Some("test-token"));

  write_road(dir.path(), &agency.address);
  write_old_token(dir.path(), "AGENCY_CONTROL_TOKEN=test-old-token");

  let waited = ran(&mut testbed(&repo, dir.path(), &["wait", "agent", "7", "--timeout", &patience()]));

  assert_eq!(waited.code, 0, "{}\n{}", waited.out, waited.err);
  assert_eq!(agency.authorizations(), ["Bearer test-token"]);
  assert!(
    !waited.out.contains("test-token") && !waited.err.contains("test-token"),
    "{}",
    waited.out
  );
  agency.stop();
}

// An agency of a release that takes the old token only refuses the key with 401, and the old token the environment,
// the settings or the file they name holds is asked with once more, each ask
#[test]
fn an_agency_that_refuses_the_key_is_asked_once_more_under_the_old_token() {
  let repo_dir = tempfile::tempdir().unwrap();
  let repo = repo_dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let held = tempfile::tempdir().unwrap();
  let token_file = held.path().join("old.token");

  std::fs::write(&token_file, "test-old-token\n").unwrap();

  for naming in [
    "AGENCY_CONTROL_TOKEN=test-old-token".to_owned(),
    format!("AGENCY_CONTROL_TOKEN_FILE={}", token_file.display()),
  ] {
    let data = tempfile::tempdir().unwrap();
    let agency = AgencyStand::admitting(1, Some("test-old-token"));

    write_road(data.path(), &agency.address);
    write_old_token(data.path(), &naming);

    let waited = ran(&mut testbed(&repo, data.path(), &["wait", "agent", "7", "--timeout", &patience()]));

    assert_eq!(waited.code, 0, "{naming}: {}\n{}", waited.out, waited.err);
    assert!(waited.out.contains("ended closed"), "{}", waited.out);
    assert_eq!(agency.authorizations(), ["Bearer test-token", "Bearer test-old-token"], "{naming}");
    assert!(
      !waited.out.contains("test-token") && !waited.err.contains("test-token"),
      "{}",
      waited.out
    );
    assert!(
      !waited.out.contains("test-old-token") && !waited.err.contains("test-old-token"),
      "{}",
      waited.out
    );
    agency.stop();
  }
}

// With no old token named the refusal of the key stands: the run is waited on as not heard, the refusal is on the
// line, and nothing but the key is sent; the old token the agency does not take is refused as well
#[test]
fn a_refused_key_stands_where_no_old_token_is_named_or_the_agency_refuses_it_too() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let unnamed = AgencyStand::admitting(1, Some("test-old-token"));
  let data = tempfile::tempdir().unwrap();

  write_road(data.path(), &unnamed.address);

  let waited = ran(&mut testbed(&repo, data.path(), &["wait", "agent", "7", "--timeout", "0"]));

  assert_eq!(waited.code, 75, "{}\n{}", waited.out, waited.err);
  assert!(waited.out.contains("not heard") && waited.out.contains("401"), "{}", waited.out);
  assert_eq!(unnamed.authorizations(), ["Bearer test-token"]);
  assert!(
    !waited.out.contains("test-token") && !waited.err.contains("test-token"),
    "{}",
    waited.out
  );
  unnamed.stop();

  let wrong = AgencyStand::admitting(1, Some("test-old-token"));
  let other = tempfile::tempdir().unwrap();

  write_road(other.path(), &wrong.address);
  write_old_token(other.path(), "AGENCY_CONTROL_TOKEN=test-wrong-token");

  let waited = ran(&mut testbed(&repo, other.path(), &["wait", "agent", "7", "--timeout", "0"]));

  assert_eq!(waited.code, 75, "{}\n{}", waited.out, waited.err);
  assert!(waited.out.contains("401"), "{}", waited.out);
  assert_eq!(wrong.authorizations(), ["Bearer test-token", "Bearer test-wrong-token"]);
  assert!(
    !waited.out.contains("test-wrong-token") && !waited.err.contains("test-wrong-token"),
    "{}",
    waited.out
  );
  wrong.stop();
}

// The road written the way the receiver's is: an env file under the data root, the port left unnamed so
// the address row is what answers.
// What stands when the wait on a run's redirected output begins.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Standing {
  StartAndReady,
  StartAlone,
  Neither,
}

// "the file a run's output was redirected to is waited on for a line of the run's log": a run that stays up
// answers the wait while it lives, whichever of its start line and its ready line stood at the call.
#[test]
fn a_wait_on_a_redirected_run_reads_the_log_the_run_names() {
  for standing in [Standing::StartAndReady, Standing::StartAlone, Standing::Neither] {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");

    checkout(&repo, "testbed = 0\n");

    let out = dir.path().join("out");
    let gate = dir.path().join("gate");
    let holder = (standing == Standing::Neither).then(|| occupied_seat(&repo, dir.path(), "600"));

    if holder.is_some() {
      until("the holder runs", || running_id(dir.path(), &repo).is_some(), PATIENCE);
    } else if standing == Standing::StartAndReady {
      std::fs::write(&gate, "").unwrap();
    }

    let script = format!(
      "until [ -e {} ]; do sleep 0.05; done; echo ready at the port; exec sleep 600",
      gate.display()
    );
    let file = std::fs::File::create(&out).unwrap();
    let mut command = testbed(&repo, dir.path(), &["run", "--", "sh", "-c", &script]);

    command.env("BMO_TESTBED_SEATS", "1");
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut run = command.stdout(file.try_clone().unwrap()).stderr(file).spawn().unwrap();
    let log = || std::fs::read_to_string(&out).unwrap().lines().find_map(begun_log);

    match standing {
      Standing::StartAndReady => until(
        "the ready line stands in the log",
        || log().is_some_and(|log| std::fs::read_to_string(log).unwrap().contains("ready")),
        PATIENCE,
      ),
      Standing::StartAlone => until("the start line stands", || log().is_some(), PATIENCE),
      Standing::Neither => until(
        "the run stands in the line",
        || read_queue(&dir.path().join("testbed.lock")).waiting.len() == 1,
        PATIENCE,
      ),
    }

    let waiter = testbed(
      &repo,
      dir.path(),
      &["wait", "log", &out.display().to_string(), "--for", "ready at", "--timeout", &patience()],
    )
    .spawn()
    .unwrap();

    std::fs::write(&gate, "").unwrap();
    if let Some(holder) = holder {
      assert_eq!(log(), None, "the run had not started when the wait was asked");
      end_tree(i64::from(holder.id()));
      drop(ended(holder));
    }

    let waited = ended(waiter);
    let alive = run.try_wait().unwrap().is_none();

    end_tree(i64::from(run.id()));
    drop(ended(run));

    assert_eq!(waited.code, 0, "{standing:?}: {}", waited.out);
    assert!(alive, "{standing:?}: the run ended before the wait answered");
    let named = std::fs::read_to_string(&out).unwrap().lines().find_map(begun_log).unwrap();

    assert!(waited.out.contains(&named.display().to_string()), "{standing:?}: {}", waited.out);
  }
}

// "the lines of a log named before the call are counted too", with no text asked for.
#[test]
fn a_count_of_lines_takes_those_of_a_log_already_named() {
  let dir = tempfile::tempdir().unwrap();
  let repo = dir.path().join("repo");

  checkout(&repo, "testbed = 0\n");

  let out = dir.path().join("out");
  let log = dir.path().join("run.log");

  std::fs::write(&out, format!("{}\n", begun_line(&log))).unwrap();
  std::fs::write(&log, "starting\n").unwrap();

  let waited = answered_while_written(
    &mut testbed(
      &repo,
      dir.path(),
      &["wait", "log", &out.display().to_string(), "--lines", "1", "--timeout", &patience()],
    ),
    &log,
    &format!("echo 'serving' >> {}", log.display()),
    Stdio::inherit(),
  );

  assert_eq!(waited.code, 0, "{}", waited.out);
}

fn write_road(data: &Path, address: &str) {
  let file = data.join("env/agency.env");

  std::fs::create_dir_all(file.parent().unwrap()).unwrap();
  std::fs::write(&file, format!("AGENCY_ADDRESS={address}\n")).unwrap();
  crate::stand::written_key(data, "test-token");
}

// The old token the settings file names beside the address.
fn write_old_token(data: &Path, line: &str) {
  use std::io::Write as _;

  let mut file = std::fs::OpenOptions::new().append(true).open(data.join("env/agency.env")).unwrap();

  writeln!(file, "{line}").unwrap();
}

// A stand-in agency ledger: `GET /runs/{id}` answers `open` until the request count reaches `closed_at`,
// `closed` after; `0` answers 404 throughout. What authorization it was asked with, it keeps.
struct AgencyStand {
  runtime: tokio::runtime::Runtime,
  address: String,
  asked: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
  handle: tokio::task::JoinHandle<()>,
}

impl AgencyStand {
  fn serving(closed_at: usize) -> Self {
    Self::admitting(closed_at, None)
  }

  /// A stand that answers 401 to every credential but the bearer given, as an agency of a release that knows one
  /// token only does; every authorization it was asked with is kept, the refused ones among them.
  fn admitting(closed_at: usize, admits: Option<&str>) -> Self {
    use axum::extract::Request;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;
    use std::sync::Arc;
    use std::sync::Mutex;

    let runtime = tokio::runtime::Builder::new_multi_thread()
      .worker_threads(1)
      .enable_all()
      .build()
      .unwrap();
    let listener = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let keeping = Arc::clone(&asked);
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counting = Arc::clone(&counter);
    let admits = admits.map(|bearer| format!("Bearer {bearer}"));
    let app = axum::Router::new().route(
      "/runs/{id}",
      get(move |request: Request| {
        let keeping = Arc::clone(&keeping);
        let counting = Arc::clone(&counting);
        let admits = admits.clone();

        async move {
          let authorization = request
            .headers()
            .get("authorization")
            .and_then(|one| one.to_str().ok())
            .unwrap_or_default()
            .to_owned();
          keeping.lock().unwrap().push(authorization.clone());

          if admits.is_some_and(|admitted| admitted != authorization) {
            return StatusCode::UNAUTHORIZED.into_response();
          }

          let number = counting.fetch_add(1, std::sync::atomic::Ordering::SeqCst);

          if closed_at == 0 {
            return (StatusCode::NOT_FOUND, "no run of that id").into_response();
          }

          let closed = number + 1 >= closed_at;
          let body = serde_json::json!({
            "id": 7,
            "state": if closed { "closed" } else { "open" },
            "outcome": closed.then_some("answered"),
            "endedAt": closed.then_some(1_700_000_000_000_i64),
          });

          axum::Json(body).into_response()
        }
      }),
    );
    let handle = runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });

    Self {
      runtime,
      address,
      asked,
      handle,
    }
  }

  fn authorizations(&self) -> Vec<String> {
    self.asked.lock().unwrap().clone()
  }

  fn stop(self) {
    self.handle.abort();
    self.runtime.shutdown_background();
  }
}
