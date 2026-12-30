//! Rectangular (column / block) selection state and editing operations.
//!
//! A column selection is anchored by two `(line, column)` points measured in
//! Unicode scalar values inside each line's content (without the line ending).
//! The selection covers the rectangle between them: every line in the line
//! range contributes the characters from the lower column to the upper column,
//! clamped to the length of that line. Edits replace that range on every
//! selected line in a single undo step.

use std::ops::Range;

use eframe::egui::Key;
use ferrite_core::Result;

use crate::tabs::Tab;

/// One corner of a column selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColumnPoint {
    /// Zero-based document line.
    pub(crate) line: usize,
    /// Zero-based character column within the line content.
    pub(crate) col: usize,
}

impl ColumnPoint {
    /// Creates a point at `line` and character column `col`.
    pub(crate) fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

/// Rectangular selection between an anchor and a head point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColumnSelection {
    /// Fixed corner where the drag started.
    pub(crate) anchor: ColumnPoint,
    /// Moving corner following the pointer or arrow keys.
    pub(crate) head: ColumnPoint,
}

/// Normalized bounds of a column selection: inclusive line range and columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ColumnBounds {
    /// First selected line.
    pub(crate) line_start: usize,
    /// Last selected line (inclusive).
    pub(crate) line_end: usize,
    /// First selected character column.
    pub(crate) col_start: usize,
    /// One past the last selected character column.
    pub(crate) col_end: usize,
}

impl ColumnSelection {
    /// Creates a selection between `anchor` and `head`.
    pub(crate) fn new(anchor: ColumnPoint, head: ColumnPoint) -> Self {
        Self { anchor, head }
    }

    /// Returns the normalized rectangle covered by this selection.
    pub(crate) fn bounds(&self) -> ColumnBounds {
        ColumnBounds {
            line_start: self.anchor.line.min(self.head.line),
            line_end: self.anchor.line.max(self.head.line),
            col_start: self.anchor.col.min(self.head.col),
            col_end: self.anchor.col.max(self.head.col),
        }
    }

    /// Returns whether the rectangle covers no characters (a column cursor or
    /// a zero-width block).
    pub(crate) fn is_empty(&self) -> bool {
        let bounds = self.bounds();
        bounds.col_start == bounds.col_end
    }
}

/// Returns the byte offset of character column `col` in `text`, clamped to its
/// length.
pub(crate) fn char_byte_offset(text: &str, col: usize) -> usize {
    text.char_indices()
        .nth(col)
        .map_or(text.len(), |(offset, _)| offset)
}

/// Returns the line content range and text, or `None` when `line` is invalid.
fn line_data(tab: &Tab, line: usize) -> Option<(Range<usize>, String)> {
    let document = tab.editor.document();
    let range = document.line_content_range(line).ok()?;
    let text = document.read_line_text(line).ok()?;
    Some((range, text))
}

/// Returns the byte offset of `col` inside `line`, clamped to the line end.
pub(crate) fn line_byte_at_col(tab: &Tab, line: usize, col: usize) -> Option<usize> {
    let (range, text) = line_data(tab, line)?;
    Some(range.start.saturating_add(char_byte_offset(&text, col)))
}

/// Returns the number of characters in `line`, or `0` for an invalid line.
pub(crate) fn line_char_len(tab: &Tab, line: usize) -> usize {
    line_data(tab, line).map_or(0, |(_, text)| text.chars().count())
}

/// Returns `(line_start, start_byte, end_byte)` for columns
/// `col_start..col_end` on `line`, clamped to the line length.
fn line_span(
    tab: &Tab,
    line: usize,
    col_start: usize,
    col_end: usize,
) -> Option<(usize, usize, usize)> {
    let (range, text) = line_data(tab, line)?;
    let chars = text.chars().count();
    let start_rel = char_byte_offset(&text, col_start.min(chars));
    let end_rel = char_byte_offset(&text, col_end.min(chars));
    let start = range.start.saturating_add(start_rel);
    let end = range.start.saturating_add(end_rel).max(start);
    Some((range.start, start, end))
}

/// Returns the non-empty byte ranges covered by `tab.column`, one per line.
pub(crate) fn selection_ranges(tab: &Tab) -> Vec<(usize, Range<usize>)> {
    let Some(selection) = tab.column else {
        return Vec::new();
    };
    let bounds = selection.bounds();
    let line_count = tab.editor.document().line_count();
    let mut ranges = Vec::new();
    for line in bounds.line_start..=bounds.line_end.min(line_count.saturating_sub(1)) {
        if let Some((_, start, end)) = line_span(tab, line, bounds.col_start, bounds.col_end) {
            if end > start {
                ranges.push((line, start..end));
            }
        }
    }
    ranges
}

/// Builds the clipboard text for the active column selection: each line's
/// covered characters joined by `\n`.
pub(crate) fn copy_text(tab: &Tab) -> String {
    let Some(selection) = tab.column else {
        return String::new();
    };
    let bounds = selection.bounds();
    if bounds.col_start == bounds.col_end {
        return String::new();
    }
    let line_count = tab.editor.document().line_count();
    let mut lines: Vec<String> = Vec::new();
    for line in bounds.line_start..=bounds.line_end.min(line_count.saturating_sub(1)) {
        let Some((_, text)) = line_data(tab, line) else {
            continue;
        };
        let chars = text.chars().count();
        let start = bounds.col_start.min(chars);
        let end = bounds.col_end.min(chars);
        let segment: String = text
            .chars()
            .skip(start)
            .take(end.saturating_sub(start))
            .collect();
        lines.push(segment);
    }
    lines.join("\n")
}

/// Collapses the column selection to a caret at `(line, col)`.
fn collapse_to(tab: &mut Tab, line: usize, col: usize) -> Result<()> {
    tab.column = None;
    let offset = line_byte_at_col(tab, line, col).unwrap_or(0);
    tab.editor.set_caret(offset)
}

/// Deletes every selected column range as one undo step and collapses the
/// selection to the top-left corner.
pub(crate) fn delete_selection(tab: &mut Tab) -> Result<()> {
    let Some(selection) = tab.column else {
        return Ok(());
    };
    let bounds = selection.bounds();
    let edits: Vec<(Range<usize>, &str)> = selection_ranges(tab)
        .into_iter()
        .map(|(_, range)| (range, ""))
        .collect();
    if edits.is_empty() {
        return collapse_to(tab, bounds.line_start, bounds.col_start);
    }
    tab.editor.replace_many(&edits)?;
    collapse_to(tab, bounds.line_start, bounds.col_start)
}

/// Replaces the selected range of every line with `text` as one undo step and
/// collapses the column selection to a caret after the first inserted text.
pub(crate) fn insert_text(tab: &mut Tab, text: &str) -> Result<()> {
    let Some(selection) = tab.column else {
        return tab.editor.insert_text(text);
    };
    let bounds = selection.bounds();
    let line_count = tab.editor.document().line_count();
    let anchor_line = selection.anchor.line.min(line_count.saturating_sub(1));
    let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
    for line in bounds.line_start..=bounds.line_end.min(line_count.saturating_sub(1)) {
        if let Some((_, start, end)) = line_span(tab, line, bounds.col_start, bounds.col_end) {
            edits.push((start..end, text));
        }
    }
    if edits.is_empty() {
        return collapse_to(tab, anchor_line, bounds.col_start);
    }
    tab.editor.replace_many(&edits)?;
    // Recompute the caret from the updated line so earlier edits on other
    // lines cannot leave a stale offset behind.
    let col = bounds.col_start;
    let caret = match line_data(tab, anchor_line) {
        Some((range, line_text)) => {
            let prefix = char_byte_offset(&line_text, col);
            range
                .start
                .saturating_add(prefix)
                .saturating_add(text.len())
        }
        None => 0,
    };
    tab.column = None;
    tab.editor.set_caret(caret)
}

/// Handles Backspace with an active column selection: removes the selected
/// block, or one character before each column cursor when the block is empty.
pub(crate) fn backspace(tab: &mut Tab) -> Result<()> {
    let Some(selection) = tab.column else {
        return tab.editor.backspace();
    };
    if !selection.is_empty() {
        return delete_selection(tab);
    }
    let bounds = selection.bounds();
    if bounds.col_start == 0 {
        return Ok(());
    }
    let line_count = tab.editor.document().line_count();
    let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
    for line in bounds.line_start..=bounds.line_end.min(line_count.saturating_sub(1)) {
        if let Some((_, start, end)) = line_span(tab, line, bounds.col_start - 1, bounds.col_start)
        {
            if end > start {
                edits.push((start..end, ""));
            }
        }
    }
    if edits.is_empty() {
        return Ok(());
    }
    tab.editor.replace_many(&edits)?;
    collapse_to(tab, bounds.line_start, bounds.col_start - 1)
}

/// Handles Delete with an active column selection: removes the selected block,
/// or one character at each column cursor when the block is empty.
pub(crate) fn delete_forward(tab: &mut Tab) -> Result<()> {
    let Some(selection) = tab.column else {
        return tab.editor.delete_forward();
    };
    if !selection.is_empty() {
        return delete_selection(tab);
    }
    let bounds = selection.bounds();
    let line_count = tab.editor.document().line_count();
    let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
    for line in bounds.line_start..=bounds.line_end.min(line_count.saturating_sub(1)) {
        if let Some((_, start, end)) = line_span(
            tab,
            line,
            bounds.col_start,
            bounds.col_start.saturating_add(1),
        ) {
            if end > start {
                edits.push((start..end, ""));
            }
        }
    }
    if edits.is_empty() {
        return Ok(());
    }
    tab.editor.replace_many(&edits)?;
    collapse_to(tab, bounds.line_start, bounds.col_start)
}

/// Moves the head of the column selection for a navigation key.
///
/// Returns `true` when the key was consumed. The editor caret is kept in sync
/// with the head so the status bar and scrolling follow the block.
pub(crate) fn move_head(tab: &mut Tab, key: Key, status: &mut Option<String>) -> bool {
    let Some(selection) = tab.column else {
        return false;
    };
    let line_count = tab.editor.document().line_count().max(1);
    let mut head = selection.head;
    match key {
        Key::ArrowLeft => head.col = head.col.saturating_sub(1),
        Key::ArrowRight => head.col = head.col.saturating_add(1),
        Key::ArrowUp => head.line = head.line.saturating_sub(1),
        Key::ArrowDown => head.line = head.line.saturating_add(1).min(line_count - 1),
        Key::Home => head.col = 0,
        Key::End => head.col = line_char_len(tab, head.line),
        _ => return false,
    }
    head.line = head.line.min(line_count - 1);
    tab.column = Some(ColumnSelection::new(selection.anchor, head));
    if let Some(offset) = line_byte_at_col(tab, head.line, head.col) {
        if let Err(err) = tab.editor.set_caret(offset) {
            *status = Some(format!("无法移动光标：{}（{}）", err, err.code()));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrite_core::Editor;

    fn tab_with(text: &str) -> Tab {
        Tab::new(1, Editor::from_text(text), "t", "plain")
    }

    #[test]
    fn bounds_normalize_in_both_drag_directions() {
        let selection = ColumnSelection::new(ColumnPoint::new(3, 5), ColumnPoint::new(1, 2));
        let bounds = selection.bounds();
        assert_eq!(bounds.line_start, 1);
        assert_eq!(bounds.line_end, 3);
        assert_eq!(bounds.col_start, 2);
        assert_eq!(bounds.col_end, 5);
        let empty = ColumnSelection::new(ColumnPoint::new(0, 0), ColumnPoint::new(0, 0));
        assert!(empty.is_empty());
    }

    #[test]
    fn char_byte_offset_clamps_and_handles_multibyte_text() {
        assert_eq!(char_byte_offset("abc", 0), 0);
        assert_eq!(char_byte_offset("abc", 2), 2);
        assert_eq!(char_byte_offset("abc", 99), 3);
        assert_eq!(char_byte_offset("中文a", 1), 3);
        assert_eq!(char_byte_offset("中文a", 3), 7);
        assert_eq!(char_byte_offset("", 4), 0);
    }

    #[test]
    fn copy_text_collects_clamped_column_segments() {
        let mut tab = tab_with("abcd\nxy\n1234\n");
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(0, 1),
            ColumnPoint::new(2, 3),
        ));
        assert_eq!(copy_text(&tab), "bc\ny\n23");
        // A block that starts past the end of a short line yields an empty
        // entry for that line but keeps the line structure.
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(0, 3),
            ColumnPoint::new(1, 4),
        ));
        assert_eq!(copy_text(&tab), "d\n");
    }

    #[test]
    fn insert_text_replaces_every_line_and_collapses_to_anchor() {
        let mut tab = tab_with("abc\nabcdef\nab\n");
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(0, 1),
            ColumnPoint::new(2, 3),
        ));
        insert_text(&mut tab, "X").expect("insert");
        assert_eq!(
            tab.editor.document().text().expect("text"),
            "aX\naXdef\naX\n"
        );
        assert!(tab.column.is_none());
        // Caret sits right after the insertion on the anchor line.
        assert_eq!(tab.editor.caret(), 2);
        assert!(tab.editor.undo().expect("undo"));
        assert_eq!(
            tab.editor.document().text().expect("text"),
            "abc\nabcdef\nab\n"
        );
    }

    #[test]
    fn insert_text_short_lines_and_unicode_columns() {
        let mut tab = tab_with("中文字\nab\n");
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(0, 1),
            ColumnPoint::new(1, 2),
        ));
        insert_text(&mut tab, "！").expect("insert");
        assert_eq!(tab.editor.document().text().expect("text"), "中！字\na！\n");
    }

    #[test]
    fn delete_selection_removes_block_in_one_undo_step() {
        let mut tab = tab_with("abcd\nxy\n1234\n");
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(2, 2),
            ColumnPoint::new(0, 1),
        ));
        delete_selection(&mut tab).expect("delete");
        assert_eq!(tab.editor.document().text().expect("text"), "acd\nx\n134\n");
        assert!(tab.column.is_none());
        assert_eq!(tab.editor.caret(), 1);
        assert!(tab.editor.undo().expect("undo"));
        assert_eq!(
            tab.editor.document().text().expect("text"),
            "abcd\nxy\n1234\n"
        );
    }

    #[test]
    fn backspace_and_delete_work_on_block_and_cursor() {
        let mut tab = tab_with("abc\ndef\n");
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(0, 1),
            ColumnPoint::new(1, 2),
        ));
        backspace(&mut tab).expect("backspace block");
        assert_eq!(tab.editor.document().text().expect("text"), "ac\ndf\n");

        let mut tab = tab_with("abc\ndef\n");
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(0, 1),
            ColumnPoint::new(1, 1),
        ));
        backspace(&mut tab).expect("backspace cursors");
        assert_eq!(tab.editor.document().text().expect("text"), "bc\nef\n");

        let mut tab = tab_with("abc\ndef\n");
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(0, 1),
            ColumnPoint::new(1, 1),
        ));
        delete_forward(&mut tab).expect("delete cursors");
        assert_eq!(tab.editor.document().text().expect("text"), "ac\ndf\n");
    }

    #[test]
    fn move_head_clamps_to_document_and_updates_caret() {
        let mut tab = tab_with("abcd\nxy");
        tab.column = Some(ColumnSelection::new(
            ColumnPoint::new(0, 1),
            ColumnPoint::new(0, 1),
        ));
        let mut status = None;
        assert!(move_head(&mut tab, Key::ArrowDown, &mut status));
        assert!(move_head(&mut tab, Key::ArrowDown, &mut status));
        let selection = tab.column.expect("still active");
        assert_eq!(selection.head, ColumnPoint::new(1, 1));
        assert_eq!(tab.editor.caret(), 6);
        assert!(move_head(&mut tab, Key::End, &mut status));
        assert_eq!(tab.column.expect("active").head, ColumnPoint::new(1, 2));
        assert!(move_head(&mut tab, Key::Home, &mut status));
        assert_eq!(tab.column.expect("active").head, ColumnPoint::new(1, 0));
        assert!(!move_head(&mut tab, Key::Enter, &mut status));
        assert!(status.is_none());
    }
}
