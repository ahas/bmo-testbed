//! What a module of the checkout names, read off its source by oxc (docs/checks.md, 「Which tests a change
//! runs」): every module it names by a quoted path — an `import` or `export … from`, a dynamic `import()`, a
//! `require()` and a test's `mock.module()` — and every path it builds a URL to against its own address. A
//! single-file component's scripts are read out of it by an HTML reader first. What those names stand for in
//! the checkout is the resolution module's.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
  Argument, CallExpression, ExportAllDeclaration, ExportFromDeclaration, Expression, ImportDeclaration,
  ImportExpression, NewExpression, StringLiteral, TSExternalModuleReference, TSImportType,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// The extensions a code file of the checkout is read under.
pub const CODE_EXTENSIONS: [&str; 6] = [".ts", ".tsx", ".mts", ".js", ".mjs", ".vue"];

/// A string a source spells out whole: a literal, or a template with nothing put into it.
pub fn spelled<'a>(expression: &Expression<'a>) -> Option<String> {
  match expression {
    Expression::StringLiteral(text) => Some(text.value.to_string()),
    Expression::TemplateLiteral(template) if template.expressions.is_empty() => template
      .quasis
      .first()
      .and_then(|quasi| quasi.value.cooked.as_ref())
      .map(ToString::to_string),
    _ => None,
  }
}

/// What a module's code names, each name once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loads {
  /// The modules it loads, as it names them.
  pub modules: Vec<String>,
  /// The paths, from the module's own folder, of the files and folders it builds a URL to against its own
  /// address. One ending in `/` names a folder.
  pub paths: Vec<String>,
}

fn add(found: &mut Vec<String>, name: &str) {
  if !found.iter().any(|one| one == name) {
    found.push(name.to_owned());
  }
}

#[derive(Default)]
struct Reading {
  loads: Loads,
  // Imports and re-exports of types alone left out, as the runtime strips them before it loads anything.
  values_only: bool,
  // The modules a type alone names, `import("…")` and `import x = require("…")`, taken in as well.
  type_names: bool,
  // Every relative path the source spells anywhere, and whether it builds a URL from one it does not.
  relative: Vec<String>,
  computed: bool,
}

// Whether an expression is `import.meta.url`.
fn own_address(expression: &Expression<'_>) -> bool {
  matches!(expression, Expression::StaticMemberExpression(member)
    if member.property.name == "url" && matches!(member.object, Expression::ImportMeta(_)))
}

impl Reading {
  // The path a URL built against the module's own address names: the one spelled, or the folder a template
  // spells before the first thing put into it. A URL from anything else may name any path the module spells.
  fn url(&mut self, to: &Expression<'_>) {
    if let Some(path) = spelled(to) {
      // A path with a scheme, or from the filesystem's root, is none of the module's folder.
      if !path.starts_with('/') && !path.contains(':') {
        add(&mut self.loads.paths, &path);
      }

      return;
    }

    let folder = match to {
      Expression::TemplateLiteral(template) => template
        .quasis
        .first()
        .and_then(|quasi| quasi.value.cooked.as_ref())
        .and_then(|start| start.rfind('/').map(|at| start[..=at].to_owned())),
      _ => None,
    };

    match folder {
      Some(folder) => add(&mut self.loads.paths, &folder),
      None => self.computed = true,
    }
  }
}

impl<'a> Visit<'a> for Reading {
  fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
    if !(self.values_only && it.import_kind.is_type()) {
      add(&mut self.loads.modules, &it.source.value);
    }
  }

  fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
    if !(self.values_only && it.export_kind.is_type()) {
      add(&mut self.loads.modules, &it.source.value);
    }
  }

  fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
    if !(self.values_only && it.export_kind.is_type()) {
      add(&mut self.loads.modules, &it.source.value);
    }
  }

  fn visit_ts_import_type(&mut self, it: &TSImportType<'a>) {
    if self.type_names {
      add(&mut self.loads.modules, &it.source.value);
    }

    walk::walk_ts_import_type(self, it);
  }

  fn visit_ts_external_module_reference(&mut self, it: &TSExternalModuleReference<'a>) {
    if self.type_names {
      add(&mut self.loads.modules, &it.expression.value);
    }

    walk::walk_ts_external_module_reference(self, it);
  }

  fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
    if let Some(spec) = spelled(&it.source) {
      add(&mut self.loads.modules, &spec);
    }

    walk::walk_import_expression(self, it);
  }

  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    let loads = match &it.callee {
      Expression::Identifier(name) => name.name == "require",
      Expression::StaticMemberExpression(member) => {
        member.property.name == "module"
          && matches!(&member.object, Expression::Identifier(name) if name.name == "mock")
      }
      _ => false,
    };

    if loads && let Some(spec) = it.arguments.first().and_then(Argument::as_expression).and_then(spelled) {
      add(&mut self.loads.modules, &spec);
    }

    walk::walk_call_expression(self, it);
  }

  fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
    let mut arguments = it.arguments.iter().map(Argument::as_expression);

    if matches!(&it.callee, Expression::Identifier(name) if name.name == "URL")
      && let (Some(Some(to)), Some(Some(against))) = (arguments.next(), arguments.next())
      && own_address(against)
    {
      self.url(to);
    }

    walk::walk_new_expression(self, it);
  }

  fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
    if it.value.starts_with("./") || it.value.starts_with("../") {
      add(&mut self.relative, &it.value);
    }
  }
}

fn read_script(name: &str, text: &str, found: &mut Reading) {
  let Ok(kind) = SourceType::from_path(name) else { return };
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, text, kind).parse();

  found.visit_program(&parsed.program);
}

// The scripts of a single-file component, each with the language it is written in.
pub(crate) fn component_scripts(text: &str) -> Vec<(String, String)> {
  let page = scraper::Html::parse_document(text);
  let Ok(scripts) = scraper::Selector::parse("script") else { return Vec::new() };

  page
    .select(&scripts)
    .map(|script| {
      let lang = script.value().attr("lang").unwrap_or("js");

      (format!("component.{lang}"), script.text().collect::<String>())
    })
    .collect()
}

// A file's code read as `found` asks, a single-file component's scripts each on its own.
fn read_file(file: &str, text: &str, found: &mut Reading) {
  if file.ends_with(".vue") {
    for (name, script) in component_scripts(text) {
      read_script(&name, &script, found);
    }
  } else {
    read_script(file, text, found);
  }
}

/// Every module a file's code names, one it takes types alone from among them.
pub fn named_modules(file: &str, text: &str) -> Vec<String> {
  let mut found = Reading {
    type_names: true,
    ..Reading::default()
  };

  read_file(file, text, &mut found);
  found.loads.modules
}

/// What a file's code loads and reads by path, in the order it names them. A file that does not parse names
/// what its parsed part names. An import of types alone loads nothing, except in a single-file component,
/// whose compiler may read such a type to build the component's properties.
pub fn module_loads(file: &str, text: &str) -> Loads {
  let mut found = Reading {
    values_only: !file.ends_with(".vue"),
    ..Reading::default()
  };

  read_file(file, text, &mut found);

  if found.computed {
    for path in &found.relative {
      add(&mut found.loads.paths, path);
    }
  }

  found.loads
}
