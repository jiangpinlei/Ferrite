//! # ferrite-core
//!
//! Core document engine for **Ferrite**, a fast, extensible text editor written
//! in Rust.
//!
//! ## Design highlights
//!
//! - **Lazy large-file opening**: UTF-8 files are memory-mapped, and very large
//!   files are read in bounded windows on demand, so opening never copies the
//!   whole file into the heap. Only a compact line index is built.
//! - **Piece table editing**: edits never move the original bytes; they append
//!   to an add buffer and split the piece list. Undo/redo stores exact inverse
//!   records instead of whole-document snapshots.
//! - **Incremental line index**: after an edit only the touched lines are
//!   re-scanned; later line starts are shifted by the edit delta.
//! - **Streaming search**: unmodified files are searched directly in memory;
//!   edited multi-piece documents use a bounded sliding window so search never
//!   copies the whole document.
//! - **Encoding aware**: UTF-8/UTF-16/GB18030/Big5/Shift_JIS/EUC-KR/Windows-1252
//!   detection and round-tripping, with lossy replacement metadata.
//!
//! ## Example
//!
//! ```
//! use ferrite_core::{Editor, Motion, SearchOptions, find_next};
//!
//! let mut editor = Editor::from_text("Ferrite is a Rust text editor.");
//! editor.move_caret(Motion::DocEnd, false);
//! editor.insert_text("\nFast and extensible.")?;
//!
//! let found = find_next(editor.document(), "rust", &SearchOptions::default(), 0, true)?;
//! assert_eq!(found.map(|m| m.range()), Some(13..17));
//! # Ok::<(), ferrite_core::FerriteError>(())
//! ```

#![deny(missing_docs)]

mod buffer;
mod document;
mod editor;
mod encoding;
mod error;
mod line_ending;
mod line_index;
mod search;
mod source;
mod stats;
mod undo;

pub use document::{Document, DEFAULT_PAGED_FILE_THRESHOLD_BYTES};
pub use editor::{Editor, Motion, Selection};
pub use encoding::{
    decode, detect_encoding, encode_chunk, encode_cow, encode_text, is_valid_utf8, DecodedText,
    Encoding,
};
pub use error::{FerriteError, Result};
pub use line_ending::LineEnding;
pub use search::{
    count_matches_in, find_all, find_all_in, find_next, find_next_in, find_previous,
    find_previous_in, replace_all, replace_all_in, replace_next, replace_next_in, ReplaceReport,
    SearchMatch, SearchOptions,
};
pub use stats::DocumentStats;
