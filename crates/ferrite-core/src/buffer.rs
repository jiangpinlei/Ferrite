//! Piece table with a lazily mapped read-only origin and an append-only add buffer.
//!
//! The document is represented as an ordered sequence of [`Piece`] values.
//! Each piece references either the original bytes (a memory map or decoded
//! buffer) or a range in the append-only add buffer. Edits split pieces at
//! the edit boundaries, drop the covered pieces and insert at most one new
//! piece. Pieces created by an edit are never merged, which keeps the inverse
//! information needed for undo exact and cheap.

use std::borrow::Cow;
use std::ops::Range;

use crate::error::{FerriteError, Result};
use crate::source::{MappedFile, Origin, PagedFile, PAGED_CHUNK_BYTES};

/// Which backing store a piece points into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// Original bytes (mapped file or decoded memory buffer).
    Original,
    /// Append-only buffer holding inserted text.
    Add,
}

/// A contiguous slice of one backing store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Piece {
    pub(crate) source: Source,
    pub(crate) start: usize,
    pub(crate) len: usize,
}

impl Piece {
    fn new(source: Source, start: usize, len: usize) -> Self {
        Self { source, start, len }
    }
}

/// The inverse of one buffer replacement, used for undo and redo.
#[derive(Debug, Clone, Default)]
pub(crate) struct EditRecord {
    /// Byte offset at which the replacement happened.
    pub(crate) pos: usize,
    /// Pieces that were removed (in document order).
    pub(crate) removed: Vec<Piece>,
    /// Piece that was inserted from the add buffer, if the replacement was non-empty.
    pub(crate) inserted: Option<Piece>,
}

impl EditRecord {
    /// Byte length of the removed region.
    pub(crate) fn removed_len(&self) -> usize {
        self.removed.iter().map(|piece| piece.len).sum()
    }

    /// Byte length of the inserted text.
    pub(crate) fn inserted_len(&self) -> usize {
        self.inserted.map_or(0, |piece| piece.len)
    }

    /// Returns `true` if nothing was removed.
    pub(crate) fn is_pure_insert(&self) -> bool {
        self.removed.is_empty()
    }

    /// Returns `true` if nothing was inserted.
    pub(crate) fn is_pure_delete(&self) -> bool {
        self.inserted.is_none()
    }

    /// Returns `true` if neither side has content.
    pub(crate) fn is_noop(&self) -> bool {
        self.removed.is_empty() && self.inserted.is_none()
    }
}

/// Piece table over a lazy original source and an append-only add buffer.
#[derive(Debug, Clone)]
pub(crate) struct PieceTable {
    origin: Origin,
    add: Vec<u8>,
    pieces: Vec<Piece>,
    total_len: usize,
}

impl PieceTable {
    /// Creates an empty in-memory table.
    pub(crate) fn empty() -> Self {
        let origin = Origin::Memory(std::sync::Arc::from(&[][..]));
        Self {
            origin,
            add: Vec::new(),
            pieces: Vec::new(),
            total_len: 0,
        }
    }

    /// Creates a table from owned text (always valid UTF-8).
    pub(crate) fn from_text(text: &str) -> Self {
        let bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(text.as_bytes());
        let len = bytes.len();
        let origin = Origin::Memory(bytes);
        let pieces = if len == 0 {
            Vec::new()
        } else {
            vec![Piece::new(Source::Original, 0, len)]
        };
        Self {
            origin,
            add: Vec::new(),
            pieces,
            total_len: len,
        }
    }

    /// Creates a table over a mapped file.
    pub(crate) fn from_mapped(file: MappedFile) -> Self {
        let len = file.bytes().len();
        let origin = Origin::Mapped(std::sync::Arc::new(file));
        let pieces = if len == 0 {
            Vec::new()
        } else {
            vec![Piece::new(Source::Original, 0, len)]
        };
        Self {
            origin,
            add: Vec::new(),
            pieces,
            total_len: len,
        }
    }

    /// Creates a table over a file read in bounded windows on demand.
    pub(crate) fn from_paged(file: PagedFile) -> Self {
        let len = file.len();
        let origin = Origin::Paged(std::sync::Arc::new(file));
        let pieces = if len == 0 {
            Vec::new()
        } else {
            vec![Piece::new(Source::Original, 0, len)]
        };
        Self {
            origin,
            add: Vec::new(),
            pieces,
            total_len: len,
        }
    }

    /// Total length of the document in bytes.
    pub(crate) fn len(&self) -> usize {
        self.total_len
    }

    /// Returns `true` when the document has no bytes.
    pub(crate) fn is_empty(&self) -> bool {
        self.total_len == 0
    }

    /// Number of pieces currently in the table.
    pub(crate) fn piece_count(&self) -> usize {
        self.pieces.len()
    }

    /// Returns `true` if the original bytes come from a file mapping.
    pub(crate) fn is_file_backed(&self) -> bool {
        self.origin.is_file_backed()
    }

    /// Returns `true` if the original bytes come from a live memory map.
    pub(crate) fn is_mapped(&self) -> bool {
        self.origin.is_mapped()
    }

    /// Copies a file-mapped origin into memory and releases the mapping.
    ///
    /// Windows refuses to replace a file that still has an active section
    /// mapping, so saving atomically through a temporary file requires the
    /// mapping to be dropped first. Piece offsets stay valid because the
    /// original byte sequence is unchanged. Paged (large-file) origins hold no
    /// mapping and keep working through positional reads, so they are left
    /// untouched.
    pub(crate) fn detach_from_file(&mut self) {
        #[cfg(windows)]
        if let Origin::Mapped(file) = &self.origin {
            let bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(file.bytes());
            self.origin = Origin::Memory(bytes);
        }
    }

    /// Returns the full original bytes if the document is one contiguous slice.
    pub(crate) fn as_contiguous(&self) -> Option<&[u8]> {
        if self.pieces.is_empty() {
            return if self.total_len == 0 { Some(&[]) } else { None };
        }
        if self.pieces.len() == 1 {
            let piece = self.pieces.first()?;
            if piece.source == Source::Original
                && piece.start == 0
                && piece.len == self.origin.len()
                && piece.len == self.total_len
            {
                return self.origin.as_slice();
            }
        }
        None
    }

    /// Returns a validated byte range as a borrowed slice when it lies inside
    /// one piece, or as an owned vector otherwise.
    pub(crate) fn read_range(&self, range: Range<usize>) -> Result<Cow<'_, [u8]>> {
        self.check_range(&range)?;
        if range.is_empty() {
            return Ok(Cow::Borrowed(&[]));
        }
        let mut offset = 0usize;
        for piece in &self.pieces {
            let piece_end = offset.saturating_add(piece.len);
            if range.start >= offset && range.end <= piece_end {
                let local_start = range.start - offset;
                let len = range.end - range.start;
                if let Some(slice) = self.piece_slice(piece, local_start, len) {
                    return Ok(Cow::Borrowed(slice));
                }
                break;
            }
            if piece_end >= range.end {
                break;
            }
            offset = piece_end;
        }
        let mut out = Vec::with_capacity(range.end - range.start);
        self.for_each_chunk(range, |chunk| out.extend_from_slice(chunk))?;
        Ok(Cow::Owned(out))
    }

    /// Returns the byte at `offset`, if it exists.
    pub(crate) fn byte_at(&self, offset: usize) -> Option<u8> {
        if offset >= self.total_len {
            return None;
        }
        let mut remaining = offset;
        for piece in &self.pieces {
            if remaining < piece.len {
                let absolute = piece.start.saturating_add(remaining);
                return match piece.source {
                    Source::Original => self.origin.byte_at(absolute),
                    Source::Add => self.add.get(absolute).copied(),
                };
            }
            remaining -= piece.len;
        }
        None
    }

    /// Calls `f` with each contiguous chunk intersecting `range`, in order.
    ///
    /// Paged origins are streamed through a bounded scratch buffer so a range
    /// never causes the whole file to be copied into memory.
    pub(crate) fn for_each_chunk(
        &self,
        range: Range<usize>,
        mut f: impl FnMut(&[u8]),
    ) -> Result<()> {
        self.check_range(&range)?;
        if range.is_empty() {
            return Ok(());
        }
        let mut scratch: Vec<u8> = Vec::new();
        let mut piece_start = 0usize;
        for piece in &self.pieces {
            let piece_end = piece_start.saturating_add(piece.len);
            if piece_end <= range.start {
                piece_start = piece_end;
                continue;
            }
            if piece_start >= range.end {
                break;
            }
            let from = range.start.max(piece_start) - piece_start;
            let to = range.end.min(piece_end).saturating_sub(piece_start);
            if to > from {
                let len = to - from;
                if piece.source == Source::Original && !self.origin.is_mapped() {
                    if let Some(slice) = self.piece_slice(piece, from, len) {
                        f(slice);
                    } else {
                        let mut done = 0usize;
                        while done < len {
                            let step = (len - done).min(PAGED_CHUNK_BYTES);
                            scratch.resize(step, 0);
                            let absolute = piece.start.saturating_add(from).saturating_add(done);
                            match &self.origin {
                                Origin::Paged(file) => file.read_into(absolute, &mut scratch)?,
                                _ => {
                                    let slice =
                                        self.piece_slice(piece, from + done, step).unwrap_or(&[]);
                                    scratch.clear();
                                    scratch.extend_from_slice(slice);
                                }
                            }
                            f(&scratch);
                            done += step;
                        }
                    }
                } else if let Some(slice) = self.piece_slice(piece, from, len) {
                    f(slice);
                }
            }
            piece_start = piece_end;
        }
        Ok(())
    }

    /// Replaces `range` with `text` and returns the inverse record.
    ///
    /// The caller is responsible for validating UTF-8 boundaries and for
    /// updating line metadata.
    pub(crate) fn replace(&mut self, range: Range<usize>, text: &str) -> Result<EditRecord> {
        self.check_range(&range)?;
        let old_len = self.total_len;
        let start_idx = self.split_at(range.start);
        let end_idx = self.split_at(range.end);
        let removed: Vec<Piece> = self.pieces.drain(start_idx..end_idx).collect();
        let removed_len: usize = removed.iter().map(|piece| piece.len).sum();
        let inserted = if text.is_empty() {
            None
        } else {
            let add_start = self.add.len();
            self.add.extend_from_slice(text.as_bytes());
            let piece = Piece::new(Source::Add, add_start, text.len());
            self.pieces.insert(start_idx, piece);
            Some(piece)
        };
        self.total_len = old_len - removed_len + text.len();
        Ok(EditRecord {
            pos: range.start,
            removed,
            inserted,
        })
    }

    /// Reverts a previously applied replacement.
    pub(crate) fn undo_record(&mut self, record: &EditRecord) -> Result<()> {
        let len_before = self.total_len;
        let inserted_len = record.inserted_len();
        let removed_len = record.removed_len();
        let end = record
            .pos
            .checked_add(inserted_len)
            .ok_or(FerriteError::OutOfBounds {
                start: record.pos,
                end: usize::MAX,
                len: len_before,
            })?;
        let start_idx = self.split_at(record.pos);
        let end_idx = self.split_at(end);
        if end_idx > start_idx {
            self.pieces.drain(start_idx..end_idx);
        }
        self.pieces
            .splice(start_idx..start_idx, record.removed.iter().copied());
        self.total_len = len_before - inserted_len + removed_len;
        Ok(())
    }

    /// Re-applies a replacement that was previously undone.
    pub(crate) fn redo_record(&mut self, record: &EditRecord) -> Result<()> {
        let len_before = self.total_len;
        let removed_len = record.removed_len();
        let inserted_len = record.inserted_len();
        let end = record
            .pos
            .checked_add(removed_len)
            .ok_or(FerriteError::OutOfBounds {
                start: record.pos,
                end: usize::MAX,
                len: len_before,
            })?;
        let start_idx = self.split_at(record.pos);
        let end_idx = self.split_at(end);
        if end_idx > start_idx {
            self.pieces.drain(start_idx..end_idx);
        }
        if let Some(piece) = record.inserted {
            self.pieces.insert(start_idx, piece);
        }
        self.total_len = len_before - removed_len + inserted_len;
        Ok(())
    }

    /// Checks whether `offset` is a UTF-8 character boundary.
    pub(crate) fn is_char_boundary(&self, offset: usize) -> bool {
        if offset > self.total_len {
            return false;
        }
        if offset == self.total_len {
            return true;
        }
        match self.byte_at(offset) {
            Some(byte) => (byte & 0xC0) != 0x80,
            None => true,
        }
    }

    /// Validates internal piece-table invariants (used by tests).
    #[cfg(test)]
    pub(crate) fn check_invariants(&self) -> bool {
        let mut total = 0usize;
        let origin_len = self.origin.len();
        for piece in &self.pieces {
            if piece.len == 0 {
                return false;
            }
            match piece.source {
                Source::Original => {
                    if piece.start.saturating_add(piece.len) > origin_len {
                        return false;
                    }
                }
                Source::Add => {
                    if piece.start.saturating_add(piece.len) > self.add.len() {
                        return false;
                    }
                }
            }
            total = match total.checked_add(piece.len) {
                Some(value) => value,
                None => return false,
            };
        }
        total == self.total_len
    }

    pub(crate) fn check_range(&self, range: &Range<usize>) -> Result<()> {
        if range.start > range.end {
            return Err(FerriteError::InvalidRange {
                start: range.start,
                end: range.end,
            });
        }
        if range.end > self.total_len {
            return Err(FerriteError::OutOfBounds {
                start: range.start,
                end: range.end,
                len: self.total_len,
            });
        }
        Ok(())
    }

    fn piece_slice(&self, piece: &Piece, local_start: usize, len: usize) -> Option<&[u8]> {
        let end = local_start.checked_add(len)?;
        let start = piece.start.checked_add(local_start)?;
        let end = piece.start.checked_add(end)?;
        match piece.source {
            Source::Original => self.origin.slice(start, end),
            Source::Add => self.add.get(start..end),
        }
    }

    /// Splits the piece containing `pos` so that `pos` becomes a piece boundary
    /// and returns the index of the piece starting at `pos`.
    fn split_at(&mut self, pos: usize) -> usize {
        let mut offset = 0usize;
        for index in 0..self.pieces.len() {
            let Some(piece) = self.pieces.get(index).copied() else {
                break;
            };
            let next = offset.saturating_add(piece.len);
            if pos == offset {
                return index;
            }
            if pos < next {
                let left_len = pos - offset;
                let right = Piece::new(piece.source, piece.start + left_len, piece.len - left_len);
                if let Some(target) = self.pieces.get_mut(index) {
                    target.len = left_len;
                }
                self.pieces.insert(index + 1, right);
                return index + 1;
            }
            offset = next;
        }
        self.pieces.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(table: &PieceTable) -> String {
        let bytes = table
            .read_range(0..table.len())
            .expect("range must be valid");
        String::from_utf8(bytes.into_owned()).expect("table must stay valid UTF-8")
    }

    #[test]
    fn empty_table_has_no_pieces() {
        let table = PieceTable::empty();
        assert_eq!(table.len(), 0);
        assert!(table.as_contiguous().is_some());
        assert!(table.check_invariants());
    }

    #[test]
    fn insert_in_middle_splits_original_piece() {
        let mut table = PieceTable::from_text("hello world");
        let record = table.replace(5..5, ",").expect("insert");
        assert_eq!(text_of(&table), "hello, world");
        assert_eq!(table.piece_count(), 3);
        assert_eq!(record.inserted_len(), 1);
        assert!(record.removed.is_empty());
        assert!(table.check_invariants());
    }

    #[test]
    fn replace_across_pieces_and_undo_redo_roundtrip() {
        let mut table = PieceTable::from_text("alpha beta gamma");
        table.replace(5..5, "123").expect("first insert");
        let record = table.replace(3..11, "XY").expect("replace");
        assert_eq!(text_of(&table), "alpXYta gamma");
        table.undo_record(&record).expect("undo");
        assert_eq!(text_of(&table), "alpha123 beta gamma");
        table.redo_record(&record).expect("redo");
        assert_eq!(text_of(&table), "alpXYta gamma");
        assert!(table.check_invariants());
    }

    #[test]
    fn deletion_reaches_empty_document() {
        let mut table = PieceTable::from_text("abc");
        let record = table.replace(0..3, "").expect("delete all");
        assert_eq!(table.len(), 0);
        assert_eq!(text_of(&table), "");
        table.undo_record(&record).expect("undo");
        assert_eq!(text_of(&table), "abc");
        assert!(table.check_invariants());
    }

    #[test]
    fn range_validation_reports_structured_errors() {
        let table = PieceTable::from_text("abc");
        let reversed = std::ops::Range { start: 2, end: 1 };
        assert!(matches!(
            table.read_range(reversed),
            Err(FerriteError::InvalidRange { .. })
        ));
        assert!(matches!(
            table.read_range(0..4),
            Err(FerriteError::OutOfBounds { .. })
        ));
    }

    #[test]
    fn contiguous_is_only_true_without_edits() {
        let mut table = PieceTable::from_text("abc");
        assert_eq!(table.as_contiguous(), Some(&b"abc"[..]));
        table.replace(1..1, "x").expect("insert");
        assert!(table.as_contiguous().is_none());
    }
}
