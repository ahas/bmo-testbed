//! The empty-line check (docs/checks.md, 「The quick checks」): which lines a screen draws for itself in a place
//! with nothing in it, which it may, and which repositories owe the check.

use bmo_testbed_core::policy::deploy_steps::DeployStep;
use bmo_testbed_suite::quick::empty_line::screen_faults;
use bmo_testbed_suite::quick::enabled_checks;
use bmo_testbed_suite::static_check::check_steps;

use crate::quick::{checkout, env, repository};

fn screen(body: &str) -> String {
  format!("<template>\n{body}\n</template>\n")
}

fn lines_at(path: &str, body: &str) -> Vec<usize> {
  screen_faults(path, &screen(body))
    .iter()
    .map(|fault| fault.split(':').nth(1).unwrap().parse::<usize>().unwrap() - 1)
    .collect()
}

fn lines(body: &str) -> Vec<usize> {
  lines_at("app/components/Sample.vue", body)
}

// "the first line of a branch whose condition says nothing is there is a fault"
#[test]
fn the_first_line_of_a_branch_whose_condition_says_nothing_is_there_is_a_fault() {
  for condition in [
    "rows.length === 0",
    "rows.size < 1",
    "!overview?.works.length",
    "isEmpty",
    "props.read && !rows.length",
  ] {
    assert_eq!(lines(&format!("<p v-if=\"{condition}\">{{{{ words }}}}</p>")), [1], "{condition}");
  }

  assert_eq!(lines("<ul v-if=\"rows.length > 0\"></ul>\n<p v-else>Nothing yet</p>"), [2]);
  assert_eq!(
    lines("<ul v-if=\"rows.length\"></ul>\n<!-- kept -->\n<p v-else-if=\"ready\">Nothing yet</p>"),
    [3]
  );
  assert_eq!(
    lines(
      "<div v-if=\"!rows.length\">\n<UIcon name=\"a\" />\n<p>Nothing <b>yet</b></p>\n<p>Add one</p>\n</div>"
    ),
    [3]
  );
}

// "a compound condition counts only the part the branch itself does not hold true"
#[test]
fn a_compound_condition_counts_only_the_part_the_branch_does_not_hold_true() {
  let held =
    "<ul v-if=\"props.read && rows.length > 0\"></ul>\n<p v-else-if=\"props.read\">{{ words }}</p>";
  let not_held = "<ul v-if=\"props.read && rows.length > 0\"></ul>\n<p v-else>{{ words }}</p>";

  assert_eq!(lines(held), [2]);
  assert!(lines(not_held).is_empty());
  assert_eq!(lines("<p v-if=\"a.length === 0 || b.length === 0\">x</p>"), [1]);
  assert!(lines("<p v-if=\"a.length === 0 || b.length > 0\">x</p>").is_empty());
}

// "a key that says nothing is there, an empty slot, an Empty file and a template branch are faults"
#[test]
fn a_key_an_empty_slot_an_empty_file_and_a_template_branch_are_faults() {
  assert_eq!(lines("<p>{{ $t(\"mail.status.no_accounts\") }}</p>"), [1]);
  assert_eq!(lines("<p>{{ i18n.t(mine ? \"a.empty.mine\" : \"a.b.none\") }}</p>"), [1]);
  assert!(lines("<p>{{ $t(mine ? \"a.b.none\" : \"a.b.title\") }}</p>").is_empty());
  assert_eq!(lines("<UTable>\n<template #empty>\n<div>Nothing</div>\n</template>\n</UTable>"), [3]);
  assert_eq!(lines_at("app/components/EmptyList.vue", "<p>{{ props.words }}</p>"), [1]);
  assert_eq!(
    lines(
      "<p>\n<template v-if=\"!found.length\">{{ none }}</template>\n<template v-else>{{ count }}</template>\n</p>"
    ),
    [1]
  );
}

// "EmptyState moved off the centre is a fault, equal side space is not"
#[test]
fn a_component_moved_off_the_centre_is_a_fault_and_equal_side_space_is_not() {
  let moved = ["text-left", "sm:text-end", "ps-4", "mx-3", "-ml-2"];

  for class in moved {
    assert_eq!(lines(&format!("<EmptyState class=\"{class}\" :text=\"words\" />")), [1], "{class}");
  }

  assert!(lines("<EmptyState class=\"p-4 px-2 py-6 mt-2 text-sm\" :text=\"words\" />").is_empty());
}

// "a value's own cell, a failure, a branch EmptyState stands in and a component's own content pass"
#[test]
fn a_value_cell_a_failure_a_branch_with_the_component_and_a_components_content_pass() {
  for body in [
    "<dd><p v-if=\"!names.length\">None</p></dd>",
    "<span v-if=\"!names.length\">None</span>",
    "<p v-if=\"!rows.length\" class=\"text-error\">{{ $t(\"a.b.none\") }}</p>",
    "<div v-if=\"!rows.length\">\n<p>Title</p>\n<EmptyState :text=\"words\" />\n</div>",
    "<div v-if=\"!rows.length\">\n<UCard>\n<p>Its own words</p>\n</UCard>\n</div>",
    "<p v-if=\"rows.length\">Some</p>",
    "<p v-if=\"loading\">Reading</p>",
  ] {
    assert!(lines(body).is_empty(), "{body}");
  }
}

// "a reason excuses the element it stands before; an empty one and one excusing nothing are faults"
#[test]
fn a_reason_excuses_its_element_and_an_empty_or_unused_one_is_a_fault() {
  let excused = "<!-- empty-line: one value of a person -->\n<p v-if=\"!hours.length\">None</p>";
  let blank = "<!-- empty-line: -->\n<p v-if=\"!hours.length\">None</p>";
  let unused = "<!-- empty-line: kept for later -->\n<p>Words</p>";
  let apart = "<!-- empty-line: too early -->\n<hr />\n<p v-if=\"!hours.length\">None</p>";

  assert!(lines(excused).is_empty());
  assert_eq!(lines(blank), [1, 2]);
  assert_eq!(lines(unused), [1]);
  assert_eq!(lines(apart), [1, 3]);
}

// "a repository standing on bmo-ui owes the check with no declaration, and its step is planned"
#[test]
fn a_repository_standing_on_the_library_owes_the_check_with_no_declaration() {
  let dir = checkout(&[
    ("testbed.toml", "testbed = 0\n"),
    ("client/package.json", r#"{"dependencies": {"bmo-ui": "1"}}"#),
    ("client/app/A.vue", "<template><p v-if=\"!a.length\">None</p></template>\n"),
    ("client/app/EmptyState.vue", "<template><p v-if=\"!a.length\">None</p></template>\n"),
    ("client/tests/B.vue", "<template><p v-if=\"!a.length\">None</p></template>\n"),
  ]);
  let repo = repository(&dir);
  let checks = enabled_checks(&repo, &env());

  assert_eq!(checks.len(), 1);
  assert!(checks[0].faulted);
  assert_eq!(checks[0].lines[0], "quick check: empty-line: 1 to fix");
  assert!(checks[0].lines[1].starts_with("  client/app/A.vue:1: "));
  assert_eq!(
    check_steps(&repo, None).iter().map(|step| step.id.as_str()).collect::<Vec<_>>(),
    [DeployStep::Quick.name()]
  );
}

// "a repository not standing on bmo-ui is told nothing and owes no step"
#[test]
fn a_repository_not_standing_on_the_library_is_told_nothing() {
  let dir = checkout(&[
    ("testbed.toml", "testbed = 0\n"),
    ("package.json", r#"{"name": "other", "dependencies": {"vue": "3"}}"#),
    ("app/A.vue", "<template><p v-if=\"!a.length\">None</p></template>\n"),
  ]);
  let repo = repository(&dir);

  assert!(enabled_checks(&repo, &env()).is_empty());
  assert!(check_steps(&repo, None).is_empty());
}
