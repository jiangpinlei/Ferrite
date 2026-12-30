//! Ferrite desktop editor, built on `egui`/`eframe`.
//!
//! The crate exposes a single entry point, [`run`], plus the [`FerriteApp`]
//! state type for embedding in tests or alternative frontends. All editing is
//! delegated to `ferrite-core`; this crate only adds presentation, keyboard
//! handling, file dialogs and plugin hosting.

#![deny(missing_docs)]

mod app;
mod column;
mod commands;
mod error;
mod explorer_ops;
mod explorer_panel;
mod explorer_search;
mod file_ops;
mod find_files;
mod folding;
mod fonts;
mod icon;
mod icons;
mod markdown;
mod panels;
mod remote;
mod remote_ops;
mod remote_panel;
mod runner;
mod tabs;
mod text;
mod theme;
mod view;
mod workspace;

use std::path::PathBuf;

use eframe::egui;

pub use app::FerriteApp;
pub use error::AppError;
pub use remote::{ASKPASS_ENV, ASKPASS_FILE_ENV};

/// Starts the desktop application, opening `initial_files` on startup.
///
/// Startup problems that do not prevent the window from opening (missing
/// configuration, unreadable recent files, bad language packs) are reported in
/// the status bar instead of failing.
///
/// # Errors
///
/// Returns [`AppError::Launch`] when the native window or the graphics backend
/// cannot be initialised.
///
/// # Examples
///
/// ```
/// use ferrite_app::AppError;
///
/// // Error codes are stable and machine readable.
/// let err = AppError::Io(std::io::Error::new(
///     std::io::ErrorKind::NotFound,
///     "missing config",
/// ));
/// assert_eq!(err.code(), "app_io_failed");
/// ```
pub fn run(initial_files: Vec<PathBuf>) -> Result<(), AppError> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ferrite")
            .with_app_id("ferrite")
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([520.0, 320.0])
            .with_drag_and_drop(true)
            .with_icon(icon::app_icon()),
        ..Default::default()
    };
    eframe::run_native(
        "Ferrite",
        options,
        Box::new(move |cc| Ok(Box::new(FerriteApp::new(cc, &initial_files)))),
    )?;
    Ok(())
}
