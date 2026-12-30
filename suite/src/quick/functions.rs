//! The functions of a source file and the lines each one holds (docs/checks.md, 「The quick checks」): from
//! the first line of its signature to its closing line, blank lines and lines holding only a comment left
//! out. A function inside another counts in the outer one, so only the outermost are answered. Each language
//! is read by its own parser.

use std::ops::Range;

use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{Argument, AssignmentTarget, CallExpression, Expression, PropertyKey};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::tokenizer::{Location, Token, TokenWithSpan, Tokenizer, Whitespace};
use tree_sitter::Node;

use super::source::{children, every_node, node_text, parse, script_attribute, script_body};

/// A function of a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
  /// The name with what it belongs to, as `Type::name` or `Class.method`.
  pub name: String,
  /// The line the signature opens on, counted from one.
  pub line: usize,
  /// The counted lines, each trimmed.
  pub counted: Vec<String>,
}

/// A text its parser cannot read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unread;

// A function as a parser finds it: its name and the bytes from its signature to its end.
struct Found {
  name: String,
  span: Range<usize>,
}

// What a parser found: the functions and the bytes that are no code.
#[derive(Default)]
struct Parts {
  found: Vec<Found>,
  comments: Vec<Range<usize>>,
}

impl Parts {
  // The parts of a text standing inside a larger one from `offset` on.
  fn add(&mut self, inner: Parts, offset: usize) {
    let moved = |span: Range<usize>| span.start + offset..span.end + offset;

    self.found.extend(inner.found.into_iter().map(|one| Found {
      name: one.name,
      span: moved(one.span),
    }));
    self.comments.extend(inner.comments.into_iter().map(moved));
  }

  // Each function with its counted lines.
  fn counted(self, text: &str) -> Vec<Function> {
    let mut code = text.as_bytes().to_vec();

    for span in &self.comments {
      for byte in code[span.clone()].iter_mut().filter(|byte| **byte != b'\n') {
        *byte = b' ';
      }
    }

    let code = String::from_utf8_lossy(&code);
    let lines: Vec<&str> = code.split('\n').collect();
    let starts: Vec<usize> =
      std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect();
    let row = |at: usize| starts.partition_point(|start| *start <= at) - 1;

    self
      .found
      .into_iter()
      .map(|one| {
        let first = row(one.span.start);
        let last = row(one.span.end.saturating_sub(1).max(one.span.start));
        let counted = lines[first..=last]
          .iter()
          .map(|line| line.trim())
          .filter(|line| !line.is_empty())
          .map(str::to_owned)
          .collect();

        Function {
          name: one.name,
          line: first + 1,
          counted,
        }
      })
      .collect()
  }
}

/// A language whose functions are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
  Rust,
  Script {
    tsx: bool,
  },
  /// A Vue screen, whose scripts stand at the top.
  Screen,
  /// An HTML page, whose scripts stand anywhere in it.
  Page,
  Python,
  Shell,
  PowerShell,
  Swift,
  Sql,
}

impl Language {
  /// The language a file is written in: by its extension, and a shell script with none by its first line.
  pub fn of(path: &str, text: &str) -> Option<Self> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some((_, extension)) = name.rsplit_once('.') else {
      return names_a_shell(text).then_some(Self::Shell);
    };

    match extension {
      "rs" => Some(Self::Rust),
      "ts" | "mts" | "cts" | "js" | "mjs" | "cjs" => Some(Self::Script { tsx: false }),
      "tsx" | "jsx" => Some(Self::Script { tsx: true }),
      "vue" => Some(Self::Screen),
      "html" => Some(Self::Page),
      "py" => Some(Self::Python),
      "sh" | "bash" | "zsh" => Some(Self::Shell),
      "ps1" | "psm1" => Some(Self::PowerShell),
      "swift" => Some(Self::Swift),
      "sql" => Some(Self::Sql),
      _ => None,
    }
  }

  /// The outermost functions of a text written in this language.
  pub fn functions(self, text: &str) -> Result<Vec<Function>, Unread> {
    let parts = match self {
      Self::Script { tsx } => script_parts(text, tsx)?,
      Self::Screen | Self::Page => markup_parts(text, self == Self::Page)?,
      Self::Sql => sql_parts(text)?,
      Self::Rust | Self::Python | Self::Shell | Self::PowerShell | Self::Swift => tree_parts(self, text)?,
    };

    Ok(parts.counted(text))
  }

  // The grammar of a language read as a syntax tree.
  fn grammar(self) -> Option<tree_sitter::Language> {
    match self {
      Self::Rust => Some(tree_sitter_rust::LANGUAGE.into()),
      Self::Python => Some(tree_sitter_python::LANGUAGE.into()),
      Self::Shell => Some(tree_sitter_bash::LANGUAGE.into()),
      Self::PowerShell => Some(tree_sitter_powershell::LANGUAGE.into()),
      Self::Swift => Some(tree_sitter_swift::LANGUAGE.into()),
      Self::Script { .. } | Self::Screen | Self::Page | Self::Sql => None,
    }
  }

  // The name of a node that is a function.
  fn function(self, node: Node, text: &str) -> Option<String> {
    let named = |field: &str| node.child_by_field_name(field).map(|name| node_text(name, text).to_owned());

    match (self, node.kind()) {
      (Self::Rust | Self::Python | Self::Shell, "function_item" | "function_definition") => named("name"),
      // Every arm bears the macro's name, so that an arm added before another renames none.
      (Self::Rust, "macro_rule") => {
        let name = node.parent()?.child_by_field_name("name")?;

        Some(format!("{}!", node_text(name, text)))
      }
      (Self::PowerShell, "function_statement") => child_text(node, "function_name", text),
      (Self::PowerShell, "class_method_definition") => child_text(node, "simple_name", text),
      (Self::Swift, "function_declaration" | "init_declaration") => named("name"),
      (Self::Swift, "deinit_declaration") => Some("deinit".to_owned()),
      (Self::Swift, "property_declaration") => {
        has_child(node, &["computed_property", "willset_didset_block"]).then(|| named("name"))?
      }
      (Self::Swift, "subscript_declaration") => Some("subscript".to_owned()),
      _ => None,
    }
  }

  // The name of a node whose functions belong to it.
  fn owner(self, node: Node, text: &str) -> Option<String> {
    let field = match (self, node.kind()) {
      (Self::Rust, "impl_item") => "type",
      (Self::Rust, "trait_item" | "mod_item")
      | (Self::Python, "class_definition")
      | (Self::Swift, "class_declaration" | "protocol_declaration") => "name",
      (Self::PowerShell, "class_statement") => return child_text(node, "simple_name", text),
      _ => return None,
    };

    node.child_by_field_name(field).map(|name| node_text(name, text).to_owned())
  }

  // The bytes of a node that is no code: a comment, and a Python docstring.
  fn comment(self, node: Node) -> Option<Range<usize>> {
    if matches!(node.kind(), "comment" | "line_comment" | "block_comment" | "multiline_comment") {
      return Some(node.byte_range());
    }

    if self != Self::Python || !matches!(node.kind(), "function_definition" | "class_definition") {
      return None;
    }

    let body = node.child_by_field_name("body")?;
    let first = children(body).into_iter().find(|child| child.kind() != "comment")?;
    let docstring = first.kind() == "expression_statement"
      && first.named_child_count() == 1
      && first.named_child(0).is_some_and(|said| said.kind() == "string");

    docstring.then(|| first.byte_range())
  }

  fn joined(self, owners: &[String], name: String) -> String {
    let joiner = if self == Self::Rust { "::" } else { "." };

    owners.iter().chain([&name]).map(String::as_str).collect::<Vec<_>>().join(joiner)
  }
}

// Whether a first line runs a shell, directly or through `env`.
fn names_a_shell(text: &str) -> bool {
  let Some(line) = text.lines().next().and_then(|line| line.strip_prefix("#!")) else {
    return false;
  };
  let mut words = line.split_whitespace().map(|word| word.rsplit('/').next().unwrap_or(word));
  let program = match words.next() {
    Some("env") => words.find(|word| !word.starts_with('-') && !word.contains('=')),
    first => first,
  };

  matches!(program, Some("sh" | "bash" | "zsh" | "dash"))
}

fn child_text(node: Node, kind: &str, text: &str) -> Option<String> {
  children(node)
    .into_iter()
    .find(|child| child.kind() == kind)
    .map(|child| node_text(child, text).to_owned())
}

fn has_child(node: Node, kinds: &[&str]) -> bool {
  children(node).iter().any(|child| kinds.contains(&child.kind()))
}

// Where a signature opens: past the attributes a grammar keeps inside the function's node.
fn signature_start(node: Node) -> usize {
  let attribute = |kind: &str| matches!(kind, "attribute" | "comment" | "multiline_comment");

  children(node)
    .into_iter()
    .flat_map(|child| if child.kind() == "modifiers" { children(child) } else { vec![child] })
    .find(|child| !attribute(child.kind()))
    .map_or(node.start_byte(), |child| child.start_byte())
}

fn outermost(language: Language, node: Node, text: &str, owners: &mut Vec<String>, found: &mut Vec<Found>) {
  if let Some(name) = language.function(node, text) {
    found.push(Found {
      name: language.joined(owners, name),
      span: signature_start(node)..node.end_byte(),
    });
    return;
  }

  let owner = language.owner(node, text);
  let owned = owner.is_some();

  owners.extend(owner);

  for child in children(node) {
    outermost(language, child, text, owners, found);
  }

  if owned {
    owners.pop();
  }
}

fn tree_parts(language: Language, text: &str) -> Result<Parts, Unread> {
  let tree = language.grammar().and_then(|grammar| parse(grammar, text)).ok_or(Unread)?;

  if tree.root_node().has_error() {
    return Err(Unread);
  }

  let mut parts = Parts {
    found: Vec::new(),
    comments: every_node(&tree).into_iter().filter_map(|node| language.comment(node)).collect(),
  };

  outermost(language, tree.root_node(), text, &mut Vec::new(), &mut parts.found);
  Ok(parts)
}

// The names along a callee: `describe.each(table)` is `describe` and `each`.
fn callee_path<'a>(callee: &Expression<'a>) -> Vec<&'a str> {
  match callee {
    Expression::Identifier(name) => vec![name.name.as_str()],
    Expression::StaticMemberExpression(member) => {
      let mut path = callee_path(&member.object);

      path.push(member.property.name.as_str());
      path
    }
    Expression::ComputedMemberExpression(member) => callee_path(&member.object),
    Expression::CallExpression(call) => callee_path(&call.callee),
    Expression::TaggedTemplateExpression(tagged) => callee_path(&tagged.tag),
    _ => Vec::new(),
  }
}

// Whether a call only groups what its function values hold.
fn groups(call: &CallExpression) -> bool {
  let words = &QUICK_CHECKS.function_length.test_groups;

  callee_path(&call.callee).iter().any(|name| words.iter().any(|word| word == name))
}

fn key_name(key: &PropertyKey) -> Option<String> {
  key.name().map(|name| name.into_owned())
}

// The outermost functions of a script, found by the nodes above each.
struct Scripts<'a, 't> {
  text: &'t str,
  above: Vec<AstKind<'a>>,
  // How many nodes stood above the function being passed through.
  inside: Option<usize>,
  found: Vec<Found>,
}

impl<'a> Scripts<'a, '_> {
  // The names the nodes above give what stands under them.
  fn owners(&self) -> Vec<String> {
    self
      .above
      .iter()
      .filter_map(|kind| match kind {
        AstKind::VariableDeclarator(one) => one.id.get_identifier_name().map(|name| name.to_string()),
        AstKind::ObjectProperty(one) => key_name(&one.key),
        AstKind::PropertyDefinition(one) => key_name(&one.key),
        AstKind::MethodDefinition(one) => key_name(&one.key),
        AstKind::Class(one) => one.id.as_ref().map(|id| id.name.to_string()),
        AstKind::AssignmentExpression(one) => match &one.left {
          AssignmentTarget::AssignmentTargetIdentifier(name) => Some(name.name.to_string()),
          left => Some(self.text[left.span().start as usize..left.span().end as usize].to_owned()),
        },
        _ => None,
      })
      .collect()
  }

  // Takes a function met outside any other, unless it is the body of a test group.
  fn met(&mut self, span: Span, own: Option<&str>) {
    let parent = self.above.last();
    let call = match parent {
      Some(AstKind::CallExpression(call)) if call.callee.span() != span => Some(*call),
      _ => None,
    };

    if call.is_some_and(groups) {
      return;
    }

    let mut names = self.owners();
    let title = call.and_then(|call| match call.arguments.first().and_then(Argument::as_expression) {
      Some(Expression::StringLiteral(title)) => Some(title.value.as_str()),
      _ => None,
    });

    if let Some(call) = call
      && (title.is_some() || names.is_empty())
    {
      let callee = callee_path(&call.callee).join(".");

      names = vec![title.map_or(callee.clone(), |title| format!("{callee} \"{title}\""))];
    } else if let Some(own) = own
      && names.last().is_none_or(|last| last != own)
    {
      names.push(own.to_owned());
    }

    // A method's and a binding's signature opens at its name, before the value's own span.
    let start = match parent {
      Some(AstKind::MethodDefinition(one)) => one.key.span().start,
      Some(AstKind::PropertyDefinition(one)) => one.key.span().start,
      Some(AstKind::ObjectProperty(one)) => one.key.span().start,
      Some(AstKind::VariableDeclarator(one)) => one.span.start,
      _ => span.start,
    };

    if names.is_empty() {
      names.push("default".to_owned());
    }

    self.inside = Some(self.above.len());
    self.found.push(Found {
      name: names.join("."),
      span: start as usize..span.end as usize,
    });
  }
}

impl<'a> Visit<'a> for Scripts<'a, '_> {
  fn enter_node(&mut self, kind: AstKind<'a>) {
    if self.inside.is_none() {
      match kind {
        AstKind::Function(one) if one.body.is_some() => {
          self.met(one.span, one.id.as_ref().map(|id| id.name.as_str()));
        }
        AstKind::ArrowFunctionExpression(one) => self.met(one.span, None),
        _ => {}
      }
    }

    self.above.push(kind);
  }

  fn leave_node(&mut self, _kind: AstKind<'a>) {
    self.above.pop();

    if self.inside == Some(self.above.len()) {
      self.inside = None;
    }
  }
}

fn script_parts(text: &str, tsx: bool) -> Result<Parts, Unread> {
  let allocator = Allocator::default();
  let kind = if tsx { SourceType::tsx() } else { SourceType::ts() };
  let parsed = Parser::new(&allocator, text, kind).parse();

  if parsed.fatal_error {
    return Err(Unread);
  }

  let mut scripts = Scripts {
    text,
    above: Vec::new(),
    inside: None,
    found: Vec::new(),
  };

  scripts.visit_program(&parsed.program);

  let comments = parsed.program.comments.iter();

  Ok(Parts {
    found: scripts.found,
    comments: comments.map(|one| one.span.start as usize..one.span.end as usize).collect(),
  })
}

// The scripts of a screen or a page; a page's data blocks, by their `type`, are no code.
fn markup_parts(text: &str, page: bool) -> Result<Parts, Unread> {
  let tree = parse(tree_sitter_html::LANGUAGE.into(), text).ok_or(Unread)?;
  let blocks = if page { every_node(&tree) } else { children(tree.root_node()) };
  let mut parts = Parts::default();

  for block in blocks.into_iter().filter(|node| node.kind() == "script_element") {
    let kind = script_attribute(block, text, "type").unwrap_or_default();

    if !matches!(kind, "" | "module" | "text/javascript" | "application/javascript") {
      continue;
    }

    if let Some((body, tsx)) = script_body(block, text) {
      parts.add(script_parts(node_text(body, text), tsx)?, body.start_byte());
    }
  }

  Ok(parts)
}

// The byte a tokenizer's location stands at, its column counted in characters.
fn byte_at(text: &str, starts: &[usize], location: Location) -> usize {
  let start = starts[(location.line as usize).saturating_sub(1).min(starts.len() - 1)];
  let column = (location.column as usize).saturating_sub(1);

  text[start..].char_indices().nth(column).map_or(text.len(), |(at, _)| start + at)
}

struct Sql<'t> {
  text: &'t str,
  starts: Vec<usize>,
}

impl Sql<'_> {
  fn span(&self, token: &TokenWithSpan) -> Range<usize> {
    byte_at(self.text, &self.starts, token.span.start)..byte_at(self.text, &self.starts, token.span.end)
  }

  // The comments of the statements, those inside a dollar-quoted body too.
  fn comments(&self, tokens: &[TokenWithSpan], found: &mut Vec<Range<usize>>) {
    for token in tokens {
      match &token.token {
        Token::Whitespace(Whitespace::SingleLineComment { .. } | Whitespace::MultiLineComment(_)) => {
          found.push(self.span(token));
        }
        Token::DollarQuotedString(body) => {
          let opening = body.tag.as_ref().map_or(0, String::len) + 2;
          let offset = self.span(token).start + opening;

          // A body in another language need not split into SQL's tokens; its lines are then all counted.
          if let Ok(inner) = sql_tokens(&body.value) {
            let mut comments = Vec::new();

            Sql::new(&body.value).comments(&inner, &mut comments);
            found.extend(comments.into_iter().map(|span| span.start + offset..span.end + offset));
          }
        }
        _ => {}
      }
    }
  }
}

impl<'t> Sql<'t> {
  fn new(text: &'t str) -> Self {
    let starts = std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1)).collect();

    Self { text, starts }
  }
}

fn sql_tokens(text: &str) -> Result<Vec<TokenWithSpan>, Unread> {
  Tokenizer::new(&PostgreSqlDialect {}, text).tokenize_with_location().map_err(|_| Unread)
}

// The name a statement creates a function or a procedure under, where it creates one.
fn created_name(words: &[&TokenWithSpan]) -> Option<String> {
  let is = |token: Option<&&TokenWithSpan>, wanted: &str| matches!(token.map(|one| &one.token), Some(Token::Word(word)) if word.value.eq_ignore_ascii_case(wanted));
  let mut rest = words.iter().peekable();

  if !is(rest.next(), "create") {
    return None;
  }

  if is(rest.peek().copied(), "or") {
    rest.next();

    if !is(rest.next(), "replace") {
      return None;
    }
  }

  let kind = rest.next();

  if !is(kind, "function") && !is(kind, "procedure") {
    return None;
  }

  let name: String = rest
    .take_while(|one| one.token != Token::LParen)
    .map(|one| one.token.to_string())
    .collect();

  Some(name)
}

fn sql_parts(text: &str) -> Result<Parts, Unread> {
  let tokens = sql_tokens(text)?;
  let sql = Sql::new(text);
  let mut parts = Parts::default();

  sql.comments(&tokens, &mut parts.comments);

  for statement in tokens.split_inclusive(|one| one.token == Token::SemiColon) {
    let words: Vec<&TokenWithSpan> =
      statement.iter().filter(|one| !matches!(one.token, Token::Whitespace(_))).collect();

    if let (Some(name), Some(first), Some(last)) = (created_name(&words), words.first(), words.last()) {
      parts.found.push(Found {
        name,
        span: sql.span(first).start..sql.span(last).end,
      });
    }
  }

  Ok(parts)
}
