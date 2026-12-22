//! Letters that are not English in the code (docs/checks.md, 「The quick checks」): which files are code,
//! what holds each such line, the report by kind, and the ledger the repository declares, which only ever
//! comes down. Whether a line is English is bmo-text's verdict, so the letters here only show it reached.

use bmo_testbed_suite::quick::language::{
  LanguageInCode, Ledger, Settled, checkout_language_in_code, foreign_line_count, foreign_lines, is_code,
  language_report, ledger_text, read_ledger, settle,
};
use bmo_testbed_suite::quick::language_check;

use crate::quick::{checkout, env, repository};
use crate::stand::write;

// A Korean word, which the check reads as a line that is not English and the ledger counts.
const WORD: &str = "보류";

// The corner brackets and quotation marks a document reference of this system's comments is written in,
// and the marks a literal or a regular expression carries. None is a letter.
const MARKS: [char; 13] = ['「', '」', '『', '』', '“', '”', '‘', '’', '—', '·', '→', '…', '€'];

fn kinds(path: &str, text: &str, people: &[&str]) -> Vec<(usize, &'static str)> {
  let people: Vec<String> = people.iter().map(|glob| (*glob).to_owned()).collect();

  foreign_lines(path, text, &people)
    .into_iter()
    .map(|(line, kind)| (line, kind.name()))
    .collect()
}

fn ledger(counts: &[(&str, u64)]) -> String {
  let ledger: Ledger = counts.iter().map(|(path, count)| ((*path).to_owned(), *count)).collect();

  ledger_text(&ledger)
}

// "a translation pack is passed over: a screen's language pack holds no line the check counts, under an
// i18n or locales folder or named i18n, while a code file beside it is still counted"
#[test]
fn a_translation_pack_is_passed_over() {
  let dir = checkout(&[
    ("app/i18n/ko.ts", &format!("export const ko = {{ label: \"{WORD}\" }};\n")),
    ("app/plugins/i18n.ts", &format!("const a = \"{WORD}\";\n")),
    ("app/locales/en.ts", &format!("const b = \"{WORD}\";\n")),
    ("app/other.ts", &format!("const c = \"{WORD}\";\n")),
  ]);
  let over = "lines hold letters that are not English where the ledger allows";
  let fix = "write it in English, or move it out of the code";

  // Only app/other.ts is counted; the three translation packs are passed over.
  assert_eq!(
    checkout_language_in_code(dir.path(), None, "").unwrap(),
    LanguageInCode {
      files: 1,
      findings: vec![format!("app/other.ts: 1 {over} 0: {fix}")],
      below: 0,
    }
  );
}

// "a submodule's code is passed over: it is another repository's, held to that repository's own ledger,
// while the code around it is still counted"
#[test]
fn a_submodules_code_is_passed_over() {
  let dir = tempfile::tempdir().unwrap();
  let (top, sub) = (dir.path().join("top"), dir.path().join("sub"));
  let git = |cwd: &std::path::Path, args: &[&str]| {
    let done = std::process::Command::new("git")
      .args([
        "-c",
        "user.name=tester",
        "-c",
        "user.email=tester@example.com",
        "-c",
        "protocol.file.allow=always",
      ])
      .args(args)
      .current_dir(cwd)
      .env("GIT_CONFIG_GLOBAL", "/dev/null")
      .env("GIT_CONFIG_SYSTEM", "/dev/null")
      .stdin(std::process::Stdio::null())
      .output()
      .unwrap();

    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
  };

  write(&sub, "lib.ts", &format!("const a = \"{WORD}\";\n"));
  git(&sub, &["init", "-q", "-b", "main"]);
  git(&sub, &["add", "-A"]);
  git(&sub, &["commit", "-qm", "the library"]);
  write(&top, "app.ts", &format!("const b = \"{WORD}\";\n"));
  git(&top, &["init", "-q", "-b", "main"]);
  git(&top, &["submodule", "add", "-q", &sub.to_string_lossy(), "vendor/lib"]);

  assert_eq!(
    checkout_language_in_code(&top, None, "").unwrap(),
    LanguageInCode {
      files: 1,
      findings: vec![
        "app.ts: 1 lines hold letters that are not English where the ledger allows 0: write it in English, or move it out of the code".to_owned()
      ],
      below: 0,
    }
  );
}

// "a language pack, a policy file, a document, a prompt and a data file are not code"
#[test]
fn a_language_pack_a_policy_file_a_document_a_prompt_and_a_data_file_are_not_code() {
  for path in [
    "app/locales/en.yaml",
    "policy/lines.toml",
    "docs/sample.md",
    "prompts/sample.md",
    "tests/fixtures/sample.json",
    "app/__snapshots__/sample.test.ts.snap",
  ] {
    assert!(!is_code(path), "{path}");
  }

  for path in ["app/sample.ts", "app/pages/sample.vue", "crates/sample/src/lib.rs", "gate/sample.py"] {
    assert!(is_code(path), "{path}");
  }
}

// "in a module a comment is told from a literal, and a line holding both is the literal's"
#[test]
fn in_a_module_a_comment_is_told_from_a_literal_and_a_line_holding_both_is_the_literals() {
  let source = [
    format!("// {WORD} in a comment"),
    format!("const a = \"{WORD}\";"),
    "const b = 'english';".to_owned(),
    format!("/* {WORD}"),
    format!("   {WORD} */ const c = 1;"),
    format!("const d = `${{a}} {WORD}`; // {WORD}"),
  ]
  .join("\n");

  assert_eq!(
    kinds("app/sample.ts", &source, &[]),
    [(1, "comment"), (2, "literal"), (4, "comment"), (5, "comment"), (6, "literal")]
  );
}

// "a test file's code is test input, and a literal in people's text is people's"
#[test]
fn a_test_files_code_is_test_input_and_a_literal_in_peoples_text_is_peoples() {
  assert_eq!(
    kinds("app/sample.test.ts", &format!("const a = \"{WORD}\"; // {WORD}"), &[]),
    [(1, "test")]
  );
  assert_eq!(
    kinds("app/domain/sample.ts", &format!("export const a = \"{WORD}\";"), &["app/domain/**"]),
    [(1, "people")]
  );
  assert_eq!(
    kinds("app/other/sample.ts", &format!("export const a = \"{WORD}\";"), &["app/domain/**"]),
    [(1, "literal")]
  );
}

// "a screen's template text is its file's kind, and its template comment and style are comments"
#[test]
fn a_screens_template_text_is_its_files_kind_and_its_template_comment_and_style_are_comments() {
  let screen = [
    "<script setup lang=\"ts\">".to_owned(),
    format!("// {WORD}"),
    format!("const label = \"{WORD}\";"),
    "</script>".to_owned(),
    "<template>".to_owned(),
    format!("  <!-- {WORD} -->"),
    format!("  <p>{WORD}</p>"),
    "</template>".to_owned(),
    "<style>".to_owned(),
    format!("/* {WORD} */"),
    "</style>".to_owned(),
  ]
  .join("\n");

  assert_eq!(
    kinds("app/components/Sample.vue", &screen, &["app/**"]),
    [(2, "comment"), (3, "people"), (6, "comment"), (7, "people"), (10, "comment")]
  );
}

// "a Rust file's comments, literals and test module are told apart"
#[test]
fn a_rust_files_comments_literals_and_test_module_are_told_apart() {
  let source = [
    format!("/// {WORD}"),
    format!("fn say() -> String {{ format!(\"{WORD}\") }}"),
    "#[cfg(test)]".to_owned(),
    "mod tests {".to_owned(),
    format!("  const SAID: &str = \"{WORD}\";"),
    "}".to_owned(),
  ]
  .join("\n");

  assert_eq!(
    kinds("crates/sample/src/lib.rs", &source, &[]),
    [(1, "comment"), (2, "literal"), (5, "test")]
  );
}

// "a language no parser here reads is counted unread"
#[test]
fn a_language_no_parser_here_reads_is_counted_unread() {
  assert_eq!(
    kinds("gate/sample.py", &format!("# {WORD}\nprint(\"{WORD}\")"), &[]),
    [(1, "unread"), (2, "unread")]
  );
}

// "the report gives a row to each area, or to each file under a prefix, the largest first"
#[test]
fn the_report_gives_a_row_to_each_area_or_to_each_file_under_a_prefix_the_largest_first() {
  let dir = checkout(&[
    ("app/bot/one.ts", &format!("// {WORD}\nconst a = \"{WORD}\";\n")),
    ("app/bot/two.ts", &format!("const a = \"{WORD}\";\n")),
    ("crates/sample/src/lib.rs", &format!("/// {WORD}\n")),
    ("top.py", &format!("# {WORD}\n")),
  ]);
  let people = ["app/bot/two.ts".to_owned()];

  assert_eq!(
    language_report(dir.path(), None, &people),
    [
      "3 areas  5  comment 2, test 0, people 1, literal 1, unread 1",
      "app/bot  3  comment 1, test 0, people 1, literal 1, unread 0",
      "crates/sample  1  comment 1, test 0, people 0, literal 0, unread 0",
      ".  1  comment 0, test 0, people 0, literal 0, unread 1",
    ]
  );
  assert_eq!(
    language_report(dir.path(), Some("app/"), &people),
    [
      "2 files  3  comment 1, test 0, people 1, literal 1, unread 0",
      "app/bot/one.ts  2  comment 1, test 0, people 0, literal 1, unread 0",
      "app/bot/two.ts  1  comment 0, test 0, people 1, literal 0, unread 0",
    ]
  );
}

// "a line is counted once, however many letters that are not English it holds, of any script"
#[test]
fn a_line_is_counted_once_however_many_letters_that_are_not_english_it_holds() {
  assert_eq!(foreign_line_count(&format!("// {WORD}\nlet a = \"{WORD} {WORD}\";\nlet b = 1;\n")), 2);
  assert_eq!(foreign_line_count("ㄱ\nᄀ\nplain"), 2);
  assert_eq!(foreign_line_count("Привет\nかな\ncafé — 5 µs"), 2);
}

// "a letter named by its escape is not English all the same, in every shape and wherever it stands"
#[test]
fn a_letter_named_by_its_escape_is_not_english_all_the_same_in_every_shape_and_wherever_it_stands() {
  let text = r#"let a = "\u{bcf4}";
let b = "\uBCF4";
let c = "\U0000bcf4";
let d = Regex::new(r"\x{3131}");
// \u{1100} in a comment
let e = "\u{2014}\u00e9\U0001F600";
"#;

  assert_eq!(foreign_line_count(text), 5);
  assert_eq!(kinds("src/one.rs", text, &[])[3..], [(4, "literal"), (5, "comment")]);
}

// "a mark is no letter wherever it stands, and a letter standing between marks is"
#[test]
fn a_mark_is_no_letter_wherever_it_stands_and_a_letter_between_marks_is() {
  for mark in MARKS {
    assert_eq!(foreign_line_count(&format!("let a = \"x{mark}y\";\n")), 0, "{mark}");
  }

  // A mark sets aside no letter standing between two of them, in a literal or in a comment.
  assert_eq!(foreign_line_count(&format!("let a = \"「{WORD}」\";\n")), 1);
  assert_eq!(kinds("src/one.rs", &format!("// 「{WORD}」\n"), &[]), [(1, "comment")]);
}

// "a ledger not yet written allows none, and one that does not read is said to"
#[test]
fn a_ledger_not_yet_written_allows_none_and_one_that_does_not_read_is_said_to() {
  let dir = tempfile::tempdir().unwrap();

  assert_eq!(read_ledger(&dir.path().join("absent.json"), "absent.json").unwrap(), Ledger::new());

  write(dir.path(), "bad.json", "[1, 2]");
  assert!(
    read_ledger(&dir.path().join("bad.json"), "bad.json")
      .unwrap_err()
      .starts_with("bad.json does not read as a ledger: ")
  );
}

// "refuses a file holding more lines that are not English than the ledger allows, a file it does not name
// included"
#[test]
fn refuses_a_file_holding_more_foreign_lines_than_the_ledger_allows_a_file_it_does_not_name_included() {
  let dir = checkout(&[
    ("app/grown.ts", &format!("const a = \"{WORD}\";\nconst b = \"{WORD}\";\n")),
    ("app/new.ts", &format!("// {WORD}\n")),
    ("app/kept.ts", &format!("const a = \"{WORD}\";\n")),
    ("docs/note.md", &format!("{WORD}\n")),
    ("ledger.json", &ledger(&[("app/grown.ts", 1), ("app/kept.ts", 1)])),
  ]);
  let over = "lines hold letters that are not English where the ledger allows";
  let fix = "write it in English, or move it out of the code";

  assert_eq!(
    checkout_language_in_code(dir.path(), Some(&dir.path().join("ledger.json")), "ledger.json").unwrap(),
    LanguageInCode {
      files: 3,
      findings: vec![format!("app/grown.ts: 2 {over} 1: {fix}"), format!("app/new.ts: 1 {over} 0: {fix}"),],
      below: 0,
    }
  );
}

// "passes a file holding fewer, counts it below, and settling lowers it and never raises one"
#[test]
fn passes_a_file_holding_fewer_counts_it_below_and_settling_lowers_it_and_never_raises_one() {
  let dir = checkout(&[
    ("app/shrunk.ts", &format!("const a = \"{WORD}\";\n")),
    ("app/clean.ts", "const a = 1;\n"),
    ("app/grown.ts", &format!("// {WORD}\n// {WORD}\n")),
    (
      "ledger.json",
      &ledger(&[("app/shrunk.ts", 3), ("app/clean.ts", 2), ("app/grown.ts", 1)]),
    ),
  ]);
  let at = dir.path().join("ledger.json");

  assert_eq!(
    checkout_language_in_code(dir.path(), Some(&at), "ledger.json").unwrap(),
    LanguageInCode {
      files: 2,
      findings: vec![
        "app/grown.ts: 2 lines hold letters that are not English where the ledger allows 1: write it in English, or move it out of the code"
          .to_owned()
      ],
      below: 2,
    }
  );
  assert_eq!(
    settle(dir.path(), &at, "ledger.json").unwrap(),
    Settled {
      lowered: 2,
      kept: 2
    }
  );
  assert_eq!(
    std::fs::read_to_string(&at).unwrap(),
    "{\n  \"app/grown.ts\": 1,\n  \"app/shrunk.ts\": 1\n}\n"
  );
}

// "the check reads the ledger at the path the repository declares, under its earlier names too, and says its
// count below it"
#[test]
fn the_check_reads_the_ledger_at_the_path_the_repository_declares_and_says_its_count_below_it() {
  let dir = checkout(&[
    (
      "testbed.toml",
      "testbed = 0\n[check]\nquick = [\"korean\"]\nkorean_ledger = \"meta/korean.json\"\n",
    ),
    ("app/a.ts", &format!("const a = \"{WORD}\";\n")),
    ("meta/korean.json", &ledger(&[("app/a.ts", 2)])),
  ]);
  let checked = language_check(&repository(&dir), &env());

  assert!(!checked.faulted);
  assert_eq!(
    checked.lines,
    [
      "quick check: language (meta/korean.json): 1 files within the ledger, 1 below it: bmo-testbed check language --settle lowers it"
    ]
  );
}
