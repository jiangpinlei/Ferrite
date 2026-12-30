//! Document storage: lazy file mapping, decoding, line access and persistence.

use std::borrow::Cow;
use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::buffer::{EditRecord, PieceTable};
use crate::encoding::{decode, encode_chunk, Encoding};
use crate::error::{FerriteError, Result};
use crate::line_ending::LineEnding;
use crate::line_index::LineIndex;
use crate::source::MappedFile;

/// Number of leading bytes inspected when guessing the dominant line ending.
const EOL_PROBE_BYTES: usize = 64 * 1024;
/// Buffer size used while streaming saves.
const WRITE_BUFFER_BYTES: usize = 1024 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// An editable text document with lazy file backing.
///
/// Opening a UTF-8 file memory-maps it instead of copying its contents. Only
/// the lines requested by the caller are ever touched, which keeps open time
/// and resident memory low for very large files.
///
/// # Examples
///
/// ```
/// use ferrite_core::Document;
///
/// let doc = Document::from_text("first\nsecond\n");
/// assert_eq!(doc.line_count(), 3);
/// assert_eq!(doc.read_line_text(1).expect("line"), "second");
/// ```
#[derive(Debug)]
pub struct Document {
    pub(crate) buffer: PieceTable,
    pub(crate) line_index: LineIndex,
    path: Option<PathBuf>,
    encoding: Encoding,
    line_ending: LineEnding,
    decode_had_errors: bool,
}

impl Document {
    /// Creates an empty untitled document using UTF-8 and the platform line ending.
    #[must_use]
    pub fn new() -> Self {
        let buffer = PieceTable::empty();
        let line_index = LineIndex::build(&buffer).unwrap_or_default();
        Self {
            buffer,
            line_index,
            path: None,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::native(),
            decode_had_errors: false,
        }
    }

    /// Creates an in-memory document from valid UTF-8 text.
    ///
    /// The line ending is detected from the text; UTF-8 encoding is used.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        let buffer = PieceTable::from_text(text);
        let line_index = LineIndex::build(&buffer).unwrap_or_default();
        let probe_len = text.len().min(EOL_PROBE_BYTES);
        let line_ending = LineEnding::detect(text.as_bytes().get(..probe_len).unwrap_or(&[]));
        Self {
            buffer,
            line_index,
            path: None,
            encoding: Encoding::Utf8,
            line_ending,
            decode_had_errors: false,
        }
    }

    /// Opens a file from disk, decoding non-UTF-8 content into memory.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::Io`] if the file cannot be opened or mapped.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use ferrite_core::Document;
    ///
    /// let doc = Document::open("notes.txt")?;
    /// println!("{} lines", doc.line_count());
    /// # Ok::<(), ferrite_core::FerriteError>(())
    /// ```
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let file_len = fs::metadata(path)?.len();
        let len = usize::try_from(file_len).map_err(|_| {
            FerriteError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "file is too large for this platform",
            ))
        })?;
        if len == 0 {
            return Ok(Self {
                buffer: PieceTable::empty(),
                line_index: LineIndex::default(),
                path: Some(path.to_path_buf()),
                encoding: Encoding::Utf8,
                line_ending: LineEnding::native(),
                decode_had_errors: false,
            });
        }

        let Some(probe_map) = MappedFile::open(path, 0, len)? else {
            return Ok(Self::new_at(path));
        };
        let probe = probe_map.bytes();
        let probe_len = probe.len().min(EOL_PROBE_BYTES);

        // UTF-8 with BOM: validate the body and keep it memory-mapped after the BOM.
        if let Some(body) = probe.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            if crate::encoding::is_valid_utf8(body) {
                drop(probe_map);
                return Self::from_mapped(path, 3, len - 3, Encoding::Utf8Bom);
            }
            let encoded = decode(probe, Encoding::Utf8Bom);
            return Ok(Self::from_decoded(encoded, Some(path.to_path_buf())));
        }

        // UTF-16 with BOM must be decoded before it can be edited as UTF-8.
        if probe.starts_with(&[0xFF, 0xFE]) {
            let encoded = decode(probe, Encoding::Utf16Le);
            return Ok(Self::from_decoded(encoded, Some(path.to_path_buf())));
        }
        if probe.starts_with(&[0xFE, 0xFF]) {
            let encoded = decode(probe, Encoding::Utf16Be);
            return Ok(Self::from_decoded(encoded, Some(path.to_path_buf())));
        }

        // Plain UTF-8: the common case stays zero-copy via mmap.
        if crate::encoding::is_valid_utf8(probe) {
            drop(probe_map);
            return Self::from_mapped(path, 0, len, Encoding::Utf8);
        }

        // Legacy encodings are decoded once into an in-memory buffer.
        let encoding = crate::encoding::detect_encoding(probe);
        let encoded = decode(probe, encoding);
        let eol = LineEnding::detect(
            encoded
                .text
                .as_bytes()
                .get(..probe_len.min(encoded.text.len()))
                .unwrap_or(&[]),
        );
        Ok(Self {
            buffer: PieceTable::from_text(&encoded.text),
            line_index: LineIndex::build(&PieceTable::from_text(&encoded.text)).unwrap_or_default(),
            path: Some(path.to_path_buf()),
            encoding,
            line_ending: eol,
            decode_had_errors: encoded.had_errors,
        })
    }

    /// Creates a document by detecting the encoding of raw bytes.
    ///
    /// The document is untitled and stored in memory.
    ///
    /// # Errors
    ///
    /// Returns an error only if the decoded text cannot be indexed.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let encoding = crate::encoding::detect_encoding(bytes);
        let encoded = decode(bytes, encoding);
        let buffer = PieceTable::from_text(&encoded.text);
        let line_index = LineIndex::build(&buffer)?;
        let probe_len = encoded.text.len().min(EOL_PROBE_BYTES);
        let line_ending =
            LineEnding::detect(encoded.text.as_bytes().get(..probe_len).unwrap_or(&[]));
        Ok(Self {
            buffer,
            line_index,
            path: None,
            encoding,
            line_ending,
            decode_had_errors: encoded.had_errors,
        })
    }

    fn from_mapped(path: &Path, offset: usize, len: usize, encoding: Encoding) -> Result<Self> {
        let Some(mapped) = MappedFile::open(path, offset, len)? else {
            return Ok(Self::new_at(path));
        };
        let buffer = PieceTable::from_mapped(mapped);
        let line_index = LineIndex::build(&buffer)?;
        let probe_end = buffer.len().min(EOL_PROBE_BYTES);
        let mut probe = Vec::with_capacity(probe_end);
        buffer.for_each_chunk(0..probe_end, |chunk| probe.extend_from_slice(chunk))?;
        let line_ending = LineEnding::detect(&probe);
        Ok(Self {
            buffer,
            line_index,
            path: Some(path.to_path_buf()),
            encoding,
            line_ending,
            decode_had_errors: false,
        })
    }

    fn from_decoded(decoded: crate::encoding::DecodedText, path: Option<PathBuf>) -> Self {
        let buffer = PieceTable::from_text(&decoded.text);
        let line_index = LineIndex::build(&buffer).unwrap_or_default();
        let probe_len = decoded.text.len().min(EOL_PROBE_BYTES);
        let line_ending =
            LineEnding::detect(decoded.text.as_bytes().get(..probe_len).unwrap_or(&[]));
        Self {
            buffer,
            line_index,
            path,
            encoding: decoded.encoding,
            line_ending,
            decode_had_errors: decoded.had_errors,
        }
    }

    fn new_at(path: &Path) -> Self {
        Self {
            buffer: PieceTable::empty(),
            line_index: LineIndex::default(),
            path: Some(path.to_path_buf()),
            encoding: Encoding::Utf8,
            line_ending: LineEnding::native(),
            decode_had_errors: false,
        }
    }

    // ------------------------------------------------------------------
    // Metadata
    // ------------------------------------------------------------------

    /// Returns the file path of this document, if it has been saved or opened.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Replaces the file path associated with this document.
    ///
    /// Used after the backing file is renamed or moved so later saves write to
    /// the new location.
    pub fn set_path(&mut self, path: impl Into<PathBuf>) {
        self.path = Some(path.into());
    }

    /// Returns the file name portion of the path, if available.
    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
    }

    /// Returns the encoding used when saving.
    #[must_use]
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Overrides the encoding used for the next save.
    pub fn set_encoding(&mut self, encoding: Encoding) {
        self.encoding = encoding;
    }

    /// Returns the dominant line ending used for newly inserted line breaks.
    #[must_use]
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Overrides the line ending used for newly inserted line breaks.
    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        self.line_ending = line_ending;
    }

    /// Returns `true` if decoding replaced malformed byte sequences.
    #[must_use]
    pub fn decode_had_errors(&self) -> bool {
        self.decode_had_errors
    }

    /// Returns `true` when the original content is memory-mapped from disk.
    #[must_use]
    pub fn is_file_backed(&self) -> bool {
        self.buffer.is_file_backed()
    }

    /// Returns `true` when the original content is mapped and no edits exist yet.
    #[must_use]
    pub fn is_pristine_mapped(&self) -> bool {
        self.buffer.is_file_backed() && self.buffer.as_contiguous().is_some()
    }

    /// Number of pieces currently held by the piece table (diagnostics).
    #[must_use]
    pub fn piece_count(&self) -> usize {
        self.buffer.piece_count()
    }

    // ------------------------------------------------------------------
    // Read-only access
    // ------------------------------------------------------------------

    /// Document length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.buffer.len()
    }

    /// Returns `true` for an empty document.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// Number of logical lines.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.line_index.line_count()
    }

    /// Returns the full original document if it is one contiguous slice.
    #[must_use]
    pub fn contiguous_bytes(&self) -> Option<&[u8]> {
        self.buffer.as_contiguous()
    }

    /// Returns a byte range as a borrowed slice when possible, owned otherwise.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::InvalidRange`] or [`FerriteError::OutOfBounds`]
    /// for invalid ranges.
    pub fn slice(&self, range: Range<usize>) -> Result<Cow<'_, [u8]>> {
        self.buffer.read_range(range)
    }

    /// Returns the complete document text as an owned string.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::InvalidUtf8`] if internal invariants are broken.
    pub fn text(&self) -> Result<String> {
        let mut bytes = Vec::with_capacity(self.len());
        self.buffer.for_each_chunk(0..self.len(), |chunk| {
            bytes.extend_from_slice(chunk);
        })?;
        String::from_utf8(bytes).map_err(|err| FerriteError::InvalidUtf8 {
            offset: err.utf8_error().valid_up_to(),
        })
    }

    /// Returns the byte range of `line` excluding its terminator.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::LineOutOfBounds`] for an invalid line number.
    pub fn line_content_range(&self, line: usize) -> Result<Range<usize>> {
        let (start, content_end, _) = self.line_index.line_bounds(&self.buffer, line).ok_or(
            FerriteError::LineOutOfBounds {
                line,
                line_count: self.line_count(),
            },
        )?;
        Ok(start..content_end)
    }

    /// Returns the full byte range of `line` including its terminator.
    #[must_use]
    pub fn line_full_range(&self, line: usize) -> Option<Range<usize>> {
        self.line_index
            .line_bounds(&self.buffer, line)
            .map(|(start, _, next)| start..next)
    }

    /// Reads the text of `line` without its terminator.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::LineOutOfBounds`] for an invalid line number.
    pub fn read_line_text(&self, line: usize) -> Result<String> {
        let range = self.line_content_range(line)?;
        let start = range.start;
        let bytes = self.buffer.read_range(range)?.into_owned();
        String::from_utf8(bytes).map_err(|err| FerriteError::InvalidUtf8 {
            offset: start + err.utf8_error().valid_up_to(),
        })
    }

    /// Returns the zero-based line containing `offset`.
    ///
    /// Offsets beyond the end are clamped to the last line.
    #[must_use]
    pub fn line_of_offset(&self, offset: usize) -> usize {
        self.line_index.line_of_offset(offset)
    }

    /// Returns `(line, byte_column)` for an offset.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::OutOfBounds`] when `offset > len`.
    pub fn line_col(&self, offset: usize) -> Result<(usize, usize)> {
        if offset > self.len() {
            return Err(FerriteError::OutOfBounds {
                start: offset,
                end: offset,
                len: self.len(),
            });
        }
        let line = self.line_index.line_of_offset(offset);
        let line_start = self.line_index.line_start(line).unwrap_or_default();
        Ok((line, offset.saturating_sub(line_start)))
    }

    /// Resolves a line and byte column to a clamped character-boundary offset.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::LineOutOfBounds`] for an invalid line number.
    pub fn offset_at_line_col(&self, line: usize, byte_col: usize) -> Result<usize> {
        let (start, content_end, _) = self.line_index.line_bounds(&self.buffer, line).ok_or(
            FerriteError::LineOutOfBounds {
                line,
                line_count: self.line_count(),
            },
        )?;
        let mut target = start.saturating_add(byte_col).min(content_end);
        if let Ok(tail) = self.buffer.read_range(target..content_end) {
            let mut advance = 0usize;
            while let Some(byte) = tail.get(advance) {
                if byte & 0xC0 == 0x80 {
                    advance += 1;
                } else {
                    break;
                }
            }
            target = target.saturating_add(advance).min(content_end);
        }
        Ok(target)
    }

    /// Returns `true` if `offset` is a valid UTF-8 character boundary.
    #[must_use]
    pub fn is_char_boundary(&self, offset: usize) -> bool {
        self.buffer.is_char_boundary(offset)
    }

    /// Checks a byte range against the document length.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::InvalidRange`] or [`FerriteError::OutOfBounds`].
    pub fn check_range(&self, range: Range<usize>) -> Result<()> {
        self.buffer.check_range(&range)
    }

    // ------------------------------------------------------------------
    // Mutation (crate-internal, coordinated by `Editor`)
    // ------------------------------------------------------------------

    pub(crate) fn replace_raw(&mut self, range: Range<usize>, text: &str) -> Result<EditRecord> {
        self.buffer.read_range(range.clone())?;
        if !self.buffer.is_char_boundary(range.start) {
            return Err(FerriteError::NotCharBoundary {
                offset: range.start,
                len: self.len(),
            });
        }
        if !self.buffer.is_char_boundary(range.end) {
            return Err(FerriteError::NotCharBoundary {
                offset: range.end,
                len: self.len(),
            });
        }
        let old_len = self.buffer.len();
        let start = range.start;
        let old_end = range.end;
        let new_end = start.saturating_add(text.len());
        let record = self.buffer.replace(range, text)?;
        self.line_index
            .apply_replace(&self.buffer, start, old_end, new_end, old_len)?;
        Ok(record)
    }

    pub(crate) fn undo_record(&mut self, record: &EditRecord) -> Result<()> {
        let old_len = self.buffer.len();
        self.buffer.undo_record(record)?;
        let start = record.pos;
        let old_end = start.saturating_add(record.inserted_len());
        let new_end = start.saturating_add(record.removed_len());
        self.line_index
            .apply_replace(&self.buffer, start, old_end, new_end, old_len)?;
        Ok(())
    }

    pub(crate) fn redo_record(&mut self, record: &EditRecord) -> Result<()> {
        let old_len = self.buffer.len();
        self.buffer.redo_record(record)?;
        let start = record.pos;
        let old_end = start.saturating_add(record.removed_len());
        let new_end = start.saturating_add(record.inserted_len());
        self.line_index
            .apply_replace(&self.buffer, start, old_end, new_end, old_len)?;
        Ok(())
    }

    // ------------------------------------------------------------------
    // Persistence
    // ------------------------------------------------------------------

    /// Saves the document to its current path.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::MissingPath`] for untitled documents and
    /// [`FerriteError::Io`] for filesystem failures.
    pub fn save(&mut self) -> Result<()> {
        let path = self.path.clone().ok_or(FerriteError::MissingPath)?;
        // The document may still be backed by a memory map of `path`. Windows
        // does not allow renaming a temporary file over a mapped file, so copy
        // the original bytes into memory and release the mapping before the
        // atomic replace.
        self.buffer.detach_from_file();
        self.save_to_target(&path)?;
        Ok(())
    }

    /// Saves the document to `path` and remembers that path for future saves.
    ///
    /// # Errors
    ///
    /// Returns [`FerriteError::Io`] for filesystem failures.
    pub fn save_as(&mut self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        self.save_to_target(path)?;
        self.path = Some(path.to_path_buf());
        Ok(())
    }

    fn save_to_target(&self, path: &Path) -> Result<()> {
        let parent = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("untitled");
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp_path = parent.join(format!(
            ".{file_name}.ferrite-{}-{counter}.tmp",
            std::process::id()
        ));

        if let Err(err) = self.write_encoded_file(&temp_path) {
            remove_temp_file(&temp_path);
            return Err(err);
        }
        if let Err(err) = fs::rename(&temp_path, path) {
            remove_temp_file(&temp_path);
            return Err(FerriteError::Io(err));
        }
        Ok(())
    }

    fn write_encoded_file(&self, target: &Path) -> Result<()> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)?;
        let mut writer = BufWriter::with_capacity(WRITE_BUFFER_BYTES, file);
        let bom = self.encoding.bom();
        if !bom.is_empty() {
            writer.write_all(bom)?;
        }
        let mut scratch = Vec::new();
        let mut failure: Option<FerriteError> = None;
        self.buffer.for_each_chunk(0..self.len(), |chunk| {
            if failure.is_some() {
                return;
            }
            let result = if self.encoding.is_utf8() {
                writer.write_all(chunk).map_err(FerriteError::from)
            } else {
                match std::str::from_utf8(chunk) {
                    Ok(text) => {
                        scratch.clear();
                        encode_chunk(&mut scratch, text, self.encoding);
                        writer.write_all(&scratch).map_err(FerriteError::from)
                    }
                    Err(err) => Err(FerriteError::InvalidUtf8 {
                        offset: err.valid_up_to(),
                    }),
                }
            };
            if let Err(err) = result {
                failure = Some(err);
            }
        })?;
        if let Some(err) = failure {
            return Err(err);
        }
        writer.flush()?;
        let file = writer
            .into_inner()
            .map_err(|err| FerriteError::Io(err.into_error()))?;
        file.sync_all()?;
        Ok(())
    }
}

fn remove_temp_file(path: &Path) {
    if let Err(err) = fs::remove_file(path) {
        if err.kind() != std::io::ErrorKind::NotFound {
            log::warn!("failed to remove temporary file {}: {err}", path.display());
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}
