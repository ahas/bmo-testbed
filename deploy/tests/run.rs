//! What every part of a deployment stands on: a moment written for a name, the guarded removal
//! (docs/deploy.md, 「What it refuses」), and the transient unit a deploy run stands in (「Where a
//! deployment runs」).

use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_deploy::remove::{git_tree_above, removal_fault, remove_tree};
use bmo_testbed_deploy::run::{run_quiet, shell_words, stamp_for_name, words};
use bmo_testbed_deploy::unit::{
  DeployUnitStart, deploy_unit_line, deploy_unit_name, deploy_unit_notice, deploy_unit_stamp, first_chars,
  last_chars, upload_unit_name,
};

#[test]
fn a_moment_is_written_for_a_name() {
  assert_eq!(stamp_for_name(1_791_670_849_983), "2026-10-10T22-20-49-983Z");
}

#[test]
fn a_declared_command_line_runs_through_the_shell_as_it_is_written() {
  let ran = run_quiet(&shell_words("printf 'one two' && printf ' three' >&2"), None);

  assert!(ran.ok);
  assert_eq!(ran.out, "one two three");
  assert!(!run_quiet(&words(["false"]), None).ok);
  assert!(!run_quiet(&words(["a-command-nobody-has"]), None).ok);
}

#[test]
fn nothing_inside_the_data_root_or_above_it_is_removed() {
  assert_eq!(
    removal_fault(Path::new("/srv/data"), Path::new("/srv/data/locks")),
    Some(fill_shown(
      &DEPLOY.remove.inside,
      &[("path", &"/srv/data/locks"), ("data", &"/srv/data")]
    ))
  );
  assert_eq!(
    removal_fault(Path::new("/srv/data"), Path::new("/srv")),
    Some(fill_shown(&DEPLOY.remove.holds, &[("path", &"/srv"), ("data", &"/srv/data")]))
  );
  assert!(removal_fault(Path::new("/srv/data"), Path::new("/srv/backups/x")).is_none());
}

#[test]
fn the_guarded_removal_takes_a_tree_away_and_refuses_one_holding_the_data_root() {
  let root = tempfile::tempdir().unwrap();
  let data = root.path().join("app/data");
  let other = root.path().join("other");

  std::fs::create_dir_all(&data).unwrap();
  std::fs::create_dir_all(other.join("deep")).unwrap();
  std::fs::write(other.join("deep/file"), "").unwrap();

  assert!(remove_tree(&root.path().join("app"), &data).is_err());
  assert!(data.exists());
  remove_tree(&other, &data).unwrap();
  assert!(!other.exists());
  // What is not there is gone already.
  remove_tree(&other, &data).unwrap();
}

#[test]
fn the_git_tree_a_path_stands_in_is_the_nearest_folder_holding_git() {
  let root = tempfile::tempdir().unwrap();

  std::fs::create_dir_all(root.path().join("repo/.git")).unwrap();
  std::fs::create_dir_all(root.path().join("repo/data/inner")).unwrap();

  assert_eq!(git_tree_above(&root.path().join("repo/data/inner")), Some(root.path().join("repo")));
}

// "the unit line puts the unit in its slice, hands over the marker, the PATH, the roots and the working tree,
// then the command"
#[test]
fn the_unit_line_hands_over_the_slice_the_marker_the_path_the_roots_and_the_working_tree_then_the_command()
{
  let line = deploy_unit_line(
    &DeployUnitStart {
      unit: "bmo-deploy-9".to_owned(),
      slice: "work.slice".to_owned(),
      cwd: PathBuf::from("/tree"),
      command: words(["/tree/bin/tool", "deploy", "--then", "why"]),
      env: vec![("BMO_DATA_DIR".to_owned(), "/data".to_owned())],
    },
    "/bin:/usr/bin",
  );

  assert_eq!(&line[..5], ["systemd-run", "--user", "--quiet", "--collect", "--unit=bmo-deploy-9"]);
  assert!(line.contains(&"--slice=work.slice".to_owned()));
  assert!(line.contains(&"--setenv=BMO_DEPLOY_UNIT=bmo-deploy-9".to_owned()));
  assert!(line.contains(&"--setenv=PATH=/bin:/usr/bin".to_owned()));
  assert!(line.contains(&"--setenv=BMO_DATA_DIR=/data".to_owned()));
  assert!(line.contains(&"--working-directory=/tree".to_owned()));
  assert_eq!(&line[line.len() - 4..], ["/tree/bin/tool", "deploy", "--then", "why"]);
}

#[test]
fn a_unit_is_named_for_what_it_runs_and_its_notice_names_its_journal() {
  assert_eq!(deploy_unit_name(5, 4_812), "bmo-deploy-5-4812");
  assert_eq!(upload_unit_name(5, 4_812), "bmo-backup-upload-5-4812");
  assert_eq!(
    deploy_unit_notice("bmo-deploy-5-4812"),
    fill_shown(&DEPLOY.unit.notice, &[("unit", &"bmo-deploy-5-4812")])
  );
  assert!(
    deploy_unit_notice("bmo-deploy-5-4812").contains("journalctl --user -u bmo-deploy-5-4812 --no-pager")
  );
  assert_eq!(first_chars("abcdef", 3), "abc");
}

// "a unit's name carries the moment its deployment was asked, and a reader takes it back"
#[test]
fn a_units_name_carries_the_moment_it_was_asked() {
  assert_eq!(deploy_unit_stamp("bmo-deploy-1796179729398-4812"), Some(1_796_179_729_398));
  // A name carrying no moment answers nothing: no unit, another unit's name, a part that is no number.
  assert_eq!(deploy_unit_stamp("bmo-deploy-"), None);
  assert_eq!(deploy_unit_stamp("bmo-suite-9"), None);
  assert_eq!(deploy_unit_stamp("bmo-deploy-none-1"), None);
}

/// A moment, so that every name made for it is made for one and the same millisecond.
const MOMENT: i64 = 1_796_179_729_398;

// "two calls naming a unit in one millisecond name two units"
#[test]
fn two_calls_naming_a_unit_in_one_millisecond_name_two() {
  assert_ne!(deploy_unit_name(MOMENT, 4_812), deploy_unit_name(MOMENT, 4_813));
  assert_ne!(upload_unit_name(MOMENT, 4_812), upload_unit_name(MOMENT, 4_813));
  // The moment stays readable from either name, so a reader of one still knows when it was asked.
  assert_eq!(deploy_unit_stamp(&deploy_unit_name(MOMENT, 4_812)), Some(MOMENT));
  assert_eq!(deploy_unit_stamp(&deploy_unit_name(MOMENT, 4_813)), Some(MOMENT));
}

/// A `systemd-run` that stands nothing but remembers what it was told to stand, and refuses a name already
/// standing as the service manager refuses a name already loaded.
struct Standing {
  dir: tempfile::TempDir,
}

impl Standing {
  fn new() -> Self {
    let dir = tempfile::tempdir().unwrap();
    let standing = dir.path().join("standing");

    std::fs::create_dir_all(&standing).unwrap();

    let script = format!(
      "#!/bin/sh
for word in \"$@\"; do case \"$word\" in --unit=*) unit=\"${{word#--unit=}}\";; esac; done
[ -n \"$unit\" ] || exit 3
[ -e \"{standing}/$unit\" ] && exit 1
: > \"{standing}/$unit\"
",
      standing = standing.display()
    );
    let text = dir.path().join("systemd-run.text");

    std::fs::write(&text, script).unwrap();

    // Put in place by a child, so no descriptor of this process holds the program open for writing.
    let installed = std::process::Command::new("install")
      .args(["-m", "755"])
      .arg(&text)
      .arg(dir.path().join("systemd-run"))
      .status()
      .unwrap();

    assert!(installed.success(), "{installed}");

    Self { dir }
  }

  /// The line the mechanism builds for the unit, run with this stand-in in `systemd-run`'s place.
  fn start(&self, unit: &str) -> bool {
    let mut line = deploy_unit_line(
      &DeployUnitStart {
        unit: unit.to_owned(),
        slice: "bmo-test.slice".to_owned(),
        cwd: self.dir.path().to_path_buf(),
        command: words(["true"]),
        env: vec![],
      },
      "/bin",
    );

    line[0] = self.dir.path().join("systemd-run").to_string_lossy().into_owned();

    run_quiet(&line, None).ok
  }

  /// Every unit name the stand-in was told to stand.
  fn stood(&self) -> Vec<String> {
    std::fs::read_dir(self.dir.path().join("standing"))
      .unwrap()
      .flatten()
      .map(|entry| entry.file_name().to_string_lossy().into_owned())
      .collect()
  }
}

// "two deployments asked in one millisecond both start a unit of their own"
#[test]
fn two_deployments_asked_in_one_millisecond_both_start_their_units() {
  let standing = Standing::new();
  let first = deploy_unit_name(MOMENT, 4_812);
  let second = deploy_unit_name(MOMENT, 4_813);

  assert!(standing.start(&first), "{first}");
  assert!(standing.start(&second), "{second}");

  let stood = standing.stood();

  assert!(stood.contains(&first) && stood.contains(&second), "{stood:?}");
  // A name once stood is stood: the stand-in refuses it again, so the two starts above say something.
  assert!(!standing.start(&first));
}

// "what a failed step said is quoted from its end"
#[test]
fn a_failing_commands_quote_keeps_its_end() {
  let said = "Compiling bmo-example v0.0.0
warning: unused import
error[E0308]: mismatched types";

  assert_eq!(last_chars(said, 16), "mismatched types");
  // A text no longer than the quote stands whole, and a cut counts characters, never bytes: cut by bytes, the
  // last one would end between the two bytes that make the accented letter.
  assert_eq!(last_chars("abc", 30), "abc");
  assert_eq!(last_chars("café", 2), "fé");
}
