//! # ferrite-cli
//!
//! Headless companion CLI for **Ferrite**, the Rust text editor.
//!
//! The binary exposes the same document engine the desktop application uses:
//! metadata inspection, streaming statistics, literal/regex search, encoding
//! and line-ending conversion, configuration inspection, and a benchmark
//! harness for large-file behaviour.
//!
//! Argument parsing and command implementations live in the library crate so
//! they can be tested without spawning a process.
//!
//! ## Examples
//!
//! ```
//! use std::ffi::OsString;
//! use ferrite_cli::{run, EXIT_OK};
//!
//! let mut output = Vec::new();
//! let code = run(&[OsString::from("--version")], &mut output)?;
//! assert_eq!(code, EXIT_OK);
//! assert!(String::from_utf8_lossy(&output).starts_with("ferrite-cli "));
//! # Ok::<(), ferrite_cli::CliError>(())
//! ```

#![deny(missing_docs)]

mod args;
mod bench;
mod commands;
mod error;

pub use error::{CliError, EXIT_NO_MATCHES, EXIT_OK, EXIT_USAGE};

use std::ffi::OsString;
use std::io::Write;

/// Runs the CLI with `args` (excluding the program name), writing standard
/// output to `out`.
///
/// Returns the process exit code: [`EXIT_OK`] on success, [`EXIT_NO_MATCHES`]
/// when a `search` command found nothing, or an error carrying its own
/// [`CliError::exit_code`].
///
/// # Errors
///
/// Returns [`CliError`] for malformed command lines, I/O failures, invalid
/// search patterns, or unreadable configuration files.
///
/// # Examples
///
/// ```
/// use std::ffi::OsString;
/// use ferrite_cli::{run, EXIT_OK};
///
/// let mut output = Vec::new();
/// let code = run(&[OsString::from("--help")], &mut output)?;
/// assert_eq!(code, EXIT_OK);
/// assert!(String::from_utf8_lossy(&output).contains("USAGE"));
/// # Ok::<(), ferrite_cli::CliError>(())
/// ```
pub fn run<W: Write>(args: &[OsString], out: &mut W) -> Result<u8, CliError> {
    match args::parse(args)? {
        args::Invocation::Help => {
            write!(out, "{}", args::HELP)?;
            Ok(EXIT_OK)
        }
        args::Invocation::Version => {
            writeln!(out, "ferrite-cli {}", env!("CARGO_PKG_VERSION"))?;
            Ok(EXIT_OK)
        }
        args::Invocation::Command(command) => commands::execute(command, out),
    }
}
