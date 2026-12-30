//! Read-only, lazily accessed backing storage for the piece table.
//!
//! File-backed documents use a read-only memory map so opening a large file
//! does not copy it into the heap. The operating system faults in only the
//! pages that are actually rendered, searched or indexed.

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

/// Original (unedited) bytes plus the append-only edit buffer.
#[derive(Debug, Clone)]
pub(crate) enum Origin {
    /// An in-memory byte buffer, typically from decoding or an untitled doc.
    Memory(Arc<[u8]>),
    /// A lazily paged, read-only mapping of an on-disk file.
    Mapped(Arc<MappedFile>),
}

impl Origin {
    /// Length of the original bytes.
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Memory(bytes) => bytes.len(),
            Self::Mapped(file) => file.len,
        }
    }

    /// Returns the whole original slice.
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Self::Memory(bytes) => bytes,
            Self::Mapped(file) => file.bytes(),
        }
    }

    /// Returns `true` if the origin is a file mapping.
    pub(crate) fn is_mapped(&self) -> bool {
        matches!(self, Self::Mapped(_))
    }
}
