//! Ferrite desktop editor, built on `egui`/`eframe`.
//!
//! The crate exposes a single entry point, [`run`], plus the [`FerriteApp`]
//! state type for embedding in tests or alternative frontends. All editing is
//! delegated to `ferrite-core`; this crate only adds presentation, keyboard
//! handling, file dialogs and plugin hosting.

#![deny(missing_docs)]

mod app;
mod associations;
mod binary_view;
mod column;
mod commands;
mod diff;
mod error;
mod explorer_ops;
mod explorer_panel;
mod explorer_search;
mod features;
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
mod single_instance;
mod tabs;
mod text;
mod theme;
mod updater;
mod view;
mod workspace;

use std::path::PathBuf;

use eframe::egui;

pub use app::FerriteApp;
pub use error::AppError;
pub use remote::{ASKPASS_ENV, ASKPASS_FILE_ENV};

/// Returns the application version, including the release build suffix when
/// the binary was built by the packaging script.
#[must_use]
pub fn app_version() -> &'static str {
    option_env!("FERRITE_BUILD_VERSION")
        .filter(|version| !version.is_empty())
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// Registers Ferrite as an Open With / default text-file handler for the
/// current Windows user. Used by the installer and the in-app repair action.
///
/// # Errors
///
/// Returns a human-readable message when the registry cannot be updated.
pub fn register_file_associations() -> Result<(), String> {
    associations::register_file_associations()
}

/// Removes Ferrite's own file-association registry entries for the current
/// Windows user (used by the uninstaller).
///
/// # Errors
///
/// Returns a human-readable message when the registry cannot be updated.
pub fn unregister_file_associations() -> Result<(), String> {
    associations::unregister_file_associations()
}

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
    run_with_options(initial_files, false)
}

/// Starts the desktop application, optionally forcing a new instance instead
/// of forwarding the files to an already running Ferrite window.
///
/// # Errors
///
/// Returns [`AppError::Launch`] when the native window or the graphics backend
/// cannot be initialised.
pub fn run_with_options(initial_files: Vec<PathBuf>, new_window: bool) -> Result<(), AppError> {
    use single_instance::InstanceStart;
    let instance_start = single_instance::start(&initial_files, new_window);
    if matches!(instance_start, InstanceStart::Forwarded) {
        return Ok(());
    }
    let instance_rx = match instance_start {
        InstanceStart::Server(rx) => Some(rx),
        InstanceStart::Standalone | InstanceStart::Forwarded => None,
    };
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
        Box::new(move |cc| {
            let mut app = FerriteApp::new(cc, &initial_files);
            app.set_instance_receiver(instance_rx);
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}
