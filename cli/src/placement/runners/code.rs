//! Whether what the `code_shape` found in a changed file is code: an expression standing where code stands,
//! built of names the file uses elsewhere too. Every proof has to hold; what is not read here is a finding.

// Read by hand, not by a language's grammar: one way for every file, those of no listed language too.

use std::ops::Range;
use std::sync::LazyLock;

use bmo_secret_shapes::{MARKER, Shape};
use bmo_testbed_core::policy::runners::RUNNERS;
use regex::Regex;

fn pattern(source: &str) -> Regex {
  Regex::new(source).expect("a fixed pattern compiles")
}

macro_rules! patterns {
  ($($name:ident = $source:expr;)*) => {
    $(static $name: LazyLock<Regex> = LazyLock::new(|| pattern($source));)*
  };
}

patterns! {
  // Where a comment or a string of the whole file may open.
  OPENS = r#"\br#+"|//|/\*|<!--|"""|'''|"|`|'|#|\\."#;
  CHARS = r"^'(?:\\.|[^'\\\n])*'";
  LIFETIME = r"^'[a-z_]+\b";
  DOUBLE = r#"(?s)^"(?:\\.|[^\\"])*""#;
  BACKTICK = r"(?s)^`(?:\\.|[^\\`])*`";
  HOLE = r"\$\{([^{}]*)\}";
  COMMENT = r"//|/\*|<!--|\s--\s|(?:^|\s)#(?:$|[^\[])";
  COMMENT_LINE = r"^(?:\*(?:\s|$)|--|;|%)";
  QUOTED_CHAR = r"'(?:\\.|[^'\\])'|'[a-z_]+\b'?";
  NAME = r"^[A-Za-z_$][A-Za-z0-9_$]*";
  NUMBER = r"^[0-9][0-9A-Za-z_.]*";
  GOES_ON = r"^\s*(?:\.|\?|&&|\|\||[+:=<>]\s)";
  // A line's last code asking for a right side.
  ASKS_MORE = r"(?:[|&^%*/=:.?<]|(?:^|[^+])\+|(?:^|[^-])-|(?:[=-]|\s>?)>|(?:^|\s)(?:or|and|else))$";
  // A line's first code asking for a left side; `<` not where it opens a tag.
  LEADS_ON = r"^(?:[.?:+*=>&|^%,(\[-]|/(?:[^>]|$)|!=|<(?:[^A-Za-z/!]|$)|(?:or|and)\b|else(?:[^\w:]|$))";
  QUOTED_KEY = r#"^(?:"[^"\n]*"|'[^'\n]*')\s*(?::|=>)"#;
  DIGITS = r"[0-9]+";
  WORD = r"[A-Z]*[a-z]+|[A-Z]+";
  SET = r#"(["']?)([ \t]*)([=:])([ \t]*)$"#;
  LEFT_NAME = r"[\w.\-$\[\]!?]+$";
  LEFT_PATH = r"[\w:.\-$]+$";
  PATH_BEFORE = r#"::["\w.\-]*$"#;
  ATTRIBUTE = r#"(?:^|\s):[a-z][a-z0-9.\-]*="$"#;
  GIVEN = r"[=:]\s*[&*!(]*$";
  TOUCHED = r"[(\[{.&|!*,<]\s?$";
  TOUCHING = r"^(?:[(.\[)\]},;<?!]|::| = )";
  DECLARING = r"^\s*\w+ $";
  DECLARED = r"^(?: =|\(|<|: |\{| \{)";
}

// The name stands after the line's start or a mark, with few lowercase words between.
static LEFT: LazyLock<Regex> = LazyLock::new(|| {
  pattern(&format!(
    r#"(?:^|[(\[{{,;|&*?:!>)}}.=])\s*(?:[a-z]+(?:\([a-z]+\))?\s+){{0,{}}}["']?$"#,
    RUNNERS.clean.code_left_words
  ))
});

/// Where each value of the `code_shape` stands in a line; none where not every one is placed exactly.
fn values(line: &str) -> Option<Vec<Range<usize>>> {
  if line.contains(MARKER) {
    return None;
  }

  let taken = |shape: &Shape| shape.name() == RUNNERS.clean.code_shape;
  let read = bmo_secret_shapes::redact_shapes(line, MARKER, taken);
  let mut kept = read.text.split(MARKER);
  let first = kept.next()?;
  let mut at = line.starts_with(first).then_some(first.len())?;
  let mut found = Vec::new();

  for piece in kept {
    // The shape takes every such character, so its run ends at the first that is none.
    let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>');
    let end = at + line[at..].find(ends).unwrap_or(line.len() - at);

    if end == at || !line[end..].starts_with(piece) {
      return None;
    }

    found.push(at..end);
    at = end + piece.len();
  }

  (at == line.len()).then_some(found)
}

/// One changed file, read whole.
pub(super) struct Code<'a> {
  text: &'a str,
  // Each line's start and its words, without its end.
  lines: Vec<(usize, &'a str)>,
  // The comments and strings, in order.
  quiet: Vec<Range<usize>>,
  // The values of the shape, in order: a name in one is no proof.
  values: Vec<Range<usize>>,
}

impl<'a> Code<'a> {
  pub(super) fn new(text: &'a str) -> Self {
    let mut lines = Vec::new();
    let mut found = Vec::new();
    let mut start = 0;

    for whole in text.split_inclusive('\n') {
      let line = whole.strip_suffix('\n').map_or(whole, |line| line.strip_suffix('\r').unwrap_or(line));
      // A line whose values are not placed gives no proof at all.
      let held = values(line).unwrap_or_else(|| std::iter::once(0..line.len()).collect());

      found.extend(held.into_iter().map(|one| start + one.start..start + one.end));
      lines.push((start, line));
      start += whole.len();
    }

    Self {
      text,
      lines,
      quiet: quiet(text),
      values: found,
    }
  }

  /// Whether every value the shape finds on the line, counted from 0, is code.
  pub(super) fn holds_code_alone(&self, number: usize) -> bool {
    let Some(&(start, line)) = self.lines.get(number) else { return false };

    values(line).is_some_and(|found| {
      !found.is_empty()
        && found.into_iter().all(|value| {
          let quoted = line[..value.start].ends_with(['"', '\'']);

          if quoted {
            self.bound(start, line, value.start)
          } else {
            self.written(start, line, value)
          }
        })
    })
  }

  // A value written with no quote around it.
  fn written(&self, start: usize, line: &str, value: Range<usize>) -> bool {
    let run = value.start;
    let word = &line[value.clone()];
    let before = &line[..run];
    let Some(set) = SET.captures(before) else { return false };
    let (quote, ahead, sign, after) = (&set[1], &set[2], &set[3], &set[4]);
    let set_at = set.get(0).map_or(0, |all| all.start());
    // `name::path`, whose first colon the shape reads as the sign.
    let path = sign == ":" && word.starts_with(':');
    let name = if path {
      let direct = ahead.is_empty() && after.is_empty();
      let opens = word[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "_{*<".contains(c));

      (direct && opens).then(|| LEFT_PATH.find(&before[..run - 1])).flatten()
    } else {
      LEFT_NAME.find(&before[..set_at])
    };
    let Some(name) = name.filter(|_| quote.is_empty()) else { return false };

    if !self.stands_as_code(start, line, name.start()) || !LEFT.is_match(&line[..name.start()]) {
      return false;
    }

    let from = start + run;
    let Some(read) = expression(self.text, from + usize::from(path)) else { return false };
    let after_it = &self.text[read.end..];
    let line_ends = after_it.is_empty() || after_it.starts_with('\n');
    let to = start + value.end;

    if read.end < to && !self.text[read.end..to].chars().all(|c| ")]};,?:".contains(c)) {
      return false;
    }

    let span = &self.text[from..read.end];

    if path {
      if line_ends && !PATH_BEFORE.is_match(&before[..set_at]) && !read.called {
        return false;
      }

      let last = name.as_str().rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'));
      let proofs = last.take(1).chain(read.names.iter().copied());

      return self.any_elsewhere(proofs, start + name.start()..read.end);
    }

    if sign == "=" && (ahead.is_empty() || after.is_empty()) {
      let inner = span.trim();
      let braced = !span.contains('\n')
        && inner
          .strip_prefix('{')
          .and_then(|rest| rest.strip_suffix('}'))
          .is_some_and(|rest| !rest.contains(['{', '}']));

      if !braced && !after_it.starts_with([',', ')']) {
        return false;
      }
    }

    if sign == ":" {
      let line_end = self.text[start..].find('\n').map_or(self.text.len(), |at| start + at);

      if after.is_empty() || (line_ends && read.end <= line_end) {
        return false;
      }
    }

    let first = first_name(word);

    if first.is_none() && !word.starts_with('`') {
      return false;
    }

    let any_name = word.starts_with('`') || read.called || read.scoped;
    let proofs = if any_name { read.names } else { first.into_iter().collect() };

    self.any_elsewhere(proofs, from..read.end)
  }

  // A quoted value: code only as the whole text of a markup attribute bound by a leading colon.
  fn bound(&self, start: usize, line: &str, run: usize) -> bool {
    let before = &line[..run];

    if !ATTRIBUTE.is_match(before) {
      return false;
    }

    let Some(colon) = before.rfind(':') else { return false };
    let Some(end) = line[run..].find('"').map(|at| run + at) else { return false };
    let inside = &line[run..end];

    if !self.stands_as_code(start, line, colon) {
      return false;
    }

    let Some(read) = expression(inside, 0) else { return false };
    let first = first_name(inside);

    if !inside[read.end..].trim().is_empty() || (first.is_none() && !inside.starts_with('`')) {
      return false;
    }

    let any_name = read.called || read.scoped || inside.starts_with('`');
    let proofs = if any_name { read.names } else { first.into_iter().collect() };

    self.any_elsewhere(proofs, start + run..start + end)
  }

  // Outside every quote and comment, as the line alone shows it and as the whole file does.
  fn stands_as_code(&self, start: usize, line: &str, at: usize) -> bool {
    outside(line, at) && !within(&self.quiet, start + at)
  }

  fn any_elsewhere<'n>(&self, names: impl IntoIterator<Item = &'n str>, proven: Range<usize>) -> bool {
    let joins = |c: char| c.is_alphanumeric() || c == '_' || c == '$';

    names.into_iter().any(|name| {
      self.text.match_indices(name).any(|(at, _)| {
        !proven.contains(&at)
          && !self.text[..at].ends_with(joins)
          && !self.text[at + name.len()..].starts_with(joins)
          && self.used_as_code(at, name.len())
      })
    })
  }

  // A name touching a mark of code, or declared, outside every text and every value given to a name.
  fn used_as_code(&self, at: usize, length: usize) -> bool {
    let value = self.values.partition_point(|one| one.end <= at);

    if self.values.get(value).is_some_and(|one| one.contains(&at)) || within(&self.quiet, at) {
      return false;
    }

    let number = self.lines.partition_point(|&(start, _)| start <= at) - 1;
    let (start, line) = self.lines[number];
    let at = at - start;
    let (Some(before), Some(after)) = (line.get(..at), line.get(at + length..)) else {
      return false;
    };
    let touched = TOUCHED.is_match(before)
      || TOUCHING.is_match(after)
      || (DECLARING.is_match(before) && DECLARED.is_match(after));

    touched && !GIVEN.is_match(before) && outside(line, at)
  }
}

// Whether a place lies inside one of the ranges, past its opening mark.
fn within(ranges: &[Range<usize>], at: usize) -> bool {
  let after = ranges.partition_point(|one| one.start < at);

  after > 0 && at < ranges[after - 1].end
}

// Whether the line up to `at` opens no comment and leaves no quote open.
fn outside(line: &str, at: usize) -> bool {
  let before = &line[..at];

  if COMMENT.is_match(before) || COMMENT_LINE.is_match(before.trim()) {
    return false;
  }

  let before = before.strip_suffix(['"', '\'']).unwrap_or(before);
  let even = |text: &str, mark: char| text.matches(mark).count().is_multiple_of(2);
  let bare = QUOTED_CHAR.replace_all(before, |found: &regex::Captures| {
    let found = &found[0];

    if found.ends_with('\'') { found.to_owned() } else { String::new() }
  });

  even(before, '"') && even(before, '`') && even(&bare, '\'')
}

// A Rust lifetime, which opens no quote.
fn lifetime(rest: &str) -> bool {
  LIFETIME.find(rest).is_some_and(|found| !rest[found.end()..].starts_with('\''))
}

// The comments and strings of a whole file.
fn quiet(text: &str) -> Vec<Range<usize>> {
  let mut found = Vec::new();
  let mut at = 0;

  while let Some(opens) = OPENS.find_at(text, at) {
    let (from, mark) = (opens.start(), opens.as_str());
    let rest = &text[from..];
    let line_end = || rest.find('\n').map_or(text.len(), |end| from + end);
    let closed =
      |by: &str| text[opens.end()..].find(by).map_or(text.len(), |end| opens.end() + end + by.len());
    let matched = |form: &Regex| form.find(rest).map(|one| from + one.end());
    let end = match mark {
      "//" => (!text[..from].ends_with(':')).then(line_end),
      "/*" => Some(closed("*/")),
      "<!--" => Some(closed("-->")),
      "\"\"\"" | "'''" => Some(closed(mark)),
      "'" => matched(&CHARS).filter(|_| !lifetime(rest)),
      "\"" => Some(matched(&DOUBLE).unwrap_or(text.len())),
      "`" => Some(matched(&BACKTICK).unwrap_or(text.len())),
      "#" => {
        let apart = text[..from].chars().next_back().is_none_or(char::is_whitespace);
        let opens = rest[1..].starts_with(|c: char| c.is_whitespace() || c == '!');

        (apart && opens).then(line_end)
      }
      _ if mark.starts_with('r') => Some(closed(&format!("\"{}", &mark[1..mark.len() - 1]))),
      // An escaped character opens nothing.
      _ => None,
    };

    match end {
      Some(end) => {
        found.push(from..end);
        at = end;
      }
      None => at = if mark.starts_with('\\') || mark == "//" { opens.end() } else { from + 1 },
    }
  }

  found
}

// The first name of a value, past the marks an expression may open with.
fn first_name(value: &str) -> Option<&str> {
  let rest = value.trim_start_matches(|c: char| "&*!([{.+-".contains(c));

  NAME.find(rest).map(|found| found.as_str())
}

/// An expression read to its end, with the names it holds outside its strings and comments.
struct Expression<'a> {
  end: usize,
  names: Vec<&'a str>,
  /// It calls something.
  called: bool,
  /// It holds a `::`.
  scoped: bool,
}

// Whether no run of a string's words is long enough to be a value.
fn short_words(inside: &str) -> bool {
  inside
    .split_whitespace()
    .all(|word| word.chars().count() < RUNNERS.clean.code_literal_characters)
}

// The length of the comment that opens at `at`.
fn comment(text: &str, at: usize) -> Option<usize> {
  let rest = &text[at..];
  let spaced = |at: usize| rest.as_bytes().get(at).is_some_and(u8::is_ascii_whitespace);
  let apart = text[..at].ends_with(|c: char| c.is_ascii_whitespace());
  let marked = apart && (rest.starts_with('#') && spaced(1) || rest.starts_with("--") && spaced(2));

  if marked || rest.starts_with("//") {
    Some(rest.find('\n').unwrap_or(rest.len()))
  } else if rest.starts_with("/*") {
    rest.find("*/").map(|end| end + 2)
  } else if rest.starts_with("<!--") {
    rest.find("-->").map(|end| end + 3)
  } else {
    None
  }
}

// Where the next code after `at` starts, past blank space and comments.
fn next_code(text: &str, mut at: usize) -> &str {
  loop {
    at = text.len() - text[at..].trim_start().len();

    let Some(length) = comment(text, at) else { return &text[at..] };

    at += length;
  }
}

// Whether code is a string that is no key of an entry of its own.
fn loose_string(code: &str) -> bool {
  code.starts_with(['"', '\'', '`']) && !QUOTED_KEY.is_match(code)
}

fn asks_more(code: &str) -> bool {
  // A `>` with no `<` before it closes no type.
  ASKS_MORE.is_match(code) || code.ends_with('>') && !code.contains('<')
}

// The expression from `from`, over its brackets and the lines that go on; none where anything in it is not
// plain code.
fn expression(text: &str, from: usize) -> Option<Expression<'_>> {
  let bytes = text.as_bytes();
  let mut at = from;
  let mut closing = Vec::new();
  let mut names = Vec::new();
  let (mut called, mut scoped) = (false, false);
  // Where the last code ends, and what was read where a line may only seem to end it.
  let (mut last, mut after_code) = (from, false);
  let mut stop = None;
  let spaced = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_whitespace);

  while at < bytes.len() {
    let rest = text.get(at..)?;
    let byte = bytes[at];

    if after_code {
      last = at;
    }

    after_code = false;

    if let Some(length) = comment(text, at) {
      at += length;
      continue;
    }

    if byte.is_ascii_whitespace() {
      if byte == b'\n' && closing.is_empty() && !GOES_ON.is_match(rest) {
        let next = next_code(text, at);

        if !asks_more(&text[from..last]) && !LEADS_ON.is_match(next) && !loose_string(next) {
          break;
        }

        // Reading on can refuse and proves nothing: what is returned ends here.
        stop.get_or_insert((at, names.len(), called, scoped));
      }

      at += 1;
      continue;
    }

    after_code = true;
    scoped |= rest.starts_with("::");

    match byte {
      // An unclosed comment.
      b'/' if rest.starts_with("/*") => return None,
      b'<' if rest.starts_with("<!--") => return None,
      b'(' => {
        let before = text[..at].chars().next_back();

        called |= before.is_some_and(|one| one.is_alphanumeric() || one == '_');
        closing.push(b')');
      }
      b'[' => closing.push(b']'),
      b'{' => closing.push(b'}'),
      b')' | b']' | b'}' => match closing.pop() {
        None => break,
        Some(expected) if expected != byte => return None,
        Some(_) => {}
      },
      b';' if closing.is_empty() => break,
      b',' if closing.is_empty() => {
        let next = next_code(text, at + 1);

        if !text[at..text.len() - next.len()].contains('\n') || !loose_string(next) {
          break;
        }

        stop.get_or_insert((at, names.len(), called, scoped));
      }
      // A slash with nothing to divide opens a pattern.
      b'/' => {
        let left = text[..at].trim_end().chars().next_back()?;

        if !(left.is_ascii_alphanumeric() || "_$)]'\"`".contains(left)) {
          return None;
        }
      }
      b'\'' if lifetime(rest) => {}
      b'\'' | b'"' => {
        let form = if byte == b'"' { &DOUBLE } else { &CHARS };
        let found = form.find(rest)?.as_str();

        if !short_words(&found[1..found.len() - 1]) {
          return None;
        }

        at += found.len();
        continue;
      }
      b'`' => {
        let found = BACKTICK.find(rest)?.as_str();
        let inside = &found[1..found.len() - 1];
        let literal = HOLE.replace_all(inside, "");

        if literal.contains("${") || literal.chars().count() >= RUNNERS.clean.code_literal_characters {
          return None;
        }

        for hole in HOLE.captures_iter(inside) {
          let held = hole.get(1)?.as_str();
          let read = expression(held, 0)?;

          if !held[read.end..].trim().is_empty() {
            return None;
          }

          names.extend(read.names);
          called |= read.called;
          scoped |= read.scoped;
        }

        at += found.len();
        continue;
      }
      b'0'..=b'9' => {
        let found = NUMBER.find(rest)?.as_str();

        if found.len() > RUNNERS.clean.code_number_characters {
          return None;
        }

        at += found.len();
        continue;
      }
      b'^' | b'~' | b'@' | b'%' | b'#' => {
        if !(at > 0 && spaced(at - 1) && spaced(at + 1)) {
          return None;
        }
      }
      b'.' | b':' | b'?' | b'!' | b'&' | b'|' | b'*' | b'+' | b'-' | b'=' | b'<' | b'>' | b',' | b';' => {}
      _ => {
        let found = NAME.find(rest)?.as_str();
        let glued = at > 0 && matches!(bytes[at - 1], b')' | b']' | b'-');

        if glued || !named_like_words(found) {
          return None;
        }

        names.push(found);
        at += found.len();
        continue;
      }
    }

    at += 1;
  }

  if after_code {
    last = at;
  }

  // The text ends where a right side is still asked for.
  if !closing.is_empty() || (at >= bytes.len() && asks_more(&text[from..last])) {
    return None;
  }

  let (end, held, called, scoped) = stop.unwrap_or((at, names.len(), called, scoped));

  names.truncate(held);

  Some(Expression {
    end,
    names,
    called,
    scoped,
  })
}

// Whether a name reads as words rather than as random characters.
fn named_like_words(name: &str) -> bool {
  let name = name.trim_matches(['_', '$']);
  let digits: Vec<_> = DIGITS.find_iter(name).collect();

  if digits.len() > 1 || digits.iter().any(|run| run.len() >= RUNNERS.clean.code_name_digits) {
    return false;
  }

  name.split('_').all(|part| {
    let mut pieces = 0;
    let mut letters = 0;

    for run in WORD.find_iter(part) {
      let run = run.as_str();
      let capitals = run.chars().take_while(char::is_ascii_uppercase).count();

      // `HTTPServer` is two pieces.
      pieces += if capitals > 1 && capitals < run.len() { 2 } else { 1 };
      letters += run.len();
    }

    pieces <= 2 || f64::from(letters as u32) / f64::from(pieces as u32) >= RUNNERS.clean.code_part_letters
  })
}
