//! JSON / JSONC / JSON5 / JSON Lines formatting and minification.
//!
//! A small, lenient parser accepts the union of JSON, JSONC and JSON5 syntax
//! (comments, trailing commas, single-quoted strings, unquoted keys,
//! hexadecimal numbers and `NaN`/`Infinity`). String, number and key tokens
//! are emitted verbatim so formatting is lossless for values.

use super::{FormatError, FormatOptions};

/// Formats a JSON-family document (JSON, JSONC or JSON5) without tail repair.
///
/// Multiple top-level values (comma-separated or adjacent) are formatted as
/// a sequence separated by commas and line breaks.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] with the position of the first syntax
/// error.
pub fn format_json(text: &str, options: &FormatOptions<'_>) -> Result<String, FormatError> {
    let document = parse_document(text)?;
    Ok(print_document(&document, options, text.len()))
}

/// Minifies a JSON-family document into one line without comments or repair.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] when the text is invalid.
pub fn minify_json(text: &str, _eol: &str) -> Result<String, FormatError> {
    let document = parse_document(text)?;
    let mut out = String::with_capacity(text.len());
    for (index, node) in document.roots.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_minified(&mut out, &node.value);
    }
    Ok(out)
}

/// Formats a single top-level JSON value without recovery.
pub(super) fn format_single_json(
    text: &str,
    options: &FormatOptions<'_>,
) -> Result<String, FormatError> {
    let document = parse_document(text)?;
    if document.roots.len() != 1 {
        return Err(syntax_at(text, 0, "包含多个顶层 JSON 值"));
    }
    Ok(print_document(&document, options, text.len()))
}

/// Formats two or more top-level JSON values separated by optional commas.
pub(super) fn format_sequence_json(
    text: &str,
    options: &FormatOptions<'_>,
) -> Result<String, FormatError> {
    let document = parse_document(text)?;
    if document.roots.len() < 2 {
        return Err(syntax_at(text, 0, "不是多值 JSON 序列"));
    }
    Ok(print_document(&document, options, text.len()))
}

pub(super) fn minify_single_json(text: &str) -> Result<String, FormatError> {
    let document = parse_document(text)?;
    if document.roots.len() != 1 {
        return Err(syntax_at(text, 0, "包含多个顶层 JSON 值"));
    }
    let mut out = String::with_capacity(text.len());
    write_minified(&mut out, &document.roots[0].value);
    Ok(out)
}

pub(super) fn minify_sequence_json(text: &str) -> Result<String, FormatError> {
    let document = parse_document(text)?;
    if document.roots.len() < 2 {
        return Err(syntax_at(text, 0, "不是多值 JSON 序列"));
    }
    let mut out = String::with_capacity(text.len());
    for (index, node) in document.roots.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_minified(&mut out, &node.value);
    }
    Ok(out)
}

pub(super) fn format_recovered_json(text: &str, options: &FormatOptions<'_>) -> Option<String> {
    for candidate in repair_candidates(text) {
        if let Ok(document) = parse_document(&candidate) {
            if !document.roots.is_empty() {
                return Some(print_document(&document, options, candidate.len()));
            }
        }
    }
    None
}

pub(super) fn minify_recovered_json(text: &str) -> Option<String> {
    for candidate in repair_candidates(text) {
        if let Ok(document) = parse_document(&candidate) {
            if !document.roots.is_empty() {
                let mut out = String::with_capacity(candidate.len());
                for (index, node) in document.roots.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_minified(&mut out, &node.value);
                }
                return Some(out);
            }
        }
    }
    None
}

/// Formats a JSON Lines / NDJSON document.
///
/// Every non-empty line is formatted as one JSON value; blank lines are
/// dropped and records are separated by `options.eol`.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] whose line number refers to the original
/// document when a record is invalid.
pub fn format_json_lines(text: &str, options: &FormatOptions<'_>) -> Result<String, FormatError> {
    let mut out = String::with_capacity(text.len());
    let mut records = 0usize;
    for (index, raw_line) in text.split('\n').enumerate() {
        let record = raw_line.strip_suffix('\r').unwrap_or(raw_line).trim();
        if record.is_empty() {
            continue;
        }
        let formatted =
            format_json(record, options).map_err(|error| offset_error(error, index + 1))?;
        if records > 0 {
            out.push_str(options.eol);
        }
        out.push_str(&formatted);
        records = records.saturating_add(1);
    }
    if records == 0 {
        return Err(empty_error());
    }
    Ok(out)
}

/// Minifies every record of a JSON Lines / NDJSON document onto its own line.
///
/// # Errors
///
/// Returns [`FormatError::Syntax`] whose line number refers to the original
/// document when a record is invalid.
pub fn minify_json_lines(text: &str, eol: &str) -> Result<String, FormatError> {
    let mut out = String::with_capacity(text.len());
    let mut records = 0usize;
    for (index, raw_line) in text.split('\n').enumerate() {
        let record = raw_line.strip_suffix('\r').unwrap_or(raw_line).trim();
        if record.is_empty() {
            continue;
        }
        let minified = minify_json(record, eol).map_err(|error| offset_error(error, index + 1))?;
        if records > 0 {
            out.push_str(eol);
        }
        out.push_str(&minified);
        records = records.saturating_add(1);
    }
    if records == 0 {
        return Err(empty_error());
    }
    Ok(out)
}

fn empty_error() -> FormatError {
    FormatError::Syntax {
        line: 1,
        column: 1,
        message: "文档为空，没有可格式化的内容".to_owned(),
    }
}

/// Rewraps an error raised for a trimmed record line so its line number
/// refers to the original document.
fn offset_error(error: FormatError, record_line: usize) -> FormatError {
    match error {
        FormatError::Syntax {
            line,
            column,
            message,
        } => FormatError::Syntax {
            line: record_line.saturating_add(line.saturating_sub(1)),
            column,
            message,
        },
        other => other,
    }
}

// ----------------------------------------------------------------------
// Lexer
// ----------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Colon,
    Comma,
    Str,
    Number,
    Word,
    LineComment,
    BlockComment,
    Eof,
}

#[derive(Debug, Clone, Copy)]
struct Token {
    kind: Kind,
    start: usize,
    end: usize,
}

impl Token {
    const fn new(kind: Kind, start: usize, end: usize) -> Self {
        Self { kind, start, end }
    }
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_' || ch == '$'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let mut line = 1usize;
    let mut line_start = 0usize;
    for (index, ch) in text.char_indices() {
        if index >= offset {
            break;
        }
        if ch == '\n' {
            line = line.saturating_add(1);
            line_start = index + 1;
        }
    }
    let column = text
        .get(line_start..offset)
        .map_or(1, |slice| slice.chars().count().saturating_add(1));
    (line, column)
}

fn syntax_at(text: &str, offset: usize, message: impl Into<String>) -> FormatError {
    let (line, column) = line_col(text, offset);
    FormatError::Syntax {
        line,
        column,
        message: message.into(),
    }
}

fn tokenize(text: &str) -> Result<Vec<Token>, FormatError> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut tokens: Vec<Token> = Vec::with_capacity(len / 4 + 8);
    let mut pos = 0usize;
    while pos < len {
        let Some(ch) = text[pos..].chars().next() else {
            break;
        };
        match ch {
            c if c.is_whitespace() || c == '\u{feff}' => {
                pos += c.len_utf8();
            }
            '{' => {
                tokens.push(Token::new(Kind::LBrace, pos, pos + 1));
                pos += 1;
            }
            '}' => {
                tokens.push(Token::new(Kind::RBrace, pos, pos + 1));
                pos += 1;
            }
            '[' => {
                tokens.push(Token::new(Kind::LBracket, pos, pos + 1));
                pos += 1;
            }
            ']' => {
                tokens.push(Token::new(Kind::RBracket, pos, pos + 1));
                pos += 1;
            }
            ':' => {
                tokens.push(Token::new(Kind::Colon, pos, pos + 1));
                pos += 1;
            }
            ',' => {
                tokens.push(Token::new(Kind::Comma, pos, pos + 1));
                pos += 1;
            }
            '"' | '\'' => {
                let end = scan_string(text, pos, ch)?;
                tokens.push(Token::new(Kind::Str, pos, end));
                pos = end;
            }
            '/' => match bytes.get(pos + 1) {
                Some(b'/') => {
                    let mut end = text[pos..].find('\n').map_or(len, |i| pos + i);
                    if end > pos && bytes.get(end - 1) == Some(&b'\r') {
                        end = end.saturating_sub(1);
                    }
                    tokens.push(Token::new(Kind::LineComment, pos, end));
                    pos = end;
                }
                Some(b'*') => {
                    let rest = &text[pos + 2..];
                    match rest.find("*/") {
                        Some(offset) => {
                            let end = pos + 2 + offset + 2;
                            tokens.push(Token::new(Kind::BlockComment, pos, end));
                            pos = end;
                        }
                        None => return Err(syntax_at(text, pos, "块注释未闭合（缺少 */）")),
                    }
                }
                _ => return Err(syntax_at(text, pos, "意外的字符 '/'")),
            },
            '-' | '+' | '.' | '0'..='9' => {
                let end = scan_number(text, pos)?;
                tokens.push(Token::new(Kind::Number, pos, end));
                pos = end;
            }
            c if is_ident_start(c) => {
                let mut end = pos + c.len_utf8();
                while let Some(next) = text[end..].chars().next() {
                    if !is_ident_continue(next) {
                        break;
                    }
                    end += next.len_utf8();
                }
                tokens.push(Token::new(Kind::Word, pos, end));
                pos = end;
            }
            other => {
                return Err(syntax_at(text, pos, format!("意外的字符 '{other}'")));
            }
        }
    }
    tokens.push(Token::new(Kind::Eof, len, len));
    Ok(tokens)
}

fn scan_string(text: &str, start: usize, quote: char) -> Result<usize, FormatError> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut pos = start + quote.len_utf8();
    while pos < len {
        let Some(ch) = text[pos..].chars().next() else {
            break;
        };
        match ch {
            '\\' => {
                pos += 1;
                let Some(escaped) = text[pos..].chars().next() else {
                    break;
                };
                pos += escaped.len_utf8();
                // A backslash followed by CRLF is a JSON5 line continuation.
                if escaped == '\r' && bytes.get(pos) == Some(&b'\n') {
                    pos += 1;
                }
            }
            c if c == quote => return Ok(pos + c.len_utf8()),
            '\n' | '\r' => return Err(syntax_at(text, start, "字符串未闭合")),
            c => pos += c.len_utf8(),
        }
    }
    Err(syntax_at(text, start, "字符串未闭合"))
}

fn scan_number(text: &str, start: usize) -> Result<usize, FormatError> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut pos = start;
    if matches!(bytes.get(pos), Some(b'+') | Some(b'-')) {
        pos += 1;
    }
    let rest = &bytes[pos.min(len)..];
    if rest.starts_with(b"Infinity") {
        return Ok(pos + 8);
    }
    if rest.starts_with(b"NaN") {
        return Ok(pos + 3);
    }
    if bytes.get(pos) == Some(&b'0') && matches!(bytes.get(pos + 1), Some(b'x') | Some(b'X')) {
        pos += 2;
        let digits_start = pos;
        while bytes.get(pos).is_some_and(|byte| byte.is_ascii_hexdigit()) {
            pos += 1;
        }
        if pos == digits_start {
            return Err(syntax_at(text, start, "无效的十六进制数字"));
        }
        return Ok(pos);
    }
    let digits_start = pos;
    while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
        pos += 1;
    }
    let mut saw_dot = false;
    if bytes.get(pos) == Some(&b'.') {
        saw_dot = true;
        pos += 1;
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
    }
    if pos == digits_start || (saw_dot && pos == digits_start.saturating_add(1)) {
        return Err(syntax_at(text, start, "无效的数字"));
    }
    if matches!(bytes.get(pos), Some(b'e') | Some(b'E')) {
        let exponent = pos;
        pos += 1;
        if matches!(bytes.get(pos), Some(b'+') | Some(b'-')) {
            pos += 1;
        }
        let exponent_digits = pos;
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        if pos == exponent_digits {
            return Err(syntax_at(text, exponent, "无效的指数部分"));
        }
    }
    if let Some(next) = text.get(pos..).and_then(|tail| tail.chars().next()) {
        if is_ident_start(next) || next == '.' {
            return Err(syntax_at(text, start, "无效的数字"));
        }
    }
    Ok(pos)
}

// ----------------------------------------------------------------------
// Syntax tree
// ----------------------------------------------------------------------

struct Document {
    leading: Vec<String>,
    roots: Vec<Node>,
    trailing: Vec<String>,
}

struct Node {
    leading: Vec<String>,
    value: Value,
    trailing: Option<String>,
}

enum Value {
    Object(Object),
    Array(Array),
    Scalar(String),
}

struct Object {
    members: Vec<Member>,
    tail: Vec<String>,
}

struct Member {
    leading: Vec<String>,
    key: String,
    value: Node,
}

struct Array {
    items: Vec<Node>,
    tail: Vec<String>,
}

struct Parser<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    index: usize,
}

impl<'a> Parser<'a> {
    fn current(&self) -> Token {
        self.tokens.get(self.index).copied().unwrap_or(Token::new(
            Kind::Eof,
            self.text.len(),
            self.text.len(),
        ))
    }

    fn peek_kind(&self) -> Kind {
        self.current().kind
    }

    fn token_text(&self, token: Token) -> &'a str {
        self.text.get(token.start..token.end).unwrap_or_default()
    }

    fn error_at(&self, token: Token, message: impl Into<String>) -> FormatError {
        syntax_at(self.text, token.start, message)
    }

    fn take_comments(&mut self) -> Vec<String> {
        let mut comments = Vec::new();
        loop {
            let token = self.current();
            if !matches!(token.kind, Kind::LineComment | Kind::BlockComment) {
                break;
            }
            comments.push(self.token_text(token).to_owned());
            self.index = self.index.saturating_add(1);
        }
        comments
    }

    /// Takes the comment following `value_end` when it starts on the same line.
    fn take_trailing_comment(&mut self, value_end: usize) -> Option<String> {
        let token = self.current();
        if !matches!(token.kind, Kind::LineComment | Kind::BlockComment) {
            return None;
        }
        let between = self.text.get(value_end..token.start)?;
        if between.contains('\n') {
            return None;
        }
        self.index = self.index.saturating_add(1);
        Some(self.token_text(token).to_owned())
    }

    fn parse_document(&mut self) -> Result<Document, FormatError> {
        let mut leading = self.take_comments();
        if self.peek_kind() == Kind::Eof {
            return Err(empty_error());
        }
        let mut roots = Vec::new();
        let trailing;
        loop {
            let (value, end) = self.parse_value()?;
            let trailing_same_line = self.take_trailing_comment(end);
            roots.push(Node {
                leading: std::mem::take(&mut leading),
                value,
                trailing: trailing_same_line,
            });
            let mut after = self.take_comments();
            if self.peek_kind() == Kind::Comma {
                self.index = self.index.saturating_add(1);
                let comma_end = self.tokens[self.index.saturating_sub(1)].end;
                if let Some(comment) = self.take_trailing_comment(comma_end) {
                    if let Some(last) = roots.last_mut() {
                        if last.trailing.is_none() {
                            last.trailing = Some(comment);
                        }
                    }
                }
                after.extend(self.take_comments());
                if self.peek_kind() == Kind::Eof {
                    trailing = after;
                    break;
                }
                leading = after;
                continue;
            }
            if self.peek_kind() == Kind::Eof {
                trailing = after;
                break;
            }
            if starts_value(self.peek_kind()) {
                // Adjacent top-level values separated by whitespace only.
                leading = after;
                continue;
            }
            return Err(self.error_at(self.current(), "值之后存在多余的内容"));
        }
        Ok(Document {
            leading: Vec::new(),
            roots,
            trailing,
        })
    }

    fn parse_value(&mut self) -> Result<(Value, usize), FormatError> {
        let token = self.current();
        match token.kind {
            Kind::LBrace => self.parse_object(),
            Kind::LBracket => self.parse_array(),
            Kind::Str | Kind::Number => {
                self.index = self.index.saturating_add(1);
                Ok((Value::Scalar(self.token_text(token).to_owned()), token.end))
            }
            Kind::Word => {
                let word = self.token_text(token);
                if matches!(word, "true" | "false" | "null" | "NaN" | "Infinity") {
                    self.index = self.index.saturating_add(1);
                    Ok((Value::Scalar(word.to_owned()), token.end))
                } else {
                    Err(self.error_at(token, format!("无法识别的值 '{word}'")))
                }
            }
            Kind::Eof => Err(self.error_at(token, "文档意外结束，缺少值")),
            _ => Err(self.error_at(token, "此处应为值")),
        }
    }

    fn parse_object(&mut self) -> Result<(Value, usize), FormatError> {
        let open = self.current();
        self.index = self.index.saturating_add(1);
        let mut members: Vec<Member> = Vec::new();
        let mut first = true;
        loop {
            let mut leading = self.take_comments();
            match self.peek_kind() {
                Kind::RBrace => {
                    let close = self.current();
                    self.index = self.index.saturating_add(1);
                    return Ok((
                        Value::Object(Object {
                            members,
                            tail: leading,
                        }),
                        close.end,
                    ));
                }
                Kind::Eof => return Err(self.error_at(open, "对象未闭合（缺少 '}'）")),
                _ => {}
            }
            if !first {
                if self.peek_kind() != Kind::Comma {
                    return Err(self.error_at(self.current(), "对象成员之间缺少逗号 ','"));
                }
                let comma_end = self.current().end;
                self.index = self.index.saturating_add(1);
                if let Some(comment) = self.take_trailing_comment(comma_end) {
                    match members.last_mut() {
                        Some(last) if last.value.trailing.is_none() => {
                            last.value.trailing = Some(comment);
                        }
                        _ => leading.insert(0, comment),
                    }
                }
                leading.extend(self.take_comments());
                match self.peek_kind() {
                    Kind::RBrace => {
                        let close = self.current();
                        self.index = self.index.saturating_add(1);
                        return Ok((
                            Value::Object(Object {
                                members,
                                tail: leading,
                            }),
                            close.end,
                        ));
                    }
                    Kind::Eof => return Err(self.error_at(open, "对象未闭合（缺少 '}'）")),
                    _ => {}
                }
            }
            let key_token = self.current();
            let key = match key_token.kind {
                Kind::Str | Kind::Word => {
                    self.index = self.index.saturating_add(1);
                    self.token_text(key_token).to_owned()
                }
                _ => return Err(self.error_at(key_token, "对象的键必须是字符串或标识符")),
            };
            if self.peek_kind() != Kind::Colon {
                return Err(self.error_at(self.current(), "键后缺少冒号 ':'"));
            }
            self.index = self.index.saturating_add(1);
            leading.extend(self.take_comments());
            let (value, end) = self.parse_value()?;
            let trailing = self.take_trailing_comment(end);
            members.push(Member {
                leading,
                key,
                value: Node {
                    leading: Vec::new(),
                    value,
                    trailing,
                },
            });
            first = false;
        }
    }

    fn parse_array(&mut self) -> Result<(Value, usize), FormatError> {
        let open = self.current();
        self.index = self.index.saturating_add(1);
        let mut items: Vec<Node> = Vec::new();
        let mut first = true;
        loop {
            let mut leading = self.take_comments();
            match self.peek_kind() {
                Kind::RBracket => {
                    let close = self.current();
                    self.index = self.index.saturating_add(1);
                    return Ok((
                        Value::Array(Array {
                            items,
                            tail: leading,
                        }),
                        close.end,
                    ));
                }
                Kind::Eof => return Err(self.error_at(open, "数组未闭合（缺少 ']'）")),
                _ => {}
            }
            if !first {
                if self.peek_kind() != Kind::Comma {
                    return Err(self.error_at(self.current(), "数组元素之间缺少逗号 ','"));
                }
                let comma_end = self.current().end;
                self.index = self.index.saturating_add(1);
                if let Some(comment) = self.take_trailing_comment(comma_end) {
                    match items.last_mut() {
                        Some(last) if last.trailing.is_none() => last.trailing = Some(comment),
                        _ => leading.insert(0, comment),
                    }
                }
                leading.extend(self.take_comments());
                match self.peek_kind() {
                    Kind::RBracket => {
                        let close = self.current();
                        self.index = self.index.saturating_add(1);
                        return Ok((
                            Value::Array(Array {
                                items,
                                tail: leading,
                            }),
                            close.end,
                        ));
                    }
                    Kind::Eof => return Err(self.error_at(open, "数组未闭合（缺少 ']'）")),
                    _ => {}
                }
            }
            let (value, end) = self.parse_value()?;
            let trailing = self.take_trailing_comment(end);
            items.push(Node {
                leading,
                value,
                trailing,
            });
            first = false;
        }
    }
}

fn parse_document(text: &str) -> Result<Document, FormatError> {
    let tokens = tokenize(text)?;
    let mut parser = Parser {
        text,
        tokens,
        index: 0,
    };
    parser.parse_document()
}

fn starts_value(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::LBrace | Kind::LBracket | Kind::Str | Kind::Number | Kind::Word
    )
}

/// Generates tail-repair candidates for truncated JSON text, ordered from
/// least destructive (close what is open) to most aggressive (drop trailing
/// incomplete lines). Bracket matching ignores strings and comments.
fn repair_candidates(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut line_cuts: Vec<usize> = text.match_indices('\n').map(|(i, _)| i).collect();
    line_cuts.push(text.len());
    line_cuts.sort_unstable_by(|a, b| b.cmp(a));
    line_cuts.dedup();

    let mut candidates = Vec::new();
    // First candidate: close unclosed string (if any) and open brackets at EOF.
    let (eof_stack, eof_quote) = scan_prefix(text, bytes.len());
    let eof_base = close_open_string(text, eof_quote);
    candidates.push(finish_candidate(&eof_base, eof_base.len(), &eof_stack));

    for end in line_cuts.into_iter().take(80) {
        let (stack, _) = scan_prefix(text, end);
        candidates.push(finish_candidate(text, end, &stack));
        // Variant where an unclosed string on that line is closed instead of dropped.
        let (stack_at_eof_of_prefix, quote) = scan_prefix(text, end);
        if let Some(q) = quote {
            let closed = close_open_string(&text[..end], Some(q));
            candidates.push(finish_candidate(
                &closed,
                closed.len(),
                &stack_at_eof_of_prefix,
            ));
        }
    }
    let non_ws_total = text
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .count()
        .max(1);
    let mut deduped: Vec<String> = Vec::with_capacity(candidates.len().min(160));
    for candidate in candidates {
        let non_ws = candidate
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .count();
        if non_ws == 0 || non_ws * 10 < non_ws_total * 6 {
            continue;
        }
        if !deduped.contains(&candidate) {
            deduped.push(candidate);
        }
        if deduped.len() >= 160 {
            break;
        }
    }
    deduped
}

/// Scans up to `end` and returns the open bracket stack and the byte of an
/// unclosed string quote at `end` (if the last token is an unfinished string).
fn scan_prefix(text: &str, end: usize) -> (Vec<u8>, Option<u8>) {
    let bytes = text.as_bytes();
    let limit = end.min(bytes.len());
    let mut stack = Vec::new();
    let mut open_quote: Option<u8> = None;
    let mut pos = 0usize;
    while pos < limit {
        let b = bytes[pos];
        if let Some(quote) = open_quote {
            if b == b'\\' {
                pos = (pos + 2).min(limit);
                continue;
            }
            if b == quote {
                open_quote = None;
                pos += 1;
                continue;
            }
            if b == b'\n' || b == b'\r' {
                // Newline inside string: it was never closed on its line.
                open_quote = None;
            }
            pos += 1;
            continue;
        }
        if b == b'/' && pos + 1 < limit && bytes[pos + 1] == b'/' {
            while pos < limit && bytes[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        if b == b'/' && pos + 1 < limit && bytes[pos + 1] == b'*' {
            pos += 2;
            while pos + 1 < limit && !(bytes[pos] == b'*' && bytes[pos + 1] == b'/') {
                pos += 1;
            }
            pos = (pos + 2).min(limit);
            continue;
        }
        match b {
            b'"' | b'\'' => open_quote = Some(b),
            b'{' | b'[' => stack.push(b),
            b'}' | b']' => {
                stack.pop();
            }
            _ => {}
        }
        pos += 1;
    }
    (stack, open_quote)
}

fn close_open_string(text: &str, quote: Option<u8>) -> String {
    let mut out = text.to_owned();
    if let Some(q) = quote {
        out.push(q as char);
    }
    out
}

fn finish_candidate(text: &str, prefix_end: usize, stack: &[u8]) -> String {
    let mut out = text[..prefix_end.min(text.len())].to_owned();
    trim_trailing_separators(&mut out);
    for open in stack.iter().rev() {
        out.push(if *open == b'{' { '}' } else { ']' });
    }
    out
}

fn trim_trailing_separators(text: &mut String) {
    loop {
        let trimmed_len = text.trim_end().len();
        text.truncate(trimmed_len);
        if text.ends_with(',') || text.ends_with(':') {
            text.pop();
            continue;
        }
        break;
    }
}

// ----------------------------------------------------------------------
// Pretty printer
// ----------------------------------------------------------------------

struct Printer<'a> {
    out: String,
    unit: String,
    eol: &'a str,
}

impl<'a> Printer<'a> {
    fn new(options: &FormatOptions<'a>, capacity: usize) -> Self {
        Self {
            out: String::with_capacity(capacity),
            unit: options.indent_unit(),
            eol: options.eol,
        }
    }

    fn begin_line(&mut self, level: usize) {
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push_str(self.eol);
        }
        for _ in 0..level {
            self.out.push_str(&self.unit);
        }
    }

    fn write_trailing(&mut self, trailing: Option<&str>) {
        if let Some(comment) = trailing {
            self.out.push(' ');
            self.out.push_str(comment);
        }
    }

    fn write_node(&mut self, node: &Node, level: usize, comma: bool) {
        for comment in &node.leading {
            self.begin_line(level);
            self.out.push_str(comment);
        }
        self.write_value(&node.value, level, true);
        if comma {
            self.out.push(',');
        }
        self.write_trailing(node.trailing.as_deref());
    }

    fn write_value(&mut self, value: &Value, level: usize, start_line: bool) {
        match value {
            Value::Scalar(raw) => {
                if start_line {
                    self.begin_line(level);
                }
                self.out.push_str(raw);
            }
            Value::Array(array) => self.write_array(array, level, start_line),
            Value::Object(object) => self.write_object(object, level, start_line),
        }
    }

    fn write_array(&mut self, array: &Array, level: usize, start_line: bool) {
        if array.items.is_empty() && array.tail.is_empty() {
            if start_line {
                self.begin_line(level);
            }
            self.out.push_str("[]");
            return;
        }
        if start_line {
            self.begin_line(level);
        }
        self.out.push('[');
        let count = array.items.len();
        for (index, item) in array.items.iter().enumerate() {
            self.write_node(item, level.saturating_add(1), index + 1 < count);
        }
        for comment in &array.tail {
            self.begin_line(level.saturating_add(1));
            self.out.push_str(comment);
        }
        self.begin_line(level);
        self.out.push(']');
    }

    fn write_object(&mut self, object: &Object, level: usize, start_line: bool) {
        if object.members.is_empty() && object.tail.is_empty() {
            if start_line {
                self.begin_line(level);
            }
            self.out.push_str("{}");
            return;
        }
        if start_line {
            self.begin_line(level);
        }
        self.out.push('{');
        let count = object.members.len();
        for (index, member) in object.members.iter().enumerate() {
            let inner = level.saturating_add(1);
            for comment in &member.leading {
                self.begin_line(inner);
                self.out.push_str(comment);
            }
            self.begin_line(inner);
            self.out.push_str(&member.key);
            self.out.push_str(": ");
            self.write_value(&member.value.value, inner, false);
            if index + 1 < count {
                self.out.push(',');
            }
            self.write_trailing(member.value.trailing.as_deref());
        }
        for comment in &object.tail {
            self.begin_line(level.saturating_add(1));
            self.out.push_str(comment);
        }
        self.begin_line(level);
        self.out.push('}');
    }
}

fn print_document(document: &Document, options: &FormatOptions<'_>, text_len: usize) -> String {
    let capacity = text_len
        .saturating_mul(2)
        .saturating_add(options.eol.len().saturating_mul(16))
        .min(64 * 1024 * 1024);
    let mut printer = Printer::new(options, capacity);
    for comment in &document.leading {
        printer.begin_line(0);
        printer.out.push_str(comment);
    }
    for (index, node) in document.roots.iter().enumerate() {
        if index > 0 {
            printer.out.push(',');
        }
        for comment in &node.leading {
            printer.begin_line(0);
            printer.out.push_str(comment);
        }
        printer.write_value(&node.value, 0, true);
        printer.write_trailing(node.trailing.as_deref());
    }
    for comment in &document.trailing {
        printer.begin_line(0);
        printer.out.push_str(comment);
    }
    printer.out
}

fn write_minified(out: &mut String, value: &Value) {
    match value {
        Value::Scalar(raw) => out.push_str(raw),
        Value::Array(array) => {
            out.push('[');
            for (index, item) in array.items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_minified(out, &item.value);
            }
            out.push(']');
        }
        Value::Object(object) => {
            out.push('{');
            for (index, member) in object.members.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&member.key);
                out.push(':');
                write_minified(out, &member.value.value);
            }
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spaces(width: usize) -> FormatOptions<'static> {
        FormatOptions {
            indent_width: width,
            indent_with_tabs: false,
            eol: "\n",
        }
    }

    #[test]
    fn formats_nested_json_with_in_order_keys() {
        let input = r#"{"z":1,"a":{"b":[true,null,"x"],"c":{}},"empty":[]}"#;
        let formatted = format_json(input, &spaces(2)).expect("format");
        assert_eq!(
            formatted,
            "{\n  \"z\": 1,\n  \"a\": {\n    \"b\": [\n      true,\n      null,\n      \"x\"\n    ],\n    \"c\": {}\n  },\n  \"empty\": []\n}"
        );
    }

    #[test]
    fn honours_tabs_crlf_and_custom_width() {
        let options = FormatOptions {
            indent_width: 4,
            indent_with_tabs: true,
            eol: "\r\n",
        };
        let formatted = format_json("{\"a\":[1]}", &options).expect("format");
        assert_eq!(formatted, "{\r\n\t\"a\": [\r\n\t\t1\r\n\t]\r\n}");

        let wide = format_json("{\"a\":[1]}", &spaces(4)).expect("format");
        assert_eq!(wide, "{\n    \"a\": [\n        1\n    ]\n}");
    }

    #[test]
    fn keeps_strings_numbers_and_escapes_verbatim() {
        let input = r#"{"path":"C:\\temp\\","unicode":"\u00e9","big":1.5e10,"neg":-0.25}"#;
        let formatted = format_json(input, &spaces(2)).expect("format");
        assert!(formatted.contains(r#""path": "C:\\temp\\""#), "{formatted}");
        assert!(formatted.contains(r#""unicode": "\u00e9""#), "{formatted}");
        assert!(formatted.contains("\"big\": 1.5e10"), "{formatted}");
        assert!(formatted.contains("\"neg\": -0.25"), "{formatted}");
    }

    #[test]
    fn accepts_jsonc_comments_trailing_commas_and_keeps_comments() {
        let input = "{\n  // leading\n  \"a\": 1, // one\n  /* block */\n  \"b\": [\n    1,\n    2, // two\n  ],\n  // tail\n}\n";
        let formatted = format_json(input, &spaces(2)).expect("format");
        assert_eq!(
            formatted,
            "{\n  // leading\n  \"a\": 1, // one\n  /* block */\n  \"b\": [\n    1,\n    2 // two\n  ]\n  // tail\n}"
        );
    }

    #[test]
    fn accepts_json5_syntax() {
        let input = "{unquoted: 'single', hex: 0x1F, plus: +2, dot: .5, nan: NaN}";
        let formatted = format_json(input, &spaces(2)).expect("format");
        assert_eq!(
            formatted,
            "{\n  unquoted: 'single',\n  hex: 0x1F,\n  plus: +2,\n  dot: .5,\n  nan: NaN\n}"
        );
        let minified = minify_json(input, "\n").expect("minify");
        assert_eq!(
            minified,
            "{unquoted:'single',hex:0x1F,plus:+2,dot:.5,nan:NaN}"
        );
    }

    #[test]
    fn minify_strips_comments_and_whitespace() {
        let input = "{\n  \"a\": [1, 2, 3], // numbers\n  \"b\": \"x y\"\n}";
        assert_eq!(
            minify_json(input, "\n").expect("minify"),
            "{\"a\":[1,2,3],\"b\":\"x y\"}"
        );
    }

    #[test]
    fn reports_syntax_errors_with_position() {
        let error = format_json("{\n  \"a\": [1, 2\n}", &spaces(2)).expect_err("must fail");
        let FormatError::Syntax { line, column, .. } = &error else {
            panic!("expected syntax error, got {error:?}");
        };
        assert_eq!(*line, 3, "{error}");
        assert!(*column >= 1);

        let missing_colon = format_json("{ \"a\" 1 }", &spaces(2)).expect_err("must fail");
        assert!(
            missing_colon.to_string().contains("冒号"),
            "{missing_colon}"
        );

        let unterminated = format_json("{\"a\": \"oops}", &spaces(2)).expect_err("must fail");
        assert!(
            unterminated.to_string().contains("字符串未闭合"),
            "{unterminated}"
        );
    }

    #[test]
    fn empty_input_is_rejected() {
        let error = format_json("   \n\t", &spaces(2)).expect_err("must fail");
        assert!(error.to_string().contains("文档为空"), "{error}");
        let error = format_json("// only a comment\n", &spaces(2)).expect_err("must fail");
        assert!(error.to_string().contains("文档为空"), "{error}");
    }

    #[test]
    fn formats_and_minifies_json_lines() {
        let input = "{\"id\":1,\"tags\":[\"a\"]}\n\n{\"id\":2}\r\n";
        let formatted = format_json_lines(input, &spaces(2)).expect("format");
        assert_eq!(
            formatted,
            "{\n  \"id\": 1,\n  \"tags\": [\n    \"a\"\n  ]\n}\n{\n  \"id\": 2\n}"
        );
        let minified = minify_json_lines(input, "\n").expect("minify");
        assert_eq!(minified, "{\"id\":1,\"tags\":[\"a\"]}\n{\"id\":2}");
    }

    #[test]
    fn json_lines_errors_point_at_the_original_line() {
        let input = "{\"a\":1}\n{\"b\":}\n";
        let error = format_json_lines(input, &spaces(2)).expect_err("must fail");
        assert!(error.to_string().contains("第 2 行"), "{error}");
    }

    #[test]
    fn top_level_scalars_and_comments_are_supported() {
        let formatted = format_json("// head\n\"value\" // tail", &spaces(2)).expect("format");
        assert_eq!(formatted, "// head\n\"value\" // tail");
        assert_eq!(minify_json("  [ ] ", "\n").expect("minify"), "[]");
    }
}
