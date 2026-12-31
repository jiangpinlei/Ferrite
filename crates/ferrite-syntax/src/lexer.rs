//! Line-oriented syntax tokenizer.
//!
//! The lexer is intentionally line-based so it can highlight only the lines
//! visible in the viewport. Multi-line constructs (block comments, Python
//! triple-quoted strings and fenced Markdown code blocks) are carried between
//! lines through [`LexerState`].

use crate::language::{Language, LanguageFlavor, TokenKind};

/// A highlighted span inside one line, in byte offsets relative to the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenSpan {
    /// Inclusive start byte offset.
    pub start: usize,
    /// Exclusive end byte offset.
    pub end: usize,
    /// Semantic class of the span.
    pub kind: TokenKind,
}

/// Cross-line lexer state.
///
/// `LexerState::default()` is the state at the start of a document. A caller
/// that caches one state per line should invalidate all cached states at and
/// after the first line touched by an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LexerState {
    pub(crate) block_depth: u32,
    pub(crate) triple_quote: Option<u8>,
    pub(crate) markdown_fence: bool,
}

impl LexerState {
    /// Creates the initial state at the top of a document.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if the state is identical to a fresh document's state.
    #[must_use]
    pub fn is_initial(&self) -> bool {
        self.block_depth == 0 && self.triple_quote.is_none() && !self.markdown_fence
    }

    /// Returns `true` while inside a fenced Markdown code block.
    ///
    /// A renderer can use this to style the lines between a ```` ``` ```` /
    /// `~~~` opener and its matching closer as a code block without parsing
    /// the document from the top.
    #[must_use]
    pub fn in_markdown_fence(&self) -> bool {
        self.markdown_fence
    }
}

/// Tokenizes one line and advances `state` to the state for the next line.
///
/// The returned spans are contiguous, sorted and cover the complete line
/// (byte `0..line.len()`), with gaps filled by [`TokenKind::Plain`]. Empty
/// lines produce an empty vector.
///
/// # Examples
///
/// ```
/// use ferrite_syntax::{lex_line, LanguageRegistry, LexerState, TokenKind};
///
/// let registry = LanguageRegistry::with_builtins();
/// let rust = registry.find("rust").expect("rust");
/// let mut state = LexerState::new();
/// let spans = lex_line(rust, "let x = 42; // answer", &mut state);
/// assert!(spans.iter().any(|s| s.kind == TokenKind::Keyword));
/// assert!(spans.last().map(|s| s.kind) == Some(TokenKind::Comment));
/// ```
#[must_use]
pub fn lex_line(language: &Language, line: &str, state: &mut LexerState) -> Vec<TokenSpan> {
    if line.is_empty() {
        return Vec::new();
    }
    let mut spans = Vec::new();
    match language.definition.flavor {
        LanguageFlavor::Plain => {
            spans.push(TokenSpan {
                start: 0,
                end: line.len(),
                kind: TokenKind::Plain,
            });
            spans
        }
        LanguageFlavor::Markdown => {
            lex_markdown(line, state, &mut spans);
            finish_spans(spans, line.len())
        }
        LanguageFlavor::Markup => {
            lex_markup(language, line, state, &mut spans);
            finish_spans(spans, line.len())
        }
        LanguageFlavor::Generic => {
            lex_generic(language, line, state, &mut spans);
            finish_spans(spans, line.len())
        }
    }
}

fn push_token(spans: &mut Vec<TokenSpan>, kind: TokenKind, start: usize, end: usize) {
    if start >= end {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.end == start && last.kind == kind {
            last.end = end;
            return;
        }
    }
    spans.push(TokenSpan { start, end, kind });
}

/// Fills gaps between tokens with `Plain` spans so spans cover `0..line_len`.
fn finish_spans(spans: Vec<TokenSpan>, line_len: usize) -> Vec<TokenSpan> {
    let mut out = Vec::with_capacity(spans.len() + 4);
    let mut cursor = 0usize;
    for span in spans {
        let start = span.start.min(line_len);
        let end = span.end.min(line_len);
        if end <= cursor || end <= start {
            continue;
        }
        if start > cursor {
            out.push(TokenSpan {
                start: cursor,
                end: start,
                kind: TokenKind::Plain,
            });
        }
        out.push(TokenSpan {
            start: span.start.max(cursor).min(line_len),
            end,
            kind: span.kind,
        });
        cursor = end;
    }
    if cursor < line_len {
        out.push(TokenSpan {
            start: cursor,
            end: line_len,
            kind: TokenKind::Plain,
        });
    }
    out
}

fn lex_generic(
    language: &Language,
    line: &str,
    state: &mut LexerState,
    spans: &mut Vec<TokenSpan>,
) {
    let len = line.len();
    let definition = &language.definition;

    // Continue a triple-quoted string carried over from a previous line.
    if let Some(quote) = state.triple_quote {
        let delimiter = if quote == b'"' { "\"\"\"" } else { "'''" };
        if let Some(found) = line.find(delimiter) {
            let end = (found + delimiter.len()).min(len);
            push_token(spans, TokenKind::String, 0, end);
            state.triple_quote = None;
            lex_generic_from(language, line, end, state, spans);
        } else {
            push_token(spans, TokenKind::String, 0, len);
        }
        return;
    }

    // Continue a block comment carried over from a previous line.
    if state.block_depth > 0 && definition.block_comment.is_some() {
        let next = consume_block_comment(language, line, 0, 0, state, spans);
        lex_generic_from(language, line, next, state, spans);
        return;
    }
    if state.block_depth > 0 {
        state.block_depth = 0;
    }
    lex_generic_from(language, line, 0, state, spans);
}

fn lex_generic_from(
    language: &Language,
    line: &str,
    mut pos: usize,
    state: &mut LexerState,
    spans: &mut Vec<TokenSpan>,
) {
    let len = line.len();
    let bytes = line.as_bytes();
    while pos < len {
        let rest = line.get(pos..).unwrap_or("");

        // Block comment start.
        if let Some(block) = &language.definition.block_comment {
            if !block.start.is_empty() && rest.starts_with(&block.start) {
                state.block_depth = 1;
                pos = consume_block_comment(
                    language,
                    line,
                    pos + block.start.len(),
                    pos,
                    state,
                    spans,
                );
                continue;
            }
        }

        // Line comment start.
        if language
            .definition
            .line_comments
            .iter()
            .any(|prefix| !prefix.is_empty() && rest.starts_with(prefix.as_str()))
        {
            push_token(spans, TokenKind::Comment, pos, len);
            return;
        }

        let Some(ch) = rest.chars().next() else {
            break;
        };

        // Triple-quoted strings.
        if language.definition.triple_quotes {
            let triple = if rest.starts_with("\"\"\"") {
                Some("\"\"\"")
            } else if rest.starts_with("'''") {
                Some("'''")
            } else {
                None
            };
            if let Some(delimiter) = triple {
                let body_start = pos + delimiter.len();
                if let Some(found) = line.get(body_start..).and_then(|s| s.find(delimiter)) {
                    let end = body_start + found + delimiter.len();
                    push_token(spans, TokenKind::String, pos, end);
                    pos = end;
                } else {
                    push_token(spans, TokenKind::String, pos, len);
                    state.triple_quote = Some(if delimiter == "\"\"\"" { b'"' } else { b'\'' });
                    return;
                }
                continue;
            }
        }

        // Strings.
        let is_delimiter = language
            .definition
            .string_delimiters
            .iter()
            .any(|delimiter| delimiter.starts_with(ch));
        if is_delimiter {
            let char_literals = uses_char_literals(language);
            let end_opt = if ch == '\'' && char_literals {
                scan_char_literal(line, pos)
            } else {
                scan_string(line, pos, ch)
            };
            if let Some(end) = end_opt {
                push_token(spans, TokenKind::String, pos, end);
                pos = end;
                continue;
            }
            if ch == '\'' && char_literals {
                // In char-literal languages an unmatched single quote is
                // usually a Rust lifetime or an operator, not a string start.
                // Other languages (Python, JS, SQL, ...) use `'...'` for
                // ordinary strings and highlight the rest of the line below.
                if language.id() == "rust" {
                    push_token(spans, TokenKind::Punctuation, pos, pos + ch.len_utf8());
                    pos += ch.len_utf8();
                    continue;
                }
            }
            if ch == '\'' && !char_literals {
                push_token(spans, TokenKind::String, pos, len);
                return;
            }
            push_token(spans, TokenKind::String, pos, len);
            return;
        }

        // Numbers (including a unary sign in value positions, as in JSON).
        let after_sign_digit = matches!(ch, '+' | '-')
            && bytes.get(pos + 1).is_some_and(u8::is_ascii_digit)
            && sign_allowed_before(line, pos);
        if ch.is_ascii_digit()
            || (ch == '.' && bytes.get(pos + 1).is_some_and(u8::is_ascii_digit))
            || after_sign_digit
        {
            let mut end = pos + ch.len_utf8();
            while end < len {
                let byte = bytes[end];
                let exponent_sign = (byte == b'+' || byte == b'-')
                    && end > pos
                    && matches!(bytes[end - 1], b'e' | b'E' | b'p' | b'P');
                if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.' || exponent_sign {
                    end += 1;
                } else {
                    break;
                }
            }
            let end = end.min(len);
            push_token(spans, TokenKind::Number, pos, end);
            pos = end;
            continue;
        }

        // Identifiers and keywords.
        if ch.is_alphabetic() || ch == '_' {
            let mut end = pos + ch.len_utf8();
            for (offset, next) in line.get(end..).unwrap_or("").char_indices() {
                if next.is_alphanumeric() || next == '_' {
                    end = pos + ch.len_utf8() + offset + next.len_utf8();
                } else {
                    break;
                }
            }
            let identifier = line.get(pos..end).unwrap_or("");
            let kind = language.classify_identifier(identifier).or_else(|| {
                let after = line.get(end..).unwrap_or("").trim_start();
                if after.starts_with('(') {
                    Some(TokenKind::Function)
                } else {
                    None
                }
            });
            if let Some(kind) = kind {
                push_token(spans, kind, pos, end);
            }
            pos = end;
            continue;
        }

        // Operators and punctuation.
        if is_operator_char(ch) {
            let mut end = pos + ch.len_utf8();
            for next in line.get(end..).unwrap_or("").chars() {
                if is_operator_char(next) {
                    end += next.len_utf8();
                } else {
                    break;
                }
            }
            push_token(spans, TokenKind::Operator, pos, end);
            pos = end;
            continue;
        }
        if is_punctuation_char(ch) {
            push_token(spans, TokenKind::Punctuation, pos, pos + ch.len_utf8());
            pos += ch.len_utf8();
            continue;
        }

        pos += ch.len_utf8();
    }
}

fn is_operator_char(ch: char) -> bool {
    matches!(
        ch,
        '+' | '-'
            | '*'
            | '/'
            | '%'
            | '='
            | '!'
            | '<'
            | '>'
            | '&'
            | '|'
            | '^'
            | '~'
            | '?'
            | ':'
            | '.'
            | '@'
            | '#'
            | '$'
            | '\\'
    )
}

fn is_punctuation_char(ch: char) -> bool {
    matches!(ch, '(' | ')' | '{' | '}' | '[' | ']' | ',' | ';')
}

/// Returns `true` when a `+`/`-` at `pos` sits in a value position where it
/// should be treated as the sign of a numeric literal.
fn sign_allowed_before(line: &str, pos: usize) -> bool {
    let before = line.get(..pos).unwrap_or("").trim_end();
    match before.chars().next_back() {
        None => true,
        Some(prev) => matches!(
            prev,
            '(' | '['
                | '{'
                | ','
                | ':'
                | '='
                | '+'
                | '-'
                | '*'
                | '/'
                | '%'
                | '<'
                | '>'
                | '!'
                | '&'
                | '|'
                | '?'
        ),
    }
}

/// Returns `true` for languages where a single-quoted token is a character
/// literal rather than an ordinary string (Python, JS, SQL, ...).
fn uses_char_literals(language: &Language) -> bool {
    matches!(
        language.id(),
        "rust" | "c" | "cpp" | "csharp" | "java" | "go" | "kotlin" | "swift"
    )
}

/// Scans a character literal such as `'a'`, `'\n'` or `'\u{1F600}'`.
///
/// Rust lifetimes (`'a`) are deliberately rejected: the closing quote must
/// appear immediately after one character (or an escape sequence), so the
/// apostrophe is not mistaken for the start of a string.
fn scan_char_literal(line: &str, start: usize) -> Option<usize> {
    let after = start + 1;
    let rest = line.get(after..)?;
    let (_, first) = rest.char_indices().next()?;
    if first == '\'' {
        return Some(after + 1);
    }
    if first != '\\' {
        let mut chars = rest.char_indices();
        let (first_offset, _) = chars.next()?;
        let (second_offset, second) = chars.next()?;
        if second == '\'' {
            return Some(after + second_offset + 1);
        }
        // A UTF-8 character occupies its own byte length; check that the quote
        // follows the complete scalar value.
        let first_len = first.len_utf8();
        if first_offset + first_len == second_offset && second == '\'' {
            return Some(after + second_offset + 1);
        }
        return None;
    }
    // Escape sequence: allow up to 12 characters (covers `\u{10FFFF}`).
    let mut escaped = true;
    let mut consumed = 0usize;
    for (offset, ch) in rest.char_indices() {
        consumed += 1;
        if consumed > 12 {
            return None;
        }
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == '\'' {
            return Some(after + offset + 1);
        } else if ch.is_whitespace() {
            return None;
        }
    }
    None
}

/// Scans a quoted string starting at `start` (which points at `quote`).
/// Returns the offset just after the closing quote, or `None` when unclosed.
fn scan_string(line: &str, start: usize, quote: char) -> Option<usize> {
    let body_start = start + quote.len_utf8();
    let mut escaped = false;
    for (offset, ch) in line.get(body_start..)?.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            return Some(body_start + offset + ch.len_utf8());
        }
    }
    None
}

/// Consumes the body of a block comment starting at `body_start` (just after
/// the opening delimiter, or at the start of a continuation line) and updates
/// `state.block_depth`.
fn consume_block_comment(
    language: &Language,
    line: &str,
    body_start: usize,
    token_start: usize,
    state: &mut LexerState,
    spans: &mut Vec<TokenSpan>,
) -> usize {
    let Some(block) = &language.definition.block_comment else {
        state.block_depth = 0;
        return body_start;
    };
    let len = line.len();
    let nested = block.nested && block.start != block.end;
    let mut cursor = body_start.min(len);
    loop {
        let rest = line.get(cursor..).unwrap_or("");
        let end_rel = rest.find(block.end.as_str());
        let start_rel = if nested {
            rest.find(block.start.as_str())
        } else {
            None
        };
        match (end_rel, start_rel) {
            (Some(end_pos), Some(start_pos)) if start_pos < end_pos => {
                state.block_depth = state.block_depth.saturating_add(1);
                cursor = cursor
                    .saturating_add(start_pos)
                    .saturating_add(block.start.len());
            }
            (Some(end_pos), _) => {
                state.block_depth = state.block_depth.saturating_sub(1);
                let after = cursor
                    .saturating_add(end_pos)
                    .saturating_add(block.end.len())
                    .min(len);
                if state.block_depth == 0 {
                    push_token(spans, TokenKind::Comment, token_start, after);
                    return after;
                }
                cursor = after;
                if cursor >= len {
                    push_token(spans, TokenKind::Comment, token_start, len);
                    return len;
                }
            }
            (None, Some(_)) => {
                let extra = rest.matches(block.start.as_str()).count();
                state.block_depth = state
                    .block_depth
                    .saturating_add(u32::try_from(extra).unwrap_or(u32::MAX));
                push_token(spans, TokenKind::Comment, token_start, len);
                return len;
            }
            (None, None) => {
                push_token(spans, TokenKind::Comment, token_start, len);
                return len;
            }
        }
    }
}

fn lex_markdown(line: &str, state: &mut LexerState, spans: &mut Vec<TokenSpan>) {
    let len = line.len();
    let trimmed = line.trim_start();
    if state.markdown_fence {
        push_token(spans, TokenKind::String, 0, len);
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            state.markdown_fence = false;
        }
        return;
    }
    if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        state.markdown_fence = true;
        push_token(spans, TokenKind::String, 0, len);
        return;
    }
    let leading = len - trimmed.len();
    if leading <= 3 && trimmed.starts_with('#') {
        push_token(spans, TokenKind::Heading, leading, len);
        return;
    }

    // Leading list markers.
    let mut pos = leading;
    let mut after_marker = leading;
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        after_marker = leading + 2;
    } else {
        let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            let suffix = trimmed.get(digits..).unwrap_or("");
            if suffix.starts_with(". ") || suffix.starts_with(") ") {
                after_marker = leading + digits + 2;
            }
        }
    }
    if after_marker > pos {
        push_token(spans, TokenKind::Operator, pos, pos + 1);
        pos = after_marker;
    }

    while pos < len {
        let rest = line.get(pos..).unwrap_or("");
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch == '`' {
            if let Some(found) = rest.get(1..).and_then(|s| s.find('`')) {
                let end = pos + 1 + found + 1;
                push_token(spans, TokenKind::String, pos, end);
                pos = end;
                continue;
            }
        }
        if rest.starts_with("](") {
            if let Some(found) = rest.get(2..).and_then(|s| s.find(')')) {
                let end = pos + 2 + found + 1;
                push_token(spans, TokenKind::Link, pos, end);
                pos = end;
                continue;
            }
        }
        if ch == '>' && pos == leading {
            push_token(spans, TokenKind::Operator, pos, pos + 1);
        }
        pos += ch.len_utf8();
    }
}

fn lex_markup(language: &Language, line: &str, state: &mut LexerState, spans: &mut Vec<TokenSpan>) {
    let len = line.len();
    let mut pos = 0usize;
    if state.block_depth > 0 {
        if language.definition.block_comment.is_some() {
            pos = consume_block_comment(language, line, 0, 0, state, spans);
        } else {
            state.block_depth = 0;
        }
    }
    while pos < len {
        let rest = line.get(pos..).unwrap_or("");
        if let Some(block) = &language.definition.block_comment {
            if rest.starts_with(block.start.as_str()) {
                state.block_depth = 1;
                pos = consume_block_comment(
                    language,
                    line,
                    pos + block.start.len(),
                    pos,
                    state,
                    spans,
                );
                continue;
            }
        }
        if rest.starts_with('<') {
            if let Some(rel_end) = find_tag_end(rest) {
                let tag_end = pos + rel_end;
                tokenize_tag(line, pos, tag_end, spans);
                pos = tag_end;
                continue;
            }
        }
        if rest.starts_with('&') {
            if let Some(semi) = rest.find(';') {
                let entity = rest.get(1..semi).unwrap_or("");
                if !entity.is_empty()
                    && entity.len() <= 10
                    && !entity.chars().any(char::is_whitespace)
                {
                    push_token(spans, TokenKind::Constant, pos, pos + semi + 1);
                    pos += semi + 1;
                    continue;
                }
            }
        }
        match rest.chars().next() {
            Some(ch) => pos += ch.len_utf8(),
            None => break,
        }
    }
}

/// Finds the offset just after the closing `>` of a tag, ignoring `>` inside
/// quoted attribute values. `text` starts with `<`.
fn find_tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut iter = text.char_indices().peekable();
    iter.next()?; // skip '<'
    for (index, ch) in iter {
        match quote {
            Some(active) => {
                if ch == active {
                    quote = None;
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch == '>' {
                    return Some(index + 1);
                }
            }
        }
    }
    None
}

/// Tokenizes one complete tag (from `<` through `>`).
fn tokenize_tag(line: &str, start: usize, end: usize, spans: &mut Vec<TokenSpan>) {
    let mut pos = start;
    let Some(tag) = line.get(start..end) else {
        return;
    };
    if !tag.starts_with('<') {
        return;
    }
    push_token(spans, TokenKind::Punctuation, pos, pos + 1);
    pos += 1;

    let mut expecting_name = true;
    while pos < end {
        let Some(rest) = line.get(pos..end) else {
            break;
        };
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch == '>' {
            push_token(spans, TokenKind::Punctuation, pos, pos + 1);
            pos += 1;
            expecting_name = false;
            continue;
        }
        if ch == '/' {
            push_token(spans, TokenKind::Punctuation, pos, pos + 1);
            pos += 1;
            expecting_name = true;
            continue;
        }
        if ch == '=' {
            push_token(spans, TokenKind::Operator, pos, pos + 1);
            pos += 1;
            expecting_name = false;
            continue;
        }
        if ch.is_whitespace() {
            pos += ch.len_utf8();
            continue;
        }
        if ch == '"' || ch == '\'' {
            let mut close = None;
            for (offset, next) in rest.get(ch.len_utf8()..).unwrap_or("").char_indices() {
                if next == ch {
                    close = Some(pos + ch.len_utf8() + offset + next.len_utf8());
                    break;
                }
            }
            let string_end = close.unwrap_or(end.saturating_sub(1)).min(end);
            push_token(spans, TokenKind::String, pos, string_end);
            pos = string_end;
            continue;
        }
        if ch.is_alphanumeric() || matches!(ch, '_' | ':' | '-' | '.' | '!') {
            let mut name_end = pos + ch.len_utf8();
            for next in rest.get(ch.len_utf8()..).unwrap_or("").chars() {
                if next.is_alphanumeric() || matches!(next, '_' | ':' | '-' | '.') {
                    name_end += next.len_utf8();
                } else {
                    break;
                }
            }
            let kind = if expecting_name {
                TokenKind::Keyword
            } else {
                TokenKind::Attribute
            };
            push_token(spans, kind, pos, name_end);
            if expecting_name {
                expecting_name = false;
            }
            pos = name_end;
            continue;
        }
        pos += ch.len_utf8();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LanguageRegistry;

    fn registry() -> LanguageRegistry {
        LanguageRegistry::with_builtins()
    }

    fn spans_text<'a>(line: &'a str, spans: &[TokenSpan]) -> Vec<(&'a str, TokenKind)> {
        spans
            .iter()
            .map(|span| (&line[span.start..span.end], span.kind))
            .collect()
    }

    fn assert_covers(line: &str, spans: &[TokenSpan]) {
        if line.is_empty() {
            assert!(spans.is_empty());
            return;
        }
        let mut cursor = 0;
        for span in spans {
            assert_eq!(span.start, cursor, "gap or overlap in spans for {line:?}");
            assert!(span.end > span.start, "empty span in {line:?}");
            assert!(line.is_char_boundary(span.start));
            assert!(line.is_char_boundary(span.end));
            cursor = span.end;
        }
        assert_eq!(cursor, line.len(), "spans must cover the whole line");
    }

    #[test]
    fn plain_text_is_one_plain_span() {
        let reg = registry();
        let plain = reg.find("plain").expect("plain");
        let mut state = LexerState::new();
        let line = "fn main() { // not highlighted }";
        let spans = lex_line(plain, line, &mut state);
        assert_eq!(
            spans,
            vec![TokenSpan {
                start: 0,
                end: line.len(),
                kind: TokenKind::Plain
            }]
        );
    }

    #[test]
    fn rust_line_highlights_keywords_strings_numbers_and_comments() {
        let reg = registry();
        let rust = reg.find("rust").expect("rust");
        let mut state = LexerState::new();
        let line = r#"let x: u32 = 42 + foo("hi"); // note"#;
        let spans = lex_line(rust, line, &mut state);
        assert_covers(line, &spans);
        let tokens = spans_text(line, &spans);
        assert!(tokens.contains(&("let", TokenKind::Keyword)));
        assert!(tokens.contains(&("u32", TokenKind::Type)));
        assert!(tokens.contains(&("42", TokenKind::Number)));
        assert!(tokens.contains(&(r#""hi""#, TokenKind::String)));
        assert!(tokens.contains(&("foo", TokenKind::Function)));
        assert!(tokens.contains(&("// note", TokenKind::Comment)));
        assert!(state.is_initial());
    }

    #[test]
    fn rust_nested_block_comments_span_lines() {
        let reg = registry();
        let rust = reg.find("rust").expect("rust");
        let mut state = LexerState::new();
        let first = lex_line(rust, "let a = 1; /* outer /* inner */", &mut state);
        let last = first.last().expect("span");
        assert_eq!(last.kind, TokenKind::Comment);
        let second = lex_line(rust, "still comment */ let b = 2;", &mut state);
        assert_covers("still comment */ let b = 2;", &second);
        assert_eq!(second[0].kind, TokenKind::Comment);
        assert_eq!(
            &"still comment */ let b = 2;"[second[0].start..second[0].end],
            "still comment */"
        );
        assert!(second.iter().any(|s| s.kind == TokenKind::Number));
        assert!(state.is_initial());
    }

    #[test]
    fn rust_lifetimes_are_not_treated_as_strings() {
        let reg = registry();
        let rust = reg.find("rust").expect("rust");
        let mut state = LexerState::new();
        let line = "fn f<'a>(s: &'a str) -> &'a str { s }";
        let spans = lex_line(rust, line, &mut state);
        assert_covers(line, &spans);
        assert!(spans.iter().all(|s| s.kind != TokenKind::String));
    }

    #[test]
    fn python_and_javascript_single_quoted_strings_highlight_as_strings() {
        let reg = registry();
        for (id, line, expected) in [
            ("python", "name = 'hello world'", "'hello world'"),
            ("javascript", "let s = 'a\\'b';", "'a\\'b'"),
            ("sql", "select 'it''s' from t", "'it''s'"),
        ] {
            let language = reg.find(id).expect(id);
            let mut state = LexerState::new();
            let spans = lex_line(language, line, &mut state);
            assert_covers(line, &spans);
            let tokens = spans_text(line, &spans);
            assert!(
                tokens
                    .iter()
                    .any(|(text, kind)| *text == expected && *kind == TokenKind::String),
                "{id}: {tokens:?}"
            );
        }
    }

    #[test]
    fn python_triple_quoted_strings_span_lines() {
        let reg = registry();
        let python = reg.find("python").expect("python");
        let mut state = LexerState::new();
        let first = lex_line(python, "text = \"\"\"hello", &mut state);
        assert_eq!(first.last().map(|s| s.kind), Some(TokenKind::String));
        assert!(!state.is_initial());
        let second = lex_line(python, "world\"\"\" + str(1)", &mut state);
        assert_covers("world\"\"\" + str(1)", &second);
        assert_eq!(second[0].kind, TokenKind::String);
        assert_eq!(
            &"world\"\"\" + str(1)"[second[0].start..second[0].end],
            "world\"\"\""
        );
        assert!(state.is_initial());
    }

    #[test]
    fn python_triple_quote_closed_on_same_line() {
        let reg = registry();
        let python = reg.find("python").expect("python");
        let mut state = LexerState::new();
        let line = "x = '''doc''' # comment";
        let spans = lex_line(python, line, &mut state);
        assert_covers(line, &spans);
        assert!(state.is_initial());
        let tokens = spans_text(line, &spans);
        assert!(tokens.contains(&("'''doc'''", TokenKind::String)));
        assert!(tokens.contains(&("# comment", TokenKind::Comment)));
    }

    #[test]
    fn sql_keywords_are_case_insensitive() {
        let reg = registry();
        let sql = reg.find("sql").expect("sql");
        let mut state = LexerState::new();
        let line = "select Count(*) from users where id = 1 -- filter";
        let spans = lex_line(sql, line, &mut state);
        assert_covers(line, &spans);
        let tokens = spans_text(line, &spans);
        assert!(tokens.contains(&("select", TokenKind::Keyword)));
        assert!(tokens.contains(&("from", TokenKind::Keyword)));
        assert!(tokens.contains(&("-- filter", TokenKind::Comment)));
    }

    #[test]
    fn json_constants_strings_and_numbers() {
        let reg = registry();
        let json = reg.find("json").expect("json");
        let mut state = LexerState::new();
        let line = r#"{"ok": true, "n": -12.5e+3, "s": "text"}"#;
        let spans = lex_line(json, line, &mut state);
        assert_covers(line, &spans);
        let tokens = spans_text(line, &spans);
        assert!(tokens.contains(&("true", TokenKind::Constant)));
        assert!(tokens.contains(&("-12.5e+3", TokenKind::Number)));
        assert!(tokens.contains(&(r#""text""#, TokenKind::String)));
    }

    #[test]
    fn markdown_headings_fences_and_inline_code() {
        let reg = registry();
        let md = reg.find("markdown").expect("markdown");
        let mut state = LexerState::new();
        let heading = "# Ferrite";
        let spans = lex_line(md, heading, &mut state);
        assert_eq!(
            spans,
            vec![TokenSpan {
                start: 0,
                end: heading.len(),
                kind: TokenKind::Heading
            }]
        );
        let fence = lex_line(md, "```rust", &mut state);
        assert_eq!(fence[0].kind, TokenKind::String);
        let code = lex_line(md, "let x = 1;", &mut state);
        assert_eq!(code[0].kind, TokenKind::String);
        let _ = lex_line(md, "```", &mut state);
        assert!(state.is_initial());
        let inline = "see `code` and [docs](https://example.com)";
        let spans = lex_line(md, inline, &mut state);
        assert_covers(inline, &spans);
        let tokens = spans_text(inline, &spans);
        assert!(tokens.contains(&("`code`", TokenKind::String)));
        assert!(tokens.contains(&("](https://example.com)", TokenKind::Link)));
    }

    #[test]
    fn html_tags_attributes_strings_and_comments() {
        let reg = registry();
        let html = reg.find("html").expect("html");
        let mut state = LexerState::new();
        let line = r#"<div class="hero" data-x='1'>text &amp; more</div>"#;
        let spans = lex_line(html, line, &mut state);
        assert_covers(line, &spans);
        let tokens = spans_text(line, &spans);
        assert!(tokens.contains(&("div", TokenKind::Keyword)));
        assert!(tokens.contains(&("class", TokenKind::Attribute)));
        assert!(tokens.contains(&(r#""hero""#, TokenKind::String)));
        assert!(tokens.contains(&("&amp;", TokenKind::Constant)));
        assert!(tokens.contains(&("text ", TokenKind::Plain)));

        let comment_line = "<!-- open";
        let spans = lex_line(html, comment_line, &mut state);
        assert_eq!(spans.last().map(|s| s.kind), Some(TokenKind::Comment));
        let span_line = "still comment --><p>ok</p>";
        let spans = lex_line(html, span_line, &mut state);
        assert_covers(span_line, &spans);
        assert_eq!(spans[0].kind, TokenKind::Comment);
        assert!(state.is_initial());
    }

    #[test]
    fn empty_lines_produce_no_spans_and_keep_state() {
        let reg = registry();
        let rust = reg.find("rust").expect("rust");
        let mut state = LexerState::new();
        let _ = lex_line(rust, "/* open", &mut state);
        assert!(lex_line(rust, "", &mut state).is_empty());
        assert!(!state.is_initial());
        let closed = lex_line(rust, "*/", &mut state);
        assert_eq!(closed[0].kind, TokenKind::Comment);
        assert!(state.is_initial());
    }

    #[test]
    fn unterminated_strings_do_not_panic() {
        let reg = registry();
        let js = reg.find("javascript").expect("javascript");
        let mut state = LexerState::new();
        for line in [
            "let s = \"abc",
            "let c = 'a",
            "x = `template",
            "emoji 😀 + 1",
        ] {
            let spans = lex_line(js, line, &mut state);
            assert_covers(line, &spans);
        }
    }
}
