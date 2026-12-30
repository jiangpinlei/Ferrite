//! # ferrite-config
//!
//! Persistent, validated settings for Ferrite.
//!
//! Configuration is stored as pretty-printed JSON in the user's platform
//! configuration directory (`%APPDATA%/Ferrite/config.json` on Windows,
//! `$XDG_CONFIG_HOME/ferrite/config.json` or `~/.config/ferrite/config.json`
//! elsewhere). Loading is tolerant: a missing or corrupt file falls back to
//! defaults and reports the problem instead of preventing startup.
//!
//! ## Example
//!
//! ```
//! use ferrite_config::AppConfig;
//! use std::path::Path;
//!
//! let mut config = AppConfig::default();
//! config.remember_recent(Path::new("notes.txt"));
//! assert_eq!(config.recent_files.len(), 1);
//! assert_eq!(config.tab_width, 4);
//! ```

#![deny(missing_docs)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum number of recent files remembered.
pub const MAX_RECENT_FILES: usize = 12;
/// Default editor font size in logical pixels.
pub const DEFAULT_FONT_SIZE: f32 = 15.0;
/// Default tab width in spaces.
pub const DEFAULT_TAB_WIDTH: usize = 4;
/// Files larger than this many bytes skip syntax highlighting by default (4 MiB).
pub const DEFAULT_HIGHLIGHT_LIMIT_BYTES: u64 = 4 * 1024 * 1024;
/// Files at or above this size are treated as large files (16 MiB).
pub const DEFAULT_LARGE_FILE_THRESHOLD_BYTES: u64 = 16 * 1024 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Errors produced while loading or saving configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// Reading or writing the configuration file failed.
    #[error("configuration I/O error at {path}: {source}")]
    Io {
        /// File involved in the failed operation.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },

    /// The configuration file contains invalid JSON.
    #[error("invalid configuration JSON in {path}: {source}")]
    Json {
        /// File that failed to parse.
        path: PathBuf,
        /// Underlying JSON error.
        #[source]
        source: serde_json::Error,
    },
}

impl ConfigError {
    /// Returns a stable machine-readable error code.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "io_error",
            Self::Json { .. } => "json_error",
        }
    }
}

/// User preferences for the Ferrite editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Editor font size in logical pixels.
    pub font_size: f32,
    /// Tab width in spaces.
    pub tab_width: usize,
    /// Whether to draw the line-number gutter.
    pub show_line_numbers: bool,
    /// Whether syntax highlighting is enabled for normal-sized files.
    pub syntax_highlighting: bool,
    /// Files larger than this many bytes open without syntax highlighting.
    pub highlight_limit_bytes: u64,
    /// Threshold above which a document is labelled and treated as a large file.
    pub large_file_threshold_bytes: u64,
    /// Whether to reopen files from the previous session on startup.
    pub restore_session: bool,
    /// Whether long lines wrap to the viewport width.
    pub word_wrap: bool,
    /// Whether spaces, tabs and line ends are drawn visibly.
    pub show_whitespace: bool,
    /// Whether the icon toolbar is visible.
    pub show_toolbar: bool,
    /// Whether the folder workspace sidebar is visible.
    pub show_workspace: bool,
    /// Folder shown in the workspace sidebar, if any.
    pub workspace_folder: Option<PathBuf>,
    /// Whether the dark color theme is active.
    pub dark_theme: bool,
    /// Whether the caret line is highlighted.
    pub highlight_current_line: bool,
    /// Whether indentation guides are drawn inside leading whitespace.
    pub show_indent_guides: bool,
    /// Whether typing a bracket or quote inserts the matching pair.
    pub auto_close_brackets: bool,
    /// Most recently opened files, newest first.
    pub recent_files: Vec<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE,
            tab_width: DEFAULT_TAB_WIDTH,
            show_line_numbers: true,
            syntax_highlighting: true,
            highlight_limit_bytes: DEFAULT_HIGHLIGHT_LIMIT_BYTES,
            large_file_threshold_bytes: DEFAULT_LARGE_FILE_THRESHOLD_BYTES,
            restore_session: false,
            word_wrap: false,
            show_whitespace: false,
            show_toolbar: true,
            show_workspace: false,
            workspace_folder: None,
            dark_theme: true,
            highlight_current_line: true,
            show_indent_guides: true,
            auto_close_brackets: true,
            recent_files: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Clamps numeric values into supported ranges and cleans the recent list.
    pub fn sanitize(&mut self) {
        if !self.font_size.is_finite() {
            self.font_size = DEFAULT_FONT_SIZE;
        }
        self.font_size = self.font_size.clamp(10.0, 36.0);
        self.tab_width = self.tab_width.clamp(1, 16);
        self.highlight_limit_bytes = self
            .highlight_limit_bytes
            .clamp(64 * 1024, 256 * 1024 * 1024);
        self.large_file_threshold_bytes = self
            .large_file_threshold_bytes
            .clamp(1024 * 1024, 16 * 1024 * 1024 * 1024);
        if self
            .workspace_folder
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            self.workspace_folder = None;
        }

        let mut cleaned: Vec<PathBuf> = Vec::with_capacity(self.recent_files.len());
        for path in self.recent_files.drain(..) {
            if path.as_os_str().is_empty() {
                continue;
            }
            if !cleaned.iter().any(|existing| existing == &path) {
                cleaned.push(path);
            }
            if cleaned.len() >= MAX_RECENT_FILES {
                break;
            }
        }
        self.recent_files = cleaned;
    }

    /// Records `path` as the most recent file, moving it to the front if it was
    /// already present and trimming the list to [`MAX_RECENT_FILES`].
    pub fn remember_recent(&mut self, path: &Path) {
        if path.as_os_str().is_empty() {
            return;
        }
        self.recent_files.retain(|existing| existing != path);
        self.recent_files.insert(0, path.to_path_buf());
        self.recent_files.truncate(MAX_RECENT_FILES);
    }

    /// Removes `path` from the recent-files list.
    pub fn forget_recent(&mut self, path: &Path) {
        self.recent_files.retain(|existing| existing != path);
    }

    /// Loads configuration from `path`, applying defaults for missing fields.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Io`] when the file cannot be read and
    /// [`ConfigError::Json`] when it is not valid JSON. Use
    /// [`AppConfig::load_or_default`] for a startup-friendly fallback.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let bytes = fs::read(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut config: Self =
            serde_json::from_slice(&bytes).map_err(|source| ConfigError::Json {
                path: path.to_path_buf(),
                source,
            })?;
        config.sanitize();
        Ok(config)
    }

    /// Loads configuration, returning defaults plus an optional error when the
    /// file is missing or corrupt. This function never fails.
    #[must_use]
    pub fn load_or_default(path: &Path) -> (Self, Option<ConfigError>) {
        match Self::load(path) {
            Ok(config) => (config, None),
            Err(err) => {
                let config = Self::default();
                // A missing file is the normal first-run case, not a problem
                // worth surfacing to the user.
                if err.code() == "io_error"
                    && matches!(&err, ConfigError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound)
                {
                    (config, None)
                } else {
                    (config, Some(err))
                }
            }
        }
    }

    /// Saves the sanitized configuration atomically (temp file + rename).
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Io`] if directories cannot be created, the file
    /// cannot be written, or the atomic rename fails.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let mut clean = self.clone();
        clean.sanitize();
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let json = serde_json::to_vec_pretty(&clean).map_err(|source| ConfigError::Json {
            path: path.to_path_buf(),
            source,
        })?;
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config.json");
        let parent = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let temp = parent.join(format!(
            ".{file_name}.ferrite-{}-{counter}.tmp",
            std::process::id()
        ));
        fs::write(&temp, &json).map_err(|source| ConfigError::Io {
            path: temp.clone(),
            source,
        })?;
        if let Err(source) = fs::rename(&temp, path) {
            if let Err(remove_err) = fs::remove_file(&temp) {
                if remove_err.kind() != io::ErrorKind::NotFound {
                    // Best-effort cleanup; the rename error is the important one.
                }
            }
            return Err(ConfigError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
        Ok(())
    }
}

/// Returns the per-user configuration directory for Ferrite.
///
/// On Windows this is `%APPDATA%/Ferrite`; on Unix-like systems it follows the
/// XDG base directory specification and falls back to `~/.config/ferrite`.
/// If no home directory can be determined, `./.ferrite` is used.
#[must_use]
pub fn config_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("Ferrite");
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("ferrite");
        }
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        return PathBuf::from(home).join(".config").join("ferrite");
    }
    PathBuf::from(".ferrite")
}

/// Returns the default configuration file path (`<config_dir>/config.json`).
#[must_use]
pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

/// Returns the per-user plugin directory (`<config_dir>/plugins`).
#[must_use]
pub fn user_plugins_dir() -> PathBuf {
    config_dir().join("plugins")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ferrite-config-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn defaults_are_sane() {
        let config = AppConfig::default();
        assert_eq!(config.tab_width, 4);
        assert_eq!(config.font_size, 15.0);
        assert!(config.show_line_numbers);
        assert!(config.syntax_highlighting);
        assert!(config.recent_files.is_empty());
        assert!(config.highlight_limit_bytes < config.large_file_threshold_bytes);
    }

    #[test]
    fn sanitize_clamps_values_and_dedupes_recent() {
        let mut config = AppConfig {
            font_size: f32::NAN,
            tab_width: 0,
            highlight_limit_bytes: 1,
            large_file_threshold_bytes: u64::MAX,
            recent_files: vec![
                PathBuf::from("a.txt"),
                PathBuf::from(""),
                PathBuf::from("b.txt"),
                PathBuf::from("a.txt"),
            ],
            ..AppConfig::default()
        };
        config.sanitize();
        assert_eq!(config.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(config.tab_width, 1);
        assert_eq!(config.highlight_limit_bytes, 64 * 1024);
        assert_eq!(config.large_file_threshold_bytes, 16 * 1024 * 1024 * 1024);
        assert_eq!(
            config.recent_files,
            vec![PathBuf::from("a.txt"), PathBuf::from("b.txt")]
        );

        config.font_size = 100.0;
        config.tab_width = 99;
        config.sanitize();
        assert_eq!(config.font_size, 36.0);
        assert_eq!(config.tab_width, 16);
    }

    #[test]
    fn remember_recent_moves_to_front_and_caps_length() {
        let mut config = AppConfig::default();
        for index in 0..(MAX_RECENT_FILES + 5) {
            config.remember_recent(Path::new(&format!("file-{index}.txt")));
        }
        assert_eq!(config.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(
            config.recent_files[0],
            PathBuf::from(format!("file-{}.txt", MAX_RECENT_FILES + 4))
        );
        config.remember_recent(Path::new("file-7.txt"));
        assert_eq!(config.recent_files[0], PathBuf::from("file-7.txt"));
        assert_eq!(
            config
                .recent_files
                .iter()
                .filter(|p| p.as_path() == Path::new("file-7.txt"))
                .count(),
            1
        );
        config.forget_recent(Path::new("file-7.txt"));
        assert!(!config
            .recent_files
            .iter()
            .any(|p| p == Path::new("file-7.txt")));
    }

    #[test]
    fn save_and_load_roundtrip_creates_parent_directories() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join("config.json");
        let mut config = AppConfig {
            font_size: 18.5,
            tab_width: 2,
            show_line_numbers: false,
            restore_session: true,
            ..AppConfig::default()
        };
        config.remember_recent(Path::new("notes.txt"));
        config.save(&path).expect("save");
        let loaded = AppConfig::load(&path).expect("load");
        assert_eq!(loaded, config);
        assert!(!path.with_extension("json.tmp").exists());
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn load_or_default_handles_missing_and_corrupt_files() {
        let dir = temp_dir("fallback");
        let missing = dir.join("missing.json");
        let (config, err) = AppConfig::load_or_default(&missing);
        assert_eq!(config, AppConfig::default());
        assert!(err.is_none());

        let corrupt = dir.join("corrupt.json");
        fs::write(&corrupt, b"{ not valid json").expect("write corrupt");
        let (config, err) = AppConfig::load_or_default(&corrupt);
        assert_eq!(config, AppConfig::default());
        let err = err.expect("corrupt file must be reported");
        assert_eq!(err.code(), "json_error");
        assert!(matches!(
            AppConfig::load(&corrupt),
            Err(ConfigError::Json { .. })
        ));
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn partial_json_uses_defaults_for_missing_fields() {
        let dir = temp_dir("partial");
        let path = dir.join("config.json");
        fs::write(&path, br#"{"tab_width": 8, "font_size": 17.0}"#).expect("write");
        let loaded = AppConfig::load(&path).expect("load");
        assert_eq!(loaded.tab_width, 8);
        assert_eq!(loaded.font_size, 17.0);
        assert!(loaded.show_line_numbers);
        assert_eq!(loaded.highlight_limit_bytes, DEFAULT_HIGHLIGHT_LIMIT_BYTES);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn config_paths_end_with_expected_components() {
        assert!(config_path().ends_with("config.json"));
        assert!(user_plugins_dir().ends_with("plugins"));
    }
}
