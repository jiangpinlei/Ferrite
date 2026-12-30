//! Lightweight SQL formatting and minification.
//!
//! The formatter never rewrites keywords or literals: it only adjusts line
//! breaks and indentation outside strings, quoted identifiers and comments,
//! so dialect-specific syntax stays intact.

use super::FormatOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SqlKind {
    Word,
    Literal,
    Punct,
    LineComment,
    BlockComment,
}

#[derive(Debug, Clone, Copy)]
struct SqlToken<'a> {
    kind: SqlKind,
    text: &'a str,
}

fn is_word_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || ch == '$'
}

fn is_word_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

fn tokenize_sql(text: &str) -> Vec<SqlToken<'_>> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    while pos < len {
        let Some(ch) = text[pos..].chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            pos += ch.len_utf8();
            continue;
        }
        let start = pos;
        let kind = match ch {
            '-' if bytes.get(pos + 1) == Some(&b'-') => {
                pos += 2;
                while pos < len && bytes[pos] != b'\n' {
                    pos += 1;
                }
                SqlKind::LineComment
            }
            '/' if bytes.get(pos + 1) == Some(&b'*') => {
                pos += 2;
                while pos + 1 < len && !(bytes[pos] == b'*' && bytes[pos + 1] == b'/') {
                    pos += 1;
                }
                pos = (pos + 2).min(len);
                SqlKind::BlockComment
            }
            '\'' => {
                pos += 1;
                while pos < len {
                    if bytes[pos] == b'\'' {
                        if bytes.get(pos + 1) == Some(&b'\'') {
                            pos += 2;
                        } else {
                            pos += 1;
                            break;
                        }
                    } else if bytes[pos] == b'\\' {
                        pos = (pos + 2).min(len);
                    } else {
                        pos += 1;
                    }
                }
                SqlKind::Literal
            }
            '"' | '`' => {
                let quote = ch as u8;
                pos += 1;
                while pos < len {
                    if bytes[pos] == quote {
                        if bytes.get(pos + 1) == Some(&quote) {
                            pos += 2;
                        } else {
                            pos += 1;
                            break;
                        }
                    } else {
                        pos += 1;
                    }
                }
                SqlKind::Literal
            }
            c if is_word_start(c) => {
                pos += c.len_utf8();
                while pos < len {
                    let Some(next) = text[pos..].chars().next() else {
                        break;
                    };
                    if !is_word_continue(next) {
                        break;
                    }
                    pos += next.len_utf8();
                }
                SqlKind::Word
            }
            c if c.is_ascii_digit() => {
                pos += 1;
                while pos < len
                    && (bytes[pos].is_ascii_digit()
                        || matches!(bytes[pos], b'.' | b'x' | b'a'..=b'f'))
                {
                    pos += 1;
                }
                SqlKind::Literal
            }
            '(' | ')' | ',' | ';' | '.' => {
                pos += 1;
                SqlKind::Punct
            }
            _ => {
                pos += ch.len_utf8();
                while pos < len {
                    let Some(next) = text[pos..].chars().next() else {
                        break;
                    };
                    if matches!(next, '<' | '>' | '=' | '!' | '|') && next != ch {
                        pos += next.len_utf8();
                    } else {
                        break;
                    }
                }
                SqlKind::Punct
            }
        };
        if let Some(slice) = text.get(start..pos) {
            tokens.push(SqlToken { kind, text: slice });
        }
    }
    tokens
}

fn word_eq(token: &SqlToken<'_>, expected: &str) -> bool {
    token.kind == SqlKind::Word && token.text.eq_ignore_ascii_case(expected)
}

fn is_single_clause(token: &SqlToken<'_>) -> bool {
    [
        "select", "from", "where", "having", "limit", "offset", "values", "update", "join",
    ]
    .iter()
    .any(|keyword| word_eq(token, keyword))
}

/// Returns how many tokens starting at `i` form a major clause keyword
/// (`group by`, `order by`, `left join`, `insert into`, `union all`, ...).
fn multi_clause_len(tokens: &[SqlToken<'_>], i: usize) -> usize {
    let Some(first) = tokens.get(i) else {
        return 0;
    };
    let Some(second) = tokens.get(i + 1) else {
        return 0;
    };
    if word_eq(first, "union") && (word_eq(second, "all") || word_eq(second, "distinct")) {
        return 2;
    }
    if word_eq(first, "group") && word_eq(second, "by") {
        return 2;
    }
    if word_eq(first, "order") && word_eq(second, "by") {
        return 2;
    }
    if word_eq(first, "insert") && word_eq(second, "into") {
        return 2;
    }
    if word_eq(first, "delete") && word_eq(second, "from") {
        return 2;
    }
    if matches!(
        first.text.to_ascii_lowercase().as_str(),
        "left" | "right" | "full" | "inner" | "cross"
    ) {
        if word_eq(second, "join") {
            return 2;
        }
        if let Some(third) = tokens.get(i + 2) {
            if word_eq(second, "outer") && word_eq(third, "join") {
                return 3;
            }
        }
    }
    if word_eq(first, "union") {
        return 1;
    }
    0
}

struct SqlPrinter<'a> {
    out: String,
    unit: String,
    eol: &'a str,
    /// One flag per open parenthesis: whether its contents span lines.
    parens: Vec<bool>,
    level: usize,
}

impl<'a> SqlPrinter<'a> {
    fn new(options: &FormatOptions<'a>, capacity: usize) -> Self {
        Self {
            out: String::with_capacity(capacity),
            unit: options.indent_unit(),
            eol: options.eol,
            parens: Vec::new(),
            level: 0,
        }
    }

    fn ends_with_newline(&self) -> bool {
        self.out.ends_with('\n') || self.out.is_empty()
    }

    fn trim_spaces(&mut self) {
        while self.out.ends_with(' ') {
            self.out.pop();
        }
    }

    fn newline(&mut self, level: usize) {
        self.trim_spaces();
        if !self.out.ends_with('\n') {
            self.out.push_str(self.eol);
        }
        for _ in 0..level {
            self.out.push_str(&self.unit);
        }
    }

    fn ensure_space(&mut self) {
        if !self.out.is_empty()
            && !self.ends_with_newline()
            && !self.out.ends_with(' ')
            && !self.out.ends_with('(')
            && !self.out.ends_with('.')
        {
            self.out.push(' ');
        }
    }

    fn current_group_multiline(&self) -> bool {
        self.parens.last().copied().unwrap_or(false)
    }
}

/// Formats SQL text using `options`.
///
/// The formatter is lenient and only adjusts whitespace and line breaks
/// outside strings, quoted identifiers and comments, so keywords and
/// dialect-specific expressions keep their spelling.
///
/// # Errors
///
/// Returns `Err` only if formatting cannot proceed; unclosed quotes or
/// comments in the input are preserved verbatim.
pub fn format_sql(text: &str, options: &FormatOptions<'_>) -> Result<String, super::FormatError> {
    let tokens = tokenize_sql(text);
    let mut printer = SqlPrinter::new(options, text.len().saturating_add(256));
    let mut i = 0usize;
    let mut prev_inline: Option<&str> = None;

    while i < tokens.len() {
        let token = tokens[i];
        match token.kind {
            SqlKind::LineComment => {
                if printer.ends_with_newline() {
                    for _ in 0..printer.level {
                        printer.out.push_str(&printer.unit);
                    }
                } else {
                    printer.ensure_space();
                }
                printer.out.push_str(token.text);
                printer.newline(printer.level);
                prev_inline = None;
            }
            SqlKind::BlockComment => {
                if printer.ends_with_newline() {
                    for _ in 0..printer.level {
                        printer.out.push_str(&printer.unit);
                    }
                } else {
                    printer.ensure_space();
                }
                printer.out.push_str(token.text);
                printer.out.push(' ');
                prev_inline = None;
            }
            SqlKind::Punct if token.text == ";" => {
                printer.trim_spaces();
                printer.out.push(';');
                printer.newline(0);
                prev_inline = None;
            }
            SqlKind::Punct if token.text == "(" => {
                let inline = prev_inline.is_some_and(|prev| {
                    prev.chars().last().is_some_and(|ch| {
                        ch.is_alphanumeric() || ch == '_' || ch == '$' || ch == ')'
                    })
                });
                printer.trim_spaces();
                if inline {
                    printer.out.push('(');
                    printer.parens.push(false);
                } else {
                    printer.ensure_space();
                    printer.out.push('(');
                    printer.parens.push(true);
                    printer.level = printer.level.saturating_add(1);
                    let level = printer.level;
                    printer.newline(level);
                }
                prev_inline = Some("(");
            }
            SqlKind::Punct if token.text == ")" => {
                let multiline = printer.parens.pop().unwrap_or(false);
                printer.trim_spaces();
                if multiline {
                    printer.level = printer.level.saturating_sub(1);
                    let level = printer.level;
                    printer.newline(level);
                }
                printer.out.push(')');
                prev_inline = Some(")");
            }
            SqlKind::Punct if token.text == "," => {
                printer.trim_spaces();
                printer.out.push(',');
                if printer.current_group_multiline() {
                    let level = printer.level;
                    printer.newline(level);
                } else {
                    printer.out.push(' ');
                }
                prev_inline = Some(",");
            }
            SqlKind::Punct if token.text == "." => {
                printer.trim_spaces();
                printer.out.push('.');
                prev_inline = Some(".");
            }
            SqlKind::Punct => {
                printer.ensure_space();
                printer.out.push_str(token.text);
                printer.out.push(' ');
                prev_inline = Some(token.text);
            }
            SqlKind::Word | SqlKind::Literal => {
                if token.kind == SqlKind::Word {
                    let multi = multi_clause_len(&tokens, i);
                    if multi > 0 || is_single_clause(&token) {
                        if !printer.out.trim().is_empty() {
                            let level = printer.level;
                            printer.newline(level);
                        } else {
                            printer.trim_spaces();
                        }
                        let count = multi.max(1);
                        for (offset, part) in tokens[i..i + count].iter().enumerate() {
                            if offset > 0 {
                                printer.out.push(' ');
                            }
                            printer.out.push_str(part.text);
                        }
                        printer.out.push(' ');
                        i += count;
                        prev_inline = None;
                        continue;
                    }
                    if word_eq(&token, "set") {
                        if !printer.out.trim().is_empty() {
                            let level = printer.level;
                            printer.newline(level);
                        }
                        printer.out.push_str(token.text);
                        printer.out.push(' ');
                        i += 1;
                        prev_inline = None;
                        continue;
                    }
                    if word_eq(&token, "and") || word_eq(&token, "or") {
                        if printer.parens.is_empty() || printer.current_group_multiline() {
                            let inner = printer.level.saturating_add(1);
                            printer.newline(inner);
                        } else {
                            printer.ensure_space();
                        }
                        printer.out.push_str(token.text);
                        printer.out.push(' ');
                        i += 1;
                        prev_inline = None;
                        continue;
                    }
                }
                let needs_space = prev_inline.is_some_and(|prev| {
                    !matches!(prev, "(" | "." | ",") && !printer.ends_with_newline()
                });
                if needs_space {
                    printer.ensure_space();
                }
                printer.out.push_str(token.text);
                prev_inline = Some(token.text);
            }
        }
        i += 1;
    }
    printer.trim_spaces();
    while printer.out.ends_with('\n') || printer.out.ends_with('\r') {
        printer.out.pop();
    }
    Ok(printer.out)
}

/// Minifies SQL text by removing comments and collapsing whitespace while
/// preserving strings and quoted identifiers verbatim.
#[must_use]
pub fn minify_sql(text: &str) -> String {
    let tokens = tokenize_sql(text);
    let mut out = String::with_capacity(text.len());
    for token in tokens {
        if matches!(token.kind, SqlKind::LineComment | SqlKind::BlockComment) {
            continue;
        }
        if matches!(token.text, ")" | "," | ";" | ".") {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push_str(token.text);
        } else {
            if !out.is_empty() && !out.ends_with('(') && !out.ends_with('.') && !out.ends_with(' ')
            {
                out.push(' ');
            }
            out.push_str(token.text);
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}
