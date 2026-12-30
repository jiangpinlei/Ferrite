//! Errors that can abort the desktop application.

/// Errors surfaced by [`crate::run`] and the native binary.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// The native window or graphics backend failed to start.
    #[error("failed to start the graphical window: {0}")]
    Launch(#[from] eframe::Error),
    /// A file needed during startup could not be read or written.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

impl AppError {
    /// Returns a stable, machine-readable `snake_case` error code.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_app::AppError;
    ///
    /// let err = AppError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"));
    /// assert_eq!(err.code(), "app_io_failed");
    /// ```
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Launch(_) => "app_launch_failed",
            Self::Io(_) => "app_io_failed",
        }
    }
}
