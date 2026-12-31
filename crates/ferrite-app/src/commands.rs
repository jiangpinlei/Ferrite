//! Built-in commands shared by menus, shortcuts and the command palette.

use std::path::Path;

use ferrite_core::{Encoding, LineEnding};

use crate::app::{reveal_in_file_manager, FerriteApp, PrefTab};

/// A statically registered command handled directly by [`FerriteApp`].
pub(crate) struct BuiltinCommand {
    /// Stable namespaced id, for example `file.save`.
    pub(crate) id: &'static str,
    /// Title shown in menus and the palette.
    pub(crate) title: &'static str,
    /// Menu / palette grouping.
    pub(crate) category: &'static str,
    /// Shortcut hint, if bound.
    pub(crate) shortcut: Option<&'static str>,
    /// Handler invoked with the application state.
    pub(crate) action: fn(&mut FerriteApp),
}

/// Every built-in command, in menu order.
pub(crate) const BUILTIN_COMMANDS: &[BuiltinCommand] = &[
    // ---------------------------------------------------------------- File
    BuiltinCommand {
        id: "file.new",
        title: "新建文件",
        category: "文件",
        shortcut: Some("Ctrl+N"),
        action: FerriteApp::cmd_new,
    },
    BuiltinCommand {
        id: "file.open",
        title: "打开文件…",
        category: "文件",
        shortcut: Some("Ctrl+O"),
        action: FerriteApp::cmd_open,
    },
    BuiltinCommand {
        id: "file.open_folder",
        title: "打开文件夹…",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_open_folder,
    },
    BuiltinCommand {
        id: "file.open_ssh",
        title: "SSH 远程连接…",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_open_ssh,
    },
    BuiltinCommand {
        id: "file.reload",
        title: "从磁盘重新加载",
        category: "文件",
        shortcut: Some("Ctrl+R"),
        action: FerriteApp::cmd_reload,
    },
    BuiltinCommand {
        id: "file.reopen_closed",
        title: "重新打开关闭的标签页",
        category: "文件",
        shortcut: Some("Ctrl+Shift+T"),
        action: FerriteApp::cmd_reopen_closed,
    },
    BuiltinCommand {
        id: "file.run",
        title: "运行当前文件",
        category: "文件",
        shortcut: Some("F5"),
        action: FerriteApp::cmd_run,
    },
    BuiltinCommand {
        id: "file.compare_with_disk",
        title: "与磁盘版本对比",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_compare_with_disk,
    },
    BuiltinCommand {
        id: "file.repair_associations",
        title: "修复文件关联",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_repair_associations,
    },
    BuiltinCommand {
        id: "file.default_apps_settings",
        title: "打开默认应用设置",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_default_apps_settings,
    },
    BuiltinCommand {
        id: "file.save",
        title: "保存",
        category: "文件",
        shortcut: Some("Ctrl+S"),
        action: FerriteApp::cmd_save,
    },
    BuiltinCommand {
        id: "file.save_as",
        title: "另存为…",
        category: "文件",
        shortcut: Some("Ctrl+Shift+S"),
        action: FerriteApp::cmd_save_as,
    },
    BuiltinCommand {
        id: "file.save_all",
        title: "全部保存",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_save_all,
    },
    BuiltinCommand {
        id: "file.close_tab",
        title: "关闭标签页",
        category: "文件",
        shortcut: Some("Ctrl+W"),
        action: FerriteApp::cmd_close_tab,
    },
    BuiltinCommand {
        id: "file.close_left",
        title: "关闭左侧标签页",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_close_left,
    },
    BuiltinCommand {
        id: "file.close_right",
        title: "关闭右侧标签页",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_close_right,
    },
    BuiltinCommand {
        id: "file.close_others",
        title: "关闭其他标签页",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_close_others,
    },
    BuiltinCommand {
        id: "file.close_all",
        title: "关闭全部标签页",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_close_all,
    },
    BuiltinCommand {
        id: "file.close_unchanged",
        title: "关闭未修改的标签页",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_close_unchanged,
    },
    BuiltinCommand {
        id: "file.open_containing_folder",
        title: "打开文件所在文件夹",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_open_containing_folder,
    },
    BuiltinCommand {
        id: "edit.copy_path",
        title: "复制完整路径",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_copy_path,
    },
    BuiltinCommand {
        id: "edit.copy_filename",
        title: "复制文件名",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_copy_filename,
    },
    BuiltinCommand {
        id: "edit.copy_directory",
        title: "复制所在目录路径",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_copy_directory,
    },
    BuiltinCommand {
        id: "file.exit",
        title: "退出 Ferrite",
        category: "文件",
        shortcut: None,
        action: FerriteApp::cmd_exit,
    },
    // ---------------------------------------------------------------- Edit
    BuiltinCommand {
        id: "edit.undo",
        title: "撤销",
        category: "编辑",
        shortcut: Some("Ctrl+Z"),
        action: FerriteApp::cmd_undo,
    },
    BuiltinCommand {
        id: "edit.redo",
        title: "重做",
        category: "编辑",
        shortcut: Some("Ctrl+Y / Ctrl+Shift+Z"),
        action: FerriteApp::cmd_redo,
    },
    BuiltinCommand {
        id: "edit.cut",
        title: "剪切",
        category: "编辑",
        shortcut: Some("Ctrl+X"),
        action: FerriteApp::cmd_cut,
    },
    BuiltinCommand {
        id: "edit.copy",
        title: "复制",
        category: "编辑",
        shortcut: Some("Ctrl+C"),
        action: FerriteApp::cmd_copy,
    },
    BuiltinCommand {
        id: "edit.paste",
        title: "粘贴",
        category: "编辑",
        shortcut: Some("Ctrl+V"),
        action: FerriteApp::cmd_paste,
    },
    BuiltinCommand {
        id: "edit.delete",
        title: "删除",
        category: "编辑",
        shortcut: Some("Del"),
        action: FerriteApp::cmd_delete,
    },
    BuiltinCommand {
        id: "edit.select_all",
        title: "全选",
        category: "编辑",
        shortcut: Some("Ctrl+A"),
        action: FerriteApp::cmd_select_all,
    },
    BuiltinCommand {
        id: "edit.duplicate_line",
        title: "复制当前行",
        category: "编辑",
        shortcut: Some("Ctrl+D"),
        action: FerriteApp::cmd_duplicate_line,
    },
    BuiltinCommand {
        id: "edit.delete_line",
        title: "删除当前行",
        category: "编辑",
        shortcut: Some("Ctrl+Shift+L"),
        action: FerriteApp::cmd_delete_line,
    },
    BuiltinCommand {
        id: "edit.move_line_up",
        title: "上移当前行",
        category: "编辑",
        shortcut: Some("Ctrl+Shift+Up"),
        action: FerriteApp::cmd_move_line_up,
    },
    BuiltinCommand {
        id: "edit.move_line_down",
        title: "下移当前行",
        category: "编辑",
        shortcut: Some("Ctrl+Shift+Down"),
        action: FerriteApp::cmd_move_line_down,
    },
    BuiltinCommand {
        id: "edit.toggle_comment",
        title: "切换行注释",
        category: "编辑",
        shortcut: Some("Ctrl+/"),
        action: FerriteApp::cmd_toggle_comment,
    },
    BuiltinCommand {
        id: "edit.toggle_column_mode",
        title: "列选择模式",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_toggle_column_mode,
    },
    BuiltinCommand {
        id: "edit.indent",
        title: "增加缩进",
        category: "编辑",
        shortcut: Some("Tab"),
        action: FerriteApp::cmd_indent,
    },
    BuiltinCommand {
        id: "edit.unindent",
        title: "减少缩进",
        category: "编辑",
        shortcut: Some("Shift+Tab"),
        action: FerriteApp::cmd_unindent,
    },
    BuiltinCommand {
        id: "edit.upper_case",
        title: "转换为大写",
        category: "编辑",
        shortcut: Some("Ctrl+Shift+U"),
        action: FerriteApp::cmd_upper_case,
    },
    BuiltinCommand {
        id: "edit.lower_case",
        title: "转换为小写",
        category: "编辑",
        shortcut: Some("Ctrl+U"),
        action: FerriteApp::cmd_lower_case,
    },
    BuiltinCommand {
        id: "edit.trim_trailing_whitespace",
        title: "清理行尾空白",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_trim_trailing_whitespace,
    },
    BuiltinCommand {
        id: "edit.sort_lines_asc",
        title: "按字典序升序排序行",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_sort_lines_asc,
    },
    BuiltinCommand {
        id: "edit.sort_lines_desc",
        title: "按字典序降序排序行",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_sort_lines_desc,
    },
    BuiltinCommand {
        id: "edit.sort_lines_ci_asc",
        title: "忽略大小写升序排序行",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_sort_lines_ci_asc,
    },
    BuiltinCommand {
        id: "edit.sort_lines_ci_desc",
        title: "忽略大小写降序排序行",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_sort_lines_ci_desc,
    },
    BuiltinCommand {
        id: "edit.join_lines",
        title: "合并所选行",
        category: "编辑",
        shortcut: Some("Ctrl+J"),
        action: FerriteApp::cmd_join_lines,
    },
    BuiltinCommand {
        id: "edit.remove_duplicate_lines",
        title: "删除重复行",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_remove_duplicate_lines,
    },
    BuiltinCommand {
        id: "edit.trim_leading_whitespace",
        title: "清理行首空白",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_trim_leading_whitespace,
    },
    BuiltinCommand {
        id: "edit.indent_to_spaces",
        title: "缩进转换为空格",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_indent_to_spaces,
    },
    BuiltinCommand {
        id: "edit.indent_to_tabs",
        title: "缩进转换为制表符",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_indent_to_tabs,
    },
    BuiltinCommand {
        id: "edit.invert_case",
        title: "反转所选文本大小写",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_invert_case,
    },
    BuiltinCommand {
        id: "edit.proper_case",
        title: "所选文本转换为词首大写",
        category: "编辑",
        shortcut: None,
        action: FerriteApp::cmd_proper_case,
    },
    BuiltinCommand {
        id: "edit.fold_toggle",
        title: "折叠/展开当前块",
        category: "编辑",
        shortcut: Some("Ctrl+Shift+["),
        action: FerriteApp::cmd_fold_toggle,
    },
    BuiltinCommand {
        id: "edit.fold_all",
        title: "折叠全部",
        category: "编辑",
        shortcut: Some("Ctrl+Alt+["),
        action: FerriteApp::cmd_fold_all,
    },
    BuiltinCommand {
        id: "edit.unfold_all",
        title: "展开全部",
        category: "编辑",
        shortcut: Some("Ctrl+Alt+]"),
        action: FerriteApp::cmd_unfold_all,
    },
    BuiltinCommand {
        id: "edit.format_document",
        title: "格式化文档",
        category: "编辑",
        shortcut: Some("Ctrl+Alt+F"),
        action: FerriteApp::cmd_format_document,
    },
    BuiltinCommand {
        id: "edit.minify_document",
        title: "压缩文档",
        category: "编辑",
        shortcut: Some("Ctrl+Alt+M"),
        action: FerriteApp::cmd_minify_document,
    },
    BuiltinCommand {
        id: "edit.find",
        title: "查找…",
        category: "编辑",
        shortcut: Some("Ctrl+F"),
        action: FerriteApp::cmd_find,
    },
    BuiltinCommand {
        id: "edit.replace",
        title: "替换…",
        category: "编辑",
        shortcut: Some("Ctrl+H"),
        action: FerriteApp::cmd_replace,
    },
    BuiltinCommand {
        id: "edit.goto_line",
        title: "跳转到行…",
        category: "编辑",
        shortcut: Some("Ctrl+G"),
        action: FerriteApp::cmd_goto_line,
    },
    BuiltinCommand {
        id: "edit.command_palette",
        title: "命令面板",
        category: "编辑",
        shortcut: Some("Ctrl+Shift+P"),
        action: FerriteApp::cmd_palette,
    },
    BuiltinCommand {
        id: "edit.select_next_occurrence",
        title: "选中下一处相同文本",
        category: "编辑",
        shortcut: Some("Ctrl+Shift+D"),
        action: FerriteApp::cmd_select_next_occurrence,
    },
    BuiltinCommand {
        id: "edit.match_bracket",
        title: "跳转到匹配括号",
        category: "编辑",
        shortcut: Some("Ctrl+B"),
        action: FerriteApp::cmd_match_bracket,
    },
    BuiltinCommand {
        id: "edit.clipboard_history",
        title: "剪贴板历史…",
        category: "编辑",
        shortcut: Some("Ctrl+Shift+V"),
        action: FerriteApp::cmd_clipboard_history,
    },
    // -------------------------------------------------------------- Search
    BuiltinCommand {
        id: "search.find_next",
        title: "查找下一个",
        category: "搜索",
        shortcut: Some("F3"),
        action: FerriteApp::cmd_find_next,
    },
    BuiltinCommand {
        id: "search.find_prev",
        title: "查找上一个",
        category: "搜索",
        shortcut: Some("Shift+F3"),
        action: FerriteApp::cmd_find_prev,
    },
    BuiltinCommand {
        id: "search.find_in_files",
        title: "在文件中查找…",
        category: "搜索",
        shortcut: Some("Ctrl+Shift+F"),
        action: FerriteApp::cmd_find_in_files,
    },
    BuiltinCommand {
        id: "search.count",
        title: "计数匹配",
        category: "搜索",
        shortcut: None,
        action: FerriteApp::cmd_count_matches,
    },
    BuiltinCommand {
        id: "search.mark_all",
        title: "标记全部匹配",
        category: "搜索",
        shortcut: None,
        action: FerriteApp::cmd_mark_all_matches,
    },
    BuiltinCommand {
        id: "search.select_all_matches",
        title: "全选所有匹配项",
        category: "搜索",
        shortcut: None,
        action: FerriteApp::cmd_select_all_matches,
    },
    BuiltinCommand {
        id: "search.clear_marks",
        title: "清除标记",
        category: "搜索",
        shortcut: None,
        action: FerriteApp::cmd_clear_marks,
    },
    BuiltinCommand {
        id: "bookmark.toggle",
        title: "切换书签",
        category: "搜索",
        shortcut: Some("Ctrl+F2"),
        action: FerriteApp::cmd_toggle_bookmark,
    },
    BuiltinCommand {
        id: "bookmark.next",
        title: "下一个书签",
        category: "搜索",
        shortcut: Some("F2"),
        action: FerriteApp::cmd_next_bookmark,
    },
    BuiltinCommand {
        id: "bookmark.previous",
        title: "上一个书签",
        category: "搜索",
        shortcut: Some("Shift+F2"),
        action: FerriteApp::cmd_previous_bookmark,
    },
    BuiltinCommand {
        id: "bookmark.clear",
        title: "清除全部书签",
        category: "搜索",
        shortcut: None,
        action: FerriteApp::cmd_clear_bookmarks,
    },
    // ---------------------------------------------------------------- View
    BuiltinCommand {
        id: "view.toggle_line_numbers",
        title: "切换行号显示",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_line_numbers,
    },
    BuiltinCommand {
        id: "view.toggle_word_wrap",
        title: "切换自动换行",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_word_wrap,
    },
    BuiltinCommand {
        id: "view.toggle_whitespace",
        title: "切换空白字符显示",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_whitespace,
    },
    BuiltinCommand {
        id: "view.toggle_highlight",
        title: "切换语法高亮",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_highlight,
    },
    BuiltinCommand {
        id: "view.toggle_current_line",
        title: "切换当前行高亮",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_current_line,
    },
    BuiltinCommand {
        id: "view.toggle_indent_guides",
        title: "切换缩进参考线",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_indent_guides,
    },
    BuiltinCommand {
        id: "view.toggle_markdown_rich",
        title: "切换 Markdown 富文本",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_markdown_rich,
    },
    BuiltinCommand {
        id: "view.toggle_toolbar",
        title: "切换工具栏",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_toolbar,
    },
    BuiltinCommand {
        id: "view.toggle_workspace",
        title: "切换文件夹侧栏",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_workspace,
    },
    BuiltinCommand {
        id: "view.split_toggle",
        title: "切换拆分视图",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_split_toggle,
    },
    BuiltinCommand {
        id: "view.zoom_in",
        title: "放大字号",
        category: "视图",
        shortcut: Some("Ctrl+="),
        action: FerriteApp::cmd_zoom_in,
    },
    BuiltinCommand {
        id: "view.zoom_out",
        title: "缩小字号",
        category: "视图",
        shortcut: Some("Ctrl+-"),
        action: FerriteApp::cmd_zoom_out,
    },
    BuiltinCommand {
        id: "view.zoom_reset",
        title: "重置字号",
        category: "视图",
        shortcut: Some("Ctrl+0"),
        action: FerriteApp::cmd_zoom_reset,
    },
    BuiltinCommand {
        id: "view.toggle_theme",
        title: "切换深色/浅色主题",
        category: "视图",
        shortcut: None,
        action: FerriteApp::cmd_toggle_theme,
    },
    BuiltinCommand {
        id: "view.fullscreen",
        title: "切换全屏",
        category: "视图",
        shortcut: Some("F11"),
        action: FerriteApp::cmd_fullscreen,
    },
    // ------------------------------------------------------------ Encoding
    BuiltinCommand {
        id: "encoding.utf8",
        title: "转为 UTF-8",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_utf8,
    },
    BuiltinCommand {
        id: "encoding.utf8_bom",
        title: "转为 UTF-8 BOM",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_utf8_bom,
    },
    BuiltinCommand {
        id: "encoding.utf16le",
        title: "转为 UTF-16 LE",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_utf16le,
    },
    BuiltinCommand {
        id: "encoding.utf16be",
        title: "转为 UTF-16 BE",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_utf16be,
    },
    BuiltinCommand {
        id: "encoding.gb18030",
        title: "转为 GB18030",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_gb18030,
    },
    BuiltinCommand {
        id: "encoding.big5",
        title: "转为 Big5",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_big5,
    },
    BuiltinCommand {
        id: "encoding.shift_jis",
        title: "转为 Shift_JIS",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_shift_jis,
    },
    BuiltinCommand {
        id: "encoding.euc_kr",
        title: "转为 EUC-KR",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_euc_kr,
    },
    BuiltinCommand {
        id: "encoding.windows1252",
        title: "转为 Windows-1252",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_encoding_windows1252,
    },
    BuiltinCommand {
        id: "eol.lf",
        title: "转为 Unix (LF)",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_eol_lf,
    },
    BuiltinCommand {
        id: "eol.crlf",
        title: "转为 Windows (CR LF)",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_eol_crlf,
    },
    BuiltinCommand {
        id: "eol.cr",
        title: "转为 Macintosh (CR)",
        category: "编码",
        shortcut: None,
        action: FerriteApp::cmd_eol_cr,
    },
    // ------------------------------------------------------------ Settings
    BuiltinCommand {
        id: "settings.preferences",
        title: "首选项…",
        category: "设置",
        shortcut: None,
        action: FerriteApp::cmd_preferences,
    },
    // ------------------------------------------------------------- Plugins
    BuiltinCommand {
        id: "plugins.manager",
        title: "插件管理…",
        category: "插件",
        shortcut: None,
        action: FerriteApp::cmd_plugins,
    },
    // -------------------------------------------------------------- Window
    BuiltinCommand {
        id: "window.next_tab",
        title: "下一个标签页",
        category: "窗口",
        shortcut: Some("Ctrl+Tab"),
        action: FerriteApp::cmd_next_tab,
    },
    BuiltinCommand {
        id: "window.prev_tab",
        title: "上一个标签页",
        category: "窗口",
        shortcut: Some("Ctrl+Shift+Tab"),
        action: FerriteApp::cmd_previous_tab,
    },
    // ---------------------------------------------------------------- Help
    BuiltinCommand {
        id: "help.shortcuts",
        title: "键盘快捷键",
        category: "帮助",
        shortcut: None,
        action: FerriteApp::cmd_shortcuts,
    },
    BuiltinCommand {
        id: "help.about",
        title: "关于 Ferrite",
        category: "帮助",
        shortcut: None,
        action: FerriteApp::cmd_about,
    },
    BuiltinCommand {
        id: "help.check_update",
        title: "检查更新…",
        category: "帮助",
        shortcut: None,
        action: FerriteApp::cmd_check_update,
    },
];

/// Looks up a built-in command by id.
pub(crate) fn find_builtin(id: &str) -> Option<&'static BuiltinCommand> {
    BUILTIN_COMMANDS.iter().find(|command| command.id == id)
}

impl FerriteApp {
    fn report_editor_result(&mut self, label: &str, result: ferrite_core::Result<()>) {
        match result {
            Ok(()) => self.status_message = format!("{label}：完成"),
            Err(err) => {
                self.status_message = format!("{label}失败：{}（{}）", err, err.code());
            }
        }
    }

    fn with_editor<F>(&mut self, label: &str, action: F)
    where
        F: FnOnce(&mut ferrite_core::Editor) -> ferrite_core::Result<()>,
    {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                tab.column = None;
                Some(action(&mut tab.editor))
            }
            None => None,
        };
        match outcome {
            Some(result) => self.report_editor_result(label, result),
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_new(&mut self) {
        self.new_tab();
    }

    pub(crate) fn cmd_open(&mut self) {
        self.open_dialog();
    }

    pub(crate) fn cmd_open_folder(&mut self) {
        self.open_folder_dialog();
    }

    pub(crate) fn cmd_open_ssh(&mut self) {
        self.remote.open_dialog();
    }

    pub(crate) fn cmd_reload(&mut self) {
        self.reload_active();
    }

    pub(crate) fn cmd_reopen_closed(&mut self) {
        self.reopen_closed_tab();
    }

    pub(crate) fn cmd_run(&mut self) {
        self.run_active_file();
    }

    pub(crate) fn cmd_save(&mut self) {
        self.save_active(false);
    }

    pub(crate) fn cmd_save_as(&mut self) {
        self.save_active(true);
    }

    pub(crate) fn cmd_save_all(&mut self) {
        self.save_all();
    }

    pub(crate) fn cmd_close_tab(&mut self) {
        self.request_close_active();
    }

    pub(crate) fn cmd_close_left(&mut self) {
        self.close_tabs_left_of(self.active);
    }

    pub(crate) fn cmd_close_right(&mut self) {
        self.close_tabs_right_of(self.active);
    }

    pub(crate) fn cmd_close_others(&mut self) {
        self.close_other_tabs();
    }

    pub(crate) fn cmd_close_all(&mut self) {
        self.close_all_tabs();
    }

    pub(crate) fn cmd_close_unchanged(&mut self) {
        let ids: Vec<u64> = self
            .tabs
            .iter()
            .filter(|tab| !tab.editor.is_dirty())
            .map(|tab| tab.id)
            .collect();
        if !ids.is_empty() {
            self.request_close_tabs(ids, false);
        }
    }

    /// Copies the current document's full path, file name or parent directory
    /// to the system clipboard.
    fn copy_active_path(&mut self, kind: &str) {
        let Some(path) = self
            .active_tab()
            .and_then(|tab| tab.editor.document().path().map(Path::to_path_buf))
        else {
            self.status_message = "当前标签页尚未保存，无法复制路径".to_owned();
            return;
        };
        let text = match kind {
            "filename" => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            "directory" => path
                .parent()
                .map(|dir| dir.display().to_string())
                .unwrap_or_default(),
            _ => path.display().to_string(),
        };
        self.ctx.copy_text(text.clone());
        self.status_message = format!("已复制{kind}：{text}");
    }

    pub(crate) fn cmd_copy_path(&mut self) {
        self.copy_active_path("完整路径");
    }

    pub(crate) fn cmd_copy_filename(&mut self) {
        self.copy_active_path("文件名");
    }

    pub(crate) fn cmd_copy_directory(&mut self) {
        self.copy_active_path("所在目录路径");
    }

    pub(crate) fn cmd_open_containing_folder(&mut self) {
        let Some(path) = self
            .active_tab()
            .and_then(|tab| tab.editor.document().path().map(Path::to_path_buf))
        else {
            self.status_message = "当前标签页尚未保存，无法打开所在文件夹".to_owned();
            return;
        };
        match reveal_in_file_manager(&path) {
            Ok(()) => self.status_message = format!("已打开所在文件夹：{}", path.display()),
            Err(err) => {
                self.status_message = format!("打开所在文件夹失败：{}", err);
            }
        }
    }

    pub(crate) fn cmd_exit(&mut self) {
        self.request_exit();
    }

    pub(crate) fn cmd_undo(&mut self) {
        self.undo();
    }

    pub(crate) fn cmd_redo(&mut self) {
        self.redo();
    }

    pub(crate) fn cmd_cut(&mut self) {
        self.cut();
    }

    pub(crate) fn cmd_copy(&mut self) {
        self.copy();
    }

    pub(crate) fn cmd_paste(&mut self) {
        self.paste_from_clipboard();
    }

    pub(crate) fn cmd_delete(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                if tab.column.is_some() {
                    Some(crate::column::delete_forward(tab))
                } else if tab.editor.selection().is_empty() {
                    Some(tab.editor.delete_forward())
                } else {
                    Some(tab.editor.backspace())
                }
            }
            None => None,
        };
        match outcome {
            Some(result) => self.report_editor_result("删除", result),
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_select_all(&mut self) {
        self.select_all();
    }

    pub(crate) fn cmd_duplicate_line(&mut self) {
        self.with_editor("复制行", |editor| editor.duplicate_lines());
    }

    pub(crate) fn cmd_delete_line(&mut self) {
        self.with_editor("删除行", |editor| editor.delete_lines());
    }

    pub(crate) fn cmd_move_line_up(&mut self) {
        self.with_editor("上移行", |editor| editor.move_lines_up());
    }

    pub(crate) fn cmd_move_line_down(&mut self) {
        self.with_editor("下移行", |editor| editor.move_lines_down());
    }

    pub(crate) fn cmd_toggle_comment(&mut self) {
        let prefix = self
            .active_tab()
            .and_then(|tab| self.registry.find(&tab.language_id))
            .and_then(|language| language.definition().line_comments.first().cloned());
        let Some(prefix) = prefix else {
            self.status_message = "当前语言不支持行注释".to_owned();
            return;
        };
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.toggle_line_comment(&prefix)),
            None => None,
        };
        match outcome {
            Some(Ok(())) => self.status_message = "已切换行注释".to_owned(),
            Some(Err(err)) => {
                self.status_message = format!("切换注释失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_indent(&mut self) {
        self.with_editor("增加缩进", |editor| editor.indent_lines());
    }

    pub(crate) fn cmd_unindent(&mut self) {
        self.with_editor("减少缩进", |editor| editor.unindent_lines());
    }

    fn transform_case(&mut self, upper: bool) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.transform_selection_case(upper)),
            None => None,
        };
        match outcome {
            Some(Ok(true)) => {
                self.status_message = if upper {
                    "已转换为大写".to_owned()
                } else {
                    "已转换为小写".to_owned()
                };
            }
            Some(Ok(false)) => self.status_message = "请先选择要转换的文本".to_owned(),
            Some(Err(err)) => {
                self.status_message = format!("转换大小写失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_upper_case(&mut self) {
        self.transform_case(true);
    }

    pub(crate) fn cmd_lower_case(&mut self) {
        self.transform_case(false);
    }

    pub(crate) fn cmd_select_next_occurrence(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                tab.column = None;
                Some(tab.editor.select_next_occurrence())
            }
            None => None,
        };
        match outcome {
            Some(Ok(true)) => {
                let count = self
                    .active_tab()
                    .map_or(0, |tab| tab.editor.selections().len());
                self.status_message = format!("多光标：已选中 {count} 处相同文本（Esc 取消）");
                self.focus_editor = true;
            }
            Some(Ok(false)) => {
                self.status_message = "没有更多可匹配的内容，或光标不在单词上".to_owned();
            }
            Some(Err(err)) => {
                self.status_message = format!("选中下一处失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_match_bracket(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.jump_to_matching_bracket()),
            None => None,
        };
        match outcome {
            Some(Ok(true)) => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.reveal_caret = true;
                }
                self.status_message = "已跳转到匹配括号".to_owned();
            }
            Some(Ok(false)) => {
                self.status_message = "光标旁没有匹配的括号".to_owned();
            }
            Some(Err(err)) => {
                self.status_message = format!("跳转括号失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_clipboard_history(&mut self) {
        self.show_clipboard_history = true;
    }

    pub(crate) fn cmd_select_all_matches(&mut self) {
        self.select_all_matches();
    }

    pub(crate) fn cmd_split_toggle(&mut self) {
        self.toggle_split_view();
    }

    pub(crate) fn cmd_compare_with_disk(&mut self) {
        self.compare_with_disk();
    }

    pub(crate) fn cmd_repair_associations(&mut self) {
        self.repair_file_associations();
    }

    pub(crate) fn cmd_default_apps_settings(&mut self) {
        self.open_default_apps_settings();
    }

    pub(crate) fn cmd_check_update(&mut self) {
        self.open_update_dialog();
    }

    pub(crate) fn cmd_trim_trailing_whitespace(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.trim_trailing_whitespace()),
            None => None,
        };
        match outcome {
            Some(Ok(0)) => self.status_message = "没有需要清理的行尾空白".to_owned(),
            Some(Ok(count)) => self.status_message = format!("已清理 {count} 行的行尾空白"),
            Some(Err(err)) => {
                self.status_message = format!("清理行尾空白失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    fn sort_lines(&mut self, descending: bool) {
        self.with_editor(
            if descending {
                "降序排序"
            } else {
                "升序排序"
            },
            move |editor| editor.sort_lines(descending),
        );
    }

    pub(crate) fn cmd_sort_lines_asc(&mut self) {
        self.sort_lines(false);
    }

    pub(crate) fn cmd_sort_lines_desc(&mut self) {
        self.sort_lines(true);
    }

    fn sort_lines_case_insensitive(&mut self, descending: bool) {
        self.with_editor(
            if descending {
                "忽略大小写降序排序"
            } else {
                "忽略大小写升序排序"
            },
            move |editor| editor.sort_lines_case_insensitive(descending),
        );
    }

    pub(crate) fn cmd_sort_lines_ci_asc(&mut self) {
        self.sort_lines_case_insensitive(false);
    }

    pub(crate) fn cmd_sort_lines_ci_desc(&mut self) {
        self.sort_lines_case_insensitive(true);
    }

    pub(crate) fn cmd_join_lines(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.join_lines()),
            None => None,
        };
        match outcome {
            Some(Ok(true)) => self.status_message = "已合并行".to_owned(),
            Some(Ok(false)) => self.status_message = "没有可合并的行".to_owned(),
            Some(Err(err)) => {
                self.status_message = format!("合并行失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_remove_duplicate_lines(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.remove_duplicate_lines()),
            None => None,
        };
        match outcome {
            Some(Ok(0)) => self.status_message = "没有重复行".to_owned(),
            Some(Ok(count)) => self.status_message = format!("已删除 {count} 行重复行"),
            Some(Err(err)) => {
                self.status_message = format!("删除重复行失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_trim_leading_whitespace(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.trim_leading_whitespace()),
            None => None,
        };
        match outcome {
            Some(Ok(0)) => self.status_message = "没有需要清理的行首空白".to_owned(),
            Some(Ok(count)) => self.status_message = format!("已清理 {count} 行的行首空白"),
            Some(Err(err)) => {
                self.status_message = format!("清理行首空白失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    fn convert_indentation(&mut self, use_tabs: bool) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(tab.editor.convert_indentation(use_tabs)),
            None => None,
        };
        let label = if use_tabs { "制表符" } else { "空格" };
        match outcome {
            Some(Ok(0)) => self.status_message = format!("缩进已经是{label}"),
            Some(Ok(count)) => {
                self.status_message = format!("已将 {count} 行的缩进转换为{label}");
            }
            Some(Err(err)) => {
                self.status_message = format!("转换缩进失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_indent_to_spaces(&mut self) {
        self.convert_indentation(false);
    }

    pub(crate) fn cmd_indent_to_tabs(&mut self) {
        self.convert_indentation(true);
    }

    pub(crate) fn cmd_invert_case(&mut self) {
        self.transform_selection_extra("反转大小写", ferrite_core::Editor::invert_selection_case);
    }

    pub(crate) fn cmd_proper_case(&mut self) {
        self.transform_selection_extra("转换词首大写", ferrite_core::Editor::proper_selection_case);
    }

    fn transform_selection_extra(
        &mut self,
        label: &str,
        action: fn(&mut ferrite_core::Editor) -> ferrite_core::Result<bool>,
    ) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => Some(action(&mut tab.editor)),
            None => None,
        };
        match outcome {
            Some(Ok(true)) => self.status_message = format!("已{label}"),
            Some(Ok(false)) => self.status_message = "请先选择要转换的文本".to_owned(),
            Some(Err(err)) => {
                self.status_message = format!("{label}失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_fold_toggle(&mut self) {
        let outcome = self
            .tabs
            .get_mut(self.active)
            .map(|tab| tab.toggle_fold_at_caret());
        match outcome {
            Some(Ok(Some(true))) => self.status_message = "已折叠当前块".to_owned(),
            Some(Ok(Some(false))) => self.status_message = "已展开当前块".to_owned(),
            Some(Ok(None)) => self.status_message = "当前行没有可折叠的块".to_owned(),
            Some(Err(err)) => {
                self.status_message = format!("折叠失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_fold_all(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                let foldable = tab.has_foldable_regions();
                Some(tab.fold_all().map(|()| foldable))
            }
            None => None,
        };
        match outcome {
            Some(Ok(true)) => self.status_message = "已折叠全部可折叠块".to_owned(),
            Some(Ok(false)) => self.status_message = "当前文件没有可折叠的块".to_owned(),
            Some(Err(err)) => {
                self.status_message = format!("折叠全部失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_unfold_all(&mut self) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                let folded = tab.has_folded_regions();
                tab.unfold_all();
                Some(folded)
            }
            None => None,
        };
        match outcome {
            Some(true) => self.status_message = "已展开全部折叠块".to_owned(),
            Some(false) => self.status_message = "没有需要展开的折叠块".to_owned(),
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    pub(crate) fn cmd_format_document(&mut self) {
        self.format_active(false);
    }

    pub(crate) fn cmd_minify_document(&mut self) {
        self.format_active(true);
    }

    /// Formats or minifies the active document (or its selection) according to
    /// the document language.
    fn format_active(&mut self, minify: bool) {
        use ferrite_text_tools::format::{
            detect_kind, format_document_detailed, minify_document_detailed, FormatOptions,
        };

        let label = if minify {
            "压缩文档"
        } else {
            "格式化文档"
        };
        let Some(tab) = self.tabs.get(self.active) else {
            self.status_message = "没有打开的文档".to_owned();
            return;
        };
        if tab.editor.selection().is_empty()
            && tab.editor.document().len() as u64 > self.config.large_file_threshold_bytes
        {
            self.status_message = format!("大文件模式下不支持整篇{label}；请选中部分内容后再试");
            return;
        }
        let language_id = tab.language_id.clone();
        let file_name = tab
            .editor
            .document()
            .path()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        let Some(kind) = detect_kind(&language_id, file_name.as_deref()) else {
            let language = self
                .registry
                .find(&language_id)
                .map_or(language_id, |language| language.definition().name.clone());
            self.status_message = format!(
                "{label}不可用：当前文件类型（{language}）暂不支持，已支持 JSON/JSONC/JSON5/JSONL、SQL 与 XML/HTML"
            );
            return;
        };
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let selection = tab.editor.selection();
        let whole = selection.is_empty();
        let source = if whole {
            match tab.editor.document().text() {
                Ok(text) => text,
                Err(err) => {
                    self.status_message = format!("{label}失败：{}（{}）", err, err.code());
                    return;
                }
            }
        } else {
            match tab.editor.selected_text() {
                Some(text) => text,
                None => {
                    self.status_message = format!("{label}失败：无法读取选区内容");
                    return;
                }
            }
        };
        let eol = tab.editor.document().line_ending().as_str().to_owned();
        let options = FormatOptions {
            indent_width: tab.editor.tab_width(),
            indent_with_tabs: tab.editor.indent_with_tabs(),
            eol: &eol,
        };
        let outcome = if minify {
            minify_document_detailed(kind, &source, &eol)
        } else {
            format_document_detailed(kind, &source, &options)
        };
        let (mut replacement, recovered) = match outcome {
            Ok(pair) => pair,
            Err(err) => {
                self.status_message = format!("{label}失败：{}（{}）", err, err.code());
                return;
            }
        };
        if whole
            && (source.ends_with('\n') || source.ends_with('\r'))
            && !replacement.ends_with('\n')
        {
            replacement.push_str(&eol);
        }
        if replacement == source {
            self.status_message = if minify {
                "当前内容已是压缩格式".to_owned()
            } else {
                "当前内容已符合格式".to_owned()
            };
            return;
        }
        let before_len = source.len();
        let after_len = replacement.len();
        if whole {
            let caret_line = tab.editor.caret_line_col().0;
            match tab.editor.replace_entire_text(&replacement) {
                Ok(()) => {
                    let last_line = tab.editor.document().line_count().saturating_sub(1);
                    let target_line = caret_line.min(last_line);
                    if let Ok(range) = tab.editor.document().line_content_range(target_line) {
                        if let Err(err) = tab.editor.set_caret(range.start) {
                            self.status_message = format!("{label}后定位光标失败：{}", err.code());
                            return;
                        }
                    }
                    tab.reveal_caret = true;
                    let suffix = if recovered {
                        "（已自动补全不完整的末尾）"
                    } else {
                        ""
                    };
                    self.status_message =
                        format!("{label}完成{suffix}：{before_len} → {after_len} 字符");
                }
                Err(err) => {
                    self.status_message = format!("{label}失败：{}（{}）", err, err.code());
                }
            }
        } else {
            let start = selection.start();
            let end = selection.end();
            let new_end = start.saturating_add(replacement.len());
            match tab.editor.replace_range(start..end, &replacement) {
                Ok(()) => {
                    if let Err(err) = tab.editor.select_range(start..new_end) {
                        self.status_message = format!("{label}后恢复选区失败：{}", err.code());
                        return;
                    }
                    tab.reveal_caret = true;
                    self.status_message =
                        format!("{label}完成（选区）：{before_len} → {after_len} 字符");
                }
                Err(err) => {
                    self.status_message = format!("{label}失败：{}（{}）", err, err.code());
                }
            }
        }
    }

    pub(crate) fn cmd_find(&mut self) {
        self.open_find(false);
    }

    pub(crate) fn cmd_replace(&mut self) {
        self.open_find(true);
    }

    pub(crate) fn cmd_find_next(&mut self) {
        if self.search.query.is_empty() {
            self.open_find(false);
        } else {
            self.find_step(true);
        }
    }

    pub(crate) fn cmd_find_prev(&mut self) {
        if self.search.query.is_empty() {
            self.open_find(false);
        } else {
            self.find_step(false);
        }
    }

    pub(crate) fn cmd_find_in_files(&mut self) {
        self.open_find_files();
    }

    pub(crate) fn cmd_count_matches(&mut self) {
        if self.search.query.is_empty() {
            self.open_find(false);
        } else {
            self.count_matches();
        }
    }

    pub(crate) fn cmd_mark_all_matches(&mut self) {
        if self.search.query.is_empty() {
            self.search.open = true;
            self.search.tab = crate::app::FindTab::Mark;
            self.search.focus_query = true;
        } else {
            self.mark_all_matches();
        }
    }

    pub(crate) fn cmd_clear_marks(&mut self) {
        self.clear_marks();
    }

    pub(crate) fn cmd_toggle_bookmark(&mut self) {
        self.toggle_bookmark();
    }

    pub(crate) fn cmd_next_bookmark(&mut self) {
        self.next_bookmark();
    }

    pub(crate) fn cmd_previous_bookmark(&mut self) {
        self.previous_bookmark();
    }

    pub(crate) fn cmd_clear_bookmarks(&mut self) {
        self.clear_bookmarks();
    }

    pub(crate) fn cmd_goto_line(&mut self) {
        self.open_goto();
    }

    pub(crate) fn cmd_palette(&mut self) {
        self.open_palette();
    }

    pub(crate) fn cmd_toggle_line_numbers(&mut self) {
        self.toggle_line_numbers();
    }

    pub(crate) fn cmd_toggle_word_wrap(&mut self) {
        self.toggle_word_wrap();
    }

    pub(crate) fn cmd_toggle_whitespace(&mut self) {
        self.toggle_whitespace();
    }

    pub(crate) fn cmd_toggle_column_mode(&mut self) {
        self.toggle_column_mode();
    }

    pub(crate) fn cmd_toggle_highlight(&mut self) {
        self.toggle_highlighting();
    }

    pub(crate) fn cmd_toggle_current_line(&mut self) {
        self.toggle_current_line_highlight();
    }

    pub(crate) fn cmd_toggle_indent_guides(&mut self) {
        self.toggle_indent_guides();
    }

    pub(crate) fn cmd_toggle_markdown_rich(&mut self) {
        self.toggle_markdown_rich();
    }

    pub(crate) fn cmd_toggle_toolbar(&mut self) {
        self.toggle_toolbar();
    }

    pub(crate) fn cmd_toggle_workspace(&mut self) {
        self.toggle_workspace_sidebar();
    }

    pub(crate) fn cmd_zoom_in(&mut self) {
        self.change_font_size(1.0);
    }

    pub(crate) fn cmd_zoom_out(&mut self) {
        self.change_font_size(-1.0);
    }

    pub(crate) fn cmd_zoom_reset(&mut self) {
        self.reset_font_size();
    }

    pub(crate) fn cmd_toggle_theme(&mut self) {
        self.toggle_theme();
    }

    pub(crate) fn cmd_fullscreen(&mut self) {
        self.toggle_fullscreen();
    }

    fn apply_encoding(&mut self, encoding: Encoding) {
        self.set_active_encoding(encoding);
    }

    fn apply_line_ending(&mut self, line_ending: LineEnding) {
        self.set_active_line_ending(line_ending);
    }

    pub(crate) fn cmd_encoding_utf8(&mut self) {
        self.apply_encoding(Encoding::Utf8);
    }

    pub(crate) fn cmd_encoding_utf8_bom(&mut self) {
        self.apply_encoding(Encoding::Utf8Bom);
    }

    pub(crate) fn cmd_encoding_utf16le(&mut self) {
        self.apply_encoding(Encoding::Utf16Le);
    }

    pub(crate) fn cmd_encoding_utf16be(&mut self) {
        self.apply_encoding(Encoding::Utf16Be);
    }

    pub(crate) fn cmd_encoding_gb18030(&mut self) {
        self.apply_encoding(Encoding::Gb18030);
    }

    pub(crate) fn cmd_encoding_big5(&mut self) {
        self.apply_encoding(Encoding::Big5);
    }

    pub(crate) fn cmd_encoding_shift_jis(&mut self) {
        self.apply_encoding(Encoding::ShiftJis);
    }

    pub(crate) fn cmd_encoding_euc_kr(&mut self) {
        self.apply_encoding(Encoding::EucKr);
    }

    pub(crate) fn cmd_encoding_windows1252(&mut self) {
        self.apply_encoding(Encoding::Windows1252);
    }

    pub(crate) fn cmd_eol_lf(&mut self) {
        self.apply_line_ending(LineEnding::Lf);
    }

    pub(crate) fn cmd_eol_crlf(&mut self) {
        self.apply_line_ending(LineEnding::CrLf);
    }

    pub(crate) fn cmd_eol_cr(&mut self) {
        self.apply_line_ending(LineEnding::Cr);
    }

    pub(crate) fn cmd_preferences(&mut self) {
        self.open_preferences(PrefTab::General);
    }

    pub(crate) fn cmd_plugins(&mut self) {
        self.show_plugins = !self.show_plugins;
    }

    pub(crate) fn cmd_next_tab(&mut self) {
        self.activate_next_tab();
    }

    pub(crate) fn cmd_previous_tab(&mut self) {
        self.activate_previous_tab();
    }

    pub(crate) fn cmd_about(&mut self) {
        self.show_about = !self.show_about;
    }

    pub(crate) fn cmd_shortcuts(&mut self) {
        self.show_shortcuts = !self.show_shortcuts;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn command_ids_are_unique_and_namespaced() {
        let mut seen = HashSet::new();
        for command in BUILTIN_COMMANDS {
            assert!(seen.insert(command.id), "duplicate id {}", command.id);
            assert!(
                command.id.contains('.'),
                "command id {} must be namespaced",
                command.id
            );
            assert!(!command.title.is_empty());
            assert!(!command.category.is_empty());
        }
    }

    #[test]
    fn lookup_finds_every_builtin() {
        for command in BUILTIN_COMMANDS {
            assert!(find_builtin(command.id).is_some(), "{}", command.id);
        }
        assert!(find_builtin("missing.command").is_none());
    }

    #[test]
    fn every_menu_category_has_commands() {
        let categories: HashSet<&str> = BUILTIN_COMMANDS.iter().map(|c| c.category).collect();
        for expected in [
            "文件", "编辑", "搜索", "视图", "编码", "设置", "插件", "窗口", "帮助",
        ] {
            assert!(categories.contains(expected), "missing category {expected}");
        }
    }
}
