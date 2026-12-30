//! Error type for the Ferrite companion CLI.

use std::io;

use ferrite_config::ConfigError;
use ferrite_core::FerriteError;
use thiserror::Error;

/// Exit code used when a command succeeded.
pub const EXIT_OK: u8 = 0;
/// Exit code used when `search` found no matches.
pub const EXIT_NO_MATCHES: u8 = 1;
/// Exit code used for invalid command-line usage.
pub const EXIT_USAGE: u8 = 2;

/// Errors returned by [`crate::run`].
///
/// Usage errors map to exit code [`EXIT_USAGE`] (2); operational failures map
/// to exit code 1. Every variant exposes a stable `snake_case` code through
/// [`CliError::code`] for scripts and logs.
#[derive(Debug, Error)]
pub enum CliError {
    /// The command line was malformed in a way not covered by a more specific
    /// variant.
    #[error("{0}")]
    Usage(String),

    /// An option name was not recognised by the subcommand.
    #[error("unknown option `{0}` (run `ferrite-cli help` for usage)")]
    UnknownOption(String),

    /// A value-taking option was the last argument.
    #[error("option `{0}` requires a value")]
    MissingValue(String),

    /// An option value could not be parsed.
    #[error("invalid value `{value}` for `{option}`: expected {expected}")]
    InvalidValue {
        /// Option whose value was rejected, including any leading dashes.
        option: String,
        /// Raw value supplied by the user.
        value: String,
        /// Human-readable description of the accepted values.
        expected: &'static str,
    },

    /// A required positional argument was not supplied.
    #[error("missing required argument <{0}>")]
    MissingArgument(&'static str),

    /// The subcommand name was not recognised.
    #[error("unknown subcommand `{0}` (run `ferrite-cli help` for usage)")]
    UnknownSubcommand(String),

    /// A UTF-8 text argument could not be decoded.
    #[error("argument is not valid UTF-8: {0}")]
    NonUtf8Argument(String),

    /// A document operation failed.
    #[error(transparent)]
    Core(#[from] FerriteError),

    /// A configuration operation failed.
    #[error(transparent)]
    Config(#[from] ConfigError),

    /// Serialising JSON output failed.
    #[error(transparent)]
    Json(#[from] serde_json::Error),

    /// An operating-system I/O operation failed.
    #[error(transparent)]
    Io(#[from] io::Error),

    /// The benchmark could not create its synthetic input file.
    #[error("benchmark setup failed: {0}")]
    BenchSetup(String),
}

impl CliError {
    /// Returns a stable `snake_case` code suitable for logs and automation.
    ///
    /// Errors wrapping a [`FerriteError`] or [`ConfigError`] forward the inner
    /// code so that callers can branch on a single taxonomy.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_cli::CliError;
    ///
    /// let error = CliError::UnknownOption("--nope".to_owned());
    /// assert_eq!(error.code(), "unknown_option");
    /// assert_eq!(error.exit_code(), 2);
    /// ```
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Usage(_) => "usage_error",
            Self::UnknownOption(_) => "unknown_option",
            Self::MissingValue(_) => "missing_value",
            Self::InvalidValue { .. } => "invalid_value",
            Self::MissingArgument(_) => "missing_argument",
            Self::UnknownSubcommand(_) => "unknown_subcommand",
            Self::NonUtf8Argument(_) => "non_utf8_argument",
            Self::Core(error) => error.code(),
            Self::Config(error) => error.code(),
            Self::Json(_) => "json_error",
            Self::Io(_) => "io_error",
            Self::BenchSetup(_) => "bench_setup_failed",
        }
    }

    /// Returns the process exit code associated with this error.
    ///
    /// Invalid usage maps to [`EXIT_USAGE`]; every other failure maps to 1.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Usage(_)
            | Self::UnknownOption(_)
            | Self::MissingValue(_)
            | Self::InvalidValue { .. }
            | Self::MissingArgument(_)
            | Self::UnknownSubcommand(_)
            | Self::NonUtf8Argument(_) => EXIT_USAGE,
            Self::Core(_) | Self::Config(_) | Self::Json(_) | Self::Io(_) | Self::BenchSetup(_) => {
                1
            }
        }
    }
}
