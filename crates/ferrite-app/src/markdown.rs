//! Rich-text projection for Markdown lines.
//!
//! The editor keeps the document as plain Markdown source; this module only
//! projects one source line into the styled text that the view lays out. On
//! non-caret lines the markup markers (`#`, `**`, backticks, link targets and
//! list dashes) are hidden and rendered as rich text; on the caret line the
//! raw markers stay visible (dimmed) so the source can be edited directly.
//!
//! Because markers can be hidden or replaced (for example `-` becoming `•`),
//! every rich line carries an explicit source-byte to display-byte boundary
//! map, which [`crate::text::orig_to_display`] and
//! [`crate::text::display_to_orig`] consult for caret placement, selection
//! painting and hit testing.

use crate::text::{truncate_point, DisplayLine, MAX_DISPLAY_BYTES};

/// Relative font sizes for headings level 1 to 6.
const HEADING_SCALES: [f32; 6] = [1.6, 1.4, 1.28, 1.16, 1.08, 1.0];

/// Returns the font-size multiplier for heading `level` (1..=6).
pub(crate) fn heading_scale(level: u8) -> f32 {
    match level {
        1..=6 => HEADING_SCALES[usize::from(level - 1)],
        _ => 1.0,
    }
}

/// Visual attributes applied to a rich-text span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct RichStyle {
    /// Markup syntax character shown dimmed on the caret line.
    pub marker: bool,
    /// Bold text.
    pub bold: bool,
    /// Italic text.
    pub italic: bool,
    /// Inline code or code-block content.
    pub code: bool,
    /// Struck-through text.
    pub strike: bool,
    /// Link text.
    pub link: bool,
    /// Blockquote content.
    pub quote: bool,
    /// Accent-colored list marker or bullet.
    pub accent: bool,
    /// Heading level (0 for body text, 1..=6 for `#`..`######`).
    pub heading: u8,
}

impl RichStyle {
    /// Returns whether the style is the default body style.
    fn is_plain(self) -> bool {
        self == Self::default()
    }
}

/// A styled range in `DisplayLine::display` byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RichSpan {
    /// Start byte offset in the display text.
    pub start: usize,
    /// Exclusive end byte offset in the display text.
    pub end: usize,
    /// Style applied to the range.
    pub style: RichStyle,
}

/// Mapping and styling attached to a rich Markdown `DisplayLine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RichLine {
    /// `(source byte, display byte)` for every source character boundary.
    map: Vec<(u32, u32)>,
    /// Styled ranges in display bytes, sorted and non-overlapping.
    pub(crate) spans: Vec<RichSpan>,
    /// Whether the line belongs to a blockquote.
    pub(crate) quote: bool,
    /// Whether the line is part of a fenced code block (delimiter or content).
    pub(crate) code_block: bool,
    /// Whether the line was projected with its markup visible (caret line).
    pub(crate) active: bool,
    /// Source byte length covered by the map.
    src_len: usize,
    /// Display byte length (including a truncation ellipsis, if any).
    display_len: usize,
}

impl RichLine {
    /// Maps a source byte offset to a display byte offset.
    pub(crate) fn orig_to_display(&self, src_byte: usize) -> usize {
        if self.map.is_empty() {
            return 0;
        }
        if src_byte >= self.src_len {
            return self.display_len;
        }
        let idx = self
            .map
            .partition_point(|&(src, _)| usize::try_from(src).unwrap_or(usize::MAX) <= src_byte)
            .saturating_sub(1);
        self.map.get(idx).map_or(0, |&(_, disp)| disp as usize)
    }

    /// Maps a display byte offset back to a source byte offset.
    ///
    /// Offsets that fell inside hidden markup snap to the end of that hidden
    /// run, so clicking right after visible text places the caret after its
    /// closing markers instead of between them.
    pub(crate) fn display_to_orig(&self, display_byte: usize) -> usize {
        if self.map.is_empty() {
            return 0;
        }
        let target = display_byte.min(self.display_len);
        let idx = self
            .map
            .partition_point(|&(_, disp)| usize::try_from(disp).unwrap_or(usize::MAX) <= target)
            .saturating_sub(1);
        self.map.get(idx).map_or(0, |&(src, _)| src as usize)
    }
}

/// Returns whether `text` starts a fenced code block delimiter.
pub(crate) fn is_fence_delimiter(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    /// Visible source characters.
    Text,
    /// Hidden markup characters (collapsed to zero width).
    Hidden,
    /// A list marker replaced by a bullet glyph.
    Bullet,
}

#[derive(Debug, Clone, Copy)]
struct Piece {
    start: usize,
    end: usize,
    style: RichStyle,
    kind: PieceKind,
}

/// Builds a rich-text [`DisplayLine`] for one Markdown source line.
///
/// `code_block` marks lines inside (or delimiting) a fenced code block;
/// `active` is `true` for the caret line, which keeps markup markers visible.
pub(crate) fn build_rich_line(
    text: &str,
    code_block: bool,
    active: bool,
    tab_width: usize,
) -> DisplayLine {
    let truncated_at = truncate_point(text, MAX_DISPLAY_BYTES);
    let src = text.get(..truncated_at).unwrap_or("");
    let truncated = truncated_at < text.len();
    let (pieces, quote) = parse_line(src, code_block, active);

    let mut asm = Assembler::new(src, tab_width.max(1));
    let mut cursor = 0usize;
    for piece in pieces {
        let start = piece.start.min(src.len());
        let end = piece.end.min(src.len()).max(start);
        if start < cursor {
            continue;
        }
        if start > cursor {
            asm.emit(cursor, start, RichStyle::default(), PieceKind::Text);
        }
        asm.emit(start, end, piece.style, piece.kind);
        cursor = end;
    }
    if cursor < src.len() {
        asm.emit(cursor, src.len(), RichStyle::default(), PieceKind::Text);
    }
    asm.map.push((
        u32::try_from(src.len()).unwrap_or(u32::MAX),
        u32::try_from(asm.display.len()).unwrap_or(u32::MAX),
    ));
    if truncated {
        asm.display.push('…');
    }
    let display_len = asm.display.len();

    DisplayLine {
        text: text.to_owned(),
        display: asm.display,
        spans: Vec::new(),
        truncated_at,
        expanded: true,
        whitespace: false,
        rich: Some(RichLine {
            map: asm.map,
            spans: asm.spans,
            quote,
            code_block,
            active,
            src_len: src.len(),
            display_len,
        }),
    }
}

/// Accumulates display text, boundary map and style spans.
struct Assembler<'a> {
    src: &'a str,
    tab_width: usize,
    display: String,
    map: Vec<(u32, u32)>,
    spans: Vec<RichSpan>,
    column: usize,
}

impl<'a> Assembler<'a> {
    fn new(src: &'a str, tab_width: usize) -> Self {
        Self {
            src,
            tab_width,
            display: String::with_capacity(src.len() + 8),
            map: Vec::with_capacity(src.len() + 1),
            spans: Vec::new(),
            column: 0,
        }
    }

    fn emit(&mut self, start: usize, end: usize, style: RichStyle, kind: PieceKind) {
        let Some(slice) = self.src.get(start..end) else {
            return;
        };
        let to_u32 = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        match kind {
            PieceKind::Hidden => {
                for (offset, _) in slice.char_indices() {
                    self.map
                        .push((to_u32(start + offset), to_u32(self.display.len())));
                }
            }
            PieceKind::Text => {
                let disp_start = self.display.len();
                for (offset, ch) in slice.char_indices() {
                    self.map
                        .push((to_u32(start + offset), to_u32(self.display.len())));
                    if ch == '\t' {
                        let width = self
                            .tab_width
                            .saturating_sub(self.column % self.tab_width)
                            .max(1);
                        for _ in 0..width {
                            self.display.push(' ');
                        }
                        self.column = self.column.saturating_add(width);
                    } else {
                        self.display.push(ch);
                        self.column = self.column.saturating_add(1);
                    }
                }
                self.push_span(disp_start, self.display.len(), style);
            }
            PieceKind::Bullet => {
                for (offset, _) in slice.char_indices() {
                    self.map
                        .push((to_u32(start + offset), to_u32(self.display.len())));
                }
                let disp_start = self.display.len();
                self.display.push('•');
                self.column = self.column.saturating_add(1);
                self.push_span(disp_start, self.display.len(), style);
            }
        }
    }

    fn push_span(&mut self, start: usize, end: usize, style: RichStyle) {
        if end <= start || style.is_plain() {
            return;
        }
        if let Some(last) = self.spans.last_mut() {
            if last.end == start && last.style == style {
                last.end = end;
                return;
            }
        }
        self.spans.push(RichSpan { start, end, style });
    }
}

/// Splits a source line into styled pieces (block prefix plus inline spans).
fn parse_line(src: &str, code_block: bool, active: bool) -> (Vec<Piece>, bool) {
    let mut pieces = Vec::new();
    if src.is_empty() {
        return (pieces, false);
    }
    if code_block {
        pieces.push(Piece {
            start: 0,
            end: src.len(),
            style: RichStyle {
                code: true,
                ..Default::default()
            },
            kind: PieceKind::Text,
        });
        return (pieces, false);
    }
    let bytes = src.as_bytes();
    let mut quote = false;
    let mut pos = 0usize;

    // Blockquote prefix: up to three leading spaces, `>`, optional space.
    let indent = bytes
        .iter()
        .take_while(|&&byte| byte == b' ' || byte == b'\t')
        .count();
    if indent <= 3 && bytes.get(indent) == Some(&b'>') {
        quote = true;
        let mut end = indent + 1;
        if matches!(bytes.get(end), Some(b' ' | b'\t')) {
            end += 1;
        }
        push_text(&mut pieces, 0, indent, RichStyle::default());
        push_marker(
            &mut pieces,
            indent,
            end,
            active,
            RichStyle {
                marker: true,
                quote: true,
                ..Default::default()
            },
        );
        pos = end;
    }
    let base = RichStyle {
        quote,
        ..Default::default()
    };

    // ATX heading: up to three spaces, 1-6 `#`, then whitespace or end.
    let mut h = pos;
    while h < src.len() && bytes[h] == b' ' && h - pos < 3 {
        h += 1;
    }
    if bytes.get(h) == Some(&b'#') {
        let mut hashes = h;
        while hashes < bytes.len() && bytes[hashes] == b'#' && hashes - h < 6 {
            hashes += 1;
        }
        let level = hashes - h;
        if level > 0 && (hashes == bytes.len() || matches!(bytes[hashes], b' ' | b'\t')) {
            let mut marker_end = hashes;
            if marker_end < bytes.len() {
                marker_end += 1;
            }
            push_text(&mut pieces, pos, h, base);
            push_marker(
                &mut pieces,
                h,
                marker_end,
                active,
                RichStyle {
                    marker: true,
                    quote,
                    ..Default::default()
                },
            );
            let content = RichStyle {
                heading: u8::try_from(level).unwrap_or(6),
                bold: true,
                ..base
            };
            parse_inline(src, marker_end, src.len(), content, active, &mut pieces);
            return (pieces, quote);
        }
    }

    // List markers: `- `, `* `, `+ ` (rendered as a bullet) and `1. ` / `1) `.
    let mut list_indent = pos;
    while list_indent < src.len()
        && matches!(bytes[list_indent], b' ' | b'\t')
        && list_indent - pos < 64
    {
        list_indent += 1;
    }
    if matches!(bytes.get(list_indent), Some(b'-' | b'*' | b'+'))
        && matches!(bytes.get(list_indent + 1), Some(b' ' | b'\t'))
    {
        push_text(&mut pieces, pos, list_indent, base);
        let marker_style = RichStyle {
            accent: true,
            bold: true,
            ..base
        };
        if active {
            push_marker(
                &mut pieces,
                list_indent,
                list_indent + 1,
                true,
                RichStyle {
                    accent: true,
                    ..marker_style
                },
            );
        } else {
            pieces.push(Piece {
                start: list_indent,
                end: list_indent + 1,
                style: marker_style,
                kind: PieceKind::Bullet,
            });
        }
        parse_inline(src, list_indent + 1, src.len(), base, active, &mut pieces);
        return (pieces, quote);
    }
    let digits = bytes
        .get(list_indent..)
        .map(|rest| rest.iter().take_while(|byte| byte.is_ascii_digit()).count())
        .unwrap_or(0);
    if (1..=9).contains(&digits) {
        let dot = list_indent + digits;
        if matches!(bytes.get(dot), Some(b'.' | b')'))
            && matches!(bytes.get(dot + 1), Some(b' ' | b'\t'))
        {
            let marker_end = dot + 1;
            push_text(&mut pieces, pos, list_indent, base);
            pieces.push(Piece {
                start: list_indent,
                end: marker_end,
                style: RichStyle {
                    accent: true,
                    bold: true,
                    ..base
                },
                kind: PieceKind::Text,
            });
            parse_inline(src, marker_end, src.len(), base, active, &mut pieces);
            return (pieces, quote);
        }
    }

    parse_inline(src, pos, src.len(), base, active, &mut pieces);
    (pieces, quote)
}

fn push_text(out: &mut Vec<Piece>, start: usize, end: usize, style: RichStyle) {
    if start < end {
        out.push(Piece {
            start,
            end,
            style,
            kind: PieceKind::Text,
        });
    }
}

fn push_marker(out: &mut Vec<Piece>, start: usize, end: usize, active: bool, mut style: RichStyle) {
    if start >= end {
        return;
    }
    style.marker = true;
    out.push(Piece {
        start,
        end,
        style,
        kind: if active {
            PieceKind::Text
        } else {
            PieceKind::Hidden
        },
    });
}

/// Parses inline markup in `src[start..end]` and appends styled pieces.
fn parse_inline(
    src: &str,
    start: usize,
    end: usize,
    base: RichStyle,
    active: bool,
    out: &mut Vec<Piece>,
) {
    if start >= end {
        return;
    }
    let s = &src[start..end];
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut seg = 0usize;

    while i < bytes.len() {
        let byte = bytes[i];
        match byte {
            b'\\' if i + 1 < bytes.len() => {
                i += 2;
            }
            b'`' => {
                let run = run_len(bytes, i, b'`');
                if let Some(close) = find_run_close(bytes, i + run, b'`', run) {
                    push_text(out, start + seg, start + i, base);
                    let open_style = RichStyle {
                        marker: true,
                        ..base
                    };
                    push_marker(out, start + i, start + i + run, active, open_style);
                    out.push(Piece {
                        start: start + i + run,
                        end: start + close,
                        style: RichStyle { code: true, ..base },
                        kind: PieceKind::Text,
                    });
                    push_marker(out, start + close, start + close + run, active, open_style);
                    i = close + run;
                    seg = i;
                    continue;
                }
                i += run;
            }
            b'*' | b'_' => {
                let run = run_len(bytes, i, byte).min(3);
                let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
                let next_blank = bytes
                    .get(i + run)
                    .map_or(true, |&next| next == b' ' || next == b'\t');
                if byte == b'_' && prev_alnum {
                    i += run;
                    continue;
                }
                if !next_blank {
                    if let Some(close) = find_emphasis_close(src, start + i + run, end, byte, run) {
                        let mut style = base;
                        if run >= 2 {
                            style.bold = true;
                        }
                        if run == 1 || run == 3 {
                            style.italic = true;
                        }
                        push_text(out, start + seg, start + i, base);
                        let marker_style = RichStyle {
                            marker: true,
                            ..base
                        };
                        push_marker(out, start + i, start + i + run, active, marker_style);
                        parse_inline(src, start + i + run, close, style, active, out);
                        push_marker(out, close, close + run, active, marker_style);
                        i = close - start + run;
                        seg = i;
                        continue;
                    }
                }
                i += run;
            }
            b'~' => {
                let run = run_len(bytes, i, b'~');
                if run >= 2 {
                    if let Some(close) = find_emphasis_close(src, start + i + 2, end, b'~', 2) {
                        push_text(out, start + seg, start + i, base);
                        let marker_style = RichStyle {
                            marker: true,
                            ..base
                        };
                        push_marker(out, start + i, start + i + 2, active, marker_style);
                        let inner = RichStyle {
                            strike: true,
                            ..base
                        };
                        parse_inline(src, start + i + 2, close, inner, active, out);
                        push_marker(out, close, close + 2, active, marker_style);
                        i = close - start + 2;
                        seg = i;
                        continue;
                    }
                }
                i += run.max(1);
            }
            b'[' | b'!' => {
                let image = byte == b'!';
                let open_bracket = if image { i + 1 } else { i };
                if bytes.get(open_bracket) == Some(&b'[') {
                    if let Some((close_bracket, close_paren)) =
                        find_link_target(bytes, open_bracket + 1)
                    {
                        push_text(out, start + seg, start + i, base);
                        let marker_style = RichStyle {
                            marker: true,
                            ..base
                        };
                        push_marker(
                            out,
                            start + i,
                            start + open_bracket + 1,
                            active,
                            marker_style,
                        );
                        let link_style = RichStyle { link: true, ..base };
                        parse_inline(
                            src,
                            start + open_bracket + 1,
                            start + close_bracket,
                            link_style,
                            active,
                            out,
                        );
                        push_marker(
                            out,
                            start + close_bracket,
                            start + close_paren + 1,
                            active,
                            marker_style,
                        );
                        i = close_paren + 1;
                        seg = i;
                        continue;
                    }
                }
                i += 1;
            }
            _ => {
                i += s[i..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    push_text(out, start + seg, end, base);
}

/// Length of the run of `marker` bytes starting at `index`.
fn run_len(bytes: &[u8], index: usize, marker: u8) -> usize {
    bytes
        .get(index..)
        .map(|rest| rest.iter().take_while(|&&byte| byte == marker).count())
        .unwrap_or(0)
        .max(1)
}

/// Finds a run of exactly `run` `marker` bytes starting the search at `from`.
fn find_run_close(bytes: &[u8], from: usize, marker: u8, run: usize) -> Option<usize> {
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] == marker {
            let length = run_len(bytes, index, marker);
            if length == run {
                return Some(index);
            }
            index += length;
        } else {
            index += 1;
        }
    }
    None
}

/// Finds the closing delimiter for emphasis (`marker` repeated `run` times).
fn find_emphasis_close(
    src: &str,
    from: usize,
    end: usize,
    marker: u8,
    run: usize,
) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut index = from;
    while index < end {
        let byte = bytes[index];
        if byte == b'\\' {
            index += 2;
            continue;
        }
        if byte == b'`' {
            let tick_run = run_len(bytes, index, b'`');
            if let Some(close) = find_run_close(&bytes[..end], index + tick_run, b'`', tick_run) {
                index = close + tick_run;
                continue;
            }
            index += tick_run;
            continue;
        }
        if byte == marker {
            let length = run_len(&bytes[..end], index, marker);
            if length == run {
                if marker == b'_'
                    && bytes
                        .get(index + length)
                        .is_some_and(u8::is_ascii_alphanumeric)
                {
                    index += length;
                    continue;
                }
                let content = src.get(from..index).unwrap_or("");
                if !content.trim().is_empty() {
                    return Some(index);
                }
            }
            index += length;
            continue;
        }
        index += 1;
    }
    None
}

/// Finds `](...)` after a link's opening bracket.
///
/// Returns `(closing_bracket_index, closing_paren_index)` relative to `bytes`.
fn find_link_target(bytes: &[u8], after_open: usize) -> Option<(usize, usize)> {
    let mut index = after_open;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b']' => break,
            b'[' => return None,
            _ => index += 1,
        }
    }
    if bytes.get(index) != Some(&b']') {
        return None;
    }
    let close_bracket = index;
    if bytes.get(index + 1) != Some(&b'(') {
        return None;
    }
    index += 2;
    let mut depth = 1usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'(' => {
                depth += 1;
                index += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((close_bracket, index));
                }
                index += 1;
            }
            b'\n' => return None,
            _ => index += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{display_to_orig, orig_to_display};

    fn rich(text: &str, active: bool) -> DisplayLine {
        build_rich_line(text, false, active, 4)
    }

    #[test]
    fn heading_markers_are_hidden_off_caret_and_styled() {
        let line = rich("## Title", false);
        assert_eq!(line.display, "Title");
        let info = line.rich.as_ref().expect("rich");
        assert!(info
            .spans
            .iter()
            .any(|span| span.style.heading == 2 && span.style.bold));
        // Clicking anywhere before the visible text lands after the marker.
        assert_eq!(display_to_orig(&line, 0, 4), 3);
        assert_eq!(orig_to_display(&line, 0, 4), 0);
        assert_eq!(orig_to_display(&line, 3, 4), 0);

        let active = rich("## Title", true);
        assert_eq!(active.display, "## Title");
        let info = active.rich.as_ref().expect("rich");
        assert!(info.spans[0].style.marker);
        assert_eq!(info.spans[0].start, 0);
        assert_eq!(info.spans[0].end, 3);
    }

    #[test]
    fn inline_markers_collapse_and_map_both_ways() {
        let line = rich("a **bold** and `code` [link](http://x) end", false);
        assert_eq!(line.display, "a bold and code link end");
        let info = line.rich.as_ref().expect("rich");
        assert!(info.spans.iter().any(|s| s.style.bold && !s.style.marker));
        assert!(info.spans.iter().any(|s| s.style.code));
        assert!(info.spans.iter().any(|s| s.style.link));
        // Caret after "bold" snaps past the closing markers.
        let disp = orig_to_display(&line, 8, 4); // source offset at closing **
        assert_eq!(disp, 6);
        // Clicking right after the visible word lands after the hidden markers.
        let back = display_to_orig(&line, disp, 4);
        assert_eq!(back, 10);
        // Round trip for every display boundary stays inside the source.
        for byte in 0..=line.display.len() {
            if line.display.is_char_boundary(byte) {
                let orig = display_to_orig(&line, byte, 4);
                assert!(orig <= line.text.len());
            }
        }
        assert_eq!(
            display_to_orig(&line, line.display.len(), 4),
            line.text.len()
        );
    }

    #[test]
    fn nested_emphasis_and_strikethrough() {
        let line = rich("***both*** and *italic* ~~gone~~", false);
        assert_eq!(line.display, "both and italic gone");
        let info = line.rich.as_ref().expect("rich");
        assert!(info.spans.iter().any(|s| s.style.italic && s.style.bold));
        assert!(info
            .spans
            .iter()
            .any(|s| s.style.italic && !s.style.bold && !s.style.strike));
        assert!(info.spans.iter().any(|s| s.style.strike));
    }

    #[test]
    fn list_marker_becomes_bullet_when_inactive() {
        let line = rich("  - item", false);
        assert_eq!(line.display, "  • item");
        let info = line.rich.as_ref().expect("rich");
        assert!(info.spans.iter().any(|s| s.style.accent));
        // The dash is replaced by the 3-byte bullet; the following space of
        // the source sits after it in the display text.
        assert_eq!(orig_to_display(&line, 2, 4), 2);
        assert_eq!(orig_to_display(&line, 3, 4), 5);
        assert_eq!(orig_to_display(&line, 4, 4), 6);
        assert_eq!(display_to_orig(&line, 3, 4), 2);
        assert_eq!(display_to_orig(&line, 5, 4), 3);
        assert_eq!(display_to_orig(&line, 6, 4), 4);

        let ordered = rich("12. step", false);
        assert_eq!(ordered.display, "12. step");
    }

    #[test]
    fn blockquote_prefix_is_hidden_and_flagged() {
        let line = rich("> quoted", false);
        assert_eq!(line.display, "quoted");
        let info = line.rich.as_ref().expect("rich");
        assert!(info.quote);
        assert!(info.spans.iter().any(|s| s.style.quote));

        let active = rich("> quoted", true);
        assert_eq!(active.display, "> quoted");
    }

    #[test]
    fn unmatched_markers_stay_literal() {
        let line = rich("2 * 3 = 6 and `open", false);
        assert_eq!(line.display, "2 * 3 = 6 and `open");
        let parens = rich("see [not a link", false);
        assert_eq!(parens.display, "see [not a link");
        let snake = rich("snake_case_name", false);
        assert_eq!(snake.display, "snake_case_name");
    }

    #[test]
    fn code_block_lines_keep_text_and_flag() {
        let line = build_rich_line("    let x = 1;", true, false, 4);
        assert_eq!(line.display, "    let x = 1;");
        let info = line.rich.as_ref().expect("rich");
        assert!(info.code_block);
        assert!(info.spans.iter().any(|s| s.style.code));
        assert!(is_fence_delimiter("```rust"));
        assert!(is_fence_delimiter("  ~~~"));
        assert!(!is_fence_delimiter("code ``` inline"));
    }

    #[test]
    fn tabs_expand_and_multibyte_offsets_survive() {
        let line = rich("- 中文\t值", false);
        assert_eq!(line.display, "• 中文    值");
        let info = line.rich.as_ref().expect("rich");
        assert!(!info.spans.is_empty());
        // Every source boundary maps inside the display text.
        for (src, disp) in &info.map {
            assert!(*src as usize <= line.text.len());
            assert!(*disp as usize <= line.display.len());
        }
    }

    #[test]
    fn long_lines_are_truncated_like_plain_lines() {
        let text = format!("# {}", "a".repeat(MAX_DISPLAY_BYTES + 100));
        let line = rich(&text, false);
        assert_eq!(line.truncated_at, MAX_DISPLAY_BYTES);
        assert!(line.display.ends_with('…'));
        assert!(line.display.len() <= MAX_DISPLAY_BYTES + '…'.len_utf8());
    }

    #[test]
    fn heading_scale_is_monotonic_and_normalises() {
        assert!(heading_scale(1) > heading_scale(2));
        assert!(heading_scale(2) > heading_scale(3));
        assert_eq!(heading_scale(6), 1.0);
        assert_eq!(heading_scale(0), 1.0);
        assert_eq!(heading_scale(9), 1.0);
    }
}
