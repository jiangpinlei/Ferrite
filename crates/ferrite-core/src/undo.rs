//! Undo/redo stack with coalescing and explicit edit groups.

use crate::buffer::EditRecord;
use crate::editor::Selection;

/// Editing gesture used to decide whether consecutive edits coalesce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditKind {
    /// Character or text insertion.
    Insert,
    /// Backspace-style deletion (extends backwards).
    DeleteBackward,
    /// Delete-key deletion (extends forwards).
    DeleteForward,
    /// Paste, replace, newline, tab or any other non-coalescing edit.
    Other,
}

/// One undoable step.
#[derive(Debug, Clone)]
pub(crate) struct UndoEntry {
    pub(crate) record: EditRecord,
    pub(crate) before: Selection,
    pub(crate) after: Selection,
    pub(crate) kind: EditKind,
    pub(crate) group: u64,
    pub(crate) allow_coalesce: bool,
    /// Logical editor state before this edit; restored by undo.
    pub(crate) before_state: u64,
    /// Logical editor state after this edit; restored by redo.
    pub(crate) after_state: u64,
}

/// Undo and redo stacks.
#[derive(Debug, Default)]
pub(crate) struct UndoStack {
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    next_group: u64,
    active_group: u64,
}

impl UndoStack {
    /// Pushes a freshly applied edit, coalescing with the previous entry when possible.
    pub(crate) fn push(
        &mut self,
        record: EditRecord,
        before: Selection,
        after: Selection,
        kind: EditKind,
        before_state: u64,
        after_state: u64,
    ) {
        if record.is_noop() {
            return;
        }
        self.redo.clear();
        if self.try_coalesce(&record, after, kind, after_state) {
            return;
        }
        let group = self.active_group;
        self.undo.push(UndoEntry {
            record,
            before,
            after,
            kind,
            group,
            allow_coalesce: group == 0,
            before_state,
            after_state,
        });
    }

    /// Prevents the most recent entry from merging with the next edit.
    pub(crate) fn break_group(&mut self) {
        if let Some(last) = self.undo.last_mut() {
            last.allow_coalesce = false;
        }
    }

    /// Starts grouping subsequent edits into a single undo step.
    pub(crate) fn begin_group(&mut self) {
        self.next_group = self.next_group.wrapping_add(1).max(1);
        self.active_group = self.next_group;
    }

    /// Ends the current edit group.
    pub(crate) fn end_group(&mut self) {
        self.active_group = 0;
    }

    /// Returns `true` if there is an edit to undo.
    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Returns `true` if there is an edit to redo.
    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Number of user-visible undo steps (entries in the same edit group
    /// count once).
    pub(crate) fn undo_len(&self) -> usize {
        let mut steps = 0usize;
        let mut previous_group = 0u64;
        for entry in &self.undo {
            if entry.group == 0 || entry.group != previous_group {
                steps += 1;
            }
            previous_group = entry.group;
        }
        steps
    }

    /// Removes and returns the top undo group in pop order (newest first).
    pub(crate) fn take_undo_group(&mut self) -> Vec<UndoEntry> {
        let mut entries = Vec::new();
        let Some(first) = self.undo.pop() else {
            return entries;
        };
        let group = first.group;
        entries.push(first);
        if group != 0 {
            while self.undo.last().is_some_and(|entry| entry.group == group) {
                if let Some(entry) = self.undo.pop() {
                    entries.push(entry);
                }
            }
        }
        entries
    }

    /// Pushes an undone entry back onto the redo stack.
    pub(crate) fn push_redo(&mut self, entry: UndoEntry) {
        self.redo.push(entry);
    }

    /// Removes and returns the top redo group in pop order (next edit first).
    pub(crate) fn take_redo_group(&mut self) -> Vec<UndoEntry> {
        let mut entries = Vec::new();
        let Some(first) = self.redo.pop() else {
            return entries;
        };
        let group = first.group;
        entries.push(first);
        if group != 0 {
            while self.redo.last().is_some_and(|entry| entry.group == group) {
                if let Some(entry) = self.redo.pop() {
                    entries.push(entry);
                }
            }
        }
        entries
    }

    /// Pushes a redone entry back onto the undo stack without coalescing.
    pub(crate) fn push_undo(&mut self, mut entry: UndoEntry) {
        entry.allow_coalesce = false;
        self.undo.push(entry);
    }

    fn try_coalesce(
        &mut self,
        record: &EditRecord,
        after: Selection,
        kind: EditKind,
        after_state: u64,
    ) -> bool {
        if self.active_group != 0 {
            return false;
        }
        let Some(last) = self.undo.last_mut() else {
            return false;
        };
        if !last.allow_coalesce || last.group != 0 || last.kind != kind {
            return false;
        }
        match kind {
            EditKind::Insert => {
                if !record.is_pure_insert() || !last.record.is_pure_insert() {
                    return false;
                }
                let (Some(prev), Some(next)) = (last.record.inserted, record.inserted) else {
                    return false;
                };
                let adjacent = record.pos == last.record.pos.saturating_add(prev.len)
                    && next.start == prev.start.saturating_add(prev.len);
                if !adjacent {
                    return false;
                }
                last.record.inserted = Some(crate::buffer::Piece {
                    source: prev.source,
                    start: prev.start,
                    len: prev.len.saturating_add(next.len),
                });
                last.after = after;
                last.after_state = after_state;
                true
            }
            EditKind::DeleteBackward => {
                if !record.is_pure_delete() || !last.record.is_pure_delete() {
                    return false;
                }
                if record.pos.saturating_add(record.removed_len()) != last.record.pos {
                    return false;
                }
                let mut merged = record.removed.clone();
                merged.extend(last.record.removed.iter().copied());
                last.record.pos = record.pos;
                last.record.removed = merged;
                // The coalesced entry keeps its original `before` selection;
                // only the post-edit selection advances.
                last.after = after;
                last.after_state = after_state;
                true
            }
            EditKind::DeleteForward => {
                if !record.is_pure_delete() || !last.record.is_pure_delete() {
                    return false;
                }
                if record.pos != last.record.pos {
                    return false;
                }
                last.record.removed.extend(record.removed.iter().copied());
                last.after = after;
                last.after_state = after_state;
                true
            }
            EditKind::Other => false,
        }
    }
}
