//! Higher-level editor features: clipboard history, split view, disk diff and
//! search option persistence.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use eframe::egui;
use ferrite_core::{find_all, find_all_in, Document};

use crate::app::{DiffView, FerriteApp, SearchMode, SplitView};
use crate::diff;
use crate::updater::{self, UpdateEvent, UpdatePhase};

impl FerriteApp {
    const MAX_CLIPBOARD_ENTRIES: usize = 30;
    const MAX_CLIPBOARD_ENTRY_BYTES: usize = 2 * 1024 * 1024;
    const MAX_SELECT_ALL_MATCHES: usize = 10_000;
    const MAX_DIFF_BYTES: u64 = 8 * 1024 * 1024;
    const MAX_DIFF_ROWS: usize = 20_000;

    /// Adds `text` to the in-app clipboard history (deduplicated, newest
    /// first). Empty and very large clips are ignored.
    pub(crate) fn record_clipboard_text(&mut self, text: &str) {
        if text.is_empty() || text.len() > Self::MAX_CLIPBOARD_ENTRY_BYTES {
            return;
        }
        self.clipboard_history.retain(|entry| entry != text);
        self.clipboard_history.insert(0, text.to_owned());
        self.clipboard_history.truncate(Self::MAX_CLIPBOARD_ENTRIES);
    }

    /// Moves clipboard texts emitted by the editor view into the history.
    pub(crate) fn drain_tab_clipboard_events(&mut self) {
        let mut collected = Vec::new();
        for tab in &mut self.tabs {
            if let Some(text) = tab.pending_clipboard.take() {
                collected.push(text);
            }
        }
        for text in collected {
            self.record_clipboard_text(&text);
        }
    }

    /// Pastes one clipboard-history entry into the active editor.
    pub(crate) fn paste_clipboard_entry(&mut self, text: &str) {
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                tab.column = None;
                let result = tab.editor.paste_text(text);
                if result.is_ok() {
                    tab.reveal_caret = true;
                }
                Some(result)
            }
            None => None,
        };
        match outcome {
            Some(Ok(())) => {
                self.focus_editor = true;
                self.status_message = "已从剪贴板历史粘贴".to_owned();
            }
            Some(Err(err)) => {
                self.status_message = format!("粘贴失败：{}（{}）", err, err.code());
            }
            None => self.status_message = "没有打开的文档".to_owned(),
        }
    }

    /// Selects every match of the current search query as multi-cursors.
    pub(crate) fn select_all_matches(&mut self) {
        if self.search.query.is_empty() {
            self.search.message = Some("请输入要查找的内容".to_owned());
            return;
        }
        let options = self.search.options();
        let query = self.search.query.clone();
        let scope = if self.search.in_selection {
            self.active_selection_range()
        } else {
            None
        };
        let Some(tab) = self.tabs.get(self.active) else {
            self.search.message = Some("没有打开的文档".to_owned());
            return;
        };
        let matches = match scope {
            Some(range) => find_all_in(tab.editor.document(), &query, &options, range),
            None => find_all(tab.editor.document(), &query, &options),
        };
        let ranges: Vec<_> = match matches {
            Ok(found) => found.into_iter().map(|m| m.range()).collect(),
            Err(err) => {
                self.search.message = Some(format!("查找失败：{}（{}）", err, err.code()));
                return;
            }
        };
        if ranges.is_empty() {
            self.search.message = Some(format!("未找到“{query}”"));
            return;
        }
        let total = ranges.len();
        let outcome = match self.tabs.get_mut(self.active) {
            Some(tab) => {
                tab.column = None;
                tab.editor
                    .select_ranges(&ranges, Self::MAX_SELECT_ALL_MATCHES)
            }
            None => return,
        };
        match outcome {
            Ok(count) => {
                self.focus_editor = true;
                let suffix = if total > count {
                    format!("（共 {total} 处，已选择前 {count} 处）")
                } else {
                    String::new()
                };
                self.search.message = Some(format!("已选中 {count} 处匹配{suffix}"));
                self.status_message = format!("已选中 {count} 处匹配");
            }
            Err(err) => {
                self.search.message = Some(format!("全选匹配失败：{}（{}）", err, err.code()));
            }
        }
    }

    /// Toggles the side-by-side split editor.
    pub(crate) fn toggle_split_view(&mut self) {
        if self.split_view.take().is_some() {
            self.status_message = "已关闭拆分视图".to_owned();
            return;
        }
        let Some(active_tab) = self.tabs.get(self.active) else {
            self.status_message = "没有打开的文档".to_owned();
            return;
        };
        let left = active_tab.id;
        let right = if self.tabs.len() > 1 {
            self.tabs[(self.active + 1) % self.tabs.len()].id
        } else {
            left
        };
        self.split_view = Some(SplitView {
            left,
            right,
            focus_right: false,
        });
        let right_name = self
            .tabs
            .iter()
            .find(|tab| tab.id == right)
            .map(|tab| tab.display_name.clone())
            .unwrap_or_default();
        self.status_message = format!("已开启拆分视图：右侧显示 {right_name}");
    }

    /// Keeps the split pane ids consistent with the active tab and open tabs.
    pub(crate) fn sync_split_state(&mut self) {
        let Some(active_id) = self.tabs.get(self.active).map(|tab| tab.id) else {
            self.split_view = None;
            return;
        };
        let Some(split) = self.split_view.as_mut() else {
            return;
        };
        if split.focus_right {
            split.right = active_id;
        } else {
            split.left = active_id;
        }
        let left_exists = self.tabs.iter().any(|tab| tab.id == split.left);
        let right_exists = self.tabs.iter().any(|tab| tab.id == split.right);
        if !left_exists || !right_exists {
            self.split_view = None;
        }
    }

    /// Applies the focused split side after both panes have rendered.
    pub(crate) fn focus_split_pane_from_memory(&mut self, ctx: &egui::Context) {
        let Some(split) = self.split_view.clone() else {
            return;
        };
        let right_focused = ctx.memory(|m| m.has_focus(crate::view::split_view_id()));
        let left_focused = ctx.memory(|m| m.has_focus(crate::view::editor_view_id()));
        if right_focused && !left_focused {
            if let Some(index) = self.tab_index(split.right) {
                self.active = index;
            }
            if let Some(state) = self.split_view.as_mut() {
                state.focus_right = true;
            }
        } else if left_focused && !right_focused {
            if let Some(index) = self.tab_index(split.left) {
                self.active = index;
            }
            if let Some(state) = self.split_view.as_mut() {
                state.focus_right = false;
            }
        }
    }

    /// Opens a side-by-side comparison between the active document and the
    /// file currently stored on disk.
    pub(crate) fn compare_with_disk(&mut self) {
        let Some(tab) = self.active_tab() else {
            self.status_message = "没有打开的文档".to_owned();
            return;
        };
        let display_name = tab.display_name.clone();
        if tab.remote.is_some() {
            self.status_message = "远程文件暂不支持与磁盘版本对比".to_owned();
            return;
        }
        let Some(path) = tab
            .editor
            .document()
            .path()
            .map(std::path::Path::to_path_buf)
        else {
            self.status_message = "未保存的文件没有磁盘版本可对比".to_owned();
            return;
        };
        if tab.editor.document().len() as u64 > Self::MAX_DIFF_BYTES {
            self.status_message = "文件过大（超过 8 MB），暂不支持全文对比".to_owned();
            return;
        }
        let Ok(metadata) = std::fs::metadata(&path) else {
            self.status_message = "磁盘上找不到这个文件".to_owned();
            return;
        };
        if metadata.len() > Self::MAX_DIFF_BYTES {
            self.status_message = "磁盘文件过大（超过 8 MB），暂不支持全文对比".to_owned();
            return;
        }
        let Ok(disk_document) = Document::open(&path) else {
            self.status_message = "无法读取磁盘版本".to_owned();
            return;
        };
        let Ok(disk_text) = disk_document.text() else {
            self.status_message = "无法解码磁盘版本".to_owned();
            return;
        };
        let Ok(current_text) = tab.editor.document().text() else {
            self.status_message = "无法读取当前文档内容".to_owned();
            return;
        };
        let (rows, truncated, added, removed) =
            diff::diff_lines(&disk_text, &current_text, Self::MAX_DIFF_ROWS);
        let message = if added == 0 && removed == 0 {
            Some("当前内容与磁盘版本一致".to_owned())
        } else if truncated {
            Some(format!(
                "差异较多，仅显示前 {} 行（新增 {added} 行，删除 {removed} 行）",
                Self::MAX_DIFF_ROWS
            ))
        } else {
            None
        };
        self.diff_view = Some(DiffView {
            title: format!("与磁盘版本对比 — {display_name}"),
            rows,
            added,
            removed,
            message,
        });
    }

    /// Mirrors the find-dialog options into `AppConfig`, saving when changed.
    pub(crate) fn sync_search_preferences(&mut self) {
        let mode = match self.search.mode {
            SearchMode::Normal => "normal",
            SearchMode::Extended => "extended",
            SearchMode::Regex => "regex",
        };
        let config = &mut self.config;
        let mut changed = false;
        let mut update_bool = |field: &mut bool, value: bool| {
            if *field != value {
                *field = value;
                changed = true;
            }
        };
        update_bool(
            &mut config.search_case_sensitive,
            self.search.case_sensitive,
        );
        update_bool(&mut config.search_whole_word, self.search.whole_word);
        update_bool(&mut config.search_match_newline, self.search.match_newline);
        update_bool(&mut config.search_backward, self.search.backward);
        update_bool(&mut config.search_wrap_around, self.search.wrap_around);
        update_bool(&mut config.search_in_selection, self.search.in_selection);
        update_bool(&mut config.search_pinned, self.search.pinned);
        if config.search_mode != mode {
            config.search_mode = mode.to_owned();
            changed = true;
        }
        if changed {
            self.save_config();
        }
    }

    /// Attaches the loopback listener used for single-instance forwarding.
    pub(crate) fn set_instance_receiver(
        &mut self,
        receiver: Option<std::sync::mpsc::Receiver<Vec<std::path::PathBuf>>>,
    ) {
        self.instance_rx = receiver;
    }

    /// Polls requests forwarded by later launches (file association opens).
    pub(crate) fn poll_instance_requests(&mut self, ctx: &egui::Context) {
        let mut requests = Vec::new();
        if let Some(receiver) = &self.instance_rx {
            while let Ok(paths) = receiver.try_recv() {
                requests.push(paths);
            }
        }
        if requests.is_empty() {
            return;
        }
        for paths in requests {
            let count = paths.len();
            for path in paths {
                self.open_file(path.as_path());
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if count > 0 {
                self.status_message = format!("已在已有窗口打开 {count} 个文件");
            }
            self.focus_editor = true;
        }
    }

    /// Opens the update dialog and starts a version check when idle.
    pub(crate) fn open_update_dialog(&mut self) {
        self.update.open = true;
        if matches!(self.update.phase, UpdatePhase::Idle) {
            self.start_update_check();
        }
    }

    /// Starts checking the configured version endpoint in a worker thread.
    pub(crate) fn start_update_check(&mut self) {
        self.update.open = true;
        self.update.phase = UpdatePhase::Checking;
        self.update.notice = None;
        self.update.receiver = Some(updater::start_check(
            updater::update_endpoint(),
            crate::app_version().to_owned(),
        ));
    }

    /// Starts downloading the available installer in a worker thread.
    pub(crate) fn start_update_download(&mut self) {
        let UpdatePhase::Available(manifest) = &self.update.phase else {
            return;
        };
        let manifest = manifest.clone();
        self.update.notice = None;
        self.update.phase = UpdatePhase::Downloading {
            downloaded: 0,
            total: manifest.installer_size,
        };
        self.update.receiver = Some(updater::start_download(manifest));
    }

    /// Drains completion/progress events from the background update worker.
    pub(crate) fn poll_update_events(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(receiver) = &self.update.receiver {
            while let Ok(event) = receiver.try_recv() {
                events.push(event);
            }
            if !events.is_empty() || self.update.receiver.is_some() {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        for event in events {
            match event {
                UpdateEvent::Checked(Ok(manifest)) => {
                    if updater::is_newer_version(&manifest.version, crate::app_version()) {
                        self.update.phase = UpdatePhase::Available(manifest);
                    } else {
                        self.update.phase = UpdatePhase::UpToDate;
                        self.update.receiver = None;
                    }
                }
                UpdateEvent::Checked(Err(err)) => {
                    self.update.phase = UpdatePhase::Error(err);
                    self.update.receiver = None;
                }
                UpdateEvent::Progress { downloaded, total } => {
                    if let UpdatePhase::Downloading {
                        downloaded: current_downloaded,
                        total: current_total,
                    } = &mut self.update.phase
                    {
                        *current_downloaded = downloaded;
                        if total > 0 {
                            *current_total = total;
                        }
                    }
                }
                UpdateEvent::Downloaded(Ok(downloaded)) => {
                    self.update.phase = UpdatePhase::Ready {
                        manifest: downloaded.manifest,
                        path: downloaded.path,
                    };
                    self.update.receiver = None;
                    self.update.notice = None;
                }
                UpdateEvent::Downloaded(Err(err)) => {
                    self.update.phase = UpdatePhase::Error(err);
                    self.update.receiver = None;
                }
            }
        }
    }

    /// Launches a verified installer silently and closes Ferrite so the
    /// installer can replace the executable. Dirty documents block the action.
    pub(crate) fn install_downloaded_update(&mut self, installer: &Path) {
        if self.tabs.iter().any(|tab| tab.editor.is_dirty()) {
            self.update.notice =
                Some("有未保存的文档，请先保存全部文件，再点击“安装并重启”。".to_owned());
            return;
        }
        if !installer.is_file() {
            self.update.notice = Some("更新安装包不存在，请重新检查更新。".to_owned());
            return;
        }
        let spawn = Command::new(installer)
            .args([
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/CLOSEAPPLICATIONS",
            ])
            .spawn();
        match spawn {
            Ok(_) => {
                self.update.notice = Some("正在运行安装程序并重启 Ferrite…".to_owned());
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(err) => {
                self.update.notice = Some(format!("无法启动安装程序：{err}"));
            }
        }
    }

    /// Registers Ferrite's ProgID, Open With verbs and common text extensions.
    pub(crate) fn repair_file_associations(&mut self) {
        match crate::associations::register_file_associations() {
            Ok(()) => {
                self.status_message =
                    "已修复文件关联：.txt / .md / .log / .json 等常见文本文件已登记为 Ferrite，可在“默认应用”中确认"
                        .to_owned();
            }
            Err(err) => {
                self.status_message = format!("修复文件关联失败：{err}");
            }
        }
    }

    /// Opens Windows Settings so the user can confirm Ferrite as default app.
    pub(crate) fn open_default_apps_settings(&mut self) {
        match crate::associations::open_default_apps_settings() {
            Ok(()) => {
                self.status_message = "已打开 Windows 默认应用设置".to_owned();
            }
            Err(err) => {
                self.status_message = format!("无法打开默认应用设置：{err}");
            }
        }
    }
}
