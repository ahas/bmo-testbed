//! The line naming a command that was not there, and the machine (docs/testbed.md, 「The result」).

use bmo_testbed_core::missing::{missing_line, missing_lines};

// What bash and dash each write is caught, and so is the line a run under this one already made; another exit,
// and a 127 with no such line, are not.
#[test]
fn a_shell_s_words_for_no_such_command_are_named_with_the_machine() {
  for said in ["bash: line 1: mailer: command not found", "sh: 1: mailer: not found"] {
    let line = missing_line(Some(127), &format!("starting\n{said}\nafter\n"), "far").unwrap();

    assert!(line.contains("far") && line.ends_with(said), "{line}");
    assert_eq!(missing_lines(&format!("{said}\n{line}\n{line}\n")), std::slice::from_ref(&line));
    assert_eq!(missing_line(Some(127), &format!("failed:\n  {line}\n"), "here"), Some(line));
    assert_eq!(missing_line(Some(1), said, "far"), None);
  }

  assert_eq!(missing_line(Some(127), "no file: found nothing\n", "far"), None);
}
