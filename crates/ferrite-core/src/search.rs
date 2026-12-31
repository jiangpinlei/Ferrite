//! Streaming literal and regular-expression search, plus replace helpers.
//!
//! Unmodified documents are one contiguous slice and are searched directly by
//! the regex engine, which handles arbitrary match boundaries natively.
//!
//! Once edits split a document into pieces:
//!
//! - **Literal queries** use a sliding window with a guaranteed overlap of at
//!   least the maximum possible match length (four times the query length, to
//!   cover Unicode case folding). Memory stays bounded even for gigabyte files.
//! - **Regular expressions** with unbounded match lengths (for example `a.*b`)
//!   cannot be streamed correctly with a fixed window, so the edited document
//!   is materialised into a temporary snapshot and searched directly. This is
//!   correct for every pattern and only affects edited multi-piece documents;
//!   pristine large files stay zero-copy.

use std::ops::Range;

use regex::bytes::{Regex, RegexBuilder};

use crate::document::Document;
use crate::editor::Editor;
use crate::error::{FerriteError, Result};

/// Sliding window size used when a document has more than one piece.
const WINDOW_BYTES: usize = 1024 * 1024;
/// Minimum overlap between consecutive windows for multi-piece documents.
const OVERLAP_BYTES: usize = 64 * 1024;

/// A compiled search query plus streaming parameters.
struct CompiledPattern {
    regex: Regex,
    /// `true` when the query is a regular expression (unbounded match length).
    is_regex: bool,
    /// Number of trailing bytes kept between consecutive streaming windows.
    overlap: usize,
}

/// Options controlling a search.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// Match case when `true`; case-insensitive otherwise.
    pub case_sensitive: bool,
    /// Only match whole words (`\b` boundaries).
    pub whole_word: bool,
    /// Interpret the query as a regular expression.
    pub regex: bool,
    /// Extended mode: expand `\n`, `\r`, `\t`, `\0`, `\\`, `\xHH` and
    /// `\u{...}` escapes in the query and the replacement, treating the rest
    /// of the query literally. Ignored when [`SearchOptions::regex`] is set.
    pub extended: bool,
    /// Let `.` match line breaks in regular-expression mode (Notepad++
    /// "matches newline"). Ignored outside regex mode.
    pub match_newline: bool,
}

/// A half-open byte range of one search match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    /// Inclusive start byte offset.
    pub start: usize,
    /// Exclusive end byte offset.
    pub end: usize,
}

impl SearchMatch {
    /// Returns the match as a byte range.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }

    /// Returns the length of the match in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Returns `true` for a zero-length match.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// Summary of a replace-all operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReplaceReport {
    /// Number of replacements that were applied.
    pub replaced: usize,
}

/// Expands Notepad++-style escapes (`\n`, `\r`, `\t`, `\0`, `\\`, `\xHH`,
/// `\uHHHH`, `\u{...}`). Unknown escapes are kept verbatim so patterns such as
/// `\d` in a replacement stay readable.
fn expand_escapes(input: &str) -> Result<String> {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            None => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('x') => {
                let high = chars.next().and_then(|c| c.to_digit(16));
                let low = chars.next().and_then(|c| c.to_digit(16));
                match (high, low) {
                    (Some(high), Some(low)) => {
                        let value = high * 16 + low;
                        let decoded = char::from_u32(value).ok_or_else(|| {
                            FerriteError::InvalidPattern(format!("无效的 \\x{value:02X} 转义"))
                        })?;
                        out.push(decoded);
                    }
                    _ => {
                        return Err(FerriteError::InvalidPattern(
                            "无效的 \\x 转义：需要两位十六进制数字".to_owned(),
                        ));
                    }
                }
            }
            Some('u') => {
                let value = if chars.peek() == Some(&'{') {
                    chars.next();
                    let mut digits = String::new();
                    let mut closed = false;
                    for next in chars.by_ref() {
                        if next == '}' {
                            closed = true;
                            break;
                        }
                        digits.push(next);
                    }
                    if !closed || digits.is_empty() || digits.len() > 6 {
                        return Err(FerriteError::InvalidPattern(
                            "无效的 \\u{...} 转义：需要 1–6 位十六进制数字".to_owned(),
                        ));
                    }
                    u32::from_str_radix(&digits, 16).map_err(|_| {
                        FerriteError::InvalidPattern(format!("无效的 \\u{{{digits}}} 转义"))
                    })?
                } else {
                    let mut digits = String::new();
                    for _ in 0..4 {
                        match chars.next() {
                            Some(next) if next.is_ascii_hexdigit() => digits.push(next),
                            _ => {
                                return Err(FerriteError::InvalidPattern(
                                    "无效的 \\u 转义：需要四位十六进制数字".to_owned(),
                                ));
                            }
                        }
                    }
                    u32::from_str_radix(&digits, 16).map_err(|_| {
                        FerriteError::InvalidPattern(format!("无效的 \\u{digits} 转义"))
                    })?
                };
                let decoded = char::from_u32(value).ok_or_else(|| {
                    FerriteError::InvalidPattern(format!("无效的 Unicode 码点：U+{value:04X}"))
                })?;
                out.push(decoded);
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    Ok(out)
}

/// Expands escapes in a replacement string when the active mode interprets
/// them (extended or regex mode). Normal mode replacements stay literal.
fn replacement_template(replacement: &str, options: &SearchOptions) -> Result<String> {
    if options.regex || options.extended {
        expand_escapes(replacement)
    } else {
        Ok(replacement.to_owned())
    }
}

/// Compiles a query, or returns `Ok(None)` for an empty query.
fn compile_pattern(query: &str, options: &SearchOptions) -> Result<Option<CompiledPattern>> {
    if query.is_empty() {
        return Ok(None);
    }
    let escaped;
    let expanded;
    let literal_len;
    let body: &str = if options.regex {
        literal_len = query.len();
        query
    } else if options.extended {
        expanded = expand_escapes(query)?;
        literal_len = expanded.len();
        escaped = regex::escape(&expanded);
        &escaped
    } else {
        literal_len = query.len();
        escaped = regex::escape(query);
        &escaped
    };
    let mut pattern = String::with_capacity(body.len() + 16);
    if !options.case_sensitive {
        pattern.push_str("(?i)");
    }
    if options.whole_word {
        pattern.push_str(r"\b(?:");
        pattern.push_str(body);
        pattern.push_str(r")\b");
    } else {
        pattern.push_str(body);
    }
    let regex = RegexBuilder::new(&pattern)
        .unicode(true)
        .multi_line(options.regex)
        .dot_matches_new_line(options.regex && options.match_newline)
        .size_limit(64 * 1024 * 1024)
        .build()
        .map_err(|err| FerriteError::InvalidPattern(err.to_string()))?;
    let overlap = if options.regex {
        0
    } else {
        OVERLAP_BYTES.max(literal_len.saturating_mul(4).saturating_add(64))
    };
    Ok(Some(CompiledPattern {
        regex,
        is_regex: options.regex,
        overlap,
    }))
}

/// Clamps `range` to the current document length.
fn clamp_range(doc: &Document, range: Range<usize>) -> Range<usize> {
    let len = doc.len();
    let start = range.start.min(len);
    let end = range.end.min(len).max(start);
    start..end
}

fn append_range(doc: &Document, range: Range<usize>, out: &mut Vec<u8>) -> Result<()> {
    doc.buffer.for_each_chunk(range, |chunk| {
        out.extend_from_slice(chunk);
    })
}

/// Scans a contiguous haystack and reports every non-empty match.
fn find_in_slice(
    haystack: &[u8],
    regex: &Regex,
    base: usize,
    f: &mut impl FnMut(SearchMatch) -> bool,
) -> bool {
    for m in regex.find_iter(haystack) {
        if m.start() == m.end() {
            continue;
        }
        if !f(SearchMatch {
            start: base.saturating_add(m.start()),
            end: base.saturating_add(m.end()),
        }) {
            return false;
        }
    }
    true
}

/// Visits every non-empty match in order until `f` returns `false`.
fn for_each_match(
    doc: &Document,
    pattern: &CompiledPattern,
    mut f: impl FnMut(SearchMatch) -> bool,
) -> Result<()> {
    // Zero-copy fast path: pristine files and single-piece documents.
    if let Some(haystack) = doc.contiguous_bytes() {
        find_in_slice(haystack, &pattern.regex, 0, &mut f);
        return Ok(());
    }

    let total = doc.len();
    if total == 0 {
        return Ok(());
    }

    // Edited document with a regex query: materialise a snapshot so every
    // pattern (including unbounded ones such as `a.*b`) matches correctly.
    if pattern.is_regex {
        let mut snapshot = Vec::with_capacity(total);
        append_range(doc, 0..total, &mut snapshot)?;
        find_in_slice(&snapshot, &pattern.regex, 0, &mut f);
        return Ok(());
    }

    // Literal query: bounded sliding window. The overlap is at least the
    // maximum possible match length, so every match starting inside the safe
    // region is fully contained in the current buffer.
    let overlap = pattern.overlap.max(1);
    let window = WINDOW_BYTES.max(overlap.saturating_mul(2).saturating_add(64));
    let mut base = 0usize;
    let mut buf: Vec<u8> = Vec::with_capacity(window.saturating_add(overlap));
    let initial_end = total.min(window);
    append_range(doc, 0..initial_end, &mut buf)?;

    loop {
        let buf_end = base.saturating_add(buf.len());
        let is_last = buf_end >= total;
        let safe_len = if is_last {
            buf.len()
        } else {
            buf.len().saturating_sub(overlap)
        };

        if safe_len > 0 || is_last {
            for m in pattern.regex.find_iter(&buf) {
                if m.start() == m.end() {
                    continue;
                }
                if !is_last && m.start() >= safe_len {
                    break;
                }
                if !f(SearchMatch {
                    start: base.saturating_add(m.start()),
                    end: base.saturating_add(m.end()),
                }) {
                    return Ok(());
                }
            }
        }

        if is_last {
            return Ok(());
        }

        if safe_len == 0 {
            // Window smaller than the overlap: read more without sliding.
            let extra_end = total.min(buf_end.saturating_add(window));
            if extra_end <= buf_end {
                return Ok(());
            }
            append_range(doc, buf_end..extra_end, &mut buf)?;
            continue;
        }

        let new_base = base.saturating_add(safe_len);
        buf.drain(..safe_len);
        let target_end = total.min(new_base.saturating_add(window));
        if buf_end < target_end {
            append_range(doc, buf_end..target_end, &mut buf)?;
        }
        base = new_base;
    }
}

/// Finds the next match at or after `from` within `range`.
///
/// When `wrap` is `true` and no match exists at or after `from`, the first
/// match inside `range` is returned. Zero-length matches are ignored.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] if the query is malformed (an
/// invalid regex or an invalid escape in extended mode).
pub fn find_next_in(
    doc: &Document,
    query: &str,
    options: &SearchOptions,
    from: usize,
    wrap: bool,
    range: Range<usize>,
) -> Result<Option<SearchMatch>> {
    let Some(pattern) = compile_pattern(query, options)? else {
        return Ok(None);
    };
    let range = clamp_range(doc, range);
    let mut first: Option<SearchMatch> = None;
    let mut after: Option<SearchMatch> = None;
    for_each_match(doc, &pattern, |m| {
        if m.end <= range.start {
            return true;
        }
        if m.start >= range.end {
            return false;
        }
        if m.start < range.start || m.end > range.end {
            return true;
        }
        if first.is_none() {
            first = Some(m);
        }
        if m.start >= from {
            after = Some(m);
            return false;
        }
        true
    })?;
    Ok(after.or(if wrap { first } else { None }))
}

/// Finds the next match at or after `from` in the whole document.
///
/// When `wrap` is `true` and no match exists at or after `from`, the first
/// match in the document is returned. Zero-length matches are ignored.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] if the query is malformed.
///
/// # Examples
///
/// ```
/// use ferrite_core::{find_next, Document, SearchOptions};
///
/// let doc = Document::from_text("Ferrite ferrite FERRITE");
/// let m = find_next(&doc, "ferrite", &SearchOptions::default(), 0, true)?
///     .expect("a match");
/// assert_eq!(m.range(), 0..7);
/// # Ok::<(), ferrite_core::FerriteError>(())
/// ```
pub fn find_next(
    doc: &Document,
    query: &str,
    options: &SearchOptions,
    from: usize,
    wrap: bool,
) -> Result<Option<SearchMatch>> {
    find_next_in(doc, query, options, from, wrap, 0..doc.len())
}

/// Finds the last match starting before `before` within `range`.
///
/// When `wrap` is `true` and no match starts before `before`, the last match
/// inside `range` is returned.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] if the query is malformed.
pub fn find_previous_in(
    doc: &Document,
    query: &str,
    options: &SearchOptions,
    before: usize,
    wrap: bool,
    range: Range<usize>,
) -> Result<Option<SearchMatch>> {
    let Some(pattern) = compile_pattern(query, options)? else {
        return Ok(None);
    };
    let range = clamp_range(doc, range);
    let mut previous: Option<SearchMatch> = None;
    let mut last_overall: Option<SearchMatch> = None;
    for_each_match(doc, &pattern, |m| {
        if m.end <= range.start {
            return true;
        }
        if m.start >= range.end {
            return false;
        }
        if m.start < range.start || m.end > range.end {
            return true;
        }
        last_overall = Some(m);
        if m.start < before {
            previous = Some(m);
            true
        } else {
            wrap
        }
    })?;
    Ok(previous.or(if wrap { last_overall } else { None }))
}

/// Finds the last match starting before `before` in the whole document.
///
/// When `wrap` is `true` and no match starts before `before`, the last match
/// in the document is returned.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] if the query is malformed.
pub fn find_previous(
    doc: &Document,
    query: &str,
    options: &SearchOptions,
    before: usize,
    wrap: bool,
) -> Result<Option<SearchMatch>> {
    find_previous_in(doc, query, options, before, wrap, 0..doc.len())
}

/// Collects every non-empty match inside `range` in document order.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] if the query is malformed.
pub fn find_all_in(
    doc: &Document,
    query: &str,
    options: &SearchOptions,
    range: Range<usize>,
) -> Result<Vec<SearchMatch>> {
    let Some(pattern) = compile_pattern(query, options)? else {
        return Ok(Vec::new());
    };
    let range = clamp_range(doc, range);
    let mut matches = Vec::new();
    for_each_match(doc, &pattern, |m| {
        if m.end <= range.start {
            return true;
        }
        if m.start >= range.end {
            return false;
        }
        if m.start >= range.start && m.end <= range.end {
            matches.push(m);
        }
        true
    })?;
    Ok(matches)
}

/// Collects every non-empty match in document order.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] if the query is malformed.
pub fn find_all(doc: &Document, query: &str, options: &SearchOptions) -> Result<Vec<SearchMatch>> {
    find_all_in(doc, query, options, 0..doc.len())
}

/// Counts the non-empty matches inside `range` without collecting them.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] if the query is malformed.
pub fn count_matches_in(
    doc: &Document,
    query: &str,
    options: &SearchOptions,
    range: Range<usize>,
) -> Result<usize> {
    let Some(pattern) = compile_pattern(query, options)? else {
        return Ok(0);
    };
    let range = clamp_range(doc, range);
    let mut count = 0usize;
    for_each_match(doc, &pattern, |m| {
        if m.end <= range.start {
            return true;
        }
        if m.start >= range.end {
            return false;
        }
        if m.start >= range.start && m.end <= range.end {
            count = count.saturating_add(1);
        }
        true
    })?;
    Ok(count)
}

/// Expands a pre-processed replacement template for `m`, supporting
/// `$1`/`${name}` captures when the query is a regular expression.
fn replacement_for(
    regex: &Regex,
    doc: &Document,
    m: &SearchMatch,
    template: &str,
    use_regex: bool,
) -> String {
    if !use_regex || !template.contains('$') {
        return template.to_owned();
    }
    let Ok(slice) = doc.slice(m.range()) else {
        return template.to_owned();
    };
    let Some(captures) = regex.captures(slice.as_ref()) else {
        return template.to_owned();
    };
    let mut out = Vec::new();
    captures.expand(template.as_bytes(), &mut out);
    String::from_utf8_lossy(&out).into_owned()
}

/// Replaces the next match within `range` and returns the range that was
/// replaced.
///
/// The replacement is a standalone undo step. Regex queries support `$1` and
/// `${name}` capture references; regex and extended modes expand `\n`, `\r`,
/// `\t`, `\0`, `\\`, `\xHH` and `\u{...}` in `replacement`.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] for malformed queries or escapes
/// and propagates buffer errors from editing.
pub fn replace_next_in(
    editor: &mut Editor,
    query: &str,
    replacement: &str,
    options: &SearchOptions,
    from: usize,
    wrap: bool,
    range: Range<usize>,
) -> Result<Option<SearchMatch>> {
    let Some(pattern) = compile_pattern(query, options)? else {
        return Ok(None);
    };
    let template = replacement_template(replacement, options)?;
    let Some(m) = find_next_in(editor.document(), query, options, from, wrap, range)? else {
        return Ok(None);
    };
    let new_text = replacement_for(
        &pattern.regex,
        editor.document(),
        &m,
        &template,
        options.regex,
    );
    editor.replace_range(m.range(), &new_text)?;
    Ok(Some(m))
}

/// Replaces the next match in the whole document and returns the range that
/// was replaced.
///
/// The replacement is a standalone undo step. Regex queries support `$1` and
/// `${name}` capture references in `replacement`.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] for malformed regex queries and
/// propagates buffer errors from editing.
pub fn replace_next(
    editor: &mut Editor,
    query: &str,
    replacement: &str,
    options: &SearchOptions,
    from: usize,
    wrap: bool,
) -> Result<Option<SearchMatch>> {
    let len = editor.document().len();
    replace_next_in(editor, query, replacement, options, from, wrap, 0..len)
}

/// Replaces every match inside `range` as a single undo step.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] for malformed queries or escapes
/// and propagates buffer errors from editing.
pub fn replace_all_in(
    editor: &mut Editor,
    query: &str,
    replacement: &str,
    options: &SearchOptions,
    range: Range<usize>,
) -> Result<ReplaceReport> {
    let Some(pattern) = compile_pattern(query, options)? else {
        return Ok(ReplaceReport::default());
    };
    let template = replacement_template(replacement, options)?;
    let range = clamp_range(editor.document(), range);
    let matches = {
        let mut collected = Vec::new();
        for_each_match(editor.document(), &pattern, |m| {
            if m.end <= range.start {
                return true;
            }
            if m.start >= range.end {
                return false;
            }
            if m.start >= range.start && m.end <= range.end {
                collected.push(m);
            }
            true
        })?;
        collected
    };
    let mut replaced = 0usize;
    editor.begin_edit_group();
    for m in matches.iter().rev() {
        let new_text = replacement_for(
            &pattern.regex,
            editor.document(),
            m,
            &template,
            options.regex,
        );
        if let Err(err) = editor.replace_range(m.range(), &new_text) {
            editor.end_edit_group();
            return Err(err);
        }
        replaced += 1;
    }
    editor.end_edit_group();
    Ok(ReplaceReport { replaced })
}

/// Replaces every match in the document as a single undo step.
///
/// # Errors
///
/// Returns [`FerriteError::InvalidPattern`] for malformed regex queries and
/// propagates buffer errors from editing.
///
/// # Examples
///
/// ```
/// use ferrite_core::{replace_all, Editor, SearchOptions};
///
/// let mut editor = Editor::from_text("one two one");
/// let report = replace_all(&mut editor, "one", "1", &SearchOptions::default())?;
/// assert_eq!(report.replaced, 2);
/// assert_eq!(editor.document().text()?, "1 two 1");
/// editor.undo()?;
/// assert_eq!(editor.document().text()?, "one two one");
/// # Ok::<(), ferrite_core::FerriteError>(())
/// ```
pub fn replace_all(
    editor: &mut Editor,
    query: &str,
    replacement: &str,
    options: &SearchOptions,
) -> Result<ReplaceReport> {
    let len = editor.document().len();
    replace_all_in(editor, query, replacement, options, 0..len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Editor;

    #[test]
    fn default_search_is_case_insensitive() {
        let doc = Document::from_text("Ferrite FERRITE ferrite");
        let found = find_all(&doc, "ferrite", &SearchOptions::default()).expect("search");
        assert_eq!(found.len(), 3);
        assert_eq!(found[0], SearchMatch { start: 0, end: 7 });
    }

    #[test]
    fn case_sensitive_and_whole_word_options() {
        let doc = Document::from_text("cat scatter Cat cat.");
        let sensitive = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        assert_eq!(find_all(&doc, "cat", &sensitive).expect("search").len(), 3);
        let words = SearchOptions {
            case_sensitive: true,
            whole_word: true,
            ..SearchOptions::default()
        };
        let found = find_all(&doc, "cat", &words).expect("search");
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].range(), 16..19);
    }

    #[test]
    fn find_next_wraps_and_respects_from() {
        let doc = Document::from_text("one two one two");
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let first = find_next(&doc, "one", &options, 0, true).expect("search");
        assert_eq!(first.map(|m| m.start), Some(0));
        let second = find_next(&doc, "one", &options, 1, true).expect("search");
        assert_eq!(second.map(|m| m.start), Some(8));
        let wrapped = find_next(&doc, "one", &options, 9, true).expect("search");
        assert_eq!(wrapped.map(|m| m.start), Some(0));
        let no_wrap = find_next(&doc, "one", &options, 9, false).expect("search");
        assert_eq!(no_wrap, None);
        let missing = find_next(&doc, "zzz", &options, 0, true).expect("search");
        assert_eq!(missing, None);
    }

    #[test]
    fn find_previous_finds_last_match_before_offset() {
        let doc = Document::from_text("one two one two one");
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let prev = find_previous(&doc, "one", &options, 14, true).expect("search");
        assert_eq!(prev.map(|m| m.start), Some(8));
        let wrapped = find_previous(&doc, "one", &options, 0, true).expect("search");
        assert_eq!(wrapped.map(|m| m.start), Some(16));
        let none = find_previous(&doc, "one", &options, 0, false).expect("search");
        assert_eq!(none, None);
    }

    #[test]
    fn invalid_regex_is_structured_error() {
        let doc = Document::from_text("abc");
        let options = SearchOptions {
            regex: true,
            ..SearchOptions::default()
        };
        let err = find_all(&doc, "(unclosed", &options).expect_err("must fail");
        assert_eq!(err.code(), "invalid_pattern");
    }

    #[test]
    fn empty_query_matches_nothing() {
        let doc = Document::from_text("abc");
        assert!(find_all(&doc, "", &SearchOptions::default())
            .expect("search")
            .is_empty());
    }

    #[test]
    fn zero_length_matches_are_ignored() {
        let doc = Document::from_text("abc");
        let options = SearchOptions {
            regex: true,
            ..SearchOptions::default()
        };
        assert!(find_all(&doc, "^", &options).expect("search").is_empty());
    }

    #[test]
    fn regex_search_works() {
        let doc = Document::from_text("v1.2.3 and v10.20.30");
        let options = SearchOptions {
            regex: true,
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let found = find_all(&doc, r"v\d+\.\d+", &options).expect("search");
        assert_eq!(found.len(), 2);
        assert_eq!(&doc.slice(found[1].range()).expect("slice")[..], b"v10.20");
    }

    #[test]
    fn streaming_search_finds_matches_across_pieces_and_windows() {
        let mut content = "a".repeat(700_000);
        content.push_str("NEEDLE");
        content.push_str(&"b".repeat(600_000));
        let mut editor = Editor::from_text(&content);
        // Split "NEEDLE" into two adjacent add-buffer pieces and create several windows.
        editor
            .replace_range(700_000..700_004, "NEED")
            .expect("edit");
        editor.replace_range(700_004..700_006, "LE").expect("edit");
        assert!(editor.document().piece_count() >= 4);
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let found = find_next(editor.document(), "NEEDLE", &options, 0, false)
            .expect("search")
            .expect("match");
        assert_eq!(found.range(), 700_000..700_006);
        let all = find_all(editor.document(), "NEEDLE", &options).expect("search");
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn streaming_search_matches_contiguous_results_on_long_documents() {
        let unit = "alpha MARKER beta marker\n";
        let contiguous = unit.repeat(3000);
        let mut editor = Editor::from_text(&contiguous);
        // Create many pieces by inserting at several positions.
        for pos in [10usize, 5_000, 20_000, 40_000] {
            editor.replace_range(pos..pos, "PADDING").expect("edit");
        }
        let options = SearchOptions::default();
        let streamed = find_all(editor.document(), "marker", &options).expect("search");
        let contiguous_doc = Document::from_text(&editor.document().text().expect("text"));
        let direct = find_all(&contiguous_doc, "marker", &options).expect("search");
        assert_eq!(streamed, direct);
        // Case-insensitive search matches both "MARKER" and "marker"; two of
        // the six thousand matches were cut in half by the inserted padding.
        assert_eq!(streamed.len(), 5998);
    }

    #[test]
    fn long_regex_match_extending_into_overlap_is_found() {
        let mut editor = Editor::from_text(&format!("{}END", "x".repeat(1_100_000)));
        // Replace a prefix with identical text: content is unchanged, but the
        // piece table now has an add-buffer piece followed by the mapped piece.
        editor.replace_range(0..3, "xxx").expect("split");
        let options = SearchOptions {
            regex: true,
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let found = find_next(editor.document(), "x+END", &options, 0, false)
            .expect("search")
            .expect("match");
        assert_eq!(found.start, 0);
        assert_eq!(found.end, 1_100_003);
    }

    #[test]
    fn replace_all_literal_and_undo_once() {
        let mut editor = Editor::from_text("red green red blue red");
        let report =
            replace_all(&mut editor, "red", "orange", &SearchOptions::default()).expect("replace");
        assert_eq!(report.replaced, 3);
        assert_eq!(
            editor.document().text().expect("text"),
            "orange green orange blue orange"
        );
        assert_eq!(editor.undo_depth(), 1);
        editor.undo().expect("undo");
        assert_eq!(
            editor.document().text().expect("text"),
            "red green red blue red"
        );
    }

    #[test]
    fn replace_all_supports_regex_capture_expansion() {
        let mut editor = Editor::from_text("2024-01-02 and 2025-12-31");
        let options = SearchOptions {
            regex: true,
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let report = replace_all(
            &mut editor,
            r"(\d{4})-(\d{2})-(\d{2})",
            "$3/$2/$1",
            &options,
        )
        .expect("replace");
        assert_eq!(report.replaced, 2);
        assert_eq!(
            editor.document().text().expect("text"),
            "02/01/2024 and 31/12/2025"
        );
    }

    #[test]
    fn replace_next_replaces_one_occurrence_at_a_time() {
        let mut editor = Editor::from_text("foo foo foo");
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let first = replace_next(&mut editor, "foo", "bar", &options, 0, true)
            .expect("replace")
            .expect("match");
        assert_eq!(first.range(), 0..3);
        assert_eq!(editor.document().text().expect("text"), "bar foo foo");
        let from = editor.caret();
        let second = replace_next(&mut editor, "foo", "bar", &options, from, true)
            .expect("replace")
            .expect("match");
        assert_eq!(second.range(), 4..7);
        assert_eq!(editor.document().text().expect("text"), "bar bar foo");
        let from = editor.caret();
        let third = replace_next(&mut editor, "foo", "bar", &options, from, false)
            .expect("replace")
            .expect("match");
        assert_eq!(third.range(), 8..11);
        assert_eq!(editor.document().text().expect("text"), "bar bar bar");
        let from = editor.caret();
        let after =
            replace_next(&mut editor, "foo", "bar", &options, from, false).expect("replace");
        assert_eq!(after, None);
    }

    #[test]
    fn undo_of_replace_all_reports_earliest_changed_offset() {
        let mut editor = Editor::from_text("aaa\nbbb");
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        // Select the second line so the undo restores a selection far away
        // from the first replacement.
        editor.select_range(4..7).expect("select");
        let report = replace_all(&mut editor, "aaa", "zzzz", &options).expect("replace all");
        assert_eq!(report.replaced, 1);
        assert!(editor.undo().expect("undo"));
        assert_eq!(editor.document().text().expect("text"), "aaa\nbbb");
        assert_eq!(editor.last_edit_offset(), 0);
    }

    #[test]
    fn extended_mode_expands_query_escapes_and_keeps_other_text_literal() {
        let doc = Document::from_text("alpha\tbeta\nA中");
        let options = SearchOptions {
            case_sensitive: true,
            extended: true,
            ..SearchOptions::default()
        };
        let tab = find_next(&doc, r"alpha\tbeta", &options, 0, true)
            .expect("search")
            .expect("match");
        assert_eq!(tab.range(), 0..10);
        let hex = find_next(&doc, r"\x41", &options, 0, true)
            .expect("search")
            .expect("match");
        assert_eq!(&doc.slice(hex.range()).expect("slice")[..], b"A");
        let unicode = find_next(&doc, r"\u{4E2D}", &options, 0, true)
            .expect("search")
            .expect("match");
        assert_eq!(
            &doc.slice(unicode.range()).expect("slice")[..],
            "中".as_bytes()
        );
        // Dot and brackets stay literal in extended mode.
        let literal = Document::from_text("a.b [x]");
        let dot = find_next(&literal, "a.b [x]", &options, 0, true).expect("search");
        assert_eq!(dot.map(|m| m.range()), Some(0..7));
    }

    #[test]
    fn invalid_extended_escape_is_a_structured_error() {
        let doc = Document::from_text("abc");
        let options = SearchOptions {
            extended: true,
            ..SearchOptions::default()
        };
        let err = find_all(&doc, r"\x4", &options).expect_err("must fail");
        assert_eq!(err.code(), "invalid_pattern");
        let err = find_all(&doc, r"\u{110000}", &options).expect_err("must fail");
        assert_eq!(err.code(), "invalid_pattern");
    }

    #[test]
    fn extended_mode_replacement_expands_escapes_and_undoes_once() {
        let mut editor = Editor::from_text("a\nb\nc");
        let options = SearchOptions {
            case_sensitive: true,
            extended: true,
            ..SearchOptions::default()
        };
        let report = replace_all(&mut editor, r"\n", r"\t", &options).expect("replace");
        assert_eq!(report.replaced, 2);
        assert_eq!(editor.document().text().expect("text"), "a\tb\tc");
        assert_eq!(editor.undo_depth(), 1);
        editor.undo().expect("undo");
        assert_eq!(editor.document().text().expect("text"), "a\nb\nc");
    }

    #[test]
    fn extended_mode_replaces_only_carriage_return_in_crlf() {
        let mut editor = Editor::from_text("a\r\nb\r\nc\r\n");
        let options = SearchOptions {
            case_sensitive: true,
            extended: true,
            ..SearchOptions::default()
        };
        let matches = find_all(editor.document(), r"\r", &options).expect("find CR");
        assert_eq!(matches.len(), 3);
        assert_eq!(matches[0].range(), 1..2);
        let report = replace_all(&mut editor, r"\r", "", &options).expect("replace CR");
        assert_eq!(report.replaced, 3);
        assert_eq!(editor.document().text().expect("text"), "a\nb\nc\n");
        // CRLF is two characters: replacing the pair works as a single match.
        let mut pair = Editor::from_text("a\r\nb");
        let report = replace_all(&mut pair, r"\r\n", r"\n", &options).expect("replace CRLF");
        assert_eq!(report.replaced, 1);
        assert_eq!(pair.document().text().expect("text"), "a\nb");
        // Replacing LF alone leaves the preceding CR untouched.
        let mut lf = Editor::from_text("a\r\nb");
        replace_all(&mut lf, r"\n", "|", &options).expect("replace LF");
        assert_eq!(lf.document().text().expect("text"), "a\r|b");
    }

    #[test]
    fn normal_mode_replacement_stays_literal() {
        let mut editor = Editor::from_text("x");
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        replace_all(&mut editor, "x", r"a\nb", &options).expect("replace");
        assert_eq!(editor.document().text().expect("text"), r"a\nb");
    }

    #[test]
    fn regex_anchors_match_each_line_and_match_newline_controls_dot() {
        let doc = Document::from_text("one\ntwo\nthree");
        let anchored = SearchOptions {
            case_sensitive: true,
            regex: true,
            ..SearchOptions::default()
        };
        let starts = find_all(&doc, r"^t\w+", &anchored).expect("search");
        assert_eq!(starts.len(), 2);
        assert_eq!(starts[0].range(), 4..7);
        assert_eq!(starts[1].range(), 8..13);

        let across = find_all(&doc, "one.two", &anchored).expect("search");
        assert!(across.is_empty());
        let dotall = SearchOptions {
            match_newline: true,
            ..anchored
        };
        let across = find_all(&doc, "one.two", &dotall).expect("search");
        assert_eq!(across.len(), 1);
        assert_eq!(across[0].range(), 0..7);
    }

    #[test]
    fn regex_replacement_expands_escapes_before_captures() {
        let mut editor = Editor::from_text("a1 b2");
        let options = SearchOptions {
            case_sensitive: true,
            regex: true,
            ..SearchOptions::default()
        };
        let report =
            replace_all(&mut editor, r"([a-z])(\d)", r"$2\n$1", &options).expect("replace");
        assert_eq!(report.replaced, 2);
        assert_eq!(editor.document().text().expect("text"), "1\na 2\nb");
    }

    #[test]
    fn range_helpers_restrict_find_count_and_replace() {
        let doc = Document::from_text("foo bar foo baz foo");
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let inside = find_all_in(&doc, "foo", &options, 4..15).expect("search");
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].range(), 8..11);
        assert_eq!(
            count_matches_in(&doc, "foo", &options, 0..doc.len()).expect("count"),
            3
        );
        assert_eq!(
            count_matches_in(&doc, "foo", &options, 4..15).expect("count"),
            1
        );
        let next = find_next_in(&doc, "foo", &options, 0, true, 4..15)
            .expect("search")
            .expect("match");
        assert_eq!(next.range(), 8..11);
        let prev = find_previous_in(&doc, "foo", &options, 20, false, 4..15)
            .expect("search")
            .expect("match");
        assert_eq!(prev.range(), 8..11);

        let mut editor = Editor::from_text("foo bar foo baz foo");
        let report = replace_all_in(&mut editor, "foo", "X", &options, 4..15).expect("replace");
        assert_eq!(report.replaced, 1);
        assert_eq!(editor.document().text().expect("text"), "foo bar X baz foo");
        editor.undo().expect("undo");
        assert_eq!(
            editor.document().text().expect("text"),
            "foo bar foo baz foo"
        );
    }

    #[test]
    fn replace_next_in_only_replaces_inside_the_range() {
        let mut editor = Editor::from_text("foo foo foo");
        let options = SearchOptions {
            case_sensitive: true,
            ..SearchOptions::default()
        };
        let replaced = replace_next_in(&mut editor, "foo", "X", &options, 0, true, 4..7)
            .expect("replace")
            .expect("match");
        assert_eq!(replaced.range(), 4..7);
        assert_eq!(editor.document().text().expect("text"), "foo X foo");
        let none =
            replace_next_in(&mut editor, "foo", "X", &options, 0, true, 4..7).expect("replace");
        assert_eq!(none, None);
    }
}
