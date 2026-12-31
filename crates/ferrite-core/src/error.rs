//! Error types for the Ferrite document engine.
//!
//! Every failure mode is represented by a structured variant with a stable
//! machine-readable [`FerriteError::code`].

use std::io;

use thiserror::Error;

/// Errors returned by `ferrite-core` operations.
#[derive(Debug, Error)]
pub enum FerriteError {
    /// An operating-system I/O operation failed.
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),

    /// A byte range is outside the document.
    #[error("range {start}..{end} is out of bounds for document of {len} bytes")]
    OutOfBounds {
        /// Inclusive start offset.
        start: usize,
        /// Exclusive end offset.
        end: usize,
        /// Current document length in bytes.
        len: usize,
    },

    /// A byte range has `start > end`.
    #[error("invalid range: start {start} is greater than end {end}")]
    InvalidRange {
        /// Start offset.
        start: usize,
        /// End offset.
        end: usize,
    },

    /// An edit offset does not lie on a UTF-8 character boundary.
    #[error("offset {offset} is not a UTF-8 character boundary (document length {len})")]
    NotCharBoundary {
        /// Offending byte offset.
        offset: usize,
        /// Current document length in bytes.
        len: usize,
    },

    /// A line number is outside the document.
    #[error("line {line} is out of bounds (document has {line_count} lines)")]
    LineOutOfBounds {
        /// Zero-based line index that was requested.
        line: usize,
        /// Number of lines in the document.
        line_count: usize,
    },

    /// A buffer region was expected to be valid UTF-8 but was not.
    #[error("invalid UTF-8 in text buffer at byte {offset}")]
    InvalidUtf8 {
        /// Byte offset where validation failed.
        offset: usize,
    },

    /// A regular expression could not be compiled.
    #[error("invalid search pattern: {0}")]
    InvalidPattern(String),

    /// A save was attempted on an untitled document without a destination.
    #[error("document has no file path; use save_as instead")]
    MissingPath,

    /// The text contains characters that the target encoding cannot represent.
    #[error("text contains characters that cannot be represented in {encoding}")]
    Unencodable {
        /// Display label of the target encoding.
        encoding: &'static str,
    },

    /// A line/column pair could not be resolved.
    #[error("column {column} is not a valid grapheme boundary on line {line}")]
    InvalidColumn {
        /// Zero-based line index.
        line: usize,
        /// Byte or display column that was rejected.
        column: usize,
    },
}

impl FerriteError {
    /// Returns a stable `snake_case` code suitable for logs and machine handling.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_core::FerriteError;
    ///
    /// let err = FerriteError::MissingPath;
    /// assert_eq!(err.code(), "missing_path");
    /// ```
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "io_error",
            Self::OutOfBounds { .. } => "out_of_bounds",
            Self::InvalidRange { .. } => "invalid_range",
            Self::NotCharBoundary { .. } => "not_char_boundary",
            Self::LineOutOfBounds { .. } => "line_out_of_bounds",
            Self::InvalidUtf8 { .. } => "invalid_utf8",
            Self::InvalidPattern(_) => "invalid_pattern",
            Self::MissingPath => "missing_path",
            Self::Unencodable { .. } => "unencodable",
            Self::InvalidColumn { .. } => "invalid_column",
        }
    }
}

/// Convenience result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, FerriteError>;
