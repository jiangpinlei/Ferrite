//! Virtualized, self-painted editor text view.
//!
//! Only the lines intersecting the viewport are read, lexed (through
//! [`crate::tabs::HighlightCache`]) and laid out each frame, so scrolling cost
//! is independent of document size. Galleys provide exact caret and hit-test
//! positions for both monospace text and soft-wrapped rows.
//!
//! Decorations painted under the text: current-line highlight, indentation
//! guides, matching-bracket marks, search-match highlights and selections.
//! The gutter shows a bookmark ribbon, optional line numbers and separators.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::text::{CCursor, Galley, LayoutJob, TextFormat};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Modifiers, Pos2, Rect, Sense,
    Shape, Stroke,
};
use ferrite_core::{Document, Motion};
use ferrite_syntax::{LanguageFlavor, TokenKind};

use crate::app::FerriteApp;
use crate::column::{self, ColumnPoint, ColumnSelection};
use crate::markdown::{heading_scale, RichLine, RichStyle};
use crate::tabs::Tab;
use crate::text::{display_to_orig, orig_to_display, word_range_at, DisplayLine};
use crate::theme::Palette;

/// String form of the editor view widget id.
pub(crate) const EDITOR_VIEW_ID: &str = "ferrite_editor_view";

const TEXT_LEFT_PADDING: f32 = 8.0;
/// Width of the bookmark ribbon strip left of the line numbers.
const BOOKMARK_WIDTH: f32 = 16.0;
/// Width of the fold-marker column between line numbers and text.
const FOLD_WIDTH: f32 = 20.0;
/// Side length of the boxed +/- fold marker drawn in the gutter.
const FOLD_MARKER_SIZE: f32 = 13.0;
const GUTTER_RIGHT_PADDING: f32 = 10.0;
const MIN_FONT_SIZE: f32 = 10.0;
const MAX_FONT_SIZE: f32 = 36.0;
/// Upper bound on logical lines laid out per frame.
const MAX_LAYOUTS: usize = 4096;
/// Upper bound on indentation guides drawn per line.
const MAX_GUIDES: usize = 32;
/// Lines scanned in each direction when looking for a matching bracket.
const BRACKET_SCAN_LINES: usize = 2000;
/// Byte cap on the window scanned for matching brackets.
const BRACKET_SCAN_BYTES: usize = 256 * 1024;
/// Width of the vertical scrollbar hit area on the editor's right edge.
const SCROLLBAR_WIDTH: f32 = 12.0;
/// Width of the draggable scrollbar thumb, centred in its track.
const SCROLLBAR_THUMB_WIDTH: f32 = 6.0;
/// Minimum thumb length so it stays grabbable on very long documents.
const SCROLLBAR_MIN_THUMB: f32 = 24.0;
/// Vertical inset of the thumb from the top and bottom of the editor.
const SCROLLBAR_MARGIN: f32 = 2.0;
/// Height of the horizontal scrollbar strip along the bottom of the editor.
const HSCROLLBAR_HEIGHT: f32 = 12.0;
/// Thickness of the horizontal scrollbar thumb, centred vertically.
const HSCROLLBAR_THUMB_HEIGHT: f32 = 6.0;
/// Minimum thumb length so it stays grabbable on very wide lines.
const HSCROLLBAR_MIN_THUMB: f32 = 24.0;
/// Distance from the viewport edge at which a selection drag starts scrolling.
const DRAG_SCROLL_MARGIN: f32 = 24.0;
/// Fastest horizontal auto-scroll speed while dragging, in points per frame.
const DRAG_SCROLL_MAX_X: f32 = 24.0;
/// Fastest vertical auto-scroll speed while dragging, in points per frame.
const DRAG_SCROLL_MAX_Y: f32 = 20.0;

/// Resolved layout of the vertical scrollbar for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ScrollbarGeometry {
    /// Full-height interaction strip along the right edge of the editor.
    track: Rect,
    /// Draggable thumb inside the track.
    thumb: Rect,
    /// Top of the thumb's travel range.
    inner_top: f32,
    /// Bottom of the thumb's travel range.
    inner_bottom: f32,
    /// Largest scroll offset, in visible rows, where the last row still sits
    /// at the bottom of the viewport.
    max_offset_rows: f32,
}

impl ScrollbarGeometry {
    /// Distance the thumb travels from the top to the bottom, in points.
    fn travel(&self) -> f32 {
        (self.inner_bottom - self.inner_top - self.thumb.height()).max(0.0)
    }
}

/// Resolved layout of the horizontal scrollbar for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct HorizontalScrollbarGeometry {
    /// Interaction strip along the bottom of the text area.
    track: Rect,
    /// Draggable thumb inside the track.
    thumb: Rect,
    /// Left of the thumb's travel range.
    inner_left: f32,
    /// Right of the thumb's travel range.
    inner_right: f32,
    /// Largest valid horizontal scroll offset in points.
    max_offset: f32,
}

impl HorizontalScrollbarGeometry {
    /// Distance the thumb travels from the left to the right, in points.
    fn travel(&self) -> f32 {
        (self.inner_right - self.inner_left - self.thumb.width()).max(0.0)
    }
}

/// Computes the horizontal scrollbar geometry.
///
/// The bar is only shown when the document is wider than the text viewport;
/// like the vertical scrollbar, it stays inside `area` and keeps a minimum
/// thumb length so very long lines remain draggable.
fn horizontal_scrollbar_geometry(
    area: Rect,
    content_width: f32,
    viewport_width: f32,
    max_offset: f32,
    scroll_x: f32,
) -> Option<HorizontalScrollbarGeometry> {
    if max_offset <= 0.5 || content_width <= 0.0 || viewport_width <= 0.0 {
        return None;
    }
    let usable_width = area.width() - SCROLLBAR_MARGIN * 2.0;
    if usable_width <= 0.0 || area.height() <= 0.0 {
        return None;
    }
    let inner_left = area.left() + SCROLLBAR_MARGIN;
    let inner_right = area.right() - SCROLLBAR_MARGIN;
    let ratio = (viewport_width / content_width).clamp(0.0, 1.0);
    let thumb_width =
        (usable_width * ratio).clamp(HSCROLLBAR_MIN_THUMB.min(usable_width), usable_width);
    let travel = (usable_width - thumb_width).max(0.0);
    let progress = if scroll_x.is_finite() {
        (scroll_x / max_offset).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thumb_left = inner_left + travel * progress;
    let center_y = area.center().y;
    let thumb = Rect::from_min_max(
        pos2(thumb_left, center_y - HSCROLLBAR_THUMB_HEIGHT * 0.5),
        pos2(
            thumb_left + thumb_width,
            center_y + HSCROLLBAR_THUMB_HEIGHT * 0.5,
        ),
    );
    Some(HorizontalScrollbarGeometry {
        track: area,
        thumb,
        inner_left,
        inner_right,
        max_offset,
    })
}

/// Returns the horizontal and vertical auto-scroll step for a selection drag
/// at `pos`. Positions inside the edge margin scroll gradually; positions
/// beyond the viewport scroll at the maximum speed.
fn drag_autoscroll_delta(pos: Pos2, viewport: Rect) -> (f32, f32) {
    let margin = DRAG_SCROLL_MARGIN
        .min(viewport.width() * 0.25)
        .min(viewport.height() * 0.25)
        .max(1.0);
    let ramp = |distance: f32| (distance / margin).clamp(0.0, 1.0);
    let right = ramp(pos.x - (viewport.right() - margin));
    let left = ramp((viewport.left() + margin) - pos.x);
    let bottom = ramp(pos.y - (viewport.bottom() - margin));
    let top = ramp((viewport.top() + margin) - pos.y);
    (
        (right - left) * DRAG_SCROLL_MAX_X,
        (bottom - top) * DRAG_SCROLL_MAX_Y,
    )
}

/// Computes the vertical scrollbar geometry, or `None` when the viewport is
/// too short to hold a track.
///
/// `top_row` is the fractional index of the first visible row. The thumb is
/// positioned so dragging it to the bottom scrolls the last row to the bottom
/// of the viewport, matching what users expect from a scrollbar. When every
/// row already fits, the thumb fills the whole track so the scrollbar stays
/// visible and the layout does not jump as a document grows past one screen.
fn scrollbar_geometry(
    viewport: Rect,
    visible_rows: usize,
    total_rows: usize,
    top_row: f32,
) -> Option<ScrollbarGeometry> {
    let visible_rows = visible_rows.max(1);
    let total_rows = total_rows.max(1);
    let usable_height = viewport.height() - SCROLLBAR_MARGIN * 2.0;
    if usable_height <= 0.0 {
        return None;
    }
    let track = Rect::from_min_max(
        pos2(viewport.right() - SCROLLBAR_WIDTH, viewport.top()),
        viewport.max,
    );
    let inner_top = track.top() + SCROLLBAR_MARGIN;
    let inner_bottom = track.bottom() - SCROLLBAR_MARGIN;
    let ratio = (visible_rows as f32 / total_rows as f32).clamp(0.0, 1.0);
    let thumb_height =
        (usable_height * ratio).clamp(SCROLLBAR_MIN_THUMB.min(usable_height), usable_height);
    let travel = (usable_height - thumb_height).max(0.0);
    let max_offset_rows = total_rows.saturating_sub(visible_rows) as f32;
    let progress = if max_offset_rows > 0.0 && top_row.is_finite() {
        (top_row / max_offset_rows).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thumb_top = inner_top + travel * progress;
    let center_x = track.center().x;
    let thumb = Rect::from_min_max(
        pos2(center_x - SCROLLBAR_THUMB_WIDTH * 0.5, thumb_top),
        pos2(
            center_x + SCROLLBAR_THUMB_WIDTH * 0.5,
            thumb_top + thumb_height,
        ),
    );
    Some(ScrollbarGeometry {
        track,
        thumb,
        inner_top,
        inner_bottom,
        max_offset_rows,
    })
}

/// Scroll position of `tab` as a fractional index of the top visible row.
fn scroll_top_row(tab: &Tab, word_wrap: bool, line_count: usize) -> f32 {
    let last_line = line_count.saturating_sub(1);
    let fractional = if word_wrap {
        0.0
    } else {
        tab.scroll_frac.clamp(0.0, 1.0)
    };
    let ordinal = tab.folding.visible_ordinal(tab.scroll_line.min(last_line));
    ordinal as f32 + fractional
}

/// Builds the scrollbar for the active editor viewport.
///
/// Rows are counted in visible-line space so folded blocks collapse just as
/// they do when scrolling; with soft wrap the count is over logical lines,
/// which is an approximation since wrapped lines take several rows.
fn editor_scrollbar(
    tab: &Tab,
    viewport: Rect,
    visible_rows: usize,
    line_count: usize,
    word_wrap: bool,
) -> Option<ScrollbarGeometry> {
    let total_rows = tab.folding.visible_count(line_count);
    let top_row = scroll_top_row(tab, word_wrap, line_count);
    scrollbar_geometry(viewport, visible_rows, total_rows, top_row)
}

/// Returns the stable id of the editor view widget.
pub(crate) fn editor_view_id() -> egui::Id {
    egui::Id::new(EDITOR_VIEW_ID)
}

/// Returns the stable id of the secondary split-pane editor widget.
pub(crate) fn split_view_id() -> egui::Id {
    egui::Id::new("ferrite_editor_view_split")
}

/// One laid-out document line within the viewport.
struct LineLayout {
    /// Zero-based document line index.
    line: usize,
    /// Screen `y` of the top of the galley.
    top: f32,
    /// Total height in logical points (multiple rows when wrapped).
    height: f32,
    /// Shaped text for the line.
    galley: Arc<Galley>,
}

/// Builds the layout job for a display line, splitting it into token sections.
///
/// `wrap_width` enables soft wrapping at that pixel width when non-zero.
fn build_line_job(
    palette: &Palette,
    line: &DisplayLine,
    font_id: &FontId,
    wrap_width: Option<f32>,
) -> LayoutJob {
    if let Some(rich) = &line.rich {
        return build_rich_job(palette, line, rich, font_id.size, wrap_width);
    }
    let mut job = LayoutJob::default();
    job.wrap.max_width = match wrap_width {
        Some(width) if width.is_finite() && width > 1.0 => width,
        _ => f32::INFINITY,
    };
    let format = |color: Color32| TextFormat {
        font_id: font_id.clone(),
        color,
        ..Default::default()
    };
    let display = line.display.as_str();
    if line.spans.is_empty() {
        job.append(display, 0.0, format(palette.fg));
        return job;
    }
    let mut pos = 0usize;
    for span in &line.spans {
        let start = span.start.min(display.len()).max(pos);
        let end = span.end.min(display.len()).max(start);
        if start > pos {
            if let Some(gap) = display.get(pos..start) {
                job.append(gap, 0.0, format(palette.fg));
            }
        }
        if end > start {
            if let Some(segment) = display.get(start..end) {
                let color = if span.kind == TokenKind::Plain {
                    palette.fg
                } else {
                    palette.token_color(span.kind)
                };
                job.append(segment, 0.0, format(color));
            }
        }
        pos = end.max(pos);
    }
    if pos < display.len() {
        if let Some(tail) = display.get(pos..) {
            job.append(tail, 0.0, format(palette.fg));
        }
    }
    job
}

/// Builds the layout job for a rich Markdown line.
///
/// Body text uses the proportional UI face, code switches to monospace with a
/// subtle background, headings scale by level and bold/italic spans pick the
/// named font families installed by [`crate::fonts`].
fn build_rich_job(
    palette: &Palette,
    line: &DisplayLine,
    rich: &RichLine,
    base_size: f32,
    wrap_width: Option<f32>,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = match wrap_width {
        Some(width) if width.is_finite() && width > 1.0 => width,
        _ => f32::INFINITY,
    };
    let display = line.display.as_str();
    let format = |style: RichStyle| -> TextFormat {
        let mono = style.code || rich.code_block;
        let scale = if style.code || rich.code_block {
            heading_scale(style.heading) * 0.94
        } else {
            heading_scale(style.heading)
        };
        let color = if style.marker {
            palette.gutter_fg
        } else if style.link {
            palette.token_color(TokenKind::Link)
        } else if style.accent {
            palette.accent
        } else if style.heading > 0 {
            palette.token_color(TokenKind::Heading)
        } else if style.code || rich.code_block {
            palette.token_color(TokenKind::String)
        } else if style.quote || rich.quote {
            palette.gutter_fg
        } else {
            palette.fg
        };
        let font_id = crate::fonts::rich_font(base_size * scale, mono, style.bold, style.italic);
        let mut text_format = TextFormat {
            font_id,
            color,
            ..Default::default()
        };
        if (style.code || rich.code_block) && !style.marker {
            text_format.background = palette.code_bg;
        }
        if style.link {
            text_format.underline = Stroke::new(1.0_f32, color);
        }
        if style.strike {
            text_format.strikethrough = Stroke::new(1.0_f32, color);
        }
        text_format
    };
    let base = RichStyle {
        quote: rich.quote,
        ..Default::default()
    };
    let mut pos = 0usize;
    for span in &rich.spans {
        let start = span.start.min(display.len()).max(pos);
        let end = span.end.min(display.len()).max(start);
        if start > pos {
            if let Some(gap) = display.get(pos..start) {
                job.append(gap, 0.0, format(base));
            }
        }
        if end > start {
            if let Some(segment) = display.get(start..end) {
                job.append(segment, 0.0, format(span.style));
            }
        }
        pos = end.max(pos);
    }
    if pos < display.len() {
        if let Some(tail) = display.get(pos..) {
            job.append(tail, 0.0, format(base));
        }
    }
    if display.is_empty() {
        job.append("", 0.0, format(base));
    }
    job
}

/// Scrolls the tab vertically by `delta` logical points.
///
/// Scrolling happens in visible-line space: folded blocks collapse to zero
/// height, so one wheel notch never jumps across a collapsed subtree.
fn scroll_by_pixels(tab: &mut Tab, delta: f32, row_height: f32, line_count: usize) {
    let row = row_height.max(1.0) as f64;
    let visible = tab.folding.visible_count(line_count);
    if visible == 0 || line_count == 0 {
        tab.scroll_line = 0;
        tab.scroll_frac = 0.0;
        return;
    }
    let max_ordinal = visible.saturating_sub(1);
    let last_line = line_count.saturating_sub(1);
    let current_ordinal = tab
        .folding
        .visible_ordinal(tab.scroll_line.min(last_line))
        .min(max_ordinal);
    let current = current_ordinal as f64 * row + f64::from(tab.scroll_frac) * row;
    let max_offset = max_ordinal as f64 * row;
    let next = if delta.is_finite() {
        (current + f64::from(delta)).clamp(0.0, max_offset)
    } else {
        current
    };
    let ordinal = ((next / row).floor() as usize).min(max_ordinal);
    tab.scroll_line = tab.folding.line_at_ordinal(ordinal, line_count);
    if ordinal >= max_ordinal {
        tab.scroll_line = tab.folding.line_at_ordinal(max_ordinal, line_count);
        tab.scroll_frac = 0.0;
    } else {
        let frac = (next - ordinal as f64 * row) / row;
        tab.scroll_frac = (frac as f32).clamp(0.0, 0.999_999);
    }
}

/// Records an edit error for the status bar.
fn record_edit(result: ferrite_core::Result<()>, status: &mut Option<String>) {
    if let Err(err) = result {
        *status = Some(format!("编辑失败：{}（{}）", err, err.code()));
    }
}

/// Records a caret/selection error for the status bar with a custom action
/// label such as `"无法移动光标"`.
fn record_caret(result: ferrite_core::Result<()>, action: &str, status: &mut Option<String>) {
    if let Err(err) = result {
        *status = Some(format!("{action}：{}（{}）", err, err.code()));
    }
}

/// Returns the byte at `offset`, if the offset is inside the document.
fn byte_at(document: &Document, offset: usize) -> Option<u8> {
    if offset >= document.len() {
        return None;
    }
    let slice = document.slice(offset..offset.saturating_add(1)).ok()?;
    slice.first().copied()
}

/// Returns the closing character for an opening bracket or quote.
fn closing_for(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        _ => None,
    }
}

/// Applies typed text, inserting matching brackets and quotes when enabled.
///
/// `quote_policy` controls whether `"` and `'` auto-close; languages that do
/// not use a quote as a string delimiter leave it as a plain character.
fn apply_text_event(
    tab: &mut Tab,
    text: &str,
    auto_close: bool,
    quote_policy: (bool, bool),
    status: &mut Option<String>,
) {
    if !auto_close || text.chars().count() != 1 {
        record_edit(tab.editor.insert_text(text), status);
        tab.reveal_caret = true;
        return;
    }
    let Some(typed) = text.chars().next() else {
        return;
    };
    if tab.editor.has_multiple_selections() {
        record_edit(tab.editor.insert_text(text), status);
        tab.reveal_caret = true;
        return;
    }
    let quote_allowed = match typed {
        '"' => quote_policy.0,
        '\'' => quote_policy.1,
        _ => true,
    };
    let selection = tab.editor.selection();
    if !selection.is_empty() {
        if quote_allowed {
            if let Some(close) = closing_for(typed) {
                let Some(selected) = tab.editor.selected_text() else {
                    return;
                };
                let start = selection.start();
                let mut wrapped = String::with_capacity(selected.len().saturating_add(8));
                wrapped.push(typed);
                wrapped.push_str(&selected);
                wrapped.push(close);
                record_edit(tab.editor.insert_text(&wrapped), status);
                let inner_start = start.saturating_add(typed.len_utf8());
                let inner_end = inner_start.saturating_add(selected.len());
                record_caret(
                    tab.editor.set_selection(inner_start, inner_end),
                    "无法设置选区",
                    status,
                );
                tab.reveal_caret = true;
                return;
            }
        }
        record_edit(tab.editor.insert_text(text), status);
        tab.reveal_caret = true;
        return;
    }

    let caret = tab.editor.caret();
    let next = byte_at(tab.editor.document(), caret);
    let prev = caret
        .checked_sub(1)
        .and_then(|offset| byte_at(tab.editor.document(), offset));

    // Typing a closing bracket directly before the same bracket only moves
    // the caret past it.
    if matches!(typed, ')' | ']' | '}') {
        if next == Some(typed as u8) {
            let next_offset = caret.saturating_add(typed.len_utf8());
            record_caret(tab.editor.set_caret(next_offset), "无法移动光标", status);
            tab.reveal_caret = true;
            return;
        }
        record_edit(tab.editor.insert_text(text), status);
        tab.reveal_caret = true;
        return;
    }

    if !quote_allowed {
        record_edit(tab.editor.insert_text(text), status);
        tab.reveal_caret = true;
        return;
    }

    let Some(close) = closing_for(typed) else {
        record_edit(tab.editor.insert_text(text), status);
        tab.reveal_caret = true;
        return;
    };

    let is_quote = typed == '"' || typed == '\'';
    if is_quote {
        if next == Some(typed as u8) && prev != Some(b'\\') {
            let next_offset = caret.saturating_add(typed.len_utf8());
            record_caret(tab.editor.set_caret(next_offset), "无法移动光标", status);
            tab.reveal_caret = true;
            return;
        }
        if prev.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'\\') {
            record_edit(tab.editor.insert_text(text), status);
            tab.reveal_caret = true;
            return;
        }
    }

    let mut pair = String::with_capacity(8);
    pair.push(typed);
    pair.push(close);
    record_edit(tab.editor.insert_text(&pair), status);
    record_caret(
        tab.editor.set_caret(caret.saturating_add(typed.len_utf8())),
        "无法移动光标",
        status,
    );
    tab.reveal_caret = true;
}

/// Applies one non-shortcut key event to the editor.
///
/// Returns `true` when the caret may have moved or the buffer changed, so the
/// view should reveal the caret.
fn handle_editor_key(
    tab: &mut Tab,
    key: Key,
    modifiers: Modifiers,
    page_rows: usize,
    status: &mut Option<String>,
) -> bool {
    let extend = modifiers.shift;
    let word = modifiers.ctrl || modifiers.command;
    match key {
        Key::Enter => {
            record_edit(tab.editor.insert_newline(), status);
        }
        Key::Backspace => {
            if word {
                record_edit(tab.editor.delete_word_backward(), status);
            } else {
                record_edit(tab.editor.backspace(), status);
            }
        }
        Key::Delete => {
            if word {
                record_edit(tab.editor.delete_word_forward(), status);
            } else {
                record_edit(tab.editor.delete_forward(), status);
            }
        }
        Key::Tab => {
            if extend {
                record_edit(tab.editor.unindent_lines(), status);
            } else {
                record_edit(tab.editor.insert_tab(), status);
            }
        }
        Key::ArrowLeft => {
            let motion = if word { Motion::WordLeft } else { Motion::Left };
            tab.editor.move_caret(motion, extend);
        }
        Key::ArrowRight => {
            let motion = if word {
                Motion::WordRight
            } else {
                Motion::Right
            };
            tab.editor.move_caret(motion, extend);
        }
        Key::ArrowUp => tab.editor.move_caret(Motion::Up, extend),
        Key::ArrowDown => tab.editor.move_caret(Motion::Down, extend),
        Key::Home => {
            let motion = if word { Motion::DocStart } else { Motion::Home };
            tab.editor.move_caret(motion, extend);
        }
        Key::End => {
            let motion = if word { Motion::DocEnd } else { Motion::End };
            tab.editor.move_caret(motion, extend);
        }
        Key::PageUp => tab
            .editor
            .move_caret(Motion::PageUp(page_rows.max(1)), extend),
        Key::PageDown => tab
            .editor
            .move_caret(Motion::PageDown(page_rows.max(1)), extend),
        Key::Escape => {
            let selection = tab.editor.selection();
            if !selection.is_empty() {
                record_caret(tab.editor.set_caret(selection.head), "无法移动光标", status);
            }
        }
        _ => return false,
    }
    true
}

/// Returns the byte range of the word or run under document offset `offset`.
fn word_bounds_at(tab: &Tab, offset: usize) -> Option<(usize, usize)> {
    let document = tab.editor.document();
    let line = document.line_of_offset(offset);
    let content = document.line_content_range(line).ok()?;
    let line_text = document.read_line_text(line).ok()?;
    let within = offset.saturating_sub(content.start).min(line_text.len());
    let (start, end) = word_range_at(&line_text, within);
    Some((content.start + start, content.start + end))
}

/// Returns the number of characters in `text[..byte]`.
fn bytes_to_chars(text: &str, byte: usize) -> usize {
    let mut end = byte.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).map_or(0, |prefix| prefix.chars().count())
}

/// Returns the byte offset of character index `char_index` in `text`.
fn char_to_byte(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(offset, _)| offset)
}

/// Returns the number of display columns of the leading whitespace of `text`.
fn leading_indent_columns(text: &str, tab_width: usize) -> usize {
    let tab_width = tab_width.max(1);
    let mut col = 0usize;
    for ch in text.chars() {
        match ch {
            ' ' => col = col.saturating_add(1),
            '\t' => col = col.saturating_add(tab_width - (col % tab_width)),
            _ => break,
        }
        if col > 4096 {
            break;
        }
    }
    col
}

/// Computes galley-local rectangles covering characters `from_char..to_char`.
///
/// When `to_end` is `true` the highlight continues to the end of every
/// following visual row, used for selections and matches crossing a newline.
fn row_rects(galley: &Galley, from_char: usize, to_char: usize, to_end: bool) -> Vec<Rect> {
    let mut rects = Vec::new();
    let mut row_start = 0usize;
    for row in &galley.rows {
        let count = row.glyphs.len();
        let row_end = row_start.saturating_add(count);
        if !to_end && to_char <= row_start {
            break;
        }
        if from_char >= row_end {
            row_start = row_end;
            continue;
        }
        let start = from_char.max(row_start);
        let end = if to_end {
            row_end
        } else {
            to_char.min(row_end)
        };
        if end > start {
            let x0 = row.x_offset(start - row_start);
            let x1 = row.x_offset(end - row_start);
            if x1 > x0 {
                let rect = Rect::from_min_max(pos2(x0, row.min_y()), pos2(x1, row.max_y()));
                rects.push(rect);
            }
        }
        row_start = row_end;
    }
    rects
}

/// Finds the visual layout containing screen `y`.
fn layout_at_y(layouts: &[LineLayout], y: f32) -> Option<&LineLayout> {
    layouts
        .iter()
        .find(|layout| y >= layout.top && y < layout.top + layout.height)
}

/// Maps a screen position to a document byte offset via the shaped galleys.
fn offset_at_pos(
    tab: &Tab,
    layouts: &[LineLayout],
    text_x: f32,
    tab_width: usize,
    pos: Pos2,
) -> Option<usize> {
    let layout = layout_at_y(layouts, pos.y)?;
    let local = vec2(pos.x - text_x, pos.y - layout.top);
    let cursor = layout.galley.cursor_from_pos(local);
    let display_byte = char_to_byte(layout.galley.text(), cursor.ccursor.index);
    let display_line = tab.highlight.line(layout.line)?;
    let rel = display_to_orig(display_line, display_byte, tab_width);
    let content = tab.editor.document().line_content_range(layout.line).ok()?;
    let line_len = content.end.saturating_sub(content.start);
    Some(content.start.saturating_add(rel.min(line_len)))
}

/// Computes the caret rectangle for byte offset `within` inside a line.
fn caret_rect_for(
    galley: &Galley,
    display_line: &DisplayLine,
    text_x: f32,
    top: f32,
    row_height: f32,
    within: usize,
    tab_width: usize,
) -> Rect {
    let within = within.min(display_line.text.len());
    let disp = orig_to_display(display_line, within, tab_width);
    let char_idx = bytes_to_chars(galley.text(), disp);
    let cursor = galley.pos_from_ccursor(CCursor::new(char_idx));
    let x = text_x + cursor.min.x;
    let y0 = top + cursor.min.y;
    let y1 = top.max(top + cursor.max.y).max(y0 + row_height * 0.5);
    Rect::from_min_max(pos2(x, y0), pos2(x + 1.5, y1))
}

/// Maps a screen position to a column-selection point (line, character column).
///
/// Positions below the last laid-out line clamp to that line so drags that
/// leave the viewport still extend the block.
fn column_point_at_pos(
    tab: &Tab,
    layouts: &[LineLayout],
    text_x: f32,
    tab_width: usize,
    pos: Pos2,
) -> Option<ColumnPoint> {
    let layout = layouts
        .iter()
        .rev()
        .find(|layout| pos.y >= layout.top)
        .or_else(|| layouts.first())?;
    let local_y = (pos.y - layout.top).clamp(0.0, (layout.height - 0.5).max(0.0));
    let local = vec2(pos.x - text_x, local_y);
    let cursor = layout.galley.cursor_from_pos(local);
    let display_byte = char_to_byte(layout.galley.text(), cursor.ccursor.index);
    let display_line = tab.highlight.line(layout.line)?;
    let rel = display_to_orig(display_line, display_byte, tab_width);
    let line_text = display_line.text.as_str();
    let col = bytes_to_chars(line_text, rel.min(line_text.len())).min(line_text.chars().count());
    Some(ColumnPoint::new(layout.line, col))
}

/// Returns whether `open` and `close` form a bracket pair.
fn brackets_match(open: u8, close: u8) -> bool {
    matches!((open, close), (b'(', b')') | (b'[', b']') | (b'{', b'}'))
}

/// Returns the paired bracket offsets adjacent to the caret, if any.
fn matching_bracket(tab: &Tab) -> Option<(usize, usize)> {
    let document = tab.editor.document();
    let caret = tab.editor.caret();
    let mut candidate: Option<(usize, u8)> = None;
    for offset in [caret, caret.saturating_sub(1)] {
        if offset >= document.len() {
            continue;
        }
        if let Some(byte) = byte_at(document, offset) {
            if matches!(byte, b'(' | b')' | b'[' | b']' | b'{' | b'}') {
                candidate = Some((offset, byte));
                break;
            }
        }
    }
    let (offset, byte) = candidate?;
    let line = document.line_of_offset(offset);
    let line_count = document.line_count();
    let start_line = line.saturating_sub(BRACKET_SCAN_LINES);
    let end_line = line
        .saturating_add(BRACKET_SCAN_LINES)
        .min(line_count.saturating_sub(1));
    let scan_start = document
        .line_full_range(start_line)
        .map_or(0, |range| range.start);
    let mut scan_end = document
        .line_full_range(end_line)
        .map_or(document.len(), |range| range.end)
        .min(document.len());
    scan_end = scan_end
        .min(scan_start.saturating_add(BRACKET_SCAN_BYTES))
        .max(offset.saturating_add(1))
        .min(document.len());
    if scan_start >= scan_end || offset < scan_start || offset >= scan_end {
        return None;
    }
    let slice = document.slice(scan_start..scan_end).ok()?;
    let bytes: &[u8] = &slice;
    let local = offset - scan_start;
    if matches!(byte, b'(' | b'[' | b'{') {
        let mut depth = 1usize;
        let mut index = local.saturating_add(1);
        while index < bytes.len() {
            let current = bytes[index];
            if current == byte {
                depth = depth.saturating_add(1);
            } else if brackets_match(byte, current) {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((offset, scan_start + index));
                }
            }
            index += 1;
        }
    } else {
        let mut depth = 1usize;
        let mut index = local;
        while index > 0 {
            index -= 1;
            let current = bytes[index];
            if current == byte {
                depth = depth.saturating_add(1);
            } else if brackets_match(current, byte) {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((scan_start + index, offset));
                }
            }
        }
    }
    None
}

impl FerriteApp {
    /// Draws and drives the editor view for the active tab.
    pub(crate) fn show_editor_view(&mut self, ui: &mut egui::Ui) {
        let view_id = editor_view_id();
        self.show_editor_view_at(ui, self.active, view_id);
    }

    /// Draws and drives the side-by-side split editor, or falls back to the
    /// normal single view when split state is stale.
    pub(crate) fn show_split_views(&mut self, ui: &mut egui::Ui) {
        let Some(split) = self.split_view.clone() else {
            self.show_editor_view(ui);
            return;
        };
        let (Some(left_index), Some(right_index)) =
            (self.tab_index(split.left), self.tab_index(split.right))
        else {
            self.show_editor_view(ui);
            return;
        };
        let available = ui.available_size();
        let gap = 1.0;
        let left_width = ((available.x - gap) * 0.5).max(1.0);
        let right_width = (available.x - left_width - gap).max(1.0);
        let palette = self.palette;
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                vec2(left_width, available.y),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.show_editor_view_at(ui, left_index, editor_view_id());
                },
            );
            let (separator, _) = ui.allocate_exact_size(vec2(gap, available.y), Sense::hover());
            ui.painter().rect_filled(separator, 0.0, palette.separator);
            ui.allocate_ui_with_layout(
                vec2(right_width, available.y),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    let header_height = 22.0;
                    let mut selected: Option<u64> = None;
                    let mut close_split = false;
                    ui.allocate_ui_with_layout(
                        vec2(right_width, header_height),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add_space(6.0);
                            let right_name = self
                                .tabs
                                .iter()
                                .find(|tab| tab.id == split.right)
                                .map(|tab| tab.display_name.clone())
                                .unwrap_or_default();
                            egui::ComboBox::from_id_salt("ferrite_split_right_tab")
                                .selected_text(right_name)
                                .width((right_width - 70.0).max(80.0))
                                .show_ui(ui, |ui| {
                                    for tab in &self.tabs {
                                        if ui
                                            .selectable_label(
                                                tab.id == split.right,
                                                &tab.display_name,
                                            )
                                            .clicked()
                                        {
                                            selected = Some(tab.id);
                                        }
                                    }
                                });
                            if ui.small_button("✕").on_hover_text("关闭拆分视图").clicked()
                            {
                                close_split = true;
                            }
                        },
                    );
                    if let Some(id) = selected {
                        if let Some(index) = self.tab_index(id) {
                            self.active = index;
                        }
                        if let Some(state) = self.split_view.as_mut() {
                            state.right = id;
                            state.focus_right = true;
                        }
                    }
                    if close_split {
                        self.split_view = None;
                    }
                    self.show_editor_view_at(ui, right_index, split_view_id());
                },
            );
        });
    }

    /// Draws and drives one editor pane for the tab at `tab_index`.
    fn show_editor_view_at(&mut self, ui: &mut egui::Ui, tab_index: usize, view_id: egui::Id) {
        if self
            .tabs
            .get(tab_index)
            .is_some_and(|tab| tab.binary.is_some())
        {
            self.show_binary_view_at(ui, tab_index, view_id);
            return;
        }
        let palette = self.palette;
        let tab_width = self.config.tab_width.max(1);
        let show_line_numbers = self.config.show_line_numbers;
        let highlight_enabled = self.config.syntax_highlighting;
        let highlight_limit = self.config.highlight_limit_bytes;
        // Folding scans the whole document; large-file mode skips it so a
        // multi-hundred-megabyte file never pays for a full text pass.
        let folding_limit = self
            .config
            .large_file_threshold_bytes
            .min(crate::folding::FOLD_LIMIT_BYTES);
        let word_wrap = self.config.word_wrap;
        let show_whitespace = self.config.show_whitespace;
        let highlight_current_line = self.config.highlight_current_line;
        let show_indent_guides = self.config.show_indent_guides;
        let column_mode = self.column_mode;
        // Quote auto-closing follows the active language's string delimiters,
        // so plain text and markup do not sprout paired quotes.
        let active_language_id = self
            .tabs
            .get(tab_index)
            .map(|tab| tab.language_id.clone())
            .unwrap_or_default();
        let quote_policy = match self.registry.find(&active_language_id) {
            Some(language) => {
                let delimiters = &language.definition().string_delimiters;
                (
                    delimiters.iter().any(|delimiter| delimiter == "\""),
                    delimiters.iter().any(|delimiter| delimiter == "'"),
                )
            }
            None => (false, false),
        };
        let auto_close = self.config.auto_close_brackets;
        let auto_close_quotes = if auto_close {
            quote_policy
        } else {
            (false, false)
        };

        let (allocated, painter) = ui.allocate_painter(ui.available_size(), Sense::hover());
        let rect = allocated.rect;
        painter.rect_filled(rect, 0.0, palette.bg);
        if rect.width() <= 2.0 || rect.height() <= 2.0 {
            return;
        }
        // Interact under the stable editor id so keyboard focus survives
        // across frames (egui drops focus for ids not registered as widgets).
        let response = ui.interact(rect, view_id, Sense::click_and_drag());

        if self.tabs.get(tab_index).is_none() {
            let center = rect.center();
            painter.text(
                center - vec2(0.0, 16.0),
                Align2::CENTER_CENTER,
                "Ferrite",
                FontId::proportional(28.0),
                palette.fg,
            );
            painter.text(
                center + vec2(0.0, 18.0),
                Align2::CENTER_CENTER,
                "Ctrl+N 新建文件 · Ctrl+O 打开文件 · Ctrl+Shift+P 命令面板",
                FontId::proportional(15.0),
                palette.fg.gamma_multiply(0.7),
            );
            return;
        }

        let pointer = ui.input(|i| i.pointer.interact_pos());
        // `Response::hovered` already accounts for floating windows and popups
        // painted above the editor, so clicks on them never move the caret.
        let hovered = response.hovered();
        let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
        let press_pos = if primary_pressed && hovered {
            pointer.filter(|p| rect.contains(*p))
        } else {
            None
        };
        if press_pos.is_some() {
            ui.ctx().memory_mut(|m| m.request_focus(view_id));
        }
        let focused = ui.ctx().memory(|m| m.has_focus(view_id)) || press_pos.is_some();
        if focused {
            ui.ctx().memory_mut(|m| {
                m.set_focus_lock_filter(
                    view_id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                );
            });
        }
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }

        // Ctrl + wheel zooms the editor font.
        if hovered {
            let (scroll, ctrl) =
                ui.input(|i| (i.raw_scroll_delta, i.modifiers.ctrl || i.modifiers.command));
            if ctrl && scroll.y != 0.0 {
                let next =
                    (self.config.font_size + scroll.y.signum()).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
                if (next - self.config.font_size).abs() > f32::EPSILON {
                    self.config.font_size = next;
                    self.status_message = format!("字体大小：{next:.0}");
                    self.save_config();
                    ui.ctx().request_repaint();
                    return;
                }
            }
        }

        let font_id = FontId::monospace(self.config.font_size);
        let number_font = crate::fonts::line_number_font(self.config.font_size);
        let (space_w, row_height, number_digit_w) = ui.ctx().fonts(|fonts| {
            (
                fonts.glyph_width(&font_id, ' '),
                fonts.row_height(&font_id),
                fonts.glyph_width(&number_font, '0'),
            )
        });
        let space_w = space_w.max(1.0);
        // Line height must accommodate the CJK fallback face too. Otherwise
        // rows containing Chinese would be taller than ASCII rows (or crowd
        // neighbouring lines), making plain-text logs look ragged, unlike the
        // uniform row grid in VS Code and Notepad++.
        let cjk_row_height = ui.ctx().fonts(|fonts| {
            fonts
                .layout_no_wrap("中".to_owned(), font_id.clone(), palette.fg)
                .size()
                .y
        });
        let row_height = row_height.max(1.0).max(cjk_row_height);
        let number_digit_w = number_digit_w.max(1.0);
        // In no-wrap mode the bottom strip is reserved for the horizontal
        // scrollbar (like Notepad++) so the bar never covers the last line.
        let content_bottom = if word_wrap {
            rect.bottom()
        } else {
            (rect.bottom() - HSCROLLBAR_HEIGHT).max(rect.top() + row_height)
        };
        let scroll_viewport = Rect::from_min_max(rect.min, pos2(rect.max.x, content_bottom));

        let Some(tab) = self.tabs.get_mut(tab_index) else {
            return;
        };
        if tab_index == self.active && std::mem::take(&mut self.focus_editor) {
            ui.ctx().memory_mut(|m| m.request_focus(view_id));
        }
        let mut status: Option<String> = None;

        let line_count = tab.editor.document().line_count().max(1);
        if tab.scroll_line >= line_count {
            tab.scroll_line = line_count.saturating_sub(1);
            tab.scroll_frac = 0.0;
        }
        if word_wrap {
            tab.scroll_frac = 0.0;
        }
        let visible_rows = (((content_bottom - rect.top()) / row_height).floor() as usize).max(1);

        // Mouse wheel scrolling. A horizontal wheel scrolls sideways; in
        // no-wrap mode Shift+wheel does too, matching VS Code and Notepad++.
        if hovered {
            let (delta, shift) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.shift));
            let shift_wheel = !word_wrap && shift && delta.x == 0.0 && delta.y != 0.0;
            if delta.y != 0.0 && !shift_wheel {
                scroll_by_pixels(tab, -delta.y, row_height, line_count);
                if word_wrap {
                    tab.scroll_frac = 0.0;
                }
            }
            if !word_wrap {
                let horizontal = if shift_wheel { delta.y } else { delta.x };
                if horizontal != 0.0 {
                    tab.scroll_x = (tab.scroll_x - horizontal).max(0.0);
                }
            }
            if delta != egui::Vec2::ZERO {
                ui.ctx().request_repaint();
            }
        }

        // Vertical scrollbar on the right edge: clicking or dragging the
        // thumb scrolls, clicking the track jumps the thumb under the cursor.
        let scrollbar = editor_scrollbar(tab, scroll_viewport, visible_rows, line_count, word_wrap);
        let pointer_over_scrollbar =
            scrollbar.is_some_and(|bar| pointer.is_some_and(|pos| bar.track.contains(pos)));
        let scrollbar_hovered = hovered && pointer_over_scrollbar;
        let primary_down = ui.input(|i| i.pointer.primary_down());
        if let Some(bar) = scrollbar {
            if let Some(pos) = press_pos.filter(|pos| bar.track.contains(*pos)) {
                let grab = if bar.thumb.contains(pos) {
                    pos.y - bar.thumb.top()
                } else {
                    // Keep the thumb centred under the pointer, then continue
                    // dragging from there so a track click doubles as a jump.
                    bar.thumb.height() * 0.5
                };
                self.scrollbar_drag = Some((view_id, grab));
            }
            if primary_down {
                if let (Some((drag_view, grab)), Some(pos)) = (self.scrollbar_drag, pointer) {
                    if drag_view == view_id {
                        let travel = bar.travel();
                        let progress = if travel > 0.0 {
                            ((pos.y - grab - bar.inner_top) / travel).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let target_row = progress * bar.max_offset_rows;
                        let current_row = scroll_top_row(tab, word_wrap, line_count);
                        let delta = (target_row - current_row) * row_height;
                        if delta != 0.0 {
                            scroll_by_pixels(tab, delta, row_height, line_count);
                            if word_wrap {
                                tab.scroll_frac = 0.0;
                            }
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
        }
        if !primary_down {
            self.scrollbar_drag = None;
            self.hscrollbar_drag = None;
        }
        let dragging_vscroll = self
            .scrollbar_drag
            .is_some_and(|(drag_view, _)| drag_view == view_id);
        if dragging_vscroll {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if scrollbar_hovered {
            ui.ctx().set_cursor_icon(CursorIcon::Default);
        }
        // Presses on the scrollbar must never place the caret or start a
        // selection in the text underneath it.
        let press_pos = press_pos.filter(|_| !pointer_over_scrollbar);

        // Keyboard editing and navigation.
        if focused && press_pos.is_none() {
            let events = ui.input(|i| i.events.clone());
            let page_rows = tab.visible_rows.max(1);
            for event in &events {
                match event {
                    egui::Event::Text(text) if !text.is_empty() => {
                        if tab.column.is_some() {
                            record_edit(column::insert_text(tab, text), &mut status);
                        } else {
                            apply_text_event(tab, text, auto_close, auto_close_quotes, &mut status);
                        }
                        tab.reveal_caret = true;
                    }
                    egui::Event::Paste(text) if !text.is_empty() => {
                        tab.pending_clipboard = Some(text.clone());
                        if tab.column.is_some() {
                            if text.contains('\n') {
                                record_edit(column::delete_selection(tab), &mut status);
                                record_edit(tab.editor.paste_text(text), &mut status);
                            } else {
                                record_edit(column::insert_text(tab, text), &mut status);
                            }
                        } else {
                            record_edit(tab.editor.paste_text(text), &mut status);
                        }
                        tab.reveal_caret = true;
                    }
                    egui::Event::Copy => {
                        if tab.column.is_some() {
                            let text = column::copy_text(tab);
                            if !text.is_empty() {
                                tab.pending_clipboard = Some(text.clone());
                                ui.ctx().copy_text(text);
                            }
                        } else if let Some(selected) = tab.editor.selected_text() {
                            if !selected.is_empty() {
                                tab.pending_clipboard = Some(selected.clone());
                                ui.ctx().copy_text(selected);
                            }
                        }
                    }
                    egui::Event::Cut => {
                        if tab.column.is_some() {
                            let text = column::copy_text(tab);
                            if !text.is_empty() {
                                tab.pending_clipboard = Some(text.clone());
                                ui.ctx().copy_text(text);
                                record_edit(column::delete_selection(tab), &mut status);
                                tab.reveal_caret = true;
                            }
                        } else if let Some(selected) = tab.editor.selected_text() {
                            if !selected.is_empty() {
                                tab.pending_clipboard = Some(selected.clone());
                                ui.ctx().copy_text(selected);
                                record_edit(tab.editor.backspace(), &mut status);
                                tab.reveal_caret = true;
                            }
                        }
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        let navigation_key = matches!(
                            key,
                            Key::ArrowLeft
                                | Key::ArrowRight
                                | Key::ArrowUp
                                | Key::ArrowDown
                                | Key::Home
                                | Key::End
                        );
                        if *key == Key::Escape
                            && !modifiers.shift
                            && !modifiers.ctrl
                            && !modifiers.alt
                            && tab.editor.has_multiple_selections()
                        {
                            tab.editor.clear_extra_selections();
                            status = Some("已取消多光标".to_owned());
                            continue;
                        }
                        if tab.column.is_some() {
                            if *key == Key::Escape {
                                tab.column = None;
                                continue;
                            }
                            if navigation_key {
                                if modifiers.alt || column_mode {
                                    if column::move_head(tab, *key, &mut status) {
                                        tab.reveal_caret = true;
                                    }
                                    continue;
                                }
                                // Plain arrows leave column mode and move the
                                // caret normally from its current position.
                                tab.column = None;
                            } else {
                                let handled = match key {
                                    Key::Enter => {
                                        record_edit(column::insert_text(tab, "\n"), &mut status);
                                        true
                                    }
                                    Key::Tab if !modifiers.shift => {
                                        record_edit(column::insert_text(tab, "\t"), &mut status);
                                        true
                                    }
                                    Key::Backspace => {
                                        record_edit(column::backspace(tab), &mut status);
                                        true
                                    }
                                    Key::Delete => {
                                        record_edit(column::delete_forward(tab), &mut status);
                                        true
                                    }
                                    _ => false,
                                };
                                if handled {
                                    tab.reveal_caret = true;
                                    continue;
                                }
                            }
                        }
                        if modifiers.alt {
                            continue;
                        }
                        let mod_held = modifiers.ctrl || modifiers.command;
                        let delete_key = matches!(key, Key::Backspace | Key::Delete);
                        if mod_held && !navigation_key && !delete_key {
                            continue;
                        }
                        let before_col = tab
                            .editor
                            .document()
                            .line_col(tab.editor.caret())
                            .map(|(_, col)| col)
                            .unwrap_or(0);
                        if handle_editor_key(tab, *key, *modifiers, page_rows, &mut status) {
                            // Arrow and page keys skip folded blocks instead of
                            // dropping the caret into hidden text; any other
                            // way of entering hidden text (find, go-to-line)
                            // unfolds the enclosing block before layout.
                            if tab.folding.is_hidden(tab.editor.caret_line_col().0)
                                && !modifiers.shift
                            {
                                let hidden = tab.editor.caret_line_col().0;
                                if matches!(key, Key::ArrowDown | Key::PageDown) {
                                    let target = tab.folding.next_visible(hidden, line_count);
                                    if let Ok(offset) =
                                        tab.editor.document().offset_at_line_col(target, before_col)
                                    {
                                        record_caret(
                                            tab.editor.set_caret(offset),
                                            "无法移动光标",
                                            &mut status,
                                        );
                                    }
                                } else if matches!(key, Key::ArrowUp | Key::PageUp) {
                                    if let Some(block) = tab.folding.hidden_block(hidden) {
                                        let target = block.start.saturating_sub(1);
                                        if let Ok(offset) = tab
                                            .editor
                                            .document()
                                            .offset_at_line_col(target, before_col)
                                        {
                                            record_caret(
                                                tab.editor.set_caret(offset),
                                                "无法移动光标",
                                                &mut status,
                                            );
                                        }
                                    }
                                }
                            }
                            if tab.folding.is_hidden(tab.editor.caret_line_col().0) {
                                let hidden = tab.editor.caret_line_col().0;
                                tab.folding.unfold_enclosing(hidden);
                            }
                            tab.reveal_caret = true;
                        }
                    }
                    _ => {}
                }
            }
        }

        tab.sync_highlight();
        let folding_language = self.registry.find(&tab.language_id);
        let markdown_language = folding_language
            .is_some_and(|language| language.definition().flavor == LanguageFlavor::Markdown);
        tab.sync_folding(folding_language, folding_limit);
        let caret_line_synced = tab.editor.caret_line_col().0;
        if tab.folding.is_hidden(caret_line_synced) {
            tab.folding.unfold_enclosing(caret_line_synced);
        }

        let digits = line_count.to_string().len().max(1);
        let numbers_width = if show_line_numbers {
            digits as f32 * number_digit_w + GUTTER_RIGHT_PADDING
        } else {
            0.0
        };
        let fold_left = rect.left() + BOOKMARK_WIDTH + numbers_width;
        let gutter_width = BOOKMARK_WIDTH + numbers_width + FOLD_WIDTH;
        let gutter_right = rect.left() + gutter_width;
        let text_left_base = gutter_right + TEXT_LEFT_PADDING;
        let last_line = line_count.saturating_sub(1);

        // Reveal the caret vertically before deciding which lines to lay out.
        let reveal = tab.reveal_caret;
        tab.reveal_caret = false;
        if reveal {
            let caret_line = tab.editor.caret_line_col().0;
            let caret_ordinal = tab.folding.visible_ordinal(caret_line);
            let scroll_ordinal = tab.folding.visible_ordinal(tab.scroll_line.min(last_line));
            if caret_ordinal < scroll_ordinal {
                tab.scroll_line = caret_line;
                tab.scroll_frac = 0.0;
            } else if caret_ordinal >= scroll_ordinal.saturating_add(visible_rows) {
                let target_ordinal = caret_ordinal.saturating_add(1).saturating_sub(visible_rows);
                tab.scroll_line = tab.folding.line_at_ordinal(target_ordinal, line_count);
                tab.scroll_frac = 0.0;
            }
        }

        let mut first = tab.scroll_line.min(last_line);
        if let Some(block) = tab.folding.hidden_block(first) {
            first = block.start.saturating_sub(1);
        }
        first = tab.folding.next_visible(first, line_count);
        if first > last_line {
            first = first.min(last_line);
        }
        let rows_to_draw = (((content_bottom - rect.top()) / row_height).ceil() as usize).max(1);
        let scroll_frac = if word_wrap { 0.0 } else { tab.scroll_frac };
        tab.scroll_line = first;
        tab.visible_rows = visible_rows;

        let document_len = tab.editor.document().len();
        let highlight_on = highlight_enabled && (document_len as u64) <= highlight_limit;
        let language = if highlight_on {
            self.registry.find(&tab.language_id)
        } else {
            None
        };
        // Rich Markdown projection keeps the caret line in raw form and hides
        // markup on every other line, so the cache keys it by caret line.
        let rich_caret = (self.config.markdown_rich && highlight_on && markdown_language)
            .then(|| tab.editor.caret_line_col().0);
        // Collect the visible document lines for the viewport. Folded blocks
        // are skipped, so a collapsed subtree never expands into layouts.
        let wanted = rows_to_draw.saturating_add(4).min(MAX_LAYOUTS);
        let mut visible_lines: Vec<usize> = Vec::with_capacity(wanted.min(256));
        let mut cursor = first;
        while cursor <= last_line && visible_lines.len() < wanted {
            visible_lines.push(cursor);
            let next = cursor.saturating_add(1);
            if next > last_line {
                break;
            }
            let advanced = tab.folding.next_visible(next, line_count);
            if advanced <= cursor {
                break;
            }
            cursor = advanced;
        }
        tab.highlight.prepare_lines(
            tab.editor.document(),
            language,
            tab_width,
            show_whitespace,
            &visible_lines,
            rich_caret,
        );

        // Lay out visible lines. With soft wrap a single logical line may
        // occupy several rows, so stop once the viewport is filled. A strip
        // at the right edge is kept clear of the overlay scrollbar so the last
        // characters of a line never sit underneath it.
        let bar_reserve = SCROLLBAR_WIDTH;
        let wrap_width = (rect.width() - gutter_width - TEXT_LEFT_PADDING * 2.0 - bar_reserve)
            .max(space_w * 8.0);
        let wrap_arg = word_wrap.then_some(wrap_width);
        let mut layouts: Vec<LineLayout> = Vec::with_capacity(visible_lines.len().min(256));
        let mut y = rect.top() - scroll_frac * row_height;
        let mut max_width = 0.0f32;
        for &line in &visible_lines {
            let Some(display_line) = tab.highlight.line(line) else {
                continue;
            };
            let job = build_line_job(&palette, display_line, &font_id, wrap_arg);
            let galley = ui.ctx().fonts(|fonts| fonts.layout_job(job));
            let height = galley.size().y.max(row_height);
            if !layouts.is_empty() && y + height > content_bottom + row_height {
                break;
            }
            max_width = max_width.max(galley.size().x);
            layouts.push(LineLayout {
                line,
                top: y,
                height,
                galley,
            });
            y += height;
            if layouts.len() >= MAX_LAYOUTS {
                break;
            }
        }

        // Update scroll bounds, then reveal the caret horizontally.
        tab.content_width = if word_wrap { wrap_width } else { max_width };
        let text_viewport_width = (rect.width() - gutter_width).max(1.0);
        let content_width = if word_wrap {
            wrap_width
        } else {
            max_width + TEXT_LEFT_PADDING * 2.0 + bar_reserve
        };
        let max_scroll_x = if word_wrap {
            0.0
        } else {
            (content_width - text_viewport_width).max(0.0)
        };
        tab.scroll_x = if word_wrap {
            0.0
        } else {
            tab.scroll_x.clamp(0.0, max_scroll_x)
        };
        if reveal && !word_wrap {
            let caret_line = tab.editor.caret_line_col().0;
            let caret = tab.editor.caret();
            let line_start = tab
                .editor
                .document()
                .line_content_range(caret_line)
                .map(|range| range.start)
                .unwrap_or(0);
            let within = caret.saturating_sub(line_start);
            if let Some(line) = tab.highlight.line(caret_line) {
                let disp = orig_to_display(line, within, tab_width);
                // Measure against the shaped galley rather than summing glyph
                // advances: fallback CJK fonts and kerning can differ from the
                // laid-out width, which made horizontal reveal drift.
                let caret_x = layouts
                    .iter()
                    .find(|layout| layout.line == caret_line)
                    .map(|layout| {
                        let char_idx = bytes_to_chars(layout.galley.text(), disp);
                        layout.galley.pos_from_ccursor(CCursor::new(char_idx)).min.x
                    })
                    .unwrap_or(0.0);
                let view_width = (wrap_width - space_w).max(space_w);
                let mut scroll_x = tab.scroll_x;
                if caret_x < scroll_x {
                    scroll_x = caret_x;
                } else if caret_x > scroll_x + view_width {
                    scroll_x = caret_x - view_width;
                }
                tab.scroll_x = scroll_x.clamp(0.0, max_scroll_x);
            }
        }

        // Horizontal scrollbar along the bottom of the text area. It appears
        // only when word wrap is off and the visible lines are wider than the
        // viewport, and like VS Code / Notepad++ it can be dragged or clicked
        // to pan long lines directly.
        let hscroll_area = Rect::from_min_max(
            pos2(gutter_right, content_bottom),
            pos2(
                (rect.right() - SCROLLBAR_WIDTH).max(gutter_right),
                rect.bottom(),
            ),
        );
        let hscrollbar_active =
            !word_wrap && max_scroll_x > 0.5 && hscroll_area.width() > SCROLLBAR_MARGIN * 2.0;
        let pointer_over_hscrollbar =
            hscrollbar_active && pointer.is_some_and(|pos| hscroll_area.contains(pos));
        if hscrollbar_active {
            if let (Some(bar), Some(pos)) = (
                horizontal_scrollbar_geometry(
                    hscroll_area,
                    content_width,
                    text_viewport_width,
                    max_scroll_x,
                    tab.scroll_x,
                ),
                press_pos,
            ) {
                if bar.track.contains(pos) {
                    let grab = if bar.thumb.contains(pos) {
                        pos.x - bar.thumb.left()
                    } else {
                        bar.thumb.width() * 0.5
                    };
                    self.hscrollbar_drag = Some((view_id, grab));
                }
            }
            if primary_down {
                if let Some((drag_view, grab)) = self.hscrollbar_drag {
                    if drag_view == view_id {
                        if let (Some(pos), Some(bar)) = (
                            pointer,
                            horizontal_scrollbar_geometry(
                                hscroll_area,
                                content_width,
                                text_viewport_width,
                                max_scroll_x,
                                tab.scroll_x,
                            ),
                        ) {
                            let travel = bar.travel();
                            let progress = if travel > 0.0 {
                                ((pos.x - grab - bar.inner_left) / travel).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            tab.scroll_x = progress * bar.max_offset;
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
        }
        if self
            .hscrollbar_drag
            .is_some_and(|(drag_view, _)| drag_view == view_id)
            && primary_down
        {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if pointer_over_hscrollbar {
            ui.ctx().set_cursor_icon(CursorIcon::Default);
        }

        let scroll_x = tab.scroll_x;
        let text_x = text_left_base - scroll_x;
        // Presses on the horizontal scrollbar pan the view instead of placing
        // the caret or starting a text selection underneath it.
        let press_pos = press_pos.filter(|_| !pointer_over_hscrollbar);
        if hovered {
            if let Some(pos) = pointer {
                if pos.x >= fold_left && pos.x < gutter_right {
                    if let Some(layout) = layout_at_y(&layouts, pos.y) {
                        if tab.fold_region(layout.line).is_some() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                    }
                }
            }
        }

        // Right-click caret placement follows Notepad++ / Scintilla: keep an
        // existing selection when right-clicking inside it so Copy/Cut act on
        // it, otherwise move the caret to the clicked position before the
        // context menu opens. Clicking the gutter moves the caret to that line.
        if hovered
            && !pointer_over_scrollbar
            && !pointer_over_hscrollbar
            && ui.input(|i| i.pointer.secondary_pressed())
        {
            if let Some(pos) = pointer.filter(|p| rect.contains(*p)) {
                ui.ctx().memory_mut(|m| m.request_focus(view_id));
                crate::panels::open_editor_context_menu(ui.ctx(), pos);
                if pos.x >= gutter_right {
                    let keep_selection = if let Some(selection) = tab.column {
                        column_point_at_pos(tab, &layouts, text_x, tab_width, pos).is_some_and(
                            |point| {
                                let bounds = selection.bounds();
                                point.line >= bounds.line_start
                                    && point.line <= bounds.line_end
                                    && point.col >= bounds.col_start
                                    && point.col <= bounds.col_end
                            },
                        )
                    } else {
                        offset_at_pos(tab, &layouts, text_x, tab_width, pos).is_some_and(|offset| {
                            let selection = tab.editor.selection();
                            offset >= selection.start() && offset <= selection.end()
                        })
                    };
                    if !keep_selection {
                        tab.column = None;
                        let offset =
                            offset_at_pos(tab, &layouts, text_x, tab_width, pos).or_else(|| {
                                // Right-clicking below the last line moves the caret
                                // to the end of that line, as Scintilla does.
                                layouts.last().and_then(|last| {
                                    tab.editor
                                        .document()
                                        .line_content_range(last.line)
                                        .map(|range| range.end)
                                        .ok()
                                })
                            });
                        if let Some(offset) = offset {
                            record_caret(tab.editor.set_caret(offset), "无法移动光标", &mut status);
                        }
                    }
                } else if let Some(layout) = layout_at_y(&layouts, pos.y) {
                    if let Ok(range) = tab.editor.document().line_content_range(layout.line) {
                        record_caret(
                            tab.editor.set_caret(range.start),
                            "无法移动光标",
                            &mut status,
                        );
                    }
                }
            }
        }

        // Pointer selection: double-click word, click to place caret, drag to
        // extend, Alt+drag (or a drag in column mode) for rectangular blocks,
        // click the ribbon to toggle a bookmark, gutter to select lines.
        if response.double_clicked() && !pointer_over_scrollbar && !pointer_over_hscrollbar {
            tab.column = None;
            self.drag_column = None;
            if let Some(pos) = pointer {
                if let Some(offset) = offset_at_pos(tab, &layouts, text_x, tab_width, pos) {
                    if let Some((start, end)) = word_bounds_at(tab, offset) {
                        if let Err(err) = tab.editor.select_range(start..end) {
                            status = Some(format!("无法选中文档：{}（{}）", err, err.code()));
                        }
                    }
                }
            }
            self.drag_anchor = None;
        } else if let Some(pos) = press_pos {
            if pos.x < rect.left() + BOOKMARK_WIDTH {
                tab.column = None;
                if let Some(layout) = layout_at_y(&layouts, pos.y) {
                    let line = layout.line;
                    tab.toggle_bookmark(line);
                }
                self.drag_anchor = None;
                self.drag_column = None;
            } else if show_line_numbers && pos.x < fold_left {
                tab.column = None;
                if let Some(layout) = layout_at_y(&layouts, pos.y) {
                    if let Some(range) = tab.editor.document().line_full_range(layout.line) {
                        if let Err(err) = tab.editor.select_range(range) {
                            status = Some(format!("无法选中文档：{}（{}）", err, err.code()));
                        }
                    }
                }
                self.drag_anchor = None;
                self.drag_column = None;
            } else if pos.x < gutter_right {
                // Clicking a fold box toggles that block.
                tab.column = None;
                if let Some(layout) = layout_at_y(&layouts, pos.y) {
                    match tab.toggle_fold(layout.line) {
                        Ok(true) => {}
                        Ok(false) => {}
                        Err(err) => {
                            status = Some(format!("折叠失败：{}（{}）", err, err.code()));
                        }
                    }
                }
                self.drag_anchor = None;
                self.drag_column = None;
            } else {
                let alt = ui.input(|i| i.modifiers.alt);
                let column_drag = alt || column_mode;
                if column_drag {
                    if let Some(point) = column_point_at_pos(tab, &layouts, text_x, tab_width, pos)
                    {
                        tab.column = Some(ColumnSelection::new(point, point));
                        if let Some(offset) = column::line_byte_at_col(tab, point.line, point.col) {
                            record_caret(tab.editor.set_caret(offset), "无法移动光标", &mut status);
                        }
                        self.drag_column = Some(point);
                    }
                    self.drag_anchor = None;
                } else if let Some(offset) = offset_at_pos(tab, &layouts, text_x, tab_width, pos) {
                    tab.column = None;
                    self.drag_column = None;
                    let shift = ui.input(|i| i.modifiers.shift);
                    if shift {
                        let anchor = tab.editor.selection().anchor;
                        record_caret(
                            tab.editor.set_selection(anchor, offset),
                            "无法设置选区",
                            &mut status,
                        );
                    } else {
                        match tab.editor.set_caret(offset) {
                            Ok(()) => self.drag_anchor = Some(offset),
                            Err(err) => {
                                status = Some(format!("无法移动光标：{}（{}）", err, err.code()));
                            }
                        }
                    }
                }
            }
        }
        if focused && press_pos.is_none() {
            let primary_down = ui.input(|i| i.pointer.primary_down());
            if let Some(anchor) = self.drag_column {
                if primary_down {
                    if let Some(pos) = pointer {
                        let clamped = pos2(
                            pos.x.max(text_left_base),
                            pos.y.clamp(rect.top(), rect.bottom() - 1.0),
                        );
                        if let Some(point) =
                            column_point_at_pos(tab, &layouts, text_x, tab_width, clamped)
                        {
                            tab.column = Some(ColumnSelection::new(anchor, point));
                            if let Some(offset) =
                                column::line_byte_at_col(tab, point.line, point.col)
                            {
                                record_caret(
                                    tab.editor.set_caret(offset),
                                    "无法移动光标",
                                    &mut status,
                                );
                            }
                        }
                    }
                } else {
                    self.drag_column = None;
                }
            }
            if let Some(anchor) = self.drag_anchor {
                if primary_down {
                    if let Some(pos) = pointer {
                        let clamped = pos2(
                            pos.x.max(text_left_base),
                            pos.y.clamp(rect.top(), rect.bottom() - 1.0),
                        );
                        if let Some(offset) =
                            offset_at_pos(tab, &layouts, text_x, tab_width, clamped)
                        {
                            let selection = tab.editor.selection();
                            if selection.anchor != anchor || selection.head != offset {
                                record_caret(
                                    tab.editor.set_selection(anchor, offset),
                                    "无法设置选区",
                                    &mut status,
                                );
                            }
                        }
                    }
                } else {
                    self.drag_anchor = None;
                }
            }
        } else if !primary_pressed {
            self.drag_anchor = None;
            self.drag_column = None;
        }

        // VS Code / Notepad++ style edge auto-scroll while dragging a
        // selection: holding the pointer near or beyond any edge of the text
        // keeps scrolling the viewport, so a selection can extend far past the
        // visible area both horizontally (no-wrap long lines) and vertically.
        // The selection head is refreshed on the next frame against the newly
        // scrolled layouts.
        let dragging_selection = self.drag_anchor.is_some() || self.drag_column.is_some();
        if dragging_selection && primary_down {
            if let Some(pos) = ui.input(|i| i.pointer.latest_pos().or(i.pointer.interact_pos())) {
                let (dx, dy) = drag_autoscroll_delta(pos, scroll_viewport);
                let before_line = tab.scroll_line;
                let before_frac = tab.scroll_frac;
                let before_x = tab.scroll_x;
                if dx != 0.0 && !word_wrap {
                    tab.scroll_x = (tab.scroll_x + dx).clamp(0.0, max_scroll_x);
                }
                if dy != 0.0 {
                    scroll_by_pixels(tab, dy, row_height, line_count);
                    if word_wrap {
                        tab.scroll_frac = 0.0;
                    }
                }
                if tab.scroll_x != before_x
                    || tab.scroll_line != before_line
                    || (tab.scroll_frac - before_frac).abs() > f32::EPSILON
                {
                    ui.ctx().request_repaint();
                }
            }
        }

        tab.sync_smart_highlight();
        let document = tab.editor.document();
        let all_selections = tab.editor.selections();
        let caret_line = tab.editor.caret_line_col().0;
        let bracket_pair = if focused { matching_bracket(tab) } else { None };
        let match_ranges: &[Range<usize>] = if tab_index == self.active {
            &self.match_cache.ranges
        } else {
            &[]
        };
        let smart_ranges: &[Range<usize>] = &tab.smart_highlight_ranges;
        let marked_ranges: &[Range<usize>] = tab.marks();
        let column_selection = tab.column;

        let caret_visible = {
            let (now, active) =
                ui.input(|i| (i.time, !i.events.is_empty() || i.pointer.any_down()));
            !focused || active || (now.rem_euclid(1.0) < 0.62)
        };
        if focused {
            let phase = ui.input(|i| i.time).rem_euclid(1.0);
            let wait = if phase < 0.62 {
                0.62 - phase
            } else {
                1.0 - phase
            };
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f32(wait.clamp(0.05, 0.5) as f32));
        }

        let text_rect = Rect::from_min_max(
            pos2(gutter_right, rect.top()),
            pos2(rect.max.x, content_bottom),
        );
        let painter_text = painter.with_clip_rect(text_rect);
        let painter_gutter = painter.with_clip_rect(Rect::from_min_max(
            rect.min,
            pos2(gutter_right, content_bottom),
        ));
        let smart_accent = palette.accent;
        let smart_highlight_bg = Color32::from_rgba_unmultiplied(
            smart_accent.r(),
            smart_accent.g(),
            smart_accent.b(),
            58,
        );

        // Gutter background.
        painter.rect_filled(
            Rect::from_min_max(rect.min, pos2(gutter_right, rect.max.y)),
            0.0,
            palette.gutter_bg,
        );

        // Per-line decorations and text.
        for layout in &layouts {
            let line = layout.line;
            let top = layout.top;
            let height = layout.height;
            if top > rect.bottom() || top + height < rect.top() {
                continue;
            }
            let Some(display_line) = tab.highlight.line(line) else {
                continue;
            };
            let Ok(content) = document.line_content_range(line) else {
                continue;
            };
            let line_start = content.start;
            let line_end = content.end;
            let line_len = line_end.saturating_sub(line_start);
            let galley = &layout.galley;
            let galley_text = galley.text();

            if highlight_current_line && line == caret_line {
                painter_text.rect_filled(
                    Rect::from_min_max(pos2(gutter_right, top), pos2(rect.right(), top + height)),
                    0.0,
                    palette.current_line,
                );
            }

            if let Some(rich) = &display_line.rich {
                if rich.code_block {
                    painter_text.rect_filled(
                        Rect::from_min_max(
                            pos2(text_x - 4.0, top),
                            pos2(rect.right(), top + height),
                        ),
                        3.0,
                        palette.code_bg,
                    );
                }
                if rich.quote {
                    painter_text.rect_filled(
                        Rect::from_min_max(
                            pos2(text_x - 7.0, top + 1.0),
                            pos2(text_x - 4.0, (top + height - 1.0).max(top + 2.0)),
                        ),
                        1.0,
                        palette.quote_bar,
                    );
                }
            }

            if show_indent_guides && display_line.rich.is_none() {
                let indent = leading_indent_columns(&display_line.text, tab_width);
                let levels = (indent / tab_width).min(MAX_GUIDES);
                let guide_bottom = top + height.min(row_height) - 1.0;
                for level in 1..=levels {
                    let x = text_x + (level * tab_width) as f32 * space_w;
                    if x >= text_rect.left() && x <= text_rect.right() {
                        painter_text.line_segment(
                            [pos2(x, top + 1.0), pos2(x, guide_bottom)],
                            Stroke::new(1.0_f32, palette.indent_guide),
                        );
                    }
                }
            }

            if let Some((open, close)) = bracket_pair.filter(|_| display_line.rich.is_none()) {
                for offset in [open, close] {
                    if offset >= line_start && offset < line_end {
                        let rel = offset - line_start;
                        let from_disp = orig_to_display(display_line, rel, tab_width);
                        let to_disp =
                            orig_to_display(display_line, (rel + 1).min(line_len), tab_width);
                        let from_char = bytes_to_chars(galley_text, from_disp);
                        let to_char = bytes_to_chars(galley_text, to_disp);
                        for mark in row_rects(galley, from_char, to_char, false) {
                            painter_text.rect_filled(
                                mark.translate(vec2(text_x, top)),
                                2.0,
                                palette.bracket_bg,
                            );
                        }
                    }
                }
            }

            if !smart_ranges.is_empty() && line_end > line_start {
                let start_idx = smart_ranges.partition_point(|r| r.end <= line_start);
                for range in &smart_ranges[start_idx..] {
                    if range.start >= line_end {
                        break;
                    }
                    let from_rel = range.start.max(line_start) - line_start;
                    let to_rel = range.end.min(line_end).saturating_sub(line_start);
                    let to_end = range.end > line_end;
                    let from_disp = orig_to_display(display_line, from_rel, tab_width);
                    let to_disp = orig_to_display(display_line, to_rel, tab_width);
                    let from_char = bytes_to_chars(galley_text, from_disp);
                    let to_char = if to_end {
                        usize::MAX
                    } else {
                        bytes_to_chars(galley_text, to_disp)
                    };
                    for mark in row_rects(galley, from_char, to_char, to_end) {
                        painter_text.rect_filled(
                            mark.translate(vec2(text_x, top)),
                            1.0,
                            smart_highlight_bg,
                        );
                    }
                }
            }

            if !match_ranges.is_empty() && line_end > line_start {
                let start_idx = match_ranges.partition_point(|r| r.end <= line_start);
                for range in &match_ranges[start_idx..] {
                    if range.start >= line_end {
                        break;
                    }
                    let from_rel = range.start.max(line_start) - line_start;
                    let to_rel = range.end.min(line_end).saturating_sub(line_start);
                    let to_end = range.end > line_end;
                    let from_disp = orig_to_display(display_line, from_rel, tab_width);
                    let to_disp = orig_to_display(display_line, to_rel, tab_width);
                    let from_char = bytes_to_chars(galley_text, from_disp);
                    let to_char = if to_end {
                        usize::MAX
                    } else {
                        bytes_to_chars(galley_text, to_disp)
                    };
                    for mark in row_rects(galley, from_char, to_char, to_end) {
                        painter_text.rect_filled(
                            mark.translate(vec2(text_x, top)),
                            0.0,
                            palette.match_bg,
                        );
                    }
                }
            }

            if !marked_ranges.is_empty() && line_end > line_start {
                let start_idx = marked_ranges.partition_point(|r| r.end <= line_start);
                for range in &marked_ranges[start_idx..] {
                    if range.start >= line_end {
                        break;
                    }
                    let from_rel = range.start.max(line_start) - line_start;
                    let to_rel = range.end.min(line_end).saturating_sub(line_start);
                    let to_end = range.end > line_end;
                    let from_disp = orig_to_display(display_line, from_rel, tab_width);
                    let to_disp = orig_to_display(display_line, to_rel, tab_width);
                    let from_char = bytes_to_chars(galley_text, from_disp);
                    let to_char = if to_end {
                        usize::MAX
                    } else {
                        bytes_to_chars(galley_text, to_disp)
                    };
                    for mark in row_rects(galley, from_char, to_char, to_end) {
                        painter_text.rect_filled(
                            mark.translate(vec2(text_x, top)),
                            0.0,
                            palette.mark_bg,
                        );
                    }
                }
            }

            for active_selection in &all_selections {
                if active_selection.is_empty() {
                    continue;
                }
                let sel_start = active_selection.start();
                let sel_end = active_selection.end();
                if sel_end <= line_start || sel_start > line_end {
                    continue;
                }
                let from_rel = sel_start.saturating_sub(line_start).min(line_len);
                let to_rel = sel_end.saturating_sub(line_start).min(line_len);
                let to_end = sel_end > line_end;
                let from_disp = orig_to_display(display_line, from_rel, tab_width);
                let to_disp = orig_to_display(display_line, to_rel, tab_width);
                let from_char = bytes_to_chars(galley_text, from_disp);
                let to_char = if to_end {
                    usize::MAX
                } else {
                    bytes_to_chars(galley_text, to_disp)
                };
                for mark in row_rects(galley, from_char, to_char, to_end) {
                    painter_text.rect_filled(
                        mark.translate(vec2(text_x, top)),
                        0.0,
                        palette.selection,
                    );
                }
            }

            if let Some(column) = column_selection {
                let bounds = column.bounds();
                if line >= bounds.line_start
                    && line <= bounds.line_end
                    && bounds.col_end > bounds.col_start
                {
                    let chars = display_line.text.chars().count();
                    let from_rel =
                        column::char_byte_offset(&display_line.text, bounds.col_start.min(chars));
                    let to_rel =
                        column::char_byte_offset(&display_line.text, bounds.col_end.min(chars));
                    if to_rel > from_rel {
                        let from_disp = orig_to_display(display_line, from_rel, tab_width);
                        let to_disp = orig_to_display(display_line, to_rel, tab_width);
                        let from_char = bytes_to_chars(galley_text, from_disp);
                        let to_char = bytes_to_chars(galley_text, to_disp);
                        for mark in row_rects(galley, from_char, to_char, false) {
                            painter_text.rect_filled(
                                mark.translate(vec2(text_x, top)),
                                0.0,
                                palette.selection,
                            );
                        }
                    }
                }
            }

            painter_text.galley(pos2(text_x, top), galley.clone(), palette.fg);

            // A folded block shows a compact placeholder after its header line.
            if let Some(region) = tab.fold_region(line) {
                if tab.folding.is_folded(line) && (!word_wrap || galley.rows.len() <= 1) {
                    let hidden_count = region.end.saturating_sub(line);
                    let label = format!("… {hidden_count} 行");
                    let badge_font = FontId::proportional(10.5);
                    let badge_galley =
                        painter_text.layout_no_wrap(label, badge_font, palette.accent);
                    let size = badge_galley.size();
                    let badge_pos = pos2(
                        text_x + galley.size().x + 12.0,
                        top + (layout.height.min(row_height) - size.y).max(0.0) * 0.5,
                    );
                    let badge_rect = Rect::from_min_size(badge_pos, size + vec2(10.0, 2.0));
                    if badge_rect.right() <= rect.right() - 4.0
                        && badge_rect.left() >= text_rect.left()
                    {
                        painter_text.rect_filled(badge_rect, 3.0, palette.hover_bg);
                        painter_text.rect_stroke(
                            badge_rect,
                            3.0,
                            Stroke::new(1.0_f32, palette.separator),
                        );
                        painter_text.galley(
                            badge_pos + vec2(5.0, 1.0),
                            badge_galley,
                            palette.accent,
                        );
                    }
                }
            }

            if show_whitespace
                && display_line.rich.is_none()
                && (!word_wrap || galley.rows.len() <= 1)
            {
                let marker_x = text_x + galley.size().x + 3.0;
                if marker_x < rect.right() {
                    painter_text.text(
                        pos2(marker_x, top),
                        Align2::LEFT_TOP,
                        "↵",
                        font_id.clone(),
                        palette.whitespace,
                    );
                }
            }
        }

        // Caret. With an active column selection every selected line shows a
        // caret at the head column, like a multi-cursor block.
        if caret_visible {
            if let Some(column) = column_selection {
                let bounds = column.bounds();
                for layout in &layouts {
                    if layout.line < bounds.line_start || layout.line > bounds.line_end {
                        continue;
                    }
                    let Some(display_line) = tab.highlight.line(layout.line) else {
                        continue;
                    };
                    let chars = display_line.text.chars().count();
                    let within =
                        column::char_byte_offset(&display_line.text, column.head.col.min(chars));
                    let caret_rect = caret_rect_for(
                        &layout.galley,
                        display_line,
                        text_x,
                        layout.top,
                        row_height,
                        within,
                        tab_width,
                    );
                    if caret_rect.min.x >= text_rect.left() - 1.0
                        && caret_rect.min.x <= rect.right()
                    {
                        painter_text.rect_filled(caret_rect, 0.0, palette.caret);
                    }
                }
            } else {
                for active_selection in &all_selections {
                    let caret = active_selection.head;
                    let caret_line = document.line_of_offset(caret);
                    let Some(layout) = layouts.iter().find(|layout| layout.line == caret_line)
                    else {
                        continue;
                    };
                    let Some(display_line) = tab.highlight.line(caret_line) else {
                        continue;
                    };
                    let Ok(content) = document.line_content_range(caret_line) else {
                        continue;
                    };
                    let within = caret.saturating_sub(content.start);
                    let caret_rect = caret_rect_for(
                        &layout.galley,
                        display_line,
                        text_x,
                        layout.top,
                        row_height,
                        within,
                        tab_width,
                    );
                    if caret_rect.min.x >= text_rect.left() - 1.0
                        && caret_rect.min.x <= rect.right()
                    {
                        painter_text.rect_filled(caret_rect, 0.0, palette.caret);
                    }
                }
            }
        }

        // Gutter line numbers, bookmark ribbons and the separator line.
        for layout in &layouts {
            let line = layout.line;
            let top = layout.top;
            if top > rect.bottom() || top + layout.height < rect.top() {
                continue;
            }
            if show_line_numbers {
                let number = line.saturating_add(1).to_string();
                let color = if line == caret_line {
                    palette.gutter_active
                } else {
                    palette.line_number
                };
                // Centre the digits on the first row of this line so tall
                // headings and wrapped lines keep the number beside their
                // opening row, as Notepad++ centres numbers in their line.
                let first_row = layout
                    .galley
                    .rows
                    .first()
                    .map_or(layout.height.min(row_height), |row| row.height());
                painter_gutter.text(
                    pos2(fold_left - 4.0, top + first_row * 0.5),
                    Align2::RIGHT_CENTER,
                    number,
                    number_font.clone(),
                    color,
                );
            }
            if let Some(region) = tab.fold_region(line) {
                let first_row = layout
                    .galley
                    .rows
                    .first()
                    .map_or(layout.height.min(row_height), |row| row.height());
                let center = pos2(fold_left + FOLD_WIDTH * 0.5, top + first_row * 0.5);
                let marker =
                    Rect::from_center_size(center, vec2(FOLD_MARKER_SIZE, FOLD_MARKER_SIZE));
                let marker_hovered =
                    hovered && pointer.is_some_and(|pos| marker.expand(3.0).contains(pos));
                let fill = if marker_hovered {
                    palette.hover_bg
                } else {
                    palette.gutter_bg
                };
                // The fold marker uses the quieter line-number tone so the
                // gutter stays a uniform, refined grey; hover turns it blue.
                let resting = palette.line_number;
                painter_gutter.rect_filled(marker, 2.0, fill);
                painter_gutter.rect_stroke(
                    marker,
                    2.0,
                    Stroke::new(
                        1.0_f32,
                        if marker_hovered {
                            palette.accent
                        } else {
                            resting
                        },
                    ),
                );
                let sign = if marker_hovered {
                    palette.accent
                } else {
                    resting
                };
                let stroke = Stroke::new(1.5_f32, sign);
                painter_gutter.line_segment(
                    [
                        pos2(marker.left() + 3.0, center.y),
                        pos2(marker.right() - 3.0, center.y),
                    ],
                    stroke,
                );
                if tab.folding.is_folded(line) {
                    painter_gutter.line_segment(
                        [
                            pos2(center.x, marker.top() + 3.0),
                            pos2(center.x, marker.bottom() - 3.0),
                        ],
                        stroke,
                    );
                } else if let Some(end_layout) =
                    layouts.iter().find(|other| other.line == region.end)
                {
                    // Subtle vertical guide linking a block header to its end line.
                    painter_gutter.line_segment(
                        [
                            pos2(center.x, marker.bottom() + 1.0),
                            pos2(center.x, end_layout.top + row_height * 0.5),
                        ],
                        Stroke::new(1.0_f32, palette.separator),
                    );
                }
            }
            if tab.is_bookmarked(line) {
                let left = rect.left() + 4.0;
                let y0 = top + 3.0;
                let y1 = (top + layout.height.min(row_height) - 3.0).max(y0 + 6.0);
                painter_gutter.rect_filled(
                    Rect::from_min_max(pos2(left, y0), pos2(left + 8.0, y1)),
                    1.0,
                    palette.bookmark,
                );
                painter_gutter.add(Shape::convex_polygon(
                    vec![
                        pos2(left, y1),
                        pos2(left + 8.0, y1),
                        pos2(left + 4.0, y1 - 4.0),
                    ],
                    palette.gutter_bg,
                    Stroke::NONE,
                ));
            }
        }
        painter_gutter.line_segment(
            [
                pos2(gutter_right, rect.top()),
                pos2(gutter_right, rect.max.y),
            ],
            Stroke::new(1.0_f32, palette.separator),
        );

        // Vertical scrollbar, painted last so the thumb floats above the text.
        if let Some(bar) =
            editor_scrollbar(tab, scroll_viewport, visible_rows, line_count, word_wrap)
        {
            let dragging = self
                .scrollbar_drag
                .is_some_and(|(drag_view, _)| drag_view == view_id);
            if dragging || scrollbar_hovered {
                painter.rect_filled(bar.track, 4.0, palette.hover_bg);
            }
            let thumb_color = if dragging {
                palette.accent
            } else if scrollbar_hovered {
                palette.line_number
            } else {
                palette.line_number.gamma_multiply(0.6)
            };
            painter.rect_filled(bar.thumb, SCROLLBAR_THUMB_WIDTH * 0.5, thumb_color);
        }

        // Horizontal scrollbar for no-wrap long lines, shown only while the
        // visible content overflows sideways.
        if let Some(bar) = horizontal_scrollbar_geometry(
            hscroll_area,
            content_width,
            text_viewport_width,
            max_scroll_x,
            tab.scroll_x,
        ) {
            let dragging = self
                .hscrollbar_drag
                .is_some_and(|(drag_view, _)| drag_view == view_id);
            let hovered_bar = hovered && pointer_over_hscrollbar;
            if dragging || hovered_bar {
                painter.rect_filled(bar.track, 4.0, palette.hover_bg);
            }
            let thumb_color = if dragging {
                palette.accent
            } else if hovered_bar {
                palette.line_number
            } else {
                palette.line_number.gamma_multiply(0.6)
            };
            painter.rect_filled(bar.thumb, HSCROLLBAR_THUMB_HEIGHT * 0.5, thumb_color);
        }

        if let Some(message) = status {
            self.status_message = message;
        }

        // Editor context menu, drawn after the mutable `tab` borrow ends.
        self.show_editor_context_popup(ui.ctx());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrite_core::Editor;

    #[test]
    fn scrollbar_geometry_fills_track_when_content_fits() {
        let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 400.0));
        let usable = 400.0 - SCROLLBAR_MARGIN * 2.0;
        // Short documents still show a full-height thumb, with no travel.
        for total in [20, 10, 1] {
            let bar = scrollbar_geometry(viewport, 20, total, 0.0).expect("scrollbar");
            assert!((bar.thumb.height() - usable).abs() < 1e-3);
            assert!((bar.thumb.top() - SCROLLBAR_MARGIN).abs() < 1e-3);
            assert_eq!(bar.max_offset_rows, 0.0);
            assert_eq!(bar.travel(), 0.0);
        }
        // No room for the track at all.
        assert!(scrollbar_geometry(
            Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 4.0)),
            1,
            100,
            0.0
        )
        .is_none());
    }

    #[test]
    fn scrollbar_geometry_scales_thumb_and_tracks_progress() {
        let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 400.0));
        let usable = 400.0 - SCROLLBAR_MARGIN * 2.0;
        let top = scrollbar_geometry(viewport, 20, 80, 0.0).expect("scrollbar");
        let bottom = scrollbar_geometry(viewport, 20, 80, 60.0).expect("scrollbar");
        // The track hugs the right edge and the thumb stays inside it.
        assert_eq!(top.track.right(), viewport.right());
        assert_eq!(top.track.left(), viewport.right() - SCROLLBAR_WIDTH);
        assert!(top.track.contains(top.thumb.min));
        assert!(top.track.contains(top.thumb.max));
        // Thumb holds a quarter of the usable height: 20 of 80 rows.
        assert!((top.thumb.height() - usable * 0.25).abs() < 1e-3);
        assert!((top.thumb.top() - SCROLLBAR_MARGIN).abs() < 1e-3);
        assert!((bottom.thumb.bottom() - (400.0 - SCROLLBAR_MARGIN)).abs() < 1e-3);
        // Halfway through the scroll range centres the thumb.
        let mid = scrollbar_geometry(viewport, 20, 80, 30.0).expect("scrollbar");
        let expected_mid = SCROLLBAR_MARGIN + (usable - top.thumb.height()) * 0.5;
        assert!((mid.thumb.top() - expected_mid).abs() < 1e-3);
        assert!(top.thumb.top() < mid.thumb.top());
        assert!(mid.thumb.top() < bottom.thumb.top());
        // Overshooting progress clamps the thumb to the end of the track.
        let over = scrollbar_geometry(viewport, 20, 80, 500.0).expect("scrollbar");
        assert!((over.thumb.bottom() - bottom.thumb.bottom()).abs() < 1e-3);
    }

    #[test]
    fn scrollbar_geometry_keeps_minimum_thumb_on_long_documents() {
        let viewport = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0));
        let bar = scrollbar_geometry(viewport, 10, 100_000, 0.0).expect("scrollbar");
        assert!(bar.thumb.height() >= SCROLLBAR_MIN_THUMB - 1e-3);
        assert!(bar.thumb.height() <= 100.0 - SCROLLBAR_MARGIN * 2.0);
        // Travel stays positive so the thumb can still reach both ends.
        assert!(bar.travel() > 0.0);
    }

    #[test]
    fn horizontal_scrollbar_geometry_tracks_scroll_offset() {
        let area = Rect::from_min_max(pos2(100.0, 388.0), pos2(788.0, 400.0));
        let left = horizontal_scrollbar_geometry(area, 2000.0, 700.0, 1300.0, 0.0)
            .expect("horizontal scrollbar");
        let mid = horizontal_scrollbar_geometry(area, 2000.0, 700.0, 1300.0, 650.0)
            .expect("horizontal scrollbar");
        let right = horizontal_scrollbar_geometry(area, 2000.0, 700.0, 1300.0, 1300.0)
            .expect("horizontal scrollbar");
        assert_eq!(left.track, area);
        assert!(left.thumb.left() >= area.left() + SCROLLBAR_MARGIN - 1e-3);
        assert!(right.thumb.right() <= area.right() - SCROLLBAR_MARGIN + 1e-3);
        assert!(left.thumb.left() < mid.thumb.left());
        assert!(mid.thumb.left() < right.thumb.left());
        assert!((left.travel() - (right.thumb.left() - left.thumb.left())).abs() < 1e-2);
        // Content that fits in the viewport has no horizontal scrollbar.
        assert!(horizontal_scrollbar_geometry(area, 500.0, 700.0, 0.0, 0.0).is_none());
    }

    #[test]
    fn drag_autoscroll_pushes_toward_edges() {
        let viewport = Rect::from_min_size(pos2(100.0, 100.0), vec2(800.0, 400.0));
        let center = drag_autoscroll_delta(viewport.center(), viewport);
        assert_eq!(center, (0.0, 0.0));
        let right = drag_autoscroll_delta(pos2(895.0, 300.0), viewport);
        assert!(right.0 > 0.0 && right.1 == 0.0);
        let left = drag_autoscroll_delta(pos2(105.0, 300.0), viewport);
        assert!(left.0 < 0.0 && left.1 == 0.0);
        let bottom = drag_autoscroll_delta(pos2(400.0, 495.0), viewport);
        assert!(bottom.1 > 0.0 && bottom.0 == 0.0);
        let top = drag_autoscroll_delta(pos2(400.0, 105.0), viewport);
        assert!(top.1 < 0.0 && top.0 == 0.0);
        // Holding beyond the viewport scrolls at the capped maximum speed.
        let far = drag_autoscroll_delta(pos2(5000.0, 5000.0), viewport);
        assert_eq!(far, (DRAG_SCROLL_MAX_X, DRAG_SCROLL_MAX_Y));
    }

    #[test]
    fn scroll_top_row_follows_scroll_line_and_fraction() {
        let mut tab = Tab::new(1, Editor::from_text("a\nb\nc\nd\ne\n"), "t", "plain");
        assert_eq!(scroll_top_row(&tab, false, 5), 0.0);
        tab.scroll_line = 2;
        tab.scroll_frac = 0.5;
        assert!((scroll_top_row(&tab, false, 5) - 2.5).abs() < 1e-4);
        // Soft wrap snaps to whole lines, mirroring the scroll model.
        assert_eq!(scroll_top_row(&tab, true, 5), 2.0);
    }

    #[test]
    fn scroll_by_pixels_clamps_and_tracks_fraction() {
        let mut tab = Tab::new(1, Editor::from_text("a\nb\nc\nd\ne\n"), "t", "plain");
        scroll_by_pixels(&mut tab, 30.0, 20.0, 5);
        assert_eq!(tab.scroll_line, 1);
        assert!((tab.scroll_frac - 0.5).abs() < 1e-4);
        scroll_by_pixels(&mut tab, -100.0, 20.0, 5);
        assert_eq!(tab.scroll_line, 0);
        assert_eq!(tab.scroll_frac, 0.0);
        scroll_by_pixels(&mut tab, 10_000.0, 20.0, 5);
        assert_eq!(tab.scroll_line, 4);
        assert_eq!(tab.scroll_frac, 0.0);
    }

    #[test]
    fn scroll_by_pixels_ignores_non_finite_deltas() {
        let mut tab = Tab::new(1, Editor::from_text("a\nb\n"), "t", "plain");
        scroll_by_pixels(&mut tab, f32::NAN, 20.0, 2);
        assert_eq!(tab.scroll_line, 0);
        scroll_by_pixels(&mut tab, f32::INFINITY, 20.0, 2);
        assert_eq!(tab.scroll_line, 0);
        assert_eq!(tab.scroll_frac, 0.0);
    }

    #[test]
    fn build_line_job_covers_whole_display_text() {
        use ferrite_syntax::{TokenKind, TokenSpan};
        let palette = Palette::for_mode(crate::theme::ThemeMode::Dark);
        let line = DisplayLine {
            text: "fn x".to_owned(),
            display: "fn x".to_owned(),
            spans: vec![TokenSpan {
                start: 0,
                end: 2,
                kind: TokenKind::Keyword,
            }],
            truncated_at: 4,
            expanded: false,
            whitespace: false,
            rich: None,
        };
        let job = build_line_job(&palette, &line, &FontId::monospace(14.0), None);
        assert_eq!(job.wrap.max_width, f32::INFINITY);
        let total: usize = job
            .sections
            .iter()
            .map(|section| {
                section
                    .byte_range
                    .end
                    .saturating_sub(section.byte_range.start)
            })
            .sum();
        assert_eq!(total, line.display.len());
        assert_eq!(job.sections.len(), 2);
        assert_eq!(
            job.sections[0].format.color,
            palette.token_color(TokenKind::Keyword)
        );
        assert_eq!(job.sections[1].format.color, palette.fg);

        let wrapped = build_line_job(&palette, &line, &FontId::monospace(14.0), Some(120.0));
        assert_eq!(wrapped.wrap.max_width, 120.0);
        let fallback = build_line_job(&palette, &line, &FontId::monospace(14.0), Some(0.0));
        assert_eq!(fallback.wrap.max_width, f32::INFINITY);
    }

    #[test]
    fn build_line_job_handles_empty_and_plain_lines() {
        let palette = Palette::for_mode(crate::theme::ThemeMode::Light);
        let empty = DisplayLine {
            text: String::new(),
            display: String::new(),
            spans: Vec::new(),
            truncated_at: 0,
            expanded: false,
            whitespace: false,
            rich: None,
        };
        let job = build_line_job(&palette, &empty, &FontId::monospace(14.0), None);
        assert_eq!(job.sections.len(), 1);
        assert_eq!(job.sections[0].byte_range, 0..0);
    }

    #[test]
    fn indent_columns_expand_tabs_and_stop_at_text() {
        assert_eq!(leading_indent_columns("    let x", 4), 4);
        assert_eq!(leading_indent_columns("\tif x", 4), 4);
        assert_eq!(leading_indent_columns(" \tfoo", 4), 4);
        assert_eq!(leading_indent_columns("no indent", 4), 0);
        assert_eq!(leading_indent_columns("", 4), 0);
        assert_eq!(leading_indent_columns("  \t\tx", 8), 16);
    }

    #[test]
    fn char_and_byte_conversion_round_trip_multibyte_text() {
        let text = "a·b→  c";
        assert_eq!(bytes_to_chars(text, 0), 0);
        assert_eq!(bytes_to_chars(text, 3), 2);
        assert_eq!(char_to_byte(text, 2), 3);
        assert_eq!(bytes_to_chars(text, 1), 1);
        assert_eq!(char_to_byte(text, 99), text.len());
        assert_eq!(char_to_byte("abc", 0), 0);
    }

    #[test]
    fn row_rects_split_wrapped_galley_into_rows() {
        let ctx = egui::Context::default();
        let _output = ctx.run(Default::default(), |ctx| {
            let palette = Palette::for_mode(crate::theme::ThemeMode::Dark);
            let line = DisplayLine {
                text: "word ".repeat(40),
                display: "word ".repeat(40),
                spans: Vec::new(),
                truncated_at: 200,
                expanded: false,
                whitespace: false,
                rich: None,
            };
            let job = build_line_job(&palette, &line, &FontId::monospace(14.0), Some(80.0));
            let galley = ctx.fonts(|fonts| fonts.layout_job(job));
            assert!(galley.rows.len() > 1, "expected wrapped rows");
            let rects = row_rects(&galley, 0, usize::MAX, true);
            assert_eq!(rects.len(), galley.rows.len());
            for rect in &rects {
                assert!(rect.width() > 0.0);
                assert!(rect.height() > 0.0);
            }
            // A range inside the first row only yields one rectangle.
            let first = row_rects(&galley, 0, 3, false);
            assert_eq!(first.len(), 1);
            // An empty range paints nothing.
            assert!(row_rects(&galley, 2, 2, false).is_empty());
        });
    }

    #[test]
    fn matching_bracket_handles_nesting_and_both_sides() {
        let tab = Tab::new(1, Editor::from_text("(a[b]c)"), "t", "plain");
        // Caret at offset 0 (at '(') pairs with the final ')'.
        assert_eq!(matching_bracket(&tab), Some((0, 6)));
        // Caret inside the nested brackets: previous byte '[' matches ']'.
        let mut editor = Editor::from_text("(a[b]c)");
        editor.set_caret(3).expect("caret");
        let tab = Tab::new(1, editor, "t", "plain");
        assert_eq!(matching_bracket(&tab), Some((2, 4)));
        // No brackets present.
        let plain = Tab::new(1, Editor::from_text("plain text"), "t", "plain");
        assert_eq!(matching_bracket(&plain), None);
    }

    #[test]
    fn auto_close_inserts_pairs_skips_closers_and_wraps_selection() {
        let mut tab = Tab::new(1, Editor::from_text(""), "t", "plain");
        let mut status = None;
        apply_text_event(&mut tab, "(", true, (false, false), &mut status);
        assert_eq!(tab.editor.document().text().expect("text"), "()");
        assert_eq!(tab.editor.caret(), 1);
        // Typing ')' right before the inserted ')' only advances the caret.
        apply_text_event(&mut tab, ")", true, (false, false), &mut status);
        assert_eq!(tab.editor.document().text().expect("text"), "()");
        assert_eq!(tab.editor.caret(), 2);
        assert!(status.is_none());

        // Auto-close disabled inserts raw text.
        let mut plain = Tab::new(1, Editor::from_text(""), "t", "plain");
        apply_text_event(&mut plain, "[", false, (false, false), &mut status);
        assert_eq!(plain.editor.document().text().expect("text"), "[");

        // A selection is wrapped and stays selected inside the pair.
        let mut editor = Editor::from_text("ab");
        editor.select_range(0..2).expect("select");
        let mut wrapped = Tab::new(1, editor, "t", "plain");
        apply_text_event(&mut wrapped, "\"", true, (true, true), &mut status);
        assert_eq!(wrapped.editor.document().text().expect("text"), "\"ab\"");
        let selection = wrapped.editor.selection();
        assert_eq!((selection.start(), selection.end()), (1, 3));
        assert!(status.is_none());
    }

    #[test]
    fn rich_line_job_scales_headings_and_styles_code() {
        let palette = Palette::for_mode(crate::theme::ThemeMode::Dark);
        let base = FontId::monospace(14.0);
        let heading = crate::markdown::build_rich_line("# Title", false, false, 4);
        let job = build_line_job(&palette, &heading, &base, None);
        let text: String = job
            .sections
            .iter()
            .filter_map(|section| job.text.get(section.byte_range.clone()))
            .collect();
        assert_eq!(text, "Title");
        assert!(job.sections[0].format.font_id.size > 14.0);
        assert_eq!(
            job.sections[0].format.color,
            palette.token_color(TokenKind::Heading)
        );

        let code = crate::markdown::build_rich_line("run `x` now", false, false, 4);
        let job = build_line_job(&palette, &code, &base, None);
        let code_section = job
            .sections
            .iter()
            .find(|section| job.text.get(section.byte_range.clone()) == Some("x"))
            .expect("code section");
        assert_eq!(code_section.format.background, palette.code_bg);
    }

    #[test]
    fn word_bounds_at_selection_uses_line_content() {
        let editor = Editor::from_text("hello world\nsecond");
        let tab = Tab::new(1, editor, "t", "plain");
        assert_eq!(word_bounds_at(&tab, 1), Some((0, 5)));
        assert_eq!(word_bounds_at(&tab, 13), Some((12, 18)));
    }
}
