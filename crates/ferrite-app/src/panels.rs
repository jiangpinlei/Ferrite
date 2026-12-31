//! Menu bar, toolbar, tab bar, status bar, panels and floating windows.

use std::ops::Range;
use std::path::Path;

use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CursorIcon, FontId, Key, Layout, Modifiers, Pos2,
    Rect, RichText, Sense, Stroke, TextEdit,
};
use ferrite_core::{Encoding, LineEnding};

use crate::app::{
    ConfirmDialog, DiffKind, EntryDialogKind, EntryTarget, FerriteApp, FindTab, PrefTab, SearchHit,
    SearchMode,
};
use crate::commands;
use crate::find_files::make_preview;
use crate::icons::{paint_check_mark, paint_icon, paint_icon_tinted, Icon};
use crate::theme::{panel_frame, Palette};

/// Shortcut reference shown in the help window.
const SHORTCUTS: &[(&str, &str)] = &[
    ("新建文件 / 打开文件 / 保存", "Ctrl+N / Ctrl+O / Ctrl+S"),
    ("另存为 / 全部保存", "Ctrl+Shift+S / 文件菜单"),
    ("关闭标签页", "Ctrl+W"),
    ("重新加载", "Ctrl+R"),
    ("运行当前文件（HTML 浏览器 / 脚本工作控制台）", "F5"),
    ("撤销 / 重做", "Ctrl+Z / Ctrl+Y 或 Ctrl+Shift+Z"),
    ("剪切 / 复制 / 粘贴", "Ctrl+X / Ctrl+C / Ctrl+V"),
    ("全选", "Ctrl+A"),
    ("按词删除", "Ctrl+Backspace / Ctrl+Delete"),
    ("查找 / 替换", "Ctrl+F / Ctrl+H"),
    ("查找下一个 / 上一个", "F3 / Shift+F3"),
    ("在文件中查找", "Ctrl+Shift+F"),
    ("跳转到行", "Ctrl+G"),
    ("命令面板", "Ctrl+Shift+P"),
    ("复制当前行 / 删除当前行", "Ctrl+D / Ctrl+Shift+L"),
    ("合并所选行", "Ctrl+J"),
    ("选中下一处相同文本（多光标）", "Ctrl+Shift+D"),
    ("跳转到匹配括号", "Ctrl+B"),
    ("剪贴板历史", "Ctrl+Shift+V"),
    ("上移 / 下移行", "Ctrl+Shift+↑ / Ctrl+Shift+↓"),
    ("切换行注释", "Ctrl+/"),
    ("折叠 / 展开当前块", "Ctrl+Shift+[ 或行号右侧折叠槽"),
    (
        "全部折叠 / 全部展开",
        "Ctrl+Alt+[ / Ctrl+Alt+]（或工具栏图标）",
    ),
    (
        "格式化 / 压缩文档",
        "Ctrl+Alt+F / Ctrl+Alt+M（或工具栏图标）",
    ),
    ("转换为大写 / 小写", "Ctrl+Shift+U / Ctrl+U"),
    ("切换书签 / 上一下书签", "Ctrl+F2 / F2、Shift+F2"),
    ("列选择（矩形）", "Alt+拖动 或 开启列模式后拖动"),
    ("调整列选区 / 退出", "列模式下方向键 · Esc"),
    ("放大 / 缩小 / 重置字号", "Ctrl+= / Ctrl+- / Ctrl+0"),
    ("缩进 / 反缩进", "Tab / Shift+Tab"),
    ("切换标签页", "Ctrl+Tab / Ctrl+Shift+Tab"),
    ("全屏", "F11"),
    ("按词移动 / 按页移动", "Ctrl+←/→ · PageUp/PageDown"),
    ("按行选择 / 按词选择", "点击行号栏 / 双击文本"),
];

/// All selectable text encodings, in status-bar order.
const ENCODINGS: [Encoding; 9] = [
    Encoding::Utf8,
    Encoding::Utf8Bom,
    Encoding::Utf16Le,
    Encoding::Utf16Be,
    Encoding::Gb18030,
    Encoding::Big5,
    Encoding::ShiftJis,
    Encoding::EucKr,
    Encoding::Windows1252,
];

/// All selectable line endings, in status-bar order.
const LINE_ENDINGS: [LineEnding; 3] = [LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr];

/// Builds a one-line preview of a clipboard entry for the history panel.
fn clipboard_preview(text: &str) -> String {
    let flattened = text
        .replace("\r\n", " ⏎ ")
        .replace(['\n', '\r'], " ⏎ ")
        .replace('\t', "    ");
    let mut preview: String = flattened.chars().take(90).collect();
    if flattened.chars().count() > 90 {
        preview.push('…');
    }
    if preview.is_empty() {
        "（空白）".to_owned()
    } else {
        preview
    }
}

/// Toolbar entries: `(icon, command id, tooltip, toggle state)`.
const TOOLBAR: &[(Icon, &str, &str, ToolbarState)] = &[
    (Icon::New, "file.new", "新建 (Ctrl+N)", ToolbarState::Plain),
    (
        Icon::Open,
        "file.open",
        "打开文件 (Ctrl+O)",
        ToolbarState::Plain,
    ),
    (
        Icon::Folder,
        "file.open_folder",
        "打开文件夹",
        ToolbarState::Plain,
    ),
    (
        Icon::Save,
        "file.save",
        "保存 (Ctrl+S)",
        ToolbarState::Plain,
    ),
    (
        Icon::SaveAll,
        "file.save_all",
        "全部保存",
        ToolbarState::Plain,
    ),
    (
        Icon::Play,
        "file.run",
        "运行当前文件 (F5；HTML 打开浏览器，脚本在工作控制台运行)",
        ToolbarState::Plain,
    ),
    (Icon::Cut, "edit.cut", "剪切 (Ctrl+X)", ToolbarState::Plain),
    (
        Icon::Copy,
        "edit.copy",
        "复制 (Ctrl+C)",
        ToolbarState::Plain,
    ),
    (
        Icon::Paste,
        "edit.paste",
        "粘贴 (Ctrl+V)",
        ToolbarState::Plain,
    ),
    (
        Icon::Undo,
        "edit.undo",
        "撤销 (Ctrl+Z)",
        ToolbarState::Plain,
    ),
    (
        Icon::Redo,
        "edit.redo",
        "重做 (Ctrl+Y)",
        ToolbarState::Plain,
    ),
    (
        Icon::Find,
        "edit.find",
        "查找 (Ctrl+F)",
        ToolbarState::Plain,
    ),
    (
        Icon::Replace,
        "edit.replace",
        "替换 (Ctrl+H)",
        ToolbarState::Plain,
    ),
    (
        Icon::FoldAll,
        "edit.fold_all",
        "全部折叠 (Ctrl+Alt+[)",
        ToolbarState::Plain,
    ),
    (
        Icon::UnfoldAll,
        "edit.unfold_all",
        "全部展开 (Ctrl+Alt+])",
        ToolbarState::Plain,
    ),
    (
        Icon::Format,
        "edit.format_document",
        "格式化文档 (Ctrl+Alt+F，支持 JSON/JSONC/JSON5/JSONL、SQL、XML/HTML)",
        ToolbarState::Plain,
    ),
    (
        Icon::Minify,
        "edit.minify_document",
        "压缩文档 (Ctrl+Alt+M，支持 JSON 与 SQL 等)",
        ToolbarState::Plain,
    ),
    (
        Icon::Wrap,
        "view.toggle_word_wrap",
        "自动换行",
        ToolbarState::WordWrap,
    ),
    (
        Icon::Whitespace,
        "view.toggle_whitespace",
        "显示空白字符",
        ToolbarState::Whitespace,
    ),
    (
        Icon::ColumnMode,
        "edit.toggle_column_mode",
        "列模式（矩形选择，等同 Alt+拖动）",
        ToolbarState::ColumnMode,
    ),
    (
        Icon::Bookmark,
        "bookmark.toggle",
        "切换书签 (Ctrl+F2)",
        ToolbarState::Plain,
    ),
    (
        Icon::ZoomOut,
        "view.zoom_out",
        "缩小字号 (Ctrl+-)",
        ToolbarState::Plain,
    ),
    (
        Icon::ZoomIn,
        "view.zoom_in",
        "放大字号 (Ctrl+=)",
        ToolbarState::Plain,
    ),
    (
        Icon::Sidebar,
        "view.toggle_workspace",
        "文件夹侧栏",
        ToolbarState::Workspace,
    ),
    (
        Icon::Theme,
        "view.toggle_theme",
        "切换深浅主题",
        ToolbarState::Plain,
    ),
    (
        Icon::Settings,
        "settings.preferences",
        "首选项",
        ToolbarState::Plain,
    ),
    (
        Icon::Command,
        "edit.command_palette",
        "命令面板 (Ctrl+Shift+P)",
        ToolbarState::Plain,
    ),
    (
        Icon::Fullscreen,
        "view.fullscreen",
        "全屏 (F11)",
        ToolbarState::Plain,
    ),
];

/// How a toolbar button reflects configuration state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolbarState {
    /// Ordinary push button.
    Plain,
    /// Highlighted while word wrap is enabled.
    WordWrap,
    /// Highlighted while whitespace markers are shown.
    Whitespace,
    /// Highlighted while column selection mode is enabled.
    ColumnMode,
    /// Highlighted while the workspace sidebar is shown.
    Workspace,
}

/// Status-bar actions applied after the panel closure releases its borrows.
#[derive(Debug, Default)]
struct StatusActions {
    encoding: Option<Encoding>,
    line_ending: Option<LineEnding>,
    language: Option<String>,
    auto_language: bool,
    toggle_word_wrap: bool,
    toggle_whitespace: bool,
    toggle_column_mode: bool,
    toggle_markdown_rich: bool,
}

/// Font size used across the compact status bar and flat chips.
const STATUS_FONT_SIZE: f32 = 11.0;

/// Font size of labels inside drop-down menus.
const MENU_FONT_SIZE: f32 = 12.5;

/// Height of one drop-down menu row.
const MENU_ROW_HEIGHT: f32 = 22.0;

/// Horizontal padding before the leading icon column.
const MENU_ROW_PAD: f32 = 5.0;

/// Width of the leading icon (or check mark) column.
const MENU_ICON_COLUMN: f32 = 20.0;

/// Gap between the icon column and the label.
const MENU_LABEL_GAP: f32 = 4.0;

/// Size of the vector icon painted in a menu row.
const MENU_ICON_SIZE: f32 = 14.0;

/// Width reserved for the trailing check mark of toggle entries.
const MENU_CHECK_COLUMN: f32 = 12.0;

/// Gap between the label and the trailing check mark.
const MENU_CHECK_GAP: f32 = 10.0;

/// Gap between a row label and its trailing shortcut or check mark.
const MENU_TRAILING_GAP: f32 = 12.0;

/// Horizontal padding after the trailing shortcut.
const MENU_ROW_RIGHT_PAD: f32 = 8.0;

/// Total width of the custom editor context menu, frame padding included.
const EDITOR_MENU_WIDTH: f32 = 236.0;

/// Total width of an editor context submenu, frame padding included.
const EDITOR_SUBMENU_WIDTH: f32 = 224.0;

/// Horizontal frame padding around popup menu rows (left + right).
const MENU_FRAME_PAD_X: f32 = 8.0;

/// Vertical frame padding around popup menu rows (top + bottom).
const MENU_FRAME_PAD_Y: f32 = 8.0;

/// Height reserved for a separator inside a popup menu.
const MENU_SEPARATOR_HEIGHT: f32 = 9.0;

/// Delay before switching or closing a submenu while hovering elsewhere.
const SUBMENU_SWITCH_DELAY: f64 = 0.15;

/// Seconds a submenu stays open after the pointer leaves both menus.
const SUBMENU_CLOSE_DELAY: f64 = 0.25;

/// Maximum number of matches kept in a find result list.
const MAX_LISTED_HITS: usize = 2000;

/// Width of the floating find/replace dialog's content.
const FIND_DIALOG_WIDTH: f32 = 560.0;

/// Width of the query and replacement text fields inside the find dialog.
const FIND_FIELD_WIDTH: f32 = 440.0;

/// Maximum height of the result list inside the find dialog.
const FIND_RESULTS_HEIGHT: f32 = 170.0;

impl FerriteApp {
    // ------------------------------------------------------------------
    // Shared widgets
    // ------------------------------------------------------------------

    /// Paints a compact square icon button and returns its interaction response.
    fn icon_button(
        ui: &mut egui::Ui,
        palette: &Palette,
        icon: Icon,
        tooltip: &str,
        selected: bool,
        enabled: bool,
    ) -> egui::Response {
        let size = vec2(22.0, 22.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let hovered = enabled && response.hovered();
        let painter = ui.painter();
        if selected && enabled {
            painter.rect_filled(rect, 4.0, palette.accent_alpha(42));
        } else if hovered {
            painter.rect_filled(rect, 4.0, palette.hover_bg);
        }
        let color = if selected || hovered {
            palette.fg
        } else {
            palette.tab_inactive_fg
        };
        let icon_rect = Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
        if enabled {
            paint_icon_tinted(painter, icon_rect, icon, color, palette.toolbar_bg);
        } else {
            paint_icon(painter, icon_rect, icon, palette.gutter_fg);
        }
        if selected && enabled {
            let y = rect.bottom() - 0.75;
            painter.line_segment(
                [pos2(rect.left() + 5.0, y), pos2(rect.right() - 5.0, y)],
                Stroke::new(2.0_f32, palette.accent),
            );
        }
        response.on_hover_text(tooltip)
    }

    fn toolbar_selected(&self, state: ToolbarState) -> bool {
        match state {
            ToolbarState::Plain => false,
            ToolbarState::WordWrap => self.config.word_wrap,
            ToolbarState::Whitespace => self.config.show_whitespace,
            ToolbarState::ColumnMode => self.column_mode,
            ToolbarState::Workspace => self.config.show_workspace,
        }
    }

    // ------------------------------------------------------------------
    // Menu bar
    // ------------------------------------------------------------------

    /// Draws the application menu bar.
    pub(crate) fn show_menu_bar(&mut self, ctx: &egui::Context) {
        handle_recent_popup_press(ctx, self);
        let fill = self.palette.chrome_bg;
        egui::TopBottomPanel::top("ferrite_menu_bar")
            .frame(panel_frame(fill, 7.0, 0.0))
            .show(ctx, |ui| {
                ui.spacing_mut().interact_size.y = 20.0;
                egui::menu::bar(ui, |ui| {
                    self.file_menu(ui);
                    self.edit_menu(ui);
                    self.search_menu(ui);
                    self.view_menu(ui);
                    self.encoding_menu(ui);
                    self.language_menu(ui);
                    self.plugin_menu(ui);
                    ui.menu_button("设置", |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        menu_command(ui, self, "settings.preferences");
                    });
                    ui.menu_button("帮助", |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        menu_command(ui, self, "help.shortcuts");
                        menu_command(ui, self, "help.check_update");
                        menu_command(ui, self, "help.about");
                    });
                });
            });
    }

    fn file_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("文件", |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            menu_command(ui, self, "file.new");
            menu_command(ui, self, "file.open");
            menu_command(ui, self, "file.open_folder");
            menu_command(ui, self, "file.open_ssh");
            menu_command(ui, self, "file.reload");
            menu_command(ui, self, "file.reopen_closed");
            menu_command(ui, self, "file.run");
            menu_command(ui, self, "file.compare_with_disk");
            menu_command(ui, self, "file.repair_associations");
            menu_command(ui, self, "file.default_apps_settings");
            ui.separator();
            menu_command(ui, self, "file.save");
            menu_command(ui, self, "file.save_as");
            menu_command(ui, self, "file.save_all");
            ui.separator();
            recent_submenu(ui, self);
            ui.separator();
            menu_command(ui, self, "file.close_tab");
            menu_command(ui, self, "file.close_left");
            menu_command(ui, self, "file.close_right");
            menu_command(ui, self, "file.close_others");
            menu_command(ui, self, "file.close_all");
            menu_command(ui, self, "file.open_containing_folder");
            ui.separator();
            menu_command(ui, self, "file.exit");
        });
    }

    fn edit_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("编辑", |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            menu_command(ui, self, "edit.undo");
            menu_command(ui, self, "edit.redo");
            ui.separator();
            menu_command(ui, self, "edit.cut");
            menu_command(ui, self, "edit.copy");
            menu_command(ui, self, "edit.paste");
            menu_command(ui, self, "edit.delete");
            menu_command(ui, self, "edit.clipboard_history");
            menu_command(ui, self, "edit.select_all");
            menu_toggle(ui, self, "edit.toggle_column_mode", self.column_mode);
            menu_command(ui, self, "edit.select_next_occurrence");
            menu_command(ui, self, "edit.match_bracket");
            ui.separator();
            menu_command(ui, self, "edit.duplicate_line");
            menu_command(ui, self, "edit.delete_line");
            menu_command(ui, self, "edit.move_line_up");
            menu_command(ui, self, "edit.move_line_down");
            menu_command(ui, self, "edit.join_lines");
            menu_command(ui, self, "edit.remove_duplicate_lines");
            menu_command(ui, self, "edit.toggle_comment");
            ui.separator();
            menu_command(ui, self, "edit.indent");
            menu_command(ui, self, "edit.unindent");
            menu_command(ui, self, "edit.indent_to_spaces");
            menu_command(ui, self, "edit.indent_to_tabs");
            menu_command(ui, self, "edit.upper_case");
            menu_command(ui, self, "edit.lower_case");
            menu_command(ui, self, "edit.invert_case");
            menu_command(ui, self, "edit.proper_case");
            menu_command(ui, self, "edit.trim_trailing_whitespace");
            menu_command(ui, self, "edit.trim_leading_whitespace");
            menu_command(ui, self, "edit.sort_lines_asc");
            menu_command(ui, self, "edit.sort_lines_desc");
            menu_command(ui, self, "edit.sort_lines_ci_asc");
            menu_command(ui, self, "edit.sort_lines_ci_desc");
            ui.separator();
            menu_command(ui, self, "edit.fold_toggle");
            menu_command(ui, self, "edit.fold_all");
            menu_command(ui, self, "edit.unfold_all");
            ui.separator();
            menu_command(ui, self, "edit.format_document");
            menu_command(ui, self, "edit.minify_document");
            ui.separator();
            menu_command(ui, self, "edit.command_palette");
        });
    }

    fn search_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("搜索", |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            menu_command(ui, self, "edit.find");
            menu_command(ui, self, "edit.replace");
            menu_command(ui, self, "search.find_next");
            menu_command(ui, self, "search.find_prev");
            menu_command(ui, self, "search.find_in_files");
            menu_command(ui, self, "search.count");
            menu_command(ui, self, "search.mark_all");
            menu_command(ui, self, "search.clear_marks");
            ui.separator();
            let bookmark_on = self
                .active_tab()
                .is_some_and(|tab| tab.is_bookmarked(tab.editor.caret_line_col().0));
            menu_toggle(ui, self, "bookmark.toggle", bookmark_on);
            menu_command(ui, self, "bookmark.next");
            menu_command(ui, self, "bookmark.previous");
            menu_command(ui, self, "bookmark.clear");
            ui.separator();
            menu_command(ui, self, "edit.goto_line");
        });
    }

    fn view_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("视图", |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            menu_toggle(
                ui,
                self,
                "view.toggle_line_numbers",
                self.config.show_line_numbers,
            );
            menu_toggle(ui, self, "view.toggle_word_wrap", self.config.word_wrap);
            menu_toggle(
                ui,
                self,
                "view.toggle_whitespace",
                self.config.show_whitespace,
            );
            menu_toggle(ui, self, "edit.toggle_column_mode", self.column_mode);
            menu_toggle(
                ui,
                self,
                "view.toggle_highlight",
                self.config.syntax_highlighting,
            );
            menu_toggle(
                ui,
                self,
                "view.toggle_current_line",
                self.config.highlight_current_line,
            );
            menu_toggle(
                ui,
                self,
                "view.toggle_indent_guides",
                self.config.show_indent_guides,
            );
            menu_toggle(
                ui,
                self,
                "view.toggle_markdown_rich",
                self.config.markdown_rich,
            );
            ui.separator();
            menu_toggle(ui, self, "view.toggle_toolbar", self.config.show_toolbar);
            menu_toggle(
                ui,
                self,
                "view.toggle_workspace",
                self.config.show_workspace || self.config.show_remote_explorer,
            );
            menu_toggle(ui, self, "view.split_toggle", self.split_view.is_some());
            ui.separator();
            let palette = self.palette;
            let binary_mode = self
                .active_tab()
                .and_then(|tab| tab.binary.as_ref().map(|binary| binary.mode));
            let binary_tab = binary_mode.is_some();
            if menu_action(
                ui,
                &palette,
                Some(Icon::File),
                "十六进制视图 (Hex)",
                binary_mode != Some(crate::binary_view::BinaryMode::Hex),
            )
            .clicked()
            {
                ui.close_menu();
                self.switch_active_to_binary_mode(crate::binary_view::BinaryMode::Hex);
            }
            if menu_action(
                ui,
                &palette,
                Some(Icon::File),
                "二进制视图 (Bits)",
                binary_mode != Some(crate::binary_view::BinaryMode::Binary),
            )
            .clicked()
            {
                ui.close_menu();
                self.switch_active_to_binary_mode(crate::binary_view::BinaryMode::Binary);
            }
            if menu_action(ui, &palette, Some(Icon::Info), "切换回文本视图", binary_tab).clicked()
            {
                ui.close_menu();
                self.switch_active_to_text_mode();
            }
            ui.separator();
            menu_command(ui, self, "view.zoom_in");
            menu_command(ui, self, "view.zoom_out");
            menu_command(ui, self, "view.zoom_reset");
            ui.separator();
            menu_command(ui, self, "view.toggle_theme");
            menu_command(ui, self, "view.fullscreen");
        });
    }

    fn encoding_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("编码", |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let palette = self.palette;
            let has_tab = self.active_tab().is_some_and(|tab| tab.binary.is_none());
            let (current_encoding, current_eol) = match self.active_tab() {
                Some(tab) if tab.binary.is_none() => (
                    Some(tab.editor.document().encoding()),
                    Some(tab.editor.document().line_ending()),
                ),
                _ => (None, None),
            };
            for encoding in ENCODINGS {
                let selected = current_encoding == Some(encoding);
                if menu_choice(ui, &palette, encoding.label(), selected, has_tab).clicked() {
                    ui.close_menu();
                    if let Some(command) = encoding_command(encoding) {
                        self.run_command(command);
                    }
                }
            }
            ui.separator();
            for line_ending in LINE_ENDINGS {
                let selected = current_eol == Some(line_ending);
                if menu_choice(
                    ui,
                    &palette,
                    line_ending_label(line_ending),
                    selected,
                    has_tab,
                )
                .clicked()
                {
                    ui.close_menu();
                    self.set_active_line_ending(line_ending);
                }
            }
            ui.separator();
            if menu_action(
                ui,
                &palette,
                Some(Icon::Delete),
                "删除所有回车符 \\r（CRLF → LF）",
                has_tab,
            )
            .clicked()
            {
                ui.close_menu();
                self.remove_carriage_returns();
            }
        });
    }

    fn language_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("语言", |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let palette = self.palette;
            let current = self
                .active_tab()
                .map(|tab| tab.language_id.clone())
                .unwrap_or_default();
            if menu_action(ui, &palette, Some(Icon::Refresh), "按扩展名自动检测", true).clicked()
            {
                ui.close_menu();
                self.auto_detect_language();
            }
            ui.separator();
            let languages: Vec<(String, String)> = self
                .registry
                .languages()
                .iter()
                .map(|language| (language.id().to_owned(), language.name().to_owned()))
                .collect();
            for (id, name) in languages {
                if menu_choice(ui, &palette, &name, current == id, true).clicked() {
                    ui.close_menu();
                    self.set_active_language(&id);
                }
            }
        });
    }

    fn plugin_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("插件", |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let palette = self.palette;
            let entries: Vec<(String, String, Option<String>)> = self
                .host
                .registry()
                .iter()
                .map(|command| {
                    (
                        command.id().to_owned(),
                        command.title().to_owned(),
                        command.shortcut().map(str::to_owned),
                    )
                })
                .collect();
            for (id, title, shortcut) in entries {
                let enabled = self.command_enabled(&id);
                let response = menu_row(
                    ui,
                    &palette,
                    MenuRow {
                        label: &title,
                        shortcut: shortcut.as_deref(),
                        leading: MenuLeading::Icon(Icon::Plugin),
                        checked: None,
                        enabled,
                    },
                );
                if enabled && response.clicked() {
                    ui.close_menu();
                    self.run_command(&id);
                }
            }
            if !self.host.errors().is_empty() || !self.host.manifests().is_empty() {
                ui.separator();
            }
            menu_command(ui, self, "plugins.manager");
        });
    }

    // ------------------------------------------------------------------
    // Toolbar
    // ------------------------------------------------------------------

    /// Draws the flat icon toolbar.
    pub(crate) fn show_toolbar(&mut self, ctx: &egui::Context) {
        let fill = self.palette.toolbar_bg;
        let palette = self.palette;
        egui::TopBottomPanel::top("ferrite_toolbar")
            .frame(panel_frame(fill, 5.0, 2.0))
            .show(ctx, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("ferrite_toolbar_scroll")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = vec2(1.0, 0.0);
                            for (index, &(icon, id, tooltip, state)) in TOOLBAR.iter().enumerate() {
                                if matches!(index, 6 | 9 | 11 | 13 | 15 | 17 | 21 | 23) {
                                    toolbar_separator(ui, &palette);
                                }
                                let selected = self.toolbar_selected(state);
                                let enabled = self.command_enabled(id);
                                let response = Self::icon_button(
                                    ui, &palette, icon, tooltip, selected, enabled,
                                );
                                if response.clicked() && enabled {
                                    self.run_command(id);
                                }
                            }
                        });
                    });
            });
    }

    // ------------------------------------------------------------------
    // Tab bar
    // ------------------------------------------------------------------

    /// Draws the custom tab strip with dirty markers, close buttons and a
    /// per-tab context menu.
    pub(crate) fn show_tab_bar(&mut self, ctx: &egui::Context) {
        let fill = self.palette.chrome_bg;
        let palette = self.palette;
        let mut activate: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut context_action: Option<TabMenuAction> = None;
        let mut create = false;
        egui::TopBottomPanel::top("ferrite_tab_bar")
            .frame(panel_frame(fill, 6.0, 0.0))
            .show(ctx, |ui| {
                let panel_width = ui.available_width();
                // Shrink tabs evenly when many files are open so every tab
                // stays visible without an intrusive horizontal scrollbar.
                let count = self.tabs.len().max(1) as f32;
                // Leave room for the "+" button and 3px gaps between tabs.
                let budget = panel_width - 29.0 - 3.0 * (count - 1.0);
                let max_tab_width = (budget / count).clamp(64.0, 260.0);
                egui::ScrollArea::horizontal()
                    .id_salt("ferrite_tab_scroll")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
                            for (index, tab) in self.tabs.iter().enumerate() {
                                let active = index == self.active;
                                let hover_text = tab
                                    .remote
                                    .as_ref()
                                    .map(|target| target.label())
                                    .or_else(|| {
                                        tab.editor
                                            .document()
                                            .path()
                                            .map(|path| path.display().to_string())
                                    })
                                    .unwrap_or_else(|| tab.display_name.clone());
                                let (response, close_rect) =
                                    draw_tab(ui, &palette, tab, active, index > 0, max_tab_width);
                                let response = response.on_hover_text(hover_text);
                                response.context_menu(|ui| {
                                    let max_height =
                                        (ui.ctx().screen_rect().height() - 80.0).max(220.0);
                                    egui::ScrollArea::vertical()
                                        .max_height(max_height)
                                        .auto_shrink([true, true])
                                        .show(ui, |ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            let has_path = tab.file_path().is_some();
                                            let mut menu = ContextMenuBuilder::new(
                                                ui,
                                                &palette,
                                                &mut context_action,
                                            );
                                            menu.row(
                                                Icon::Save,
                                                "保存",
                                                Some("Ctrl+S"),
                                                true,
                                                TabMenuAction::Save(index),
                                            );
                                            menu.row(
                                                Icon::Save,
                                                "另存为…",
                                                Some("Ctrl+Shift+S"),
                                                true,
                                                TabMenuAction::SaveAs(index),
                                            );
                                            menu.row(
                                                Icon::Refresh,
                                                "从磁盘重新加载",
                                                Some("Ctrl+R"),
                                                has_path,
                                                TabMenuAction::Reload(index),
                                            );
                                            menu.ui.separator();
                                            menu.row(
                                                Icon::Close,
                                                "关闭标签页",
                                                Some("Ctrl+W"),
                                                true,
                                                TabMenuAction::Close(index),
                                            );
                                            menu.row(
                                                Icon::ChevronLeft,
                                                "关闭左侧标签页",
                                                None,
                                                index > 0,
                                                TabMenuAction::CloseLeft(index),
                                            );
                                            menu.row(
                                                Icon::ChevronRight,
                                                "关闭右侧标签页",
                                                None,
                                                index + 1 < self.tabs.len(),
                                                TabMenuAction::CloseRight(index),
                                            );
                                            menu.row(
                                                Icon::Close,
                                                "关闭其他标签页",
                                                None,
                                                self.tabs.len() > 1,
                                                TabMenuAction::CloseOthers(index),
                                            );
                                            menu.row(
                                                Icon::Close,
                                                "关闭未修改的标签页",
                                                None,
                                                self.tabs
                                                    .iter()
                                                    .any(|item| !item.editor.is_dirty()),
                                                TabMenuAction::CloseUnchanged,
                                            );
                                            menu.row(
                                                Icon::Close,
                                                "关闭全部标签页",
                                                None,
                                                true,
                                                TabMenuAction::CloseAll,
                                            );
                                            menu.ui.separator();
                                            menu.row(
                                                Icon::Folder,
                                                "打开文件所在文件夹",
                                                None,
                                                has_path,
                                                TabMenuAction::OpenFolder(index),
                                            );
                                            menu.row(
                                                Icon::Copy,
                                                "复制完整路径",
                                                None,
                                                has_path,
                                                TabMenuAction::CopyPath(index),
                                            );
                                            menu.row(
                                                Icon::Copy,
                                                "复制文件名",
                                                None,
                                                has_path,
                                                TabMenuAction::CopyFilename(index),
                                            );
                                            menu.row(
                                                Icon::Copy,
                                                "复制所在目录路径",
                                                None,
                                                has_path,
                                                TabMenuAction::CopyDirectory(index),
                                            );
                                        });
                                });
                                if response.middle_clicked() {
                                    close = Some(index);
                                } else if response.clicked() {
                                    let clicked_close = ui
                                        .input(|i| i.pointer.interact_pos())
                                        .is_some_and(|pos| close_rect.contains(pos));
                                    if clicked_close {
                                        close = Some(index);
                                    } else {
                                        activate = Some(index);
                                    }
                                }
                            }
                            if Self::icon_button(
                                ui,
                                &palette,
                                Icon::Plus,
                                "新建标签页 (Ctrl+N)",
                                false,
                                true,
                            )
                            .clicked()
                            {
                                create = true;
                            }
                        });
                    });
                let bounds = ui.max_rect();
                ui.painter().hline(
                    bounds.x_range(),
                    bounds.bottom() - 0.5,
                    Stroke::new(1.0_f32, palette.separator),
                );
            });
        if let Some(index) = activate {
            if index != self.active && index < self.tabs.len() {
                self.active = index;
                self.note_tab_switch();
            }
        }
        if let Some(action) = context_action {
            self.apply_tab_menu_action(action);
        }
        if let Some(index) = close {
            self.request_close_tab_at(index);
        }
        if create {
            self.new_tab();
        }
    }

    /// Draws the Notepad++-inspired editor context menu as a foreground area
    /// so it can flip above the pointer and host uniform submenus without being
    /// clipped by short viewports.
    pub(crate) fn show_editor_context_popup(&mut self, ctx: &egui::Context) {
        let mut state = ctx
            .data(|data| data.get_temp::<EditorPopupState>(editor_popup_id()))
            .unwrap_or_default();
        if !state.open {
            return;
        }
        let now = ctx.input(|i| i.time);
        let screen = ctx.screen_rect();
        let primary_pressed = ctx.input(|i| i.pointer.primary_pressed());
        let escape_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
        let outside_click = primary_pressed
            && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|pos| {
                !state.rect.is_some_and(|rect| rect.contains(pos))
                    && !state.submenu_rect.is_some_and(|rect| rect.contains(pos))
            });
        if escape_pressed || outside_click {
            state.open = false;
            state.submenu = None;
            ctx.data_mut(|data| data.insert_temp(editor_popup_id(), state));
            return;
        }
        if state.submenu.is_some() && now - state.hovered_at > SUBMENU_CLOSE_DELAY {
            state.submenu = None;
        }

        let rows = self.editor_popup_rows();
        let width = EDITOR_MENU_WIDTH;
        let estimated_height = menu_popup_height(&rows);
        let origin = pos2(
            state
                .anchor
                .x
                .min(screen.right() - width - 8.0)
                .max(screen.left() + 8.0),
            if state.anchor.y + estimated_height > screen.bottom() - 8.0 {
                (screen.bottom() - estimated_height - 8.0).max(screen.top() + 8.0)
            } else {
                state.anchor.y.max(screen.top() + 8.0)
            },
        );
        let palette = self.palette;
        let mut popup_ctx = EditorPopupCtx {
            submenu: state.submenu,
            submenu_anchor: state.submenu_anchor,
            hovered_at: state.hovered_at,
            chosen: None,
        };
        let area = egui::Area::new(editor_popup_id().with("area"))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .show(ctx, |ui| {
                // Swallow clicks on the popup background without advancing the
                // layout cursor (unlike `allocate_rect`).
                ui.interact(
                    Rect::from_min_size(origin, vec2(width, estimated_height)),
                    ui.id().with("background"),
                    Sense::click(),
                );
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    menu_popup_rows(ui, width, |ui| {
                        for row in &rows {
                            if row.separator_before {
                                ui.separator();
                            }
                            let response = editor_popup_row(ui, &palette, *row, &mut popup_ctx);
                            if let Some(id) = row.submenu {
                                if response.hovered()
                                    && (popup_ctx.submenu == Some(id)
                                        || now - popup_ctx.hovered_at > SUBMENU_SWITCH_DELAY)
                                {
                                    popup_ctx.submenu = Some(id);
                                    popup_ctx.submenu_anchor = Some(response.rect);
                                    popup_ctx.hovered_at = now;
                                }
                            } else if response.hovered()
                                && popup_ctx.submenu.is_some()
                                && now - popup_ctx.hovered_at > SUBMENU_SWITCH_DELAY
                            {
                                popup_ctx.submenu = None;
                            }
                        }
                    });
                });
            });
        let submenu_rect = if let (Some(id), Some(anchor_rect)) =
            (popup_ctx.submenu, popup_ctx.submenu_anchor)
        {
            let rows = self.editor_submenu_rows(id);
            let height = menu_popup_height(&rows);
            let x = if area.response.rect.right() + EDITOR_SUBMENU_WIDTH + 4.0 <= screen.right() {
                area.response.rect.right()
            } else {
                area.response.rect.left() - EDITOR_SUBMENU_WIDTH
            };
            let y = anchor_rect
                .top()
                .min(screen.bottom() - height - 4.0)
                .max(screen.top() + 4.0);
            Some(draw_editor_submenu(
                ctx,
                &palette,
                pos2(x, y),
                &rows,
                &mut popup_ctx,
            ))
        } else {
            None
        };
        state.open = popup_ctx.chosen.is_none();
        state.submenu = popup_ctx.submenu;
        state.submenu_anchor = popup_ctx.submenu_anchor;
        state.hovered_at = popup_ctx.hovered_at;
        state.rect = Some(area.response.rect);
        state.submenu_rect = submenu_rect;
        if let Some(rect) = submenu_rect {
            if ctx
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|pos| rect.contains(pos))
            {
                state.hovered_at = now;
            }
        }
        if state.submenu.is_some() {
            // Let the hover grace period expire even when the pointer stops
            // moving outside both menus.
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
        ctx.data_mut(|data| data.insert_temp(editor_popup_id(), state));
        if let Some(command) = popup_ctx.chosen {
            self.run_command(command);
        }
    }

    /// Top-level rows of the editor context menu, in Notepad++-inspired order.
    fn editor_popup_rows(&self) -> Vec<EditorPopupRow> {
        let mut rows = vec![
            EditorPopupRow::cmd(Icon::Undo, "撤销", "edit.undo", Some("Ctrl+Z")),
            EditorPopupRow::cmd(
                Icon::Redo,
                "重做",
                "edit.redo",
                Some("Ctrl+Y / Ctrl+Shift+Z"),
            ),
            EditorPopupRow::cmd(Icon::Cut, "剪切", "edit.cut", Some("Ctrl+X")).separator(),
            EditorPopupRow::cmd(Icon::Copy, "复制", "edit.copy", Some("Ctrl+C")),
            EditorPopupRow::cmd(Icon::Paste, "粘贴", "edit.paste", Some("Ctrl+V")),
            EditorPopupRow::cmd(Icon::Delete, "删除", "edit.delete", Some("Del")),
            EditorPopupRow::cmd(Icon::SelectAll, "全选", "edit.select_all", Some("Ctrl+A")),
            EditorPopupRow::toggle(
                Icon::ColumnMode,
                "列选择模式",
                "edit.toggle_column_mode",
                self.column_mode,
            )
            .separator(),
            EditorPopupRow::cmd(
                Icon::Comment,
                "切换行注释",
                "edit.toggle_comment",
                Some("Ctrl+/"),
            ),
            EditorPopupRow::submenu(Icon::UpperCase, "大小写与缩进", 0).separator(),
            EditorPopupRow::submenu(Icon::DuplicateLine, "行操作", 1),
            EditorPopupRow::submenu(Icon::Fold, "折叠与书签", 2),
            EditorPopupRow::submenu(Icon::Format, "格式化", 3),
            EditorPopupRow::submenu(Icon::Find, "查找与导航", 4).separator(),
            EditorPopupRow::cmd(
                Icon::Folder,
                "打开文件所在文件夹",
                "file.open_containing_folder",
                None,
            ),
            EditorPopupRow::submenu(Icon::Copy, "复制路径", 5),
            EditorPopupRow::toggle(
                Icon::Wrap,
                "自动换行",
                "view.toggle_word_wrap",
                self.config.word_wrap,
            ),
        ];
        for row in &mut rows {
            row.enabled = self.command_enabled(row.command);
        }
        rows
    }

    /// Rows of one editor context submenu, keyed by submenu index.
    fn editor_submenu_rows(&self, index: u8) -> Vec<EditorPopupRow> {
        let commands: &[(&str, &str)] = match index {
            0 => &[
                ("edit.upper_case", "转换为大写"),
                ("edit.lower_case", "转换为小写"),
                ("edit.indent", "增加缩进"),
                ("edit.unindent", "减少缩进"),
            ],
            1 => &[
                ("edit.duplicate_line", "复制当前行"),
                ("edit.delete_line", "删除当前行"),
                ("edit.move_line_up", "上移当前行"),
                ("edit.move_line_down", "下移当前行"),
                ("edit.sort_lines_asc", "按字典序升序排序行"),
                ("edit.sort_lines_desc", "按字典序降序排序行"),
                ("edit.trim_trailing_whitespace", "清理行尾空白"),
            ],
            2 => &[
                ("edit.fold_toggle", "折叠/展开当前块"),
                ("edit.fold_all", "折叠全部"),
                ("edit.unfold_all", "展开全部"),
                ("bookmark.toggle", "切换书签"),
                ("bookmark.clear", "清除全部书签"),
            ],
            3 => &[
                ("edit.format_document", "格式化文档"),
                ("edit.minify_document", "压缩文档"),
            ],
            4 => &[
                ("edit.find", "查找…"),
                ("edit.replace", "替换…"),
                ("edit.goto_line", "跳转到行…"),
                ("search.find_in_files", "在文件中查找…"),
            ],
            _ => &[
                ("edit.copy_path", "复制完整路径"),
                ("edit.copy_filename", "复制文件名"),
                ("edit.copy_directory", "复制所在目录路径"),
            ],
        };
        let mut rows = Vec::with_capacity(commands.len());
        for &(command, label) in commands {
            let shortcut = commands::find_builtin(command).and_then(|item| item.shortcut);
            let mut row = EditorPopupRow::cmd(menu_icon(command), label, command, shortcut);
            row.enabled = self.command_enabled(command);
            rows.push(row);
        }
        rows
    }

    /// Executes an action chosen from a tab's context menu.
    fn apply_tab_menu_action(&mut self, action: TabMenuAction) {
        let target = match action {
            TabMenuAction::CloseAll | TabMenuAction::CloseUnchanged => None,
            TabMenuAction::Save(index)
            | TabMenuAction::SaveAs(index)
            | TabMenuAction::Reload(index)
            | TabMenuAction::Close(index)
            | TabMenuAction::CloseLeft(index)
            | TabMenuAction::CloseRight(index)
            | TabMenuAction::CloseOthers(index)
            | TabMenuAction::OpenFolder(index)
            | TabMenuAction::CopyPath(index)
            | TabMenuAction::CopyFilename(index)
            | TabMenuAction::CopyDirectory(index) => Some(index),
        };
        if let Some(index) = target {
            if index < self.tabs.len() && index != self.active {
                self.active = index;
                self.note_tab_switch();
            }
        }
        match action {
            TabMenuAction::Save(_) => self.run_command("file.save"),
            TabMenuAction::SaveAs(_) => self.run_command("file.save_as"),
            TabMenuAction::Reload(_) => self.run_command("file.reload"),
            TabMenuAction::Close(index) => self.request_close_tab_at(index),
            TabMenuAction::CloseLeft(index) => self.close_tabs_left_of(index),
            TabMenuAction::CloseRight(index) => self.close_tabs_right_of(index),
            TabMenuAction::CloseOthers(_) => self.close_other_tabs(),
            TabMenuAction::CloseUnchanged => self.run_command("file.close_unchanged"),
            TabMenuAction::CloseAll => self.close_all_tabs(),
            TabMenuAction::OpenFolder(_) => self.run_command("file.open_containing_folder"),
            TabMenuAction::CopyPath(_) => self.run_command("edit.copy_path"),
            TabMenuAction::CopyFilename(_) => self.run_command("edit.copy_filename"),
            TabMenuAction::CopyDirectory(_) => self.run_command("edit.copy_directory"),
        }
    }

    // ------------------------------------------------------------------
    // Status bar
    // ------------------------------------------------------------------

    /// Draws the flat status bar with encoding, line-ending, language pickers
    /// and quick view toggles.
    pub(crate) fn show_status_bar(&mut self, ctx: &egui::Context) {
        let fill = self.palette.chrome_bg;
        let palette = self.palette;
        let mut actions = StatusActions::default();
        egui::TopBottomPanel::bottom("ferrite_status_bar")
            .frame(panel_frame(fill, 7.0, 1.0))
            .show(ctx, |ui| {
                let clip = ui.clip_rect();
                ui.painter().hline(
                    clip.x_range(),
                    clip.top() + 0.5,
                    Stroke::new(1.0_f32, palette.separator),
                );
                ui.horizontal(|ui| {
                    flat_widgets(ui, &palette);
                    let Some(tab) = self.tabs.get(self.active) else {
                        ui.label(
                            RichText::new("没有打开的文档")
                                .size(STATUS_FONT_SIZE)
                                .color(palette.tab_inactive_fg),
                        );
                        return;
                    };
                    if let Some(binary) = tab.binary.as_ref() {
                        let display_name = tab.display_name.clone();
                        let mode_label = binary.mode.label();
                        let byte_len = binary.len;
                        let dirty = binary.is_dirty();
                        let patch_count = binary.patch_count();
                        let location = binary.path.display().to_string();
                        let status_message = self.status_message.clone();
                        status_label(ui, &display_name, palette.fg, STATUS_FONT_SIZE)
                            .on_hover_text(location);
                        status_label(ui, mode_label, palette.accent, STATUS_FONT_SIZE);
                        if dirty {
                            status_label(
                                ui,
                                &format!("● 未保存（{patch_count} 字节）"),
                                palette.dirty,
                                STATUS_FONT_SIZE,
                            );
                        }
                        status_label(
                            ui,
                            &format!("{byte_len} 字节"),
                            palette.tab_inactive_fg,
                            STATUS_FONT_SIZE,
                        );
                        if !status_message.is_empty() {
                            status_separator(ui, &palette);
                            let width = (ui.available_width() - 200.0).max(80.0);
                            let response = ui.add_sized(
                                [width, 16.0],
                                egui::Label::new(
                                    RichText::new(status_message.clone())
                                        .size(STATUS_FONT_SIZE)
                                        .color(palette.tab_inactive_fg),
                                )
                                .truncate(),
                            );
                            response.on_hover_text(status_message);
                        }
                        return;
                    }
                    let document = tab.editor.document();
                    let current_encoding = document.encoding();
                    let current_eol = document.line_ending();
                    let (line, col) = tab.editor.caret_line_col();
                    let remote_label = tab.remote.as_ref().map(|target| target.label());
                    let location = remote_label.clone().unwrap_or_else(|| {
                        document
                            .path()
                            .map(|path| path.display().to_string())
                            .unwrap_or_else(|| tab.display_name.clone())
                    });
                    let display_name = tab.display_name.clone();
                    let line_count = document.line_count();
                    let len = document.len();
                    let is_dirty = tab.editor.is_dirty();
                    let column_active = tab.column.is_some();
                    let language_id = tab.language_id.clone();
                    let large_file = len as u64 > self.config.large_file_threshold_bytes;
                    let language_name = self
                        .registry
                        .find(&language_id)
                        .map(|language| language.name().to_owned())
                        .unwrap_or_else(|| "纯文本".to_owned());
                    let status_message = self.status_message.clone();
                    let tab_width = tab.editor.tab_width().max(1);
                    let indent_tabs = tab.editor.indent_with_tabs();
                    let word_wrap = self.config.word_wrap;
                    let show_whitespace = self.config.show_whitespace;
                    let column_mode = self.column_mode;
                    let markdown_tab = self.registry.find(&language_id).is_some_and(|language| {
                        language.definition().flavor == ferrite_syntax::LanguageFlavor::Markdown
                    });
                    let markdown_rich = self.config.markdown_rich;

                    status_label(ui, &display_name, palette.fg, STATUS_FONT_SIZE)
                        .on_hover_text(location);
                    if let Some(label) = &remote_label {
                        status_label(ui, "SSH 远程", palette.accent, STATUS_FONT_SIZE)
                            .on_hover_text(label);
                    }
                    if is_dirty {
                        status_label(ui, "● 未保存", palette.dirty, STATUS_FONT_SIZE);
                    }
                    if column_active {
                        status_label(ui, "列选择", palette.accent, STATUS_FONT_SIZE);
                    }
                    if large_file {
                        status_label(
                            ui,
                            "大文件模式",
                            palette.token_color(ferrite_syntax::TokenKind::Constant),
                            STATUS_FONT_SIZE,
                        );
                    }
                    if !status_message.is_empty() {
                        status_separator(ui, &palette);
                        // Keep the message in a bounded lane so long paths or
                        // errors ellipsize instead of overlapping the right-hand
                        // status controls.
                        let width = (ui.available_width() - 540.0).max(80.0);
                        let response = ui.add_sized(
                            [width, 16.0],
                            egui::Label::new(
                                RichText::new(status_message.clone())
                                    .size(STATUS_FONT_SIZE)
                                    .color(palette.tab_inactive_fg),
                            )
                            .truncate(),
                        );
                        response.on_hover_text(status_message);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "行 {}, 列 {}",
                                line.saturating_add(1),
                                col.saturating_add(1)
                            ))
                            .size(STATUS_FONT_SIZE)
                            .color(palette.fg),
                        );
                        status_separator(ui, &palette);
                        ui.menu_button(current_encoding.label(), |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            for encoding in ENCODINGS {
                                let selected = encoding == current_encoding;
                                if menu_choice(ui, &palette, encoding.label(), selected, true)
                                    .clicked()
                                {
                                    ui.close_menu();
                                    actions.encoding = Some(encoding);
                                }
                            }
                        })
                        .response
                        .on_hover_text("更改保存编码");
                        status_separator(ui, &palette);
                        ui.menu_button(current_eol.label(), |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            for line_ending in LINE_ENDINGS {
                                let selected = line_ending == current_eol;
                                if menu_choice(
                                    ui,
                                    &palette,
                                    line_ending_label(line_ending),
                                    selected,
                                    true,
                                )
                                .clicked()
                                {
                                    ui.close_menu();
                                    actions.line_ending = Some(line_ending);
                                }
                            }
                        })
                        .response
                        .on_hover_text("更改换行符");
                        status_separator(ui, &palette);
                        ui.menu_button(&language_name, |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            if menu_action(
                                ui,
                                &palette,
                                Some(Icon::Refresh),
                                "按扩展名自动检测",
                                true,
                            )
                            .clicked()
                            {
                                ui.close_menu();
                                actions.auto_language = true;
                            }
                            ui.separator();
                            let languages: Vec<(String, String)> = self
                                .registry
                                .languages()
                                .iter()
                                .map(|language| {
                                    (language.id().to_owned(), language.name().to_owned())
                                })
                                .collect();
                            for (id, name) in languages {
                                if menu_choice(ui, &palette, &name, id == language_id, true)
                                    .clicked()
                                {
                                    ui.close_menu();
                                    actions.language = Some(id);
                                }
                            }
                        })
                        .response
                        .on_hover_text("选择语言模式");
                        status_separator(ui, &palette);
                        let indent_text = if indent_tabs {
                            format!("缩进: Tab×{tab_width}")
                        } else {
                            format!("缩进: {tab_width} 空格")
                        };
                        ui.label(
                            RichText::new(indent_text)
                                .size(STATUS_FONT_SIZE)
                                .color(palette.tab_inactive_fg),
                        )
                        .on_hover_text(
                            "当前语言的缩进方式（随文件类型自动适配，可在首选项中修改默认宽度）",
                        );
                        status_separator(ui, &palette);
                        ui.label(
                            RichText::new(format!("{line_count} 行 · {len} 字符"))
                                .size(STATUS_FONT_SIZE)
                                .color(palette.tab_inactive_fg),
                        );
                        status_separator(ui, &palette);
                        if toggle_chip(
                            ui,
                            &palette,
                            "列模式",
                            column_mode,
                            "列模式：拖动鼠标选择矩形区域（Alt+拖动始终可用）",
                        )
                        .clicked()
                        {
                            actions.toggle_column_mode = true;
                        }
                        if toggle_chip(
                            ui,
                            &palette,
                            "空白字符",
                            show_whitespace,
                            "显示空格、Tab 与行尾标记",
                        )
                        .clicked()
                        {
                            actions.toggle_whitespace = true;
                        }
                        if toggle_chip(ui, &palette, "自动换行", word_wrap, "自动换行显示长行")
                            .clicked()
                        {
                            actions.toggle_word_wrap = true;
                        }
                        if markdown_tab
                            && toggle_chip(
                                ui,
                                &palette,
                                "富文本",
                                markdown_rich,
                                "Markdown 富文本编辑：标题、粗体、代码等按排版显示；光标所在行保留源码标记",
                            )
                            .clicked()
                        {
                            actions.toggle_markdown_rich = true;
                        }
                    });
                });
            });
        if let Some(encoding) = actions.encoding {
            self.set_active_encoding(encoding);
        }
        if let Some(line_ending) = actions.line_ending {
            self.set_active_line_ending(line_ending);
        }
        if let Some(language) = actions.language {
            self.set_active_language(&language);
        }
        if actions.auto_language {
            self.auto_detect_language();
        }
        if actions.toggle_word_wrap {
            self.toggle_word_wrap();
        }
        if actions.toggle_whitespace {
            self.toggle_whitespace();
        }
        if actions.toggle_column_mode {
            self.toggle_column_mode();
        }
        if actions.toggle_markdown_rich {
            self.toggle_markdown_rich();
        }
    }

    // ------------------------------------------------------------------
    // Find / replace dialog
    // ------------------------------------------------------------------

    /// Draws the clipboard history window: click an entry to paste it, or
    /// re-copy / delete individual entries.
    pub(crate) fn show_clipboard_history_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_clipboard_history {
            return;
        }
        let palette = self.palette;
        let entries = self.clipboard_history.clone();
        let mut open = true;
        let mut paste_index: Option<usize> = None;
        let mut copy_index: Option<usize> = None;
        let mut delete_index: Option<usize> = None;
        let mut clear_all = false;
        egui::Window::new("剪贴板历史")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(520.0)
            .default_height(360.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("最近 {} 条复制/剪切内容", entries.len()))
                            .size(STATUS_FONT_SIZE)
                            .color(palette.tab_inactive_fg),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if flat_button(ui, &palette, "清空历史", false, !entries.is_empty())
                            .clicked()
                        {
                            clear_all = true;
                        }
                    });
                });
                ui.separator();
                if entries.is_empty() {
                    ui.label(
                        RichText::new("暂无记录。复制或剪切文本后会自动出现在这里。")
                            .color(palette.tab_inactive_fg),
                    );
                    return;
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (index, entry) in entries.iter().enumerate() {
                            ui.horizontal(|ui| {
                                let preview = clipboard_preview(entry);
                                let response = ui.add_sized(
                                    [ui.available_width() - 150.0, 22.0],
                                    egui::Button::new(
                                        RichText::new(preview).monospace().color(palette.fg),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Truncate),
                                );
                                if response
                                    .on_hover_text(format!(
                                        "{} 字符 · 点击粘贴到当前文档",
                                        entry.chars().count()
                                    ))
                                    .clicked()
                                {
                                    paste_index = Some(index);
                                }
                                if flat_button(ui, &palette, "复制", false, true).clicked() {
                                    copy_index = Some(index);
                                }
                                if flat_button(ui, &palette, "删除", false, true).clicked() {
                                    delete_index = Some(index);
                                }
                            });
                        }
                    });
            });
        if !open {
            self.show_clipboard_history = false;
        }
        if clear_all {
            self.clipboard_history.clear();
        }
        if let Some(index) = delete_index {
            if index < self.clipboard_history.len() {
                self.clipboard_history.remove(index);
            }
        }
        if let Some(index) = copy_index {
            if let Some(text) = self.clipboard_history.get(index).cloned() {
                ctx.copy_text(text.clone());
                self.record_clipboard_text(&text);
            }
        }
        if let Some(index) = paste_index {
            if let Some(text) = self.clipboard_history.get(index).cloned() {
                self.paste_clipboard_entry(&text);
                self.show_clipboard_history = false;
            }
        }
    }

    /// Draws the side-by-side disk comparison window.
    pub(crate) fn show_diff_window(&mut self, ctx: &egui::Context) {
        let Some(diff) = self.diff_view.as_ref() else {
            return;
        };
        let palette = self.palette;
        let title = diff.title.clone();
        let message = diff.message.clone();
        let added = diff.added;
        let removed = diff.removed;
        let rows = diff.rows.clone();
        let mut open = true;
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([1000.0, 620.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "磁盘版本  →  当前文档   新增 {added} 行 · 删除 {removed} 行"
                        ))
                        .strong()
                        .color(palette.fg),
                    );
                });
                if let Some(message) = &message {
                    ui.label(
                        RichText::new(message)
                            .size(STATUS_FONT_SIZE)
                            .color(palette.tab_inactive_fg),
                    );
                }
                ui.separator();
                let column_width = ((ui.available_width() - 12.0) * 0.5).max(160.0);
                let added_bg = Color32::from_rgba_unmultiplied(60, 150, 90, 34);
                let removed_bg = Color32::from_rgba_unmultiplied(190, 70, 70, 38);
                egui::ScrollArea::both()
                    .id_salt("ferrite_diff_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for row in &rows {
                            let old_text = match row.old_line {
                                Some(line) => format!("{line:>5}  {}", row.old_text),
                                None => String::new(),
                            };
                            let new_text = match row.new_line {
                                Some(line) => format!("{line:>5}  {}", row.new_text),
                                None => String::new(),
                            };
                            ui.horizontal(|ui| {
                                let old_fill = match row.kind {
                                    DiffKind::Removed => removed_bg,
                                    _ => Color32::TRANSPARENT,
                                };
                                let new_fill = match row.kind {
                                    DiffKind::Added => added_bg,
                                    _ => Color32::TRANSPARENT,
                                };
                                let old_color = match row.kind {
                                    DiffKind::Removed => palette.error,
                                    _ => palette.fg,
                                };
                                let new_color = match row.kind {
                                    DiffKind::Added => Color32::from_rgb(110, 190, 130),
                                    _ => palette.fg,
                                };
                                egui::Frame::none()
                                    .fill(old_fill)
                                    .inner_margin(egui::Margin::symmetric(4.0, 1.0))
                                    .show(ui, |ui| {
                                        ui.set_min_width(column_width);
                                        ui.label(
                                            RichText::new(old_text)
                                                .monospace()
                                                .size(STATUS_FONT_SIZE)
                                                .color(old_color),
                                        );
                                    });
                                ui.add_space(6.0);
                                egui::Frame::none()
                                    .fill(new_fill)
                                    .inner_margin(egui::Margin::symmetric(4.0, 1.0))
                                    .show(ui, |ui| {
                                        ui.set_min_width(column_width);
                                        ui.label(
                                            RichText::new(new_text)
                                                .monospace()
                                                .size(STATUS_FONT_SIZE)
                                                .color(new_color),
                                        );
                                    });
                            });
                        }
                    });
            });
        if !open {
            self.diff_view = None;
        }
    }

    /// Draws the floating find/replace dialog when open. The tab strip doubles
    /// as the dialog's title bar and drag handle; the dialog stays inside the
    /// main window and remembers its position while the app runs.
    pub(crate) fn show_find_dialog(&mut self, ctx: &egui::Context) {
        if !self.search.open {
            return;
        }
        let mut close = false;
        let mut open_hit: Option<usize> = None;
        let mut open_file_hit: Option<usize> = None;
        let mut choose_folder = false;
        let mut run_search = false;
        let mut run_replace = false;
        let palette = self.palette;
        // Resolve the field ids before the widgets run: a focused TextEdit
        // surrenders focus itself while handling Escape, so the snapshot has to
        // be taken at the start of the frame.
        let query_id = egui::Id::new("ferrite_find_query");
        let replace_id = egui::Id::new("ferrite_replace_field");
        let dialog_focused = self.search.field_focused;
        let screen = ctx.screen_rect();
        let outer_width = FIND_DIALOG_WIDTH + 16.0;
        let pinned = self.search.pinned;
        let default_pos = if pinned {
            pos2(
                (screen.center().x - outer_width * 0.5).max(screen.left() + 16.0),
                screen.top() + 8.0,
            )
        } else {
            pos2(
                (screen.center().x - outer_width * 0.5).max(screen.left() + 16.0),
                (screen.top() + 88.0).max(screen.top() + 16.0),
            )
        };
        let frame = egui::Frame::none()
            .fill(palette.chrome_bg)
            .stroke(Stroke::new(1.0_f32, palette.separator))
            .rounding(egui::Rounding::same(6.0))
            .shadow(egui::epaint::Shadow {
                offset: vec2(0.0, 6.0),
                blur: 18.0,
                spread: 0.0,
                color: Color32::from_black_alpha(96),
            })
            .inner_margin(egui::Margin::same(8.0));
        let popup_was_open = ctx.memory(|memory| memory.any_popup_open());
        let area_builder = egui::Area::new(egui::Id::new("ferrite_find_dialog"))
            .order(egui::Order::Middle)
            .movable(!pinned);
        let area_builder = if pinned {
            area_builder.fixed_pos(default_pos)
        } else {
            area_builder.default_pos(default_pos)
        };
        let area = area_builder.show(ctx, |ui| {
            // Swallow clicks on the dialog background so they never reach
            // the editor underneath; widgets added later still take input.
            let _background = ui.interact(
                ui.max_rect(),
                egui::Id::new("ferrite_find_dialog_bg"),
                Sense::click(),
            );
            frame.show(ui, |ui| {
                ui.set_width(FIND_DIALOG_WIDTH);
                flat_widgets(ui, &palette);
                ui.spacing_mut().item_spacing.y = 3.0;

                // Tab strip doubling as the dialog title bar.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for tab in FindTab::ALL {
                        let active = self.search.tab == tab;
                        if find_tab_button(ui, &palette, tab.label(), active).clicked() && !active {
                            self.search.tab = tab;
                            self.search.message = None;
                            if tab == FindTab::FindFiles {
                                self.default_find_files_folder();
                                self.find_files.message = None;
                            }
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Self::icon_button(ui, &palette, Icon::Close, "关闭 (Esc)", false, true)
                            .clicked()
                        {
                            close = true;
                        }
                        if flat_button(
                            ui,
                            &palette,
                            if pinned { "取消置顶" } else { "置顶" },
                            false,
                            true,
                        )
                        .on_hover_text("将查找栏固定在窗口顶部")
                        .clicked()
                        {
                            self.search.pinned = !self.search.pinned;
                        }
                    });
                });

                let tab = self.search.tab;

                // Query row.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    form_label(ui, "查找目标：", &palette);
                    let response = ui.add(
                        TextEdit::singleline(&mut self.search.query)
                            .id(query_id)
                            .desired_width(FIND_FIELD_WIDTH)
                            .margin(egui::Margin::symmetric(5.0, 2.0))
                            .hint_text("要查找的文本"),
                    );
                    if response.changed() {
                        self.search.scope = None;
                        self.search.results.clear();
                        self.search.results_title = None;
                        if tab == FindTab::FindFiles {
                            self.find_files.hits.clear();
                            self.find_files.errors.clear();
                            self.find_files.message = None;
                        } else if matches!(tab, FindTab::Find | FindTab::Replace)
                            && !self.search.query.is_empty()
                        {
                            // Incremental find: highlight all matches via
                            // the match cache and jump to the next match
                            // as the query is edited.
                            self.find_step(true);
                        }
                    }
                    if std::mem::take(&mut self.search.focus_query) {
                        response.request_focus();
                    }
                    if let Some(entry) = history_menu(ui, &palette, &self.search.query_history) {
                        self.search.query = entry;
                        self.search.scope = None;
                    }
                    if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        match tab {
                            FindTab::Find | FindTab::Replace => self.find_step(true),
                            FindTab::Mark => self.mark_all_matches(),
                            FindTab::FindFiles => run_search = true,
                        }
                        response.request_focus();
                    }
                });

                // Replacement row (replace tab and folder replace).
                if matches!(tab, FindTab::Replace | FindTab::FindFiles) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        form_label(ui, "替换为：  ", &palette);
                        let response = ui.add(
                            TextEdit::singleline(&mut self.search.replacement)
                                .id(replace_id)
                                .desired_width(FIND_FIELD_WIDTH)
                                .margin(egui::Margin::symmetric(5.0, 2.0))
                                .hint_text("替换文本（$1 引用、\\n \\t 等）"),
                        );
                        if let Some(entry) =
                            history_menu(ui, &palette, &self.search.replace_history)
                        {
                            self.search.replacement = entry;
                        }
                        if tab == FindTab::Replace
                            && response.lost_focus()
                            && ui.input(|i| i.key_pressed(Key::Enter))
                        {
                            self.replace_step();
                            response.request_focus();
                        }
                    });
                }

                // Folder row.
                if tab == FindTab::FindFiles {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        form_label(ui, "文件夹：  ", &palette);
                        let folder = self
                            .find_files
                            .folder
                            .as_ref()
                            .map(|path| path.display().to_string())
                            .unwrap_or_else(|| "尚未选择".to_owned());
                        ui.add_sized(
                            [FIND_FIELD_WIDTH + 22.0, 18.0],
                            egui::Label::new(
                                RichText::new(folder)
                                    .size(STATUS_FONT_SIZE)
                                    .color(palette.fg),
                            )
                            .truncate(),
                        );
                    });
                }

                // Checkbox options.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    check_chip(
                        ui,
                        &palette,
                        "反向查找",
                        "查找下一个时向文档开头方向查找",
                        &mut self.search.backward,
                        true,
                    );
                    check_chip(
                        ui,
                        &palette,
                        "全字匹配",
                        "只匹配完整单词",
                        &mut self.search.whole_word,
                        true,
                    );
                    check_chip(
                        ui,
                        &palette,
                        "匹配大小写",
                        "区分大小写",
                        &mut self.search.case_sensitive,
                        true,
                    );
                    check_chip(
                        ui,
                        &palette,
                        "循环查找",
                        "到达末尾后从头继续",
                        &mut self.search.wrap_around,
                        true,
                    );
                    if check_chip(
                        ui,
                        &palette,
                        "选取范围内",
                        "只在当前选中的文本中查找/替换/计数",
                        &mut self.search.in_selection,
                        true,
                    )
                    .clicked()
                    {
                        self.search.scope = if self.search.in_selection {
                            self.active_selection_range()
                        } else {
                            None
                        };
                        if self.search.in_selection && self.search.scope.is_none() {
                            self.search.message = Some("请先选中要在其中查找的文本".to_owned());
                        } else {
                            self.search.message = None;
                        }
                    }
                });

                // Search mode row.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    form_label(ui, "查找模式：", &palette);
                    for mode in SearchMode::ALL {
                        let selected = self.search.mode == mode;
                        let tooltip = match mode {
                            SearchMode::Normal => "普通：按字面文本查找",
                            SearchMode::Extended => {
                                "扩展：支持 \\n \\r \\t \\0 \\\\ \\xHH \\u{...} 转义"
                            }
                            SearchMode::Regex => "正则表达式：支持 $1 / ${name} 替换引用",
                        };
                        if radio_chip(ui, &palette, mode.label(), tooltip, selected).clicked()
                            && !selected
                        {
                            self.search.mode = mode;
                            self.search.scope = None;
                        }
                    }
                    ui.add_space(4.0);
                    let regex_mode = self.search.mode == SearchMode::Regex;
                    check_chip(
                        ui,
                        &palette,
                        "匹配新行",
                        "正则表达式中让 . 匹配换行符",
                        &mut self.search.match_newline,
                        regex_mode,
                    );
                });

                // Action buttons; wraps when the dialog is narrow. Each
                // button returns keyboard focus to the field the user is
                // most likely to edit next.
                let mut refocus: Option<egui::Id> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    match tab {
                        FindTab::Find => {
                            if flat_button(ui, &palette, "查找下一个", true, true).clicked() {
                                self.find_step(true);
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "计数", false, true).clicked() {
                                self.count_matches();
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "全选匹配", false, true).clicked() {
                                self.select_all_matches();
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "在当前文件中查找", false, true).clicked()
                            {
                                self.list_matches_in_current();
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "查找所有打开文件", false, true).clicked()
                            {
                                self.list_matches_in_open_files();
                                refocus = Some(query_id);
                            }
                        }
                        FindTab::Replace => {
                            if flat_button(ui, &palette, "替换", true, true).clicked() {
                                self.replace_step();
                                refocus = Some(replace_id);
                            }
                            if flat_button(ui, &palette, "全部替换", false, true).clicked() {
                                self.replace_all_matches();
                                refocus = Some(replace_id);
                            }
                            if flat_button(ui, &palette, "查找下一个", false, true).clicked() {
                                self.find_step(true);
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "计数", false, true).clicked() {
                                self.count_matches();
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "全选匹配", false, true).clicked() {
                                self.select_all_matches();
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "在当前文件中查找", false, true).clicked()
                            {
                                self.list_matches_in_current();
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "查找所有打开文件", false, true).clicked()
                            {
                                self.list_matches_in_open_files();
                                refocus = Some(query_id);
                            }
                        }
                        FindTab::FindFiles => {
                            if flat_button(ui, &palette, "在文件中查找", true, true).clicked()
                            {
                                run_search = true;
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "在文件中替换", false, true).clicked()
                            {
                                run_replace = true;
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "选择文件夹…", false, true).clicked()
                            {
                                choose_folder = true;
                                refocus = Some(query_id);
                            }
                            let has_output = !self.find_files.hits.is_empty()
                                || self.find_files.message.is_some()
                                || !self.find_files.errors.is_empty();
                            if flat_button(ui, &palette, "清除结果", false, has_output).clicked()
                            {
                                self.find_files.hits.clear();
                                self.find_files.errors.clear();
                                self.find_files.message = None;
                                refocus = Some(query_id);
                            }
                        }
                        FindTab::Mark => {
                            if flat_button(ui, &palette, "标记全部", true, true).clicked() {
                                self.mark_all_matches();
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "清除标记", false, true).clicked() {
                                self.clear_marks();
                                refocus = Some(query_id);
                            }
                            if flat_button(ui, &palette, "计数", false, true).clicked() {
                                self.count_matches();
                                refocus = Some(query_id);
                            }
                        }
                    }
                });
                if let Some(id) = refocus {
                    ui.memory_mut(|memory| memory.request_focus(id));
                }

                // Status message.
                let message = if tab == FindTab::FindFiles {
                    self.find_files.message.clone()
                } else {
                    self.search.message.clone()
                };
                if let Some(message) = message {
                    ui.label(
                        RichText::new(message)
                            .size(STATUS_FONT_SIZE)
                            .color(palette.tab_inactive_fg),
                    );
                }
                if tab == FindTab::FindFiles && !self.find_files.errors.is_empty() {
                    for error in &self.find_files.errors {
                        ui.label(
                            RichText::new(error)
                                .size(STATUS_FONT_SIZE)
                                .color(palette.error),
                        );
                    }
                }

                // Result lists.
                if tab == FindTab::FindFiles {
                    if !self.find_files.hits.is_empty() {
                        egui::ScrollArea::vertical()
                            .id_salt("ferrite_find_files_results")
                            .max_height(FIND_RESULTS_HEIGHT)
                            .min_scrolled_height(FIND_RESULTS_HEIGHT)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                let file_font = FontId::proportional(STATUS_FONT_SIZE);
                                let mut last_path: Option<&Path> = None;
                                for (index, hit) in self.find_files.hits.iter().enumerate() {
                                    if last_path != Some(hit.path.as_path()) {
                                        last_path = Some(hit.path.as_path());
                                        let header = hit
                                            .path
                                            .file_name()
                                            .map(|name| name.to_string_lossy().into_owned())
                                            .unwrap_or_else(|| hit.path.display().to_string());
                                        ui.label(
                                            RichText::new(format!("▾ {header}"))
                                                .font(file_font.clone())
                                                .strong()
                                                .color(palette.accent),
                                        )
                                        .on_hover_text(hit.path.display().to_string());
                                    }
                                    let label = format!(
                                        "    第 {} 行，第 {} 列  {}",
                                        hit.line.saturating_add(1),
                                        hit.column.saturating_add(1),
                                        hit.preview
                                    );
                                    let response = ui.selectable_label(
                                        false,
                                        RichText::new(label)
                                            .size(STATUS_FONT_SIZE)
                                            .color(palette.fg),
                                    );
                                    if response.clicked() {
                                        open_file_hit = Some(index);
                                    }
                                }
                            });
                    }
                } else if !self.search.results.is_empty() {
                    ui.horizontal(|ui| {
                        if let Some(title) = &self.search.results_title {
                            ui.label(
                                RichText::new(title)
                                    .size(STATUS_FONT_SIZE)
                                    .color(palette.accent),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if flat_button(ui, &palette, "清除结果", false, true).clicked() {
                                self.search.results.clear();
                                self.search.results_title = None;
                            }
                        });
                    });
                    egui::ScrollArea::vertical()
                        .id_salt("ferrite_search_results")
                        .max_height(FIND_RESULTS_HEIGHT)
                        .min_scrolled_height(FIND_RESULTS_HEIGHT)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (index, hit) in self.search.results.iter().enumerate() {
                                let name = self
                                    .tabs
                                    .iter()
                                    .find(|tab| tab.id == hit.tab_id)
                                    .map(|tab| tab.display_name.clone())
                                    .unwrap_or_default();
                                let label = format!(
                                    "{name}: 第 {} 行，第 {} 列  {}",
                                    hit.line.saturating_add(1),
                                    hit.column.saturating_add(1),
                                    hit.preview
                                );
                                let response = ui.selectable_label(
                                    false,
                                    RichText::new(label)
                                        .size(STATUS_FONT_SIZE)
                                        .color(palette.fg),
                                );
                                if response.clicked() {
                                    open_hit = Some(index);
                                }
                            }
                        });
                }
            });
        });
        let dialog_hovered = area.response.contains_pointer();
        if ctx.input(|i| i.key_pressed(Key::Escape))
            && !popup_was_open
            && (dialog_focused || dialog_hovered)
        {
            close = true;
        }
        self.search.field_focused = matches!(
            ctx.memory(|m| m.focused()),
            Some(id) if id == query_id || id == replace_id
        );
        if choose_folder {
            self.choose_find_files_folder();
        }
        if run_search {
            self.run_find_files();
        }
        if run_replace {
            self.run_replace_files();
        }
        if let Some(index) = open_hit {
            self.select_search_hit(index);
        }
        if let Some(index) = open_file_hit {
            self.open_find_files_hit(index);
        }
        if close {
            self.search.open = false;
            self.focus_editor = true;
        }
        self.sync_search_preferences();
        // Dialog actions mutate the editor after the central view has already
        // been painted this frame; schedule one more frame so marks, matches
        // and selections show up immediately.
        if ctx.input(|input| input.pointer.any_click() || input.key_pressed(Key::Enter)) {
            ctx.request_repaint();
        }
    }

    /// Returns the frozen selection scope when "in selection" is active,
    /// capturing the current selection on first use.
    fn search_scope(&mut self) -> Option<Range<usize>> {
        if !self.search.in_selection {
            return None;
        }
        if self.search.scope.is_none() {
            self.search.scope = self.active_selection_range();
        }
        self.search.scope.clone()
    }

    /// Finds the next (`forward`) or previous match and selects it.
    pub(crate) fn find_step(&mut self, forward: bool) {
        let query = self.search.query.clone();
        if query.is_empty() {
            self.search.message = Some("请输入要查找的内容".to_owned());
            return;
        }
        self.search.remember_query();
        let options = self.search.options();
        let wrap = self.search.wrap_around;
        let forward = forward != self.search.backward;
        let scope = self.search_scope();
        if self.search.in_selection && scope.is_none() {
            self.search.message = Some("请先选中要在其中查找的文本".to_owned());
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let len = tab.editor.document().len();
        let range = scope.unwrap_or(0..len);
        let selection = tab.editor.selection();
        let message = if forward {
            let from = selection.end().clamp(range.start, range.end);
            match ferrite_core::find_next_in(
                tab.editor.document(),
                &query,
                &options,
                from,
                wrap,
                range,
            ) {
                Ok(Some(found)) => select_match(tab, found.range(), &query),
                Ok(None) => format!("未找到“{query}”"),
                Err(err) => format!("查找失败：{}（{}）", err, err.code()),
            }
        } else {
            let before = selection.start().clamp(range.start, range.end);
            match ferrite_core::find_previous_in(
                tab.editor.document(),
                &query,
                &options,
                before,
                wrap,
                range,
            ) {
                Ok(Some(found)) => select_match(tab, found.range(), &query),
                Ok(None) => format!("未找到“{query}”"),
                Err(err) => format!("查找失败：{}（{}）", err, err.code()),
            }
        };
        self.search.message = Some(message);
    }

    /// Counts matches of the current query without selecting anything.
    pub(crate) fn count_matches(&mut self) {
        let query = self.search.query.clone();
        if query.is_empty() {
            self.search.message = Some("请输入要查找的内容".to_owned());
            return;
        }
        self.search.remember_query();
        let options = self.search.options();
        let scope = self.search_scope();
        if self.search.in_selection && scope.is_none() {
            self.search.message = Some("请先选中要在其中查找的文本".to_owned());
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let len = tab.editor.document().len();
        let range = scope.unwrap_or(0..len);
        let message =
            match ferrite_core::count_matches_in(tab.editor.document(), &query, &options, range) {
                Ok(0) => format!("未找到“{query}”"),
                Ok(count) => format!("“{query}”共找到 {count} 处匹配"),
                Err(err) => format!("计数失败：{}（{}）", err, err.code()),
            };
        self.search.message = Some(message);
    }

    /// Lists every match of the current query in the active document.
    pub(crate) fn list_matches_in_current(&mut self) {
        let query = self.search.query.clone();
        if query.is_empty() {
            self.search.message = Some("请输入要查找的内容".to_owned());
            return;
        }
        self.search.remember_query();
        let options = self.search.options();
        let scope = self.search_scope();
        if self.search.in_selection && scope.is_none() {
            self.search.message = Some("请先选中要在其中查找的文本".to_owned());
            return;
        }
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let len = tab.editor.document().len();
        let range = scope.unwrap_or(0..len);
        match ferrite_core::find_all_in(tab.editor.document(), &query, &options, range) {
            Ok(matches) => {
                let total = matches.len();
                let truncated = total > MAX_LISTED_HITS;
                let hits: Vec<SearchHit> = matches
                    .into_iter()
                    .take(MAX_LISTED_HITS)
                    .map(|found| search_hit(tab, found))
                    .collect();
                self.search.results_title = Some(if truncated {
                    format!("当前文件 · 找到 {total} 处匹配（列出前 {} 处）", hits.len())
                } else {
                    format!("当前文件 · 找到 {total} 处匹配")
                });
                self.search.message = Some(if total == 0 {
                    format!("未找到“{query}”")
                } else {
                    format!("在当前文件中找到 {total} 处匹配")
                });
                self.search.results = hits;
            }
            Err(err) => {
                self.search.message = Some(format!("查找失败：{}（{}）", err, err.code()));
                self.search.results.clear();
                self.search.results_title = None;
            }
        }
    }

    /// Lists matches of the current query across every open tab.
    pub(crate) fn list_matches_in_open_files(&mut self) {
        let query = self.search.query.clone();
        if query.is_empty() {
            self.search.message = Some("请输入要查找的内容".to_owned());
            return;
        }
        self.search.remember_query();
        let options = self.search.options();
        let mut hits: Vec<SearchHit> = Vec::new();
        let mut files = 0usize;
        let mut total = 0usize;
        let mut failure: Option<String> = None;
        for tab in &self.tabs {
            let matches = match ferrite_core::find_all(tab.editor.document(), &query, &options) {
                Ok(matches) => matches,
                Err(err) => {
                    failure = Some(format!("查找失败：{}（{}）", err, err.code()));
                    break;
                }
            };
            if matches.is_empty() {
                continue;
            }
            files = files.saturating_add(1);
            total = total.saturating_add(matches.len());
            for found in matches {
                if hits.len() >= MAX_LISTED_HITS {
                    break;
                }
                hits.push(search_hit(tab, found));
            }
        }
        if let Some(message) = failure {
            self.search.message = Some(message);
            self.search.results.clear();
            self.search.results_title = None;
            return;
        }
        let truncated = total > hits.len();
        self.search.results_title = Some(if total == 0 {
            format!("所有打开的文件 · 未找到“{query}”")
        } else if truncated {
            format!(
                "所有打开的文件 · {files} 个文件 · 找到 {total} 处匹配（列出前 {} 处）",
                hits.len()
            )
        } else {
            format!("所有打开的文件 · {files} 个文件 · 找到 {total} 处匹配")
        });
        self.search.message = Some(if total == 0 {
            format!("在所有打开的文件中未找到“{query}”")
        } else {
            format!("在所有打开的文件中找到 {total} 处匹配（{files} 个文件）")
        });
        self.search.results = hits;
    }

    /// Activates the tab of a listed match and selects its range.
    pub(crate) fn select_search_hit(&mut self, index: usize) {
        let Some(hit) = self.search.results.get(index).cloned() else {
            return;
        };
        let Some(tab_index) = self.tabs.iter().position(|tab| tab.id == hit.tab_id) else {
            return;
        };
        self.active = tab_index;
        self.note_tab_switch();
        self.focus_editor = true;
        let tab = &mut self.tabs[tab_index];
        let len = tab.editor.document().len();
        let start = hit.range.start.min(len);
        let end = hit.range.end.min(len);
        tab.column = None;
        match tab.editor.select_range(start..end) {
            Ok(()) => tab.reveal_caret = true,
            Err(err) => {
                self.search.message = Some(format!("无法选中匹配：{}（{}）", err, err.code()));
            }
        }
    }

    /// Replaces the currently selected match, or the next match after the
    /// caret.
    pub(crate) fn replace_step(&mut self) {
        let query = self.search.query.clone();
        if query.is_empty() {
            self.search.message = Some("请输入要查找的内容".to_owned());
            return;
        }
        self.search.remember_query();
        self.search.remember_replacement();
        let replacement = self.search.replacement.clone();
        let options = self.search.options();
        let wrap = self.search.wrap_around;
        let scope = self.search_scope();
        if self.search.in_selection && scope.is_none() {
            self.search.message = Some("请先选中要在其中查找的文本".to_owned());
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let len = tab.editor.document().len();
        let range = scope.unwrap_or(0..len);
        let from = tab.editor.selection().start().clamp(range.start, range.end);
        let message = match ferrite_core::replace_next_in(
            &mut tab.editor,
            &query,
            &replacement,
            &options,
            from,
            wrap,
            range,
        ) {
            Ok(Some(found)) => {
                tab.column = None;
                tab.reveal_caret = true;
                // Inside "selection only" mode the scope is a byte range
                // cached when the dialog opened. Keep its end in sync after the
                // replacement changed the text length, otherwise later
                // replacements drift into text outside the original selection
                // (or stop short of it).
                if let Some(scope) = self.search.scope.as_mut() {
                    let new_end = tab.editor.selection().end();
                    let delta = new_end as isize - found.end as isize;
                    let adjusted = (scope.end as isize).saturating_add(delta);
                    let new_len = tab.editor.document().len();
                    scope.end = adjusted.max(0).min(new_len as isize) as usize;
                    scope.start = scope.start.min(scope.end);
                }
                let line = tab.editor.document().line_of_offset(found.start);
                format!("已替换第 {} 行的一处匹配", line.saturating_add(1))
            }
            Ok(None) => format!("未找到“{query}”"),
            Err(err) => format!("替换失败：{}（{}）", err, err.code()),
        };
        self.search.message = Some(message);
    }

    /// Replaces every match of the query as a single undo step.
    pub(crate) fn replace_all_matches(&mut self) {
        let query = self.search.query.clone();
        if query.is_empty() {
            self.search.message = Some("请输入要查找的内容".to_owned());
            return;
        }
        self.search.remember_query();
        self.search.remember_replacement();
        let replacement = self.search.replacement.clone();
        let options = self.search.options();
        let scope = self.search_scope();
        if self.search.in_selection && scope.is_none() {
            self.search.message = Some("请先选中要在其中查找的文本".to_owned());
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let len = tab.editor.document().len();
        let range = scope.unwrap_or(0..len);
        let message = match ferrite_core::replace_all_in(
            &mut tab.editor,
            &query,
            &replacement,
            &options,
            range,
        ) {
            Ok(report) => {
                if report.replaced > 0 {
                    tab.column = None;
                }
                format!("已替换 {} 处", report.replaced)
            }
            Err(err) => format!("替换失败：{}（{}）", err, err.code()),
        };
        self.search.message = Some(message);
    }

    /// Marks every match of the query in the active document.
    pub(crate) fn mark_all_matches(&mut self) {
        let query = self.search.query.clone();
        if query.is_empty() {
            self.search.message = Some("请输入要查找的内容".to_owned());
            return;
        }
        self.search.remember_query();
        let options = self.search.options();
        let scope = self.search_scope();
        if self.search.in_selection && scope.is_none() {
            self.search.message = Some("请先选中要在其中查找的文本".to_owned());
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let len = tab.editor.document().len();
        let range = scope.unwrap_or(0..len);
        match ferrite_core::find_all_in(tab.editor.document(), &query, &options, range) {
            Ok(matches) => {
                let count = matches.len();
                tab.set_marks(matches.into_iter().map(|found| found.range()).collect());
                self.search.message = Some(if count == 0 {
                    format!("未找到“{query}”")
                } else {
                    format!("已标记 {count} 处匹配")
                });
            }
            Err(err) => {
                self.search.message = Some(format!("标记失败：{}（{}）", err, err.code()));
            }
        }
    }

    /// Removes all marks from the active document.
    pub(crate) fn clear_marks(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        tab.clear_marks();
        self.search.message = Some("已清除标记".to_owned());
    }

    // ------------------------------------------------------------------
    // Workspace sidebar
    // ------------------------------------------------------------------

    /// Draws the workspace explorer sidebar.
    pub(crate) fn show_workspace_sidebar(&mut self, ctx: &egui::Context) {
        self.show_explorer_panel(ctx);
    }

    // ------------------------------------------------------------------
    // Preferences
    // ------------------------------------------------------------------

    /// Draws the preferences window.
    pub(crate) fn show_preferences_window(&mut self, ctx: &egui::Context) {
        if !self.show_preferences {
            return;
        }
        let palette = self.palette;
        let mut open = self.show_preferences;
        let mut apply = false;
        let mut select_tab: Option<PrefTab> = None;
        egui::Window::new("首选项")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for tab in PrefTab::ALL {
                        let selected = self.prefs_tab == tab;
                        if ui
                            .add(egui::Button::new(tab.label()).selected(selected))
                            .clicked()
                        {
                            select_tab = Some(tab);
                        }
                    }
                });
                if let Some(tab) = select_tab {
                    self.prefs_tab = tab;
                }
                ui.separator();
                egui::Grid::new("ferrite_prefs_grid")
                    .num_columns(2)
                    .spacing([18.0, 10.0])
                    .show(ui, |ui| match self.prefs_tab {
                        PrefTab::General => {
                            ui.label("恢复上次会话（含未保存编辑）")
                                .on_hover_text(
                                    "退出时把打开的标签页、未保存的编辑和未命名文档备份到配置目录的 backup 文件夹，下次启动原样恢复（类似 Notepad++ 的会话快照）",
                                );
                            ui.checkbox(&mut self.config.restore_session, "");
                            ui.end_row();
                            ui.label("大文件阈值");
                            ui.add(
                                egui::DragValue::new(&mut self.config.large_file_threshold_bytes)
                                    .speed(1024.0 * 1024.0)
                                    .range(1024_u64..=(1_u64 << 40))
                                    .suffix(" 字节"),
                            );
                            ui.end_row();
                            ui.label("语法高亮上限");
                            ui.add(
                                egui::DragValue::new(&mut self.config.highlight_limit_bytes)
                                    .speed(1024.0 * 1024.0)
                                    .range(1024_u64..=(1_u64 << 40))
                                    .suffix(" 字节"),
                            );
                            ui.end_row();
                            ui.label("工作区文件夹");
                            let folder = self
                                .config
                                .workspace_folder
                                .as_ref()
                                .map(|path| path.display().to_string())
                                .unwrap_or_else(|| "未设置".to_owned());
                            ui.label(folder);
                            ui.end_row();
                        }
                        PrefTab::Editor => {
                            ui.label("字体大小");
                            ui.add(
                                egui::Slider::new(&mut self.config.font_size, 10.0..=36.0)
                                    .step_by(1.0)
                                    .suffix(" px"),
                            );
                            ui.end_row();
                            ui.label("制表符宽度");
                            ui.add(egui::Slider::new(&mut self.config.tab_width, 1..=8));
                            ui.end_row();
                            ui.label("自动换行");
                            ui.checkbox(&mut self.config.word_wrap, "");
                            ui.end_row();
                            ui.label("显示空白字符");
                            ui.checkbox(&mut self.config.show_whitespace, "");
                            ui.end_row();
                            ui.label("显示行号");
                            ui.checkbox(&mut self.config.show_line_numbers, "");
                            ui.end_row();
                            ui.label("高亮当前行");
                            ui.checkbox(&mut self.config.highlight_current_line, "");
                            ui.end_row();
                            ui.label("显示缩进参考线");
                            ui.checkbox(&mut self.config.show_indent_guides, "");
                            ui.end_row();
                            ui.label("括号自动配对");
                            ui.checkbox(&mut self.config.auto_close_brackets, "");
                            ui.end_row();
                            ui.label("语法高亮");
                            ui.checkbox(&mut self.config.syntax_highlighting, "");
                            ui.end_row();
                        }
                        PrefTab::Appearance => {
                            ui.label("主题");
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut self.config.dark_theme, true, "深色");
                                ui.radio_value(&mut self.config.dark_theme, false, "浅色");
                            });
                            ui.end_row();
                            ui.label("显示工具栏");
                            ui.checkbox(&mut self.config.show_toolbar, "");
                            ui.end_row();
                            ui.label("显示文件夹侧栏");
                            ui.checkbox(&mut self.config.show_workspace, "");
                            ui.end_row();
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("应用").color(Color32::WHITE))
                                .fill(palette.accent),
                        )
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button("关闭").clicked() {
                        apply = true;
                    }
                });
            });
        if apply || !open {
            self.apply_preferences();
            self.show_preferences = false;
        } else {
            self.show_preferences = open;
        }
    }

    // ------------------------------------------------------------------
    // SSH remote files
    // ------------------------------------------------------------------
    /// Draws the SSH connection manager (saved connections + edit form).
    ///
    /// Browsing happens in the persistent remote explorer sidebar, so this
    /// window only creates, edits, selects or deletes saved connections.
    pub(crate) fn show_ssh_window(&mut self, ctx: &egui::Context) {
        if !self.remote.dialog_open {
            return;
        }
        fn ssh_connection_list_row(
            ui: &mut egui::Ui,
            palette: &Palette,
            connection: &ferrite_config::SshConnection,
            selected: bool,
        ) -> egui::Response {
            let width = (ui.available_width() - 46.0).max(80.0);
            let (rect, response) = ui.allocate_exact_size(vec2(width, 42.0), Sense::click());
            if selected {
                ui.painter().rect_filled(rect, 3.0, palette.selection);
            } else if response.hovered() {
                ui.painter().rect_filled(rect, 3.0, palette.hover_bg);
            }
            let text_x = rect.min.x + 10.0;
            crate::explorer_panel::draw_clipped_text(
                ui,
                pos2(text_x, rect.center().y - 7.0),
                rect.right() - 8.0,
                &connection.display_name(),
                FontId::proportional(12.0),
                if selected { palette.accent } else { palette.fg },
            );
            let subtitle = format!(
                "{}:{} · {}",
                connection.host_spec(),
                connection.effective_port(),
                connection.start_path()
            );
            crate::explorer_panel::draw_clipped_text(
                ui,
                pos2(text_x, rect.center().y + 8.0),
                rect.right() - 8.0,
                &subtitle,
                FontId::proportional(10.0),
                palette.tab_inactive_fg,
            );
            response.on_hover_cursor(CursorIcon::PointingHand)
        }
        #[derive(Clone)]
        enum SshAction {
            New,
            Select(u64),
            Delete(u64),
            Save(bool),
            Cancel,
        }
        let palette = self.palette;
        let connections = self.config.ssh_connections.clone();
        let mut open = self.remote.dialog_open;
        let mut action: Option<SshAction> = None;
        egui::Window::new("SSH 远程连接")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(800.0)
            .min_width(720.0)
            .show(ctx, |ui| {
                ui.label(
                    "保存一次连接后，它会像资源管理器一样常驻左侧边栏；随时展开目录、点击远程文件打开、编辑并 Ctrl+S 保存回远端。",
                );
                ui.weak(
                    "通过系统 OpenSSH 连接并复用持久 SFTP 会话，支持 ~/.ssh/config、密钥和 ssh-agent。勾选“记住密码”时密码会明文保存在本机 config.json。",
                );
                ui.add_space(4.0);
                ui.separator();
                let editing_id = self.remote.editing_id;
                ui.columns(2, |columns| {
                    let left = &mut columns[0];
                    left.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("已保存的连接").strong().size(12.0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("+ 新建").clicked() {
                                    action = Some(SshAction::New);
                                }
                            });
                        });
                        ui.add_space(2.0);
                        let confirm_id = ui.id().with("ferrite_ssh_confirm_delete");
                        let mut confirm_delete: Option<u64> =
                            ui.data(|data| data.get_temp::<Option<u64>>(confirm_id).flatten());
                        if connections.is_empty() {
                            ui.weak("还没有保存的连接，请在右侧填写并点击“保存并连接”。");
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("ferrite_ssh_connection_list")
                                .max_height(330.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for connection in &connections {
                                        let selected = editing_id == Some(connection.id)
                                            || (editing_id.is_none()
                                                && self.remote.selected_id == Some(connection.id));
                                        let confirming = confirm_delete == Some(connection.id);
                                        ui.horizontal(|ui| {
                                            if ssh_connection_list_row(
                                                ui,
                                                &palette,
                                                connection,
                                                selected,
                                            )
                                            .on_hover_text("点击载入右侧表单进行编辑")
                                            .clicked()
                                            {
                                                confirm_delete = None;
                                                action = Some(SshAction::Select(connection.id));
                                            }
                                            let delete_label = if confirming { "确认" } else { "删除" };
                                            let delete_button =
                                                egui::Button::new(RichText::new(delete_label).small());
                                            if ui
                                                .add_sized([40.0, 42.0], delete_button)
                                                .on_hover_text(if confirming {
                                                    "再次点击确认删除该连接"
                                                } else {
                                                    "删除已保存的连接"
                                                })
                                                .clicked()
                                            {
                                                if confirming {
                                                    action = Some(SshAction::Delete(connection.id));
                                                    confirm_delete = None;
                                                } else {
                                                    confirm_delete = Some(connection.id);
                                                }
                                            }
                                        });
                                        ui.add_space(2.0);
                                    }
                                });
                            if let Some(id) = confirm_delete {
                                if let Some(connection) =
                                    connections.iter().find(|connection| connection.id == id)
                                {
                                    ui.horizontal(|ui| {
                                        ui.colored_label(
                                            palette.error,
                                            RichText::new(format!(
                                                "再次点击“确认”将删除 {}",
                                                connection.display_name()
                                            ))
                                            .small(),
                                        );
                                        if ui.small_button("取消").clicked() {
                                            confirm_delete = None;
                                        }
                                    });
                                }
                            }
                        }
                        ui.data_mut(|data| {
                            data.insert_temp(confirm_id, confirm_delete);
                        });
                        ui.add_space(6.0);
                        ui.weak("提示：也可在左侧远程资源管理器中右键连接，进行刷新或编辑。");
                    });

                    let right = &mut columns[1];
                    let editing = editing_id.and_then(|id| {
                        connections
                            .iter()
                            .find(|connection| connection.id == id)
                            .map(|connection| connection.display_name())
                    });
                    right.vertical(|ui| {
                        let heading = match &editing {
                            Some(name) => format!("编辑连接 · {name}"),
                            None => "新建连接".to_owned(),
                        };
                        ui.label(RichText::new(heading).strong().size(12.0));
                        ui.add_space(4.0);

                        ui.label(RichText::new("名称（可选）").small().color(palette.tab_inactive_fg));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.remote.name)
                                .desired_width(f32::INFINITY)
                                .hint_text("例如：生产服务器"),
                        );
                        ui.add_space(4.0);

                        ui.label(
                            RichText::new("主机 / ~/.ssh/config 别名 *")
                                .small()
                                .color(palette.tab_inactive_fg),
                        );
                        let host_response = ui.add(
                            egui::TextEdit::singleline(&mut self.remote.host)
                                .desired_width(f32::INFINITY)
                                .hint_text("192.168.0.140 或 myserver"),
                        );
                        if self.remote.focus_host {
                            host_response.request_focus();
                            self.remote.focus_host = false;
                            self.focus_editor = false;
                        }
                        ui.add_space(4.0);

                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("端口")
                                        .small()
                                        .color(palette.tab_inactive_fg),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.remote.port)
                                        .desired_width(68.0)
                                        .hint_text("22"),
                                );
                            });
                            ui.add_space(8.0);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("用户名")
                                        .small()
                                        .color(palette.tab_inactive_fg),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.remote.user)
                                        .desired_width(ui.available_width())
                                        .hint_text("root"),
                                );
                            });
                        });
                        ui.add_space(4.0);

                        ui.label(
                            RichText::new("密码（留空则使用密钥 / ssh-agent）")
                                .small()
                                .color(palette.tab_inactive_fg),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.remote.password)
                                .desired_width(f32::INFINITY)
                                .password(true)
                                .hint_text("未保存密码时，连接会在 ~/.ssh/config 宿主机上尝试无密码登录"),
                        );
                        ui.checkbox(&mut self.remote.save_password, "记住密码（明文保存于本机 config.json）");
                        ui.add_space(4.0);

                        ui.label(
                            RichText::new("起始目录")
                                .small()
                                .color(palette.tab_inactive_fg),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.remote.path)
                                .desired_width(f32::INFINITY)
                                .hint_text("/ 或 /var/www"),
                        );
                        ui.add_space(8.0);

                        if let Some(error) = &self.remote.error {
                            ui.colored_label(palette.error, error);
                            ui.add_space(4.0);
                        }

                        let enter_pressed = ui.input(|input| input.key_pressed(Key::Enter));
                        ui.horizontal(|ui| {
                            if ui.button("保存并连接").clicked() {
                                action = Some(SshAction::Save(true));
                            }
                            if ui.button("仅保存").clicked() {
                                action = Some(SshAction::Save(false));
                            }
                            if ui.button("取消").clicked() {
                                action = Some(SshAction::Cancel);
                            }
                            if enter_pressed {
                                action = Some(SshAction::Save(true));
                            }
                        });
                        ui.add_space(2.0);
                        ui.weak("点击“保存并连接”后会展开该连接的根目录，侧栏保持打开，可继续展开任意子目录并打开文件。");
                    });
                });
            });

        if !open {
            self.remote.dialog_open = false;
            return;
        }
        match action {
            Some(SshAction::New) => {
                self.remote.reset_form();
                self.focus_editor = false;
            }
            Some(SshAction::Select(id)) => {
                if let Some(connection) = self
                    .config
                    .ssh_connections
                    .iter()
                    .find(|connection| connection.id == id)
                    .cloned()
                {
                    self.remote.load_connection(&connection);
                    self.remote.error = None;
                    self.focus_editor = false;
                }
            }
            Some(SshAction::Delete(id)) => self.delete_ssh_connection(id),
            Some(SshAction::Save(connect)) => self.save_ssh_connection(connect),
            Some(SshAction::Cancel) => {
                self.remote.dialog_open = false;
                self.remote.error = None;
            }
            None => {}
        }
    }

    // ------------------------------------------------------------------
    // Command palette
    // ------------------------------------------------------------------

    /// Draws the command palette window when open.
    pub(crate) fn show_palette_window(&mut self, ctx: &egui::Context) {
        if !self.palette_state.open {
            return;
        }
        let entries = self.palette_entries();
        let needle = self.palette_state.query.trim().to_lowercase();
        let filtered: Vec<&PaletteEntry> = entries
            .iter()
            .filter(|entry| {
                needle.is_empty()
                    || entry.title.to_lowercase().contains(&needle)
                    || entry.id.to_lowercase().contains(&needle)
                    || entry.category.to_lowercase().contains(&needle)
            })
            .collect();
        if filtered.is_empty() {
            self.palette_state.selected = 0;
        } else if self.palette_state.selected >= filtered.len() {
            self.palette_state.selected = filtered.len().saturating_sub(1);
        }

        let mut open = self.palette_state.open;
        let mut close_requested = false;
        let mut execute: Option<String> = None;
        egui::Window::new("命令面板")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 80.0))
            .default_width(560.0)
            .show(ctx, |ui| {
                let input_id = egui::Id::new("ferrite_palette_input");
                let response = ui.add(
                    TextEdit::singleline(&mut self.palette_state.query)
                        .id(input_id)
                        .desired_width(f32::INFINITY)
                        .hint_text("输入命令名称…"),
                );
                if std::mem::take(&mut self.palette_state.focus) {
                    response.request_focus();
                }
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    close_requested = true;
                }
                let count = filtered.len();
                if count > 0 {
                    let down = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
                    let up = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
                    if down {
                        self.palette_state.selected = (self.palette_state.selected + 1) % count;
                    }
                    if up {
                        self.palette_state.selected =
                            (self.palette_state.selected + count - 1) % count;
                    }
                }
                let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        if filtered.is_empty() {
                            ui.weak("没有匹配的命令");
                        }
                        for (index, entry) in filtered.iter().enumerate() {
                            let selected = index == self.palette_state.selected;
                            let mut label = format!("{}  ·  {}", entry.title, entry.category);
                            if let Some(shortcut) = &entry.shortcut {
                                label.push_str(&format!("    [{shortcut}]"));
                            }
                            let response = ui.selectable_label(selected, label);
                            if response.clicked() {
                                execute = Some(entry.id.clone());
                            }
                        }
                    });
                if enter {
                    if let Some(entry) = filtered.get(self.palette_state.selected) {
                        execute = Some(entry.id.clone());
                    }
                }
            });
        if !open || close_requested {
            self.palette_state.open = false;
            self.focus_editor = true;
        }
        if let Some(id) = execute {
            self.palette_state.open = false;
            self.focus_editor = true;
            self.run_command(&id);
        }
    }

    fn palette_entries(&self) -> Vec<PaletteEntry> {
        let mut entries: Vec<PaletteEntry> = commands::BUILTIN_COMMANDS
            .iter()
            .map(|command| PaletteEntry {
                id: command.id.to_owned(),
                title: command.title.to_owned(),
                category: command.category.to_owned(),
                shortcut: command.shortcut.map(str::to_owned),
            })
            .collect();
        for command in self.host.registry().iter() {
            entries.push(PaletteEntry {
                id: command.id().to_owned(),
                title: command.title().to_owned(),
                category: command.category().to_owned(),
                shortcut: command.shortcut().map(str::to_owned),
            });
        }
        entries
    }

    // ------------------------------------------------------------------
    // Go to line
    // ------------------------------------------------------------------

    /// Draws the go-to-line window when open.
    /// Compact modal shown when creating a file from an explorer folder.
    pub(crate) fn show_entry_dialog(&mut self, ctx: &egui::Context) {
        let Some(preview) = self.entry_dialog.as_ref() else {
            return;
        };
        let palette = self.palette;
        let kind = preview.kind;
        let (title, hint, button_label) = match kind {
            EntryDialogKind::NewFile => ("新建文件", "输入文件名，例如 notes.txt", "创建"),
            EntryDialogKind::NewFolder => ("新建文件夹", "输入文件夹名，例如 docs", "创建"),
            EntryDialogKind::Rename => ("重命名", "输入新名称", "重命名"),
            EntryDialogKind::MoveTo => ("移动到…", "输入目标目录，例如 /opt/app", "移动"),
            EntryDialogKind::CopyTo => ("复制到…", "输入目标目录，例如 /opt/app", "复制"),
        };
        let prefix = match kind {
            EntryDialogKind::Rename | EntryDialogKind::MoveTo | EntryDialogKind::CopyTo => "源",
            _ => "位置",
        };
        let path_label = match &preview.target {
            EntryTarget::Local(path) => format!("{prefix}：{}", path.display()),
            EntryTarget::Remote {
                connection_id,
                path,
            } => {
                let connection = self
                    .config
                    .ssh_connections
                    .iter()
                    .find(|connection| connection.id == *connection_id);
                match connection {
                    Some(connection) => {
                        format!("{prefix}：{} · {}", connection.display_name(), path)
                    }
                    None => format!("{prefix}：远程连接 #{connection_id} · {path}"),
                }
            }
        };
        let mut cancel = false;
        let mut submit = false;
        {
            let Some(dialog) = self.entry_dialog.as_mut() else {
                return;
            };
            egui::Window::new(title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_TOP, vec2(0.0, 110.0))
                .show(ctx, |ui| {
                    ui.set_min_width(360.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&path_label)
                                .size(11.5)
                                .color(palette.tab_inactive_fg),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&path_label);
                    ui.add_space(4.0);
                    let input_id = egui::Id::new("ferrite_entry_dialog_input");
                    let response = ui.add(
                        TextEdit::singleline(&mut dialog.input)
                            .id(input_id)
                            .desired_width(f32::INFINITY)
                            .hint_text(hint),
                    );
                    if std::mem::take(&mut dialog.focus) {
                        response.request_focus();
                    }
                    if response.changed() {
                        dialog.error = None;
                    }
                    let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        cancel = true;
                    }
                    if let Some(error) = &dialog.error {
                        ui.add_space(3.0);
                        ui.colored_label(palette.error, error);
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button(button_label).clicked() || enter {
                            submit = true;
                        }
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                    });
                });
        }
        if cancel {
            self.entry_dialog = None;
            self.focus_editor = true;
            return;
        }
        if submit {
            let Some(dialog) = self.entry_dialog.as_ref() else {
                return;
            };
            let kind = dialog.kind;
            let target = dialog.target.clone();
            let input = dialog.input.clone();
            match self.submit_entry_dialog(kind, &target, &input) {
                Ok(()) => {
                    self.entry_dialog = None;
                    self.focus_editor = true;
                }
                Err(error) => {
                    if let Some(dialog) = self.entry_dialog.as_mut() {
                        dialog.error = Some(error.clone());
                        dialog.focus = true;
                    }
                    self.status_message = error;
                }
            }
        }
    }

    /// Shows the modal confirmation for destructive explorer actions.
    pub(crate) fn show_action_confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.confirm_dialog.clone() else {
            return;
        };
        let palette = self.palette;
        let mut choice: Option<bool> = None;
        match &dialog {
            ConfirmDialog::DeleteEntry(info) => {
                let (name, location) = match &info.target {
                    EntryTarget::Local(path) => (
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string()),
                        format!("本地：{}", path.display()),
                    ),
                    EntryTarget::Remote {
                        connection_id,
                        path,
                    } => {
                        let connection = self
                            .config
                            .ssh_connections
                            .iter()
                            .find(|connection| connection.id == *connection_id);
                        let server = connection
                            .map(|connection| connection.display_name())
                            .unwrap_or_else(|| format!("远程连接 #{connection_id}"));
                        (
                            crate::remote::remote_name(path).to_owned(),
                            format!("远程：{server} · {path}"),
                        )
                    }
                };
                let is_local = matches!(&info.target, EntryTarget::Local(_));
                let noun = if info.is_dir { "文件夹" } else { "文件" };
                egui::Window::new("确认删除")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_TOP, vec2(0.0, 110.0))
                    .show(ctx, |ui| {
                        ui.set_min_width(380.0);
                        if is_local {
                            ui.label(format!("确定要将{noun}“{name}”移到回收站吗？"));
                        } else {
                            ui.label(format!("确定要永久删除{noun}“{name}”吗？"));
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(&location)
                                    .size(11.5)
                                    .color(palette.tab_inactive_fg),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&location);
                        ui.add_space(4.0);
                        if is_local {
                            if info.is_dir {
                                ui.colored_label(
                                    palette.accent,
                                    "本地文件夹会整体移到系统回收站，可从回收站恢复。",
                                );
                            } else {
                                ui.colored_label(
                                    palette.accent,
                                    "本地文件会移到系统回收站，可从回收站恢复。",
                                );
                            }
                        } else if info.is_dir {
                            ui.colored_label(
                                palette.accent,
                                "远程文件夹及其中的所有内容将被递归删除，此操作不可撤销。",
                            );
                        } else {
                            ui.colored_label(palette.accent, "远程删除不可撤销。");
                        }
                        if info.open_tabs > 0 {
                            ui.label(format!("有 {} 个已打开的文件将同时关闭。", info.open_tabs));
                        }
                        if info.dirty_tabs > 0 {
                            ui.colored_label(
                                palette.error,
                                format!(
                                    "其中 {} 个有未保存的更改，关闭后这些更改将丢失。",
                                    info.dirty_tabs
                                ),
                            );
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let label = if is_local {
                                "移到回收站"
                            } else {
                                "删除"
                            };
                            if ui.button(label).clicked() {
                                choice = Some(true);
                            }
                            if ui.button("取消").clicked() {
                                choice = Some(false);
                            }
                        });
                        if ui.input(|i| i.key_pressed(Key::Escape)) {
                            choice = Some(false);
                        }
                    });
            }
            ConfirmDialog::DeleteConnection { name, .. } => {
                egui::Window::new("删除 SSH 连接")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(Align2::CENTER_TOP, vec2(0.0, 110.0))
                    .show(ctx, |ui| {
                        ui.set_min_width(340.0);
                        ui.label(format!("确定要删除 SSH 连接“{name}”吗？"));
                        ui.colored_label(
                            palette.accent,
                            "仅移除此保存的连接与浏览缓存，不会删除服务器上的文件。",
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.button("删除连接").clicked() {
                                choice = Some(true);
                            }
                            if ui.button("取消").clicked() {
                                choice = Some(false);
                            }
                        });
                        if ui.input(|i| i.key_pressed(Key::Escape)) {
                            choice = Some(false);
                        }
                    });
            }
        }
        if let Some(confirmed) = choice {
            self.confirm_dialog = None;
            if confirmed {
                self.apply_confirm_dialog(dialog);
            } else {
                self.focus_editor = true;
            }
        }
    }

    pub(crate) fn show_goto_window(&mut self, ctx: &egui::Context) {
        if !self.goto.open {
            return;
        }
        let palette = self.palette;
        let mut close = false;
        egui::Window::new("跳转到行")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 120.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("行号：");
                    let input_id = egui::Id::new("ferrite_goto_input");
                    let response = ui.add(
                        TextEdit::singleline(&mut self.goto.input)
                            .id(input_id)
                            .desired_width(120.0)
                            .hint_text("例如 42"),
                    );
                    if std::mem::take(&mut self.goto.focus) {
                        response.request_focus();
                    }
                    let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui.button("跳转").clicked() || enter) && self.goto_perform() {
                        close = true;
                    }
                    if ui.button("取消").clicked() {
                        close = true;
                    }
                });
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    close = true;
                }
                if let Some(error) = &self.goto.error {
                    ui.colored_label(palette.error, error);
                }
                ui.label(
                    RichText::new(format!(
                        "当前文档共 {} 行",
                        self.active_tab()
                            .map(|tab| tab.editor.document().line_count())
                            .unwrap_or(0)
                    ))
                    .weak(),
                );
            });
        if close {
            self.goto.open = false;
            self.focus_editor = true;
        }
    }

    /// Applies the go-to-line input; returns `true` when the window can close.
    fn goto_perform(&mut self) -> bool {
        let input = self.goto.input.trim().to_owned();
        let Ok(line) = input.parse::<usize>() else {
            self.goto.error = Some("请输入有效的行号".to_owned());
            return false;
        };
        let Some(tab) = self.tabs.get_mut(self.active) else {
            self.goto.error = Some("没有打开的文档".to_owned());
            return false;
        };
        match tab.editor.go_to_line(line) {
            Ok(_) => {
                tab.reveal_caret = true;
                self.goto.error = None;
                true
            }
            Err(err) => {
                let count = tab.editor.document().line_count();
                self.goto.error = Some(format!(
                    "行号 {} 超出范围（{}，共 {} 行）",
                    line,
                    err.code(),
                    count
                ));
                false
            }
        }
    }

    // ------------------------------------------------------------------
    // About, plugin manager, shortcuts
    // ------------------------------------------------------------------

    /// Draws the about, plugin-manager and shortcut windows.
    pub(crate) fn show_info_windows(&mut self, ctx: &egui::Context) {
        let palette = self.palette;
        if self.show_about {
            let mut open = true;
            egui::Window::new("关于 Ferrite")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.heading("Ferrite");
                    ui.label(format!("版本 {}", crate::app_version()));
                    ui.add_space(4.0);
                    ui.label("使用 Rust 与 egui/eframe 构建的现代文本编辑器。");
                    ui.separator();
                    ui.label("引擎：piece table + mmap 惰性读取 + 增量行索引");
                    ui.label("高亮：数据驱动的语言定义与增量行级缓存");
                    ui.label("界面：自绘矢量图标、可换主题、文件夹工作区与多标签页");
                    ui.label(format!("已注册语言：{} 种", self.registry.len()));
                    ui.label(format!(
                        "插件：{} 个，插件命令：{} 条",
                        self.host.manifests().len(),
                        self.host.registry().len()
                    ));
                    ui.separator();
                    ui.label("快捷键：Ctrl+N 新建 · Ctrl+O 打开 · Ctrl+S 保存 · Ctrl+F 查找 · Ctrl+Shift+P 命令面板");
                });
            self.show_about = open;
        }

        if self.show_plugins {
            let mut open = true;
            let manifests: Vec<String> = self
                .host
                .manifests()
                .iter()
                .map(|manifest| {
                    format!(
                        "{}  v{}  —  {}",
                        manifest.name, manifest.version, manifest.description
                    )
                })
                .collect();
            let commands: Vec<String> = self
                .host
                .registry()
                .iter()
                .map(|command| {
                    format!(
                        "{}  [{}]  {}",
                        command.title(),
                        command.category(),
                        command.id()
                    )
                })
                .collect();
            let errors: Vec<String> = self
                .host
                .errors()
                .iter()
                .map(|err| format!("{}（{}）", err, err.code()))
                .collect();
            let packs: Vec<String> = self
                .plugin_packs
                .iter()
                .map(|pack| {
                    format!(
                        "{}  v{}  —  {}",
                        pack.manifest.name, pack.manifest.version, pack.manifest.description
                    )
                })
                .collect();
            egui::Window::new("插件管理")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(460.0)
                .show(ctx, |ui| {
                    ui.heading("原生插件");
                    if manifests.is_empty() {
                        ui.weak("没有加载原生插件");
                    }
                    for line in &manifests {
                        ui.label(line);
                    }
                    ui.separator();
                    ui.heading("插件命令");
                    if commands.is_empty() {
                        ui.weak("没有注册命令");
                    }
                    for line in &commands {
                        ui.label(line);
                    }
                    ui.separator();
                    ui.heading("资源包与语言包");
                    if packs.is_empty() {
                        ui.weak(
                            "未发现资源包（将 plugin.json 与 languages/*.json 放入用户插件目录）",
                        );
                    }
                    for line in &packs {
                        ui.label(line);
                    }
                    if !errors.is_empty() {
                        ui.separator();
                        ui.heading("加载错误");
                        for line in &errors {
                            ui.colored_label(palette.error, line);
                        }
                    }
                });
            self.show_plugins = open;
        }

        if self.show_shortcuts {
            let mut open = true;
            egui::Window::new("键盘快捷键")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(460.0)
                        .show(ui, |ui| {
                            egui::Grid::new("ferrite_shortcut_grid")
                                .num_columns(2)
                                .spacing([24.0, 6.0])
                                .show(ui, |ui| {
                                    for (action, keys) in SHORTCUTS {
                                        ui.label(*action);
                                        ui.monospace(*keys);
                                        ui.end_row();
                                    }
                                });
                        });
                });
            self.show_shortcuts = open;
        }
    }

    // ------------------------------------------------------------------
    // Unsaved-changes confirmation
    // ------------------------------------------------------------------

    /// Draws the unsaved-changes confirmation dialog.
    pub(crate) fn show_confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_tab else {
            return;
        };
        let name = self
            .tab_index(id)
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.display_name.clone())
            .unwrap_or_default();
        let mut choice: Option<ConfirmChoice> = None;
        egui::Window::new("未保存的更改")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(format!("“{name}”有未保存的更改，是否保存？"));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("保存").clicked() {
                        choice = Some(ConfirmChoice::Save);
                    }
                    if ui.button("不保存").clicked() {
                        choice = Some(ConfirmChoice::Discard);
                    }
                    if ui.button("取消").clicked() {
                        choice = Some(ConfirmChoice::Cancel);
                    }
                });
            });
        let ctx = ctx.clone();
        match choice {
            Some(ConfirmChoice::Save) => self.confirm_save(&ctx),
            Some(ConfirmChoice::Discard) => self.confirm_discard(&ctx),
            Some(ConfirmChoice::Cancel) => self.confirm_cancel(),
            None => {}
        }
    }

    /// Draws the prompt shown when an open local file changed on disk.
    pub(crate) fn show_external_change_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.external_dialog.clone() else {
            return;
        };
        let mut reload = false;
        let mut keep = false;
        let mut close = false;
        let title = if dialog.deleted {
            "文件已在外部删除"
        } else {
            "文件已在外部修改"
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                if dialog.deleted {
                    ui.label(format!(
                        "“{}”已从磁盘上删除。保存当前标签页会重新创建该文件。",
                        dialog.display_name
                    ));
                } else {
                    ui.label(format!(
                        "“{}”自上次打开或保存后已被其他程序修改。",
                        dialog.display_name
                    ));
                }
                if dialog.dirty {
                    ui.label("当前标签页有未保存的更改，重新加载会丢弃这些更改。");
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if dialog.deleted {
                        if ui.button("保留当前内容").clicked() {
                            keep = true;
                        }
                        if ui.button("关闭标签页").clicked() {
                            close = true;
                        }
                    } else {
                        let reload_label = if dialog.dirty {
                            "放弃修改并重新加载"
                        } else {
                            "重新加载"
                        };
                        if ui.button(reload_label).clicked() {
                            reload = true;
                        }
                        if ui.button("保留当前内容").clicked() {
                            keep = true;
                        }
                    }
                });
            });
        if reload {
            self.external_dialog = None;
            self.reload_tab_discarding_changes(dialog.tab_id);
        } else if keep {
            self.external_dialog = None;
            self.status_message = format!("已保留当前内容：{}", dialog.path.display());
        } else if close {
            self.external_dialog = None;
            if let Some(index) = self.tab_index(dialog.tab_id) {
                self.request_close_tab_at(index);
            }
        }
    }

    /// Draws the prompt shown when saving would overwrite an external edit.
    pub(crate) fn show_save_conflict_dialog(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.save_conflict.clone() else {
            return;
        };
        let mut overwrite = false;
        let mut save_as = false;
        let mut cancel = false;
        let title = if dialog.readonly {
            "保存只读文件"
        } else {
            "保存冲突：文件已在外部修改"
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.set_min_width(380.0);
                if dialog.readonly {
                    ui.label(format!("“{}”当前是只读文件。", dialog.display_name));
                    ui.label("保存时会临时清除只读属性，保存完成后再恢复。");
                } else {
                    ui.label(format!(
                        "“{}”自上次打开或保存后已被其他程序修改。",
                        dialog.display_name
                    ));
                    ui.label("直接保存会用当前编辑器内容覆盖磁盘上的新内容。");
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(dialog.path.display().to_string())
                            .size(11.5)
                            .color(self.palette.tab_inactive_fg),
                    )
                    .truncate(),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("仍然保存").clicked() {
                        overwrite = true;
                    }
                    if ui.button("另存为…").clicked() {
                        save_as = true;
                    }
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                });
            });
        if overwrite {
            self.confirm_save_conflict_overwrite();
        } else if save_as {
            self.confirm_save_conflict_save_as();
        } else if cancel {
            self.save_conflict = None;
            self.status_message = format!("已取消保存：{}", dialog.path.display());
        }
    }

    /// Update dialog: check the release endpoint, download a verified
    /// installer, then launch it silently and close Ferrite for replacement.
    pub(crate) fn show_update_window(&mut self, ctx: &egui::Context) {
        use crate::updater::UpdatePhase;

        if !self.update.open {
            return;
        }
        let mut open = true;
        let mut check = false;
        let mut download = false;
        let mut install_path: Option<std::path::PathBuf> = None;
        egui::Window::new("检查更新")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(430.0)
            .show(ctx, |ui| {
                ui.heading(format!("Ferrite {}", crate::app_version()));
                ui.add_space(4.0);
                match &self.update.phase {
                    UpdatePhase::Idle => {
                        ui.label("点击“检查更新”获取最新版本信息。");
                    }
                    UpdatePhase::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("正在检查更新…");
                        });
                    }
                    UpdatePhase::UpToDate => {
                        ui.label("当前已是最新版本。");
                    }
                    UpdatePhase::Available(manifest) => {
                        ui.label(
                            egui::RichText::new(format!("发现新版本 {}", manifest.version))
                                .strong(),
                        );
                        if !manifest.build_time.is_empty() {
                            ui.label(format!("发布时间：{}", manifest.build_time));
                        }
                        if !manifest.notes.is_empty() {
                            ui.add_space(4.0);
                            ui.label("更新说明：");
                            for note in manifest.notes.lines().filter(|n| !n.trim().is_empty()) {
                                ui.label(format!("• {note}"));
                            }
                        }
                        ui.add_space(4.0);
                        ui.label(format!(
                            "安装包大小：{:.2} MB",
                            manifest.installer_size as f64 / (1024.0 * 1024.0)
                        ));
                        if let Some(portable) = &manifest.portable_url {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("绿色版：");
                                ui.hyperlink_to(portable, portable);
                            });
                        }
                    }
                    UpdatePhase::Downloading { downloaded, total } => {
                        let fraction = if *total > 0 {
                            (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        ui.add(
                            egui::ProgressBar::new(fraction)
                                .text(format!(
                                    "{:.2} / {:.2} MB",
                                    *downloaded as f64 / (1024.0 * 1024.0),
                                    *total as f64 / (1024.0 * 1024.0)
                                ))
                                .animate(true),
                        );
                        ui.label("正在下载更新安装包并校验 SHA-256…");
                    }
                    UpdatePhase::Ready { manifest, path } => {
                        ui.label(
                            egui::RichText::new(format!(
                                "新版本 {} 已下载并通过 SHA-256 校验",
                                manifest.version
                            ))
                            .strong(),
                        );
                        ui.label(path.display().to_string());
                        ui.add_space(4.0);
                        ui.label("点击“安装并重启”将关闭 Ferrite，静默安装并重新打开。");
                        if !manifest.notes.is_empty() {
                            ui.add_space(4.0);
                            for note in manifest.notes.lines().filter(|n| !n.trim().is_empty()) {
                                ui.label(format!("• {note}"));
                            }
                        }
                    }
                    UpdatePhase::Error(err) => {
                        ui.colored_label(
                            egui::Color32::from_rgb(220, 80, 80),
                            format!("更新失败：{err}"),
                        );
                    }
                }
                if let Some(notice) = &self.update.notice {
                    ui.add_space(6.0);
                    ui.label(notice);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let busy = matches!(
                        self.update.phase,
                        UpdatePhase::Checking | UpdatePhase::Downloading { .. }
                    );
                    if ui
                        .add_enabled(!busy, egui::Button::new("检查更新"))
                        .clicked()
                    {
                        check = true;
                    }
                    if matches!(self.update.phase, UpdatePhase::Available(_))
                        && ui.button("下载并安装").clicked()
                    {
                        download = true;
                    }
                    if let UpdatePhase::Ready { path, .. } = &self.update.phase {
                        if ui.button("安装并重启").clicked() {
                            install_path = Some(path.clone());
                        }
                    }
                    if ui.button("关闭").clicked() {
                        check = false;
                        download = false;
                        install_path = None;
                        self.update.open = false;
                    }
                });
            });
        self.update.open = open;
        if check {
            self.start_update_check();
        }
        if download {
            self.start_update_download();
        }
        if let Some(path) = install_path {
            self.install_downloaded_update(&path);
        }
    }
}

/// One entry shown in the command palette.
struct PaletteEntry {
    id: String,
    title: String,
    category: String,
    shortcut: Option<String>,
}

enum ConfirmChoice {
    Save,
    Discard,
    Cancel,
}

/// Leading graphic in a drop-down menu row.
#[derive(Debug, Clone, Copy)]
enum MenuLeading {
    /// A vector icon painted in the leading column.
    Icon(Icon),
    /// A check mark painted when the entry is the selected one (radio list).
    Check,
    /// Nothing in the leading column.
    None,
}

/// One row of a drop-down menu, painted by [`menu_row`].
struct MenuRow<'a> {
    /// Row label.
    label: &'a str,
    /// Right-aligned shortcut hint, if any.
    shortcut: Option<&'a str>,
    /// Graphic shown in the leading column.
    leading: MenuLeading,
    /// Toggle state for rows that show a trailing check mark; `None` for
    /// ordinary commands.
    checked: Option<bool>,
    /// Whether the entry accepts clicks.
    enabled: bool,
}

/// Persistent hover state of a custom submenu row.
#[derive(Debug, Clone, Copy, Default)]
struct SubmenuState {
    /// Whether the submenu popup is currently shown.
    open: bool,
    /// Pass number when the submenu was last evaluated.
    last_pass: u64,
    /// UI time when the pointer last touched the row or its popup.
    hovered_at: f64,
}

/// Seconds a submenu stays open after the pointer leaves both the row and the
/// popup, so diagonal travel into the popup does not dismiss it.
const SUBMENU_GRACE_SECONDS: f64 = 0.22;

/// Paints one row of a drop-down menu with vector icon, label, optional
/// trailing check mark and right-aligned shortcut hint.
fn menu_row(ui: &mut egui::Ui, palette: &Palette, row: MenuRow<'_>) -> egui::Response {
    let font = FontId::proportional(MENU_FONT_SIZE);
    let label_color = if row.enabled {
        palette.fg
    } else {
        palette.gutter_fg
    };
    let shortcut_color = if row.enabled {
        palette.tab_inactive_fg
    } else {
        palette.gutter_fg
    };
    let label_galley = ui
        .painter()
        .layout_no_wrap(row.label.to_owned(), font.clone(), label_color);
    let shortcut_galley = row.shortcut.map(|text| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font, shortcut_color)
    });
    let trailing_check = matches!(row.leading, MenuLeading::Icon(_)) && row.checked.is_some();
    let shortcut_width = shortcut_galley
        .as_ref()
        .map_or(0.0, |galley| galley.size().x);
    let mut width = MENU_ROW_PAD + MENU_ICON_COLUMN + MENU_LABEL_GAP + label_galley.size().x;
    if trailing_check {
        width += MENU_CHECK_GAP + MENU_CHECK_COLUMN;
    }
    if shortcut_galley.is_some() {
        width += MENU_TRAILING_GAP + shortcut_width;
    }
    width += MENU_ROW_RIGHT_PAD;
    let sense = if row.enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (_, response) = ui.allocate_exact_size(vec2(width, MENU_ROW_HEIGHT), sense);
    // Justified menu layouts stretch widgets to the menu width; paint across
    // the whole allocated rect so hover and right-aligned hints line up.
    let rect = response.rect;
    let hovered = row.enabled && response.hovered();
    let pressed = row.enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();
    if pressed {
        painter.rect_filled(rect, 4.0, palette.pressed_bg);
    } else if hovered {
        painter.rect_filled(rect, 4.0, palette.hover_bg);
    }
    let icon_center = pos2(
        rect.left() + MENU_ROW_PAD + MENU_ICON_COLUMN * 0.5,
        rect.center().y,
    );
    let icon_rect = Rect::from_center_size(icon_center, vec2(MENU_ICON_SIZE, MENU_ICON_SIZE));
    let icon_color = if !row.enabled {
        palette.gutter_fg
    } else if hovered {
        palette.fg
    } else {
        palette.tab_inactive_fg
    };
    match row.leading {
        MenuLeading::Icon(icon) => paint_icon(painter, icon_rect, icon, icon_color),
        MenuLeading::Check => {
            if row.checked == Some(true) {
                let color = if row.enabled {
                    palette.accent
                } else {
                    palette.gutter_fg
                };
                paint_check_mark(
                    painter,
                    Rect::from_center_size(icon_center, vec2(12.0, 12.0)),
                    color,
                );
            }
        }
        MenuLeading::None => {}
    }
    let label_pos = pos2(
        rect.left() + MENU_ROW_PAD + MENU_ICON_COLUMN + MENU_LABEL_GAP,
        rect.center().y - label_galley.size().y * 0.5,
    );
    painter.galley(label_pos, label_galley, label_color);
    let mut cursor = rect.right() - MENU_ROW_RIGHT_PAD;
    if let Some(galley) = shortcut_galley {
        let pos = pos2(
            cursor - galley.size().x,
            rect.center().y - galley.size().y * 0.5,
        );
        painter.galley(pos, galley, shortcut_color);
        cursor -= shortcut_width + MENU_TRAILING_GAP;
    }
    if trailing_check && row.checked == Some(true) {
        cursor -= MENU_CHECK_COLUMN;
        let check_rect = Rect::from_center_size(
            pos2(cursor + MENU_CHECK_COLUMN * 0.5, rect.center().y),
            vec2(12.0, 12.0),
        );
        paint_check_mark(painter, check_rect, palette.accent);
    }
    response
}

/// Draws one menu entry bound to a built-in command, with its icon.
fn menu_command(ui: &mut egui::Ui, app: &mut FerriteApp, id: &str) {
    menu_command_row(ui, app, id, None);
}

/// Draws one menu entry with a trailing check mark reflecting a toggle state.
fn menu_toggle(ui: &mut egui::Ui, app: &mut FerriteApp, id: &str, checked: bool) {
    menu_command_row(ui, app, id, Some(checked));
}

/// Shared implementation of [`menu_command`] and [`menu_toggle`].
fn menu_command_row(ui: &mut egui::Ui, app: &mut FerriteApp, id: &str, checked: Option<bool>) {
    let Some(command) = commands::find_builtin(id) else {
        return;
    };
    let palette = app.palette;
    let enabled = app.command_enabled(id);
    let response = menu_row(
        ui,
        &palette,
        MenuRow {
            label: command.title,
            shortcut: command.shortcut,
            leading: MenuLeading::Icon(menu_icon(id)),
            checked,
            enabled,
        },
    );
    if enabled && response.clicked() {
        ui.close_menu();
        app.run_command(id);
    }
}

/// Draws a plain menu row with an optional icon for actions that are not
/// built-in commands.
fn menu_action(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> egui::Response {
    menu_row(
        ui,
        palette,
        MenuRow {
            label,
            shortcut: None,
            leading: icon.map_or(MenuLeading::None, MenuLeading::Icon),
            checked: None,
            enabled,
        },
    )
}

/// Draws one entry of a radio-style menu list, with a leading check mark when
/// `selected` is true.
fn menu_choice(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    menu_row(
        ui,
        palette,
        MenuRow {
            label,
            shortcut: None,
            leading: MenuLeading::Check,
            checked: Some(selected),
            enabled,
        },
    )
}

/// Bounds of the recent-files submenu popup from its latest frame, used to
/// resolve a press before the parent menu's own close handling runs.
#[derive(Debug, Clone)]
struct RecentPopupHit {
    /// Pass number when the popup was last drawn.
    last_pass: u64,
    /// Outer bounds of the popup.
    rect: Rect,
    /// Bounds of each recent-file row, in list order.
    rows: Vec<Rect>,
}

/// Id under which [`RecentPopupHit`] is stored in egui memory.
fn recent_popup_hit_id() -> egui::Id {
    egui::Id::new("ferrite_recent_popup_hit")
}

/// Draws the recent-files submenu row and its hover popup.
fn recent_submenu(ui: &mut egui::Ui, app: &mut FerriteApp) {
    let palette = app.palette;
    let recent = app.config.recent_files.clone();
    let id = ui.make_persistent_id("ferrite_recent_submenu");
    let pass = ui.ctx().cumulative_pass_nr();
    let now = ui.input(|input| input.time);
    let mut state = ui
        .ctx()
        .data(|data| data.get_temp::<SubmenuState>(id))
        .unwrap_or_default();
    // The menu closure only runs while the parent menu is open; a gap in
    // pass numbers means it was closed (and possibly reopened) meanwhile.
    if pass > state.last_pass.saturating_add(1) {
        state.open = false;
    }
    state.last_pass = pass;
    let row = menu_row(
        ui,
        &palette,
        MenuRow {
            label: "最近打开",
            shortcut: None,
            leading: MenuLeading::Icon(Icon::Recent),
            checked: None,
            enabled: true,
        },
    );
    let row_hovered = row.hovered();
    if row_hovered {
        state.open = true;
        state.hovered_at = now;
    }
    if state.open {
        let pos = pos2(row.rect.right(), row.rect.top() - 4.0);
        let mut rows = Vec::with_capacity(recent.len());
        let area = egui::Area::new(id.with("popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    menu_popup_rows(ui, 224.0, |ui| {
                        if recent.is_empty() {
                            menu_action(ui, &palette, None, "暂无记录", false);
                            return;
                        }
                        for path in &recent {
                            let label = path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string());
                            let response = menu_row(
                                ui,
                                &palette,
                                MenuRow {
                                    label: &label,
                                    shortcut: None,
                                    leading: MenuLeading::Icon(Icon::File),
                                    checked: None,
                                    enabled: true,
                                },
                            )
                            .on_hover_text(path.display().to_string());
                            rows.push(response.rect);
                        }
                    });
                });
            });
        let popup_rect = area.response.rect;
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                recent_popup_hit_id(),
                RecentPopupHit {
                    last_pass: pass,
                    rect: popup_rect,
                    rows,
                },
            );
        });
        // The popup lives on its own foreground layer, so test the raw
        // pointer position against its rect instead of the menu layer.
        let popup_hovered = ui.ctx().input(|input| {
            input
                .pointer
                .hover_pos()
                .is_some_and(|pos| popup_rect.contains(pos))
        });
        if popup_hovered {
            state.hovered_at = now;
        }
        if !row_hovered && !popup_hovered {
            let remaining = SUBMENU_GRACE_SECONDS - (now - state.hovered_at);
            if remaining <= 0.0 {
                state.open = false;
                // Repaint once more so the popup disappears without waiting
                // for the next input event.
                ui.ctx().request_repaint();
            } else {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(remaining));
            }
        }
    }
    ui.ctx().data_mut(|data| data.insert_temp(id, state));
}

/// Opens the recent file under the pointer when the submenu popup is pressed.
///
/// The popup is a plain foreground area outside the menu's hit region, so
/// egui closes the parent menu on the press frame before any row receives a
/// release; resolving the press up front keeps clicks working.
fn handle_recent_popup_press(ctx: &egui::Context, app: &mut FerriteApp) {
    let Some(hit) = ctx.data(|data| data.get_temp::<RecentPopupHit>(recent_popup_hit_id())) else {
        return;
    };
    let pass = ctx.cumulative_pass_nr();
    if pass > hit.last_pass.saturating_add(1) {
        return;
    }
    let pressed = ctx.input(|input| input.pointer.any_pressed() && input.pointer.primary_down());
    if !pressed {
        return;
    }
    let Some(pos) = ctx.input(|input| input.pointer.interact_pos()) else {
        return;
    };
    if !hit.rect.contains(pos) {
        return;
    }
    let Some(index) = hit.rows.iter().position(|row| row.contains(pos)) else {
        return;
    };
    if let Some(path) = app.config.recent_files.get(index).cloned() {
        app.open_file(&path);
    }
}

/// Returns the icon shown next to each built-in command in menus.
fn menu_icon(id: &str) -> Icon {
    match id {
        "file.new" => Icon::New,
        "file.open" => Icon::Open,
        "file.open_folder" => Icon::Folder,
        "file.open_ssh" => Icon::Open,
        "file.reload" => Icon::Refresh,
        "file.reopen_closed" => Icon::Refresh,
        "file.run" => Icon::Play,
        "file.save" | "file.save_as" => Icon::Save,
        "file.save_all" => Icon::SaveAll,
        "file.close_tab"
        | "file.close_left"
        | "file.close_right"
        | "file.close_others"
        | "file.close_all"
        | "file.close_unchanged" => Icon::Close,
        "file.open_containing_folder" => Icon::Folder,
        "file.exit" => Icon::Exit,
        "edit.undo" => Icon::Undo,
        "edit.redo" => Icon::Redo,
        "edit.cut" => Icon::Cut,
        "edit.copy" | "edit.copy_path" | "edit.copy_filename" | "edit.copy_directory" => Icon::Copy,
        "edit.paste" => Icon::Paste,
        "edit.delete" => Icon::Delete,
        "edit.select_all" => Icon::SelectAll,
        "edit.duplicate_line" => Icon::DuplicateLine,
        "edit.delete_line" => Icon::DeleteLine,
        "edit.move_line_up" => Icon::MoveLineUp,
        "edit.move_line_down" => Icon::MoveLineDown,
        "edit.toggle_comment" => Icon::Comment,
        "edit.toggle_column_mode" => Icon::ColumnMode,
        "edit.indent" => Icon::Indent,
        "edit.unindent" => Icon::Unindent,
        "edit.upper_case" => Icon::UpperCase,
        "edit.lower_case" => Icon::LowerCase,
        "edit.invert_case" | "edit.proper_case" => Icon::UpperCase,
        "edit.trim_trailing_whitespace" | "edit.trim_leading_whitespace" => Icon::Eraser,
        "edit.sort_lines_asc" | "edit.sort_lines_ci_asc" => Icon::SortAsc,
        "edit.sort_lines_desc" | "edit.sort_lines_ci_desc" => Icon::SortDesc,
        "edit.join_lines" | "edit.remove_duplicate_lines" => Icon::DuplicateLine,
        "edit.indent_to_spaces" | "edit.indent_to_tabs" => Icon::Indent,
        "edit.select_next_occurrence" => Icon::ColumnMode,
        "edit.match_bracket" => Icon::Comment,
        "edit.clipboard_history" => Icon::Paste,
        "search.select_all_matches" => Icon::SelectAll,
        "view.split_toggle" => Icon::Sidebar,
        "file.compare_with_disk" => Icon::Format,
        "file.repair_associations" => Icon::Settings,
        "file.default_apps_settings" => Icon::Folder,
        "help.check_update" => Icon::Refresh,
        "edit.fold_toggle" => Icon::Fold,
        "edit.fold_all" => Icon::FoldAll,
        "edit.unfold_all" => Icon::UnfoldAll,
        "edit.format_document" => Icon::Format,
        "edit.minify_document" => Icon::Minify,
        "edit.find" => Icon::Find,
        "edit.replace" => Icon::Replace,
        "edit.goto_line" => Icon::GotoLine,
        "edit.command_palette" => Icon::Command,
        "search.find_next" => Icon::FindNext,
        "search.find_prev" => Icon::FindPrev,
        "search.find_in_files" => Icon::FindInFiles,
        "search.count" => Icon::Count,
        "search.mark_all" => Icon::MarkAll,
        "search.clear_marks" | "bookmark.clear" => Icon::Eraser,
        "bookmark.toggle" => Icon::Bookmark,
        "bookmark.next" => Icon::ArrowDown,
        "bookmark.previous" => Icon::ArrowUp,
        "view.toggle_line_numbers" => Icon::LineNumbers,
        "view.toggle_word_wrap" => Icon::Wrap,
        "view.toggle_whitespace" => Icon::Whitespace,
        "view.toggle_highlight" => Icon::Highlight,
        "view.toggle_current_line" => Icon::CurrentLine,
        "view.toggle_indent_guides" => Icon::IndentGuides,
        "view.toggle_markdown_rich" => Icon::Format,
        "view.toggle_toolbar" => Icon::Toolbar,
        "view.toggle_workspace" => Icon::Sidebar,
        "view.zoom_in" => Icon::ZoomIn,
        "view.zoom_out" => Icon::ZoomOut,
        "view.zoom_reset" => Icon::FontSize,
        "view.toggle_theme" => Icon::Theme,
        "view.fullscreen" => Icon::Fullscreen,
        "settings.preferences" => Icon::Settings,
        "plugins.manager" => Icon::Plugin,
        "help.shortcuts" => Icon::Keyboard,
        "help.about" => Icon::Info,
        "window.next_tab" => Icon::ChevronRight,
        "window.prev_tab" => Icon::ChevronLeft,
        id if id.starts_with("encoding.") || id.starts_with("eol.") => Icon::File,
        _ => Icon::Command,
    }
}

/// Returns the built-in command id switching to `encoding`.
fn encoding_command(encoding: Encoding) -> Option<&'static str> {
    match encoding {
        Encoding::Utf8 => Some("encoding.utf8"),
        Encoding::Utf8Bom => Some("encoding.utf8_bom"),
        Encoding::Utf16Le => Some("encoding.utf16le"),
        Encoding::Utf16Be => Some("encoding.utf16be"),
        Encoding::Gb18030 => Some("encoding.gb18030"),
        Encoding::Big5 => Some("encoding.big5"),
        Encoding::ShiftJis => Some("encoding.shift_jis"),
        Encoding::EucKr => Some("encoding.euc_kr"),
        Encoding::Windows1252 => Some("encoding.windows1252"),
    }
}

/// Returns a descriptive label for a line ending.
fn line_ending_label(line_ending: LineEnding) -> &'static str {
    match line_ending {
        LineEnding::Lf => "Unix (LF)",
        LineEnding::CrLf => "Windows (CRLF)",
        LineEnding::Cr => "Macintosh (CR)",
    }
}

/// Paints a thin vertical divider between toolbar groups.
fn toolbar_separator(ui: &mut egui::Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 16.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.center().y - 6.5..=rect.center().y + 6.5,
        Stroke::new(1.0_f32, palette.separator),
    );
}

/// Paints a thin vertical divider between status-bar segments.
fn status_separator(ui: &mut egui::Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 12.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.center().y - 5.0..=rect.center().y + 5.0,
        Stroke::new(1.0_f32, palette.separator),
    );
}

/// Adds a compact label used in the status bar.
fn status_label(ui: &mut egui::Ui, text: &str, color: Color32, size: f32) -> egui::Response {
    ui.label(RichText::new(text).size(size).color(color))
}

/// Switches the current ui scope to flat, borderless controls of compact size.
///
/// Used by the menu bar, status bar and inline find panels so their entries
/// look like flat toolbar items instead of framed buttons.
fn flat_widgets(ui: &mut egui::Ui, palette: &Palette) {
    let style = ui.style_mut();
    style.spacing.button_padding = vec2(5.0, 2.0);
    style.spacing.interact_size = vec2(8.0, 18.0);
    style.spacing.item_spacing = vec2(2.0, 0.0);
    style.text_styles.insert(
        egui::TextStyle::Button,
        FontId::proportional(STATUS_FONT_SIZE),
    );
    let widgets = &mut style.visuals.widgets;
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.bg_fill = Color32::TRANSPARENT;
    widgets.inactive.bg_stroke = Stroke::NONE;
    widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.tab_inactive_fg);
    widgets.hovered.weak_bg_fill = palette.hover_bg;
    widgets.hovered.bg_fill = palette.hover_bg;
    widgets.hovered.bg_stroke = Stroke::NONE;
    widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette.fg);
    widgets.active.weak_bg_fill = palette.pressed_bg;
    widgets.active.bg_fill = palette.pressed_bg;
    widgets.active.bg_stroke = Stroke::NONE;
    widgets.active.fg_stroke = Stroke::new(1.0_f32, palette.fg);
    widgets.open.weak_bg_fill = palette.hover_bg;
    widgets.open.bg_fill = palette.hover_bg;
    widgets.open.bg_stroke = Stroke::NONE;
    widgets.open.fg_stroke = Stroke::new(1.0_f32, palette.fg);
}

/// Paints a compact flat toggle chip (text with subtle accent fill when on).
fn toggle_chip(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let font = FontId::proportional(STATUS_FONT_SIZE);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, palette.tab_inactive_fg);
    let size = vec2(galley.size().x + 10.0, 16.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 3.0, palette.accent_alpha(52));
    } else if hovered {
        painter.rect_filled(rect, 3.0, palette.hover_bg);
    }
    let color = if active || hovered {
        palette.fg
    } else {
        palette.tab_inactive_fg
    };
    let pos = pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, galley, color);
    response
        .on_hover_text(tooltip)
        .on_hover_cursor(CursorIcon::PointingHand)
}

/// Draws a fixed-width caption label used in the find panel form rows.
fn form_label(ui: &mut egui::Ui, text: &str, palette: &Palette) -> egui::Response {
    ui.add_sized(
        [58.0, 18.0],
        egui::Label::new(
            RichText::new(text)
                .size(STATUS_FONT_SIZE)
                .color(palette.tab_inactive_fg),
        ),
    )
}

/// Draws a flat, compact push button; `primary` fills it with the accent.
fn flat_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    let font = FontId::proportional(STATUS_FONT_SIZE);
    let text_color = if !enabled {
        palette.gutter_fg
    } else if primary {
        Color32::WHITE
    } else {
        palette.fg
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, text_color);
    let size = vec2(galley.size().x + 16.0, 18.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();
    if primary && enabled {
        let fill = if pressed {
            palette.accent.gamma_multiply(0.85)
        } else if hovered {
            palette.accent.gamma_multiply(1.18)
        } else {
            palette.accent
        };
        painter.rect_filled(rect, 3.0, fill);
    } else if enabled && pressed {
        painter.rect_filled(rect, 3.0, palette.pressed_bg);
    } else if hovered {
        painter.rect_filled(rect, 3.0, palette.hover_bg);
    }
    let pos = pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, galley, text_color);
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Draws one tab in the find panel's tab strip, with an accent underline
/// when `active`.
fn find_tab_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    active: bool,
) -> egui::Response {
    let font = FontId::proportional(12.0);
    let text_color = if active {
        palette.fg
    } else {
        palette.tab_inactive_fg
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, text_color);
    let size = vec2(galley.size().x + 18.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, 4.0, palette.tab_active);
        let underline = Rect::from_min_max(
            pos2(rect.left() + 5.0, rect.bottom() - 2.0),
            pos2(rect.right() - 5.0, rect.bottom()),
        );
        painter.rect_filled(underline, 1.0, palette.accent);
    } else if hovered {
        painter.rect_filled(rect, 4.0, palette.hover_bg);
    }
    let pos = pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5 - 0.5,
    );
    painter.galley(pos, galley, text_color);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Draws a small drop-down chevron listing previous queries or replacements;
/// returns the picked entry, if any.
fn history_menu(ui: &mut egui::Ui, palette: &Palette, entries: &[String]) -> Option<String> {
    let popup_id = ui.make_persistent_id("ferrite_history_popup");
    let sense = if entries.is_empty() {
        Sense::hover()
    } else {
        Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(18.0, 18.0), sense);
    let open = ui.memory(|memory| memory.is_popup_open(popup_id));
    let hovered = !entries.is_empty() && response.hovered();
    let painter = ui.painter();
    if open {
        painter.rect_filled(rect, 3.0, palette.pressed_bg);
    } else if hovered {
        painter.rect_filled(rect, 3.0, palette.hover_bg);
    }
    let color = if entries.is_empty() {
        palette.gutter_fg
    } else if open || hovered {
        palette.fg
    } else {
        palette.tab_inactive_fg
    };
    let center = rect.center();
    let chevron = vec![
        pos2(center.x - 4.0, center.y - 2.0),
        pos2(center.x + 4.0, center.y - 2.0),
        pos2(center.x, center.y + 2.5),
    ];
    painter.add(egui::Shape::convex_polygon(chevron, color, Stroke::NONE));
    let response = response.on_hover_text("历史记录");
    if entries.is_empty() {
        return None;
    }
    if response.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(popup_id));
    }
    let mut picked = None;
    if ui.memory(|memory| memory.is_popup_open(popup_id)) {
        egui::popup::popup_below_widget(
            ui,
            popup_id,
            &response,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(240.0);
                flat_widgets(ui, palette);
                ui.spacing_mut().item_spacing.y = 2.0;
                for entry in entries {
                    let preview: String = if entry.chars().count() > 70 {
                        let mut text: String = entry.chars().take(69).collect();
                        text.push('…');
                        text
                    } else {
                        entry.clone()
                    };
                    let label = preview.replace('\n', "↵").replace('\t', "→");
                    let full = entry.replace('\n', "↵").replace('\t', "→");
                    if ui
                        .button(
                            RichText::new(label)
                                .size(STATUS_FONT_SIZE)
                                .color(palette.fg),
                        )
                        .on_hover_text(full)
                        .clicked()
                    {
                        picked = Some(entry.clone());
                        ui.memory_mut(|memory| memory.close_popup());
                    }
                }
            },
        );
        if picked.is_none() && ui.input(|input| input.key_pressed(Key::Escape)) {
            ui.memory_mut(|memory| memory.close_popup());
        }
    }
    picked
}

/// Paints the small checkbox used by compact option chips.
fn paint_check(painter: &egui::Painter, rect: Rect, palette: &Palette, value: bool, hovered: bool) {
    if value {
        painter.rect_filled(rect, 2.0, palette.accent);
        let points = vec![
            pos2(rect.left() + 2.5, rect.center().y + 0.3),
            pos2(rect.left() + 4.6, rect.bottom() - 3.0),
            pos2(rect.right() - 2.4, rect.top() + 2.8),
        ];
        painter.add(egui::Shape::line(
            points,
            Stroke::new(1.5_f32, Color32::WHITE),
        ));
    } else {
        let border = if hovered {
            palette.tab_inactive_fg
        } else {
            palette.gutter_fg
        };
        painter.rect_stroke(rect, 2.0, Stroke::new(1.0_f32, border));
    }
}

/// Draws a compact checkbox chip bound to a boolean option.
fn check_chip(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    tooltip: &str,
    value: &mut bool,
    enabled: bool,
) -> egui::Response {
    let font = FontId::proportional(STATUS_FONT_SIZE);
    let text_color = if enabled {
        palette.fg
    } else {
        palette.gutter_fg
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, text_color);
    let size = vec2(galley.size().x + 26.0, 18.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if enabled && response.clicked() {
        *value = !*value;
    }
    let hovered = enabled && response.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, 3.0, palette.hover_bg);
    }
    let check_rect = Rect::from_min_size(
        pos2(rect.left() + 5.0, rect.center().y - 5.5),
        vec2(11.0, 11.0),
    );
    paint_check(painter, check_rect, palette, *value, hovered);
    let pos = pos2(
        check_rect.right() + 4.0,
        rect.center().y - galley.size().y * 0.5,
    );
    painter.galley(pos, galley, text_color);
    let response = response.on_hover_text(tooltip);
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Draws a compact radio chip for selecting one of several search modes.
fn radio_chip(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    tooltip: &str,
    selected: bool,
) -> egui::Response {
    let font = FontId::proportional(STATUS_FONT_SIZE);
    let text_color = if selected {
        palette.fg
    } else {
        palette.tab_inactive_fg
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, text_color);
    let size = vec2(galley.size().x + 26.0, 18.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if (selected || hovered) && !selected {
        painter.rect_filled(rect, 3.0, palette.hover_bg);
    }
    let center = pos2(rect.left() + 10.5, rect.center().y);
    if selected {
        painter.circle_stroke(center, 5.0, Stroke::new(1.6_f32, palette.accent));
        painter.circle_filled(center, 2.3, palette.accent);
    } else {
        let border = if hovered {
            palette.tab_inactive_fg
        } else {
            palette.gutter_fg
        };
        painter.circle_stroke(center, 5.0, Stroke::new(1.0_f32, border));
    }
    let pos = pos2(center.x + 9.0, rect.center().y - galley.size().y * 0.5);
    painter.galley(pos, galley, text_color);
    response
        .on_hover_text(tooltip)
        .on_hover_cursor(CursorIcon::PointingHand)
}

/// Builds a [`SearchHit`] from a raw match in `tab`.
fn search_hit(tab: &crate::tabs::Tab, found: ferrite_core::SearchMatch) -> SearchHit {
    let document = tab.editor.document();
    let (line, column) = document.line_col(found.start).unwrap_or((0, 0));
    let preview = document
        .read_line_text(line)
        .map(|text| make_preview(&text, column))
        .unwrap_or_default();
    SearchHit {
        tab_id: tab.id,
        line,
        column,
        range: found.range(),
        preview,
    }
}

/// Action chosen from a tab's context menu, executed after the tab bar is
/// drawn so the menu can borrow application state freely.
#[derive(Debug, Clone, Copy)]
enum TabMenuAction {
    Save(usize),
    SaveAs(usize),
    Reload(usize),
    Close(usize),
    CloseLeft(usize),
    CloseRight(usize),
    CloseOthers(usize),
    CloseUnchanged,
    CloseAll,
    OpenFolder(usize),
    CopyPath(usize),
    CopyFilename(usize),
    CopyDirectory(usize),
}

/// Builder for custom context menus that records the chosen action so it can
/// be executed once the surrounding panel borrow has ended.
struct ContextMenuBuilder<'a, T> {
    ui: &'a mut egui::Ui,
    palette: &'a Palette,
    action: &'a mut Option<T>,
}

impl<'a, T> ContextMenuBuilder<'a, T> {
    fn new(ui: &'a mut egui::Ui, palette: &'a Palette, action: &'a mut Option<T>) -> Self {
        Self {
            ui,
            palette,
            action,
        }
    }

    fn row(&mut self, icon: Icon, label: &str, shortcut: Option<&str>, enabled: bool, value: T) {
        let response = menu_row(
            self.ui,
            self.palette,
            MenuRow {
                label,
                shortcut,
                leading: MenuLeading::Icon(icon),
                checked: None,
                enabled,
            },
        );
        if enabled && response.clicked() {
            *self.action = Some(value);
            self.ui.close_menu();
        }
    }
}

/// Persistent state of the custom editor context popup.
#[derive(Debug, Clone, Copy, Default)]
struct EditorPopupState {
    open: bool,
    anchor: Pos2,
    submenu: Option<u8>,
    submenu_anchor: Option<Rect>,
    hovered_at: f64,
    rect: Option<Rect>,
    submenu_rect: Option<Rect>,
}

/// Egui data id of [`EditorPopupState`].
fn editor_popup_id() -> egui::Id {
    egui::Id::new("ferrite_editor_context_popup")
}

/// Opens the custom editor context menu at `pos`.
pub(crate) fn open_editor_context_menu(ctx: &egui::Context, pos: Pos2) {
    ctx.data_mut(|data| {
        data.insert_temp(
            editor_popup_id(),
            EditorPopupState {
                open: true,
                anchor: pos,
                ..EditorPopupState::default()
            },
        )
    });
}

/// Mutable state shared by all rows of the custom editor popup while it is
/// being drawn; committed back to [`EditorPopupState`] afterwards.
#[derive(Debug, Clone, Copy)]
struct EditorPopupCtx {
    submenu: Option<u8>,
    submenu_anchor: Option<Rect>,
    hovered_at: f64,
    chosen: Option<&'static str>,
}

/// One row of the custom editor context menu or one of its submenus.
#[derive(Debug, Clone, Copy)]
struct EditorPopupRow {
    icon: Icon,
    label: &'static str,
    shortcut: Option<&'static str>,
    command: &'static str,
    checked: Option<bool>,
    submenu: Option<u8>,
    enabled: bool,
    separator_before: bool,
}

impl EditorPopupRow {
    fn cmd(
        icon: Icon,
        label: &'static str,
        command: &'static str,
        shortcut: Option<&'static str>,
    ) -> Self {
        Self {
            icon,
            label,
            shortcut,
            command,
            checked: None,
            submenu: None,
            enabled: true,
            separator_before: false,
        }
    }

    fn toggle(icon: Icon, label: &'static str, command: &'static str, checked: bool) -> Self {
        Self {
            checked: Some(checked),
            ..Self::cmd(icon, label, command, None)
        }
    }

    fn submenu(icon: Icon, label: &'static str, id: u8) -> Self {
        Self {
            submenu: Some(id),
            ..Self::cmd(icon, label, "", None)
        }
    }

    fn separator(mut self) -> Self {
        self.separator_before = true;
        self
    }
}

/// Estimated pixel height of a popup menu holding `rows`, including
/// separators and frame padding. Used to flip menus that would overflow the
/// viewport.
fn menu_popup_height(rows: &[EditorPopupRow]) -> f32 {
    let mut height = MENU_FRAME_PAD_Y;
    for row in rows {
        if row.separator_before {
            height += MENU_SEPARATOR_HEIGHT;
        }
        height += MENU_ROW_HEIGHT + 1.0;
    }
    height
}

/// Lays out the rows of a custom popup menu in a justified vertical layout of
/// `width` pixels so every row spans the whole menu width. This matches egui's
/// built-in menus and native menus: hover and click hits cover the entire row
/// (shortcut hints, submenu arrows and trailing whitespace included), so the
/// pointer can travel from a submenu entry straight into its submenu.
fn menu_popup_rows<R>(
    ui: &mut egui::Ui,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.set_width(width - MENU_FRAME_PAD_X);
    ui.spacing_mut().item_spacing.y = 1.0;
    ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        add_contents(ui)
    })
    .inner
}

/// Draws one row of the custom editor context menu.
fn editor_popup_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    row: EditorPopupRow,
    ctx: &mut EditorPopupCtx,
) -> egui::Response {
    let response = menu_row(
        ui,
        palette,
        MenuRow {
            label: row.label,
            shortcut: if row.submenu.is_some() {
                None
            } else {
                row.shortcut
            },
            leading: MenuLeading::Icon(row.icon),
            checked: row.checked,
            enabled: row.enabled,
        },
    );
    if row.submenu.is_some() {
        // Paint a small solid chevron at the row's right edge to signal a
        // submenu, matching the native menu look.
        let center = pos2(response.rect.right() - 12.0, response.rect.center().y);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                pos2(center.x - 3.0, center.y - 4.0),
                pos2(center.x - 3.0, center.y + 4.0),
                pos2(center.x + 3.0, center.y),
            ],
            if row.enabled {
                palette.tab_inactive_fg
            } else {
                palette.gutter_fg
            },
            egui::Stroke::NONE,
        ));
    } else if row.enabled && response.clicked() {
        ctx.chosen = Some(row.command);
        ctx.submenu = None;
    }
    response
}

/// Draws one submenu of the custom editor context menu and returns its bounds.
fn draw_editor_submenu(
    ctx: &egui::Context,
    palette: &Palette,
    origin: Pos2,
    rows: &[EditorPopupRow],
    popup: &mut EditorPopupCtx,
) -> Rect {
    let width = EDITOR_SUBMENU_WIDTH;
    let height = menu_popup_height(rows);
    let area = egui::Area::new(editor_popup_id().with("submenu"))
        .order(egui::Order::Foreground)
        .fixed_pos(origin)
        .show(ctx, |ui| {
            ui.interact(
                Rect::from_min_size(origin, vec2(width, height)),
                ui.id().with("background"),
                Sense::click(),
            );
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                menu_popup_rows(ui, width, |ui| {
                    for &row in rows {
                        editor_popup_row(ui, palette, row, popup);
                    }
                });
            });
        });
    area.response.rect
}

/// Paints one tab and returns its click response plus the close-button rect.
fn draw_tab(
    ui: &mut egui::Ui,
    palette: &Palette,
    tab: &crate::tabs::Tab,
    active: bool,
    show_left_separator: bool,
    max_width: f32,
) -> (egui::Response, Rect) {
    let title = &tab.display_name;
    let font = FontId::proportional(12.0);
    let dirty = tab.is_dirty();
    let galley = ui
        .painter()
        .layout_no_wrap(title.clone(), font.clone(), palette.tab_fg);
    let text_width = galley.size().x.min(200.0);
    let dirty_space = if dirty { 10.0 } else { 0.0 };
    let width = (10.0 + text_width + dirty_space + 24.0)
        .max(76.0)
        .min(max_width);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 25.0), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    if show_left_separator {
        // Subtle divider centered in the 3px gap between neighbouring tabs.
        painter.vline(
            rect.left() - 1.5,
            (rect.top() + 4.0)..=(rect.bottom() - 4.0),
            Stroke::new(1.0_f32, palette.tab_separator),
        );
    }
    let fill = if active {
        palette.tab_active
    } else if hovered {
        palette.tab_hover
    } else {
        palette.tab_inactive
    };
    let rounding = egui::Rounding {
        nw: 5.0,
        ne: 5.0,
        sw: 0.0,
        se: 0.0,
    };
    painter.rect_filled(rect, rounding, fill);
    if active {
        let stripe = Rect::from_min_max(
            pos2(rect.left() + 7.0, rect.top()),
            pos2(rect.right() - 7.0, rect.top() + 2.0),
        );
        painter.rect_filled(stripe, 1.0, palette.accent);
    }
    let text_color = if active || hovered {
        palette.tab_fg
    } else {
        palette.tab_inactive_fg
    };
    let text_pos = pos2(rect.left() + 9.0, rect.center().y);
    let close_rect =
        Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(14.0, 14.0));
    let text_right = rect.right() - if dirty { 34.0 } else { 20.0 };
    let text_clip = Rect::from_min_max(
        pos2(rect.left() + 9.0, rect.top()),
        pos2(text_right, rect.bottom()),
    );
    painter.with_clip_rect(text_clip).text(
        text_pos,
        Align2::LEFT_CENTER,
        title,
        font.clone(),
        text_color,
    );
    if galley.size().x > text_clip.width().max(0.0) {
        let ellipsis_left = (text_right - 9.0).max(rect.left() + 9.0);
        let cover = Rect::from_min_max(
            pos2(ellipsis_left, rect.top() + 2.0),
            pos2(text_right, rect.bottom()),
        );
        painter.rect_filled(cover, 0.0, fill);
        painter.text(
            pos2(text_right - 1.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "…",
            font,
            text_color,
        );
    }
    if dirty {
        let dot_center = pos2(rect.right() - 26.0, rect.center().y);
        painter.circle_filled(dot_center, 2.6, palette.dirty);
    }
    let pointer_over_close = response
        .hover_pos()
        .is_some_and(|pos| close_rect.contains(pos) || close_rect.expand(2.0).contains(pos));
    if pointer_over_close {
        painter.rect_filled(close_rect, 3.0, palette.hover_bg);
    }
    let close_color = if pointer_over_close {
        palette.fg
    } else {
        palette.tab_inactive_fg
    };
    let cross = Stroke::new(1.25_f32, close_color);
    let c = close_rect.center();
    painter.line_segment([c + vec2(-3.2, -3.2), c + vec2(3.2, 3.2)], cross);
    painter.line_segment([c + vec2(-3.2, 3.2), c + vec2(3.2, -3.2)], cross);
    (response, close_rect)
}

/// Selects `range` and builds a status message for the find panel.
fn select_match(tab: &mut crate::tabs::Tab, range: std::ops::Range<usize>, query: &str) -> String {
    match tab.editor.select_range(range) {
        Ok(()) => {
            tab.reveal_caret = true;
            let (line, col) = tab.editor.caret_line_col();
            format!(
                "匹配“{query}”：第 {} 行，第 {} 列",
                line.saturating_add(1),
                col.saturating_add(1)
            )
        }
        Err(err) => format!("无法选中匹配项：{}（{}）", err, err.code()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_and_line_ending_tables_are_complete() {
        for encoding in ENCODINGS {
            let id = encoding_command(encoding).expect("encoding command");
            assert!(commands::find_builtin(id).is_some(), "{id}");
        }
        assert_eq!(LINE_ENDINGS.len(), 3);
        for ending in LINE_ENDINGS {
            assert!(!line_ending_label(ending).is_empty());
        }
    }

    #[test]
    fn toolbar_commands_exist_and_states_are_distinct() {
        for (_, id, tooltip, _) in TOOLBAR {
            assert!(commands::find_builtin(id).is_some(), "{id}");
            assert!(!tooltip.is_empty());
        }
        let ids: Vec<&str> = TOOLBAR.iter().map(|(_, id, _, _)| *id).collect();
        let unique: std::collections::HashSet<&&str> = ids.iter().collect();
        assert_eq!(ids.len(), unique.len());
    }

    #[test]
    fn every_builtin_command_has_a_menu_icon() {
        for command in commands::BUILTIN_COMMANDS {
            let icon = menu_icon(command.id);
            if command.id != "edit.command_palette" {
                assert_ne!(
                    icon,
                    Icon::Command,
                    "{} falls back to the generic menu icon",
                    command.id
                );
            }
        }
    }
}
