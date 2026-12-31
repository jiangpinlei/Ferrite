//! Projection of document lines into display text.
//!
//! The editor renders monospace text itself instead of using a text widget, so
//! it needs a deterministic mapping between document byte offsets and display
//! coordinates. Tabs are expanded to one-space-per-column text and very long
//! lines are truncated for layout so the per-frame cost stays bounded.

use ferrite_syntax::TokenSpan;

/// Maximum number of original bytes projected for one display line.
pub(crate) const MAX_DISPLAY_BYTES: usize = 32 * 1024;

/// A document line projected for rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DisplayLine {
    /// Original line text without its terminator.
    pub(crate) text: String,
    /// Text as drawn: tabs expanded, possibly truncated and suffixed with `…`.
    pub(crate) display: String,
    /// Token spans in `display` byte offsets.
    pub(crate) spans: Vec<TokenSpan>,
    /// Original byte offset at which the projection stopped (text length when
    /// the line was not truncated).
    pub(crate) truncated_at: usize,
    /// `true` when the display text differs in byte layout from the source
    /// (tabs expanded or whitespace markers substituted).
    pub(crate) expanded: bool,
    /// `true` when spaces are drawn as middle dots.
    pub(crate) whitespace: bool,
    /// Rich-text projection for Markdown lines; `None` for plain lines.
    pub(crate) rich: Option<crate::markdown::RichLine>,
}

impl DisplayLine {
    /// Returns `true` when the line was cut at [`MAX_DISPLAY_BYTES`].
    #[cfg(test)]
    pub(crate) fn is_truncated(&self) -> bool {
        self.truncated_at < self.text.len()
    }
}

/// Approximate terminal cell width of one character: East Asian wide and
/// fullwidth forms occupy two columns, everything else occupies one.
fn char_cell_width(ch: char) -> usize {
    let cp = ch as u32;
    if matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x3FFFD
    ) {
        2
    } else {
        1
    }
}

/// Returns the largest character boundary not exceeding `limit`.
pub(crate) fn truncate_point(text: &str, limit: usize) -> usize {
    if text.len() <= limit {
        return text.len();
    }
    let mut cut = limit;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    cut
}

/// Projects `text` and its lexer `spans` into a [`DisplayLine`].
///
/// When `show_whitespace` is `true`, spaces become middle dots and the first
/// cell of an expanded tab becomes a right arrow.
pub(crate) fn build_display_line(
    text: &str,
    spans: &[TokenSpan],
    tab_width: usize,
    show_whitespace: bool,
) -> DisplayLine {
    let tab_width = tab_width.max(1);
    let truncated_at = truncate_point(text, MAX_DISPLAY_BYTES);
    let source = text.get(..truncated_at).unwrap_or("");
    let truncated = truncated_at < text.len();
    let expanded = source.contains('\t') || show_whitespace;

    if !expanded {
        let mut display = String::with_capacity(source.len() + 3);
        display.push_str(source);
        let mut out_spans = Vec::with_capacity(spans.len());
        for span in spans {
            let start = span.start.min(source.len());
            let end = span.end.min(source.len());
            if start < end {
                out_spans.push(TokenSpan {
                    start,
                    end,
                    kind: span.kind,
                });
            }
        }
        if truncated {
            display.push('…');
        }
        return DisplayLine {
            text: text.to_owned(),
            display,
            spans: out_spans,
            truncated_at,
            expanded: false,
            whitespace: false,
            rich: None,
        };
    }

    let mut display = String::with_capacity(source.len() + 16);
    // (original byte offset, display byte offset) at every character boundary.
    let mut boundary: Vec<(usize, usize)> = Vec::with_capacity(source.len() + 1);
    let mut col = 0usize;
    for (idx, ch) in source.char_indices() {
        boundary.push((idx, display.len()));
        if ch == '\t' {
            let width = tab_width - (col % tab_width);
            if show_whitespace {
                display.push('→');
                for _ in 1..width {
                    display.push(' ');
                }
            } else {
                for _ in 0..width {
                    display.push(' ');
                }
            }
            col += width;
        } else if ch == ' ' && show_whitespace {
            display.push('·');
            col += 1;
        } else {
            display.push(ch);
            col += char_cell_width(ch);
        }
    }
    boundary.push((truncated_at, display.len()));
    let display_end = display.len();

    let mut out_spans = Vec::with_capacity(spans.len());
    for span in spans {
        let start = map_boundary(&boundary, span.start.min(truncated_at), display_end);
        let end = map_boundary(&boundary, span.end.min(truncated_at), display_end);
        if start < end {
            out_spans.push(TokenSpan {
                start,
                end,
                kind: span.kind,
            });
        }
    }
    if truncated {
        display.push('…');
    }
    DisplayLine {
        text: text.to_owned(),
        display,
        spans: out_spans,
        truncated_at,
        expanded: true,
        whitespace: show_whitespace,
        rich: None,
    }
}

fn map_boundary(boundary: &[(usize, usize)], orig: usize, fallback: usize) -> usize {
    let index = boundary.partition_point(|(offset, _)| *offset < orig);
    match boundary.get(index) {
        Some((offset, disp)) if *offset == orig => *disp,
        Some((_, disp)) => *disp,
        None => fallback,
    }
}

/// Maps an original line byte offset to a byte offset in `line.display`.
pub(crate) fn orig_to_display(line: &DisplayLine, orig_byte: usize, tab_width: usize) -> usize {
    if let Some(rich) = &line.rich {
        return rich.orig_to_display(orig_byte);
    }
    if orig_byte >= line.truncated_at {
        return line.display.len();
    }
    if !line.expanded {
        return orig_byte;
    }
    let tab_width = tab_width.max(1);
    let mut disp = 0usize;
    let mut col = 0usize;
    for (idx, ch) in line.text.char_indices() {
        if idx >= orig_byte {
            break;
        }
        if ch == '\t' {
            let width = tab_width - (col % tab_width);
            if line.whitespace {
                disp += '→'.len_utf8() + width.saturating_sub(1);
            } else {
                disp += width;
            }
            col += width;
        } else {
            if ch == ' ' && line.whitespace {
                disp += '·'.len_utf8();
            } else {
                disp += ch.len_utf8();
            }
            col += char_cell_width(ch);
        }
    }
    disp.min(line.display.len())
}

/// Maps a byte offset in `line.display` back to the original line byte offset.
///
/// Positions inside expanded tab cells or multi-byte whitespace markers snap
/// to the nearer side of the mapped source character. Offsets past the
/// truncation point clamp to [`DisplayLine::truncated_at`].
pub(crate) fn display_to_orig(line: &DisplayLine, display_byte: usize, tab_width: usize) -> usize {
    if let Some(rich) = &line.rich {
        return rich.display_to_orig(display_byte);
    }
    let display_byte = display_byte.min(line.display.len());
    if !line.expanded {
        return display_byte.min(line.truncated_at).min(line.text.len());
    }
    let tab_width = tab_width.max(1);
    let mut disp = 0usize;
    let mut col = 0usize;
    for (idx, ch) in line.text.char_indices() {
        if idx >= line.truncated_at {
            break;
        }
        let (span, width) = if ch == '\t' {
            let w = tab_width - (col % tab_width);
            let span = if line.whitespace {
                '→'.len_utf8() + w.saturating_sub(1)
            } else {
                w
            };
            (span, w)
        } else if ch == ' ' && line.whitespace {
            ('·'.len_utf8(), 1)
        } else {
            (ch.len_utf8(), char_cell_width(ch))
        };
        if display_byte <= disp {
            return idx;
        }
        if display_byte < disp + span {
            let half = span / 2;
            return if display_byte - disp <= half {
                idx
            } else {
                idx + ch.len_utf8()
            };
        }
        disp += span;
        col += width;
    }
    line.truncated_at.min(line.text.len())
}

/// Computes the horizontal advance of `display[..byte]` using `measure`.
///
/// Retained as a reference implementation and tested against hand-computed
/// coordinates; the view measures caret positions through shaped galleys.
#[cfg(test)]
pub(crate) fn x_at_display_byte(
    display: &str,
    byte: usize,
    space_w: f32,
    measure: &impl Fn(char) -> f32,
) -> f32 {
    let mut end = byte.min(display.len());
    while end > 0 && !display.is_char_boundary(end) {
        end -= 1;
    }
    let prefix = display.get(..end).unwrap_or("");
    if prefix.is_ascii() {
        return prefix.len() as f32 * space_w;
    }
    let mut x = 0.0f32;
    for ch in prefix.chars() {
        x += if ch.is_ascii() { space_w } else { measure(ch) };
    }
    x
}

/// Maps a horizontal pixel offset to the nearest original line byte offset.
///
/// Retained as a reference implementation and tested against hand-computed
/// coordinates; the view maps pointer positions through shaped galleys.
#[cfg(test)]
pub(crate) fn byte_at_x(
    text: &str,
    tab_width: usize,
    max_byte: usize,
    target_x: f32,
    measure: &impl Fn(char) -> f32,
) -> usize {
    let tab_width = tab_width.max(1);
    let max_byte = truncate_point(text, max_byte);
    let source = text.get(..max_byte).unwrap_or("");
    let space_w = measure(' ');
    let mut x = 0.0f32;
    let mut col = 0usize;
    for (idx, ch) in source.char_indices() {
        let width = if ch == '\t' {
            let spaces = tab_width - (col % tab_width);
            spaces as f32 * space_w
        } else {
            measure(ch)
        };
        if target_x < x + width * 0.5 {
            return idx;
        }
        x += width;
        if ch == '\t' {
            col += tab_width - (col % tab_width);
        } else {
            col += 1;
        }
    }
    source.len()
}

/// Maps a character to the class used for double-click selection.
fn classify_char(ch: char) -> u8 {
    if ch.is_alphanumeric() || ch == '_' {
        0
    } else if ch.is_whitespace() {
        1
    } else {
        2
    }
}

/// Returns the byte range of the word (or whitespace run / punctuation run)
/// around `offset` within one line, used for double-click selection.
pub(crate) fn word_range_at(text: &str, offset: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let mut offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    // The character at the caret decides the class; at end of line the last
    // character is used instead.
    let (anchor, class) = match text.get(offset..).and_then(|tail| tail.chars().next()) {
        Some(ch) => (offset, classify_char(ch)),
        None => match text.char_indices().next_back() {
            Some((idx, ch)) => (idx, classify_char(ch)),
            None => return (offset, offset),
        },
    };
    let mut start = anchor;
    for (idx, ch) in text.get(..anchor).unwrap_or("").char_indices().rev() {
        if classify_char(ch) == class {
            start = idx;
        } else {
            break;
        }
    }
    let mut end = anchor;
    for (idx, ch) in text.get(anchor..).unwrap_or("").char_indices() {
        if classify_char(ch) == class {
            end = anchor + idx + ch.len_utf8();
        } else {
            break;
        }
    }
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrite_syntax::TokenKind;

    fn span(start: usize, end: usize, kind: TokenKind) -> TokenSpan {
        TokenSpan { start, end, kind }
    }

    fn ascii_measure(ch: char) -> f32 {
        if ch.is_ascii() {
            10.0
        } else {
            20.0
        }
    }

    #[test]
    fn plain_line_is_copied_verbatim() {
        let line = build_display_line("let x = 1;", &[span(0, 3, TokenKind::Keyword)], 4, false);
        assert_eq!(line.display, "let x = 1;");
        assert_eq!(line.spans, vec![span(0, 3, TokenKind::Keyword)]);
        assert_eq!(line.truncated_at, 10);
        assert!(!line.expanded);
        assert!(!line.is_truncated());
    }

    #[test]
    fn tabs_are_expanded_to_the_next_stop_and_spans_remapped() {
        let text = "\tif\tx";
        // '\t' at col 0 -> 4 spaces; "if" at col 4..6; '\t' at col 6 -> 2 spaces.
        let line = build_display_line(text, &[span(1, 3, TokenKind::Keyword)], 4, false);
        assert_eq!(line.display, "    if  x");
        assert!(line.expanded);
        assert_eq!(line.spans, vec![span(4, 6, TokenKind::Keyword)]);
        assert_eq!(orig_to_display(&line, 0, 4), 0);
        assert_eq!(orig_to_display(&line, 1, 4), 4);
        assert_eq!(orig_to_display(&line, 3, 4), 6);
        assert_eq!(orig_to_display(&line, 4, 4), 8);
        assert_eq!(orig_to_display(&line, text.len(), 4), line.display.len());
    }

    #[test]
    fn tabs_after_wide_chars_align_to_visual_columns() {
        // "你" occupies two terminal cells, so the next tab stop is column 4
        // and needs two spaces rather than three.
        let line = build_display_line("你\tx", &[], 4, false);
        assert_eq!(line.display, "你  x");
        assert_eq!(orig_to_display(&line, 3, 4), 3);
        assert_eq!(display_to_orig(&line, 5, 4), 4);
    }

    #[test]
    fn multibyte_text_keeps_byte_offsets_in_sync() {
        let text = "你好 = ok";
        let line = build_display_line(text, &[span(9, 11, TokenKind::Number)], 4, false);
        assert_eq!(line.display, text);
        assert_eq!(line.spans, vec![span(9, 11, TokenKind::Number)]);
        // Bytes 0..6 are the two wide chars (measure -> 20px each), byte 6 is
        // the following ASCII space. Multi-byte offsets stay byte indices.
        let x = x_at_display_byte(&line.display, 6, 10.0, &ascii_measure);
        assert_eq!(x, 20.0 + 20.0);
        let x_after_space = x_at_display_byte(&line.display, 7, 10.0, &ascii_measure);
        assert_eq!(x_after_space, 20.0 + 20.0 + 10.0);
        let x_ascii = x_at_display_byte("abc", 2, 10.0, &ascii_measure);
        assert_eq!(x_ascii, 20.0);
    }

    #[test]
    fn long_lines_are_truncated_at_a_char_boundary() {
        let text = "a".repeat(MAX_DISPLAY_BYTES + 100);
        let line = build_display_line(&text, &[span(0, text.len(), TokenKind::String)], 4, false);
        assert!(line.is_truncated());
        assert_eq!(line.truncated_at, MAX_DISPLAY_BYTES);
        assert_eq!(line.display.len(), MAX_DISPLAY_BYTES + '…'.len_utf8());
        assert_eq!(
            line.spans,
            vec![span(0, MAX_DISPLAY_BYTES, TokenKind::String)]
        );
        // Caret beyond the truncation point clamps to the end of the display.
        assert_eq!(orig_to_display(&line, text.len(), 4), line.display.len());
    }

    #[test]
    fn truncation_does_not_split_multibyte_chars() {
        let text = "你".repeat(MAX_DISPLAY_BYTES);
        let line = build_display_line(&text, &[], 4, false);
        assert!(line.is_truncated());
        assert!(text.is_char_boundary(line.truncated_at));
        assert!(line.display.ends_with('…'));
    }

    #[test]
    fn show_whitespace_marks_spaces_and_tabs_while_keeping_mapping() {
        let text = "ab\tc";
        let line = build_display_line(text, &[span(3, 4, TokenKind::Keyword)], 4, true);
        assert_eq!(line.display, "ab→ c");
        assert!(line.expanded);
        assert!(line.whitespace);
        assert_eq!(line.spans, vec![span(6, 7, TokenKind::Keyword)]);
        assert_eq!(orig_to_display(&line, 0, 4), 0);
        assert_eq!(orig_to_display(&line, 2, 4), 2);
        assert_eq!(orig_to_display(&line, 3, 4), 6);
        assert_eq!(orig_to_display(&line, 4, 4), 7);

        let spaced = build_display_line("a b", &[], 4, true);
        assert_eq!(spaced.display, "a·b");
        assert_eq!(orig_to_display(&spaced, 2, 4), 3);
    }

    #[test]
    fn display_to_orig_inverts_expansion_and_truncation() {
        let line = build_display_line("ab\tc", &[], 4, false);
        assert_eq!(line.display, "ab  c");
        assert_eq!(display_to_orig(&line, 0, 4), 0);
        assert_eq!(display_to_orig(&line, 2, 4), 2);
        // Clicking in the left half of the tab keeps the caret before it.
        assert_eq!(display_to_orig(&line, 3, 4), 2);
        assert_eq!(display_to_orig(&line, 4, 4), 3);
        assert_eq!(display_to_orig(&line, 5, 4), 4);

        let marked = build_display_line("a b\tc", &[], 4, true);
        // The tab sits at column 3, so it expands to a single marked cell.
        assert_eq!(marked.display, "a·b→c");
        assert_eq!(display_to_orig(&marked, 0, 4), 0);
        assert_eq!(display_to_orig(&marked, 2, 4), 1);
        assert_eq!(display_to_orig(&marked, 3, 4), 2);
        assert_eq!(display_to_orig(&marked, 4, 4), 3);
        assert_eq!(display_to_orig(&marked, 5, 4), 3);
        assert_eq!(display_to_orig(&marked, 7, 4), 4);
        assert_eq!(display_to_orig(&marked, 8, 4), 5);
        assert_eq!(display_to_orig(&marked, 99, 4), 5);

        let plain = build_display_line("hello", &[], 4, false);
        assert_eq!(display_to_orig(&plain, 3, 4), 3);
        assert_eq!(display_to_orig(&plain, 999, 4), 5);

        let text = "a".repeat(MAX_DISPLAY_BYTES + 10);
        let long = build_display_line(&text, &[], 4, false);
        assert_eq!(
            display_to_orig(&long, long.display.len(), 4),
            long.truncated_at
        );
    }

    #[test]
    fn byte_at_x_snaps_to_nearest_boundary() {
        let text = "abcdef";
        assert_eq!(byte_at_x(text, 4, text.len(), 0.0, &ascii_measure), 0);
        assert_eq!(byte_at_x(text, 4, text.len(), 4.0, &ascii_measure), 0);
        assert_eq!(byte_at_x(text, 4, text.len(), 6.0, &ascii_measure), 1);
        assert_eq!(byte_at_x(text, 4, text.len(), 100.0, &ascii_measure), 6);
    }

    #[test]
    fn byte_at_x_handles_tabs_and_wide_chars() {
        let text = "\tx你";
        let max = text.len();
        // Tab occupies 4 * 10px; midpoint at 20.
        assert_eq!(byte_at_x(text, 4, max, 15.0, &ascii_measure), 0);
        assert_eq!(byte_at_x(text, 4, max, 25.0, &ascii_measure), 1);
        // Cursor boundaries sit at x = 0, 40, 50 and 70. A click snaps to the
        // nearest boundary: 44 -> 1 (closer to 40), 46 -> 2 (closer to 50).
        assert_eq!(byte_at_x(text, 4, max, 44.0, &ascii_measure), 1);
        assert_eq!(byte_at_x(text, 4, max, 46.0, &ascii_measure), 2);
        assert_eq!(byte_at_x(text, 4, max, 54.0, &ascii_measure), 2);
        assert_eq!(byte_at_x(text, 4, max, 90.0, &ascii_measure), max);
    }

    #[test]
    fn byte_at_x_respects_max_byte() {
        let text = "abc…def";
        assert_eq!(byte_at_x(text, 4, 3, 100.0, &ascii_measure), 3);
    }

    #[test]
    fn word_range_selects_identifiers_numbers_and_spaces() {
        let text = "foo_bar baz123!";
        assert_eq!(word_range_at(text, 2), (0, 7));
        assert_eq!(word_range_at(text, 7), (7, 8));
        assert_eq!(word_range_at(text, 9), (8, 14));
        assert_eq!(word_range_at(text, 14), (14, 15));
        assert_eq!(word_range_at(text, text.len()), (14, 15));
        let cjk = "你好 world";
        assert_eq!(word_range_at(cjk, 0), (0, 6));
        assert_eq!(word_range_at(cjk, 1), (0, 6));
        assert_eq!(word_range_at(cjk, 7), (7, 12));
        assert_eq!(word_range_at("", 0), (0, 0));
    }
}
