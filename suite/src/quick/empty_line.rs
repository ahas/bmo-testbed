//! Where a screen says a list or a page holds nothing (docs/checks.md, 「The quick checks」, `empty-line`):
//! such a line is bmo-ui's `EmptyState`, so a screen drawing its own is a fault. A screen's template is read
//! by the tree-sitter HTML grammar, and its conditions and interpolations by oxc.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::{EmptyLineWords, QUICK_CHECKS};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
  BinaryExpression, BinaryOperator, ChainElement, Expression, LogicalOperator, StringLiteral, UnaryOperator,
};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use regex::Regex;
use serde_json::Value;

use super::Findings;
use super::files::{checkout_own_files, is_recorded, is_test_file, read_text};
use super::source::{self, Gap, attribute_parts, children, gap_parts, is_text, node_text, tag_name};

fn words() -> &'static EmptyLineWords {
  &QUICK_CHECKS.empty_line
}

fn pattern(source: &str) -> Regex {
  Regex::new(source).unwrap_or_else(|why| panic!("the testbed's empty-line pattern does not read: {why}"))
}

static KEY_SHAPE: LazyLock<Regex> = LazyLock::new(|| pattern(&words().key_shape));
static EMPTY_KEY: LazyLock<Regex> = LazyLock::new(|| pattern(&words().empty_key));
static MOVED_CLASS: LazyLock<Regex> = LazyLock::new(|| pattern(&words().moved_class));

fn listed(list: &[String], one: &str) -> bool {
  list.iter().any(|item| item == one)
}

// Whether one of the repository's package manifests is the component library's or depends on it.
fn stands_on_library(root: &Path) -> Result<bool, String> {
  let words = words();
  let manifests = checkout_own_files(root, |path| {
    !is_recorded(path) && path.rsplit('/').next() == Some(words.manifest.as_str())
  });

  for manifest in manifests {
    let document: Value = serde_json::from_str(&read_text(root, &manifest)).map_err(|why| {
      fill_marks(&QUICK_CHECKS.unreadable, &[("path", &manifest), ("why", &why.to_string())])
    })?;
    let named = document.get("name").and_then(Value::as_str) == Some(words.package.as_str());
    let depends = words
      .package_lists
      .iter()
      .any(|list| document.get(list).and_then(|listed| listed.get(&words.package)).is_some());

    if named || depends {
      return Ok(true);
    }
  }

  Ok(false)
}

/// Whether a repository owes the check: it stands on the component library, or a manifest that would say does
/// not read.
pub fn owed(root: &Path) -> bool {
  stands_on_library(root) != Ok(false)
}

/// The faults of the checkout's screens and how many it read; none where it does not stand on the library.
pub fn checkout_empty_lines(root: &Path) -> Result<Option<Findings>, String> {
  if !stands_on_library(root)? {
    return Ok(None);
  }

  let words = words();
  let own = format!("{}{}", words.component, words.screen_suffix);
  let screens = checkout_own_files(root, |path| {
    path.ends_with(&words.screen_suffix)
      && !is_recorded(path)
      && !is_test_file(path)
      && path.rsplit('/').next() != Some(own.as_str())
  });
  let findings = screens.iter().flat_map(|path| screen_faults(path, &read_text(root, path))).collect();

  Ok(Some(Findings {
    paths: screens.len(),
    findings,
  }))
}

/// The faults of one screen, in the order of their lines.
pub fn screen_faults(path: &str, text: &str) -> Vec<String> {
  let words = words();
  let Some(tree) = source::parse(tree_sitter_html::LANGUAGE.into(), text) else {
    return Vec::new();
  };
  let mut markers = Vec::new();
  let template: Vec<Node> = children(tree.root_node())
    .into_iter()
    .filter(|block| block.kind() == "element" && tag_name(*block, text) == Some("template"))
    .flat_map(|block| contents(block, text, &mut markers))
    .collect();
  let name = path.rsplit('/').next().unwrap_or_default();
  let mut reading = Reading::default();
  let whole = name.starts_with(&words.empty_file_prefix) && !name.starts_with(&words.component);
  let branch = whole.then(|| reading.open(holds_component(&template)));

  reading.walk(&template, branch);

  let mut faults: Vec<(usize, String)> = reading
    .faults
    .into_iter()
    .map(|(line, said, classes)| {
      (
        line,
        fill_marks(said, &[("path", path), ("line", &line.to_string()), ("classes", &classes)]),
      )
    })
    .collect();

  for marker in markers {
    let said = match (marker.reason, reading.used.contains(&marker.at)) {
      (false, _) => &words.no_reason,
      (true, false) => &words.stale,
      (true, true) => continue,
    };

    faults.push((marker.line, fill_marks(said, &[("path", path), ("line", &marker.line.to_string())])));
  }

  faults.sort_by_key(|(line, _)| *line);
  faults.into_iter().map(|(_, fault)| fault).collect()
}

// A comment saying why a place differs, at the offset it stands at.
#[derive(Clone, Copy)]
struct Marker {
  at: usize,
  line: usize,
  reason: bool,
}

struct Element<'t> {
  tag: &'t str,
  line: usize,
  attributes: Vec<(&'t str, &'t str)>,
  children: Vec<Node<'t>>,
}

enum Node<'t> {
  Words,
  Shown(&'t str),
  Element(Element<'t>),
  Comment(Option<Marker>),
}

fn marker(node: tree_sitter::Node, text: &str) -> Option<Marker> {
  let said = node_text(node, text).strip_prefix("<!--")?.strip_suffix("-->")?.trim();
  let rest = said.strip_prefix(&words().marker)?;
  let reason = match rest.strip_prefix(':') {
    Some(reason) => !reason.trim().is_empty(),
    None if rest.is_empty() => false,
    None => return None,
  };

  Some(Marker {
    at: node.start_byte(),
    line: node.start_position().row + 1,
    reason,
  })
}

// What stands between an element's tags, every marker comment among it gathered into `markers` as well.
fn contents<'t>(element: tree_sitter::Node, text: &'t str, markers: &mut Vec<Marker>) -> Vec<Node<'t>> {
  let mut nodes = Vec::new();
  let mut gap: Option<(usize, usize)> = None;
  let flush = |nodes: &mut Vec<Node<'t>>, gap: &mut Option<(usize, usize)>| {
    if let Some((from, to)) = gap.take() {
      nodes.extend(gap_parts(text, from, to).into_iter().map(|part| match part {
        Gap::Words(..) => Node::Words,
        Gap::Shown(_, source) => Node::Shown(source),
      }));
    }
  };

  for child in children(element) {
    if is_text(child) {
      gap = Some((gap.map_or(child.start_byte(), |(from, _)| from), child.end_byte()));
      continue;
    }

    flush(&mut nodes, &mut gap);

    match child.kind() {
      "element" => nodes.push(Node::Element(read_element(child, text, markers))),
      "comment" => {
        let found = marker(child, text);

        markers.extend(found);
        nodes.push(Node::Comment(found));
      }
      _ => {}
    }
  }

  flush(&mut nodes, &mut gap);
  nodes
}

fn read_element<'t>(element: tree_sitter::Node, text: &'t str, markers: &mut Vec<Marker>) -> Element<'t> {
  let attributes = children(element)
    .into_iter()
    .filter(|child| matches!(child.kind(), "start_tag" | "self_closing_tag"))
    .flat_map(children)
    .filter(|child| child.kind() == "attribute")
    .map(|attribute| {
      let (name, value) = attribute_parts(attribute, text);
      // An empty quoted value is read as the quotes themselves.
      let value = value.filter(|value| value.kind() == "attribute_value");

      (name, value.map_or("", |value| &text[value.byte_range()]))
    })
    .collect();

  Element {
    tag: tag_name(element, text).unwrap_or_default(),
    line: element.start_position().row + 1,
    attributes,
    children: contents(element, text, markers),
  }
}

impl<'t> Element<'t> {
  fn attribute(&self, name: &str) -> Option<&'t str> {
    self.attributes.iter().find(|(one, _)| *one == name).map(|(_, value)| *value)
  }

  fn classes(&self) -> impl Iterator<Item = &'t str> {
    self.attribute("class").unwrap_or_default().split_whitespace()
  }

  fn fills_empty_slot(&self) -> bool {
    let slot = &words().empty_slot;
    let names = [format!("#{slot}"), format!("v-slot:{slot}")];

    self.tag == "template" && self.attributes.iter().any(|(name, _)| names.iter().any(|one| one == name))
  }
}

fn holds_component(nodes: &[Node]) -> bool {
  nodes.iter().any(|node| match node {
    Node::Element(element) => element.tag == words().component || holds_component(&element.children),
    _ => false,
  })
}

// The words and interpolations of an element holding nothing but them and elements that only dress them.
fn only_words<'a, 't>(element: &'a Element<'t>, said: &mut Vec<&'a Node<'t>>) -> bool {
  element.children.iter().all(|node| match node {
    Node::Words | Node::Shown(_) => {
      said.push(node);
      true
    }
    Node::Element(inner) => listed(&words().inline_tags, inner.tag) && only_words(inner, said),
    Node::Comment(_) => true,
  })
}

// Where each element of a run of siblings stands in the chain of conditions: whether it has a condition, and
// whether its branch is one that says nothing is there.
#[derive(Default)]
struct Chain<'t> {
  conditions: Vec<&'t str>,
}

impl<'t> Chain<'t> {
  fn next(&mut self, element: &Element<'t>) -> Option<bool> {
    let negated = |conditions: &[&str], held: &str| {
      conditions.iter().any(|condition| says_empty(condition, true, held))
    };

    if let Some(condition) = element.attribute("v-if") {
      self.conditions = vec![condition];
      Some(says_empty(condition, false, ""))
    } else if let Some(condition) = element.attribute("v-else-if") {
      let empty = says_empty(condition, false, "") || negated(&self.conditions, condition);

      self.conditions.push(condition);
      Some(empty)
    } else if element.attribute("v-else").is_some() {
      Some(negated(&self.conditions, ""))
    } else {
      self.conditions.clear();
      None
    }
  }
}

// An element whose text holds a `template` branch saying nothing is there.
fn holds_empty_template(element: &Element) -> bool {
  let mut chain = Chain::default();

  element.children.iter().any(|node| match node {
    Node::Element(inner) => {
      let empty = chain.next(inner) == Some(true);

      (empty && inner.tag == "template") || holds_empty_template(inner)
    }
    _ => false,
  })
}

#[derive(Default)]
struct Reading {
  // One flag to each empty branch met: whether its line has been met.
  met: Vec<bool>,
  // The offsets of the markers that excused a fault.
  used: HashSet<usize>,
  faults: Vec<(usize, &'static str, String)>,
}

impl Reading {
  fn open(&mut self, met: bool) -> usize {
    self.met.push(met);
    self.met.len() - 1
  }

  fn fault(&mut self, line: usize, marker: Option<Marker>, said: &'static str, classes: String) {
    match marker.filter(|marker| marker.reason) {
      Some(marker) => {
        self.used.insert(marker.at);
      }
      None => self.faults.push((line, said, classes)),
    }
  }

  fn walk(&mut self, nodes: &[Node], branch: Option<usize>) {
    let mut chain = Chain::default();
    let mut marker = None;

    for node in nodes {
      match node {
        Node::Comment(found) => marker = *found,
        Node::Words | Node::Shown(_) => marker = None,
        Node::Element(element) => {
          let branch = match chain.next(element) {
            Some(empty) => empty.then(|| self.open(holds_component(&element.children))),
            // A component without a condition of its own decides for itself what it shows.
            None if element.tag.starts_with(|first: char| first.is_ascii_uppercase()) => None,
            None => branch,
          };

          self.element(element, branch, marker.take());
        }
      }
    }
  }

  fn element(&mut self, element: &Element, branch: Option<usize>, marker: Option<Marker>) {
    let words = words();

    if element.tag == words.component {
      let moved: Vec<&str> = element.classes().filter(|class| MOVED_CLASS.is_match(class)).collect();

      if !moved.is_empty() {
        self.fault(element.line, marker, &words.moved, moved.join(" "));
      }

      if let Some(branch) = branch {
        self.met[branch] = true;
      }

      return;
    }

    if listed(&words.passed_tags, element.tag) {
      return;
    }

    let branch = if element.fills_empty_slot() {
      Some(self.open(holds_component(&element.children)))
    } else {
      branch
    };
    let mut said = Vec::new();
    let line_of_words =
      only_words(element, &mut said) && !said.is_empty() && listed(&words.block_tags, element.tag);

    if !line_of_words {
      self.walk(&element.children, branch);
      return;
    }

    if element.classes().any(|class| listed(&words.excused_classes, class)) {
      return;
    }

    let first_of_branch = branch.is_some_and(|branch| !self.met[branch]);
    let empty_key = matches!(said.as_slice(), [Node::Shown(source)] if translates_empty_key(source));

    if holds_empty_template(element) || first_of_branch || empty_key {
      if let Some(branch) = branch {
        self.met[branch] = true;
      }

      self.fault(element.line, marker, &words.hit, String::new());
    }
  }
}

// Whether the condition being true, or false where `negated`, means nothing is there. `held` is the condition
// of the branch the reading stands in, whose own conjuncts are true there.
fn says_empty(condition: &str, negated: bool, held: &str) -> bool {
  let allocator = Allocator::default();
  let held_allocator = Allocator::default();
  let Ok(expression) = Parser::new(&allocator, condition, SourceType::ts()).parse_expression() else {
    return false;
  };
  let mut known = Vec::new();

  if let Ok(held_expression) = Parser::new(&held_allocator, held, SourceType::ts()).parse_expression() {
    known = conjuncts(&held_expression).into_iter().map(|one| spelled(one, held)).collect();
  }

  Condition {
    source: condition,
    known,
  }
  .says(&expression, negated)
}

fn spelled<'s>(expression: &Expression, source: &'s str) -> &'s str {
  &source[expression.span().start as usize..expression.span().end as usize]
}

fn conjuncts<'e, 'a>(expression: &'e Expression<'a>) -> Vec<&'e Expression<'a>> {
  match expression {
    Expression::ParenthesizedExpression(inner) => conjuncts(&inner.expression),
    Expression::LogicalExpression(both) if both.operator == LogicalOperator::And => {
      [conjuncts(&both.left), conjuncts(&both.right)].concat()
    }
    other => vec![other],
  }
}

struct Condition<'s> {
  source: &'s str,
  known: Vec<&'s str>,
}

impl Condition<'_> {
  fn says(&self, expression: &Expression, negated: bool) -> bool {
    match expression {
      Expression::ParenthesizedExpression(inner) => self.says(&inner.expression, negated),
      Expression::UnaryExpression(one) if one.operator == UnaryOperator::LogicalNot => {
        self.says(&one.argument, !negated)
      }
      // `!(a && b)` means nothing is there only where every other conjunct is true in this branch.
      Expression::LogicalExpression(both) if both.operator == LogicalOperator::And && negated => {
        let all = conjuncts(expression);

        all.iter().any(|one| self.says(one, true))
          && all
            .iter()
            .all(|one| self.says(one, true) || self.known.contains(&spelled(one, self.source)))
      }
      Expression::LogicalExpression(both) if both.operator != LogicalOperator::Coalesce => {
        let left = self.says(&both.left, negated);
        let right = self.says(&both.right, negated);

        // `a && b` and `!(a || b)` need one side to say so, `a || b` both.
        if (both.operator == LogicalOperator::And) != negated {
          left || right
        } else {
          left && right
        }
      }
      Expression::BinaryExpression(compared) => compares_count(compared, negated),
      other => match member_name(other) {
        Some((name, true)) if listed(&words().counted, name) => negated,
        Some((name, _)) if words().empty_names.iter().any(|one| one.eq_ignore_ascii_case(name)) => !negated,
        _ => false,
      },
    }
  }
}

// A count compared with 0 or 1.
fn compares_count(compared: &BinaryExpression, negated: bool) -> bool {
  use BinaryOperator as Is;

  let counts = matches!(member_name(&compared.left), Some((name, true)) if listed(&words().counted, name));
  let Expression::NumericLiteral(number) = &compared.right else {
    return false;
  };

  if !counts {
    return false;
  }

  let against = |value: f64| (number.value - value).abs() < f64::EPSILON;
  let operator = compared.operator;
  let none = (against(0.0) && matches!(operator, Is::StrictEquality | Is::Equality | Is::LessEqualThan))
    || (against(1.0) && operator == Is::LessThan);
  let some = (against(0.0) && matches!(operator, Is::GreaterThan | Is::StrictInequality | Is::Inequality))
    || (against(1.0) && operator == Is::GreaterEqualThan);

  if negated { some } else { none }
}

// The name an expression is read by, and whether it is a member of something.
fn member_name<'e>(expression: &'e Expression) -> Option<(&'e str, bool)> {
  match expression {
    Expression::Identifier(name) => Some((name.name.as_str(), false)),
    Expression::StaticMemberExpression(member) => Some((member.property.name.as_str(), true)),
    Expression::ParenthesizedExpression(inner) => member_name(&inner.expression),
    Expression::TSNonNullExpression(inner) => member_name(&inner.expression),
    Expression::ChainExpression(chain) => match &chain.expression {
      ChainElement::StaticMemberExpression(member) => Some((member.property.name.as_str(), true)),
      ChainElement::TSNonNullExpression(inner) => member_name(&inner.expression),
      _ => None,
    },
    _ => None,
  }
}

#[derive(Default)]
struct Keys {
  found: Vec<String>,
}

impl<'a> Visit<'a> for Keys {
  fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
    if KEY_SHAPE.is_match(&it.value) {
      self.found.push(it.value.to_string());
    }
  }
}

// Whether an interpolation translates a key that says nothing is there, or one of several that all do.
fn translates_empty_key(source: &str) -> bool {
  let allocator = Allocator::default();
  let Ok(expression) = Parser::new(&allocator, source, SourceType::ts()).parse_expression() else {
    return false;
  };
  let Expression::CallExpression(call) = &expression else {
    return false;
  };

  if !member_name(&call.callee).is_some_and(|(name, _)| listed(&words().translators, name)) {
    return false;
  }

  let mut keys = Keys::default();

  keys.visit_expression(&expression);
  !keys.found.is_empty() && keys.found.iter().all(|key| EMPTY_KEY.is_match(key))
}
