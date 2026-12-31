//! Editing state machine: selection, caret motions, edits and undo/redo.
//!
//! [`Editor`] owns a [`Document`] and exposes high-level, testable operations
//! that the GUI (or a headless consumer) can drive without duplicating text
//! logic. All offsets are UTF-8 byte offsets and are always kept on character
//! boundaries.

use std::collections::HashSet;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::document::Document;
use crate::encoding::Encoding;
use crate::error::{FerriteError, Result};
use crate::line_ending::LineEnding;
use crate::search::{find_all, SearchOptions};
use crate::undo::{EditKind, UndoStack};

/// Lines scanned in each direction when looking for a matching bracket.
const BRACKET_SCAN_LINES: usize = 2000;
/// Byte cap on the window scanned for matching brackets.
const BRACKET_SCAN_BYTES: usize = 256 * 1024;

/// A selection defined by an anchor and a moving head (the caret).
///
/// `anchor == head` means there is no selected text. The selection range is
/// always `min(anchor, head)..max(anchor, head)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    /// Fixed end of the selection.
    pub anchor: usize,
    /// Moving end of the selection (the caret position).
    pub head: usize,
}

impl Selection {
    /// Creates a collapsed selection (a caret) at `pos`.
    #[must_use]
    pub const fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    /// Creates a selection from `anchor` to `head`.
    #[must_use]
    pub const fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    /// Returns the normalized byte range of the selection.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_core::Selection;
    ///
    /// assert_eq!(Selection::new(8, 3).range(), 3..8);
    /// ```
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        if self.anchor <= self.head {
            self.anchor..self.head
        } else {
            self.head..self.anchor
        }
    }

    /// Returns `true` when no text is selected.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Start offset of the normalized selection range.
    #[must_use]
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    /// End offset of the normalized selection range.
    #[must_use]
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }
}

/// Caret motions understood by [`Editor::move_caret`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// One grapheme to the left.
    Left,
    /// One grapheme to the right.
    Right,
    /// One visual line up, preserving the preferred column.
    Up,
    /// One visual line down, preserving the preferred column.
    Down,
    /// One word to the left.
    WordLeft,
    /// One word to the right.
    WordRight,
    /// Start of the current line.
    Home,
    /// End of the current line's content.
    End,
    /// Start of the document.
    DocStart,
    /// End of the document.
    DocEnd,
    /// Move up by the given number of lines (page up).
    PageUp(usize),
    /// Move down by the given number of lines (page down).
    PageDown(usize),
}

/// A complete editing session over one [`Document`].
///
/// # Examples
///
/// ```
/// use ferrite_core::{Editor, Motion};
///
/// let mut editor = Editor::from_text("hello");
/// editor.move_caret(Motion::DocEnd, false);
/// editor.insert_text(" ferrite")?;
/// assert_eq!(editor.document().text()?, "hello ferrite");
/// editor.undo()?;
/// assert_eq!(editor.document().text()?, "hello");
/// # Ok::<(), ferrite_core::FerriteError>(())
/// ```
#[derive(Debug)]
pub struct Editor {
    document: Document,
    selection: Selection,
    /// Additional cursors/selections created by multi-cursor editing
    /// (for example "select next occurrence"); `selection` is the primary one.
    extra_selections: Vec<Selection>,
    undo: UndoStack,
    dirty: bool,
    tab_width: usize,
    indent_with_tabs: bool,
    smart_indent: bool,
    indent_after_colon: bool,
    desired_col: Option<usize>,
    revision: u64,
    last_edit_offset: usize,
    /// Unique identity of the current text/metadata state, used to clear the
    /// dirty flag when undo/redo returns to the last saved state.
    state_id: u64,
    next_state_id: u64,
    /// State that was last written to disk, or 0 when the saved state is
    /// unknown (for example, a dirty session buffer restored from a backup).
    saved_state_id: u64,
}

impl Editor {
    /// Creates an empty untitled editor.
    #[must_use]
    pub fn new() -> Self {
        Self::from_document(Document::new())
    }

    /// Creates an editor over in-memory UTF-8 text.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        Self::from_document(Document::from_text(text))
    }

    /// Opens a file and wraps it in an editor.
    ///
    /// # Errors
    ///
    /// Propagates errors from [`Document::open`].
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self> {
        Ok(Self::from_document(Document::open(path)?))
    }

    /// Opens a file, switching to on-demand paged reads at `paged_threshold`
    /// bytes instead of keeping a live whole-file mapping.
    ///
    /// # Errors
    ///
    /// Propagates errors from [`Document::open_with_threshold`].
    pub fn open_with_threshold(
        path: impl AsRef<std::path::Path>,
        paged_threshold: u64,
    ) -> Result<Self> {
        Ok(Self::from_document(Document::open_with_threshold(
            path,
            paged_threshold,
        )?))
    }

    /// Wraps an existing document in an editor with the caret at offset zero.
    #[must_use]
    pub fn from_document(document: Document) -> Self {
        Self {
            document,
            selection: Selection::caret(0),
            extra_selections: Vec::new(),
            undo: UndoStack::default(),
            dirty: false,
            tab_width: 4,
            indent_with_tabs: false,
            smart_indent: false,
            indent_after_colon: false,
            desired_col: None,
            revision: 0,
            last_edit_offset: 0,
            state_id: 1,
            next_state_id: 2,
            saved_state_id: 1,
        }
    }

    fn allocate_state_id(&mut self) -> u64 {
        let id = self.next_state_id;
        self.next_state_id = self.next_state_id.wrapping_add(1);
        if self.next_state_id == 0 {
            self.next_state_id = 1;
        }
        if self.next_state_id == id {
            self.next_state_id = 2;
        }
        id
    }

    fn mark_state_changed(&mut self) {
        self.state_id = self.allocate_state_id();
        self.dirty = self.state_id != self.saved_state_id;
    }

    /// Returns the underlying document.
    #[must_use]
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Returns mutable access to the underlying document for metadata updates
    /// such as reflecting a renamed or moved file path.
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    /// Returns the current selection.
    #[must_use]
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Returns every active selection (primary plus multi-cursor selections),
    /// sorted by start offset.
    #[must_use]
    pub fn selections(&self) -> Vec<Selection> {
        let mut all = self.extra_selections.clone();
        all.push(self.selection);
        all.sort_by_key(Selection::start);
        all
    }

    /// Returns `true` when more than one cursor/selection is active.
    #[must_use]
    pub fn has_multiple_selections(&self) -> bool {
        !self.extra_selections.is_empty()
    }

    /// Drops all secondary cursors, keeping the primary selection.
    pub fn clear_extra_selections(&mut self) {
        if !self.extra_selections.is_empty() {
            self.extra_selections.clear();
            self.undo.break_group();
        }
    }

    /// Adds the next occurrence of the currently selected text (or of the
    /// word under the caret when nothing is selected) as another cursor.
    ///
    /// Returns `true` when a selection was created or extended.
    ///
    /// # Errors
    ///
    /// Propagates buffer and search errors.
    pub fn select_next_occurrence(&mut self) -> Result<bool> {
        if self.selection.is_empty() {
            let Some(range) = self.word_range_at(self.caret()) else {
                return Ok(false);
            };
            self.extra_selections.clear();
            self.undo.break_group();
            self.selection = Selection::new(range.start, range.end);
            self.desired_col = None;
            return Ok(true);
        }
        let primary_range = self.selection.range();
        let bytes = self.document.slice(primary_range.clone())?;
        let query =
            String::from_utf8(bytes.into_owned()).map_err(|_| FerriteError::InvalidUtf8 {
                offset: primary_range.start,
            })?;
        if query.is_empty() {
            return Ok(false);
        }
        let existing: Vec<Range<usize>> =
            self.selections().into_iter().map(|s| s.range()).collect();
        let max_end = existing.iter().map(|range| range.end).max().unwrap_or(0);
        let matches = find_all(
            &self.document,
            &query,
            &SearchOptions {
                case_sensitive: true,
                ..SearchOptions::default()
            },
        )?;
        let overlaps = |candidate: &Range<usize>| {
            existing.iter().any(|range| {
                candidate.start < range.end && range.start < candidate.end
                    || (candidate.is_empty() && candidate.start == range.start)
            })
        };
        let next = matches
            .iter()
            .map(|found| found.range())
            .filter(|range| !overlaps(range))
            .min_by_key(|range| (range.start < max_end, range.start));
        let Some(next) = next else {
            return Ok(false);
        };
        self.extra_selections.push(self.selection);
        self.extra_selections.sort_by_key(Selection::start);
        self.selection = Selection::new(next.start, next.end);
        self.desired_col = None;
        self.undo.break_group();
        Ok(true)
    }

    /// Replaces the selection set with the given non-overlapping ranges.
    ///
    /// Returns the number of selections actually installed (capped at
    /// `max_selections`). Used by "select all matches".
    ///
    /// # Errors
    ///
    /// Returns an error when a range lies outside the document or on a
    /// non-character boundary.
    pub fn select_ranges(
        &mut self,
        ranges: &[Range<usize>],
        max_selections: usize,
    ) -> Result<usize> {
        let len = self.document.len();
        let mut accepted: Vec<Selection> = Vec::new();
        for range in ranges {
            if accepted.len() >= max_selections {
                break;
            }
            if range.start > range.end || range.end > len {
                return Err(FerriteError::OutOfBounds {
                    start: range.start,
                    end: range.end,
                    len,
                });
            }
            if !self.document.is_char_boundary(range.start) {
                return Err(FerriteError::NotCharBoundary {
                    offset: range.start,
                    len,
                });
            }
            if !self.document.is_char_boundary(range.end) {
                return Err(FerriteError::NotCharBoundary {
                    offset: range.end,
                    len,
                });
            }
            let selection = Selection::new(range.start, range.end);
            if accepted
                .last()
                .is_some_and(|previous| previous.end() > selection.start())
            {
                continue;
            }
            accepted.push(selection);
        }
        let count = accepted.len();
        if accepted.is_empty() {
            self.extra_selections.clear();
            return Ok(0);
        }
        self.selection = accepted.remove(accepted.len() - 1);
        self.extra_selections = accepted;
        self.desired_col = None;
        self.undo.break_group();
        Ok(count)
    }

    /// Finds the identifier-like word around `offset` (matching VS Code's
    /// select-next behavior when no text is selected).
    fn word_range_at(&self, offset: usize) -> Option<Range<usize>> {
        let line = self.document.line_of_offset(offset);
        let content = self.document.line_content_range(line).ok()?;
        let text = self.document.read_line_text(line).ok()?;
        let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
        let mut local = offset.saturating_sub(content.start).min(text.len());
        while local > 0 && !text.is_char_boundary(local) {
            local -= 1;
        }
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let probe = if local < text.len() {
            chars
                .iter()
                .position(|(index, _)| *index == local)
                .or_else(|| chars.iter().rposition(|(index, _)| *index < local))
        } else {
            chars.len().checked_sub(1)
        }?;
        let (_, ch) = chars[probe];
        let word_index = if is_word(ch) {
            probe
        } else if probe > 0 && is_word(chars[probe - 1].1) {
            probe - 1
        } else {
            return None;
        };
        let mut start_idx = word_index;
        while start_idx > 0 && is_word(chars[start_idx - 1].1) {
            start_idx -= 1;
        }
        let mut end_idx = word_index;
        while end_idx + 1 < chars.len() && is_word(chars[end_idx + 1].1) {
            end_idx += 1;
        }
        let start = content.start + chars[start_idx].0;
        let end = content.start
            + chars
                .get(end_idx + 1)
                .map_or(text.len(), |(index, _)| *index);
        Some(start..end)
    }

    /// Returns the offset of the opening/closing bracket matching the one
    /// adjacent to the caret (checking the byte at the caret first, then the
    /// byte before it). Bracket types must match and nesting is respected.
    #[must_use]
    pub fn matching_bracket_pair(&self) -> Option<(usize, usize)> {
        let document = &self.document;
        let caret = self.caret();
        let mut candidate: Option<(usize, u8)> = None;
        for offset in [caret, caret.saturating_sub(1)] {
            if offset >= document.len() {
                continue;
            }
            if let Ok(slice) = document.slice(offset..offset.saturating_add(1)) {
                if let Some(&byte) = slice.first() {
                    if matches!(byte, b'(' | b')' | b'[' | b']' | b'{' | b'}') {
                        candidate = Some((offset, byte));
                        break;
                    }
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
        let scan_start = document.line_full_range(start_line).map_or(0, |r| r.start);
        let mut scan_end = document
            .line_full_range(end_line)
            .map_or(document.len(), |r| r.end)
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
        let brackets_match = |open: u8, close: u8| {
            matches!((open, close), (b'(', b')') | (b'[', b']') | (b'{', b'}'))
        };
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

    /// Moves the caret to the matching bracket, if the caret is next to one.
    /// Returns `true` when a jump occurred.
    ///
    /// # Errors
    ///
    /// Propagates caret placement errors.
    pub fn jump_to_matching_bracket(&mut self) -> Result<bool> {
        let Some((open, close)) = self.matching_bracket_pair() else {
            return Ok(false);
        };
        let caret = self.caret();
        let adjacent_open = caret == open || caret.saturating_sub(1) == open;
        let adjacent_close = caret == close || caret.saturating_sub(1) == close;
        let target = if adjacent_open && !adjacent_close {
            close
        } else if adjacent_close && !adjacent_open {
            open
        } else if caret <= open {
            close
        } else {
            open
        };
        self.set_caret(target)?;
        Ok(true)
    }

    /// Returns the caret (selection head) offset.
    #[must_use]
    pub fn caret(&self) -> usize {
        self.selection.head
    }

    /// Returns `true` if the document has unsaved changes.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Overrides the unsaved-changes flag.
    ///
    /// Used when restoring a session snapshot so buffers that had unsaved
    /// edits when the application closed come back marked as modified.
    pub fn set_dirty(&mut self, dirty: bool) {
        self.dirty = dirty;
        if dirty {
            // Unknown disk state: keep the document dirty across any undo/redo
            // until it is explicitly saved again.
            self.saved_state_id = 0;
        } else {
            self.saved_state_id = self.state_id;
        }
    }

    /// Overrides the line ending used for newly inserted line breaks.
    ///
    /// Changing the line ending marks the document as modified so that saving
    /// rewrites the file with the selected style.
    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        if self.document.line_ending() != line_ending {
            self.document.set_line_ending(line_ending);
            self.mark_state_changed();
        }
    }

    /// Selects the encoding used when the document is saved.
    ///
    /// The in-memory text is always UTF-8; changing the encoding only affects
    /// how the next save encodes it, and marks the document as modified.
    pub fn set_encoding(&mut self, encoding: Encoding) {
        if self.document.encoding() != encoding {
            self.document.set_encoding(encoding);
            self.mark_state_changed();
        }
    }

    /// Returns the number of spaces a tab stop represents.
    #[must_use]
    pub fn tab_width(&self) -> usize {
        self.tab_width
    }

    /// Sets the tab width, clamped to `1..=16`.
    pub fn set_tab_width(&mut self, tab_width: usize) {
        self.tab_width = tab_width.clamp(1, 16);
    }

    /// Returns `true` when indentation is written with tab characters.
    #[must_use]
    pub fn indent_with_tabs(&self) -> bool {
        self.indent_with_tabs
    }

    /// Chooses whether Tab and indentation use tab characters instead of
    /// spaces.
    pub fn set_indent_with_tabs(&mut self, indent_with_tabs: bool) {
        self.indent_with_tabs = indent_with_tabs;
    }

    /// Returns `true` when Enter adds a level after an opening bracket.
    #[must_use]
    pub fn smart_indent(&self) -> bool {
        self.smart_indent
    }

    /// Enables or disables bracket-aware indentation on Enter.
    pub fn set_smart_indent(&mut self, smart_indent: bool) {
        self.smart_indent = smart_indent;
    }

    /// Returns `true` when Enter adds a level after a trailing colon.
    #[must_use]
    pub fn indent_after_colon(&self) -> bool {
        self.indent_after_colon
    }

    /// Enables or disables indentation after a trailing colon (Python, YAML).
    pub fn set_indent_after_colon(&mut self, indent_after_colon: bool) {
        self.indent_after_colon = indent_after_colon;
    }

    /// Returns the single indentation unit: one tab or `tab_width` spaces.
    #[must_use]
    pub fn indent_unit(&self) -> String {
        if self.indent_with_tabs {
            "\t".to_owned()
        } else {
            " ".repeat(self.tab_width)
        }
    }

    /// Returns `true` if an undo step is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.undo.can_undo()
    }

    /// Returns `true` if a redo step is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.undo.can_redo()
    }

    /// Returns the number of entries on the undo stack (diagnostics/tests).
    #[must_use]
    pub fn undo_depth(&self) -> usize {
        self.undo.undo_len()
    }

    /// Returns a monotonically increasing counter that changes on every edit,
    /// undo and redo.
    ///
    /// UI layers use it to invalidate caches derived from the document text
    /// (syntax highlighting, folding, minimaps) without diffing the buffer.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Returns the byte offset at which the most recent effective change
    /// started.
    ///
    /// For undo and redo this is the smallest offset touched by the restored
    /// or re-applied undo group, so caches covering lines after
    /// `document().line_of_offset(last_edit_offset())` can be dropped while
    /// earlier lines stay valid.
    #[must_use]
    pub fn last_edit_offset(&self) -> usize {
        self.last_edit_offset
    }

    /// Sets the selection after validating that both ends are character
    /// boundaries inside the document.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::OutOfBounds`] or [`FerriteError::NotCharBoundary`].
    pub fn set_selection(&mut self, anchor: usize, head: usize) -> Result<()> {
        let len = self.document.len();
        for offset in [anchor, head] {
            if offset > len {
                return Err(FerriteError::OutOfBounds {
                    start: offset,
                    end: offset,
                    len,
                });
            }
            if !self.document.is_char_boundary(offset) {
                return Err(FerriteError::NotCharBoundary { offset, len });
            }
        }
        if self.selection != Selection::new(anchor, head) {
            self.undo.break_group();
        }
        self.extra_selections.clear();
        self.selection = Selection::new(anchor, head);
        self.desired_col = None;
        Ok(())
    }

    /// Collapses the selection to a caret at `offset`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Editor::set_selection`].
    pub fn set_caret(&mut self, offset: usize) -> Result<()> {
        self.set_selection(offset, offset)
    }

    /// Selects the whole document.
    pub fn select_all(&mut self) {
        let len = self.document.len();
        self.undo.break_group();
        self.extra_selections.clear();
        self.selection = Selection::new(0, len);
        self.desired_col = None;
    }

    /// Selects `range`.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Editor::set_selection`].
    pub fn select_range(&mut self, range: Range<usize>) -> Result<()> {
        self.set_selection(range.start, range.end)
    }

    /// Returns the selected text, or `None` when the primary selection is
    /// empty. With multiple cursors the selected fragments are joined with
    /// newlines in document order.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        if self.extra_selections.is_empty() {
            if self.selection.is_empty() {
                return None;
            }
            let range = self.selection.range();
            let bytes = self.document.slice(range).ok()?.into_owned();
            return String::from_utf8(bytes).ok();
        }
        let selections = self.selections();
        let mut parts: Vec<String> = Vec::with_capacity(selections.len());
        for selection in selections {
            if selection.is_empty() {
                continue;
            }
            let bytes = self.document.slice(selection.range()).ok()?.into_owned();
            parts.push(String::from_utf8(bytes).ok()?);
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n"))
        }
    }

    /// Breaks the current undo coalescing group.
    pub fn break_undo_group(&mut self) {
        self.undo.break_group();
    }

    /// Returns the zero-based line and byte column of the caret.
    #[must_use]
    pub fn caret_line_col(&self) -> (usize, usize) {
        self.document.line_col(self.caret()).unwrap_or((0, 0))
    }

    // ------------------------------------------------------------------
    // Caret movement
    // ------------------------------------------------------------------

    /// Moves the caret according to `motion`.
    ///
    /// When `extend` is `true` the selection anchor stays fixed and the
    /// selection head moves; otherwise the selection collapses at the new
    /// caret position.
    pub fn move_caret(&mut self, motion: Motion, extend: bool) {
        let head = self.selection.head;
        let new_head: usize;
        let mut new_desired: Option<usize> = None;

        match motion {
            Motion::Left => new_head = self.step_left(head),
            Motion::Right => new_head = self.step_right(head),
            Motion::WordLeft => new_head = self.step_word_left(head),
            Motion::WordRight => new_head = self.step_word_right(head),
            Motion::Home => {
                new_head = self
                    .document
                    .line_content_range(self.document.line_of_offset(head))
                    .map(|range| range.start)
                    .unwrap_or(head);
            }
            Motion::End => {
                new_head = self
                    .document
                    .line_content_range(self.document.line_of_offset(head))
                    .map(|range| range.end)
                    .unwrap_or(head);
            }
            Motion::DocStart => new_head = 0,
            Motion::DocEnd => new_head = self.document.len(),
            Motion::Up => {
                let desired = self.desired_col.unwrap_or_else(|| self.display_col(head));
                new_head = self.move_to_relative_line(head, -1, desired);
                new_desired = Some(desired);
            }
            Motion::Down => {
                let desired = self.desired_col.unwrap_or_else(|| self.display_col(head));
                new_head = self.move_to_relative_line(head, 1, desired);
                new_desired = Some(desired);
            }
            Motion::PageUp(lines) => {
                let desired = self.desired_col.unwrap_or_else(|| self.display_col(head));
                let delta = isize::try_from(lines).unwrap_or(isize::MAX).max(1);
                new_head = self.move_to_relative_line(head, -delta, desired);
                new_desired = Some(desired);
            }
            Motion::PageDown(lines) => {
                let desired = self.desired_col.unwrap_or_else(|| self.display_col(head));
                let delta = isize::try_from(lines).unwrap_or(isize::MAX).max(1);
                new_head = self.move_to_relative_line(head, delta, desired);
                new_desired = Some(desired);
            }
        }

        self.desired_col = new_desired;
        self.extra_selections.clear();
        let new_selection = if extend {
            Selection::new(self.selection.anchor, new_head)
        } else {
            Selection::caret(new_head)
        };
        if new_selection != self.selection {
            self.undo.break_group();
            self.selection = new_selection;
        }
    }

    /// Computes the display column (tabs expanded, wide characters count as 2)
    /// for a byte offset on its line.
    #[must_use]
    pub fn display_col(&self, offset: usize) -> usize {
        let line = self.document.line_of_offset(offset);
        let Ok(range) = self.document.line_content_range(line) else {
            return 0;
        };
        let Ok(text) = self.document.read_line_text(line) else {
            return 0;
        };
        let prefix_len = offset.saturating_sub(range.start).min(text.len());
        let mut prefix = text.get(..prefix_len).unwrap_or(&text);
        while !prefix.is_char_boundary(prefix.len()) {
            prefix = prefix.get(..prefix.len().saturating_sub(1)).unwrap_or("");
        }
        let mut col = 0usize;
        for grapheme in prefix.graphemes(true) {
            col = col.saturating_add(grapheme_width(grapheme, col, self.tab_width));
        }
        col
    }

    fn offset_for_display_col(&self, line: usize, target_col: usize) -> usize {
        let Ok(range) = self.document.line_content_range(line) else {
            return 0;
        };
        let Ok(text) = self.document.read_line_text(line) else {
            return range.start;
        };
        let mut col = 0usize;
        for (index, grapheme) in text.grapheme_indices(true) {
            let width = grapheme_width(grapheme, col, self.tab_width);
            if col.saturating_add(width) > target_col {
                return range.start + index;
            }
            col = col.saturating_add(width);
            if col == target_col {
                return range.start + index + grapheme.len();
            }
        }
        range.end
    }

    fn move_to_relative_line(&self, offset: usize, delta: isize, desired_col: usize) -> usize {
        let current = self.document.line_of_offset(offset);
        let last = self.document.line_count().saturating_sub(1);
        let target = if delta >= 0 {
            current.saturating_add(delta.unsigned_abs()).min(last)
        } else {
            current.saturating_sub(delta.unsigned_abs())
        };
        self.offset_for_display_col(target, desired_col)
    }

    fn step_right(&self, offset: usize) -> usize {
        let len = self.document.len();
        if offset >= len {
            return len;
        }
        let mut end = offset.saturating_add(64).min(len);
        while end > offset && !self.document.is_char_boundary(end) {
            end -= 1;
        }
        if end == offset {
            end = len;
        }
        let Ok(bytes) = self.document.slice(offset..end) else {
            return offset;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return offset;
        };
        match text.graphemes(true).next() {
            Some(grapheme) => offset.saturating_add(grapheme.len()).min(len),
            None => end,
        }
    }

    fn step_left(&self, offset: usize) -> usize {
        if offset == 0 {
            return 0;
        }
        let mut start = offset.saturating_sub(64);
        while start < offset && !self.document.is_char_boundary(start) {
            start += 1;
        }
        let Ok(bytes) = self.document.slice(start..offset) else {
            return offset;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return offset;
        };
        match text.graphemes(true).next_back() {
            Some(grapheme) => offset.saturating_sub(grapheme.len()),
            None => start,
        }
    }

    fn step_word_right(&self, offset: usize) -> usize {
        let len = self.document.len();
        if offset >= len {
            return len;
        }
        let mut end = offset.saturating_add(1024).min(len);
        while end > offset && !self.document.is_char_boundary(end) {
            end -= 1;
        }
        let Ok(bytes) = self.document.slice(offset..end) else {
            return offset;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return offset;
        };
        let mut chars = text.char_indices().peekable();
        let Some(&(_, first_char)) = chars.peek() else {
            return offset;
        };
        let first_class = char_class(first_char);
        while let Some(&(_, ch)) = chars.peek() {
            if char_class(ch) == first_class {
                chars.next();
            } else {
                break;
            }
        }
        if first_class != CharClass::Whitespace {
            while let Some(&(_, ch)) = chars.peek() {
                if char_class(ch) == CharClass::Whitespace {
                    chars.next();
                } else {
                    break;
                }
            }
        }
        match chars.peek() {
            Some(&(index, _)) => offset.saturating_add(index),
            None => end,
        }
    }

    fn step_word_left(&self, offset: usize) -> usize {
        if offset == 0 {
            return 0;
        }
        let mut start = offset.saturating_sub(1024);
        while start < offset && !self.document.is_char_boundary(start) {
            start += 1;
        }
        let Ok(bytes) = self.document.slice(start..offset) else {
            return offset;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return offset;
        };
        let mut cursor = text.len();
        // First skip whitespace immediately before the caret.
        while let Some((index, ch)) = text
            .get(..cursor)
            .and_then(|prefix| prefix.char_indices().next_back())
        {
            if char_class(ch) == CharClass::Whitespace {
                cursor = index;
            } else {
                break;
            }
        }
        // Then skip one run of word or punctuation characters.
        let run_class = text
            .get(..cursor)
            .and_then(|prefix| prefix.chars().next_back())
            .map(char_class);
        if let Some(class) = run_class {
            while let Some((index, ch)) = text
                .get(..cursor)
                .and_then(|prefix| prefix.char_indices().next_back())
            {
                if char_class(ch) == class {
                    cursor = index;
                } else {
                    break;
                }
            }
        }
        start.saturating_add(cursor)
    }

    // ------------------------------------------------------------------
    // Editing
    // ------------------------------------------------------------------

    /// Inserts text at the caret, replacing the selection first.
    ///
    /// Consecutive single-point insertions coalesce into one undo step.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors (for example if the document is too large).
    pub fn insert_text(&mut self, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        if self.has_multiple_selections() {
            let edits = self
                .selections()
                .into_iter()
                .map(|selection| (selection.range(), text.to_owned()))
                .collect();
            return self.replace_multi_edits(edits);
        }
        let range = self.selection.range();
        let coalesce = self.selection.is_empty();
        self.apply_replace(range, text, EditKind::Insert, coalesce)
    }

    /// Inserts pasted text at the caret as a standalone undo step.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn paste_text(&mut self, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        if self.has_multiple_selections() {
            let edits = self
                .selections()
                .into_iter()
                .map(|selection| (selection.range(), text.to_owned()))
                .collect();
            return self.replace_multi_edits(edits);
        }
        let range = self.selection.range();
        self.apply_replace(range, text, EditKind::Other, false)
    }

    /// Applies one replacement per cursor and collapses every cursor after
    /// its inserted text. `edits` must not overlap.
    fn replace_multi_edits(&mut self, mut edits: Vec<(Range<usize>, String)>) -> Result<()> {
        if edits.is_empty() {
            return Ok(());
        }
        edits.sort_by_key(|(range, _)| range.start);
        let refs: Vec<(Range<usize>, &str)> = edits
            .iter()
            .map(|(range, text)| (range.clone(), text.as_str()))
            .collect();
        self.replace_many(&refs)?;
        let mut delta: isize = 0;
        let mut new_selections = Vec::with_capacity(edits.len());
        for (range, text) in &edits {
            let start = (range.start as isize + delta).max(0) as usize;
            let end = start.saturating_add(text.len());
            new_selections.push(Selection::caret(end));
            delta += text.len() as isize - (range.end.saturating_sub(range.start)) as isize;
        }
        self.assign_multi_selections(new_selections);
        Ok(())
    }

    /// Installs `selections` as the active multi-cursor set, dropping exact
    /// duplicates and making the last range the primary selection.
    fn assign_multi_selections(&mut self, mut selections: Vec<Selection>) {
        if selections.is_empty() {
            self.extra_selections.clear();
            return;
        }
        selections.sort_by_key(Selection::start);
        let mut unique: Vec<Selection> = Vec::with_capacity(selections.len());
        for selection in selections {
            if unique.last().is_some_and(|previous| {
                previous.start() == selection.start() && previous.end() == selection.end()
            }) {
                continue;
            }
            unique.push(selection);
        }
        if let Some(primary) = unique.pop() {
            self.selection = primary;
        }
        self.extra_selections = unique;
        self.desired_col = None;
        self.undo.break_group();
    }

    /// Replaces the entire document with `text` as a single undo step.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn replace_entire_text(&mut self, text: &str) -> Result<()> {
        self.undo.begin_group();
        let result = self.apply_replace(0..self.document.len(), text, EditKind::Other, false);
        self.undo.end_group();
        result
    }

    /// Deletes the selection, or one grapheme before the caret.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn backspace(&mut self) -> Result<()> {
        if self.has_multiple_selections() {
            let ranges: Vec<Range<usize>> = self
                .selections()
                .into_iter()
                .filter_map(|selection| {
                    if !selection.is_empty() {
                        Some(selection.range())
                    } else {
                        let caret = selection.head;
                        (caret > 0).then(|| self.step_left(caret)..caret)
                    }
                })
                .collect();
            return self.replace_multi_edits(
                ranges
                    .into_iter()
                    .map(|range| (range, String::new()))
                    .collect(),
            );
        }
        if !self.selection.is_empty() {
            let range = self.selection.range();
            return self.apply_replace(range, "", EditKind::Other, false);
        }
        let caret = self.caret();
        if caret == 0 {
            return Ok(());
        }
        let previous = self.step_left(caret);
        self.apply_replace(previous..caret, "", EditKind::DeleteBackward, true)
    }

    /// Deletes the selection, or one grapheme after the caret.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn delete_forward(&mut self) -> Result<()> {
        if self.has_multiple_selections() {
            let ranges: Vec<Range<usize>> = self
                .selections()
                .into_iter()
                .filter_map(|selection| {
                    if !selection.is_empty() {
                        Some(selection.range())
                    } else {
                        let caret = selection.head;
                        let next = self.step_right(caret);
                        (next > caret).then_some(caret..next)
                    }
                })
                .collect();
            return self.replace_multi_edits(
                ranges
                    .into_iter()
                    .map(|range| (range, String::new()))
                    .collect(),
            );
        }
        if !self.selection.is_empty() {
            let range = self.selection.range();
            return self.apply_replace(range, "", EditKind::Other, false);
        }
        let caret = self.caret();
        let next = self.step_right(caret);
        if next == caret {
            return Ok(());
        }
        self.apply_replace(caret..next, "", EditKind::DeleteForward, true)
    }

    /// Inserts a line break followed by the indentation of the current line.
    ///
    /// When `smart_indent` is enabled, a line ending in an opening bracket
    /// indents one extra level; if the line also closes that bracket right
    /// after the caret, the closing bracket moves to its own line at the base
    /// indentation. `indent_after_colon` applies the same extra level after a
    /// trailing `:` (Python, YAML).
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn insert_newline(&mut self) -> Result<()> {
        if self.has_multiple_selections() {
            let eol = self.document.line_ending().as_str().to_owned();
            let mut edits = Vec::new();
            for selection in self.selections() {
                let range = selection.range();
                let caret = selection.head.max(range.start);
                let line = self.document.line_of_offset(caret);
                let indent = self.indent_prefix(line, caret);
                let mut text = String::with_capacity(eol.len() + indent.len());
                text.push_str(&eol);
                text.push_str(&indent);
                edits.push((range, text));
            }
            return self.replace_multi_edits(edits);
        }
        let range = self.selection.range();
        let caret = self.caret();
        let line = self.document.line_of_offset(caret);
        let indent = self.indent_prefix(line, caret);
        let eol = self.document.line_ending().as_str();
        if range.is_empty() && (self.smart_indent || self.indent_after_colon) {
            let Ok(content) = self.document.line_content_range(line) else {
                return self.apply_replace(range, eol, EditKind::Other, false);
            };
            let Ok(text) = self.document.read_line_text(line) else {
                return self.apply_replace(range, eol, EditKind::Other, false);
            };
            let local = caret
                .saturating_sub(content.start)
                .min(text.len())
                .min(text.len());
            let mut before_len = local;
            while before_len > 0 && !text.is_char_boundary(before_len) {
                before_len -= 1;
            }
            let (before, after) = text.split_at(before_len);
            let trimmed = before.trim_end();
            let open = trimmed
                .chars()
                .last()
                .filter(|ch| matches!(ch, '{' | '[' | '('));
            let colon = self.indent_after_colon && trimmed.ends_with(':');
            let unit = self.indent_unit();
            if open.is_some() || colon {
                let mut text_out = String::with_capacity(eol.len() * 2 + indent.len() * 2);
                text_out.push_str(eol);
                text_out.push_str(&indent);
                text_out.push_str(&unit);
                let closes_on_next = open
                    .and_then(|ch| match ch {
                        '{' => Some('}'),
                        '[' => Some(']'),
                        '(' => Some(')'),
                        _ => None,
                    })
                    .filter(|close| after.trim_start().starts_with(*close));
                if closes_on_next.is_some() {
                    text_out.push_str(eol);
                    text_out.push_str(&indent);
                }
                self.apply_replace(range, &text_out, EditKind::Other, false)?;
                if closes_on_next.is_some() {
                    let body_caret = caret
                        .saturating_add(eol.len())
                        .saturating_add(indent.len())
                        .saturating_add(unit.len());
                    self.set_caret(body_caret)?;
                }
                return Ok(());
            }
        }
        let mut text = String::with_capacity(eol.len() + indent.len());
        text.push_str(eol);
        text.push_str(&indent);
        self.apply_replace(range, &text, EditKind::Other, false)
    }

    fn indent_prefix(&self, line: usize, caret: usize) -> String {
        let Ok(range) = self.document.line_content_range(line) else {
            return String::new();
        };
        let Ok(text) = self.document.read_line_text(line) else {
            return String::new();
        };
        let limit = caret
            .saturating_sub(range.start)
            .min(text.len())
            .min(text.len());
        let prefix = text.get(..limit).unwrap_or(&text);
        prefix
            .chars()
            .take_while(|ch| *ch == ' ' || *ch == '\t')
            .collect()
    }

    /// Handles the Tab key: indents selected lines, or inserts spaces to the
    /// next tab stop at the caret.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn insert_tab(&mut self) -> Result<()> {
        if self.has_multiple_selections() {
            let unit = if self.indent_with_tabs {
                "\t".to_owned()
            } else {
                " ".repeat(self.tab_width.max(1))
            };
            return self.insert_text(&unit);
        }
        if self.selection_spans_lines() {
            return self.indent_lines();
        }
        let text = if self.indent_with_tabs {
            "\t".to_owned()
        } else {
            let col = self.display_col(self.caret());
            let spaces = self.tab_width.saturating_sub(col % self.tab_width).max(1);
            " ".repeat(spaces)
        };
        let range = self.selection.range();
        self.apply_replace(range, &text, EditKind::Other, false)
    }

    /// Removes one indentation level from every line touched by the selection.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn unindent_lines(&mut self) -> Result<()> {
        let (start_line, end_line) = self.selected_line_bounds();
        let original = self.selection;
        let had_selection = !original.is_empty();
        let caret_line = self.document.line_of_offset(original.head);
        let caret_col = self
            .document
            .line_col(original.head)
            .map(|(_, col)| col)
            .unwrap_or(0);
        let mut caret_removed = 0usize;
        self.undo.begin_group();
        for line in (start_line..=end_line).rev() {
            let Ok(range) = self.document.line_content_range(line) else {
                continue;
            };
            let Ok(text) = self.document.read_line_text(line) else {
                continue;
            };
            let remove = if text.starts_with('\t') {
                1
            } else {
                text.bytes()
                    .take(self.tab_width)
                    .take_while(|byte| *byte == b' ')
                    .count()
            };
            if remove > 0 {
                if line == caret_line {
                    caret_removed = remove;
                }
                let result = self.apply_replace(
                    range.start..range.start + remove,
                    "",
                    EditKind::Other,
                    false,
                );
                if let Err(err) = result {
                    self.undo.end_group();
                    return Err(err);
                }
            }
        }
        self.undo.end_group();
        if had_selection {
            self.reselect_lines(start_line, end_line)?;
        } else if let Ok(range) = self.document.line_content_range(caret_line) {
            let target = range
                .start
                .saturating_add(caret_col.saturating_sub(caret_removed))
                .min(range.end);
            self.set_caret(target)?;
        }
        Ok(())
    }

    /// Adds one indentation level to every line touched by the selection.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn indent_lines(&mut self) -> Result<()> {
        let (start_line, end_line) = self.selected_line_bounds();
        let original = self.selection;
        let had_selection = !original.is_empty();
        let indent = self.indent_unit();
        let caret_delta = if had_selection { 0 } else { indent.len() };
        self.undo.begin_group();
        for line in (start_line..=end_line).rev() {
            let Ok(range) = self.document.line_content_range(line) else {
                continue;
            };
            let result =
                self.apply_replace(range.start..range.start, &indent, EditKind::Other, false);
            if let Err(err) = result {
                self.undo.end_group();
                return Err(err);
            }
        }
        self.undo.end_group();
        if had_selection {
            self.reselect_lines(start_line, end_line)?;
        } else {
            let target = original.head.saturating_add(caret_delta);
            self.set_caret(target)?;
        }
        Ok(())
    }

    /// Duplicates the lines touched by the selection, or the caret line when
    /// the selection is collapsed.
    ///
    /// The duplicated block is inserted directly below the original. With a
    /// collapsed selection the caret follows the original column on the copy;
    /// with a non-empty selection the copy stays selected.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn duplicate_lines(&mut self) -> Result<()> {
        let (start_line, end_line) = self.selected_line_bounds();
        let line_count = self.document.line_count();
        let Ok(start_range) = self.document.line_content_range(start_line) else {
            return Ok(());
        };
        let block_end = if end_line + 1 < line_count {
            self.document
                .line_content_range(end_line + 1)
                .map(|range| range.start)
                .unwrap_or_else(|_| self.document.len())
        } else {
            self.document.len()
        };
        let block_bytes = self.document.slice(start_range.start..block_end)?;
        let block = std::str::from_utf8(&block_bytes).map_err(|_| FerriteError::InvalidUtf8 {
            offset: start_range.start,
        })?;
        let eol = self.document.line_ending().as_str();
        let line_span = end_line.saturating_sub(start_line).saturating_add(1);
        let had_selection = !self.selection.is_empty();
        let original_caret = self.document.line_col(self.caret()).ok();
        let mut inserted = String::with_capacity(block.len() + eol.len() + 2);
        if end_line + 1 == line_count && !block.ends_with('\n') && !block.ends_with('\r') {
            inserted.push_str(eol);
        }
        inserted.push_str(block);
        let inserted_len = inserted.len();
        self.replace_range(block_end..block_end, &inserted)?;
        if had_selection {
            self.reselect_lines(start_line + line_span, end_line + line_span)?;
        } else if let Some((line, byte_col)) = original_caret {
            let target_line = line
                .saturating_add(line_span)
                .min(self.document.line_count().saturating_sub(1));
            let target = self
                .document
                .offset_at_line_col(target_line, byte_col)
                .unwrap_or(block_end + inserted_len);
            self.set_caret(target)?;
        }
        Ok(())
    }

    /// Deletes every line touched by the selection, or the caret line when the
    /// selection is collapsed.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn delete_lines(&mut self) -> Result<()> {
        let (start_line, end_line) = self.selected_line_bounds();
        let line_count = self.document.line_count();
        if line_count == 0 {
            return Ok(());
        }
        let Ok(start_range) = self.document.line_content_range(start_line) else {
            return Ok(());
        };
        let end_offset = if end_line + 1 < line_count {
            self.document
                .line_content_range(end_line + 1)
                .map(|range| range.start)
                .unwrap_or_else(|_| self.document.len())
        } else {
            self.document.len()
        };
        let start_offset = if end_line + 1 >= line_count && start_line > 0 {
            self.document
                .line_content_range(start_line - 1)
                .map(|range| range.end)
                .unwrap_or(start_range.start)
        } else {
            start_range.start
        };
        self.replace_range(start_offset..end_offset, "")?;
        let target = start_offset.min(self.document.len());
        self.set_caret(target)?;
        Ok(())
    }

    /// Moves the selected (or caret) lines one line up.
    ///
    /// Moving the first line is a no-op.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn move_lines_up(&mut self) -> Result<()> {
        self.move_lines(true)
    }

    /// Moves the selected (or caret) lines one line down.
    ///
    /// Moving the last line is a no-op.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn move_lines_down(&mut self) -> Result<()> {
        self.move_lines(false)
    }

    fn move_lines(&mut self, up: bool) -> Result<()> {
        let (start_line, end_line) = self.selected_line_bounds();
        let line_count = self.document.line_count();
        let (range_start, range_end, moved_start, moved_end) = if up {
            if start_line == 0 {
                return Ok(());
            }
            (start_line - 1, end_line, start_line - 1, end_line - 1)
        } else {
            if end_line.saturating_add(1) >= line_count {
                return Ok(());
            }
            (start_line, end_line + 1, start_line + 1, end_line + 1)
        };
        let Ok(first_range) = self.document.line_content_range(range_start) else {
            return Ok(());
        };
        let span_end = if range_end + 1 < line_count {
            self.document
                .line_content_range(range_end + 1)
                .map(|range| range.start)
                .unwrap_or_else(|_| self.document.len())
        } else {
            self.document.len()
        };
        let mut contents = Vec::with_capacity(range_end.saturating_sub(range_start) + 1);
        for line in range_start..=range_end {
            contents.push(self.document.read_line_text(line)?);
        }
        if up {
            if contents.is_empty() {
                return Ok(());
            }
            let neighbor = contents.remove(0);
            contents.push(neighbor);
        } else {
            let Some(neighbor) = contents.pop() else {
                return Ok(());
            };
            contents.insert(0, neighbor);
        }
        let eol = self.document.line_ending().as_str();
        let mut new_text = contents.join(eol);
        if range_end + 1 < line_count {
            new_text.push_str(eol);
        }
        let had_selection = !self.selection.is_empty();
        let original_caret = self.document.line_col(self.caret()).ok();
        let span_start = first_range.start;
        self.replace_range(span_start..span_end, &new_text)?;
        if had_selection {
            self.reselect_lines(moved_start, moved_end)?;
        } else if let Some((line, byte_col)) = original_caret {
            let shift: isize = if up { -1 } else { 1 };
            let target_line = if shift < 0 {
                line.saturating_sub(shift.unsigned_abs())
            } else {
                line.saturating_add(shift.unsigned_abs())
            };
            let target = self
                .document
                .offset_at_line_col(target_line, byte_col)
                .unwrap_or(span_start);
            self.set_caret(target)?;
        }
        Ok(())
    }

    /// Comments or uncomments every non-blank line touched by the selection
    /// using `prefix` (for example `//` or `#`).
    ///
    /// Lines are considered commented when every non-blank selected line
    /// starts with `prefix` after its indentation. A single space after the
    /// prefix is added and removed together with it.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn toggle_line_comment(&mut self, prefix: &str) -> Result<()> {
        if prefix.is_empty() {
            return Ok(());
        }
        let (start_line, end_line) = self.selected_line_bounds();
        let mut lines: Vec<(usize, String, usize, usize)> = Vec::new();
        for line in start_line..=end_line {
            let Ok(text) = self.document.read_line_text(line) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            let indent = text.len() - text.trim_start().len();
            let len = text.len();
            lines.push((line, text, indent, len));
        }
        if lines.is_empty() {
            return Ok(());
        }
        let all_commented = lines.iter().all(|(_, text, indent, _)| {
            text.get(*indent..)
                .is_some_and(|rest| rest.starts_with(prefix))
        });
        let mut edits: Vec<(Range<usize>, String, usize, usize)> = Vec::new();
        for (line, text, indent, old_len) in &lines {
            let Ok(content) = self.document.line_content_range(*line) else {
                continue;
            };
            let mut new_text = text.clone();
            if all_commented {
                let remove_len = if text
                    .get(indent.saturating_add(prefix.len())..)
                    .is_some_and(|rest| rest.starts_with(' '))
                {
                    prefix.len() + 1
                } else {
                    prefix.len()
                };
                new_text.replace_range(*indent..indent.saturating_add(remove_len), "");
            } else {
                new_text.insert_str(*indent, &format!("{prefix} "));
            }
            edits.push((content, new_text, *indent, *old_len));
        }
        if edits.is_empty() {
            return Ok(());
        }
        let had_selection = !self.selection.is_empty();
        let original_caret = self.document.line_col(self.caret()).ok();
        self.undo.begin_group();
        let result = (|| -> Result<()> {
            for (range, new_text, _, _) in edits.iter().rev() {
                self.apply_replace(range.clone(), new_text, EditKind::Other, false)?;
            }
            Ok(())
        })();
        self.undo.end_group();
        result?;
        if had_selection {
            self.reselect_lines(start_line, end_line)?;
        } else if let Some((line, byte_col)) = original_caret {
            if let Some((_, _, indent, old_len)) =
                lines.iter().find(|(candidate, _, _, _)| *candidate == line)
            {
                let new_len = self
                    .document
                    .line_content_range(line)
                    .map(|range| range.end.saturating_sub(range.start))
                    .unwrap_or(*old_len);
                let new_col = if new_len >= *old_len {
                    if byte_col >= *indent {
                        byte_col.saturating_add(new_len - old_len)
                    } else {
                        byte_col
                    }
                } else if byte_col <= *indent {
                    byte_col
                } else {
                    byte_col.saturating_sub(old_len - new_len).max(*indent)
                };
                let target = self
                    .document
                    .offset_at_line_col(line, new_col)
                    .unwrap_or_else(|_| {
                        self.document
                            .line_content_range(line)
                            .map(|r| r.start)
                            .unwrap_or(0)
                    });
                self.set_caret(target)?;
            }
        }
        Ok(())
    }

    /// Sorts the lines touched by the selection, or the whole document when
    /// the selection is collapsed.
    ///
    /// A trailing empty line produced by a final line break is kept at the end
    /// rather than participating in the sort.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn sort_lines(&mut self, descending: bool) -> Result<()> {
        self.sort_lines_inner(descending, false)
    }

    /// Sorts touched lines case-insensitively (ASCII and Unicode lowercasing).
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn sort_lines_case_insensitive(&mut self, descending: bool) -> Result<()> {
        self.sort_lines_inner(descending, true)
    }

    fn sort_lines_inner(&mut self, descending: bool, case_insensitive: bool) -> Result<()> {
        let line_count = self.document.line_count();
        if line_count == 0 {
            return Ok(());
        }
        let (start_line, mut end_line) = if self.selection.is_empty() {
            (0, line_count.saturating_sub(1))
        } else {
            self.selected_line_bounds()
        };
        if end_line == line_count.saturating_sub(1) && line_count > 1 {
            if let Ok(text) = self.document.read_line_text(end_line) {
                if text.is_empty() {
                    end_line = end_line.saturating_sub(1);
                }
            }
        }
        if start_line > end_line {
            return Ok(());
        }
        let Ok(first_range) = self.document.line_content_range(start_line) else {
            return Ok(());
        };
        let span_end = if end_line + 1 < line_count {
            self.document
                .line_content_range(end_line + 1)
                .map(|range| range.start)
                .unwrap_or_else(|_| self.document.len())
        } else {
            self.document.len()
        };
        let mut lines = Vec::with_capacity(end_line.saturating_sub(start_line) + 1);
        for line in start_line..=end_line {
            lines.push(self.document.read_line_text(line)?);
        }
        if case_insensitive {
            let mut keyed: Vec<(String, String)> = lines
                .into_iter()
                .map(|line| (line.to_lowercase(), line))
                .collect();
            keyed.sort_by(|left, right| {
                if descending {
                    right.0.cmp(&left.0).then_with(|| right.1.cmp(&left.1))
                } else {
                    left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1))
                }
            });
            lines = keyed.into_iter().map(|(_, line)| line).collect();
        } else if descending {
            lines.sort_by(|left, right| right.cmp(left));
        } else {
            lines.sort();
        }
        let eol = self.document.line_ending().as_str();
        let mut new_text = lines.join(eol);
        if end_line + 1 < line_count {
            new_text.push_str(eol);
        }
        let had_selection = !self.selection.is_empty();
        let original_caret = self.document.line_col(self.caret()).ok();
        let span_start = first_range.start;
        self.replace_range(span_start..span_end, &new_text)?;
        if had_selection {
            self.reselect_lines(start_line, end_line)?;
        } else if let Some((line, byte_col)) = original_caret {
            let target_line = line.min(end_line.max(start_line));
            let target = self
                .document
                .offset_at_line_col(target_line, byte_col)
                .unwrap_or(span_start);
            self.set_caret(target)?;
        }
        Ok(())
    }

    /// Joins selected lines (or the caret line with the next line) into one,
    /// trimming leading whitespace from continuation lines.
    ///
    /// Returns `false` when there is nothing to join.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn join_lines(&mut self) -> Result<bool> {
        let line_count = self.document.line_count();
        if line_count < 2 {
            return Ok(false);
        }
        let had_selection = !self.selection.is_empty();
        let (start_line, mut end_line) = if had_selection {
            self.selected_line_bounds()
        } else {
            let line = self
                .document
                .line_of_offset(self.caret())
                .min(line_count - 1);
            (line, (line + 1).min(line_count - 1))
        };
        if had_selection {
            if end_line == line_count - 1 && line_count > 1 {
                if let Ok(text) = self.document.read_line_text(end_line) {
                    if text.is_empty() {
                        end_line = end_line.saturating_sub(1);
                    }
                }
            }
            if start_line >= end_line {
                return Ok(false);
            }
        } else if start_line + 1 >= line_count {
            return Ok(false);
        }
        let Ok(first_range) = self.document.line_content_range(start_line) else {
            return Ok(false);
        };
        let span_end = if end_line + 1 < line_count {
            self.document
                .line_content_range(end_line + 1)
                .map(|range| range.start)
                .unwrap_or_else(|_| self.document.len())
        } else {
            self.document.len()
        };
        let mut joined = self.document.read_line_text(start_line)?;
        for line in start_line + 1..=end_line {
            let next = self.document.read_line_text(line)?;
            joined.push_str(next.trim_start_matches([' ', '\t']));
        }
        let eol = self.document.line_ending().as_str();
        let mut new_text = joined.clone();
        if end_line + 1 < line_count {
            new_text.push_str(eol);
        }
        let span_start = first_range.start;
        self.replace_range(span_start..span_end, &new_text)?;
        if had_selection {
            self.set_selection(span_start, span_start + joined.len())?;
        } else {
            self.set_caret(span_start + joined.len())?;
        }
        Ok(true)
    }

    /// Removes duplicate lines within the selection, or the whole document
    /// when the selection is collapsed. The first occurrence is kept.
    ///
    /// Returns the number of removed lines.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn remove_duplicate_lines(&mut self) -> Result<usize> {
        let line_count = self.document.line_count();
        if line_count == 0 {
            return Ok(0);
        }
        let had_selection = !self.selection.is_empty();
        let (start_line, mut end_line) = if had_selection {
            self.selected_line_bounds()
        } else {
            (0, line_count.saturating_sub(1))
        };
        if end_line == line_count.saturating_sub(1) && line_count > 1 {
            if let Ok(text) = self.document.read_line_text(end_line) {
                if text.is_empty() {
                    end_line = end_line.saturating_sub(1);
                }
            }
        }
        if start_line > end_line {
            return Ok(0);
        }
        let Ok(first_range) = self.document.line_content_range(start_line) else {
            return Ok(0);
        };
        let span_end = if end_line + 1 < line_count {
            self.document
                .line_content_range(end_line + 1)
                .map(|range| range.start)
                .unwrap_or_else(|_| self.document.len())
        } else {
            self.document.len()
        };
        let mut seen: HashSet<String> = HashSet::new();
        let mut kept: Vec<String> = Vec::new();
        for line in start_line..=end_line {
            let text = self.document.read_line_text(line)?;
            if seen.insert(text.clone()) {
                kept.push(text);
            }
        }
        let total = end_line - start_line + 1;
        let removed = total.saturating_sub(kept.len());
        if removed == 0 {
            return Ok(0);
        }
        if kept.is_empty() {
            return Ok(0);
        }
        let new_end_line = start_line + kept.len() - 1;
        let eol = self.document.line_ending().as_str();
        let mut new_text = kept.join(eol);
        if end_line + 1 < line_count {
            new_text.push_str(eol);
        }
        let original_caret = self.document.line_col(self.caret()).ok();
        self.replace_range(first_range.start..span_end, &new_text)?;
        if had_selection {
            self.reselect_lines(start_line, new_end_line)?;
        } else if let Some((line, byte_col)) = original_caret {
            let target_line = line.clamp(start_line, new_end_line);
            let target = self
                .document
                .offset_at_line_col(target_line, byte_col)
                .unwrap_or(first_range.start);
            self.set_caret(target)?;
        }
        Ok(removed)
    }

    /// Removes leading spaces and tabs from every touched line.
    ///
    /// Returns the number of lines changed.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn trim_leading_whitespace(&mut self) -> Result<usize> {
        let line_count = self.document.line_count();
        if line_count == 0 {
            return Ok(0);
        }
        let (start_line, end_line) = if self.selection.is_empty() {
            (0, line_count.saturating_sub(1))
        } else {
            self.selected_line_bounds()
        };
        let mut removals: Vec<Range<usize>> = Vec::new();
        for line in start_line..=end_line {
            let Ok(content) = self.document.line_content_range(line) else {
                continue;
            };
            let Ok(text) = self.document.read_line_text(line) else {
                continue;
            };
            let trimmed = text.trim_start_matches([' ', '\t']);
            if trimmed.len() < text.len() {
                removals.push(content.start..content.start + (text.len() - trimmed.len()));
            }
        }
        if removals.is_empty() {
            return Ok(0);
        }
        let count = removals.len();
        let original = self.selection;
        self.undo.begin_group();
        let result = (|| -> Result<()> {
            for range in removals.iter().rev() {
                self.apply_replace(range.clone(), "", EditKind::Other, false)?;
            }
            Ok(())
        })();
        self.undo.end_group();
        result?;
        let anchor = remap_offset(original.anchor, &removals);
        let head = remap_offset(original.head, &removals);
        self.set_selection(anchor, head)?;
        Ok(count)
    }

    /// Converts leading indentation on touched lines between tabs and spaces
    /// using the editor's configured tab width.
    ///
    /// Returns the number of lines whose indentation changed.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn convert_indentation(&mut self, use_tabs: bool) -> Result<usize> {
        let line_count = self.document.line_count();
        if line_count == 0 {
            return Ok(0);
        }
        let had_selection = !self.selection.is_empty();
        let (start_line, end_line) = if had_selection {
            self.selected_line_bounds()
        } else {
            (0, line_count.saturating_sub(1))
        };
        let tab_width = self.tab_width.max(1);
        let original_caret = self.document.line_col(self.caret()).ok();
        let mut edits: Vec<(Range<usize>, String, usize, usize, usize)> = Vec::new();
        for line in start_line..=end_line {
            let Ok(content) = self.document.line_content_range(line) else {
                continue;
            };
            let Ok(text) = self.document.read_line_text(line) else {
                continue;
            };
            let leading_len = text.len() - text.trim_start_matches([' ', '\t']).len();
            if leading_len == 0 {
                continue;
            }
            let leading = &text[..leading_len];
            let mut width = 0usize;
            for ch in leading.chars() {
                if ch == '\t' {
                    width = (width / tab_width + 1) * tab_width;
                } else {
                    width = width.saturating_add(1);
                }
            }
            let converted = if use_tabs {
                let tabs = width / tab_width;
                let spaces = width % tab_width;
                let mut out = String::with_capacity(tabs + spaces);
                out.extend(std::iter::repeat('\t').take(tabs));
                out.extend(std::iter::repeat(' ').take(spaces));
                out
            } else {
                " ".repeat(width)
            };
            if converted != leading {
                let new_len = converted.len();
                edits.push((
                    content.start..content.start + leading_len,
                    converted,
                    line,
                    leading_len,
                    new_len,
                ));
            }
        }
        if edits.is_empty() {
            return Ok(0);
        }
        let count = edits.len();
        let refs: Vec<(Range<usize>, &str)> = edits
            .iter()
            .map(|(range, text, _, _, _)| (range.clone(), text.as_str()))
            .collect();
        self.replace_many(&refs)?;
        if had_selection {
            self.reselect_lines(start_line, end_line)?;
        } else if let Some((line, byte_col)) = original_caret {
            let new_col = match edits.iter().find(|(_, _, edited, _, _)| *edited == line) {
                Some((_, _, _, old_lead, new_lead)) => {
                    if byte_col >= *old_lead {
                        byte_col - old_lead + new_lead
                    } else {
                        byte_col.min(*new_lead)
                    }
                }
                None => byte_col,
            };
            let target = self.document.offset_at_line_col(line, new_col).unwrap_or(0);
            self.set_caret(target)?;
        }
        Ok(count)
    }

    /// Removes trailing spaces and tabs from every line touched by the
    /// selection, or from the whole document when the selection is collapsed.
    ///
    /// Returns the number of lines whose trailing whitespace changed.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn trim_trailing_whitespace(&mut self) -> Result<usize> {
        let line_count = self.document.line_count();
        let (start_line, end_line) = if self.selection.is_empty() {
            (0, line_count.saturating_sub(1))
        } else {
            self.selected_line_bounds()
        };
        let mut removals: Vec<Range<usize>> = Vec::new();
        for line in start_line..=end_line {
            let Ok(content) = self.document.line_content_range(line) else {
                continue;
            };
            let Ok(text) = self.document.read_line_text(line) else {
                continue;
            };
            let trimmed = text.trim_end_matches([' ', '\t']);
            if trimmed.len() < text.len() {
                removals.push(content.start + trimmed.len()..content.end);
            }
        }
        if removals.is_empty() {
            return Ok(0);
        }
        let count = removals.len();
        let original = self.selection;
        self.undo.begin_group();
        let result = (|| -> Result<()> {
            for range in removals.iter().rev() {
                self.apply_replace(range.clone(), "", EditKind::Other, false)?;
            }
            Ok(())
        })();
        self.undo.end_group();
        result?;
        let anchor = remap_offset(original.anchor, &removals);
        let head = remap_offset(original.head, &removals);
        self.set_selection(anchor, head)?;
        Ok(count)
    }

    /// Changes the case of the selected text.
    ///
    /// Returns `false` when there is no selection or the conversion leaves the
    /// text unchanged.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn transform_selection_case(&mut self, upper: bool) -> Result<bool> {
        self.transform_selection_with(|text| {
            if upper {
                text.to_uppercase()
            } else {
                text.to_lowercase()
            }
        })
    }

    /// Swaps the case of each selected character (upper ↔ lower).
    ///
    /// Returns `false` when there is no selection or the conversion leaves the
    /// text unchanged.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn invert_selection_case(&mut self) -> Result<bool> {
        self.transform_selection_with(|text| {
            let mut out = String::with_capacity(text.len());
            for ch in text.chars() {
                if ch.is_uppercase() {
                    out.extend(ch.to_lowercase());
                } else if ch.is_lowercase() {
                    out.extend(ch.to_uppercase());
                } else {
                    out.push(ch);
                }
            }
            out
        })
    }

    /// Converts selected text to proper case: the first letter of each word
    /// is upper case and the rest lower case.
    ///
    /// Returns `false` when there is no selection or the conversion leaves the
    /// text unchanged.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn proper_selection_case(&mut self) -> Result<bool> {
        self.transform_selection_with(|text| {
            let mut out = String::with_capacity(text.len());
            let mut word_start = true;
            for ch in text.chars() {
                if ch.is_alphanumeric() {
                    if word_start {
                        out.extend(ch.to_uppercase());
                    } else {
                        out.extend(ch.to_lowercase());
                    }
                    word_start = false;
                } else {
                    out.push(ch);
                    if ch != '\'' && ch != '\u{2019}' {
                        word_start = true;
                    }
                }
            }
            out
        })
    }

    fn transform_selection_with(&mut self, transform: impl FnOnce(&str) -> String) -> Result<bool> {
        let range = self.selection.range();
        if range.is_empty() {
            return Ok(false);
        }
        let bytes = self.document.slice(range.clone())?;
        let text = std::str::from_utf8(&bytes).map_err(|_| FerriteError::InvalidUtf8 {
            offset: range.start,
        })?;
        let transformed = transform(text);
        if transformed == text {
            return Ok(false);
        }
        let start = range.start;
        let len = transformed.len();
        self.replace_range(range, &transformed)?;
        self.set_selection(start, start + len)?;
        Ok(true)
    }

    /// Deletes the selection, or the word before the caret when the selection
    /// is collapsed.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn delete_word_backward(&mut self) -> Result<()> {
        if self.has_multiple_selections() {
            return self.backspace();
        }
        if !self.selection.is_empty() {
            let range = self.selection.range();
            return self.apply_replace(range, "", EditKind::Other, false);
        }
        let caret = self.caret();
        if caret == 0 {
            return Ok(());
        }
        let start = self.step_word_left(caret);
        if start < caret {
            self.apply_replace(start..caret, "", EditKind::DeleteBackward, true)?;
        }
        Ok(())
    }

    /// Deletes the selection, or the word after the caret when the selection
    /// is collapsed.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors.
    pub fn delete_word_forward(&mut self) -> Result<()> {
        if self.has_multiple_selections() {
            return self.delete_forward();
        }
        if !self.selection.is_empty() {
            let range = self.selection.range();
            return self.apply_replace(range, "", EditKind::Other, false);
        }
        let caret = self.caret();
        let next = self.step_word_right(caret);
        if next > caret {
            self.apply_replace(caret..next, "", EditKind::DeleteForward, true)?;
        }
        Ok(())
    }

    fn reselect_lines(&mut self, start_line: usize, end_line: usize) -> Result<()> {
        let start = self
            .document
            .line_content_range(start_line)
            .map(|range| range.start)
            .unwrap_or(0);
        let end = self
            .document
            .line_content_range(end_line)
            .map(|range| range.end)
            .unwrap_or(start);
        self.set_selection(start, end)?;
        Ok(())
    }

    fn selected_line_bounds(&self) -> (usize, usize) {
        let range = self.selection.range();
        let last_line = self.document.line_count().saturating_sub(1);
        let start_line = self.document.line_of_offset(range.start).min(last_line);
        if range.is_empty() {
            return (start_line, start_line);
        }
        let end_probe = range.end.saturating_sub(1).max(range.start);
        let mut end_line = self.document.line_of_offset(end_probe).min(last_line);
        // A selection ending exactly at the start of a line does not include it.
        if let Ok(start_of_end) = self.document.line_content_range(end_line) {
            if range.end == start_of_end.start && end_line > start_line {
                end_line -= 1;
            }
        }
        (start_line, end_line)
    }

    fn selection_spans_lines(&self) -> bool {
        let (start_line, end_line) = self.selected_line_bounds();
        start_line != end_line
    }

    /// Replaces `range` with `text` as a standalone, non-coalescing edit.
    ///
    /// # Errors
    ///
    /// Propagates buffer and UTF-8 boundary errors.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) -> Result<()> {
        self.apply_replace(range, text, EditKind::Other, false)
    }

    /// Replaces several ranges with the corresponding text in one undo step.
    ///
    /// The ranges must not overlap; they may be supplied in any order because
    /// they are applied from the end of the document towards the start so that
    /// earlier offsets stay valid. This backs rectangular (column) edits,
    /// where every selected line receives the same text.
    ///
    /// # Errors
    ///
    /// Propagates the first buffer or UTF-8 boundary error encountered. Edits
    /// already applied remain in the undo history as one group so they can be
    /// reverted together.
    pub fn replace_many(&mut self, edits: &[(Range<usize>, &str)]) -> Result<()> {
        if edits.is_empty() {
            return Ok(());
        }
        let mut ordered: Vec<(Range<usize>, &str)> = edits.to_vec();
        ordered.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        self.undo.begin_group();
        let mut outcome = Ok(());
        for (range, text) in ordered {
            if let Err(err) = self.apply_replace(range, text, EditKind::Other, false) {
                outcome = Err(err);
                break;
            }
        }
        self.undo.end_group();
        outcome
    }

    pub(crate) fn begin_edit_group(&mut self) {
        self.undo.begin_group();
    }

    pub(crate) fn end_edit_group(&mut self) {
        self.undo.end_group();
    }

    fn apply_replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        kind: EditKind,
        coalesce: bool,
    ) -> Result<()> {
        let before = self.selection;
        let start = range.start;
        let record = self.document.replace_raw(range, text)?;
        if record.is_noop() {
            return Ok(());
        }
        let after = Selection::caret(start.saturating_add(text.len()));
        let before_state = self.state_id;
        let after_state = self.allocate_state_id();
        if coalesce {
            self.undo
                .push(record, before, after, kind, before_state, after_state);
        } else {
            self.undo.break_group();
            self.undo.push(
                record,
                before,
                after,
                EditKind::Other,
                before_state,
                after_state,
            );
        }
        self.extra_selections.clear();
        self.selection = after;
        self.state_id = after_state;
        self.dirty = after_state != self.saved_state_id;
        self.desired_col = None;
        self.revision = self.revision.wrapping_add(1);
        self.last_edit_offset = start;
        Ok(())
    }

    // ------------------------------------------------------------------
    // History and persistence
    // ------------------------------------------------------------------

    /// Undoes the most recent undo group.
    ///
    /// Returns `false` when there was nothing to undo.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors (which would indicate corrupted history).
    pub fn undo(&mut self) -> Result<bool> {
        let entries = self.undo.take_undo_group();
        if entries.is_empty() {
            return Ok(false);
        }
        let changed_at = entries
            .iter()
            .map(|entry| entry.record.pos)
            .min()
            .unwrap_or(0);
        // `entries` is newest-first, so the oldest edit's before-state is the
        // state the whole group returns to.
        let restored_state = entries
            .last()
            .map(|entry| entry.before_state)
            .unwrap_or(self.state_id);
        for entry in entries {
            self.document.undo_record(&entry.record)?;
            self.selection = entry.before;
            self.undo.push_redo(entry);
        }
        self.extra_selections.clear();
        self.state_id = restored_state;
        self.dirty = self.state_id != self.saved_state_id;
        self.desired_col = None;
        self.revision = self.revision.wrapping_add(1);
        self.last_edit_offset = changed_at;
        self.undo.break_group();
        Ok(true)
    }

    /// Redoes the most recently undone edit group.
    ///
    /// Returns `false` when there was nothing to redo.
    ///
    /// # Errors
    ///
    /// Propagates buffer errors (which would indicate corrupted history).
    pub fn redo(&mut self) -> Result<bool> {
        let entries = self.undo.take_redo_group();
        if entries.is_empty() {
            return Ok(false);
        }
        let changed_at = entries
            .iter()
            .map(|entry| entry.record.pos)
            .min()
            .unwrap_or(0);
        // `entries` is oldest-first, so the newest edit's after-state is the
        // final state of the redone group.
        let restored_state = entries
            .last()
            .map(|entry| entry.after_state)
            .unwrap_or(self.state_id);
        for entry in entries {
            self.document.redo_record(&entry.record)?;
            self.selection = entry.after;
            self.undo.push_undo(entry);
        }
        self.extra_selections.clear();
        self.state_id = restored_state;
        self.dirty = self.state_id != self.saved_state_id;
        self.desired_col = None;
        self.revision = self.revision.wrapping_add(1);
        self.last_edit_offset = changed_at;
        self.undo.break_group();
        Ok(true)
    }

    /// Saves to the current path and clears the dirty flag.
    ///
    /// # Errors
    ///
    /// Propagates errors from [`Document::save`].
    pub fn save(&mut self) -> Result<()> {
        self.document.save()?;
        // Typing after a save must start a new undo step; otherwise undoing
        // past the save point would merge into the pre-save edit and never
        // return to the state that is on disk.
        self.undo.break_group();
        self.saved_state_id = self.state_id;
        self.dirty = false;
        Ok(())
    }

    /// Saves to `path` and clears the dirty flag.
    ///
    /// # Errors
    ///
    /// Propagates errors from [`Document::save_as`].
    pub fn save_as(&mut self, path: impl AsRef<std::path::Path>) -> Result<()> {
        self.document.save_as(path)?;
        self.undo.break_group();
        self.saved_state_id = self.state_id;
        self.dirty = false;
        Ok(())
    }

    /// Moves the caret to the start of a one-based line number and collapses
    /// the selection.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::LineOutOfBounds`] when `line` is not a valid
    /// one-based line number.
    pub fn go_to_line(&mut self, line: usize) -> Result<usize> {
        if line == 0 || line > self.document.line_count() {
            return Err(FerriteError::LineOutOfBounds {
                line: line.saturating_sub(1),
                line_count: self.document.line_count(),
            });
        }
        let target = self
            .document
            .line_content_range(line - 1)
            .map(|range| range.start)
            .unwrap_or(0);
        self.set_caret(target)?;
        Ok(target)
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

/// Maps an old byte offset through non-overlapping removals sorted ascending.
fn remap_offset(offset: usize, removals: &[Range<usize>]) -> usize {
    let mut removed = 0usize;
    for range in removals {
        if range.end <= offset {
            removed = removed.saturating_add(range.end - range.start);
        } else if offset > range.start {
            return range.start.saturating_sub(removed);
        } else {
            break;
        }
    }
    offset.saturating_sub(removed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Other,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Whitespace
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Other
    }
}

fn grapheme_width(grapheme: &str, col: usize, tab_width: usize) -> usize {
    if grapheme == "\t" {
        let width = tab_width.max(1);
        width - (col % width)
    } else {
        UnicodeWidthStr::width(grapheme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line_ending::LineEnding;

    fn text(editor: &Editor) -> String {
        editor.document().text().expect("valid utf-8")
    }

    #[test]
    fn typing_coalesces_into_one_undo_step() {
        let mut editor = Editor::new();
        editor.insert_text("a").expect("insert");
        editor.insert_text("b").expect("insert");
        editor.insert_text("c").expect("insert");
        assert_eq!(text(&editor), "abc");
        assert_eq!(editor.undo_depth(), 1);
        assert!(editor.undo().expect("undo"));
        assert_eq!(text(&editor), "");
        assert!(editor.can_redo());
        assert!(editor.redo().expect("redo"));
        assert_eq!(text(&editor), "abc");
        assert_eq!(editor.caret(), 3);
    }

    #[test]
    fn cursor_motion_breaks_typing_coalescing() {
        let mut editor = Editor::new();
        editor.insert_text("ab").expect("insert");
        editor.move_caret(Motion::Left, false);
        editor.insert_text("X").expect("insert");
        assert_eq!(text(&editor), "aXb");
        assert_eq!(editor.undo_depth(), 2);
        editor.undo().expect("undo");
        assert_eq!(text(&editor), "ab");
        assert_eq!(editor.caret(), 1);
    }

    #[test]
    fn backspace_coalesces_backwards() {
        let mut editor = Editor::from_text("abcd");
        editor.move_caret(Motion::DocEnd, false);
        editor.backspace().expect("backspace");
        editor.backspace().expect("backspace");
        assert_eq!(text(&editor), "ab");
        assert_eq!(editor.undo_depth(), 1);
        editor.undo().expect("undo");
        assert_eq!(text(&editor), "abcd");
        assert_eq!(editor.caret(), 4);
    }

    #[test]
    fn forward_delete_coalesces_forwards() {
        let mut editor = Editor::from_text("abcd");
        editor.set_caret(0).expect("caret");
        editor.delete_forward().expect("delete");
        editor.delete_forward().expect("delete");
        assert_eq!(text(&editor), "cd");
        assert_eq!(editor.undo_depth(), 1);
        editor.undo().expect("undo");
        assert_eq!(text(&editor), "abcd");
    }

    #[test]
    fn deleting_selection_is_one_step() {
        let mut editor = Editor::from_text("hello world");
        editor.select_range(5..11).expect("select");
        assert_eq!(editor.selected_text().as_deref(), Some(" world"));
        editor.backspace().expect("delete");
        assert_eq!(text(&editor), "hello");
        assert_eq!(editor.caret(), 5);
        editor.undo().expect("undo");
        assert_eq!(text(&editor), "hello world");
        assert_eq!(editor.selection(), Selection::new(5, 11));
    }

    #[test]
    fn newline_copies_leading_indentation() {
        let eol = LineEnding::native().as_str();
        let mut editor = Editor::from_text("  fn main() {");
        editor.move_caret(Motion::DocEnd, false);
        editor.insert_newline().expect("newline");
        assert_eq!(text(&editor), format!("  fn main() {{{eol}  "));
    }

    #[test]
    fn newline_replaces_selection_and_uses_document_eol() {
        let mut editor = Editor::from_text("ab\ncd");
        editor.set_line_ending(LineEnding::CrLf);
        editor.select_range(1..4).expect("select");
        editor.insert_newline().expect("newline");
        assert_eq!(text(&editor), "a\r\nd");
    }

    #[test]
    fn grapheme_motion_treats_emoji_as_one_unit() {
        let mut editor = Editor::from_text("a😀b");
        editor.move_caret(Motion::Right, false);
        assert_eq!(editor.caret(), 1);
        editor.move_caret(Motion::Right, false);
        assert_eq!(editor.caret(), 5);
        assert_eq!(editor.display_col(5), 3);
        editor.move_caret(Motion::Left, false);
        assert_eq!(editor.caret(), 1);
    }

    #[test]
    fn vertical_motion_preserves_desired_column() {
        let mut editor = Editor::from_text("abcdef\n12\nabcdef");
        editor.set_caret(4).expect("caret");
        editor.move_caret(Motion::Down, false);
        assert_eq!(editor.caret(), 9);
        editor.move_caret(Motion::Down, false);
        assert_eq!(
            editor.caret(),
            14,
            "desired column 4 is restored on the next long line"
        );
        editor.move_caret(Motion::Up, false);
        assert_eq!(editor.caret(), 9);
        editor.move_caret(Motion::Up, false);
        assert_eq!(editor.caret(), 4);
    }

    #[test]
    fn page_motion_clamps_to_document_bounds() {
        let mut editor = Editor::from_text("a\nb\nc\nd");
        editor.move_caret(Motion::PageDown(10), false);
        assert_eq!(editor.caret_line_col().0, 3);
        editor.move_caret(Motion::PageUp(10), false);
        assert_eq!(editor.caret_line_col().0, 0);
    }

    #[test]
    fn word_motion_crosses_words_and_punctuation() {
        let mut editor = Editor::from_text("foo bar-baz  qux");
        editor.move_caret(Motion::WordRight, false);
        assert_eq!(editor.caret(), 4);
        editor.move_caret(Motion::WordRight, false);
        assert_eq!(editor.caret(), 7);
        editor.move_caret(Motion::WordRight, false);
        assert_eq!(editor.caret(), 8);
        editor.move_caret(Motion::DocEnd, false);
        editor.move_caret(Motion::WordLeft, false);
        assert_eq!(editor.caret(), 13);
        editor.move_caret(Motion::WordLeft, false);
        assert_eq!(editor.caret(), 8);
        editor.move_caret(Motion::WordLeft, false);
        assert_eq!(editor.caret(), 7);
        editor.move_caret(Motion::WordLeft, false);
        assert_eq!(editor.caret(), 4);
        editor.move_caret(Motion::WordLeft, false);
        assert_eq!(editor.caret(), 0);
    }

    #[test]
    fn home_end_and_document_motions() {
        let mut editor = Editor::from_text("first\nsecond\nthird");
        editor.set_caret(8).expect("caret");
        editor.move_caret(Motion::End, false);
        assert_eq!(editor.caret(), 12);
        editor.move_caret(Motion::Home, false);
        assert_eq!(editor.caret(), 6);
        editor.move_caret(Motion::DocEnd, false);
        assert_eq!(editor.caret(), 18);
        editor.move_caret(Motion::DocStart, false);
        assert_eq!(editor.caret(), 0);
    }

    #[test]
    fn extend_selection_keeps_anchor() {
        let mut editor = Editor::from_text("abcdef");
        editor.set_caret(2).expect("caret");
        editor.move_caret(Motion::Right, true);
        editor.move_caret(Motion::Right, true);
        assert_eq!(editor.selection(), Selection::new(2, 4));
        assert_eq!(editor.selected_text().as_deref(), Some("cd"));
        editor.move_caret(Motion::Left, true);
        editor.move_caret(Motion::Left, true);
        editor.move_caret(Motion::Left, true);
        assert_eq!(editor.selection(), Selection::new(2, 1));
        assert_eq!(editor.selection().range(), 1..2);
    }

    #[test]
    fn tab_inserts_spaces_to_the_next_stop() {
        let mut editor = Editor::from_text("ab");
        editor.move_caret(Motion::DocEnd, false);
        editor.insert_tab().expect("tab");
        assert_eq!(text(&editor), "ab  ");
        assert_eq!(editor.caret(), 4);
        editor.insert_tab().expect("tab");
        assert_eq!(text(&editor), "ab      ");
        assert_eq!(editor.caret(), 8);
    }

    #[test]
    fn tab_and_shift_tab_indent_selected_lines_as_one_undo_step() {
        let mut editor = Editor::from_text("a\nb\nc");
        editor.select_range(0..3).expect("select");
        editor.insert_tab().expect("indent");
        assert_eq!(text(&editor), "    a\n    b\nc");
        assert_eq!(editor.undo_depth(), 1);
        editor.undo().expect("undo indent");
        assert_eq!(text(&editor), "a\nb\nc");
        editor.redo().expect("redo indent");
        assert_eq!(text(&editor), "    a\n    b\nc");
        editor.select_range(0..10).expect("select indented lines");
        editor.unindent_lines().expect("unindent");
        assert_eq!(text(&editor), "a\nb\nc");
        editor.undo().expect("undo unindent");
        assert_eq!(text(&editor), "    a\n    b\nc");
    }

    #[test]
    fn unindent_handles_tabs_and_partial_spaces() {
        let mut editor = Editor::from_text("\tfoo\n  bar");
        editor
            .select_range(0..editor.document().len())
            .expect("select");
        editor.unindent_lines().expect("unindent");
        assert_eq!(text(&editor), "foo\nbar");
    }

    #[test]
    fn unicode_columns_expand_tabs_and_wide_chars() {
        let editor = Editor::from_text("\t中x");
        assert_eq!(editor.display_col(0), 0);
        assert_eq!(editor.display_col(1), 4);
        assert_eq!(editor.display_col(4), 6);
        assert_eq!(editor.display_col(5), 7);
        let mut editor = editor;
        editor.set_caret(0).expect("caret");
        editor.move_caret(Motion::Down, false);
        assert_eq!(editor.caret(), 0);
    }

    #[test]
    fn horizontal_motion_handles_crlf_as_one_unit() {
        let mut editor = Editor::from_text("a\r\nb");
        editor.move_caret(Motion::Right, false);
        assert_eq!(editor.caret(), 1);
        editor.move_caret(Motion::Right, false);
        assert_eq!(editor.caret(), 3);
        editor.move_caret(Motion::Left, false);
        assert_eq!(editor.caret(), 1);
    }

    #[test]
    fn set_selection_rejects_invalid_offsets() {
        let mut editor = Editor::from_text("é");
        assert!(matches!(
            editor.set_caret(1),
            Err(FerriteError::NotCharBoundary { offset: 1, .. })
        ));
        assert!(matches!(
            editor.set_caret(9),
            Err(FerriteError::OutOfBounds { .. })
        ));
    }

    #[test]
    fn select_all_and_paste_replace_document() {
        let mut editor = Editor::from_text("old content");
        editor.select_all();
        editor.paste_text("new").expect("paste");
        assert_eq!(text(&editor), "new");
        editor.select_all();
        editor.backspace().expect("delete all");
        assert_eq!(text(&editor), "");
        assert_eq!(editor.document().line_count(), 1);
        editor.undo().expect("undo delete");
        assert_eq!(text(&editor), "new");
    }

    #[test]
    fn replace_entire_text_is_undoable() {
        let mut editor = Editor::from_text("one\ntwo\nthree");
        editor.replace_entire_text("sorted").expect("replace");
        assert_eq!(text(&editor), "sorted");
        editor.undo().expect("undo");
        assert_eq!(text(&editor), "one\ntwo\nthree");
    }

    #[test]
    fn go_to_line_validates_and_moves() {
        let mut editor = Editor::from_text("a\nb\nc");
        assert_eq!(editor.go_to_line(2).expect("line"), 2);
        assert_eq!(editor.caret(), 2);
        assert!(matches!(
            editor.go_to_line(0),
            Err(FerriteError::LineOutOfBounds { .. })
        ));
        assert!(matches!(
            editor.go_to_line(4),
            Err(FerriteError::LineOutOfBounds { .. })
        ));
    }

    #[test]
    fn dirty_flag_tracks_edits_and_undo() {
        let mut editor = Editor::from_text("stable");
        assert!(!editor.is_dirty());
        editor.insert_text("!").expect("insert");
        assert!(editor.is_dirty());

        // Undoing back to the initial state clears the dirty flag again.
        assert!(editor.undo().expect("undo"));
        assert_eq!(text(&editor), "stable");
        assert!(!editor.is_dirty());
        assert!(editor.redo().expect("redo"));
        assert!(editor.is_dirty());
    }

    #[test]
    fn dirty_flag_returns_to_saved_state_after_save_and_undo() {
        let path = std::env::temp_dir().join(format!(
            "ferrite-editor-savepoint-{}.txt",
            std::process::id()
        ));
        let mut editor = Editor::from_text("base");
        editor.set_caret(4).expect("caret at end");
        editor.insert_text(" one").expect("first edit");
        editor.save_as(&path).expect("save as");
        assert!(!editor.is_dirty());
        editor.insert_text(" two").expect("second edit");
        assert!(editor.is_dirty());
        // Undo to the saved state: clean. Redo: dirty again.
        assert!(editor.undo().expect("undo to save point"));
        assert_eq!(text(&editor), "base one");
        assert!(!editor.is_dirty());
        assert!(editor.redo().expect("redo past save point"));
        assert!(editor.is_dirty());
        // A new edit after undoing away from the save point is never clean.
        assert!(editor.undo().expect("undo again"));
        assert!(!editor.is_dirty());
        editor.set_caret(0).expect("caret");
        editor.insert_text("X").expect("branch edit");
        assert!(editor.is_dirty());
        assert!(editor.undo().expect("undo branch"));
        assert_eq!(text(&editor), "base one");
        assert!(!editor.is_dirty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn revision_and_last_edit_offset_track_every_change() {
        let mut editor = Editor::from_text("alpha\nbeta\ngamma");
        assert_eq!(editor.revision(), 0);
        assert_eq!(editor.last_edit_offset(), 0);

        // Edit on line 2, then move the caret elsewhere before undoing.
        editor.set_caret(9).expect("caret");
        editor.insert_text("X").expect("insert");
        let after_insert = editor.revision();
        assert!(after_insert > 0);
        assert_eq!(editor.last_edit_offset(), 9);

        editor.set_caret(0).expect("caret");
        assert!(editor.undo().expect("undo"));
        assert_eq!(editor.revision(), after_insert.wrapping_add(1));
        // The undone edit touched offset 9, so the reported offset points there
        // even after the selection was restored from the undo record.
        assert_eq!(editor.last_edit_offset(), 9);

        assert!(editor.redo().expect("redo"));
        assert_eq!(editor.last_edit_offset(), 9);

        // A no-op edit does not bump the revision.
        let before_noop = editor.revision();
        editor.replace_range(0..0, "").expect("noop");
        assert_eq!(editor.revision(), before_noop);
    }

    #[test]
    fn duplicate_lines_copies_caret_line_and_follows_caret() {
        let mut editor = Editor::from_text("alpha\nbeta\ngamma");
        editor.set_caret(8).expect("caret in beta");
        editor.duplicate_lines().expect("duplicate");
        assert_eq!(text(&editor), "alpha\nbeta\nbeta\ngamma");
        let (line, col) = editor.caret_line_col();
        assert_eq!((line, col), (2, 2));
    }

    #[test]
    fn duplicate_lines_on_last_line_without_newline_inserts_separator() {
        let mut editor = Editor::from_text("one\ntwo");
        editor.set_caret(7).expect("end of last line");
        editor.duplicate_lines().expect("duplicate");
        assert_eq!(text(&editor), "one\ntwo\ntwo");
        assert_eq!(editor.caret(), 11);
    }

    #[test]
    fn duplicate_lines_with_selection_selects_the_copy() {
        let mut editor = Editor::from_text("aa\nbb\ncc");
        editor.set_selection(0, 5).expect("select first two lines");
        editor.duplicate_lines().expect("duplicate");
        assert_eq!(text(&editor), "aa\nbb\naa\nbb\ncc");
        assert_eq!(editor.selected_text().as_deref(), Some("aa\nbb"));
    }

    #[test]
    fn delete_lines_removes_middle_and_last_lines() {
        let mut editor = Editor::from_text("one\ntwo\nthree");
        editor.set_caret(5).expect("caret in two");
        editor.delete_lines().expect("delete middle");
        assert_eq!(text(&editor), "one\nthree");
        assert_eq!(editor.caret(), 4);

        // Delete the final line, which has no line break.
        let mut editor = Editor::from_text("one\ntwo");
        editor.set_caret(4).expect("caret in two");
        editor.delete_lines().expect("delete last");
        assert_eq!(text(&editor), "one");

        // Deleting the only line leaves an empty document.
        let mut editor = Editor::from_text("only");
        editor.delete_lines().expect("delete only");
        assert_eq!(text(&editor), "");
        assert_eq!(editor.document().line_count(), 1);
    }

    #[test]
    fn move_lines_reorders_blocks_and_keeps_selection() {
        let mut editor = Editor::from_text("a\nb\nc");
        editor.set_caret(2).expect("caret on b");
        editor.move_lines_up().expect("move up");
        assert_eq!(text(&editor), "b\na\nc");
        assert_eq!(editor.caret_line_col().0, 0);

        editor.move_lines_down().expect("move down");
        assert_eq!(text(&editor), "a\nb\nc");
        assert_eq!(editor.caret_line_col().0, 1);

        // First line cannot move further up, last line cannot move down.
        editor.set_caret(0).expect("caret on first");
        editor.move_lines_up().expect("noop up");
        assert_eq!(text(&editor), "a\nb\nc");
        editor.set_caret(4).expect("caret on last");
        editor.move_lines_down().expect("noop down");
        assert_eq!(text(&editor), "a\nb\nc");

        // Multi-line selection moves together and remains selected.
        editor.set_selection(0, 3).expect("select a and b");
        editor.move_lines_down().expect("move block down");
        assert_eq!(text(&editor), "c\na\nb");
        assert_eq!(editor.selected_text().as_deref(), Some("a\nb"));
    }

    #[test]
    fn move_lines_preserves_missing_trailing_newline() {
        let mut editor = Editor::from_text("a\nb");
        editor.set_caret(2).expect("caret on b");
        editor.move_lines_up().expect("move up");
        assert_eq!(text(&editor), "b\na");
        assert_eq!(editor.caret_line_col(), (0, 0));
    }

    #[test]
    fn toggle_line_comment_comments_and_uncomments() {
        let mut editor = Editor::from_text("  alpha\n\n  beta\n");
        editor.select_all();
        editor.toggle_line_comment("//").expect("comment");
        assert_eq!(text(&editor), "  // alpha\n\n  // beta\n");
        assert!(!editor.selection().is_empty());

        editor.select_all();
        editor.toggle_line_comment("//").expect("uncomment");
        assert_eq!(text(&editor), "  alpha\n\n  beta\n");
    }

    #[test]
    fn toggle_line_comment_uncomments_lines_without_space() {
        let mut editor = Editor::from_text("//alpha\n//beta");
        editor.select_all();
        editor.toggle_line_comment("//").expect("uncomment");
        assert_eq!(text(&editor), "alpha\nbeta");
    }

    #[test]
    fn toggle_line_comment_keeps_collapsed_caret_on_line() {
        let mut editor = Editor::from_text("value");
        editor.set_caret(5).expect("end of line");
        editor.toggle_line_comment("#").expect("comment");
        assert_eq!(text(&editor), "# value");
        assert_eq!(editor.caret(), 7);
        editor.toggle_line_comment("#").expect("uncomment");
        assert_eq!(text(&editor), "value");
        assert_eq!(editor.caret(), 5);
    }

    #[test]
    fn sort_lines_handles_selection_order_and_trailing_newline() {
        let mut editor = Editor::from_text("b\na\nc\n");
        editor.sort_lines(false).expect("sort");
        assert_eq!(text(&editor), "a\nb\nc\n");

        editor.select_all();
        editor.sort_lines(true).expect("sort descending");
        assert_eq!(text(&editor), "c\nb\na\n");

        let mut editor = Editor::from_text("b\na");
        editor.sort_lines(false).expect("sort no newline");
        assert_eq!(text(&editor), "a\nb");
    }

    #[test]
    fn trim_trailing_whitespace_is_one_undo_step_and_remaps_caret() {
        let mut editor = Editor::from_text("a   \nb\t\t\nc");
        editor.set_caret(10).expect("caret on line two");
        let removed = editor.trim_trailing_whitespace().expect("trim");
        assert_eq!(removed, 2);
        assert_eq!(text(&editor), "a\nb\nc");
        assert_eq!(editor.undo_depth(), 1);
        editor.undo().expect("undo");
        assert_eq!(text(&editor), "a   \nb\t\t\nc");
    }

    #[test]
    fn transform_selection_case_keeps_selection_and_supports_unicode() {
        let mut editor = Editor::from_text("hello Straße");
        editor.set_selection(0, 5).expect("select hello");
        assert!(editor.transform_selection_case(true).expect("upper"));
        assert_eq!(text(&editor), "HELLO Straße");
        assert_eq!(editor.selected_text().as_deref(), Some("HELLO"));
        assert!(!editor.transform_selection_case(true).expect("no-op"));
        editor.select_all();
        assert!(editor.transform_selection_case(true).expect("upper all"));
        assert_eq!(text(&editor), "HELLO STRASSE");
    }

    #[test]
    fn join_lines_collapsed_and_selection() {
        let mut editor = Editor::from_text("alpha\n    beta\n gamma\ndelta\n");
        editor.set_caret(2).expect("caret on first line");
        assert!(editor.join_lines().expect("join collapsed"));
        assert_eq!(text(&editor), "alphabeta\n gamma\ndelta\n");
        assert_eq!(editor.caret(), 9);
        // Selecting lines ending at a trailing newline keeps the final newline.
        editor.select_all();
        assert!(editor.join_lines().expect("join all"));
        assert_eq!(text(&editor), "alphabetagammadelta\n");
        assert!(editor.undo().expect("undo join"));
        assert_eq!(text(&editor), "alphabeta\n gamma\ndelta\n");
        // Joining on the last line is a no-op.
        editor.set_caret(text(&editor).len()).expect("caret at end");
        assert!(!editor.join_lines().expect("nothing to join"));
    }

    #[test]
    fn remove_duplicate_lines_keeps_first_and_trailing_newline() {
        let mut editor = Editor::from_text("b\na\nb\n\nc\na\n");
        let removed = editor.remove_duplicate_lines().expect("dedupe");
        assert_eq!(removed, 2);
        assert_eq!(text(&editor), "b\na\n\nc\n");
        assert!(editor.undo().expect("undo dedupe"));
        assert_eq!(text(&editor), "b\na\nb\n\nc\na\n");
        // Already unique is a no-op without creating undo history.
        let mut unique = Editor::from_text("a\nb\n");
        assert_eq!(unique.remove_duplicate_lines().expect("unique"), 0);
        assert_eq!(unique.undo_depth(), 0);
    }

    #[test]
    fn case_insensitive_sort_and_indentation_conversion() {
        let mut editor = Editor::from_text("b\nA\nc\na\nB\n");
        editor
            .sort_lines_case_insensitive(false)
            .expect("ci sort asc");
        assert_eq!(text(&editor), "A\na\nB\nb\nc\n");
        editor
            .sort_lines_case_insensitive(true)
            .expect("ci sort desc");
        assert_eq!(text(&editor), "c\nb\nB\na\nA\n");

        let mut indented = Editor::from_text("    one\n\ttwo\n  three\nplain");
        indented.set_tab_width(4);
        assert_eq!(indented.convert_indentation(false).expect("to spaces"), 1);
        assert_eq!(text(&indented), "    one\n    two\n  three\nplain");
        assert_eq!(indented.convert_indentation(true).expect("to tabs"), 2);
        assert_eq!(text(&indented), "\tone\n\ttwo\n  three\nplain");
    }

    #[test]
    fn trim_leading_whitespace_and_proper_invert_case() {
        let mut editor = Editor::from_text("  a\n\tb\nc  \n");
        assert_eq!(editor.trim_leading_whitespace().expect("trim lead"), 2);
        assert_eq!(text(&editor), "a\nb\nc  \n");
        assert!(editor.undo().expect("undo trim lead"));
        assert_eq!(text(&editor), "  a\n\tb\nc  \n");

        let mut case_editor = Editor::from_text("don't STOP hello_world 42abc");
        case_editor.select_all();
        assert!(case_editor.proper_selection_case().expect("proper"));
        assert_eq!(text(&case_editor), "Don't Stop Hello_World 42abc");
        assert!(case_editor.invert_selection_case().expect("invert"));
        assert_eq!(text(&case_editor), "dON'T sTOP hELLO_wORLD 42ABC");
    }

    #[test]
    fn select_next_occurrence_builds_multi_cursor_and_edits_all() {
        let mut editor = Editor::from_text("foo bar foo\nfoo end");
        editor.set_caret(1).expect("caret inside foo");
        assert!(editor.select_next_occurrence().expect("select word"));
        assert_eq!(editor.selected_text().as_deref(), Some("foo"));
        assert!(editor.select_next_occurrence().expect("next occurrence"));
        assert_eq!(editor.selections().len(), 2);
        assert!(editor.select_next_occurrence().expect("third occurrence"));
        assert_eq!(editor.selections().len(), 3);
        assert!(!editor.select_next_occurrence().expect("no more"));
        editor.insert_text("Z").expect("replace all");
        assert_eq!(text(&editor), "Z bar Z\nZ end");
        assert_eq!(editor.selections().len(), 3);
        assert!(editor.undo().expect("undo multi edit"));
        assert_eq!(text(&editor), "foo bar foo\nfoo end");
        assert!(!editor.has_multiple_selections());
    }

    #[test]
    fn multi_cursor_backspace_and_newline_handle_each_caret() {
        let mut editor = Editor::from_text("ab\ncd");
        editor.select_ranges(&[0..1, 3..4], 10).expect("ranges");
        editor.backspace().expect("delete both");
        assert_eq!(text(&editor), "b\nd");
        let mut lines = Editor::from_text("a\nb");
        lines.select_ranges(&[1..1, 3..3], 10).expect("carets");
        lines.insert_newline().expect("newline each");
        assert_eq!(text(&lines), "a\n\nb\n");
    }

    #[test]
    fn bracket_jump_moves_between_matching_brackets() {
        let mut editor = Editor::from_text("let x = (a + [b]) + c;");
        editor.set_caret(8).expect("at open paren");
        assert!(editor.jump_to_matching_bracket().expect("jump close"));
        assert_eq!(editor.caret(), 16);
        assert!(editor.jump_to_matching_bracket().expect("jump open"));
        assert_eq!(editor.caret(), 8);
        editor
            .set_caret(14)
            .expect("just after open square bracket");
        assert!(editor.jump_to_matching_bracket().expect("nested jump"));
        assert_eq!(editor.caret(), 15);
        let mut plain = Editor::from_text("plain");
        assert!(!plain.jump_to_matching_bracket().expect("no bracket"));
    }

    #[test]
    fn delete_word_shortcuts_remove_adjacent_words() {
        let mut editor = Editor::from_text("alpha beta gamma");
        editor.set_caret(11).expect("after beta and its space");
        editor.delete_word_backward().expect("delete backward");
        assert_eq!(text(&editor), "alpha gamma");
        editor.set_caret(6).expect("start of gamma");
        editor.delete_word_forward().expect("delete forward");
        assert_eq!(text(&editor), "alpha ");
    }

    #[test]
    fn encoding_and_line_ending_changes_mark_document_dirty() {
        let mut editor = Editor::from_text("clean\n");
        assert!(!editor.is_dirty());
        editor.set_line_ending(LineEnding::CrLf);
        assert!(editor.is_dirty());
        assert_eq!(editor.document().line_ending().as_str(), "\r\n");

        let mut editor = Editor::from_text("clean");
        editor.set_encoding(Encoding::Utf16Le);
        assert!(editor.is_dirty());
        assert_eq!(editor.document().encoding().label(), "UTF-16 LE");
        // Re-applying the same value does not disturb a clean document.
        let mut editor = Editor::from_text("clean");
        let current = editor.document().encoding();
        editor.set_encoding(current);
        assert!(!editor.is_dirty());
    }

    #[test]
    fn replace_many_applies_all_edits_as_one_undo_step() {
        let mut editor = Editor::from_text("aa\nbb\ncc\n");
        // Ranges passed out of order to verify bottom-up application.
        editor
            .replace_many(&[(0..1, "X"), (6..7, "Z"), (3..4, "Y")])
            .expect("replace many");
        assert_eq!(text(&editor), "Xa\nYb\nZc\n");
        assert!(editor.undo().expect("undo"));
        assert_eq!(text(&editor), "aa\nbb\ncc\n");
        // An empty edit list is a no-op that creates no undo step.
        let mut untouched = Editor::from_text("keep");
        untouched.replace_many(&[]).expect("empty");
        assert_eq!(text(&untouched), "keep");
        assert!(!untouched.can_undo());
    }

    #[test]
    fn tab_and_indent_follow_the_tab_style() {
        let mut editor = Editor::from_text("alpha");
        editor.set_tab_width(2);
        editor.insert_tab().expect("spaces tab");
        assert_eq!(text(&editor), "  alpha");
        assert_eq!(editor.caret(), 2);

        let mut tabs = Editor::from_text("alpha\nbeta");
        tabs.set_indent_with_tabs(true);
        tabs.set_tab_width(4);
        tabs.insert_tab().expect("tab char");
        assert_eq!(text(&tabs), "\talpha\nbeta");
        tabs.select_all();
        tabs.indent_lines().expect("indent lines");
        assert_eq!(text(&tabs), "\t\talpha\n\tbeta");
        tabs.unindent_lines().expect("unindent lines");
        assert_eq!(text(&tabs), "\talpha\nbeta");
        assert_eq!(tabs.indent_unit(), "\t");

        // Unindenting with a collapsed caret must not select the whole line.
        let mut single = Editor::from_text("    alpha");
        single.set_caret(7).expect("caret after in");
        single.unindent_lines().expect("unindent single");
        assert_eq!(text(&single), "alpha");
        assert_eq!(single.caret(), 3);
        assert!(single.selection().is_empty());
    }

    #[test]
    fn smart_indent_adds_a_level_after_opening_brackets() {
        let mut editor = Editor::from_text("{}");
        editor.set_line_ending(LineEnding::Lf);
        editor.set_tab_width(2);
        editor.set_smart_indent(true);
        editor.set_caret(1).expect("between braces");
        editor.insert_newline().expect("newline");
        assert_eq!(text(&editor), "{\n  \n}");
        assert_eq!(editor.caret(), 4);

        let mut nested = Editor::from_text("{\n");
        nested.set_line_ending(LineEnding::Lf);
        nested.set_tab_width(2);
        nested.set_smart_indent(true);
        nested
            .set_caret(nested.document().len())
            .expect("caret at end");
        nested.insert_text("[").expect("open bracket");
        nested.insert_newline().expect("newline inside bracket");
        assert_eq!(text(&nested), "{\n[\n  ");
        assert_eq!(nested.caret(), nested.document().len());
    }

    #[test]
    fn smart_indent_after_colon_is_opt_in() {
        let mut editor = Editor::from_text("def greet():");
        editor.set_line_ending(LineEnding::Lf);
        editor.set_tab_width(4);
        editor.set_smart_indent(true);
        editor
            .set_caret(editor.document().len())
            .expect("caret at end");
        editor.insert_newline().expect("no colon indent by default");
        assert_eq!(text(&editor), "def greet():\n");

        let mut python = Editor::from_text("if ready:");
        python.set_line_ending(LineEnding::Lf);
        python.set_tab_width(4);
        python.set_indent_after_colon(true);
        python
            .set_caret(python.document().len())
            .expect("caret at end");
        python.insert_newline().expect("colon indent");
        assert_eq!(text(&python), "if ready:\n    ");
        assert_eq!(python.caret(), python.document().len());
    }
}
