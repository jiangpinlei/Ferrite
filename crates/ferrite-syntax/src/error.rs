//! Error types for syntax language loading and registration.

use std::path::PathBuf;

use thiserror::Error;

/// Errors produced by `ferrite-syntax`.
#[derive(Debug, Error)]
pub enum SyntaxError {
    /// A language definition is missing required fields or uses invalid syntax.
    #[error("invalid language definition: {0}")]
    InvalidDefinition(String),

    /// A language with the same id is already registered.
    #[error("language `{0}` is already registered")]
    DuplicateLanguage(String),

    /// A language file could not be read.
    #[error("failed to read language file {path}: {source}")]
    Io {
        /// File that failed to load.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// A language JSON file is malformed.
    #[error("invalid language JSON in {path}: {source}")]
    Json {
        /// File that failed to parse.
        path: PathBuf,
        /// Underlying JSON error.
        #[source]
        source: serde_json::Error,
    },
}

impl SyntaxError {
    /// Returns a stable machine-readable error code.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidDefinition(_) => "invalid_definition",
            Self::DuplicateLanguage(_) => "duplicate_language",
            Self::Io { .. } => "io_error",
            Self::Json { .. } => "json_error",
        }
    }
}

/// Outcome of scanning a directory of language files.
#[derive(Debug, Default)]
pub struct LanguageLoadReport {
    /// Number of languages successfully loaded.
    pub loaded: usize,
    /// Files that failed to load, with context.
    pub errors: Vec<SyntaxError>,
}
