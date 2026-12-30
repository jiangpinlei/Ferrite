//! Host capabilities available to plugin commands.

use std::path::{Path, PathBuf};

/// Operations a plugin command may perform on the editor that hosts it.
///
/// The application implements this trait for its state type; plugins are
/// generic over `C: PluginContext`, so they can be tested with a lightweight
/// mock context and never need to depend on GUI types.
pub trait PluginContext {
    /// Returns the text of the active document, or `None` when no document is open.
    fn active_text(&self) -> Option<String>;

    /// Returns the path of the active document, if it has been saved.
    fn active_path(&self) -> Option<PathBuf>;

    /// Returns the one-based caret line in the active document, if any.
    fn active_line(&self) -> Option<usize>;

    /// Replaces the active document's entire contents with `text`.
    fn replace_active_text(&mut self, text: &str);

    /// Inserts `text` at the caret of the active document.
    fn insert_into_active(&mut self, text: &str);

    /// Opens `path` in the editor, or reports an error in the status area.
    fn open_path(&mut self, path: &Path);

    /// Shows a transient message in the status area.
    fn set_status_message(&mut self, message: &str);
}
