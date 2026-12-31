//! Application state, command dispatch and the eframe `App` implementation.

use std::collections::HashMap;
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, ViewportCommand};
use ferrite_config::{
    backup_dir, config_path, session_path, user_plugins_dir, AppConfig, RemoteLocation,
    SessionSnapshot, SessionTab, DEFAULT_FONT_SIZE, MAX_SESSION_FILES,
};
use ferrite_core::{Editor, Encoding, LineEnding, SearchOptions};
use ferrite_plugin::{discover_asset_packs, AssetPack, PluginContext, PluginHost};
use ferrite_syntax::{FoldStyle, LanguageRegistry};
use ferrite_text_tools::TextToolsPlugin;

use crate::commands;
use crate::explorer_search::ExplorerSearchState;
use crate::file_ops;
use crate::find_files::FileHit;
use crate::fonts;
use crate::remote::{
    self, RemoteCreateOutcome, RemoteFetchOutcome, RemoteListOutcome, RemoteState,
};
use crate::runner::RunConsole;
use crate::tabs::{FileStamp, Tab};
use crate::theme::{Palette, ThemeMode};
use crate::workspace::Workspace;

/// Active tab of the find/replace panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum FindTab {
    /// Find, count and list matches.
    #[default]
    Find,
    /// Find and replace in the active document.
    Replace,
    /// Search and replace across a folder.
    FindFiles,
    /// Mark every match in the active document.
    Mark,
}

impl FindTab {
    /// All tabs in display order.
    pub(crate) const ALL: [Self; 4] = [Self::Find, Self::Replace, Self::FindFiles, Self::Mark];

    /// Returns the short tab label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Find => "查找",
            Self::Replace => "替换",
            Self::FindFiles => "文件查找",
            Self::Mark => "标记",
        }
    }
}

/// How the query text is interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SearchMode {
    /// Literal text.
    #[default]
    Normal,
    /// Literal text with `\n`, `\r`, `\t`, `\0`, `\xHH` and `\u{...}` escapes.
    Extended,
    /// Regular expression (`$1` capture references in the replacement).
    Regex,
}

impl SearchMode {
    /// All modes in display order.
    pub(crate) const ALL: [Self; 3] = [Self::Normal, Self::Extended, Self::Regex];

    /// Returns the short mode label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Normal => "普通",
            Self::Extended => "扩展",
            Self::Regex => "正则表达式",
        }
    }
}

/// One entry in the find panel's result list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchHit {
    /// Tab containing the match.
    pub(crate) tab_id: u64,
    /// Zero-based line number.
    pub(crate) line: usize,
    /// Byte column within the line.
    pub(crate) column: usize,
    /// Byte range of the match in the tab's document.
    pub(crate) range: Range<usize>,
    /// Trimmed single-line preview around the match.
    pub(crate) preview: String,
}

/// State of the inline find/replace panel.
#[derive(Debug)]
pub(crate) struct SearchState {
    /// Whether the find/replace dialog is visible.
    pub(crate) open: bool,
    /// Active tab.
    pub(crate) tab: FindTab,
    /// Search query.
    pub(crate) query: String,
    /// Replacement text.
    pub(crate) replacement: String,
    /// Case-sensitive matching.
    pub(crate) case_sensitive: bool,
    /// Whole-word matching.
    pub(crate) whole_word: bool,
    /// Query interpretation mode.
    pub(crate) mode: SearchMode,
    /// Let `.` match line breaks in regex mode.
    pub(crate) match_newline: bool,
    /// Search backwards when pressing "find next".
    pub(crate) backward: bool,
    /// Wrap around at the end/start of the document or scope.
    pub(crate) wrap_around: bool,
    /// Restrict searches to the selected text.
    pub(crate) in_selection: bool,
    /// Frozen selection range used while "in selection" is active.
    pub(crate) scope: Option<Range<usize>>,
    /// Result or error message of the last action.
    pub(crate) message: Option<String>,
    /// Focus the query field on the next frame.
    pub(crate) focus_query: bool,
    /// Whether a dialog text field held keyboard focus at the end of the
    /// previous frame; lets Escape close the dialog even though egui clears
    /// focus before panels run on the Escape frame.
    pub(crate) field_focused: bool,
    /// Most recent queries, newest first.
    pub(crate) query_history: Vec<String>,
    /// Most recent replacements, newest first.
    pub(crate) replace_history: Vec<String>,
    /// Matches listed by "find in current file" or "find in open files".
    pub(crate) results: Vec<SearchHit>,
    /// Summary for the result list.
    pub(crate) results_title: Option<String>,
    /// Pin the find dialog to the top edge of the window.
    pub(crate) pinned: bool,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            open: false,
            tab: FindTab::Find,
            query: String::new(),
            replacement: String::new(),
            case_sensitive: false,
            whole_word: false,
            mode: SearchMode::Normal,
            match_newline: false,
            backward: false,
            wrap_around: true,
            in_selection: false,
            scope: None,
            message: None,
            focus_query: false,
            field_focused: false,
            query_history: Vec::new(),
            replace_history: Vec::new(),
            results: Vec::new(),
            results_title: None,
            pinned: false,
        }
    }
}

impl SearchState {
    /// Builds engine search options for the current mode and checkboxes.
    pub(crate) fn options(&self) -> SearchOptions {
        SearchOptions {
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.mode == SearchMode::Regex,
            extended: self.mode == SearchMode::Extended,
            match_newline: self.match_newline,
        }
    }

    /// Records the current query in the most-recent-first history.
    pub(crate) fn remember_query(&mut self) {
        push_history(&mut self.query_history, &self.query);
    }

    /// Records the current replacement in the most-recent-first history.
    pub(crate) fn remember_replacement(&mut self) {
        push_history(&mut self.replace_history, &self.replacement);
    }
}

/// Applies a language's indentation profile to `editor`.
///
/// Languages without an explicit width fall back to the global preference.
/// Bracket-based languages enable bracket-aware Enter indentation; indentation
/// languages (Python, YAML, Makefile) also indent after a trailing colon.
pub(crate) fn apply_language_profile(
    registry: &LanguageRegistry,
    default_tab_width: usize,
    editor: &mut Editor,
    language_id: &str,
) {
    let Some(definition) = registry.find(language_id).map(|l| l.definition()) else {
        editor.set_tab_width(default_tab_width);
        editor.set_indent_with_tabs(false);
        editor.set_smart_indent(false);
        editor.set_indent_after_colon(false);
        return;
    };
    editor.set_tab_width(definition.indent_width.unwrap_or(default_tab_width));
    editor.set_indent_with_tabs(definition.indent_with_tabs);
    editor.set_smart_indent(matches!(
        definition.fold,
        FoldStyle::Brace | FoldStyle::Indent
    ));
    editor.set_indent_after_colon(definition.fold == FoldStyle::Indent);
}

/// Formats the current indentation setting for the status bar and messages.
pub(crate) fn indent_label(editor: &Editor) -> String {
    if editor.indent_with_tabs() {
        format!("Tab×{}", editor.tab_width().max(1))
    } else {
        format!("{} 空格", editor.tab_width().max(1))
    }
}

/// Maximum number of entries kept in the query and replacement histories.
const MAX_HISTORY: usize = 12;

/// Inserts `value` at the front of `history`, removing duplicates and keeping
/// at most [`MAX_HISTORY`] entries.
fn push_history(history: &mut Vec<String>, value: &str) {
    if value.is_empty() {
        return;
    }
    history.retain(|entry| entry != value);
    history.insert(0, value.to_owned());
    history.truncate(MAX_HISTORY);
}

/// Opens the containing folder of `path` in the system file manager and, where
/// supported, selects the file itself.
pub(crate) fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(target_os = "windows")]
    let path = strip_verbatim_prefix(path);
    let spawn = |mut command: std::process::Command| -> Result<(), String> {
        command.spawn().map(|_| ()).map_err(|err| format!("{err}"))
    };
    #[cfg(target_os = "windows")]
    {
        // `/select,` requires an existing target; for a missing file Explorer
        // falls back to an unrelated default folder instead of its parent.
        if path.exists() {
            let mut command = std::process::Command::new("explorer");
            command.arg(explorer_select_arg(&path));
            if spawn(command).is_ok() {
                return Ok(());
            }
        }
        let mut fallback = std::process::Command::new("explorer");
        fallback.arg(path.parent().unwrap_or(&path));
        spawn(fallback)
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(&path);
        spawn(command)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path.parent().unwrap_or(&path));
        spawn(command)
    }
}

/// Strips the `\\?\` verbatim prefix that `std::fs::canonicalize` produces on
/// Windows; Explorer does not accept it in `/select,` arguments.
#[cfg(target_os = "windows")]
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    match raw.strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

/// Builds the single `/select,<path>` argument Explorer expects for revealing
/// and selecting a file (including paths with spaces).
///
/// Do **not** add literal quotes around the path here: `std::process::Command`
/// already quotes the whole argument when it contains spaces, and Windows CRT
/// parsing turns that into `/select,<path>` (no quote characters). Embedding
/// quotes manually makes them survive as literal characters in Explorer's
/// argv, so `/select,` fails to resolve the path and opens the wrong folder.
#[cfg(target_os = "windows")]
fn explorer_select_arg(path: &Path) -> std::ffi::OsString {
    let path = strip_verbatim_prefix(path.to_path_buf());
    std::ffi::OsString::from(format!("/select,{}", path.display()))
}

/// State of the "find in files" tab.
#[derive(Debug, Default)]
pub(crate) struct FindFilesState {
    /// Folder being searched.
    pub(crate) folder: Option<PathBuf>,
    /// Matches from the last search.
    pub(crate) hits: Vec<FileHit>,
    /// Files scanned by the last search.
    pub(crate) files_scanned: usize,
    /// Distinct files with matches.
    pub(crate) files_matched: usize,
    /// Whether the last search stopped at the hit cap.
    pub(crate) truncated: bool,
    /// Elapsed time of the last search in milliseconds.
    pub(crate) elapsed_ms: u128,
    /// Status or error message.
    pub(crate) message: Option<String>,
    /// Per-file errors collected during the last search.
    pub(crate) errors: Vec<String>,
}

/// Cached search-match highlight ranges for the active tab.
#[derive(Debug, Default)]
pub(crate) struct MatchCache {
    key: Option<MatchCacheKey>,
    pub(crate) ranges: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MatchCacheKey {
    tab_id: u64,
    revision: u64,
    query: String,
    options: SearchOptions,
}

/// Sections of the preferences window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrefTab {
    General,
    Editor,
    Appearance,
}

impl PrefTab {
    pub(crate) const ALL: [Self; 3] = [Self::General, Self::Editor, Self::Appearance];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::General => "通用",
            Self::Editor => "编辑器",
            Self::Appearance => "外观",
        }
    }
}

/// State of the command palette window.
#[derive(Debug, Default)]
pub(crate) struct PaletteState {
    pub(crate) open: bool,
    pub(crate) query: String,
    pub(crate) selected: usize,
    pub(crate) focus: bool,
}

/// State of the go-to-line window.
#[derive(Debug, Default)]
pub(crate) struct GotoState {
    pub(crate) open: bool,
    pub(crate) input: String,
    pub(crate) error: Option<String>,
    pub(crate) focus: bool,
}

/// A batch of tabs pending close confirmation, optionally followed by exit.
#[derive(Debug)]
pub(crate) struct PendingClose {
    /// Ids of tabs still to close, in order.
    pub(crate) queue: Vec<u64>,
    /// Send `ViewportCommand::Close` once the queue is drained.
    pub(crate) exit_after: bool,
}

/// Target of a file-management dialog or delete confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EntryTarget {
    /// A filesystem path inside the local explorer.
    Local(PathBuf),
    /// A remote path under a saved SSH connection.
    Remote { connection_id: u64, path: String },
}

/// Operation requested by the entry dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryDialogKind {
    /// Create a file in the target directory.
    NewFile,
    /// Create a sub-folder in the target directory.
    NewFolder,
    /// Rename the target path using a new name.
    Rename,
    /// Move the target path into the directory typed by the user.
    MoveTo,
    /// Copy the target path into the directory typed by the user.
    CopyTo,
}

/// State of the compact entry dialog used for new file/folder, rename, and
/// remote move/copy destination prompts.
#[derive(Debug, Clone)]
pub(crate) struct EntryDialog {
    /// Which operation the dialog performs.
    pub(crate) kind: EntryDialogKind,
    /// Directory to create in, or path being renamed/moved/copied.
    pub(crate) target: EntryTarget,
    /// Name or destination directory typed by the user.
    pub(crate) input: String,
    /// Validation or operation error shown under the input.
    pub(crate) error: Option<String>,
    /// Focus the text field on the next frame.
    pub(crate) focus: bool,
}

/// Source of an in-app explorer clipboard entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClipboardSource {
    /// A local file or folder path.
    Local(PathBuf),
    /// A remote path under a saved SSH connection.
    Remote {
        connection_id: u64,
        path: String,
        is_dir: bool,
    },
}

/// In-app copy/cut clipboard for the file explorers.
#[derive(Debug, Clone)]
pub(crate) struct ExplorerClipboard {
    /// Entry being copied or cut.
    pub(crate) source: ClipboardSource,
    /// Whether a paste should move (cut) instead of copy.
    pub(crate) cut: bool,
}

/// Selected remote entry used for highlighting and keyboard shortcuts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteSelection {
    /// Saved connection that owns the entry.
    pub(crate) connection_id: u64,
    /// Remote path of the selected entry.
    pub(crate) path: String,
    /// Whether the selected entry is a directory.
    pub(crate) is_dir: bool,
}

/// Details shown before deleting one local or remote entry.
#[derive(Debug, Clone)]
pub(crate) struct DeleteEntryConfirm {
    /// Entry to delete.
    pub(crate) target: EntryTarget,
    /// Whether the entry is a directory (deleted recursively).
    pub(crate) is_dir: bool,
    /// Number of open tabs that will be closed by the deletion.
    pub(crate) open_tabs: usize,
    /// Number of those tabs with unsaved edits.
    pub(crate) dirty_tabs: usize,
}

/// Modal confirmation requested by explorer actions.
#[derive(Debug, Clone)]
pub(crate) enum ConfirmDialog {
    /// Permanently delete a local or remote file/folder.
    DeleteEntry(DeleteEntryConfirm),
    /// Remove a saved SSH connection.
    DeleteConnection { id: u64, name: String },
}

/// A backup file written for a dirty tab.
#[derive(Debug, Clone)]
struct BackedUp {
    /// File name inside the backup directory.
    name: String,
    /// Editor revision whose contents were written.
    revision: u64,
}

/// Delay after the last keystroke before an automatic backup snapshot runs.
const AUTOSAVE_IDLE: Duration = Duration::from_millis(700);
/// Maximum interval between snapshots while the user keeps typing.
const AUTOSAVE_PERIODIC: Duration = Duration::from_secs(4);

/// A file-backed tab that was closed, kept so Ctrl+Shift+T can reopen it.
#[derive(Debug, Clone)]
pub(crate) struct ClosedTab {
    pub(crate) path: Option<PathBuf>,
    pub(crate) remote: Option<RemoteLocation>,
    pub(crate) caret: usize,
    pub(crate) scroll_line: usize,
    pub(crate) scroll_frac: f32,
    pub(crate) scroll_x: f32,
}

/// Prompt shown when a local file changes on disk while it is open.
#[derive(Debug, Clone)]
pub(crate) struct ExternalChangeDialog {
    pub(crate) tab_id: u64,
    pub(crate) display_name: String,
    pub(crate) path: PathBuf,
    pub(crate) dirty: bool,
    pub(crate) deleted: bool,
}

/// Prompt shown when saving would overwrite an external modification.
#[derive(Debug, Clone)]
pub(crate) struct SaveConflictDialog {
    pub(crate) tab_id: u64,
    pub(crate) display_name: String,
    pub(crate) path: PathBuf,
    pub(crate) readonly: bool,
}

/// State of the side-by-side split editor.
#[derive(Debug, Clone)]
pub(crate) struct SplitView {
    pub(crate) left: u64,
    pub(crate) right: u64,
    pub(crate) focus_right: bool,
}

/// One line row in the disk-comparison view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffKind {
    Same,
    Removed,
    Added,
}

#[derive(Debug, Clone)]
pub(crate) struct DiffRow {
    pub(crate) old_line: Option<usize>,
    pub(crate) new_line: Option<usize>,
    pub(crate) old_text: String,
    pub(crate) new_text: String,
    pub(crate) kind: DiffKind,
}

#[derive(Debug)]
pub(crate) struct DiffView {
    pub(crate) title: String,
    pub(crate) rows: Vec<DiffRow>,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) message: Option<String>,
}

/// The Ferrite desktop application.
pub struct FerriteApp {
    pub(crate) ctx: egui::Context,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: usize,
    pub(crate) next_tab_id: u64,
    pub(crate) untitled_counter: u32,
    pub(crate) registry: LanguageRegistry,
    pub(crate) host: PluginHost<FerriteApp>,
    pub(crate) plugin_packs: Vec<AssetPack>,
    pub(crate) config: AppConfig,
    pub(crate) config_path: PathBuf,
    /// Snapshot file listing the open tabs (`<config_dir>/session.json`).
    pub(crate) session_path: PathBuf,
    /// Directory holding backups of unsaved buffers (`<config_dir>/backup`).
    pub(crate) backup_dir: PathBuf,
    /// Backup files currently on disk, keyed by tab id.
    backed_up: HashMap<u64, BackedUp>,
    /// Time of the last successful session snapshot.
    last_backup: Instant,
    /// When the latest unsaved change was noticed, while a snapshot is pending.
    pending_backup_since: Option<Instant>,
    /// Tab revisions at the last backup check, used to detect edits.
    backup_signature: Vec<(u64, u64, bool)>,
    pub(crate) palette: Palette,
    pub(crate) search: SearchState,
    pub(crate) palette_state: PaletteState,
    pub(crate) goto: GotoState,
    pub(crate) show_about: bool,
    pub(crate) show_plugins: bool,
    pub(crate) show_shortcuts: bool,
    pub(crate) show_preferences: bool,
    pub(crate) prefs_tab: PrefTab,
    pub(crate) fullscreen: bool,
    pub(crate) workspace: Workspace,
    pub(crate) explorer_search: ExplorerSearchState,
    /// Whether the explorer uses a flat list instead of a tree.
    pub(crate) explorer_list_view: bool,
    /// Selected explorer path, persisted across redraws.
    pub(crate) explorer_selected: Option<PathBuf>,
    /// Whether the explorer search controls are expanded.
    pub(crate) explorer_search_visible: bool,
    /// Selected content result, distinguishing multiple matches in one file.
    pub(crate) explorer_selected_match: Option<(PathBuf, usize)>,
    pub(crate) find_files: FindFilesState,
    /// SSH remote connection dialog and background download state.
    pub(crate) remote: RemoteState,
    pub(crate) match_cache: MatchCache,
    pub(crate) drag_anchor: Option<usize>,
    /// Fixed corner of an in-progress column-selection drag.
    pub(crate) drag_column: Option<crate::column::ColumnPoint>,
    /// Distance from the pointer to the top of the vertical scrollbar thumb
    /// while the thumb is being dragged, tagged with the pane that owns it so
    /// split view panes never scroll each other.
    pub(crate) scrollbar_drag: Option<(egui::Id, f32)>,
    /// Distance from the pointer to the left edge of the horizontal scrollbar
    /// thumb while it is being dragged, tagged with its owning pane.
    pub(crate) hscrollbar_drag: Option<(egui::Id, f32)>,
    /// Whether dragging in the text area creates rectangular selections.
    pub(crate) column_mode: bool,
    pub(crate) pending_close: Option<PendingClose>,
    pub(crate) confirm_tab: Option<u64>,
    /// Compact entry dialog (new file/folder, rename, remote move/copy).
    pub(crate) entry_dialog: Option<EntryDialog>,
    /// Pending delete confirmation for an entry or SSH connection.
    pub(crate) confirm_dialog: Option<ConfirmDialog>,
    /// In-app explorer copy/cut clipboard.
    pub(crate) explorer_clipboard: Option<ExplorerClipboard>,
    /// Currently selected remote entry.
    pub(crate) remote_selected: Option<RemoteSelection>,
    /// Last painted explorer side panel rectangle, used for keyboard shortcuts.
    pub(crate) explorer_panel_rect: Option<egui::Rect>,
    /// In-app working console for running the active script.
    pub(crate) run_console: RunConsole,
    /// Side-by-side split editor: tab ids shown left/right and focused side.
    pub(crate) split_view: Option<SplitView>,
    /// Disk-comparison window state.
    pub(crate) diff_view: Option<DiffView>,
    /// Recent editor clipboard texts, newest first.
    pub(crate) clipboard_history: Vec<String>,
    /// Whether the clipboard history panel is open.
    pub(crate) show_clipboard_history: bool,
    /// Background update check/download state and dialog.
    pub(crate) update: crate::updater::UpdateState,
    /// File paths forwarded by later launches (single-instance IPC).
    pub(crate) instance_rx: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    /// Recently closed file-backed tabs, newest last (Ctrl+Shift+T).
    pub(crate) closed_tabs: Vec<ClosedTab>,
    /// Dialog asking whether to reload a file that changed on disk.
    pub(crate) external_dialog: Option<ExternalChangeDialog>,
    /// Dialog asking whether to overwrite an externally modified file on save.
    pub(crate) save_conflict: Option<SaveConflictDialog>,
    /// Throttles polling of local files for external modifications.
    last_disk_check: Instant,
    pub(crate) allow_exit: bool,
    pub(crate) status_message: String,
    pub(crate) focus_editor: bool,
    pub(crate) window_title: String,
    pub(crate) startup_notes: Vec<String>,
}

impl FerriteApp {
    /// Creates the application state, loading configuration, plugins and
    /// `initial_files`.
    ///
    /// Never fails: problems loading configuration, plugins or files are
    /// recorded in the status area instead of aborting startup.
    #[must_use]
    pub fn new(cc: &eframe::CreationContext<'_>, initial_files: &[PathBuf]) -> Self {
        let ctx = cc.egui_ctx.clone();
        fonts::configure(&ctx);

        let config_path = config_path();
        let (mut config, config_error) = AppConfig::load_or_default(&config_path);
        config.sanitize();
        let palette = Palette::for_mode(ThemeMode::from_dark(config.dark_theme));
        palette.apply(&ctx);

        let mut startup_notes = Vec::new();
        if let Some(err) = config_error {
            startup_notes.push(format!("配置加载失败（{}），已使用默认设置", err.code()));
        }

        let mut workspace = Workspace::new();
        if let Some(folder) = config.workspace_folder.clone() {
            if folder.is_dir() {
                workspace.set_folder(Some(folder));
            } else {
                config.workspace_folder = None;
            }
        }

        let mut registry = LanguageRegistry::with_builtins();
        let mut host = PluginHost::new();
        if let Err(err) = host.register_plugin(&TextToolsPlugin::new()) {
            startup_notes.push(format!("内置插件加载失败：{}（{}）", err, err.code()));
        }
        let mut plugin_packs = Vec::new();
        let plugins_dir = user_plugins_dir();
        if plugins_dir.is_dir() {
            let (packs, errors) = discover_asset_packs(&plugins_dir);
            for err in errors {
                startup_notes.push(format!("资源包扫描：{}（{}）", err, err.code()));
            }
            for pack in &packs {
                if !pack.manifest.enabled {
                    continue;
                }
                if let Some(report) = pack.load_languages(&mut registry) {
                    for err in &report.errors {
                        startup_notes.push(format!(
                            "语言包 {}：{}（{}）",
                            pack.manifest.id,
                            err,
                            err.code()
                        ));
                    }
                }
            }
            plugin_packs = packs;
        }

        let mut remote = RemoteState::default();
        remote.load_secrets(&config.ssh_connections);

        let search = SearchState {
            case_sensitive: config.search_case_sensitive,
            whole_word: config.search_whole_word,
            match_newline: config.search_match_newline,
            backward: config.search_backward,
            wrap_around: config.search_wrap_around,
            in_selection: config.search_in_selection,
            pinned: config.search_pinned,
            mode: match config.search_mode.as_str() {
                "extended" => SearchMode::Extended,
                "regex" => SearchMode::Regex,
                _ => SearchMode::Normal,
            },
            ..SearchState::default()
        };

        let mut app = Self {
            ctx,
            tabs: Vec::new(),
            active: 0,
            next_tab_id: 1,
            untitled_counter: 0,
            registry,
            host,
            plugin_packs,
            config,
            config_path,
            session_path: session_path(),
            backup_dir: backup_dir(),
            backed_up: HashMap::new(),
            last_backup: Instant::now(),
            pending_backup_since: None,
            backup_signature: Vec::new(),
            palette,
            search,
            palette_state: PaletteState::default(),
            goto: GotoState::default(),
            show_about: false,
            show_plugins: false,
            show_shortcuts: false,
            show_preferences: false,
            prefs_tab: PrefTab::General,
            fullscreen: false,
            workspace,
            explorer_search: ExplorerSearchState::default(),
            explorer_list_view: false,
            explorer_selected: None,
            explorer_search_visible: false,
            explorer_selected_match: None,
            find_files: FindFilesState::default(),
            match_cache: MatchCache::default(),
            remote,
            drag_anchor: None,
            drag_column: None,
            scrollbar_drag: None,
            hscrollbar_drag: None,
            column_mode: false,
            pending_close: None,
            confirm_tab: None,
            entry_dialog: None,
            confirm_dialog: None,
            explorer_clipboard: None,
            remote_selected: None,
            explorer_panel_rect: None,
            run_console: RunConsole::default(),
            split_view: None,
            diff_view: None,
            clipboard_history: Vec::new(),
            show_clipboard_history: false,
            update: crate::updater::UpdateState::default(),
            instance_rx: None,
            closed_tabs: Vec::new(),
            external_dialog: None,
            save_conflict: None,
            last_disk_check: Instant::now(),
            allow_exit: false,
            status_message: String::new(),
            focus_editor: true,
            window_title: String::new(),
            startup_notes,
        };

        if app.config.restore_session {
            // Restore the tabs left open in the previous session (tab order,
            // active tab, untitled buffers and unsaved edits from the backup
            // folder), like Notepad++'s session snapshot. This must also run
            // when the process was started with files (for example by
            // double-clicking a file in Explorer): otherwise opening another
            // document would silently discard every previously open/unsaved
            // tab. Initial files are opened on top of the restored tabs below.
            // Only when no snapshot exists yet does the older file-only
            // session list apply; never fall back to recent-files history.
            let path = app.session_path.clone();
            let restored = match SessionSnapshot::load(&path) {
                Ok(Some(snapshot)) if !snapshot.tabs.is_empty() => app.restore_snapshot(&snapshot),
                _ => false,
            };
            if !restored {
                app.restore_legacy_session();
            }
            if !app.tabs.is_empty() {
                app.refresh_window_title();
                // Prune tabs and backups that disappeared since the snapshot
                // was written.
                app.persist_session();
            }
        }
        for path in initial_files {
            app.open_file(path);
        }
        if app.tabs.is_empty() {
            app.new_tab();
        }
        let notes = std::mem::take(&mut app.startup_notes);
        if !notes.is_empty() {
            app.status_message = notes.join("；");
        } else if let Some(tab) = app.tabs.get(app.active) {
            app.status_message = format!("已就绪：{}", tab.display_name);
        }
        app.refresh_window_title();
        app
    }

    // ------------------------------------------------------------------
    // Tab management
    // ------------------------------------------------------------------

    /// Returns the active tab, if any.
    pub(crate) fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    /// Returns the index of the tab with `id`.
    pub(crate) fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    fn next_tab_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.wrapping_add(1).max(1);
        id
    }

    /// Creates a new empty tab and focuses it.
    pub(crate) fn new_tab(&mut self) {
        self.untitled_counter = self.untitled_counter.saturating_add(1);
        let id = self.next_tab_id();
        let mut editor = Editor::new();
        apply_language_profile(&self.registry, self.config.tab_width, &mut editor, "plain");
        let name = format!("Untitled {}", self.untitled_counter);
        self.tabs.push(Tab::new(id, editor, name, "plain"));
        self.active = self.tabs.len().saturating_sub(1);
        self.note_tab_switch();
        self.status_message = format!("新建：{}", self.tabs[self.active].display_name);
        self.focus_editor = true;
    }

    /// Opens `path` in a new tab, or activates the existing tab.
    pub(crate) fn open_file(&mut self, path: &Path) {
        if let Some(index) = self.tabs.iter().position(|tab| {
            tab.file_path()
                .is_some_and(|tab_path| file_ops::same_path(tab_path, path))
        }) {
            self.active = index;
            self.note_tab_switch();
            return;
        }
        match self.open_file_quiet(path) {
            Ok(()) => {
                self.active = self.tabs.len().saturating_sub(1);
                self.config.remember_recent(path);
                self.note_tab_switch();
                let binary_mode = self
                    .tabs
                    .get(self.active)
                    .and_then(|tab| tab.binary.as_ref())
                    .map(|binary| binary.mode.label());
                if let Some(mode_label) = binary_mode {
                    self.status_message =
                        format!("已打开 {} · {mode_label}（只读）", path.display());
                } else {
                    let language_name = self
                        .active_tab()
                        .and_then(|tab| self.registry.find(&tab.language_id))
                        .map(|language| language.name().to_owned())
                        .unwrap_or_else(|| "纯文本".to_owned());
                    self.status_message = format!("已打开 {} · {language_name}", path.display());
                }
                self.focus_editor = true;
            }
            Err(err) => {
                self.status_message =
                    format!("打开 {} 失败：{}（{}）", path.display(), err, err.code());
            }
        }
    }

    /// Opens a file and selects a previously discovered search result.
    pub(crate) fn open_file_at(&mut self, path: &Path, range: Option<Range<usize>>) {
        self.open_file(path);
        if let Some(range) = range {
            // Opening may have failed (deleted/unreadable file); only apply
            // the result range when the active tab really is that file.
            let Some(tab) = self.tabs.get_mut(self.active).filter(|tab| {
                tab.binary.is_none()
                    && tab
                        .file_path()
                        .is_some_and(|tab_path| file_ops::same_path(tab_path, path))
            }) else {
                return;
            };
            match tab.editor.select_range(range) {
                Ok(()) => {
                    tab.reveal_caret = true;
                    let (line, column) = tab.editor.caret_line_col();
                    self.status_message =
                        format!("已定位：第 {} 行，第 {} 列", line + 1, column + 1);
                }
                Err(err) => {
                    self.status_message =
                        format!("已打开文件，但定位失败：{}（{}）", err, err.code())
                }
            }
        }
    }

    /// Loads `path` into a new tab without changing status messages or saving
    /// configuration; used when restoring a session at startup.
    fn open_file_quiet(&mut self, path: &Path) -> ferrite_core::Result<()> {
        if self.tabs.iter().any(|tab| {
            tab.file_path()
                .is_some_and(|tab_path| file_ops::same_path(tab_path, path))
        }) {
            return Ok(());
        }
        // Unsupported/binary content (NUL bytes, control bytes, compressed or
        // executable formats) opens in the read-only hex view instead of being
        // decoded into mojibake. Text files keep the normal editor path.
        if crate::binary_view::looks_binary_file(path) {
            return self.open_binary_quiet(path, crate::binary_view::BinaryMode::Hex);
        }
        let mut editor = Editor::open_with_threshold(path, self.config.large_file_threshold_bytes)?;
        let language_id = self.detect_language(path);
        apply_language_profile(
            &self.registry,
            self.config.tab_width,
            &mut editor,
            &language_id,
        );
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let id = self.next_tab_id();
        let mut tab = Tab::new(id, editor, name, language_id);
        tab.disk_stamp = FileStamp::read(path);
        self.tabs.push(tab);
        Ok(())
    }

    /// Opens `path` in read-only hexadecimal/binary view without touching the
    /// status message or configuration.
    fn open_binary_quiet(
        &mut self,
        path: &Path,
        mode: crate::binary_view::BinaryMode,
    ) -> ferrite_core::Result<()> {
        if self.tabs.iter().any(|tab| {
            tab.file_path()
                .is_some_and(|tab_path| file_ops::same_path(tab_path, path))
        }) {
            return Ok(());
        }
        let view = crate::binary_view::BinaryView::open(path, mode)
            .map_err(ferrite_core::FerriteError::Io)?;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let id = self.next_tab_id();
        let mut tab = Tab::new(id, Editor::new(), name, "binary");
        tab.set_binary_view(view);
        tab.disk_stamp = FileStamp::read(path);
        self.tabs.push(tab);
        Ok(())
    }

    /// Restores the Notepad++-style session snapshot: every tab in its
    /// original order, untitled buffers, active tab and unsaved edits read
    /// back from the backup directory. Returns whether any tab was restored.
    fn restore_snapshot(&mut self, snapshot: &SessionSnapshot) -> bool {
        let backup_dir = self.backup_dir.clone();
        let mut any = false;
        for entry in snapshot.tabs.iter().take(MAX_SESSION_FILES) {
            // Older builds could save a restored untitled buffer into its own
            // backup file and record that `.bak` path in the session. Detect
            // such entries so they are repaired back into untitled buffers
            // instead of being reopened as files named `*.bak`.
            let legacy_backup_path = entry
                .path
                .as_deref()
                .filter(|path| path.starts_with(&backup_dir))
                .map(Path::to_path_buf);
            let entry_path: Option<&Path> = if legacy_backup_path.is_some() {
                None
            } else {
                entry.path.as_deref()
            };
            let backup_path = entry
                .backup
                .as_deref()
                .and_then(safe_backup_name)
                .map(|name| backup_dir.join(name))
                .or_else(|| {
                    legacy_backup_path
                        .as_ref()
                        .filter(|path| path.is_file())
                        .cloned()
                });
            let restored_from_backup = (entry.dirty || legacy_backup_path.is_some())
                && backup_path.as_ref().is_some_and(|path| path.is_file());

            // File-backed tab whose file still exists on disk and has no
            // unsaved backup to restore.
            if !restored_from_backup {
                if let Some(path) = entry_path.filter(|path| path.is_file()) {
                    let before = self.tabs.len();
                    let stored_binary = entry
                        .view_mode
                        .as_deref()
                        .and_then(crate::binary_view::BinaryMode::from_key);
                    let opened = match stored_binary {
                        Some(mode) => self.open_binary_quiet(path, mode),
                        None => self.open_file_quiet(path),
                    };
                    if opened.is_ok() {
                        let index = if self.tabs.len() > before {
                            Some(self.tabs.len() - 1)
                        } else {
                            self.tabs.iter().position(|tab| {
                                tab.file_path()
                                    .is_some_and(|tab_path| file_ops::same_path(tab_path, path))
                            })
                        };
                        if let Some(index) = index {
                            any = true;
                            let tab = &mut self.tabs[index];
                            if let Some(target) = entry.remote.as_ref() {
                                tab.remote = Some(target.clone());
                                tab.display_name = remote::display_name(target);
                                tab.disk_stamp = None;
                            }
                            if entry.dirty {
                                apply_saved_line_ending(
                                    &mut tab.editor,
                                    entry.line_ending.as_deref(),
                                );
                            }
                            restore_view_state(tab, entry);
                            if let Some(binary) = tab.binary.as_mut() {
                                binary.scroll_row = entry.scroll_line as u64;
                            }
                        }
                        continue;
                    }
                }
            }

            // Untitled tab, or a file deleted since the snapshot. Without a
            // backup there is nothing to show for a missing file.
            if !restored_from_backup && entry_path.is_some() {
                continue;
            }
            let language_id = entry
                .language
                .clone()
                .filter(|id| self.registry.find(id).is_some())
                .unwrap_or_else(|| match entry_path {
                    Some(path) => self.detect_language(path),
                    None => "plain".to_owned(),
                });
            let mut editor = if restored_from_backup {
                let backup = backup_path.as_ref().expect("checked above");
                // Restore the original binding for a remote cache or a file
                // deleted since the snapshot, so saving still writes back to
                // the right remote/local path. Untitled buffers must have no
                // path: otherwise Save target becomes the backup `.bak` file.
                if let Some(path) = entry_path {
                    if entry.remote.is_some() {
                        if let Some(parent) = path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                    }
                }
                let Some(editor) = open_restored_backup(backup, entry_path) else {
                    continue;
                };
                editor
            } else {
                Editor::new()
            };
            if entry.dirty || legacy_backup_path.is_some() {
                editor.set_dirty(true);
            }
            apply_saved_line_ending(&mut editor, entry.line_ending.as_deref());
            apply_language_profile(
                &self.registry,
                self.config.tab_width,
                &mut editor,
                &language_id,
            );
            let mut name = if !entry.title.is_empty() {
                entry.title.clone()
            } else if let Some(path) = entry_path {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string())
            } else {
                continue;
            };
            if legacy_backup_path.is_some() && name.ends_with(".bak") {
                if let Some(recovered) = untitled_title_from_backup_name(&name) {
                    name = recovered;
                }
            }
            if entry_path.is_none() {
                if let Some(number) = untitled_number(&name) {
                    self.untitled_counter = self.untitled_counter.max(number);
                }
            }
            let id = self.next_tab_id();
            let mut tab = Tab::new(id, editor, name, language_id);
            restore_view_state(&mut tab, entry);
            if let Some(target) = entry.remote.clone() {
                tab.remote = Some(target.clone());
                tab.display_name = remote::display_name(&target);
                tab.disk_stamp = None;
            } else if let Some(path) = entry_path {
                tab.disk_stamp = FileStamp::read(path);
                tab.disk_missing = tab.disk_stamp.is_none();
            }
            self.tabs.push(tab);
            any = true;
        }
        if any {
            self.active = snapshot.active.min(self.tabs.len().saturating_sub(1));
        }
        any
    }

    /// Restores the older file-only session list from `config.json` (used
    /// before `session.json` existed, or when the snapshot is unreadable).
    fn restore_legacy_session(&mut self) {
        let session = self.config.session_files.clone();
        let index = self
            .config
            .session_active
            .min(session.len().saturating_sub(1));
        let active_path = session.get(index).cloned();
        for path in &session {
            if path.is_file() {
                let _ = self.open_file_quiet(path);
            }
        }
        if !self.tabs.is_empty() {
            self.active = active_path
                .as_deref()
                .and_then(|path| {
                    self.tabs.iter().position(|tab| {
                        tab.editor
                            .document()
                            .path()
                            .is_some_and(|tab_path| file_ops::same_path(tab_path, path))
                    })
                })
                .unwrap_or(0);
        }
    }

    /// Writes backups for dirty tabs and records the full session snapshot
    /// (`session.json`), keeping the legacy `config.json` session fields in
    /// sync for older builds.
    /// Writes backups and the session snapshot. Returns `false` when either
    /// step failed so exit paths can refuse to close and avoid losing edits.
    pub(crate) fn persist_session(&mut self) -> bool {
        let mut ok = self.sync_backups();

        let mut paths = Vec::new();
        let mut active_path: Option<PathBuf> = None;
        for (index, tab) in self.tabs.iter().enumerate() {
            if let Some(path) = tab.file_path() {
                paths.push(path.to_path_buf());
                if index == self.active {
                    active_path = Some(path.to_path_buf());
                }
            }
        }
        let active = active_path
            .and_then(|path| paths.iter().position(|candidate| candidate == &path))
            .unwrap_or(0);
        self.config.set_session(&paths, active);
        self.save_config();

        let snapshot = SessionSnapshot {
            tabs: self
                .tabs
                .iter()
                .map(|tab| {
                    let dirty = tab.editor.is_dirty();
                    SessionTab {
                        path: tab.file_path().map(Path::to_path_buf),
                        title: tab.display_name.clone(),
                        backup: dirty.then(|| backup_file_name(tab)),
                        dirty,
                        caret: tab.editor.caret(),
                        scroll_line: match tab.binary.as_ref() {
                            Some(binary) => {
                                usize::try_from(binary.scroll_row).unwrap_or(usize::MAX)
                            }
                            None => tab.scroll_line,
                        },
                        language: Some(tab.language_id.clone()),
                        line_ending: Some(tab.editor.document().line_ending().as_str().to_owned()),
                        remote: tab.remote.clone(),
                        view_mode: tab
                            .binary
                            .as_ref()
                            .map(|binary| binary.mode.key().to_owned()),
                    }
                })
                .collect(),
            active: self.active,
        };
        if let Err(err) = snapshot.save(&self.session_path) {
            ok = false;
            self.status_message = format!("无法保存会话：{}（{}）", err, err.code());
        }
        self.last_backup = Instant::now();
        self.pending_backup_since = None;
        self.backup_signature = self.tab_signature();
        ok
    }

    /// Returns the current tab revisions and dirty flags.
    fn tab_signature(&self) -> Vec<(u64, u64, bool)> {
        self.tabs
            .iter()
            .map(|tab| (tab.id, tab.editor.revision(), tab.editor.is_dirty()))
            .collect()
    }

    /// Mirrors dirty buffers into the backup directory and removes backups
    /// whose tab was saved, closed, discarded or renamed.
    fn sync_backups(&mut self) -> bool {
        let dir = self.backup_dir.clone();
        let mut tasks: Vec<(u64, String, u64)> = Vec::new();
        let mut ok = true;
        let mut used: Vec<String> = Vec::new();
        for tab in &self.tabs {
            if !tab.editor.is_dirty() {
                continue;
            }
            let name = backup_file_name(tab);
            let revision = tab.editor.revision();
            let up_to_date = self
                .backed_up
                .get(&tab.id)
                .is_some_and(|entry| entry.name == name && entry.revision == revision);
            if !up_to_date {
                tasks.push((tab.id, name.clone(), revision));
            }
            used.push(name);
        }
        for (id, name, revision) in tasks {
            let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
                continue;
            };
            // Stream the document in bounded chunks: materialising a huge
            // dirty buffer into one String for every autosave would defeat
            // large-file mode.
            let result = write_backup_document(&dir, &name, tab.editor.document());
            match result {
                Ok(()) => {
                    self.backed_up.insert(id, BackedUp { name, revision });
                }
                Err(err) => {
                    ok = false;
                    self.status_message = format!("无法备份未保存内容：{err}");
                }
            }
        }
        let stale: Vec<(u64, BackedUp)> = self
            .backed_up
            .iter()
            .filter(|(_, entry)| !used.contains(&entry.name))
            .map(|(id, entry)| (*id, entry.clone()))
            .collect();
        for (id, entry) in stale {
            let _ = std::fs::remove_file(dir.join(&entry.name));
            self.backed_up.remove(&id);
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let leftover =
                    name.ends_with(".tmp") || (name.ends_with(".bak") && !used.contains(&name));
                if leftover {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        ok
    }

    /// Backs up unsaved edits shortly after typing stops (and periodically
    /// while typing continues), matching Notepad++'s periodic backup.
    fn autosave_tick(&mut self, ctx: &egui::Context) {
        if !self.config.restore_session {
            return;
        }
        let signature = self.tab_signature();
        if signature != self.backup_signature {
            self.backup_signature = signature;
            if self.pending_backup_since.is_none() {
                self.pending_backup_since = Some(Instant::now());
            }
        }
        let Some(since) = self.pending_backup_since else {
            return;
        };
        let now = Instant::now();
        let idle = now.duration_since(since) >= AUTOSAVE_IDLE;
        let periodic = now.duration_since(self.last_backup) >= AUTOSAVE_PERIODIC;
        if idle || periodic {
            self.persist_session();
        } else {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    /// Shows a native open dialog and opens the chosen files.
    pub(crate) fn open_dialog(&mut self) {
        let dialog = rfd::FileDialog::new()
            .set_title("打开文件")
            .add_filter(
                "文本与代码文件",
                &[
                    "txt", "md", "rs", "json", "jsonc", "json5", "jsonl", "ndjson", "geojson",
                    "toml", "py", "c", "h", "cpp", "hpp", "cs", "js", "ts", "jsx", "tsx", "html",
                    "xml", "css", "go", "java", "kt", "swift", "rb", "php", "lua", "sh", "ps1",
                    "bat", "sql", "yaml", "yml", "ini", "cfg", "conf", "log", "diff", "patch",
                ],
            )
            .add_filter(
                "JSON 相关格式",
                &[
                    "json",
                    "jsonc",
                    "json5",
                    "jsonl",
                    "ndjson",
                    "geojson",
                    "webmanifest",
                    "har",
                    "ipynb",
                ],
            )
            .add_filter("所有文件", &["*"]);
        if let Some(paths) = dialog.pick_files() {
            for path in paths {
                self.open_file(&path);
            }
        }
    }

    pub(crate) fn detect_language(&self, path: &Path) -> String {
        self.registry
            .detect(path)
            .map(|language| language.id().to_owned())
            .unwrap_or_else(|| "plain".to_owned())
    }

    /// Re-detects the language of the active tab from its file extension.
    pub(crate) fn auto_detect_language(&mut self) {
        let detected = self
            .active_tab()
            .filter(|tab| tab.binary.is_none())
            .and_then(|tab| tab.file_path().map(Path::to_path_buf))
            .map(|path| self.detect_language(&path));
        if let Some(language_id) = detected {
            self.set_active_language(&language_id);
        } else {
            self.set_active_language("plain");
        }
    }

    /// Switches the language used to highlight the active tab and applies the
    /// language's indentation profile to the editor.
    pub(crate) fn set_active_language(&mut self, language_id: &str) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if tab.binary.is_some() || tab.language_id == language_id {
            return;
        }
        tab.language_id = language_id.to_owned();
        apply_language_profile(
            &self.registry,
            self.config.tab_width,
            &mut tab.editor,
            language_id,
        );
        tab.reset_highlight();
        let language_name = self
            .registry
            .find(language_id)
            .map(|language| language.name().to_owned())
            .unwrap_or_else(|| language_id.to_owned());
        self.status_message = format!(
            "语言：{language_name}（缩进 {}）",
            indent_label(&tab.editor)
        );
    }

    /// Removes the tab at `index` and fixes the active index.
    pub(crate) fn remove_tab_at(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        // Remember file-backed tabs so Ctrl+Shift+T can reopen them. Untitled
        // buffers have no stable source and are intentionally not recorded.
        let closed = {
            let tab = &self.tabs[index];
            if let Some(remote) = tab.remote.clone() {
                Some(ClosedTab {
                    path: None,
                    remote: Some(remote),
                    caret: tab.editor.caret(),
                    scroll_line: tab.scroll_line,
                    scroll_frac: tab.scroll_frac,
                    scroll_x: tab.scroll_x,
                })
            } else {
                tab.file_path().map(|path| ClosedTab {
                    path: Some(path.to_path_buf()),
                    remote: None,
                    caret: tab.editor.caret(),
                    scroll_line: tab.scroll_line,
                    scroll_frac: tab.scroll_frac,
                    scroll_x: tab.scroll_x,
                })
            }
        };
        if let Some(closed) = closed {
            self.closed_tabs.push(closed);
            const MAX_CLOSED_TABS: usize = 20;
            if self.closed_tabs.len() > MAX_CLOSED_TABS {
                let overflow = self.closed_tabs.len() - MAX_CLOSED_TABS;
                self.closed_tabs.drain(..overflow);
            }
        }
        // A closed remote tab drops its cache buffer; reopen fetches fresh.
        // Keep the cache if another tab (for example a duplicate restored
        // session entry) still points at the same remote path.
        if let Some(target) = self.tabs[index].remote.as_ref() {
            let still_open = self
                .tabs
                .iter()
                .enumerate()
                .any(|(other, tab)| other != index && tab.remote.as_ref() == Some(target));
            if !still_open {
                let cache = remote::cache_path(target);
                let _ = std::fs::remove_file(&cache);
                if let Some(dir) = cache.parent() {
                    let _ = std::fs::remove_dir(dir);
                }
            }
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = 0;
        } else if self.active > index {
            self.active = self.active.saturating_sub(1);
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        self.match_cache.key = None;
        self.refresh_window_title();
        self.persist_session();
    }

    pub(crate) fn note_tab_switch(&mut self) {
        self.match_cache.key = None;
        self.focus_editor = true;
        self.refresh_window_title();
        self.persist_session();
        if let Some(tab) = self.active_tab() {
            self.status_message = format!("当前标签页：{}", tab.title());
        }
    }

    /// Activates the next tab, wrapping around at the end.
    pub(crate) fn activate_next_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active = (self.active + 1) % self.tabs.len();
            self.note_tab_switch();
        }
    }

    /// Activates the previous tab, wrapping around at the start.
    pub(crate) fn activate_previous_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active = (self.active + self.tabs.len() - 1) % self.tabs.len();
            self.note_tab_switch();
        }
    }

    /// Closes every tab strictly before `index`, right-to-left.
    pub(crate) fn close_tabs_left_of(&mut self, index: usize) {
        let end = index.min(self.tabs.len());
        let ids: Vec<u64> = self.tabs[..end].iter().rev().map(|tab| tab.id).collect();
        if !ids.is_empty() {
            self.request_close_tabs(ids, false);
        }
    }

    /// Closes every tab strictly after `index`, right-to-left.
    pub(crate) fn close_tabs_right_of(&mut self, index: usize) {
        let start = index.saturating_add(1).min(self.tabs.len());
        let ids: Vec<u64> = self.tabs[start..].iter().rev().map(|tab| tab.id).collect();
        if !ids.is_empty() {
            self.request_close_tabs(ids, false);
        }
    }

    /// Closes every tab except the active one, asking before dropping dirty
    /// documents.
    pub(crate) fn close_other_tabs(&mut self) {
        let Some(keep) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        let ids: Vec<u64> = self
            .tabs
            .iter()
            .filter(|tab| tab.id != keep)
            .map(|tab| tab.id)
            .collect();
        if !ids.is_empty() {
            self.request_close_tabs(ids, false);
        }
    }

    /// Closes every open tab without exiting the application.
    pub(crate) fn close_all_tabs(&mut self) {
        let ids: Vec<u64> = self.tabs.iter().map(|tab| tab.id).collect();
        if !ids.is_empty() {
            self.request_close_tabs(ids, false);
        }
    }

    /// Saves every dirty tab that already has a path; untitled tabs open the
    /// save-as dialog one after another.
    pub(crate) fn save_all(&mut self) {
        let ids: Vec<u64> = self.tabs.iter().map(|tab| tab.id).collect();
        let mut saved = 0usize;
        for id in ids {
            let dirty = self
                .tab_index(id)
                .and_then(|index| self.tabs.get(index))
                .is_some_and(|tab| tab.is_dirty());
            if dirty && self.save_tab(id, false) {
                saved = saved.saturating_add(1);
            }
        }
        self.status_message = if saved == 0 {
            "没有需要保存的标签页".to_owned()
        } else {
            format!("已保存 {saved} 个标签页")
        };
    }

    /// Reloads the active tab from disk when it has no unsaved changes.
    pub(crate) fn reload_active(&mut self) {
        let Some(index) = self.tabs.get(self.active).map(|_| self.active) else {
            return;
        };
        if let Some(tab) = self.tabs.get_mut(self.active) {
            if let Some(binary) = tab.binary.as_ref() {
                if binary.is_dirty() {
                    self.status_message =
                        "有未保存的修改，请先保存（Ctrl+S）或放弃修改后再重新加载".to_owned();
                    return;
                }
                let path = binary.path.clone();
                let mode = binary.mode;
                let scroll_row = binary.scroll_row;
                match crate::binary_view::BinaryView::open(&path, mode) {
                    Ok(mut view) => {
                        view.scroll_row = scroll_row;
                        let tab = &mut self.tabs[self.active];
                        tab.set_binary_view(view);
                        tab.disk_stamp = FileStamp::read(&path);
                        tab.disk_missing = false;
                        self.status_message = format!("已重新加载 {}", path.display());
                    }
                    Err(err) => {
                        self.status_message = format!("重新加载失败：{err}");
                    }
                }
                return;
            }
        }
        if self.tabs[index].editor.is_dirty() {
            self.status_message = "文件有未保存的更改，已取消重新加载".to_owned();
            return;
        }
        let Some(path) = self.tabs[index].file_path().map(Path::to_path_buf) else {
            self.status_message = "当前标签页尚未保存到磁盘".to_owned();
            return;
        };
        let remote_target = self.tabs[index].remote.clone();
        if let Some(target) = remote_target.as_ref() {
            let password = self.remote.secret_for(target).map(str::to_owned);
            self.status_message = format!("正在从远程重新加载 {}…", target.label());
            if let Err(err) = remote::fetch_remote(target, &path, password.as_deref()) {
                self.status_message = format!(
                    "重新加载 {} 失败：{}（{}）",
                    target.label(),
                    err,
                    err.code()
                );
                self.show_error_dialog(
                    "SSH 重新加载失败",
                    &format!(
                        "无法从 {} 重新加载：\n{}\n错误码：{}",
                        target.label(),
                        err,
                        err.code()
                    ),
                );
                return;
            }
        }
        match Editor::open_with_threshold(&path, self.config.large_file_threshold_bytes) {
            Ok(mut editor) => {
                let id = self.tabs[index].id;
                let name = remote_target
                    .as_ref()
                    .map(remote::display_name)
                    .unwrap_or_else(|| {
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    });
                let language_id = self.detect_language(&path);
                apply_language_profile(
                    &self.registry,
                    self.config.tab_width,
                    &mut editor,
                    &language_id,
                );
                let mut tab = Tab::new(id, editor, name, language_id);
                tab.remote = remote_target.clone();
                if remote_target.is_none() {
                    tab.disk_stamp = FileStamp::read(&path);
                }
                self.tabs[index] = tab;
                self.match_cache.key = None;
                self.focus_editor = true;
                self.status_message = match remote_target.as_ref() {
                    Some(target) => format!("已从远程重新加载 {}", target.label()),
                    None => format!("已从磁盘重新加载 {}", path.display()),
                };
                self.persist_session();
                self.refresh_window_title();
            }
            Err(err) => {
                self.status_message = format!(
                    "重新加载 {} 失败：{}（{}）",
                    path.display(),
                    err,
                    err.code()
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // Recently closed tabs and external change detection
    // ------------------------------------------------------------------

    /// Reopens the most recently closed file-backed tab (Ctrl+Shift+T).
    pub(crate) fn reopen_closed_tab(&mut self) {
        let Some(closed) = self.closed_tabs.pop() else {
            self.status_message = "没有最近关闭的标签页".to_owned();
            return;
        };
        if let Some(remote) = closed.remote {
            // The cache file was removed on close, so fetch the remote copy
            // again; the existing connection credentials are reused.
            self.open_ssh_remote_file(remote);
            return;
        }
        let Some(path) = closed.path else {
            return;
        };
        if !path.is_file() {
            self.status_message = format!("无法重新打开：{} 已不存在", path.display());
            return;
        }
        self.open_file(&path);
        if let Some(tab) = self.tabs.iter_mut().find(|tab| {
            tab.file_path()
                .is_some_and(|tab_path| file_ops::same_path(tab_path, path.as_path()))
        }) {
            if let Some(binary) = tab.binary.as_mut() {
                binary.scroll_row = closed.scroll_line as u64;
                self.status_message = format!("已重新打开 {}", path.display());
                return;
            }
            let len = tab.editor.document().len();
            let mut caret = closed.caret.min(len);
            while caret > 0 && !tab.editor.document().is_char_boundary(caret) {
                caret -= 1;
            }
            let _ = tab.editor.set_caret(caret);
            tab.column = None;
            tab.scroll_line = closed.scroll_line;
            tab.scroll_frac = closed.scroll_frac;
            tab.scroll_x = closed.scroll_x;
            tab.reveal_caret = false;
            self.status_message = format!("已重新打开 {}", path.display());
        }
    }

    /// Polls local files once per second and prompts when another program has
    /// modified a file that is open in a tab.
    pub(crate) fn check_external_changes(&mut self) {
        if self.last_disk_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_disk_check = Instant::now();
        // Do not stack dialogs on top of a close confirmation or an already
        // visible external-change prompt; the next tick will retry.
        if self.external_dialog.is_some()
            || self.save_conflict.is_some()
            || self.confirm_dialog.is_some()
            || self.pending_close.is_some()
            || self.confirm_tab.is_some()
        {
            return;
        }
        let mut candidate = None;
        for tab in &mut self.tabs {
            if tab.remote.is_some() {
                continue;
            }
            if tab
                .binary
                .as_ref()
                .is_some_and(crate::binary_view::BinaryView::is_dirty)
            {
                continue;
            }
            let Some(path) = tab.file_path().map(Path::to_path_buf) else {
                continue;
            };
            let stamp = FileStamp::read(&path);
            let Some(stamp) = stamp else {
                if tab.disk_stamp.is_some() && !tab.disk_missing {
                    tab.disk_missing = true;
                    candidate = Some(ExternalChangeDialog {
                        tab_id: tab.id,
                        display_name: tab.display_name.clone(),
                        path,
                        dirty: tab.editor.is_dirty(),
                        deleted: true,
                    });
                    break;
                }
                continue;
            };
            if tab.disk_missing {
                // The file was deleted earlier and has now been recreated.
                tab.disk_missing = false;
                tab.disk_stamp = Some(stamp);
                candidate = Some(ExternalChangeDialog {
                    tab_id: tab.id,
                    display_name: tab.display_name.clone(),
                    path,
                    dirty: tab.editor.is_dirty(),
                    deleted: false,
                });
                break;
            }
            match tab.disk_stamp.as_ref() {
                None => tab.disk_stamp = Some(stamp),
                Some(old) if old != &stamp => {
                    // Record the new baseline so returning to the app does not
                    // repeatedly prompt for the same change.
                    tab.disk_stamp = Some(stamp);
                    candidate = Some(ExternalChangeDialog {
                        tab_id: tab.id,
                        display_name: tab.display_name.clone(),
                        path,
                        dirty: tab.editor.is_dirty(),
                        deleted: false,
                    });
                    break;
                }
                _ => {}
            }
        }
        if let Some(dialog) = candidate {
            self.status_message = format!("{} 已在外部修改", dialog.display_name);
            self.external_dialog = Some(dialog);
        }
    }

    /// Reloads a local tab from disk, discarding any unsaved edits. Used by
    /// the external-change prompt after the user confirms the reload.
    pub(crate) fn reload_tab_discarding_changes(&mut self, tab_id: u64) {
        let Some(index) = self.tab_index(tab_id) else {
            return;
        };
        if self.tabs[index].remote.is_some() {
            return;
        }
        let Some(path) = self.tabs[index]
            .editor
            .document()
            .path()
            .map(Path::to_path_buf)
        else {
            return;
        };
        match Editor::open_with_threshold(&path, self.config.large_file_threshold_bytes) {
            Ok(mut editor) => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let language_id = self.detect_language(&path);
                apply_language_profile(
                    &self.registry,
                    self.config.tab_width,
                    &mut editor,
                    &language_id,
                );
                let mut tab = Tab::new(tab_id, editor, name, language_id);
                tab.disk_stamp = FileStamp::read(&path);
                self.tabs[index] = tab;
                self.match_cache.key = None;
                if self.active == index {
                    self.focus_editor = true;
                }
                self.status_message = format!("已重新加载 {}", path.display());
                self.persist_session();
                self.refresh_window_title();
            }
            Err(err) => {
                self.status_message = format!(
                    "重新加载 {} 失败：{}（{}）",
                    path.display(),
                    err,
                    err.code()
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // SSH remote files
    // ------------------------------------------------------------------

    /// Polls the background SSH download/listing task and applies its outcome.
    pub(crate) fn poll_remote_tasks(&mut self) {
        if let Some(outcome) = self.remote.poll() {
            match outcome {
                remote::RemoteTaskOutcome::Fetch(outcome) => self.finish_remote_open(outcome),
                remote::RemoteTaskOutcome::List(outcome) => self.finish_remote_list(outcome),
                remote::RemoteTaskOutcome::Create(outcome) => self.finish_remote_create(outcome),
                remote::RemoteTaskOutcome::Op(outcome) => self.finish_remote_op(outcome),
            }
        }
        if !self.remote.is_busy() && self.remote.queued_jobs() > 0 {
            self.remote.resume_pending();
        }
    }

    /// Applies a directory listing to the connection's tree, then lazily loads
    /// any expanded child directories that are still missing data.
    fn finish_remote_list(&mut self, outcome: RemoteListOutcome) {
        let RemoteListOutcome {
            connection_id,
            target,
            result,
            ..
        } = outcome;
        let Some(connection) = self
            .config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == connection_id)
            .cloned()
        else {
            return;
        };
        let mut children_to_load = Vec::new();
        let mut error_message = None;
        {
            let Some(tree) = self.remote.trees.get_mut(&connection_id) else {
                return;
            };
            let state = tree.listings.entry(target.path.clone()).or_default();
            state.loading = false;
            match result {
                Ok(entries) => {
                    state.entries = entries;
                    state.loaded = true;
                    state.error = None;
                    let entries = state.entries.clone();
                    for entry in &entries {
                        if !entry.is_dir {
                            continue;
                        }
                        let child = remote::join_remote_path(&target.path, &entry.name);
                        let needs = tree.expanded_dirs.contains(&child)
                            && !tree.listings.get(&child).is_some_and(|child_state| {
                                child_state.loaded || child_state.loading
                            });
                        if needs {
                            children_to_load.push(child);
                        }
                    }
                }
                Err(err) => {
                    state.entries.clear();
                    state.loaded = false;
                    let message = format!("{}（{}）", err, err.code());
                    state.error = Some(message.clone());
                    error_message =
                        Some(format!("读取远程目录 {} 失败：{message}", target.label()));
                }
            }
        }
        if let Some(message) = error_message {
            self.status_message = message;
        }
        for child in children_to_load {
            self.request_ssh_dir(connection_id, &connection, child);
        }
    }

    /// Applies a remote file creation result, reloads its folder and opens the
    /// new empty file in the editor.
    fn finish_remote_create(&mut self, outcome: RemoteCreateOutcome) {
        let RemoteCreateOutcome {
            connection_id,
            target,
            dir,
            result,
            ..
        } = outcome;
        if let Err(err) = result {
            let detail = format!("{err}（{}）", err.code());
            let name = target
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned();
            self.status_message = format!("新建远程文件失败：{detail}");
            self.remote.explorer_error = None;
            self.entry_dialog = Some(EntryDialog {
                kind: EntryDialogKind::NewFile,
                target: EntryTarget::Remote {
                    connection_id,
                    path: dir,
                },
                input: name.clone(),
                error: Some(format!("无法创建文件：{detail}")),
                focus: true,
            });
            self.focus_editor = false;
            return;
        }
        let Some(connection) = self
            .config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == connection_id)
            .cloned()
        else {
            return;
        };
        if let Some(tree) = self.remote.trees.get_mut(&connection_id) {
            if dir == connection.start_path() {
                tree.expanded = true;
            }
            tree.expanded_dirs.insert(dir.clone());
            tree.listings.remove(&dir);
        }
        self.remote.explorer_error = None;
        let name = target.path.rsplit('/').next().unwrap_or_default();
        self.status_message = format!("已新建远程文件：{name}");
        self.open_ssh_remote_file(target);
        self.request_ssh_dir(connection_id, &connection, dir);
    }

    /// Requests a directory listing when the tree does not already have it.
    fn request_ssh_dir(
        &mut self,
        id: u64,
        connection: &ferrite_config::SshConnection,
        path: String,
    ) {
        if !self.remote.needs_dir_load(id, &path) {
            return;
        }
        let target = connection.location(path);
        let password = self.remote.secret_for(&target).map(str::to_owned);
        self.remote.start_list_target(id, target, password);
    }

    /// Saves the connection form, optionally expanding and connecting it in
    /// the remote explorer immediately.
    pub(crate) fn save_ssh_connection(&mut self, connect: bool) {
        let mut connection = match self.remote.validate_form() {
            Ok(connection) => connection,
            Err(err) => {
                self.remote.error = Some(format!("{}（{}）", err, err.code()));
                return;
            }
        };
        let editing_id = self.remote.editing_id;
        let was_expanded = editing_id
            .is_some_and(|id| self.remote.trees.get(&id).is_some_and(|tree| tree.expanded));
        let mut existed = false;
        if let Some(id) = editing_id {
            if let Some(existing) = self
                .config
                .ssh_connections
                .iter_mut()
                .find(|existing| existing.id == id)
            {
                connection.id = id;
                *existing = connection.clone();
                existed = true;
            }
        }
        if !existed {
            let next_id = self
                .config
                .ssh_connections
                .iter()
                .map(|existing| existing.id)
                .max()
                .unwrap_or(0)
                .saturating_add(1);
            connection.id = next_id;
            self.config.ssh_connections.push(connection.clone());
        }
        let transient_password = self.remote.password.clone();
        self.config.sanitize();
        let Some(stored) = self
            .config
            .ssh_connections
            .iter()
            .find(|stored| stored.id == connection.id)
            .cloned()
        else {
            self.remote.error = Some("无法保存该 SSH 连接".to_owned());
            return;
        };
        self.remote.load_connection(&stored);
        self.remote.set_secret(
            &stored.host_spec(),
            if transient_password.is_empty() {
                None
            } else {
                Some(&transient_password)
            },
        );
        self.remote.error = None;
        self.remote.dialog_open = false;
        self.remote.explorer_error = None;
        self.config.show_remote_explorer = true;
        self.save_config();
        self.remote.remove_tree(stored.id);
        if connect || was_expanded {
            let root = stored.start_path();
            self.remote.expand_connection(stored.id, &root);
            self.request_ssh_dir(stored.id, &stored, root);
            self.status_message = if connect {
                format!(
                    "已连接 {}，可在左侧 SSH 远程资源管理器中浏览文件",
                    stored.display_name()
                )
            } else {
                format!("已更新 SSH 连接 {}", stored.display_name())
            };
        } else {
            self.status_message = format!("已保存 SSH 连接 {}", stored.display_name());
        }
    }

    /// Deletes a saved SSH connection and drops its explorer tree.
    pub(crate) fn delete_ssh_connection(&mut self, id: u64) {
        let Some(connection) = self
            .config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == id)
            .cloned()
        else {
            return;
        };
        self.config
            .ssh_connections
            .retain(|connection| connection.id != id);
        self.remote.remove_tree(id);
        // The in-memory secret is kept so already-open remote tabs on this
        // host can still save during this run.
        if self.remote.editing_id == Some(id) {
            self.remote.reset_form();
        }
        if self.remote.selected_id == Some(id) {
            self.remote.selected_id = None;
        }
        self.remote.error = None;
        self.save_config();
        self.status_message = format!("已删除 SSH 连接 {}", connection.display_name());
    }

    /// Toggles a saved connection root in the remote explorer and lazily loads
    /// its initial directory when expanded.
    pub(crate) fn ssh_toggle_connection(&mut self, id: u64) {
        let Some(connection) = self
            .config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == id)
            .cloned()
        else {
            return;
        };
        let root = connection.start_path();
        if self.remote.toggle_connection(id, &root) {
            self.request_ssh_dir(id, &connection, root);
        }
    }

    /// Toggles a remote directory in the explorer and lazily loads its entries.
    pub(crate) fn ssh_toggle_dir(&mut self, id: u64, path: String) {
        let Some(connection) = self
            .config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == id)
            .cloned()
        else {
            return;
        };
        if self.remote.toggle_dir(id, &path) {
            self.request_ssh_dir(id, &connection, path);
        }
    }

    /// Retries loading a directory that previously failed.
    pub(crate) fn ssh_retry_dir(&mut self, id: u64, path: String) {
        let Some(connection) = self
            .config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == id)
            .cloned()
        else {
            return;
        };
        self.request_ssh_dir(id, &connection, path);
    }

    /// Re-lists every expanded directory of one connection.
    pub(crate) fn refresh_ssh_connection(&mut self, id: u64) {
        let Some(connection) = self
            .config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == id)
            .cloned()
        else {
            return;
        };
        let Some(tree) = self.remote.trees.get_mut(&id) else {
            return;
        };
        tree.listings.clear();
        if !tree.expanded {
            return;
        }
        let mut dirs: Vec<String> = tree.expanded_dirs.iter().cloned().collect();
        dirs.sort_by_key(|path| path.matches('/').count());
        for dir in dirs {
            self.request_ssh_dir(id, &connection, dir);
        }
        self.status_message = format!("已刷新 SSH 连接 {}", connection.display_name());
    }

    /// Re-lists every expanded saved connection.
    pub(crate) fn refresh_ssh_explorer(&mut self) {
        let ids: Vec<u64> = self
            .config
            .ssh_connections
            .iter()
            .filter(|connection| {
                self.remote
                    .trees
                    .get(&connection.id)
                    .is_some_and(|tree| tree.expanded)
            })
            .map(|connection| connection.id)
            .collect();
        for id in ids {
            self.refresh_ssh_connection(id);
        }
    }

    /// Opens the persistent SSH remote explorer in the left sidebar.
    pub(crate) fn open_remote_explorer(&mut self) {
        self.config.show_remote_explorer = true;
        self.save_config();
    }

    /// Switches the sidebar back to the local workspace explorer.
    pub(crate) fn switch_explorer_to_local(&mut self) {
        self.config.show_remote_explorer = false;
        self.config.show_workspace = true;
        self.save_config();
    }

    /// Hides the sidebar (local or remote) and persists the choice.
    pub(crate) fn close_explorer_sidebar(&mut self) {
        self.config.show_remote_explorer = false;
        self.config.show_workspace = false;
        self.save_config();
    }

    /// Opens the connection dialog with a blank form for a new connection.
    pub(crate) fn open_new_ssh_connection(&mut self) {
        self.remote.reset_form();
        self.remote.dialog_open = true;
        self.focus_editor = false;
    }

    /// Opens the connection dialog with a saved connection loaded for editing.
    pub(crate) fn edit_ssh_connection(&mut self, id: u64) {
        let Some(connection) = self
            .config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == id)
            .cloned()
        else {
            return;
        };
        self.remote.load_connection(&connection);
        self.remote.error = None;
        self.remote.dialog_open = true;
        self.focus_editor = false;
    }

    /// Downloads a file chosen in the remote explorer and opens it in a tab.
    /// An already-open remote file is focused without downloading it again.
    pub(crate) fn open_ssh_remote_file(&mut self, target: RemoteLocation) {
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.remote.as_ref() == Some(&target))
        {
            self.active = index;
            self.note_tab_switch();
            self.remote.explorer_error = None;
            self.status_message = format!("已切换到远程标签页 {}", target.label());
            return;
        }
        self.remote.explorer_error = None;
        let password = self.remote.secret_for(&target).map(str::to_owned);
        self.remote.start_fetch_target(target, password);
    }

    /// Opens a downloaded remote file in a tab marked with its SSH origin.
    fn finish_remote_open(&mut self, outcome: RemoteFetchOutcome) {
        let RemoteFetchOutcome {
            target,
            cache,
            result,
            ..
        } = outcome;
        if let Err(err) = result {
            let message = format!(
                "打开远程 {} 失败：{}（{}）",
                target.label(),
                err,
                err.code()
            );
            self.status_message = message.clone();
            self.remote.explorer_error = Some(message);
            return;
        }
        self.remote.explorer_error = None;
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.remote.as_ref() == Some(&target))
        {
            self.active = index;
            self.note_tab_switch();
            self.status_message = format!("已切换到远程标签页 {}", target.label());
            return;
        }
        let before = self.tabs.len();
        match self.open_file_quiet(&cache) {
            Ok(()) => {
                let index = if self.tabs.len() > before {
                    self.tabs.len() - 1
                } else {
                    self.tabs
                        .iter()
                        .position(|tab| {
                            tab.file_path().is_some_and(|tab_path| {
                                file_ops::same_path(tab_path, cache.as_path())
                            })
                        })
                        .unwrap_or(self.active)
                };
                let tab = &mut self.tabs[index];
                tab.remote = Some(target.clone());
                tab.display_name = remote::display_name(&target);
                // Remote files are checked through the SFTP connection, not
                // through local cache metadata.
                tab.disk_stamp = None;
                self.active = index;
                self.note_tab_switch();
                self.status_message = format!("已打开远程文件 {}", target.label());
            }
            Err(err) => {
                let message = format!(
                    "无法打开远程缓存 {}：{}（{}）",
                    cache.display(),
                    err,
                    err.code()
                );
                self.status_message = message.clone();
                self.remote.explorer_error = Some(message);
            }
        }
    }

    // ------------------------------------------------------------------
    // Workspace folder
    // ------------------------------------------------------------------

    /// Opens a native folder picker for the workspace sidebar.
    pub(crate) fn open_folder_dialog(&mut self) {
        if let Some(folder) = rfd::FileDialog::new().set_title("打开文件夹").pick_folder() {
            self.set_workspace_folder(folder);
        }
    }

    /// Shows `folder` in the workspace sidebar and persists the choice.
    pub(crate) fn set_workspace_folder(&mut self, folder: PathBuf) {
        self.workspace.set_folder(Some(folder.clone()));
        self.explorer_search.reset();
        self.explorer_selected = None;
        self.explorer_selected_match = None;
        self.config.workspace_folder = Some(folder.clone());
        self.config.remember_recent_folder(&folder);
        self.config.show_workspace = true;
        self.config.show_remote_explorer = false;
        self.save_config();
        self.status_message = format!("已打开文件夹 {}", folder.display());
    }

    /// Removes the folder from the workspace sidebar.
    pub(crate) fn close_workspace_folder(&mut self) {
        self.workspace.set_folder(None);
        self.explorer_search.reset();
        self.explorer_selected = None;
        self.explorer_selected_match = None;
        self.config.workspace_folder = None;
        self.save_config();
        self.status_message = "已关闭文件夹".to_owned();
    }

    /// Re-reads the workspace directory listing.
    pub(crate) fn refresh_workspace(&mut self) {
        self.workspace.refresh();
        self.status_message = "已刷新文件夹".to_owned();
    }

    // ------------------------------------------------------------------
    // Saving
    // ------------------------------------------------------------------

    /// Saves the active tab, optionally forcing the save-as dialog.
    ///
    /// Returns `false` when there is nothing to save, the dialog was cancelled
    /// or saving failed.
    pub(crate) fn save_active(&mut self, force_dialog: bool) -> bool {
        let Some(id) = self.active_tab().map(|tab| tab.id) else {
            return false;
        };
        self.save_tab(id, force_dialog)
    }

    /// Saves tab `id`, showing a save-as dialog when the tab is untitled or
    /// `force_dialog` is `true`.
    pub(crate) fn save_tab(&mut self, id: u64, force_dialog: bool) -> bool {
        if self.save_conflict.is_some() {
            return false;
        }
        let Some(index) = self.tab_index(id) else {
            return false;
        };
        if self.tabs[index].binary.is_some() {
            return self.save_binary_tab(id);
        }
        let remote_target = self.tabs[index].remote.clone();
        if let Some(target) = remote_target.as_ref() {
            if force_dialog {
                self.status_message = format!(
                    "{} 是 SSH 远程文件，会保存回远端原路径；如需本地副本请复制内容",
                    target.label()
                );
                return false;
            }
        }
        let existing_path = self.tabs[index]
            .editor
            .document()
            .path()
            .map(Path::to_path_buf);
        let needs_dialog = force_dialog || existing_path.is_none();
        if remote_target.is_none() && !needs_dialog {
            // Never overwrite a file that another program changed since our
            // last observed stamp without asking. This also catches edits made
            // between the once-per-second watcher polls.
            if self
                .external_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.tab_id == id)
            {
                self.status_message = "文件已在外部修改，请先处理外部修改提示后再保存".to_owned();
                return false;
            }
            let Some(path) = existing_path.as_deref() else {
                return false;
            };
            let current = FileStamp::read(path);
            if let (Some(old), Some(current)) = (self.tabs[index].disk_stamp.as_ref(), current) {
                if old != &current {
                    self.save_conflict = Some(SaveConflictDialog {
                        tab_id: id,
                        display_name: self.tabs[index].display_name.clone(),
                        path: path.to_path_buf(),
                        readonly: false,
                    });
                    self.status_message = format!(
                        "“{}”在外部被修改，请选择是否覆盖保存",
                        self.tabs[index].display_name
                    );
                    return false;
                }
            }
            let readonly = std::fs::metadata(path)
                .map(|meta| meta.permissions().readonly())
                .unwrap_or(false);
            if readonly {
                self.save_conflict = Some(SaveConflictDialog {
                    tab_id: id,
                    display_name: self.tabs[index].display_name.clone(),
                    path: path.to_path_buf(),
                    readonly: true,
                });
                self.status_message = format!(
                    "“{}”是只读文件，确认后临时清除只读属性保存",
                    self.tabs[index].display_name
                );
                return false;
            }
        }
        let target = if needs_dialog {
            let default_name = existing_path
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.tabs[index].display_name.clone());
            match rfd::FileDialog::new()
                .set_title("另存为")
                .set_file_name(&default_name)
                .save_file()
            {
                Some(path) => path,
                None => return false,
            }
        } else {
            existing_path.clone().unwrap_or_default()
        };

        let result = {
            let tab = &mut self.tabs[index];
            if needs_dialog {
                tab.editor.save_as(&target)
            } else {
                tab.editor.save()
            }
        };
        match result {
            Ok(()) => {
                if let Some(remote) = remote_target.as_ref() {
                    let password = self.remote.secret_for(remote).map(str::to_owned);
                    if let Err(err) = remote::upload_remote(remote, &target, password.as_deref()) {
                        // The local cache was written but the server was not:
                        // keep the tab dirty so the edit is not lost.
                        self.tabs[index].editor.set_dirty(true);
                        self.status_message = format!(
                            "保存到远程 {} 失败：{}（{}）",
                            remote.label(),
                            err,
                            err.code()
                        );
                        self.show_error_dialog(
                            "SSH 保存失败",
                            &format!(
                                "无法写入 {}：\n{}\n错误码：{}",
                                remote.label(),
                                err,
                                err.code()
                            ),
                        );
                        return false;
                    }
                    self.persist_session();
                    self.status_message = format!("已保存到远程 {}", remote.label());
                    self.refresh_window_title();
                    return true;
                }
                if let Some(name) = target.file_name() {
                    self.tabs[index].display_name = name.to_string_lossy().into_owned();
                }
                self.tabs[index].disk_stamp = FileStamp::read(&target);
                self.tabs[index].disk_missing = false;
                self.save_conflict = None;
                if needs_dialog {
                    // Saving under a new name may change the detected language
                    // (for example an untitled JSON document saved as .json).
                    let detected = self.detect_language(&target);
                    if self.tabs[index].language_id != detected {
                        apply_language_profile(
                            &self.registry,
                            self.config.tab_width,
                            &mut self.tabs[index].editor,
                            &detected,
                        );
                        self.tabs[index].language_id = detected;
                        self.tabs[index].reset_highlight();
                    }
                }
                self.config.remember_recent(&target);
                self.save_config();
                // Saving clears the dirty flag: drop the backup and refresh the
                // session snapshot.
                self.persist_session();
                self.status_message = format!("已保存 {}", target.display());
                self.refresh_window_title();
                true
            }
            Err(err) => {
                self.status_message =
                    format!("保存 {} 失败：{}（{}）", target.display(), err, err.code());
                self.show_error_dialog(
                    "保存失败",
                    &format!(
                        "无法保存 {}：\n{}\n错误码：{}",
                        target.display(),
                        err,
                        err.code()
                    ),
                );
                false
            }
        }
    }

    /// Persists the configuration file, reporting failures in the status bar.
    pub(crate) fn save_config(&mut self) {
        if let Err(err) = self.config.save(&self.config_path) {
            self.status_message = format!("无法保存配置：{}（{}）", err, err.code());
        }
    }

    /// Shows a blocking native error dialog.
    pub(crate) fn show_error_dialog(&self, title: &str, description: &str) {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(title)
            .set_description(description)
            .show();
    }

    // ------------------------------------------------------------------
    // Editing operations
    // ------------------------------------------------------------------

    /// Undoes the last edit group of the active tab.
    pub(crate) fn undo(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                tab.column = None;
                let result = tab.editor.undo();
                if matches!(result, Ok(true)) {
                    tab.reveal_caret = true;
                }
                Some(result)
            }
            None => None,
        };
        match outcome {
            Some(Ok(true)) => self.status_message = "已撤销".to_owned(),
            Some(Ok(false)) => self.status_message = "没有可撤销的操作".to_owned(),
            Some(Err(err)) => self.status_message = format!("撤销失败：{}（{}）", err, err.code()),
            None => {}
        }
    }

    /// Redoes the last undone edit group of the active tab.
    pub(crate) fn redo(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                tab.column = None;
                let result = tab.editor.redo();
                if matches!(result, Ok(true)) {
                    tab.reveal_caret = true;
                }
                Some(result)
            }
            None => None,
        };
        match outcome {
            Some(Ok(true)) => self.status_message = "已重做".to_owned(),
            Some(Ok(false)) => self.status_message = "没有可重做的操作".to_owned(),
            Some(Err(err)) => self.status_message = format!("重做失败：{}（{}）", err, err.code()),
            None => {}
        }
    }

    /// Copies the selection of the active tab to the clipboard.
    pub(crate) fn copy(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.column.is_some() {
            let text = crate::column::copy_text(tab);
            if !text.is_empty() {
                self.ctx.copy_text(text.clone());
                self.record_clipboard_text(&text);
            }
            return;
        }
        if let Some(text) = tab.editor.selected_text() {
            if !text.is_empty() {
                self.ctx.copy_text(text.clone());
                self.record_clipboard_text(&text);
            }
        }
    }

    /// Cuts the selection of the active tab to the clipboard.
    pub(crate) fn cut(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        if tab.column.is_some() {
            let text = crate::column::copy_text(tab);
            if text.is_empty() {
                return;
            }
            if let Some(tab) = self.tabs.get_mut(self.active) {
                if let Err(err) = crate::column::delete_selection(tab) {
                    self.status_message = format!("剪切失败：{}（{}）", err, err.code());
                    return;
                }
                tab.reveal_caret = true;
            }
            self.ctx.copy_text(text.clone());
            self.record_clipboard_text(&text);
            return;
        }
        let Some(text) = tab.editor.selected_text() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.ctx.copy_text(text.clone());
        self.record_clipboard_text(&text);
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.backspace()),
            None => None,
        };
        if let Some(Err(err)) = outcome {
            self.status_message = format!("剪切失败：{}（{}）", err, err.code());
        }
    }

    /// Requests a paste from the system clipboard through the viewport.
    pub(crate) fn paste_from_clipboard(&mut self) {
        if self.tabs.get(self.active).is_none() {
            return;
        }
        self.ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
    }

    /// Selects the whole document in the active tab.
    pub(crate) fn select_all(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.column = None;
            tab.editor.select_all();
        }
    }

    /// Opens the floating find/replace dialog, optionally showing the
    /// replace tab.
    pub(crate) fn open_find(&mut self, replace: bool) {
        self.search.open = true;
        self.search.tab = if replace {
            FindTab::Replace
        } else {
            FindTab::Find
        };
        self.search.message = None;
        self.search.scope = None;
        if let Some(text) = self
            .tabs
            .get(self.active)
            .and_then(|tab| tab.editor.selected_text())
        {
            if !text.is_empty() && !text.contains('\n') && text.len() <= 256 {
                self.search.query = text;
            }
        }
        self.search.focus_query = true;
    }

    /// Opens the floating find/replace dialog on the "find in files" tab,
    /// defaulting its folder
    /// to the workspace folder or the active document's directory.
    pub(crate) fn open_find_files(&mut self) {
        self.search.open = true;
        self.search.tab = FindTab::FindFiles;
        self.search.message = None;
        self.find_files.message = None;
        self.default_find_files_folder();
        if let Some(text) = self
            .tabs
            .get(self.active)
            .and_then(|tab| tab.editor.selected_text())
        {
            if !text.is_empty() && !text.contains('\n') && text.len() <= 256 {
                self.search.query = text;
            }
        }
        self.search.focus_query = true;
    }

    /// Returns the active tab's non-empty selection as a byte range.
    pub(crate) fn active_selection_range(&self) -> Option<Range<usize>> {
        let tab = self.tabs.get(self.active)?;
        let range = tab.editor.selection().range();
        if range.is_empty() {
            None
        } else {
            Some(range)
        }
    }

    /// Defaults the "find in files" folder to the workspace folder or the
    /// active document's directory.
    pub(crate) fn default_find_files_folder(&mut self) {
        if self.find_files.folder.is_some() {
            return;
        }
        let folder = self.workspace.folder().map(Path::to_path_buf).or_else(|| {
            self.active_tab()
                .and_then(|tab| tab.file_path())
                .and_then(|path| path.parent())
                .map(Path::to_path_buf)
        });
        self.find_files.folder = folder;
    }

    /// Opens the command palette window.
    pub(crate) fn open_palette(&mut self) {
        self.palette_state.open = true;
        self.palette_state.query.clear();
        self.palette_state.selected = 0;
        self.palette_state.focus = true;
    }

    /// Opens the go-to-line window.
    pub(crate) fn open_goto(&mut self) {
        self.goto.open = true;
        self.goto.input.clear();
        self.goto.error = None;
        self.goto.focus = true;
    }

    // ------------------------------------------------------------------
    // Settings
    // ------------------------------------------------------------------

    /// Adjusts the editor font size by `delta` points.
    pub(crate) fn change_font_size(&mut self, delta: f32) {
        let current = self.config.font_size;
        let next = (current + delta).clamp(10.0, 36.0);
        if (next - current).abs() < f32::EPSILON {
            return;
        }
        self.config.font_size = next;
        self.save_config();
        self.status_message = format!("字体大小：{next:.0}");
    }

    /// Restores the default font size.
    pub(crate) fn reset_font_size(&mut self) {
        self.config.font_size = DEFAULT_FONT_SIZE;
        self.save_config();
        self.status_message = format!("字体大小：{DEFAULT_FONT_SIZE:.0}");
    }

    /// Toggles the line-number gutter.
    pub(crate) fn toggle_line_numbers(&mut self) {
        self.config.show_line_numbers = !self.config.show_line_numbers;
        self.save_config();
        self.status_message = if self.config.show_line_numbers {
            "已显示行号".to_owned()
        } else {
            "已隐藏行号".to_owned()
        };
    }

    /// Toggles syntax highlighting and drops cached spans.
    pub(crate) fn toggle_highlighting(&mut self) {
        self.config.syntax_highlighting = !self.config.syntax_highlighting;
        for tab in &mut self.tabs {
            tab.reset_highlight();
        }
        self.save_config();
        self.status_message = if self.config.syntax_highlighting {
            "已启用语法高亮".to_owned()
        } else {
            "已关闭语法高亮".to_owned()
        };
    }

    /// Switches between the dark and light themes.
    pub(crate) fn toggle_theme(&mut self) {
        self.set_theme(self.palette.mode.toggled());
    }

    /// Switches to `mode`, applies it and persists the choice.
    pub(crate) fn set_theme(&mut self, mode: ThemeMode) {
        if self.palette.mode == mode {
            return;
        }
        self.palette = Palette::for_mode(mode);
        self.palette.apply(&self.ctx);
        self.config.dark_theme = mode.is_dark();
        self.save_config();
        self.status_message = format!("已切换到{}", self.palette.mode.label());
    }

    /// Toggles soft wrapping of long lines.
    pub(crate) fn toggle_word_wrap(&mut self) {
        self.config.word_wrap = !self.config.word_wrap;
        for tab in &mut self.tabs {
            tab.scroll_line = 0;
            tab.scroll_frac = 0.0;
            tab.scroll_x = 0.0;
            tab.reveal_caret = true;
        }
        self.save_config();
        self.status_message = if self.config.word_wrap {
            "已启用自动换行".to_owned()
        } else {
            "已关闭自动换行".to_owned()
        };
    }

    /// Toggles visible spaces, tabs and line ends.
    pub(crate) fn toggle_whitespace(&mut self) {
        self.config.show_whitespace = !self.config.show_whitespace;
        self.save_config();
        self.status_message = if self.config.show_whitespace {
            "已显示空白字符".to_owned()
        } else {
            "已隐藏空白字符".to_owned()
        };
    }

    /// Toggles rectangular (column) drag selection in the editor.
    pub(crate) fn toggle_column_mode(&mut self) {
        self.column_mode = !self.column_mode;
        if !self.column_mode {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                tab.column = None;
            }
            self.drag_column = None;
        }
        self.status_message = if self.column_mode {
            "列模式：拖动鼠标选择矩形区域（Alt+拖动始终可用）".to_owned()
        } else {
            "已关闭列模式".to_owned()
        };
    }

    /// Toggles the icon toolbar.
    pub(crate) fn toggle_toolbar(&mut self) {
        self.config.show_toolbar = !self.config.show_toolbar;
        self.save_config();
    }

    /// Toggles the workspace sidebar.
    pub(crate) fn toggle_workspace_sidebar(&mut self) {
        if self.config.show_workspace || self.config.show_remote_explorer {
            self.config.show_workspace = false;
            self.config.show_remote_explorer = false;
        } else {
            self.config.show_workspace = true;
        }
        self.save_config();
    }

    /// Toggles the current-line highlight.
    pub(crate) fn toggle_current_line_highlight(&mut self) {
        self.config.highlight_current_line = !self.config.highlight_current_line;
        self.save_config();
        self.status_message = if self.config.highlight_current_line {
            "已高亮当前行".to_owned()
        } else {
            "已取消当前行高亮".to_owned()
        };
    }

    /// Toggles rich-text rendering of Markdown files.
    pub(crate) fn toggle_markdown_rich(&mut self) {
        self.config.markdown_rich = !self.config.markdown_rich;
        for tab in &mut self.tabs {
            tab.reset_highlight();
        }
        self.save_config();
        self.status_message = if self.config.markdown_rich {
            "已开启 Markdown 富文本编辑".to_owned()
        } else {
            "已切换为纯文本 Markdown 源码显示".to_owned()
        };
    }

    /// Toggles indentation guide lines.
    pub(crate) fn toggle_indent_guides(&mut self) {
        self.config.show_indent_guides = !self.config.show_indent_guides;
        self.save_config();
        self.status_message = if self.config.show_indent_guides {
            "已显示缩进参考线".to_owned()
        } else {
            "已隐藏缩进参考线".to_owned()
        };
    }

    /// Toggles borderless fullscreen mode.
    pub(crate) fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        self.ctx
            .send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
        self.status_message = if self.fullscreen {
            "已进入全屏".to_owned()
        } else {
            "已退出全屏".to_owned()
        };
    }

    /// Opens the preferences window on `tab`.
    pub(crate) fn open_preferences(&mut self, tab: PrefTab) {
        self.show_preferences = true;
        self.prefs_tab = tab;
    }

    /// Applies preferences edited in the preferences window to open tabs and
    /// persists them.
    pub(crate) fn apply_preferences(&mut self) {
        let tab_width = self.config.tab_width.max(1);
        for tab in &mut self.tabs {
            if tab.editor.tab_width() != tab_width {
                tab.editor.set_tab_width(tab_width);
                tab.reset_highlight();
            }
        }
        let mode = ThemeMode::from_dark(self.config.dark_theme);
        if mode != self.palette.mode {
            self.palette = Palette::for_mode(mode);
            self.palette.apply(&self.ctx);
        }
        self.match_cache.key = None;
        self.save_config();
    }

    /// Sets the encoding used when saving the active document.
    pub(crate) fn set_active_encoding(&mut self, encoding: Encoding) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if tab.binary.is_some() {
            self.status_message = "十六进制/二进制视图为只读，不能设置编码".to_owned();
            return;
        }
        if tab.editor.document().encoding() == encoding {
            return;
        }
        tab.editor.set_encoding(encoding);
        self.status_message = format!("编码已设置为 {}（保存后生效）", encoding.label());
    }

    /// Sets the line ending used for the active document.
    pub(crate) fn set_active_line_ending(&mut self, line_ending: LineEnding) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if tab.binary.is_some() {
            self.status_message = "十六进制/二进制视图为只读，不能设置换行符".to_owned();
            return;
        }
        if tab.editor.document().line_ending() == line_ending {
            return;
        }
        tab.editor.set_line_ending(line_ending);
        self.status_message = format!("换行符已设置为 {}", line_ending.label());
    }

    // ------------------------------------------------------------------
    // Bookmarks
    // ------------------------------------------------------------------

    /// Toggles a bookmark on the caret line of the active tab.
    pub(crate) fn toggle_bookmark(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let line = tab.editor.caret_line_col().0;
        let added = tab.toggle_bookmark(line);
        self.status_message = if added {
            format!("已添加书签：第 {} 行", line.saturating_add(1))
        } else {
            format!("已移除书签：第 {} 行", line.saturating_add(1))
        };
    }

    /// Jumps to the next bookmarked line in the active tab.
    pub(crate) fn next_bookmark(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let current = tab.editor.caret_line_col().0;
        if let Some(line) = tab.next_bookmark(current, true) {
            if let Some(offset) = tab
                .editor
                .document()
                .line_content_range(line)
                .ok()
                .map(|range| range.start)
            {
                if tab.editor.set_caret(offset).is_ok() {
                    tab.reveal_caret = true;
                    self.status_message = format!("书签：第 {} 行", line.saturating_add(1));
                }
            }
        } else {
            self.status_message = "当前文档没有书签".to_owned();
        }
    }

    /// Jumps to the previous bookmarked line in the active tab.
    pub(crate) fn previous_bookmark(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let current = tab.editor.caret_line_col().0;
        if let Some(line) = tab.previous_bookmark(current, true) {
            if let Some(offset) = tab
                .editor
                .document()
                .line_content_range(line)
                .ok()
                .map(|range| range.start)
            {
                if tab.editor.set_caret(offset).is_ok() {
                    tab.reveal_caret = true;
                    self.status_message = format!("书签：第 {} 行", line.saturating_add(1));
                }
            }
        } else {
            self.status_message = "当前文档没有书签".to_owned();
        }
    }

    /// Removes every bookmark from the active tab.
    pub(crate) fn clear_bookmarks(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.clear_bookmarks();
            self.status_message = "已清除全部书签".to_owned();
        }
    }

    // ------------------------------------------------------------------
    // Find in files
    // ------------------------------------------------------------------

    /// Chooses the folder searched by find-in-files.
    pub(crate) fn choose_find_files_folder(&mut self) {
        let mut dialog = rfd::FileDialog::new().set_title("选择要搜索的文件夹");
        if let Some(folder) = &self.find_files.folder {
            dialog = dialog.set_directory(folder);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.find_files.folder = Some(folder);
        }
    }

    /// Runs the folder search with the current query and options.
    pub(crate) fn run_find_files(&mut self) {
        let query = self.search.query.clone();
        if query.is_empty() {
            self.find_files.message = Some("请输入要搜索的内容".to_owned());
            self.find_files.hits.clear();
            return;
        }
        self.search.remember_query();
        let Some(folder) = self.find_files.folder.clone() else {
            self.find_files.message = Some("请先选择要搜索的文件夹".to_owned());
            self.find_files.hits.clear();
            return;
        };
        let options = self.search.options();
        let report = crate::find_files::search_folder(
            &folder,
            &query,
            &options,
            crate::find_files::DEFAULT_MAX_HITS,
        );
        self.find_files.hits = report.hits;
        self.find_files.files_scanned = report.files_scanned;
        self.find_files.files_matched = report.files_matched;
        self.find_files.truncated = report.truncated;
        self.find_files.elapsed_ms = report.elapsed_ms;
        self.find_files.errors = report.errors;
        self.find_files.message = Some(if self.find_files.hits.is_empty() {
            format!(
                "在 {} 中未找到“{query}”（扫描 {} 个文件）",
                folder.display(),
                self.find_files.files_scanned
            )
        } else {
            let suffix = if self.find_files.truncated {
                "，已达到结果上限"
            } else {
                ""
            };
            format!(
                "找到 {} 处匹配，分布于 {} 个文件（扫描 {} 个文件，{} ms{suffix}）",
                self.find_files.hits.len(),
                self.find_files.files_matched,
                self.find_files.files_scanned,
                self.find_files.elapsed_ms,
            )
        });
    }

    /// Replaces every match in every file of the find-in-files folder.
    pub(crate) fn run_replace_files(&mut self) {
        let query = self.search.query.clone();
        let replacement = self.search.replacement.clone();
        if query.is_empty() {
            self.find_files.message = Some("请输入要搜索的内容".to_owned());
            return;
        }
        self.search.remember_query();
        self.search.remember_replacement();
        let Some(folder) = self.find_files.folder.clone() else {
            self.find_files.message = Some("请先选择要搜索的文件夹".to_owned());
            return;
        };
        // Folder replace works on disk. If an affected file is open with
        // unsaved edits, a later save from that tab would silently overwrite
        // the replacement; ask the user to resolve those editors first.
        let dirty_open: Vec<String> = self
            .tabs
            .iter()
            .filter(|tab| {
                tab.remote.is_none()
                    && tab.is_dirty()
                    && tab
                        .file_path()
                        .is_some_and(|tab_path| file_ops::is_within(tab_path, &folder))
            })
            .map(|tab| tab.display_name.clone())
            .collect();
        if !dirty_open.is_empty() {
            let sample = dirty_open
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join("、");
            let more = if dirty_open.len() > 3 {
                format!(" 等 {} 个", dirty_open.len())
            } else {
                String::new()
            };
            self.find_files.message = Some(format!(
                "文件夹内有未保存的打开文件（{sample}{more}），请先保存或关闭后再执行全部替换"
            ));
            return;
        }
        let options = self.search.options();
        let report = crate::find_files::replace_folder(
            &folder,
            &query,
            &replacement,
            &options,
            crate::find_files::DEFAULT_MAX_HITS,
        );
        for path in &report.replaced_paths {
            self.reload_path_if_open(path);
        }
        if report.replaced_hits > 0 {
            // The listed hits describe the files before the rewrite; drop them
            // so stale previews cannot be clicked.
            self.find_files.hits.clear();
        }
        self.find_files.files_scanned = report.files_scanned;
        self.find_files.truncated = report.truncated;
        self.find_files.elapsed_ms = report.elapsed_ms;
        self.find_files.errors = report.errors;
        self.find_files.message = Some(if report.replaced_hits == 0 {
            if report.truncated {
                format!(
                    "替换已中止：匹配数超过上限 {}（未修改任何文件）",
                    crate::find_files::DEFAULT_MAX_HITS
                )
            } else {
                format!("在 {} 中未找到“{query}”，未做修改", folder.display())
            }
        } else {
            format!(
                "已在 {} 个文件中替换 {} 处匹配（扫描 {} 个文件，{} ms）",
                report.replaced_files,
                report.replaced_hits,
                report.files_scanned,
                report.elapsed_ms,
            )
        });
    }

    /// Reloads an open, unmodified tab whose document is `path` after an
    /// external rewrite.
    fn reload_path_if_open(&mut self, path: &Path) {
        let Some(index) = self.tabs.iter().position(|tab| {
            tab.binary.is_none()
                && !tab.is_dirty()
                && tab
                    .file_path()
                    .is_some_and(|tab_path| file_ops::same_path(tab_path, path))
        }) else {
            return;
        };
        let Ok(mut editor) =
            Editor::open_with_threshold(path, self.config.large_file_threshold_bytes)
        else {
            return;
        };
        editor.set_tab_width(self.config.tab_width);
        let id = self.tabs[index].id;
        let language_id = self.tabs[index].language_id.clone();
        let name = self.tabs[index].display_name.clone();
        self.tabs[index] = Tab::new(id, editor, name, language_id);
        self.match_cache.key = None;
    }

    /// Opens the file of a find-in-files hit and selects the match.
    pub(crate) fn open_find_files_hit(&mut self, index: usize) {
        let Some(hit) = self.find_files.hits.get(index).cloned() else {
            return;
        };
        self.open_file(&hit.path);
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if !tab
            .editor
            .document()
            .path()
            .is_some_and(|tab_path| file_ops::same_path(tab_path, hit.path.as_path()))
        {
            return;
        }
        let len = tab.editor.document().len();
        let start = hit.offset.min(len);
        let end = hit.offset.saturating_add(hit.length).min(len);
        if tab.editor.select_range(start..end).is_ok() {
            tab.reveal_caret = true;
            self.focus_editor = true;
        }
    }

    // ------------------------------------------------------------------
    // Search match highlighting
    // ------------------------------------------------------------------

    /// Recomputes search-highlight ranges when the active document, query or
    /// search options changed. Very large documents skip highlights so typing
    /// stays responsive.
    pub(crate) fn refresh_match_cache(&mut self) {
        if !self.search.open || self.search.query.is_empty() {
            if self.match_cache.key.is_some() {
                self.match_cache.key = None;
                self.match_cache.ranges.clear();
            }
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            self.match_cache.key = None;
            self.match_cache.ranges.clear();
            return;
        };
        let key = MatchCacheKey {
            tab_id: tab.id,
            revision: tab.editor.revision(),
            query: self.search.query.clone(),
            options: self.search.options(),
        };
        if self.match_cache.key.as_ref() == Some(&key) {
            return;
        }
        self.match_cache.key = Some(key);
        self.match_cache.ranges.clear();
        const MAX_HIGHLIGHT_BYTES: u64 = 32 * 1024 * 1024;
        const MAX_HIGHLIGHT_RANGES: usize = 50_000;
        if tab.editor.document().len() as u64 > MAX_HIGHLIGHT_BYTES {
            return;
        }
        match ferrite_core::find_all(
            tab.editor.document(),
            &self.search.query,
            &self.search.options(),
        ) {
            Ok(matches) => {
                self.match_cache.ranges = matches
                    .into_iter()
                    .take(MAX_HIGHLIGHT_RANGES)
                    .map(|found| found.range())
                    .collect();
            }
            Err(err) => {
                self.search.message = Some(format!("查找失败：{}（{}）", err, err.code()));
            }
        }
    }

    // ------------------------------------------------------------------
    // Closing and exiting
    // ------------------------------------------------------------------

    /// Starts closing the active tab, asking before dropping unsaved changes.
    pub(crate) fn request_close_active(&mut self) {
        let Some(id) = self.active_tab().map(|tab| tab.id) else {
            return;
        };
        self.request_close_tabs(vec![id], false);
    }

    /// Starts closing the tab at `index`.
    pub(crate) fn request_close_tab_at(&mut self, index: usize) {
        let Some(id) = self.tabs.get(index).map(|tab| tab.id) else {
            return;
        };
        self.request_close_tabs(vec![id], false);
    }

    /// Starts closing every tab and then the window.
    ///
    /// With session restore enabled the tabs, untitled buffers and unsaved
    /// edits are kept in the backup directory and restored on the next launch
    /// (like Notepad++'s session snapshot), so exiting needs no prompts.
    pub(crate) fn request_exit(&mut self) {
        if self.config.restore_session && self.pending_close.is_none() && self.confirm_tab.is_none()
        {
            if self.persist_session() {
                self.allow_exit = true;
                remote::close_all_sessions();
                self.ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                self.show_error_dialog(
                    "退出已取消",
                    "无法完整备份未保存的编辑内容或会话，已取消退出以避免数据丢失。请检查磁盘空间和配置目录权限后重试。",
                );
            }
            return;
        }
        let ids: Vec<u64> = self.tabs.iter().map(|tab| tab.id).collect();
        self.request_close_tabs(ids, true);
    }

    /// Queues `ids` for closing; dirty tabs are confirmed one at a time.
    pub(crate) fn request_close_tabs(&mut self, ids: Vec<u64>, exit_after: bool) {
        if self.confirm_tab.is_some() {
            return;
        }
        self.pending_close = Some(PendingClose {
            queue: ids,
            exit_after,
        });
        let ctx = self.ctx.clone();
        self.advance_pending_close(&ctx);
    }

    /// Advances the pending close queue until a dirty tab needs confirmation
    /// or the queue is empty.
    pub(crate) fn advance_pending_close(&mut self, ctx: &egui::Context) {
        loop {
            let Some(pending) = self.pending_close.as_ref() else {
                return;
            };
            let Some(&id) = pending.queue.first() else {
                let exit_after = pending.exit_after;
                self.pending_close = None;
                self.confirm_tab = None;
                if exit_after {
                    if self.persist_session() {
                        self.allow_exit = true;
                        remote::close_all_sessions();
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    } else {
                        self.show_error_dialog(
                            "退出已取消",
                            "无法完整备份未保存的编辑内容或会话，已取消退出以避免数据丢失。",
                        );
                    }
                }
                return;
            };
            let Some(index) = self.tab_index(id) else {
                if let Some(pending) = self.pending_close.as_mut() {
                    pending.queue.remove(0);
                }
                continue;
            };
            if self.tabs[index].is_dirty() {
                self.confirm_tab = Some(id);
                return;
            }
            self.remove_tab_at(index);
            if let Some(pending) = self.pending_close.as_mut() {
                pending.queue.remove(0);
            }
        }
    }

    /// Handles the "save" choice in the unsaved-changes dialog.
    pub(crate) fn confirm_save(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_tab else {
            return;
        };
        if self.save_tab(id, false) {
            self.confirm_tab = None;
            if let Some(pending) = self.pending_close.as_mut() {
                if pending.queue.first() == Some(&id) {
                    pending.queue.remove(0);
                }
            }
            self.advance_pending_close(ctx);
        }
    }

    /// Overwrites an externally modified file after the user confirmed the
    /// save-conflict prompt.
    pub(crate) fn confirm_save_conflict_overwrite(&mut self) {
        let Some(dialog) = self.save_conflict.take() else {
            return;
        };
        if dialog.readonly {
            let original = std::fs::metadata(&dialog.path)
                .ok()
                .map(|meta| meta.permissions());
            if let Some(mut writable) = original.clone() {
                make_owner_writable(&mut writable);
                if let Err(err) = std::fs::set_permissions(&dialog.path, writable) {
                    self.status_message = format!("无法清除只读属性：{err}");
                    return;
                }
            }
            let saved = self.save_tab(dialog.tab_id, false);
            if let Some(mut readonly) = original {
                readonly.set_readonly(true);
                if let Err(err) = std::fs::set_permissions(&dialog.path, readonly) {
                    self.status_message = format!("保存成功，但恢复只读属性失败：{err}");
                }
            }
            if saved {
                if let Some(index) = self.tab_index(dialog.tab_id) {
                    self.tabs[index].disk_stamp = FileStamp::read(&dialog.path);
                }
                self.finish_confirmed_save_flow(dialog.tab_id);
            }
            return;
        }
        if let Some(index) = self.tab_index(dialog.tab_id) {
            self.tabs[index].disk_stamp = FileStamp::read(&dialog.path);
            self.tabs[index].disk_missing = false;
        }
        if self.save_tab(dialog.tab_id, false) {
            self.finish_confirmed_save_flow(dialog.tab_id);
        }
    }

    /// Opens Save As for a save-conflict tab and resumes a pending close flow
    /// when the save succeeds.
    pub(crate) fn confirm_save_conflict_save_as(&mut self) {
        let Some(dialog) = self.save_conflict.take() else {
            return;
        };
        if self.save_tab(dialog.tab_id, true) {
            self.finish_confirmed_save_flow(dialog.tab_id);
        }
    }

    fn finish_confirmed_save_flow(&mut self, id: u64) {
        if self.confirm_tab != Some(id) {
            return;
        }
        let ctx = self.ctx.clone();
        self.confirm_tab = None;
        if let Some(pending) = self.pending_close.as_mut() {
            if pending.queue.first() == Some(&id) {
                pending.queue.remove(0);
            }
        }
        self.advance_pending_close(&ctx);
    }

    /// Handles the "discard" choice in the unsaved-changes dialog.
    pub(crate) fn confirm_discard(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_tab else {
            return;
        };
        self.confirm_tab = None;
        if let Some(pending) = self.pending_close.as_mut() {
            if pending.queue.first() == Some(&id) {
                pending.queue.remove(0);
            }
        }
        if let Some(index) = self.tab_index(id) {
            self.remove_tab_at(index);
        }
        self.advance_pending_close(ctx);
    }

    /// Cancels the pending close flow.
    pub(crate) fn confirm_cancel(&mut self) {
        self.confirm_tab = None;
        self.pending_close = None;
    }

    /// Handles the window close request.
    ///
    /// When session restore is enabled the session snapshot plus backups are
    /// written and the window closes without prompting, mirroring Notepad++.
    /// Otherwise unsaved tabs are confirmed one at a time.
    fn poll_window_close(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if !close_requested || self.allow_exit {
            return;
        }
        if self.pending_close.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            return;
        }
        if self.config.restore_session {
            if self.persist_session() {
                self.allow_exit = true;
                remote::close_all_sessions();
            } else {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.show_error_dialog(
                    "退出已取消",
                    "无法完整备份未保存的编辑内容或会话，已取消退出以避免数据丢失。",
                );
            }
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        self.request_exit();
    }

    /// Opens files dropped onto the window.
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        });
        for path in dropped {
            self.open_file(&path);
        }
    }

    /// Updates the native window title when the active tab changes.
    pub(crate) fn refresh_window_title(&mut self) {
        if self.window_title.is_empty() {
            self.window_title = "Ferrite".to_owned();
        }
        let desired = match self.active_tab() {
            Some(tab) => format!("{} - Ferrite", tab.title()),
            None => "Ferrite".to_owned(),
        };
        if desired != self.window_title {
            self.window_title = desired.clone();
            self.ctx.send_viewport_cmd(ViewportCommand::Title(desired));
        }
    }

    // ------------------------------------------------------------------
    // Command dispatch
    // ------------------------------------------------------------------

    /// Returns whether the command `id` can currently run.
    pub(crate) fn command_enabled(&self, id: &str) -> bool {
        match id {
            "edit.undo" => self.active_tab().is_some_and(|tab| tab.editor.can_undo()),
            "edit.redo" => self.active_tab().is_some_and(|tab| tab.editor.can_redo()),
            "file.reopen_closed" => !self.closed_tabs.is_empty(),
            "edit.cut" | "edit.copy" => self.active_tab().is_some_and(|tab| {
                tab.column.is_some_and(|column| !column.is_empty())
                    || !tab.editor.selection().is_empty()
            }),
            "file.close_left" => self.active > 0,
            "file.close_right" => self.active.saturating_add(1) < self.tabs.len(),
            "file.close_unchanged" => self.tabs.iter().any(|tab| !tab.is_dirty()),
            "file.run" => self
                .active_tab()
                .is_some_and(|tab| tab.remote.is_none() && tab.binary.is_none()),
            "file.open_containing_folder"
            | "edit.copy_path"
            | "edit.copy_filename"
            | "edit.copy_directory" => self.active_tab().and_then(|tab| tab.file_path()).is_some(),
            // Commands that do not need an open document.
            "file.new"
            | "file.open"
            | "file.open_folder"
            | "file.open_ssh"
            | "file.exit"
            | "view.toggle_toolbar"
            | "view.toggle_workspace"
            | "view.toggle_theme"
            | "view.fullscreen"
            | "settings.preferences"
            | "plugins.manager"
            | "help.shortcuts"
            | "help.about"
            | "window.next_tab"
            | "window.prev_tab"
            | "edit.command_palette" => true,
            // All remaining commands operate on the active document.
            _ => self.active_tab().is_some(),
        }
    }

    /// Executes a built-in or plugin command by id.
    pub(crate) fn run_command(&mut self, id: &str) {
        if let Some(command) = commands::find_builtin(id) {
            (command.action)(self);
            return;
        }
        // Plugin handlers receive `&mut FerriteApp` while the host owns them,
        // so the host is moved out for the duration of the call.
        let host = std::mem::replace(&mut self.host, PluginHost::new());
        let executed = host.execute(id, self);
        self.host = host;
        if !executed {
            self.status_message = format!("未知命令：{id}");
        }
    }

    /// Consumes global keyboard shortcuts and dispatches the matching command.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let editor_focused = ctx.memory(|m| {
            m.has_focus(crate::view::editor_view_id()) || m.has_focus(crate::view::split_view_id())
        });
        // When an egui text field (search box, rename field, …) owns the
        // keyboard, Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z belong to that field, not to
        // the document.
        let editing_text_field = ctx.wants_keyboard_input() && !editor_focused;
        let mut command: Option<&'static str> = None;
        let mut find_direction: Option<bool> = None;
        ctx.input_mut(|input| {
            use egui::{Key, Modifiers};
            let command_mod = Modifiers::COMMAND;
            let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
            let command_alt = Modifiers::COMMAND | Modifiers::ALT;
            // More specific shortcuts must be tested first because extra Shift
            // is ignored when matching.
            if !editing_text_field && input.consume_key(command_shift, Key::Z) {
                command = Some("edit.redo");
            } else if input.consume_key(command_shift, Key::OpenBracket) {
                command = Some("edit.fold_toggle");
            } else if input.consume_key(command_alt, Key::OpenBracket) {
                command = Some("edit.fold_all");
            } else if input.consume_key(command_alt, Key::CloseBracket) {
                command = Some("edit.unfold_all");
            } else if input.consume_key(command_alt, Key::F) {
                command = Some("edit.format_document");
            } else if input.consume_key(command_alt, Key::M) {
                command = Some("edit.minify_document");
            } else if input.consume_key(command_shift, Key::S) {
                command = Some("file.save_as");
            } else if input.consume_key(command_shift, Key::T) {
                command = Some("file.reopen_closed");
            } else if input.consume_key(command_shift, Key::P) {
                command = Some("edit.command_palette");
            } else if editor_focused && input.consume_key(command_shift, Key::D) {
                command = Some("edit.select_next_occurrence");
            } else if editor_focused && input.consume_key(command_shift, Key::V) {
                command = Some("edit.clipboard_history");
            } else if editor_focused && input.consume_key(command_mod, Key::B) {
                command = Some("edit.match_bracket");
            } else if input.consume_key(command_shift, Key::F) {
                command = Some("search.find_in_files");
            } else if input.consume_key(command_shift, Key::L) {
                command = Some("edit.delete_line");
            } else if input.consume_key(command_shift, Key::ArrowUp) {
                command = Some("lines.move_up");
            } else if input.consume_key(command_shift, Key::ArrowDown) {
                command = Some("lines.move_down");
            } else if input.consume_key(command_shift, Key::U) {
                command = Some("edit.upper_case");
            } else if input.consume_key(command_shift, Key::Tab) {
                command = Some("window.prev_tab");
            } else if input.consume_key(Modifiers::SHIFT, Key::F3) {
                find_direction = Some(false);
            } else if input.consume_key(Modifiers::SHIFT, Key::F2) {
                command = Some("bookmark.previous");
            } else if input.consume_key(Modifiers::NONE, Key::F3) {
                find_direction = Some(true);
            } else if input.consume_key(Modifiers::NONE, Key::F5) {
                command = Some("file.run");
            } else if input.consume_key(Modifiers::NONE, Key::F2) {
                command = Some("bookmark.next");
            } else if input.consume_key(Modifiers::NONE, Key::F11) {
                command = Some("view.fullscreen");
            } else if !editing_text_field && input.consume_key(command_mod, Key::Z) {
                command = Some("edit.undo");
            } else if !editing_text_field && input.consume_key(command_mod, Key::Y) {
                command = Some("edit.redo");
            } else if input.consume_key(command_mod, Key::S) {
                command = Some("file.save");
            } else if input.consume_key(command_mod, Key::N) {
                command = Some("file.new");
            } else if input.consume_key(command_mod, Key::O) {
                command = Some("file.open");
            } else if input.consume_key(command_mod, Key::W) {
                command = Some("file.close_tab");
            } else if input.consume_key(command_mod, Key::F) {
                command = Some("edit.find");
            } else if input.consume_key(command_mod, Key::H) {
                command = Some("edit.replace");
            } else if input.consume_key(command_mod, Key::G) {
                command = Some("edit.goto_line");
            } else if input.consume_key(command_mod, Key::R) {
                command = Some("file.reload");
            } else if input.consume_key(command_mod, Key::D) {
                command = Some("edit.duplicate_line");
            } else if editor_focused && input.consume_key(command_mod, Key::J) {
                command = Some("edit.join_lines");
            } else if input.consume_key(command_mod, Key::U) {
                command = Some("edit.lower_case");
            } else if input.consume_key(command_mod, Key::Slash) {
                command = Some("edit.toggle_comment");
            } else if input.consume_key(command_mod, Key::F2) {
                command = Some("bookmark.toggle");
            } else if input.consume_key(command_mod, Key::Tab) {
                command = Some("window.next_tab");
            } else if input.consume_key(command_mod, Key::Equals)
                || input.consume_key(command_mod, Key::Plus)
            {
                command = Some("view.zoom_in");
            } else if input.consume_key(command_mod, Key::Minus) {
                command = Some("view.zoom_out");
            } else if input.consume_key(command_mod, Key::Num0) {
                command = Some("view.zoom_reset");
            } else if editor_focused && input.consume_key(command_mod, Key::A) {
                command = Some("edit.select_all");
            }
        });
        if let Some(id) = command {
            self.run_command(id);
        }
        if let Some(forward) = find_direction {
            if self.search.query.is_empty() {
                self.open_find(false);
            } else {
                self.find_step(forward);
            }
        }
    }
}

impl PluginContext for FerriteApp {
    fn active_text(&self) -> Option<String> {
        self.active_tab()
            .and_then(|tab| tab.editor.document().text().ok())
    }

    fn active_path(&self) -> Option<PathBuf> {
        self.active_tab()
            .and_then(|tab| tab.file_path().map(Path::to_path_buf))
    }

    fn active_line(&self) -> Option<usize> {
        self.active_tab()
            .map(|tab| tab.editor.caret_line_col().0.saturating_add(1))
    }

    fn replace_active_text(&mut self, text: &str) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.replace_entire_text(text)),
            None => None,
        };
        match outcome {
            Some(Ok(())) => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.reveal_caret = true;
                }
            }
            Some(Err(err)) => {
                self.status_message = format!("替换文本失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    fn insert_into_active(&mut self, text: &str) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.insert_text(text)),
            None => None,
        };
        match outcome {
            Some(Ok(())) => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.reveal_caret = true;
                }
            }
            Some(Err(err)) => {
                self.status_message = format!("插入文本失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    fn open_path(&mut self, path: &Path) {
        self.open_file(path);
    }

    fn set_status_message(&mut self, message: &str) {
        self.status_message = message.to_owned();
    }
}

/// Writes a backup file atomically (sibling temp file + rename) so a crash
/// during the write never leaves a truncated backup behind.
#[cfg(test)]
fn write_backup_file(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    write_backup_with(dir, name, |file| file.write_all(bytes))
}

/// Streams a document into a backup file without copying it into one buffer.
fn write_backup_document(
    dir: &Path,
    name: &str,
    document: &ferrite_core::Document,
) -> std::io::Result<()> {
    write_backup_with(dir, name, |file| {
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        document
            .write_all_bytes(&mut writer)
            .map_err(std::io::Error::other)?;
        writer.flush()
    })
}

fn write_backup_with(
    dir: &Path,
    name: &str,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        write(&mut file)?;
        file.sync_all()
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&temp, dir.join(name)) {
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }
    Ok(())
}

/// Computes the backup file name for a tab: a readable stem plus a stable
/// hash of its file path (or title for untitled tabs) so two tabs with the
/// same file name never collide.
fn make_owner_writable(permissions: &mut std::fs::Permissions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    #[cfg(not(unix))]
    {
        permissions.set_readonly(false);
    }
}

/// Opens a recovery backup into an editor and binds it to `original_path`.
///
/// A backup file is only a snapshot of an unsaved buffer. Untitled buffers
/// pass `original_path = None`, so the document's path is explicitly cleared
/// and Save prompts for a real destination instead of overwriting the `.bak`
/// file inside the configuration directory.
fn open_restored_backup(backup: &Path, original_path: Option<&Path>) -> Option<Editor> {
    // Threshold 1 forces the non-mapped paged backend, which also keeps the
    // backup replaceable while the restored tab is open.
    let mut editor = match ferrite_core::Document::open_with_threshold(backup, 1) {
        Ok(document) => Editor::from_document(document),
        Err(_) => match std::fs::read_to_string(backup) {
            Ok(text) => Editor::from_text(&text),
            Err(_) => return None,
        },
    };
    match original_path {
        Some(path) => editor.document_mut().set_path(path.to_path_buf()),
        None => editor.document_mut().clear_path(),
    }
    Some(editor)
}

/// Recovers `"Untitled 1"` from a legacy backup file name such as
/// `"Untitled 1-fc7f4d19cb70d4ec.bak"`.
fn untitled_title_from_backup_name(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".bak")?;
    if stem.len() < 18 || !stem.is_char_boundary(stem.len() - 17) {
        return None;
    }
    let separator = stem.len() - 17;
    if stem.as_bytes().get(separator) != Some(&b'-') {
        return None;
    }
    let hash = &stem[separator + 1..];
    if hash.len() != 16 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let title = stem[..separator].trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_owned())
    }
}

fn backup_file_name(tab: &Tab) -> String {
    let key = match tab.file_path() {
        Some(path) => format!("path:{}", path.to_string_lossy()),
        None => format!("untitled:{}", tab.display_name),
    };
    let hash = fnv1a64(key.as_bytes());
    let stem = sanitize_file_component(&tab.display_name);
    format!("{stem}-{hash:016x}.bak")
}

/// FNV-1a 64-bit hash, used for stable backup file names across runs.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Replaces characters Windows forbids in file names and trims the result.
fn sanitize_file_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() {
        "untitled".to_owned()
    } else {
        trimmed.chars().take(60).collect()
    }
}

/// Accepts only plain file names from a snapshot so a corrupted or hostile
/// `session.json` cannot point the backup reader outside the backup folder.
fn safe_backup_name(name: &str) -> Option<&str> {
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    let path = Path::new(name);
    if path.file_name().and_then(|part| part.to_str()) == Some(name) {
        Some(name)
    } else {
        None
    }
}

/// Extracts `N` from titles like `"Untitled 3"`.
fn untitled_number(title: &str) -> Option<u32> {
    title.strip_prefix("Untitled ")?.trim().parse().ok()
}

/// Parses a saved line-ending string back into a [`LineEnding`].
fn parse_line_ending(text: &str) -> Option<LineEnding> {
    match text {
        "\n" => Some(LineEnding::Lf),
        "\r\n" => Some(LineEnding::CrLf),
        "\r" => Some(LineEnding::Cr),
        _ => None,
    }
}

/// Applies a saved line-ending style when it differs from the document.
fn apply_saved_line_ending(editor: &mut Editor, saved: Option<&str>) {
    if let Some(line_ending) = saved.and_then(parse_line_ending) {
        if editor.document().line_ending() != line_ending {
            editor.set_line_ending(line_ending);
        }
    }
}

/// Restores caret offset and scroll position recorded for a tab.
fn restore_view_state(tab: &mut Tab, entry: &SessionTab) {
    let len = tab.editor.document().len();
    let caret = entry.caret.min(len);
    let _ = tab.editor.set_caret(caret);
    let lines = tab.editor.document().line_count();
    tab.scroll_line = entry.scroll_line.min(lines.saturating_sub(1));
    tab.reveal_caret = false;
}

impl eframe::App for FerriteApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_window_close(ctx);
        self.handle_dropped_files(ctx);
        self.poll_instance_requests(ctx);
        self.poll_update_events(ctx);
        self.handle_explorer_shortcuts(ctx);
        self.sync_split_state();
        self.handle_shortcuts(ctx);
        self.check_external_changes();
        if self
            .tabs
            .iter()
            .any(|tab| tab.remote.is_none() && tab.disk_stamp.is_some())
        {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        self.refresh_match_cache();
        self.show_menu_bar(ctx);
        if self.config.show_toolbar {
            self.show_toolbar(ctx);
        }
        self.show_tab_bar(ctx);
        if self.explorer_search.poll() {
            self.explorer_selected_match = None;
            ctx.request_repaint();
        }
        if self.explorer_search.is_running() {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        self.poll_remote_tasks();
        if self.remote.is_busy() || self.remote.queued_jobs() > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        self.poll_run_console(ctx);
        self.show_status_bar(ctx);
        self.show_find_dialog(ctx);
        if self.config.show_workspace || self.config.show_remote_explorer {
            self.show_workspace_sidebar(ctx);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                if self.split_view.is_some() {
                    self.show_split_views(ui);
                } else {
                    self.show_editor_view(ui);
                }
            });
        self.focus_split_pane_from_memory(ctx);
        self.drain_tab_clipboard_events();
        self.show_clipboard_history_dialog(ctx);
        self.show_diff_window(ctx);
        self.show_palette_window(ctx);
        self.show_goto_window(ctx);
        self.show_preferences_window(ctx);
        self.show_update_window(ctx);
        self.show_ssh_window(ctx);
        self.show_info_windows(ctx);
        self.show_run_console(ctx);
        self.show_entry_dialog(ctx);
        self.show_action_confirm_dialog(ctx);
        self.show_confirm_dialog(ctx);
        self.show_external_change_dialog(ctx);
        self.show_save_conflict_dialog(ctx);
        self.autosave_tick(ctx);
        self.refresh_window_title();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_options_reflect_checkboxes() {
        let state = SearchState {
            case_sensitive: true,
            whole_word: true,
            mode: SearchMode::Regex,
            match_newline: true,
            ..SearchState::default()
        };
        let options = state.options();
        assert!(options.case_sensitive);
        assert!(options.whole_word);
        assert!(options.regex);
        assert!(!options.extended);
        assert!(options.match_newline);

        let extended = SearchState {
            mode: SearchMode::Extended,
            ..SearchState::default()
        };
        assert!(extended.options().extended);
        assert!(!extended.options().regex);
    }

    #[test]
    fn find_tab_and_mode_labels_cover_all_variants() {
        assert_eq!(FindTab::ALL.len(), 4);
        for tab in FindTab::ALL {
            assert!(!tab.label().is_empty());
        }
        assert_eq!(SearchMode::ALL.len(), 3);
        for mode in SearchMode::ALL {
            assert!(!mode.label().is_empty());
        }
    }

    #[test]
    fn history_keeps_recent_unique_entries() {
        let mut history = Vec::new();
        for index in 0..15 {
            push_history(&mut history, &format!("q{index}"));
        }
        assert_eq!(history.len(), MAX_HISTORY);
        assert_eq!(history[0], "q14");
        push_history(&mut history, "q5");
        assert_eq!(history[0], "q5");
        assert_eq!(history.iter().filter(|entry| *entry == "q5").count(), 1);
        push_history(&mut history, "");
        assert_eq!(history[0], "q5");
    }

    #[test]
    fn backup_names_are_stable_and_sanitized() {
        let mut tab = Tab::new(1, Editor::from_text("hello"), "a/b:c*?.json", "plain");
        let name = backup_file_name(&tab);
        assert!(name.ends_with(".bak"));
        assert!(!name.contains('/') && !name.contains(':') && !name.contains('*'));
        assert_eq!(name, backup_file_name(&tab));
        tab.editor.set_dirty(true);
        assert_eq!(name, backup_file_name(&tab));
        let other = Tab::new(2, Editor::from_text("x"), "a/b:c*?.json", "plain");
        // Same display name, different untitled identity? same title collides by
        // design; file-backed tabs with equal names differ by path hash.
        assert_eq!(backup_file_name(&other), name);
        let dir = std::env::temp_dir().join(format!("ferrite-bk-{}", std::process::id()));
        write_backup_file(&dir, "sample-1.bak", b"data").expect("write backup");
        assert_eq!(
            std::fs::read(dir.join("sample-1.bak")).expect("read"),
            b"data"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paged_document_backup_streams_identical_bytes() {
        let dir = std::env::temp_dir().join(format!("ferrite-bk-paged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let source = dir.join("source.txt");
        let body = "分页备份内容 line\n".repeat(2_000);
        std::fs::write(&source, body.as_bytes()).expect("write source");
        let doc = ferrite_core::Document::open_with_threshold(&source, 1).expect("paged open");
        assert!(!doc.is_pristine_mapped());
        write_backup_document(&dir, "paged.bak", &doc).expect("backup");
        assert_eq!(
            std::fs::read(dir.join("paged.bak")).expect("read backup"),
            body.as_bytes()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restored_untitled_backup_is_not_bound_to_bak_file() {
        let dir = std::env::temp_dir().join(format!("ferrite-restore-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create dir");
        let backup = dir.join("Untitled 1-fc7f4d19cb70d4ec.bak");
        std::fs::write(&backup, "lsaasd").expect("write backup");

        let mut editor = open_restored_backup(&backup, None).expect("restore untitled");
        assert_eq!(editor.document().path(), None);
        // Saving before choosing a destination must fail as an untitled
        // buffer rather than silently overwriting the backup file.
        assert!(editor.save().is_err());
        let target = dir.join("saved.txt");
        editor.save_as(&target).expect("save as");
        assert_eq!(
            std::fs::read_to_string(&target).expect("read saved"),
            "lsaasd"
        );
        assert_eq!(
            std::fs::read_to_string(&backup).expect("backup untouched"),
            "lsaasd"
        );

        // File-backed dirty buffers still get their original path restored.
        let original = dir.join("notes.txt");
        let bound = open_restored_backup(&backup, Some(&original)).expect("restore file");
        assert_eq!(bound.document().path(), Some(original.as_path()));

        assert_eq!(
            untitled_title_from_backup_name("Untitled 1-fc7f4d19cb70d4ec.bak").as_deref(),
            Some("Untitled 1")
        );
        assert_eq!(untitled_title_from_backup_name("notes.txt.bak"), None);
        assert_eq!(
            untitled_title_from_backup_name("Untitled 2-zzzzzzzzzzzzzzzz.bak"),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_name_validation_and_helpers() {
        assert_eq!(safe_backup_name("notes-123.bak"), Some("notes-123.bak"));
        assert_eq!(safe_backup_name("../evil.bak"), None);
        assert_eq!(safe_backup_name("sub/evil.bak"), None);
        assert_eq!(safe_backup_name(""), None);
        assert_eq!(untitled_number("Untitled 12"), Some(12));
        assert_eq!(untitled_number("notes.txt"), None);
        assert_eq!(parse_line_ending("\r\n"), Some(LineEnding::CrLf));
        assert_eq!(parse_line_ending("?"), None);
    }

    #[test]
    fn pending_close_defaults_are_stable() {
        let pending = PendingClose {
            queue: vec![1, 2],
            exit_after: true,
        };
        assert_eq!(pending.queue.len(), 2);
        assert!(pending.exit_after);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn reveal_path_strips_verbatim_prefix() {
        let dir = std::env::temp_dir().join(format!("ferrite-reveal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let file = dir.join("sample.txt");
        std::fs::write(&file, "x").expect("write file");
        let canonical = std::fs::canonicalize(&file).expect("canonicalize");
        let cleaned = strip_verbatim_prefix(canonical);
        assert!(!cleaned.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(
            cleaned.file_name(),
            Some(std::ffi::OsStr::new("sample.txt"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn explorer_select_arg_has_no_literal_quotes_or_verbatim_prefix() {
        let arg = explorer_select_arg(Path::new(
            r"\\?\D:\doc\sike\cwssp636 --仓库辅料领料-理由码.json",
        ));
        assert_eq!(
            arg,
            std::ffi::OsString::from(r"/select,D:\doc\sike\cwssp636 --仓库辅料领料-理由码.json")
        );
    }
}
