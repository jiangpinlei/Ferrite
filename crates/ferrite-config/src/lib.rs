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
//! Alongside the settings the directory contains the Notepad++-style session
//! state: `session.json` describing the open tabs (including untitled ones and
//! their caret positions) and `backup/` holding the unsaved contents of dirty
//! tabs so edits survive closing the application.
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
/// Maximum number of saved SSH connections.
pub const MAX_SSH_CONNECTIONS: usize = 32;
/// Maximum number of recently opened workspace folders remembered.
pub const MAX_RECENT_FOLDERS: usize = 8;
/// Maximum number of open files remembered in a session.
pub const MAX_SESSION_FILES: usize = 64;
/// Default editor font size in logical pixels.
pub const DEFAULT_FONT_SIZE: f32 = 15.0;
/// Default tab width in spaces.
pub const DEFAULT_TAB_WIDTH: usize = 4;
/// Files larger than this many bytes skip syntax highlighting by default (4 MiB).
pub const DEFAULT_HIGHLIGHT_LIMIT_BYTES: u64 = 4 * 1024 * 1024;
/// Files at or above this size are treated as large files (16 MiB).
pub const DEFAULT_LARGE_FILE_THRESHOLD_BYTES: u64 = 16 * 1024 * 1024;

/// SSH location of a remote file edited through the system `sftp` client.
///
/// The location is stored in session snapshots so a remote tab can be
/// restored from its local cache buffer; passwords are never persisted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RemoteLocation {
    /// Host name, IP address or `~/.ssh/config` alias.
    pub host: String,
    /// TCP port (0 is treated as the default 22).
    pub port: u16,
    /// Login user; empty lets OpenSSH pick the configured/default user.
    pub user: String,
    /// Absolute or home-relative path on the server.
    pub path: String,
}

impl RemoteLocation {
    /// Port with zero normalised to the SSH default 22.
    #[must_use]
    pub fn effective_port(&self) -> u16 {
        if self.port == 0 {
            22
        } else {
            self.port
        }
    }

    /// Destination passed to `sftp`: `user@host`, or just `host` when the
    /// user is left to OpenSSH's configuration.
    #[must_use]
    pub fn host_spec(&self) -> String {
        if self.user.is_empty() {
            self.host.clone()
        } else {
            format!("{}@{}", self.user, self.host)
        }
    }

    /// Human-readable `user@host:path` label for tooltips and status text.
    #[must_use]
    pub fn label(&self) -> String {
        format!("{}:{}", self.host_spec(), self.path)
    }
}

/// Saved SSH connection shown in the SSH remote connection browser.
///
/// The password is optional: when the user chooses to remember it, it is
/// stored locally as plain text in `config.json` and never written to the
/// session snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SshConnection {
    /// Stable local identifier used by the connection list.
    pub id: u64,
    /// Display name; falls back to `user@host` when empty.
    pub name: String,
    /// Host name, IP address or `~/.ssh/config` alias.
    pub host: String,
    /// TCP port (0 is treated as the default 22).
    pub port: u16,
    /// Login user; empty lets OpenSSH pick the configured/default user.
    pub user: String,
    /// Saved password or passphrase; empty means "not remembered".
    pub password: String,
    /// Initial remote directory to list after connecting (empty means `/`).
    pub path: String,
}

impl SshConnection {
    /// Port with zero normalised to the SSH default 22.
    #[must_use]
    pub fn effective_port(&self) -> u16 {
        if self.port == 0 {
            22
        } else {
            self.port
        }
    }

    /// Destination passed to `sftp`: `user@host`, or just `host` when the
    /// user is left to OpenSSH's configuration.
    #[must_use]
    pub fn host_spec(&self) -> String {
        if self.user.is_empty() {
            self.host.clone()
        } else {
            format!("{}@{}", self.user, self.host)
        }
    }

    /// Display label, preferring the saved name and falling back to `user@host`.
    #[must_use]
    pub fn display_name(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() {
            self.host_spec()
        } else {
            name.to_owned()
        }
    }

    /// Initial directory to list; an empty path means the filesystem root.
    #[must_use]
    pub fn start_path(&self) -> String {
        let path = self.path.trim();
        if path.is_empty() {
            "/".to_owned()
        } else {
            path.to_owned()
        }
    }

    /// Converts the connection to a remote location pointing at `path`.
    #[must_use]
    pub fn location(&self, path: impl Into<String>) -> RemoteLocation {
        RemoteLocation {
            host: self.host.clone(),
            port: self.effective_port(),
            user: self.user.clone(),
            path: path.into(),
        }
    }
}

/// One tab recorded in a session snapshot ([`SessionSnapshot`]).
///
/// Tabs backed by a file carry its path; untitled tabs only have a title. When
/// a tab had unsaved edits at snapshot time, [`Self::backup`] names the file in
/// the backup directory that holds the edited contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SessionTab {
    /// File backing the tab, or `None` for an untitled tab.
    pub path: Option<PathBuf>,
    /// Display name shown in the tab bar.
    pub title: String,
    /// Backup file name inside the backup directory, when unsaved edits exist.
    pub backup: Option<String>,
    /// Whether the buffer differs from the file on disk.
    pub dirty: bool,
    /// Caret byte offset to restore.
    pub caret: usize,
    /// Top visible line to restore.
    pub scroll_line: usize,
    /// Language id used for highlighting, when it cannot be re-detected.
    pub language: Option<String>,
    /// Line ending style (`"\n"`, `"\r\n"` or `"\r"`) to restore.
    pub line_ending: Option<String>,
    /// SSH origin when [`Self::path`] points at a local cache buffer of a
    /// remote file rather than a plain local file.
    pub remote: Option<RemoteLocation>,
    /// Special view mode for non-text tabs (`"hex"` or `"binary"`), or `None`
    /// for the normal text editor.
    pub view_mode: Option<String>,
}

/// Complete session snapshot persisted to `<config_dir>/session.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSnapshot {
    /// Open tabs in tab-bar order.
    pub tabs: Vec<SessionTab>,
    /// Index of the active tab within [`Self::tabs`].
    pub active: usize,
}

impl SessionSnapshot {
    /// Clamps the active index and drops empty/duplicate tabs.
    pub fn sanitize(&mut self) {
        self.tabs
            .retain(|tab| tab.path.is_some() || !tab.title.is_empty());
        self.tabs.truncate(MAX_SESSION_FILES);
        self.active = if self.tabs.is_empty() {
            0
        } else {
            self.active.min(self.tabs.len() - 1)
        };
    }

    /// Loads a snapshot from `path`, returning `Ok(None)` when the file does
    /// not exist yet.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Io`] for unreadable files other than a missing
    /// one and [`ConfigError::Json`] for invalid JSON.
    pub fn load(path: &Path) -> Result<Option<Self>, ConfigError> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(ConfigError::Io {
                    path: path.to_path_buf(),
                    source,
                })
            }
        };
        let mut snapshot: Self =
            serde_json::from_slice(&bytes).map_err(|source| ConfigError::Json {
                path: path.to_path_buf(),
                source,
            })?;
        snapshot.sanitize();
        Ok(Some(snapshot))
    }

    /// Saves the snapshot atomically (temp file + rename).
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Io`] when directories cannot be created, the
    /// file cannot be written or the rename fails.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let mut clean = self.clone();
        clean.sanitize();
        let json = serde_json::to_vec_pretty(&clean).map_err(|source| ConfigError::Json {
            path: path.to_path_buf(),
            source,
        })?;
        atomic_write(path, &json)
    }
}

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
    /// Whether to keep the session snapshot and unsaved-buffer backups so the
    /// next launch reopens every tab (including unsaved edits) as it was.
    pub restore_session: bool,
    /// Open file paths from the last session, in tab order.
    pub session_files: Vec<PathBuf>,
    /// Index within [`Self::session_files`] of the active tab on startup.
    pub session_active: usize,
    /// Whether long lines wrap to the viewport width.
    pub word_wrap: bool,
    /// Whether spaces, tabs and line ends are drawn visibly.
    pub show_whitespace: bool,
    /// Whether the icon toolbar is visible.
    pub show_toolbar: bool,
    /// Whether the folder workspace sidebar is visible.
    pub show_workspace: bool,
    /// Whether the sidebar is showing the persistent SSH remote explorer.
    pub show_remote_explorer: bool,
    /// Folder shown in the workspace sidebar, if any.
    pub workspace_folder: Option<PathBuf>,
    /// Whether the dark color theme is active.
    pub dark_theme: bool,
    /// Whether the caret line is highlighted.
    pub highlight_current_line: bool,
    /// Whether indentation guides are drawn inside leading whitespace.
    pub show_indent_guides: bool,
    /// Whether Markdown files are edited in rich-text mode (markup hidden on
    /// non-caret lines, headings and inline styles rendered).
    pub markdown_rich: bool,
    /// Whether typing a bracket or quote inserts the matching pair.
    pub auto_close_brackets: bool,
    /// Remembered find-dialog options and query mode.
    pub search_case_sensitive: bool,
    /// Remembered "whole word" search option.
    pub search_whole_word: bool,
    /// Remembered search mode: `normal`, `extended` or `regex`.
    pub search_mode: String,
    /// Remembered regex dot-matches-newline option.
    pub search_match_newline: bool,
    /// Remembered reverse-search option.
    pub search_backward: bool,
    /// Remembered wrap-around option.
    pub search_wrap_around: bool,
    /// Remembered "in selection" option.
    pub search_in_selection: bool,
    /// Whether the find dialog is pinned to the top of the window.
    pub search_pinned: bool,
    /// Most recently opened files, newest first.
    pub recent_files: Vec<PathBuf>,
    /// Most recently opened workspace folders, newest first.
    pub recent_folders: Vec<PathBuf>,
    /// Saved SSH connections for the remote file browser.
    pub ssh_connections: Vec<SshConnection>,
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
            restore_session: true,
            session_files: Vec::new(),
            session_active: 0,
            word_wrap: false,
            show_whitespace: false,
            show_toolbar: true,
            show_workspace: false,
            show_remote_explorer: false,
            workspace_folder: None,
            dark_theme: true,
            highlight_current_line: true,
            show_indent_guides: true,
            markdown_rich: true,
            auto_close_brackets: true,
            search_case_sensitive: false,
            search_whole_word: false,
            search_mode: "normal".to_owned(),
            search_match_newline: false,
            search_backward: false,
            search_wrap_around: true,
            search_in_selection: false,
            search_pinned: false,
            recent_files: Vec::new(),
            recent_folders: Vec::new(),
            ssh_connections: Vec::new(),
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
        self.search_mode = self.search_mode.trim().to_ascii_lowercase();
        if !matches!(self.search_mode.as_str(), "normal" | "extended" | "regex") {
            self.search_mode = "normal".to_owned();
        }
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

        let mut folders: Vec<PathBuf> = Vec::with_capacity(self.recent_folders.len());
        for path in self.recent_folders.drain(..) {
            if path.as_os_str().is_empty() || !path.is_dir() {
                continue;
            }
            if !folders.contains(&path) {
                folders.push(path);
            }
            if folders.len() >= MAX_RECENT_FOLDERS {
                break;
            }
        }
        self.recent_folders = folders;

        let mut session: Vec<PathBuf> =
            Vec::with_capacity(self.session_files.len().min(MAX_SESSION_FILES));
        for path in self.session_files.drain(..) {
            if path.as_os_str().is_empty() {
                continue;
            }
            if !session.contains(&path) {
                session.push(path);
            }
            if session.len() >= MAX_SESSION_FILES {
                break;
            }
        }
        self.session_files = session;
        self.session_active = if self.session_files.is_empty() {
            0
        } else {
            self.session_active.min(self.session_files.len() - 1)
        };

        let mut ssh: Vec<SshConnection> = Vec::new();
        let mut ids: Vec<u64> = Vec::new();
        let mut next_id = 1u64;
        for mut conn in self.ssh_connections.drain(..) {
            conn.name = conn.name.trim().to_owned();
            conn.host = conn.host.trim().to_owned();
            if conn.host.is_empty()
                || conn.host.starts_with('-')
                || conn.host.contains('@')
                || conn
                    .host
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch.is_control())
            {
                continue;
            }
            conn.user = conn.user.trim().to_owned();
            if conn
                .user
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '@')
            {
                conn.user.clear();
            }
            if conn.port == 0 {
                conn.port = 22;
            }
            let path = conn.path.trim().to_owned();
            conn.path = if path.is_empty()
                || path.contains('"')
                || path.chars().any(|ch| ch.is_control() && ch != '\t')
            {
                "/".to_owned()
            } else {
                path
            };
            if conn.id == 0 || ids.contains(&conn.id) {
                while ids.contains(&next_id) {
                    next_id = next_id.saturating_add(1);
                }
                conn.id = next_id;
                next_id = next_id.saturating_add(1).max(1);
            }
            ids.push(conn.id);
            ssh.push(conn);
            if ssh.len() >= MAX_SSH_CONNECTIONS {
                break;
            }
        }
        self.ssh_connections = ssh;
    }

    /// Records the currently open tabs and the active tab index.
    ///
    /// Only the session fields are touched: [`Self::recent_files`] stays a
    /// separate most-recently-opened history (like Notepad++), so restoring a
    /// session never rewrites or reorders the recent list.
    pub fn set_session(&mut self, files: &[PathBuf], active: usize) {
        let mut clean: Vec<PathBuf> = Vec::with_capacity(files.len().min(MAX_SESSION_FILES));
        for path in files {
            if path.as_os_str().is_empty() {
                continue;
            }
            if !clean.contains(path) {
                clean.push(path.clone());
            }
            if clean.len() >= MAX_SESSION_FILES {
                break;
            }
        }
        self.session_active = if clean.is_empty() {
            0
        } else {
            active.min(clean.len() - 1)
        };
        self.session_files = clean;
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

    /// Records a workspace folder as the most recently opened folder.
    pub fn remember_recent_folder(&mut self, path: &Path) {
        self.recent_folders.retain(|existing| existing != path);
        self.recent_folders.insert(0, path.to_path_buf());
        self.recent_folders.truncate(MAX_RECENT_FOLDERS);
    }

    /// Removes `path` from the recent-workspace-folder list.
    pub fn forget_recent_folder(&mut self, path: &Path) {
        self.recent_folders.retain(|existing| existing != path);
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
        // Configs written before session persistence existed store
        // `restore_session: false` as the old default. Upgrade those so their
        // files come back on restart, while still honouring an explicit choice
        // saved by the new version (which always writes `session_files`).
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        if raw.get("session_files").is_none() && !config.restore_session {
            config.restore_session = true;
        }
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
        atomic_write(path, &json)
    }
}

/// Writes `bytes` to `path` via a sibling temp file and a rename so readers
/// never observe a half-written file.
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("ferrite.json");
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temp = parent.join(format!(
        ".{file_name}.ferrite-{}-{counter}.tmp",
        std::process::id()
    ));
    fs::write(&temp, bytes).map_err(|source| ConfigError::Io {
        path: temp.clone(),
        source,
    })?;
    if let Err(source) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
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

/// Returns the session snapshot path (`<config_dir>/session.json`).
#[must_use]
pub fn session_path() -> PathBuf {
    config_dir().join("session.json")
}

/// Returns the directory holding unsaved-buffer backups
/// (`<config_dir>/backup`), mirroring Notepad++'s `backup` folder.
#[must_use]
pub fn backup_dir() -> PathBuf {
    config_dir().join("backup")
}

/// Returns the directory holding local cache buffers of SSH remote files
/// (`<config_dir>/remote-cache`).
#[must_use]
pub fn remote_cache_dir() -> PathBuf {
    config_dir().join("remote-cache")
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

    #[test]
    fn session_restores_tab_order_and_active_index() {
        let mut config = AppConfig::default();
        assert!(config.restore_session);
        let files = vec![
            PathBuf::from("a.txt"),
            PathBuf::from("b.txt"),
            PathBuf::from("a.txt"),
            PathBuf::from("c.txt"),
        ];
        config.remember_recent(Path::new("history.txt"));
        config.set_session(&files, 2);
        assert_eq!(
            config.session_files,
            vec![
                PathBuf::from("a.txt"),
                PathBuf::from("b.txt"),
                PathBuf::from("c.txt")
            ]
        );
        assert_eq!(config.session_active, 2);
        // Session bookkeeping must not rewrite the recent-files history.
        assert_eq!(config.recent_files, vec![PathBuf::from("history.txt")]);

        config.session_active = 999;
        config.sanitize();
        assert_eq!(config.session_active, 2);
    }

    #[test]
    fn legacy_config_without_session_files_is_migrated_to_restore_session() {
        let dir = temp_dir("legacy");
        let path = dir.join("config.json");
        fs::write(
            &path,
            br#"{"restore_session": false, "recent_files": ["notes.txt"]}"#,
        )
        .expect("write legacy config");
        let loaded = AppConfig::load(&path).expect("load");
        assert!(loaded.restore_session);
        assert_eq!(loaded.recent_files, vec![PathBuf::from("notes.txt")]);

        // Once the new version saves an explicit opt-out, keep it.
        let mut explicit = loaded.clone();
        explicit.restore_session = false;
        explicit.set_session(&[PathBuf::from("notes.txt")], 0);
        explicit.save(&path).expect("save");
        let loaded = AppConfig::load(&path).expect("load again");
        assert!(!loaded.restore_session);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn session_is_capped_and_empty_paths_are_ignored() {
        let mut config = AppConfig::default();
        let files: Vec<PathBuf> = (0..(MAX_SESSION_FILES + 10))
            .map(|idx| PathBuf::from(format!("file-{idx}.txt")))
            .chain(std::iter::once(PathBuf::from("")))
            .collect();
        config.set_session(&files, MAX_SESSION_FILES + 5);
        assert_eq!(config.session_files.len(), MAX_SESSION_FILES);
        config.session_active = 999;
        config.sanitize();
        assert_eq!(config.session_active, MAX_SESSION_FILES - 1);

        let dir = temp_dir("session-roundtrip");
        let path = dir.join("config.json");
        config.save(&path).expect("save");
        let loaded = AppConfig::load(&path).expect("load");
        assert_eq!(loaded.session_files, config.session_files);
        assert_eq!(loaded.session_active, config.session_active);
        assert!(loaded.restore_session);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn session_snapshot_roundtrips_and_clamps_active_index() {
        let dir = temp_dir("snapshot-roundtrip");
        let path = dir.join("session.json");
        let snapshot = SessionSnapshot {
            tabs: vec![
                SessionTab {
                    path: Some(PathBuf::from("notes.txt")),
                    title: "notes.txt".to_owned(),
                    backup: Some("notes-deadbeef.bak".to_owned()),
                    dirty: true,
                    caret: 42,
                    scroll_line: 3,
                    language: Some("plain".to_owned()),
                    line_ending: Some("\r\n".to_owned()),
                    remote: Some(RemoteLocation {
                        host: "example.com".to_owned(),
                        port: 2222,
                        user: "root".to_owned(),
                        path: "/etc/hosts".to_owned(),
                    }),
                    view_mode: None,
                },
                SessionTab {
                    path: None,
                    title: "Untitled 1".to_owned(),
                    ..SessionTab::default()
                },
            ],
            active: 9,
        };
        snapshot.save(&path).expect("save snapshot");
        let loaded = SessionSnapshot::load(&path)
            .expect("load snapshot")
            .expect("present");
        assert_eq!(loaded.tabs.len(), 2);
        assert!(loaded.tabs[0].dirty);
        assert_eq!(loaded.tabs[0].backup.as_deref(), Some("notes-deadbeef.bak"));
        assert_eq!(loaded.tabs[0].caret, 42);
        let remote = loaded.tabs[0].remote.as_ref().expect("remote location");
        assert_eq!(remote.host_spec(), "root@example.com");
        assert_eq!(remote.effective_port(), 2222);
        assert_eq!(remote.label(), "root@example.com:/etc/hosts");
        assert_eq!(loaded.active, 1);
        assert_eq!(loaded.tabs[1].path, None);

        let missing = SessionSnapshot::load(&dir.join("missing.json")).expect("missing is ok");
        assert!(missing.is_none());
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn recent_folders_are_unique_newest_first_and_sanitized() {
        let dir = temp_dir("recent-folders");
        fs::create_dir_all(dir.join("one")).unwrap();
        fs::create_dir_all(dir.join("two")).unwrap();
        let one = dir.join("one");
        let two = dir.join("two");
        let mut config = AppConfig::default();
        config.remember_recent_folder(&one);
        config.remember_recent_folder(&two);
        config.remember_recent_folder(&one);
        assert_eq!(config.recent_folders, vec![one.clone(), two.clone()]);
        config.recent_folders.push(dir.join("missing"));
        config.sanitize();
        assert_eq!(config.recent_folders, vec![one, two]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ssh_connections_sanitize_and_assign_ids() {
        let mut config = AppConfig {
            ssh_connections: vec![
                SshConnection {
                    id: 0,
                    name: " 生产 ".to_owned(),
                    host: " 192.168.0.140 ".to_owned(),
                    port: 0,
                    user: " root ".to_owned(),
                    password: "pw".to_owned(),
                    path: " ".to_owned(),
                },
                SshConnection {
                    id: 0,
                    name: String::new(),
                    host: "-bad".to_owned(),
                    ..SshConnection::default()
                },
                SshConnection {
                    id: 0,
                    name: String::new(),
                    host: "example.com".to_owned(),
                    port: 2222,
                    user: "bad user".to_owned(),
                    password: String::new(),
                    path: "/tmp/\"x".to_owned(),
                },
            ],
            ..AppConfig::default()
        };
        config.sanitize();
        assert_eq!(config.ssh_connections.len(), 2);
        let first = &config.ssh_connections[0];
        assert_ne!(first.id, 0);
        assert_eq!(first.name, "生产");
        assert_eq!(first.host, "192.168.0.140");
        assert_eq!(first.port, 22);
        assert_eq!(first.user, "root");
        assert_eq!(first.path, "/");
        assert_eq!(first.display_name(), "生产");
        assert_eq!(first.host_spec(), "root@192.168.0.140");
        let second = &config.ssh_connections[1];
        assert_ne!(second.id, first.id);
        assert_eq!(second.name, "");
        assert_eq!(second.display_name(), "example.com");
        assert_eq!(second.user, "");
        assert_eq!(second.port, 2222);
        assert_eq!(second.path, "/");
    }

    #[test]
    fn session_and_backup_paths_live_under_config_dir() {
        assert!(session_path().ends_with("session.json"));
        assert!(backup_dir().ends_with("backup"));
    }
}
