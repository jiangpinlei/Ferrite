//! Application state, command dispatch and the eframe `App` implementation.

use std::ops::Range;
use std::path::{Path, PathBuf};

use eframe::egui::{self, ViewportCommand};
use ferrite_config::{config_path, user_plugins_dir, AppConfig, DEFAULT_FONT_SIZE};
use ferrite_core::{Editor, Encoding, LineEnding, SearchOptions};
use ferrite_plugin::{discover_asset_packs, AssetPack, PluginContext, PluginHost};
use ferrite_syntax::{FoldStyle, LanguageRegistry};
use ferrite_text_tools::TextToolsPlugin;

use crate::commands;
use crate::find_files::FileHit;
use crate::fonts;
use crate::tabs::Tab;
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
    pub(crate) find_files: FindFilesState,
    pub(crate) match_cache: MatchCache,
    pub(crate) drag_anchor: Option<usize>,
    /// Fixed corner of an in-progress column-selection drag.
    pub(crate) drag_column: Option<crate::column::ColumnPoint>,
    /// Whether dragging in the text area creates rectangular selections.
    pub(crate) column_mode: bool,
    pub(crate) pending_close: Option<PendingClose>,
    pub(crate) confirm_tab: Option<u64>,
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
            palette,
            search: SearchState::default(),
            palette_state: PaletteState::default(),
            goto: GotoState::default(),
            show_about: false,
            show_plugins: false,
            show_shortcuts: false,
            show_preferences: false,
            prefs_tab: PrefTab::General,
            fullscreen: false,
            workspace,
            find_files: FindFilesState::default(),
            match_cache: MatchCache::default(),
            drag_anchor: None,
            drag_column: None,
            column_mode: false,
            pending_close: None,
            confirm_tab: None,
            allow_exit: false,
            status_message: String::new(),
            focus_editor: true,
            window_title: String::new(),
            startup_notes,
        };

        for path in initial_files {
            app.open_file(path);
        }
        if app.tabs.is_empty() && initial_files.is_empty() && app.config.restore_session {
            let recent = app.config.recent_files.clone();
            for path in recent.into_iter().take(8) {
                if path.is_file() {
                    app.open_file(&path);
                }
            }
        }
        if app.tabs.is_empty() {
            app.new_tab();
        }
        if !initial_files.is_empty() && !app.tabs.is_empty() {
            app.active = 0;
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
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.editor.document().path() == Some(path))
        {
            self.active = index;
            self.note_tab_switch();
            return;
        }
        match Editor::open(path) {
            Ok(mut editor) => {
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
                self.tabs.push(Tab::new(id, editor, name, language_id));
                self.active = self.tabs.len().saturating_sub(1);
                self.note_tab_switch();
                self.config.remember_recent(path);
                self.save_config();
                let language_name = self
                    .active_tab()
                    .and_then(|tab| self.registry.find(&tab.language_id))
                    .map(|language| language.name().to_owned())
                    .unwrap_or_else(|| "纯文本".to_owned());
                self.status_message = format!("已打开 {} · {language_name}", path.display());
                self.focus_editor = true;
            }
            Err(err) => {
                self.status_message =
                    format!("打开 {} 失败：{}（{}）", path.display(), err, err.code());
            }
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

    fn detect_language(&self, path: &Path) -> String {
        self.registry
            .detect(path)
            .map(|language| language.id().to_owned())
            .unwrap_or_else(|| "plain".to_owned())
    }

    /// Re-detects the language of the active tab from its file extension.
    pub(crate) fn auto_detect_language(&mut self) {
        let detected = self
            .active_tab()
            .and_then(|tab| tab.editor.document().path().map(Path::to_path_buf))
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
        if tab.language_id == language_id {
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
    fn remove_tab_at(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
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
    }

    pub(crate) fn note_tab_switch(&mut self) {
        self.match_cache.key = None;
        self.focus_editor = true;
        self.refresh_window_title();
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
                .is_some_and(|tab| tab.editor.is_dirty());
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
        if self.tabs[index].editor.is_dirty() {
            self.status_message = "文件有未保存的更改，已取消重新加载".to_owned();
            return;
        }
        let Some(path) = self.tabs[index]
            .editor
            .document()
            .path()
            .map(Path::to_path_buf)
        else {
            self.status_message = "当前标签页尚未保存到磁盘".to_owned();
            return;
        };
        match Editor::open(&path) {
            Ok(mut editor) => {
                let id = self.tabs[index].id;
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
                self.tabs[index] = Tab::new(id, editor, name, language_id);
                self.match_cache.key = None;
                self.focus_editor = true;
                self.status_message = format!("已从磁盘重新加载 {}", path.display());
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
        self.config.workspace_folder = Some(folder.clone());
        self.config.show_workspace = true;
        self.save_config();
        self.status_message = format!("已打开文件夹 {}", folder.display());
    }

    /// Removes the folder from the workspace sidebar.
    pub(crate) fn close_workspace_folder(&mut self) {
        self.workspace.set_folder(None);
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
        let Some(index) = self.tab_index(id) else {
            return false;
        };
        let existing_path = self.tabs[index]
            .editor
            .document()
            .path()
            .map(Path::to_path_buf);
        let needs_dialog = force_dialog || existing_path.is_none();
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
                if let Some(name) = target.file_name() {
                    self.tabs[index].display_name = name.to_string_lossy().into_owned();
                }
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
                self.ctx.copy_text(text);
            }
            return;
        }
        if let Some(text) = tab.editor.selected_text() {
            if !text.is_empty() {
                self.ctx.copy_text(text);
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
            self.ctx.copy_text(text);
            return;
        }
        let Some(text) = tab.editor.selected_text() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.ctx.copy_text(text);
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
                .and_then(|tab| tab.editor.document().path())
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
        self.config.show_workspace = !self.config.show_workspace;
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
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.editor.document().path() == Some(path) && !tab.editor.is_dirty())
        else {
            return;
        };
        let Ok(mut editor) = Editor::open(path) else {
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
        if tab.editor.document().path() != Some(hit.path.as_path()) {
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
    pub(crate) fn request_exit(&mut self) {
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
                    self.save_config();
                    self.allow_exit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                return;
            };
            let Some(index) = self.tab_index(id) else {
                if let Some(pending) = self.pending_close.as_mut() {
                    pending.queue.remove(0);
                }
                continue;
            };
            if self.tabs[index].editor.is_dirty() {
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

    /// Intercepts the window close request when tabs have unsaved changes.
    fn poll_window_close(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if !close_requested || self.allow_exit || self.pending_close.is_some() {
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
            "edit.cut" | "edit.copy" => self.active_tab().is_some_and(|tab| {
                tab.column.is_some_and(|column| !column.is_empty())
                    || !tab.editor.selection().is_empty()
            }),
            "file.save"
            | "file.save_as"
            | "file.close_tab"
            | "edit.paste"
            | "edit.select_all"
            | "edit.find"
            | "edit.replace"
            | "edit.goto_line"
            | "edit.fold_toggle"
            | "edit.fold_all"
            | "edit.unfold_all"
            | "edit.format_document"
            | "edit.minify_document" => self.active_tab().is_some(),
            _ => true,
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
        let editor_focused = ctx.memory(|m| m.has_focus(crate::view::editor_view_id()));
        let mut command: Option<&'static str> = None;
        let mut find_direction: Option<bool> = None;
        ctx.input_mut(|input| {
            use egui::{Key, Modifiers};
            let command_mod = Modifiers::COMMAND;
            let command_shift = Modifiers::COMMAND | Modifiers::SHIFT;
            let command_alt = Modifiers::COMMAND | Modifiers::ALT;
            // More specific shortcuts must be tested first because extra Shift
            // is ignored when matching.
            if input.consume_key(command_shift, Key::Z) {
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
            } else if input.consume_key(command_shift, Key::P) {
                command = Some("edit.command_palette");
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
            } else if input.consume_key(Modifiers::NONE, Key::F2) {
                command = Some("bookmark.next");
            } else if input.consume_key(Modifiers::NONE, Key::F11) {
                command = Some("view.fullscreen");
            } else if input.consume_key(command_mod, Key::Z) {
                command = Some("edit.undo");
            } else if input.consume_key(command_mod, Key::Y) {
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
            .and_then(|tab| tab.editor.document().path().map(Path::to_path_buf))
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

impl eframe::App for FerriteApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_window_close(ctx);
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);
        self.refresh_match_cache();
        self.show_menu_bar(ctx);
        if self.config.show_toolbar {
            self.show_toolbar(ctx);
        }
        self.show_tab_bar(ctx);
        self.show_status_bar(ctx);
        self.show_find_dialog(ctx);
        if self.config.show_workspace {
            self.show_workspace_sidebar(ctx);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| self.show_editor_view(ui));
        self.show_palette_window(ctx);
        self.show_goto_window(ctx);
        self.show_preferences_window(ctx);
        self.show_info_windows(ctx);
        self.show_confirm_dialog(ctx);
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
    fn pending_close_defaults_are_stable() {
        let pending = PendingClose {
            queue: vec![1, 2],
            exit_after: true,
        };
        assert_eq!(pending.queue.len(), 2);
        assert!(pending.exit_after);
    }
}
