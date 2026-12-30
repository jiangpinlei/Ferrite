//! Minimal, safe, dependency-free replacement for the `webbrowser` crate.
//!
//! `egui-winit` (pulled in by `eframe`) enables its `links` feature, which
//! depends on `webbrowser` only to implement [`open`]. Upstream `webbrowser`
//! 1.2.x declares `#[link(name = "shlwapi", kind = "raw-dylib")]` on Windows,
//! which requires a working `dlltool` + GNU `as` pair when building with the
//! `x86_64-pc-windows-gnu` toolchain. Some minimal GNU toolchains ship
//! `dlltool.exe` without the assembler it shells out to, so linking fails.
//!
//! This crate provides the single function `egui-winit` needs using only
//! `std::process::Command`, with no `unsafe` code and no `raw-dylib` link
//! attributes. It is wired in through `[patch.crates-io]` in the workspace
//! manifest.
//!
//! # Examples
//!
//! ```no_run
//! let result = webbrowser::open("https://example.com");
//! if let Err(error) = result {
//!     eprintln!("could not open browser: {error}");
//! }
//! ```

use std::fmt;
use std::process::Command;

/// Errors returned when a URL cannot be handed to the system launcher.
#[derive(Debug)]
pub enum Error {
    /// The URL was empty or only whitespace.
    EmptyUrl,
    /// The current platform has no known URL launcher.
    UnsupportedPlatform,
    /// The launcher process could not be started.
    Launch {
        /// Program that was attempted.
        program: &'static str,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// The launcher process started but reported a failure.
    LauncherFailed {
        /// Program that was run.
        program: &'static str,
        /// Exit code, if the process exited normally.
        code: Option<i32>,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyUrl => f.write_str("browser URL must not be empty"),
            Self::UnsupportedPlatform => {
                f.write_str("opening a browser is not supported on this platform")
            }
            Self::Launch { program, source } => {
                write!(f, "failed to launch browser via `{program}`: {source}")
            }
            Self::LauncherFailed { program, code } => match code {
                Some(code) => write!(f, "`{program}` exited with status code {code}"),
                None => write!(f, "`{program}` terminated by a signal"),
            },
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Launch { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Launcher program and arguments for a URL on the given platform family.
///
/// Kept separate from process spawning so the platform mapping can be tested
/// deterministically on any host.
fn launch_spec(url: &str, platform: Platform) -> Result<(&'static str, Vec<&str>), Error> {
    if url.trim().is_empty() {
        return Err(Error::EmptyUrl);
    }
    Ok(match platform {
        Platform::Windows => ("rundll32.exe", vec!["url.dll,FileProtocolHandler", url]),
        Platform::MacOs => ("open", vec![url]),
        Platform::Linux => ("xdg-open", vec![url]),
    })
}

/// Platform families understood by [`launch_spec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Windows,
    MacOs,
    Linux,
}

/// Returns the platform family of the current build target.
const fn host_platform() -> Option<Platform> {
    if cfg!(target_os = "windows") {
        Some(Platform::Windows)
    } else if cfg!(target_os = "macos") {
        Some(Platform::MacOs)
    } else if cfg!(target_os = "linux") || cfg!(target_os = "freebsd") {
        Some(Platform::Linux)
    } else {
        None
    }
}

/// Opens `url` with the operating system's default handler.
///
/// The URL is passed directly as a process argument (never through a shell),
/// so characters such as `&` or `|` in the address are not interpreted.
///
/// # Errors
///
/// Returns [`Error::EmptyUrl`] when `url` is blank,
/// [`Error::UnsupportedPlatform`] on platforms without a known launcher,
/// [`Error::Launch`] when the launcher cannot be spawned, and
/// [`Error::LauncherFailed`] when it exits unsuccessfully.
///
/// # Examples
///
/// ```no_run
/// webbrowser::open("https://example.com")?;
/// # Ok::<(), webbrowser::Error>(())
/// ```
pub fn open(url: &str) -> Result<(), Error> {
    let platform = host_platform().ok_or(Error::UnsupportedPlatform)?;
    let (program, args) = launch_spec(url, platform)?;
    let status = Command::new(program)
        .args(&args)
        .status()
        .map_err(|source| Error::Launch { program, source })?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::LauncherFailed {
            program,
            code: status.code(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{launch_spec, Error, Platform};

    #[test]
    fn rejects_blank_urls() {
        for platform in [Platform::Windows, Platform::MacOs, Platform::Linux] {
            assert!(matches!(launch_spec("", platform), Err(Error::EmptyUrl)));
            assert!(matches!(launch_spec("   ", platform), Err(Error::EmptyUrl)));
        }
    }

    #[test]
    fn windows_uses_rundll32_without_a_shell() {
        let (program, args) = launch_spec("https://example.com/?a=1&b=2", Platform::Windows)
            .expect("valid URL must produce a launch spec");
        assert_eq!(program, "rundll32.exe");
        assert_eq!(
            args,
            vec![
                "url.dll,FileProtocolHandler",
                "https://example.com/?a=1&b=2"
            ]
        );
    }

    #[test]
    fn unix_families_use_their_native_opener() {
        let (mac_program, mac_args) =
            launch_spec("https://example.com", Platform::MacOs).expect("valid URL");
        assert_eq!(mac_program, "open");
        assert_eq!(mac_args, vec!["https://example.com"]);

        let (linux_program, linux_args) =
            launch_spec("https://example.com", Platform::Linux).expect("valid URL");
        assert_eq!(linux_program, "xdg-open");
        assert_eq!(linux_args, vec!["https://example.com"]);
    }

    #[test]
    fn error_display_is_descriptive() {
        assert_eq!(Error::EmptyUrl.to_string(), "browser URL must not be empty");
        let io_error = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");
        let launch = Error::Launch {
            program: "xdg-open",
            source: io_error,
        };
        assert!(launch.to_string().contains("xdg-open"));
        assert!(std::error::Error::source(&launch).is_some());
    }
}
