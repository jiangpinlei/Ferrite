//! Compact line-start index with incremental updates after edits.
//!
//! `starts[i]` is the byte offset at which line `i` begins. A document that
//! ends with a line break has a final empty line whose start equals the
//! document length. All three common line terminators (`\n`, `\r\n`, `\r`)
//! are recognised; a trailing `\r` at a chunk boundary is resolved against the
//! first byte of the next chunk.

use crate::buffer::PieceTable;
use crate::error::Result;

/// Line-start index over a [`PieceTable`].
#[derive(Debug, Clone)]
pub(crate) struct LineIndex {
    starts: Vec<usize>,
}

impl Default for LineIndex {
    fn default() -> Self {
        Self { starts: vec![0] }
    }
}

impl LineIndex {
    /// Builds a full index for `buffer`.
    pub(crate) fn build(buffer: &PieceTable) -> Result<Self> {
        let mut starts = vec![0usize];
        scan_break_ends(buffer, 0, buffer.len(), |end| {
            starts.push(end);
            true
        })?;
        Ok(Self { starts })
    }

    /// Number of lines (always at least one).
    pub(crate) fn line_count(&self) -> usize {
        self.starts.len().max(1)
    }

    /// Start offset of `line`, if it exists.
    pub(crate) fn line_start(&self, line: usize) -> Option<usize> {
        self.starts.get(line).copied()
    }

    /// All line-start offsets (test diagnostics).
    #[cfg(test)]
    pub(crate) fn starts(&self) -> &[usize] {
        &self.starts
    }

    /// Returns the zero-based line containing `offset`.
    ///
    /// `offset == document_len` belongs to the last line, which is the final
    /// empty line when the document ends with a line break.
    pub(crate) fn line_of_offset(&self, offset: usize) -> usize {
        let index = self.starts.partition_point(|&start| start <= offset);
        index.saturating_sub(1)
    }

    /// Returns the `(start, content_end, next_start)` triple for `line`.
    ///
    /// `next_start` includes the line terminator, while `content_end` excludes
    /// it. Returns `None` when `line` is out of bounds.
    pub(crate) fn line_bounds(
        &self,
        buffer: &PieceTable,
        line: usize,
    ) -> Option<(usize, usize, usize)> {
        let start = *self.starts.get(line)?;
        let next = self
            .starts
            .get(line + 1)
            .copied()
            .unwrap_or_else(|| buffer.len());
        let content_end = content_end_of(buffer, start, next);
        Some((start, content_end, next))
    }

    /// Updates the index after `buffer` changed from length `old_len` to its
    /// current length by replacing `start..old_end` with `start..new_end`.
    ///
    /// Only the lines touching the edit are re-scanned; all later line starts
    /// are shifted by the edit delta.
    pub(crate) fn apply_replace(
        &mut self,
        buffer: &PieceTable,
        start: usize,
        old_end: usize,
        new_end: usize,
        old_len: usize,
    ) -> Result<()> {
        if self.starts.is_empty() {
            *self = Self::build(buffer)?;
            return Ok(());
        }
        let old_line_count = self.starts.len();
        let first_line = self.line_of_offset(start);
        let old_last_line = self.line_of_offset(old_end);
        let has_suffix = old_last_line + 1 < old_line_count;
        let boundary_old = if has_suffix {
            self.starts
                .get(old_last_line + 1)
                .copied()
                .unwrap_or(old_len)
        } else {
            old_len
        };
        let delta = new_end as isize - old_end as isize;
        let boundary_new_signed = boundary_old as isize + delta;
        if boundary_new_signed < 0 {
            // Defensive fallback: the caller supplied inconsistent offsets.
            *self = Self::build(buffer)?;
            return Ok(());
        }
        let boundary_new = boundary_new_signed as usize;
        let scan_start = self.starts.get(first_line).copied().unwrap_or(0);

        let mut new_starts: Vec<usize> = self
            .starts
            .get(..=first_line.min(old_line_count.saturating_sub(1)))
            .unwrap_or(&self.starts)
            .to_vec();
        if new_starts.is_empty() {
            new_starts.push(0);
        }

        if scan_start < boundary_new {
            scan_break_ends(buffer, scan_start, boundary_new, |end| {
                let accept = if has_suffix {
                    end < boundary_new
                } else {
                    end <= boundary_new
                };
                if accept {
                    new_starts.push(end);
                }
                true
            })?;
        }

        if has_suffix {
            let suffix = self.starts.get(old_last_line + 1..).unwrap_or(&[]);
            for &old_start in suffix {
                let shifted = old_start as isize + delta;
                if shifted >= 0 {
                    new_starts.push(shifted as usize);
                }
            }
        }

        self.starts = new_starts;
        Ok(())
    }

    /// Returns `true` if the index matches a freshly built index for `buffer`.
    #[cfg(test)]
    pub(crate) fn matches_rebuild(&self, buffer: &PieceTable) -> bool {
        match Self::build(buffer) {
            Ok(fresh) => fresh.starts == self.starts,
            Err(_) => false,
        }
    }
}

/// Returns the exclusive end of line content for `start..next`, excluding a
/// trailing `\r\n`, `\n` or `\r`.
fn content_end_of(buffer: &PieceTable, start: usize, next: usize) -> usize {
    if next <= start {
        return start;
    }
    let tail_start = next.saturating_sub(2).max(start);
    let tail = match buffer.read_range(tail_start..next) {
        Ok(bytes) => bytes,
        Err(_) => return next,
    };
    let bytes: &[u8] = &tail;
    if bytes.ends_with(b"\r\n") {
        next - 2
    } else if bytes.ends_with(b"\n") || bytes.ends_with(b"\r") {
        next - 1
    } else {
        next
    }
}

/// Calls `emit` for the exclusive end offset of every line break in
/// `start..end` of `buffer`. Stops early when `emit` returns `false`.
fn scan_break_ends(
    buffer: &PieceTable,
    start: usize,
    end: usize,
    mut emit: impl FnMut(usize) -> bool,
) -> Result<()> {
    if start >= end {
        return Ok(());
    }
    let mut pending_cr: Option<usize> = None;
    let mut stopped = false;
    let mut chunk_base = start;
    buffer.for_each_chunk(start..end, |chunk| {
        if stopped || chunk.is_empty() {
            return;
        }
        let base = chunk_base;
        chunk_base = chunk_base.saturating_add(chunk.len());
        let mut idx = 0usize;

        if let Some(cr_abs) = pending_cr.take() {
            match chunk.first() {
                Some(b'\n') => {
                    if !emit(cr_abs.saturating_add(2)) {
                        stopped = true;
                        return;
                    }
                    idx = 1;
                }
                Some(_) => {
                    if !emit(cr_abs.saturating_add(1)) {
                        stopped = true;
                        return;
                    }
                }
                None => {
                    pending_cr = Some(cr_abs);
                    return;
                }
            }
        }

        while idx < chunk.len() && !stopped {
            let Some(rel) = memchr::memchr2(b'\r', b'\n', &chunk[idx..]) else {
                break;
            };
            let pos = idx + rel;
            let abs = base.saturating_add(pos);
            match chunk.get(pos) {
                Some(b'\r') => match chunk.get(pos + 1) {
                    Some(b'\n') => {
                        if !emit(abs.saturating_add(2)) {
                            stopped = true;
                            return;
                        }
                        idx = pos + 2;
                    }
                    Some(_) => {
                        if !emit(abs.saturating_add(1)) {
                            stopped = true;
                            return;
                        }
                        idx = pos + 1;
                    }
                    None => {
                        pending_cr = Some(abs);
                        idx = chunk.len();
                    }
                },
                Some(b'\n') => {
                    if !emit(abs.saturating_add(1)) {
                        stopped = true;
                        return;
                    }
                    idx = pos + 1;
                }
                _ => idx = pos + 1,
            }
        }
    })?;

    if !stopped {
        if let Some(cr_abs) = pending_cr {
            emit(cr_abs.saturating_add(1));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts_of(text: &str) -> Vec<usize> {
        let buffer = PieceTable::from_text(text);
        let index = LineIndex::build(&buffer).expect("index");
        index.starts().to_vec()
    }

    #[test]
    fn empty_document_has_one_line() {
        assert_eq!(starts_of(""), vec![0]);
    }

    #[test]
    fn trailing_newline_creates_empty_last_line() {
        assert_eq!(starts_of("a\nb"), vec![0, 2]);
        assert_eq!(starts_of("a\nb\n"), vec![0, 2, 4]);
        assert_eq!(starts_of("\n\n"), vec![0, 1, 2]);
    }

    #[test]
    fn recognises_crlf_and_lone_cr() {
        assert_eq!(starts_of("a\r\nb\rc\n"), vec![0, 3, 5, 7]);
    }

    #[test]
    fn crlf_split_across_chunks_is_one_break() {
        // Force multiple pieces so that `\r` and `\n` end up in different chunks.
        let mut buffer = PieceTable::from_text("a\r");
        buffer.replace(2..2, "\nb\r\nc").expect("insert");
        let index = LineIndex::build(&buffer).expect("index");
        assert_eq!(index.starts(), &[0, 3, 6]);
    }

    #[test]
    fn incremental_updates_match_rebuild_for_many_edits() {
        let mut buffer = PieceTable::from_text("one\r\ntwo\nthree\rfour");
        let mut index = LineIndex::build(&buffer).expect("index");
        let edits: Vec<(std::ops::Range<usize>, &str)> = vec![
            (0..0, "zero\n"),
            (5..8, "ONE\r\n"),
            (0..4, ""),
            (3..3, "\n\n"),
            (buffer.len()..buffer.len(), "\r\nfive"),
        ];
        for (range, text) in edits {
            let old_len = buffer.len();
            let start = range.start;
            let old_end = range.end;
            let new_end = start + text.len();
            // Skip edits whose offsets are no longer char boundaries.
            if !buffer.is_char_boundary(start) || !buffer.is_char_boundary(old_end) {
                continue;
            }
            buffer.replace(range.clone(), text).expect("replace");
            index
                .apply_replace(&buffer, start, old_end, new_end, old_len)
                .expect("update");
            assert!(
                index.matches_rebuild(&buffer),
                "incremental index diverged after replacing {range:?} with {text:?}"
            );
        }
    }

    #[test]
    fn line_bounds_exclude_terminators() {
        let buffer = PieceTable::from_text("alpha\r\nbeta\ngamma\rdelta");
        let index = LineIndex::build(&buffer).expect("index");
        assert_eq!(index.line_bounds(&buffer, 0), Some((0, 5, 7)));
        assert_eq!(index.line_bounds(&buffer, 1), Some((7, 11, 12)));
        assert_eq!(index.line_bounds(&buffer, 2), Some((12, 17, 18)));
        assert_eq!(index.line_bounds(&buffer, 3), Some((18, 23, 23)));
        assert_eq!(index.line_bounds(&buffer, 4), None);
    }

    #[test]
    fn line_of_offset_handles_end_of_document() {
        let buffer = PieceTable::from_text("a\nb\n");
        let index = LineIndex::build(&buffer).expect("index");
        assert_eq!(index.line_of_offset(0), 0);
        assert_eq!(index.line_of_offset(1), 0);
        assert_eq!(index.line_of_offset(2), 1);
        assert_eq!(index.line_of_offset(3), 1);
        assert_eq!(index.line_of_offset(4), 2);
    }
}
