//! Read-only, lazily accessed backing storage for the piece table.
//!
//! File-backed documents use a read-only memory map so opening a large file
//! does not copy it into the heap. The operating system faults in only the
//! pages that are actually rendered, searched or indexed. Very large files
//! additionally use the [`PagedFile`] backend, which reads bounded windows on
//! demand instead of keeping a whole-file mapping alive; that keeps private
//! memory flat, lets saves atomically replace the file on Windows, and still
//! leaves untouched data in the operating system page cache.

use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Arc;

use memmap2::{Mmap, MmapOptions};

/// Read-only memory map of a file, optionally skipping a leading BOM.
#[derive(Debug)]
pub(crate) struct MappedFile {
    /// Keeps the mapping alive for the lifetime of the map.
    _file: File,
    map: Mmap,
    offset: usize,
    len: usize,
}

impl MappedFile {
    /// Opens `path` and maps `offset..offset + len` of it.
    ///
    /// Returns `Ok(None)` for an empty file because Windows cannot map a
    /// zero-length file.
    pub(crate) fn open(path: &Path, offset: usize, len: usize) -> io::Result<Option<Self>> {
        if len == 0 {
            return Ok(None);
        }
        let file = File::open(path)?;
        // SAFETY: `file` is kept alive in the returned `MappedFile` for as long
        // as `map` exists. Ferrite never truncates a file it has mapped: saves
        // go through a temporary file and an atomic rename, so the mapping
        // stays valid. The mapping is read-only and every access goes through
        // checked slice bounds.
        let map = unsafe { MmapOptions::new().map(&file)? };
        if offset.saturating_add(len) > map.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "mapped range exceeds file length",
            ));
        }
        Ok(Some(Self {
            _file: file,
            map,
            offset,
            len,
        }))
    }

    /// Returns the mapped bytes.
    pub(crate) fn bytes(&self) -> &[u8] {
        let start = self.offset;
        let end = start.saturating_add(self.len);
        self.map.get(start..end).unwrap_or(&[])
    }
}

/// Maximum bytes read into the bounded scratch buffer for one paged chunk.
pub(crate) const PAGED_CHUNK_BYTES: usize = 256 * 1024;

/// Read-only, on-demand file backing for very large files.
///
/// Only the file handle and range are retained; bytes are fetched into a
/// caller-provided bounded buffer with positional reads. The file is opened
/// with the platform sharing flags used by [`File::open`] (including
/// `FILE_SHARE_DELETE` on Windows), so saving can atomically replace the path
/// while the handle still provides the original bytes for the piece table.
#[derive(Debug)]
pub(crate) struct PagedFile {
    file: File,
    offset: usize,
    len: usize,
}

impl PagedFile {
    /// Opens `path` and exposes `offset..offset + len` through positional reads.
    pub(crate) fn open(path: &Path, offset: usize, len: usize) -> io::Result<Option<Self>> {
        if len == 0 {
            return Ok(None);
        }
        let file = File::open(path)?;
        let file_len = file.metadata()?.len();
        let end = offset.saturating_add(len);
        if u64::try_from(end).map_or(true, |end| end > file_len) {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "paged range exceeds file length",
            ));
        }
        Ok(Some(Self { file, offset, len }))
    }

    /// Length of the exposed range in bytes.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Fills `buf` from the exposed range starting at `start`.
    pub(crate) fn read_into(&self, start: usize, buf: &mut [u8]) -> io::Result<()> {
        let end = start
            .checked_add(buf.len())
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "paged range overflow"))?;
        if end > self.len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "paged range exceeds file length",
            ));
        }
        let mut position = u64::try_from(self.offset + start)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "file offset overflow"))?;
        let mut filled = 0usize;
        while filled < buf.len() {
            let read = read_at(&self.file, &mut buf[filled..], position)?;
            if read == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected end of paged file",
                ));
            }
            filled += read;
            position = position.saturating_add(read as u64);
        }
        Ok(())
    }

    /// Reads a single byte at `start`.
    pub(crate) fn read_byte(&self, start: usize) -> Option<u8> {
        let mut byte = [0u8; 1];
        self.read_into(start, &mut byte).ok()?;
        Some(byte[0])
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.read_at(buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buf, offset)
}

#[cfg(not(any(unix, windows)))]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::io::{Read, Seek, SeekFrom};
    let mut copy = file.try_clone()?;
    copy.seek(SeekFrom::Start(offset))?;
    copy.read(buf)
}

/// Original (unedited) bytes plus the append-only edit buffer.
#[derive(Debug, Clone)]
pub(crate) enum Origin {
    /// An in-memory byte buffer, typically from decoding or an untitled doc.
    Memory(Arc<[u8]>),
    /// A lazily paged, read-only mapping of an on-disk file.
    Mapped(Arc<MappedFile>),
    /// A file read in bounded windows without keeping a whole-file mapping.
    Paged(Arc<PagedFile>),
}

impl Origin {
    /// Length of the original bytes.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Memory(bytes) => bytes.len(),
            Self::Mapped(file) => file.len,
            Self::Paged(file) => file.len(),
        }
    }

    /// Returns the whole original slice when it is already contiguous in memory.
    pub(crate) fn as_slice(&self) -> Option<&[u8]> {
        match self {
            Self::Memory(bytes) => Some(bytes),
            Self::Mapped(file) => Some(file.bytes()),
            Self::Paged(_) => None,
        }
    }

    /// Returns `start..end` as a borrowed slice for contiguous origins.
    pub(crate) fn slice(&self, start: usize, end: usize) -> Option<&[u8]> {
        if start > end {
            return None;
        }
        self.as_slice()?.get(start..end)
    }

    /// Reads one byte at `offset` from any origin.
    pub(crate) fn byte_at(&self, offset: usize) -> Option<u8> {
        match self {
            Self::Memory(bytes) => bytes.get(offset).copied(),
            Self::Mapped(file) => file.bytes().get(offset).copied(),
            Self::Paged(file) => file.read_byte(offset),
        }
    }

    /// Returns `true` if the origin is backed by a file on disk.
    pub(crate) fn is_file_backed(&self) -> bool {
        matches!(self, Self::Mapped(_) | Self::Paged(_))
    }

    /// Returns `true` when the origin keeps a live memory map.
    pub(crate) fn is_mapped(&self) -> bool {
        matches!(self, Self::Mapped(_))
    }
}
