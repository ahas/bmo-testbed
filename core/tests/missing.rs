//! The line naming a command that was not there, and the machine (docs/testbed.md, 「The result」).

use bmo_testbed_core::missing::{
  missing_line, missing_lines, refused_connections, unfound_libraries, unfound_programs,
};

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

#[test]
fn only_a_bare_name_a_shell_or_a_runtime_could_not_find_is_a_program_not_found() {
  let output = r#"sh: 1: alpha: not found
bash: line 1: bravo: command not found
zsh:1: command not found: charlie
E       FileNotFoundError: [Errno 2] No such file or directory: 'delta'
error: Executable not found in $PATH: "echo-tool"
Error: spawn foxtrot ENOENT
Error: spawnSync golf ENOENT
sh: 1: alpha: not found
FileNotFoundError: [Errno 2] No such file or directory: 'data/input.json'
bash: line 2: ./hotel: command not found
error: module india: not found
Error: ENOENT: no such file or directory, open 'juliett'"#;

  assert_eq!(
    unfound_programs(output),
    ["alpha", "bravo", "charlie", "delta", "echo-tool", "foxtrot", "golf"]
  );
}

#[test]
fn a_library_the_loader_could_not_open_is_named_unless_it_is_a_path() {
  let why = "cannot open shared object file: No such file or directory";
  let output = format!(
    r#"target/debug/main: error while loading shared libraries: libalpha.so.1: {why}
OSError: libbravo.so: {why}
Error: libcharlie.so.2: {why}
error: Failed to open library "libdelta.so.3": /work/libdelta.so.3: {why}
Err(Unloaded("libecho.so.0 is not loaded: libecho.so.0: {why}"))
Err(DlOpen {{ source: "libfoxtrot.so: {why}" }})
OSError: libbravo.so: {why}
OSError: /work/target/libgolf.so: {why}
error: Failed to open library "./libhotel.so": /work/./libhotel.so: {why}
cat: india.so: No such file or directory"#
  );

  assert_eq!(
    unfound_libraries(&output),
    [
      "libalpha.so.1",
      "libbravo.so",
      "libcharlie.so.2",
      "libdelta.so.3",
      "libecho.so.0",
      "libfoxtrot.so"
    ]
  );
}

#[test]
fn a_refused_connection_is_read_with_the_loopback_port_its_line_names() {
  let store = "the session store: IO Error: Os { code: 111, kind: ConnectionRefused, message: \"Connection refused\" }";
  let output = format!(
    "{store}\nError: connect ECONNREFUSED 127.0.0.1:6379\ncurl: localhost:5432: Connection refused\n\
     dial tcp [::1]:8080: Connection refused\nConnection refused by 203.0.113.1:25\n  {store}\nlistening on 127.0.0.1:3000\n"
  );
  let ports: Vec<Option<u16>> = refused_connections(&output).iter().map(|one| one.port).collect();

  assert_eq!(ports, [None, Some(6379), Some(5432), Some(8080), None]);
  assert_eq!(refused_connections(&output)[0].line, store);
}
