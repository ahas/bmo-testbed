use bmo_testbed_suite::quick::functions::{Language, Unread};

// Each function of a source as its name, the line it opens on and how many lines it counts.
fn read(path: &str, lines: &[&str]) -> Vec<(String, usize, usize)> {
  let text = lines.join("\n");
  let language = Language::of(path, &text).expect("a language");

  language
    .functions(&text)
    .expect("a readable text")
    .into_iter()
    .map(|one| (one.name, one.line, one.counted.len()))
    .collect()
}

fn found(wanted: &[(&str, usize, usize)]) -> Vec<(String, usize, usize)> {
  wanted.iter().map(|(name, line, count)| ((*name).to_owned(), *line, *count)).collect()
}

#[test]
fn rust_counts_from_the_signature_without_blank_and_comment_lines() {
  let source = [
    "impl Store {",
    "  /// Doc.",
    "  #[inline]",
    "  fn save(&self) {",
    "",
    "    // a note",
    "    let a = \"// text\"; // trailing",
    "    /* block",
    "       comment */",
    "    fn inner() {}",
    "  }",
    "}",
    "mod tests {",
    "  fn holds() {}",
    "}",
  ];

  assert_eq!(read("a.rs", &source), found(&[("Store::save", 4, 4), ("tests::holds", 14, 1)]));
}

#[test]
fn every_arm_of_a_macro_is_a_function_under_the_macro_s_name() {
  let source = ["macro_rules! make {", "  () => {", "    1", "  };", "  ($a:expr) => { $a };", "}"];

  assert_eq!(read("a.rs", &source), found(&[("make!", 2, 3), ("make!", 5, 1)]));
}

#[test]
fn a_script_names_its_functions_by_what_holds_them() {
  let source = [
    "export function load() {",
    "  // note",
    "  return [1].map((one) => one);",
    "}",
    "class Store {",
    "  @logged()",
    "  save() {}",
    "  run = async () => {};",
    "}",
    "const handlers = { open: () => {} };",
    "app.get(\"/health\", async () => {",
    "  return 1;",
    "});",
    "declare function typed(): void;",
  ];

  assert_eq!(
    read("a.ts", &source),
    found(&[
      ("load", 1, 3),
      ("Store.save", 7, 1),
      ("Store.run", 8, 1),
      ("handlers.open", 10, 1),
      ("app.get \"/health\"", 11, 3),
    ])
  );
}

#[test]
fn a_test_group_is_no_function_and_each_test_in_it_is_one() {
  let source = [
    "describe(\"store\", () => {",
    "  const make = () => 1;",
    "  test(\"saves\", async () => {",
    "    make();",
    "  });",
    "});",
    "describe.each([1])(\"each %s\", () => {",
    "  it(\"reads\", () => {});",
    "});",
    "test.describe(\"page\", () => {",
    "  test(\"opens\", () => {});",
    "});",
    "describe.skipIf(true)(\"skipped\", () => {",
    "  it(\"waits\", () => {});",
    "});",
  ];

  assert_eq!(
    read("a.test.ts", &source),
    found(&[
      ("make", 2, 1),
      ("test \"saves\"", 3, 3),
      ("it \"reads\"", 8, 1),
      ("test \"opens\"", 11, 1),
      ("it \"waits\"", 14, 1),
    ])
  );
}

#[test]
fn a_screen_and_a_page_count_their_scripts_on_the_file_s_lines() {
  let screen = [
    "<template><div /></template>",
    "<script setup lang=\"ts\">",
    "function open() {",
    "}",
    "</script>",
  ];
  let page = [
    "<html><body>",
    "<script type=\"application/json\">{ \"a\": 1 }</script>",
    "<script>",
    "  function open() {}",
    "</script>",
    "</body></html>",
  ];

  assert_eq!(read("a.vue", &screen), found(&[("open", 3, 2)]));
  assert_eq!(read("a.html", &page), found(&[("open", 4, 1)]));
}

#[test]
fn python_takes_docstrings_for_comments() {
  let source = [
    "class Store:",
    "    @cached",
    "    def save(self):",
    "        \"\"\"Saves.",
    "        \"\"\"",
    "        # note",
    "        def inner():",
    "            \"\"\"Inner.\"\"\"",
    "            return '# text'",
    "        return inner",
  ];

  assert_eq!(read("a.py", &source), found(&[("Store.save", 3, 4)]));
}

#[test]
fn a_shell_script_is_known_by_its_extension_or_its_first_line() {
  let source = ["#!/usr/bin/env bash", "run() {", "  # note", "", "  echo '# text' # trailing", "}"];

  assert_eq!(read("bin/run", &source), found(&[("run", 2, 3)]));
  assert_eq!(Language::of("bin/run", "#!/usr/bin/env python3\n"), None);
}

#[test]
fn powershell_reads_functions_and_class_methods() {
  let source = [
    "function Get-Thing {",
    "  # note",
    "  return 1",
    "}",
    "class Store {",
    "  [void] Save() {",
    "  }",
    "}",
  ];

  assert_eq!(read("a.ps1", &source), found(&[("Get-Thing", 1, 3), ("Store.Save", 6, 2)]));
}

#[test]
fn swift_reads_initialisers_and_computed_properties() {
  let source = [
    "struct Store {",
    "  var size: Int = 0",
    "  init() {",
    "  }",
    "  @MainActor",
    "  func save() {",
    "    // note",
    "  }",
    "  var empty: Bool {",
    "    size == 0",
    "  }",
    "}",
  ];

  assert_eq!(
    read("a.swift", &source),
    found(&[("Store.init", 3, 2), ("Store.save", 6, 2), ("Store.empty", 9, 3)])
  );
}

#[test]
fn sql_reads_created_functions_and_the_comments_of_their_bodies() {
  let source = [
    "CREATE TABLE a (b int);",
    "-- note",
    "create or replace function app.touch()",
    "returns trigger as $body$",
    "begin",
    "  -- note",
    "  /* note */",
    "  return new;",
    "end;",
    "$body$ language plpgsql;",
  ];

  assert_eq!(read("a.sql", &source), found(&[("app.touch", 3, 6)]));
}

#[test]
fn a_text_its_parser_cannot_read_is_said_to_be_unread() {
  for (path, text) in
    [("a.rs", "fn ("), ("a.ts", "function ("), ("a.py", "def (:"), ("a.sql", "select 'open")]
  {
    let language = Language::of(path, text).expect("a language");

    assert_eq!(language.functions(text), Err(Unread), "{path}");
  }
}
