//! Error types for the Ferrite extension system.

use std::path::PathBuf;

use thiserror::Error;

/// Errors produced while registering commands or loading extension assets.
#[derive(Debug, Error)]
pub enum PluginError {
    /// A command with the same id is already registered.
    #[error("command `{0}` is already registered")]
    DuplicateCommand(String),

    /// A plugin or asset-pack manifest is invalid.
    #[error("invalid plugin manifest in {path}: {message}")]
    InvalidManifest {
        /// File that failed validation.
        path: PathBuf,
        /// Human-readable reason.
        message: String,
    },

    /// A file belonging to a plugin could not be read.
    #[error("failed to read plugin file {path}: {source}")]
    Io {
        /// File that failed to load.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// A plugin JSON file is malformed.
    #[error("invalid plugin JSON in {path}: {source}")]
    Json {
        /// File that failed to parse.
        path: PathBuf,
        /// Underlying JSON error.
        #[source]
        source: serde_json::Error,
    },
}

impl PluginError {
    /// Returns a stable machine-readable error code.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::DuplicateCommand(_) => "duplicate_command",
            Self::InvalidManifest { .. } => "invalid_manifest",
            Self::Io { .. } => "io_error",
            Self::Json { .. } => "json_error",
        }
    }
}
