//! Polished VS Code-inspired workspace explorer panel.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui::{self, Align, Color32, FontId, Layout, RichText, Sense, TextEdit, Vec2};

use crate::app::{ClipboardSource, FerriteApp};
use crate::explorer_search::{ExplorerSearchMode, ExplorerSearchResult};
use crate::icons::{paint_icon, Icon};
use crate::theme::{Palette, ThemeMode};
use crate::workspace::WorkspaceEntry;

/// Height of one compact explorer tree row.
pub(crate) const TREE_ROW_HEIGHT: f32 = 21.0;
/// Horizontal indentation per directory level.
pub(crate) const TREE_INDENT: f32 = 14.0;
/// Main label size in explorer trees.
pub(crate) const TREE_FONT_SIZE: f32 = 13.0;
/// Secondary label size used for paths, sizes and hints.
pub(crate) const TREE_SUBTEXT_SIZE: f32 = 10.5;

/// Action deferred until after the panel has been drawn.
enum ExplorerAction {
    OpenFolder(PathBuf),
    Open(PathBuf, Option<std::ops::Range<usize>>),
    Toggle(PathBuf),
    Reveal(PathBuf),
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    Delete(PathBuf),
    Cut(PathBuf),
    CopyEntry(PathBuf),
    Paste(PathBuf),
    MoveTo(PathBuf),
    CopyTo(PathBuf),
    CopyPath(PathBuf),
    CopyName(PathBuf),
    CopyDirectory(PathBuf),
    RefreshDir(PathBuf),
    CollapseResults(bool),
    CloseFolder,
}

impl FerriteApp {
    /// Draws the complete explorer, including recents, search and results.
    pub(crate) fn show_explorer_panel(&mut self, ctx: &egui::Context) {
        if self.config.show_remote_explorer {
            self.show_remote_explorer_panel(ctx);
            return;
        }
        let palette = self.palette;
        let mut action = None;
        let mut pick_folder = false;
        let mut refresh = false;
        let mut collapse_sidebar = false;
        let mut switch_remote = false;
        let mut start_search = false;
        let mut show_recents = false;
        let mut focus_search = false;
        let mut hide_search = false;

        let panel_response = egui::SidePanel::left("ferrite_workspace_sidebar")
            .resizable(true)
            .default_width(300.0)
            .min_width(260.0)
            .max_width(600.0)
            .frame(crate::theme::panel_frame(palette.sidebar_bg, 6.0, 4.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // Lay out the fixed-width icon cluster from the right so the
                    // title takes exactly the remaining width. A title sized by
                    // an approximate constant overflows by a few pixels, and
                    // egui's resizable SidePanel feeds that overflow back into
                    // its stored width every frame (auto-widening the sidebar).
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if explorer_icon(ui, &palette, Icon::CollapseSidebar, "收起资源空间", true)
                            .clicked()
                        {
                            collapse_sidebar = true;
                        }
                        if explorer_icon(
                            ui,
                            &palette,
                            Icon::Refresh,
                            "刷新文件列表",
                            self.workspace.folder().is_some(),
                        )
                        .clicked()
                        {
                            refresh = true;
                        }
                        let recent_id = ui.make_persistent_id("ferrite_explorer_show_recents");
                        show_recents =
                            ui.data_mut(|data| data.get_temp::<bool>(recent_id).unwrap_or(false));
                        if explorer_icon_state(
                            ui,
                            &palette,
                            Icon::Recent,
                            "最近打开的文件夹",
                            show_recents,
                        )
                        .clicked()
                        {
                            show_recents = !show_recents;
                        }
                        ui.data_mut(|data| data.insert_temp(recent_id, show_recents));
                        if explorer_icon(ui, &palette, Icon::Folder, "打开文件夹…", true).clicked()
                        {
                            pick_folder = true;
                        }
                        if explorer_icon_state(
                            ui,
                            &palette,
                            Icon::Search,
                            "搜索文件和内容",
                            self.explorer_search_visible,
                        )
                        .clicked()
                        {
                            self.explorer_search_visible = !self.explorer_search_visible;
                            focus_search = self.explorer_search_visible;
                            if !self.explorer_search_visible {
                                self.explorer_search.query.clear();
                                self.explorer_search.schedule();
                            }
                        }
                        if explorer_icon(ui, &palette, Icon::Remote, "SSH 远程资源管理器", true)
                            .clicked()
                        {
                            switch_remote = true;
                        }
                        let (title_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width().max(70.0), explorer_button_size()),
                            Sense::hover(),
                        );
                        draw_clipped_text(
                            ui,
                            title_rect.min + Vec2::new(0.0, 11.0),
                            title_rect.right(),
                            "资源管理器",
                            FontId::proportional(13.0),
                            palette.fg,
                        );
                    });
                });
                ui.add_space(1.0);

                if self.workspace.folder().is_none() {
                    show_empty_workspace(ui, self, &palette, &mut pick_folder, &mut action);
                    return;
                }

                let root = self.workspace.folder().unwrap().to_path_buf();
                if self.explorer_search_visible {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        // Reserve the clear button from the right so the entry
                        // takes the exact remaining width; an approximate
                        // subtraction overflows the panel width by a few pixels
                        // and egui's resizable SidePanel feeds that overflow
                        // back into its width on every frame.
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !self.explorer_search.query.is_empty()
                                && explorer_icon(ui, &palette, Icon::Close, "清除搜索", true)
                                    .clicked()
                            {
                                self.explorer_search.query.clear();
                                self.explorer_search.schedule();
                                start_search = true;
                                focus_search = true;
                            }
                            let search_response = ui.add_sized(
                                [ui.available_width(), 26.0],
                                TextEdit::singleline(&mut self.explorer_search.query)
                                    .hint_text("搜索文件名或内容")
                                    .desired_width(f32::INFINITY),
                            );
                            if focus_search {
                                search_response.request_focus();
                            }
                            if search_response.changed() {
                                self.explorer_search.schedule();
                            }
                            if search_response.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                start_search = true;
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                self.explorer_search.query.clear();
                                self.explorer_search.schedule();
                                hide_search = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if segmented_button(
                            ui,
                            &palette,
                            "名称",
                            self.explorer_search.mode == ExplorerSearchMode::Name,
                            "按文件名和文件夹名搜索",
                        )
                        .clicked()
                        {
                            self.explorer_search.mode = ExplorerSearchMode::Name;
                            self.explorer_search.schedule();
                        }
                        if segmented_button(
                            ui,
                            &palette,
                            "内容",
                            self.explorer_search.mode == ExplorerSearchMode::Content,
                            "在文本文件内容中搜索",
                        )
                        .clicked()
                        {
                            self.explorer_search.mode = ExplorerSearchMode::Content;
                            self.explorer_search.schedule();
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_toggle(
                                ui,
                                &palette,
                                "Aa",
                                self.explorer_search.case_sensitive,
                                "区分大小写",
                            )
                            .clicked()
                            {
                                self.explorer_search.case_sensitive =
                                    !self.explorer_search.case_sensitive;
                                self.explorer_search.schedule();
                            }
                            if compact_toggle(
                                ui,
                                &palette,
                                "ab",
                                self.explorer_search.whole_word,
                                "全字匹配",
                            )
                            .clicked()
                            {
                                self.explorer_search.whole_word = !self.explorer_search.whole_word;
                                self.explorer_search.schedule();
                            }
                        });
                    });
                    ui.add_space(5.0);
                    if self.explorer_search.is_running() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("正在搜索…")
                                    .small()
                                    .color(palette.tab_inactive_fg),
                            );
                        });
                    }
                    if let Some(due) = self.explorer_search.due {
                        if Instant::now() >= due {
                            start_search = true;
                        }
                    }
                }

                if self.explorer_search_visible
                    && (start_search
                        || (self.explorer_search.needs_search()
                            && (self.explorer_search.query.trim().is_empty()
                                || self.explorer_search.report.is_none())))
                {
                    self.explorer_selected_match = None;
                    self.explorer_search.start(&root);
                }

                let query = self.explorer_search.query.trim().to_owned();
                if self.explorer_search_visible && !query.is_empty() {
                    show_search_summary(ui, self, &palette, &mut action);
                    ui.separator();
                    show_search_results(ui, self, &palette, &root, &query, &mut action);
                } else {
                    if show_recents {
                        show_recent_folders(ui, self, &palette, &mut action);
                        ui.separator();
                    }
                    show_workspace_tree(ui, self, &palette, &root, &mut action);
                }
                if let Some(error) = self.workspace.error().map(str::to_owned) {
                    ui.label(RichText::new(error).color(palette.error).small());
                }
            });
        self.explorer_panel_rect = Some(panel_response.response.rect);

        if hide_search {
            self.explorer_search_visible = false;
            self.explorer_selected_match = None;
        }
        if switch_remote {
            self.open_remote_explorer();
        }
        if pick_folder {
            self.open_folder_dialog();
        }
        if refresh {
            self.refresh_workspace();
            if self.explorer_search.needs_search() {
                self.explorer_search
                    .start(self.workspace.folder().unwrap_or(Path::new(".")));
            }
        }
        if collapse_sidebar {
            self.toggle_workspace_sidebar();
        }
        match action {
            Some(ExplorerAction::OpenFolder(path)) => self.set_workspace_folder(path),
            Some(ExplorerAction::Open(path, range)) => self.open_file_at(&path, range),
            Some(ExplorerAction::Toggle(path)) => self.workspace.toggle(&path),
            Some(ExplorerAction::Reveal(path)) => match crate::app::reveal_in_file_manager(&path) {
                Ok(()) => self.status_message = format!("已打开：{}", path.display()),
                Err(err) => self.status_message = format!("打开失败：{err}"),
            },
            Some(ExplorerAction::NewFile(dir)) => self.open_new_file_local(dir),
            Some(ExplorerAction::NewFolder(dir)) => self.open_new_folder_local(dir),
            Some(ExplorerAction::Rename(path)) => self.open_rename_local(path),
            Some(ExplorerAction::Delete(path)) => self.request_delete_local(path),
            Some(ExplorerAction::Cut(path)) => self.set_local_clipboard(path, true),
            Some(ExplorerAction::CopyEntry(path)) => self.set_local_clipboard(path, false),
            Some(ExplorerAction::Paste(dir)) => self.paste_local_into(dir),
            Some(ExplorerAction::MoveTo(path)) => self.move_local_with_picker(path),
            Some(ExplorerAction::CopyTo(path)) => self.copy_local_with_picker(path),
            Some(ExplorerAction::CopyPath(path)) => {
                self.ctx.copy_text(path.display().to_string());
                self.status_message = format!("已复制路径：{}", path.display());
            }
            Some(ExplorerAction::CopyName(path)) => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.ctx.copy_text(name.clone());
                self.status_message = format!("已复制名称：{name}");
            }
            Some(ExplorerAction::CopyDirectory(path)) => {
                let dir = path.parent().unwrap_or(&path).display().to_string();
                self.ctx.copy_text(dir.clone());
                self.status_message = format!("已复制目录：{dir}");
            }
            Some(ExplorerAction::RefreshDir(dir)) => self.refresh_local_dir(&dir),
            Some(ExplorerAction::CloseFolder) => self.close_workspace_folder(),
            Some(ExplorerAction::CollapseResults(collapse)) => {
                if collapse {
                    self.explorer_search.collapsed_files.extend(
                        self.explorer_search
                            .report
                            .as_ref()
                            .into_iter()
                            .flat_map(|report| {
                                report.results.iter().map(|result| result.path.clone())
                            }),
                    );
                } else {
                    self.explorer_search.collapsed_files.clear();
                }
            }
            None => {}
        }
    }

    fn show_explorer_tree(
        &mut self,
        ui: &mut egui::Ui,
        palette: &Palette,
        dir: &Path,
        depth: usize,
        action: &mut Option<ExplorerAction>,
    ) {
        let entries = self.workspace.entries(dir).to_vec();
        let can_paste = matches!(&self.explorer_clipboard, Some(clip) if matches!(clip.source, ClipboardSource::Local(_)));
        for entry in entries {
            let expanded = entry.is_dir && self.workspace.is_expanded(&entry.path);
            let active = self
                .active_tab()
                .and_then(|tab| tab.editor.document().path())
                == Some(entry.path.as_path());
            let selected = self.explorer_selected.as_deref() == Some(entry.path.as_path());
            let response =
                explorer_tree_row(ui, palette, &entry, depth, expanded, selected, active);
            handle_entry_response(
                ui,
                response,
                &entry,
                &mut self.explorer_selected,
                can_paste,
                action,
            );
            if expanded {
                self.show_explorer_tree(ui, palette, &entry.path, depth + 1, action);
            }
        }
    }
}

fn show_workspace_tree(
    ui: &mut egui::Ui,
    app: &mut FerriteApp,
    palette: &Palette,
    root: &Path,
    action: &mut Option<ExplorerAction>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let root_label = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        let (icon_rect, _) =
            ui.allocate_exact_size(Vec2::splat(explorer_icon_size()), Sense::hover());
        paint_icon(ui.painter(), icon_rect, Icon::Folder, palette.folder);
        // Exact width of the right-hand control cluster: four 24px buttons,
        // their 1px gaps, and the 9px splitter gap.
        let reserved = 4.0 * explorer_button_size() + 4.0 * 1.0 + 10.0;
        let (root_rect, response) = ui.allocate_exact_size(
            Vec2::new(
                (ui.available_width() - reserved).max(40.0),
                explorer_button_size(),
            ),
            Sense::click(),
        );
        if response.hovered() {
            ui.painter().rect_filled(root_rect, 4.0, palette.hover_bg);
        }
        draw_clipped_text(
            ui,
            root_rect.min + Vec2::new(2.0, 11.0),
            root_rect.right(),
            &root_label,
            FontId::proportional(TREE_FONT_SIZE),
            palette.fg,
        );
        response
            .on_hover_text(root.display().to_string())
            .context_menu(|ui| {
                if ui.button("新建文件…").clicked() {
                    *action = Some(ExplorerAction::NewFile(root.to_path_buf()));
                    ui.close_menu();
                }
                if ui.button("新建文件夹…").clicked() {
                    *action = Some(ExplorerAction::NewFolder(root.to_path_buf()));
                    ui.close_menu();
                }
                if matches!(app.explorer_clipboard, Some(ref clip) if matches!(clip.source, ClipboardSource::Local(_)))
                    && ui.button("粘贴").clicked()
                {
                    *action = Some(ExplorerAction::Paste(root.to_path_buf()));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("刷新").clicked() {
                    *action = Some(ExplorerAction::RefreshDir(root.to_path_buf()));
                    ui.close_menu();
                }
                if ui.button("在文件管理器中打开").clicked() {
                    *action = Some(ExplorerAction::Reveal(root.to_path_buf()));
                    ui.close_menu();
                }
                if ui.button("复制文件夹路径").clicked() {
                    *action = Some(ExplorerAction::CopyPath(root.to_path_buf()));
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("关闭文件夹").clicked() {
                    *action = Some(ExplorerAction::CloseFolder);
                    ui.close_menu();
                }
            });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            if explorer_icon_state(
                ui,
                palette,
                Icon::ListView,
                "列表视图",
                app.explorer_list_view,
            )
            .clicked()
            {
                app.explorer_list_view = true;
            }
            if explorer_icon_state(
                ui,
                palette,
                Icon::TreeView,
                "树状视图",
                !app.explorer_list_view,
            )
            .clicked()
            {
                app.explorer_list_view = false;
            }
            explorer_group_divider(ui, palette);
            if explorer_icon(ui, palette, Icon::FoldAll, "全部折叠", true).clicked() {
                app.workspace.collapse_all();
            }
            if explorer_icon(ui, palette, Icon::UnfoldAll, "全部展开", true).clicked() {
                app.workspace.expand_all();
            }
        });
    });
    ui.add_space(1.0);
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("ferrite_workspace_tree")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if app.explorer_list_view {
                let can_paste = matches!(&app.explorer_clipboard, Some(clip) if matches!(clip.source, ClipboardSource::Local(_)));
                for entry in app.workspace.entries(root).to_vec() {
                    let selected = app.explorer_selected.as_deref() == Some(entry.path.as_path());
                    let active = app
                        .active_tab()
                        .and_then(|tab| tab.editor.document().path())
                        == Some(entry.path.as_path());
                    let response =
                        explorer_tree_row(ui, palette, &entry, 1, false, selected, active);
                    handle_entry_response(
                        ui,
                        response,
                        &entry,
                        &mut app.explorer_selected,
                        can_paste,
                        action,
                    );
                }
            } else {
                app.show_explorer_tree(ui, palette, root, 1, action);
            }
        });
    if app.workspace.is_empty_dir(root) {
        show_empty_state(
            ui,
            palette,
            Icon::Folder,
            "文件夹是空的",
            "使用“打开文件夹”切换工作区",
        );
    }
}

fn show_search_summary(
    ui: &mut egui::Ui,
    app: &mut FerriteApp,
    palette: &Palette,
    action: &mut Option<ExplorerAction>,
) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if explorer_icon(ui, palette, Icon::UnfoldAll, "展开所有结果分组", true).clicked()
            {
                *action = Some(ExplorerAction::CollapseResults(false));
            }
            if explorer_icon(ui, palette, Icon::FoldAll, "折叠所有结果分组", true).clicked()
            {
                *action = Some(ExplorerAction::CollapseResults(true));
            }
            let (status_rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width().max(40.0), 20.0),
                Sense::hover(),
            );
            let status = app
                .explorer_search
                .report
                .as_ref()
                .map(|report| report.status.as_str())
                .unwrap_or("准备搜索");
            draw_clipped_text(
                ui,
                status_rect.min + Vec2::new(0.0, 10.0),
                status_rect.right(),
                status,
                FontId::proportional(10.5),
                palette.tab_inactive_fg,
            );
        });
    });
}

fn show_search_results(
    ui: &mut egui::Ui,
    app: &mut FerriteApp,
    palette: &Palette,
    root: &Path,
    query: &str,
    action: &mut Option<ExplorerAction>,
) {
    let Some(report) = app.explorer_search.report.clone() else {
        if app.explorer_search.is_running() {
            show_loading_results(ui, palette);
        }
        return;
    };
    if report.results.is_empty() {
        show_empty_state(
            ui,
            palette,
            Icon::Find,
            "没有找到匹配项",
            "试试其他关键词，或切换“名称 / 内容”搜索",
        );
        return;
    }

    let content_mode = report.results.iter().any(|result| result.line.is_some());
    let mut groups: BTreeMap<PathBuf, Vec<&ExplorerSearchResult>> = BTreeMap::new();
    for result in &report.results {
        groups.entry(result.path.clone()).or_default().push(result);
    }

    egui::ScrollArea::vertical()
        .id_salt("ferrite_explorer_search_results")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (path, results) in groups {
                if content_mode {
                    show_result_group(ui, app, palette, root, query, &path, &results, action);
                } else {
                    show_name_result(ui, app, palette, root, &path, action);
                }
            }
            ui.add_space(8.0);
        });
}

#[allow(clippy::too_many_arguments)]
fn show_result_group(
    ui: &mut egui::Ui,
    app: &mut FerriteApp,
    palette: &Palette,
    root: &Path,
    query: &str,
    path: &Path,
    results: &[&ExplorerSearchResult],
    action: &mut Option<ExplorerAction>,
) {
    let collapsed = app.explorer_search.collapsed_files.contains(path);
    let active = app
        .active_tab()
        .and_then(|tab| tab.editor.document().path())
        == Some(path);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 43.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, palette.hover_bg);
    }
    let chevron_rect =
        eframe::egui::Rect::from_min_size(rect.min + Vec2::new(3.0, 7.0), Vec2::splat(14.0));
    paint_icon(
        ui.painter(),
        chevron_rect,
        if collapsed {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        },
        palette.tab_inactive_fg,
    );
    draw_file_badge(ui, palette, path, rect.min + Vec2::new(21.0, 6.0));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name_color = if active { palette.accent } else { palette.fg };
    draw_clipped_text(
        ui,
        rect.min + Vec2::new(49.0, 14.0),
        rect.right() - 92.0,
        &name,
        FontId::proportional(12.0),
        name_color,
    );
    let parent = path
        .parent()
        .and_then(|dir| dir.strip_prefix(root).ok())
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    let parent_label = if parent.is_empty() {
        "当前文件夹".to_owned()
    } else {
        parent.replace('\\', " / ")
    };
    draw_clipped_text(
        ui,
        rect.min + Vec2::new(49.0, 30.0),
        rect.right() - 92.0,
        &parent_label,
        FontId::proportional(10.0),
        palette.tab_inactive_fg,
    );
    let count = format!("{} 处", results.len());
    ui.painter().text(
        egui::pos2(rect.right() - 8.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        count,
        FontId::proportional(10.0),
        palette.tab_inactive_fg,
    );
    if response.clicked() {
        ui.ctx().memory_mut(|memory| memory.stop_text_input());
        if collapsed {
            app.explorer_search.collapsed_files.remove(path);
        } else {
            app.explorer_search
                .collapsed_files
                .insert(path.to_path_buf());
        }
    }
    if response.double_clicked() {
        *action = Some(ExplorerAction::Open(path.to_path_buf(), None));
    }
    response
        .on_hover_text(path.display().to_string())
        .context_menu(|ui| {
            if ui.button("打开文件").clicked() {
                *action = Some(ExplorerAction::Open(path.to_path_buf(), None));
                ui.close_menu();
            }
            ui.separator();
            add_local_edit_actions(ui, action, path);
            ui.separator();
            if ui.button("在文件管理器中显示").clicked() {
                *action = Some(ExplorerAction::Reveal(path.to_path_buf()));
                ui.close_menu();
            }
            if ui.button("复制完整路径").clicked() {
                *action = Some(ExplorerAction::CopyPath(path.to_path_buf()));
                ui.close_menu();
            }
        });

    if collapsed {
        return;
    }
    let group_top = rect.bottom();
    let guide_x = rect.min.x + 20.0;
    for result in results {
        let selected = app.explorer_selected_match.as_ref()
            == Some(&(
                result.path.clone(),
                result.range.as_ref().map_or(0, |range| range.start),
            ));
        let (row, response) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 25.0), Sense::click());
        if selected {
            ui.painter().rect_filled(row, 0.0, palette.accent_alpha(30));
            ui.painter().rect_filled(
                eframe::egui::Rect::from_min_size(row.min, Vec2::new(2.0, row.height())),
                0.0,
                palette.accent,
            );
        } else if response.hovered() {
            ui.painter().rect_filled(row, 0.0, palette.hover_bg);
        }
        ui.painter().line_segment(
            [
                egui::pos2(guide_x, group_top),
                egui::pos2(guide_x, row.bottom()),
            ],
            egui::Stroke::new(1.0_f32, palette.indent_guide),
        );
        ui.painter().line_segment(
            [
                egui::pos2(guide_x, row.center().y),
                egui::pos2(guide_x + 7.0, row.center().y),
            ],
            egui::Stroke::new(1.0_f32, palette.indent_guide),
        );
        if let Some(line) = result.line {
            ui.painter().text(
                egui::pos2(row.min.x + 44.0, row.center().y),
                egui::Align2::RIGHT_CENTER,
                (line + 1).to_string(),
                FontId::proportional(10.5),
                if selected {
                    palette.accent
                } else {
                    palette.gutter_fg
                },
            );
            draw_highlighted_line(
                ui,
                palette,
                row,
                row.min.x + 52.0,
                &result.preview,
                query,
                app.explorer_search.case_sensitive,
            );
        }
        if response.clicked() {
            app.explorer_selected = Some(result.path.clone());
            app.explorer_selected_match = Some((
                result.path.clone(),
                result.range.as_ref().map_or(0, |range| range.start),
            ));
            *action = Some(ExplorerAction::Open(
                result.path.clone(),
                result.range.clone(),
            ));
        }
        response
            .on_hover_text(format!(
                "{}:{}",
                path.display(),
                result.line.unwrap_or(0) + 1
            ))
            .context_menu(|ui| {
                if ui.button("打开并定位").clicked() {
                    *action = Some(ExplorerAction::Open(
                        result.path.clone(),
                        result.range.clone(),
                    ));
                    ui.close_menu();
                }
                if ui.button("复制此行").clicked() {
                    ui.ctx().copy_text(result.preview.clone());
                    ui.close_menu();
                }
                if ui.button("复制完整路径").clicked() {
                    *action = Some(ExplorerAction::CopyPath(result.path.clone()));
                    ui.close_menu();
                }
            });
    }
    ui.add_space(5.0);
}

fn show_name_result(
    ui: &mut egui::Ui,
    app: &mut FerriteApp,
    palette: &Palette,
    root: &Path,
    path: &Path,
    action: &mut Option<ExplorerAction>,
) {
    let selected = app.explorer_selected.as_deref() == Some(path);
    let active = app
        .active_tab()
        .and_then(|tab| tab.editor.document().path())
        == Some(path);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, 0.0, palette.accent_alpha(30));
        ui.painter().rect_filled(
            eframe::egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            0.0,
            palette.accent,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, palette.hover_bg);
    }
    if path.is_dir() {
        paint_icon(
            ui.painter(),
            eframe::egui::Rect::from_min_size(rect.min + Vec2::new(7.0, 12.0), Vec2::splat(15.0)),
            Icon::Folder,
            palette.folder,
        );
    } else {
        draw_file_badge(ui, palette, path, rect.min + Vec2::new(5.0, 11.0));
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    draw_clipped_text(
        ui,
        rect.min + Vec2::new(34.0, 13.0),
        rect.right() - 8.0,
        &name,
        FontId::proportional(13.0),
        if active { palette.accent } else { palette.fg },
    );
    let parent = path
        .parent()
        .and_then(|dir| dir.strip_prefix(root).ok())
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    draw_clipped_text(
        ui,
        rect.min + Vec2::new(34.0, 28.0),
        rect.right() - 8.0,
        if parent.is_empty() {
            "当前文件夹"
        } else {
            &parent
        },
        FontId::proportional(10.0),
        palette.tab_inactive_fg,
    );
    if response.clicked() {
        ui.ctx().memory_mut(|memory| memory.stop_text_input());
        app.explorer_selected = Some(path.to_path_buf());
        *action = Some(if path.is_dir() {
            ExplorerAction::Reveal(path.to_path_buf())
        } else {
            ExplorerAction::Open(path.to_path_buf(), None)
        });
    }
    let can_paste = matches!(&app.explorer_clipboard, Some(clip) if matches!(clip.source, ClipboardSource::Local(_)));
    response
        .on_hover_text(path.display().to_string())
        .context_menu(|ui| {
            if path.is_dir() {
                if ui.button("新建文件…").clicked() {
                    *action = Some(ExplorerAction::NewFile(path.to_path_buf()));
                    ui.close_menu();
                }
                if ui.button("新建文件夹…").clicked() {
                    *action = Some(ExplorerAction::NewFolder(path.to_path_buf()));
                    ui.close_menu();
                }
                if can_paste && ui.button("粘贴").clicked() {
                    *action = Some(ExplorerAction::Paste(path.to_path_buf()));
                    ui.close_menu();
                }
                ui.separator();
                add_local_edit_actions(ui, action, path);
                ui.separator();
                if ui.button("在文件管理器中打开").clicked() {
                    *action = Some(ExplorerAction::Reveal(path.to_path_buf()));
                    ui.close_menu();
                }
            } else {
                if ui.button("打开文件").clicked() {
                    *action = Some(ExplorerAction::Open(path.to_path_buf(), None));
                    ui.close_menu();
                }
                ui.separator();
                add_local_edit_actions(ui, action, path);
                ui.separator();
            }
            add_copy_path_actions(ui, action, path, path.is_dir());
        });
    ui.add_space(2.0);
}

fn handle_entry_response(
    ui: &mut egui::Ui,
    response: egui::Response,
    entry: &WorkspaceEntry,
    selected: &mut Option<PathBuf>,
    can_paste: bool,
    action: &mut Option<ExplorerAction>,
) {
    if response.clicked() {
        ui.ctx().memory_mut(|memory| memory.stop_text_input());
        *selected = Some(entry.path.clone());
        *action = Some(if entry.is_dir {
            ExplorerAction::Toggle(entry.path.clone())
        } else {
            ExplorerAction::Open(entry.path.clone(), None)
        });
    }
    response
        .on_hover_text(entry.path.display().to_string())
        .context_menu(|ui| {
            if entry.is_dir {
                if ui.button("新建文件…").clicked() {
                    *action = Some(ExplorerAction::NewFile(entry.path.clone()));
                    ui.close_menu();
                }
                if ui.button("新建文件夹…").clicked() {
                    *action = Some(ExplorerAction::NewFolder(entry.path.clone()));
                    ui.close_menu();
                }
                if can_paste && ui.button("粘贴").clicked() {
                    *action = Some(ExplorerAction::Paste(entry.path.clone()));
                    ui.close_menu();
                }
                ui.separator();
                add_local_edit_actions(ui, action, &entry.path);
                ui.separator();
                if ui.button("在文件管理器中打开").clicked() {
                    *action = Some(ExplorerAction::Reveal(entry.path.clone()));
                    ui.close_menu();
                }
                if ui.button("刷新此目录").clicked() {
                    *action = Some(ExplorerAction::RefreshDir(entry.path.clone()));
                    ui.close_menu();
                }
            } else {
                if ui.button("打开文件").clicked() {
                    *action = Some(ExplorerAction::Open(entry.path.clone(), None));
                    ui.close_menu();
                }
                ui.separator();
                add_local_edit_actions(ui, action, &entry.path);
                ui.separator();
                if ui.button("在文件管理器中显示").clicked() {
                    *action = Some(ExplorerAction::Reveal(entry.path.clone()));
                    ui.close_menu();
                }
            }
            ui.separator();
            add_copy_path_actions(ui, action, &entry.path, entry.is_dir);
        });
}

fn add_local_edit_actions(ui: &mut egui::Ui, action: &mut Option<ExplorerAction>, path: &Path) {
    if ui.button("重命名…").clicked() {
        *action = Some(ExplorerAction::Rename(path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("剪切").clicked() {
        *action = Some(ExplorerAction::Cut(path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("复制").clicked() {
        *action = Some(ExplorerAction::CopyEntry(path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("移动到…").clicked() {
        *action = Some(ExplorerAction::MoveTo(path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("复制到…").clicked() {
        *action = Some(ExplorerAction::CopyTo(path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("删除").clicked() {
        *action = Some(ExplorerAction::Delete(path.to_path_buf()));
        ui.close_menu();
    }
}

fn add_copy_path_actions(
    ui: &mut egui::Ui,
    action: &mut Option<ExplorerAction>,
    path: &Path,
    is_dir: bool,
) {
    if ui.button("复制完整路径").clicked() {
        *action = Some(ExplorerAction::CopyPath(path.to_path_buf()));
        ui.close_menu();
    }
    if ui
        .button(if is_dir {
            "复制文件夹名"
        } else {
            "复制文件名"
        })
        .clicked()
    {
        *action = Some(ExplorerAction::CopyName(path.to_path_buf()));
        ui.close_menu();
    }
    if ui.button("复制所在目录路径").clicked() {
        *action = Some(ExplorerAction::CopyDirectory(path.to_path_buf()));
        ui.close_menu();
    }
}

fn explorer_tree_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    entry: &WorkspaceEntry,
    depth: usize,
    expanded: bool,
    selected: bool,
    active: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), TREE_ROW_HEIGHT),
        Sense::click(),
    );
    if selected {
        ui.painter()
            .rect_filled(rect, 0.0, palette.accent_alpha(30));
        ui.painter().rect_filled(
            eframe::egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            0.0,
            palette.accent,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, palette.hover_bg);
    }
    draw_tree_guides(ui, palette, rect, depth);
    let x = rect.min.x + 4.0 + depth.min(24) as f32 * TREE_INDENT;
    if entry.is_dir {
        paint_icon(
            ui.painter(),
            eframe::egui::Rect::from_min_size(
                egui::pos2(x, rect.center().y - 6.0),
                Vec2::splat(12.0),
            ),
            if expanded {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            },
            palette.tab_inactive_fg,
        );
        paint_icon(
            ui.painter(),
            eframe::egui::Rect::from_min_size(
                egui::pos2(x + 14.0, rect.center().y - 7.5),
                Vec2::splat(15.0),
            ),
            Icon::Folder,
            palette.folder,
        );
    } else {
        draw_tree_file_icon(
            ui,
            palette,
            egui::pos2(x + 2.0, rect.center().y - 7.0),
            active,
        );
    }
    let text_x = x + if entry.is_dir { 32.0 } else { 20.0 };
    draw_clipped_text(
        ui,
        egui::pos2(text_x, rect.center().y),
        rect.right() - 4.0,
        &entry.name,
        FontId::proportional(TREE_FONT_SIZE),
        if active {
            palette.accent
        } else if selected {
            palette.fg
        } else {
            palette.tab_fg
        },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Draws the dotted hierarchy guides used by both explorer trees.
pub(crate) fn draw_tree_guides(ui: &egui::Ui, palette: &Palette, rect: egui::Rect, depth: usize) {
    if depth == 0 {
        return;
    }
    let color = match palette.mode {
        ThemeMode::Dark => Color32::from_rgb(92, 92, 98),
        ThemeMode::Light => Color32::from_rgb(170, 170, 170),
    };
    let stroke = egui::Stroke::new(1.0_f32, color);
    for level in 0..depth {
        let x = rect.min.x + 10.0 + level as f32 * TREE_INDENT;
        dotted_line(
            ui.painter(),
            egui::pos2(x, rect.top()),
            egui::pos2(x, rect.bottom()),
            stroke,
        );
    }
    let x = rect.min.x + 10.0 + (depth - 1) as f32 * TREE_INDENT;
    let end = rect.min.x + 4.0 + depth as f32 * TREE_INDENT - 1.0;
    if end > x {
        dotted_line(
            ui.painter(),
            egui::pos2(x, rect.center().y),
            egui::pos2(end, rect.center().y),
            stroke,
        );
    }
}

fn dotted_line(painter: &egui::Painter, start: egui::Pos2, end: egui::Pos2, stroke: egui::Stroke) {
    let delta = end - start;
    let length = delta.length();
    if length <= 0.0 {
        return;
    }
    let direction = delta / length;
    let mut offset = 0.0_f32;
    while offset < length {
        let next = (offset + 2.0).min(length);
        painter.line_segment(
            [start + direction * offset, start + direction * next],
            stroke,
        );
        offset += 4.0;
    }
}

/// Draws a compact neutral document glyph for a file tree row.
pub(crate) fn draw_tree_file_icon(
    ui: &egui::Ui,
    palette: &Palette,
    top_left: egui::Pos2,
    active: bool,
) {
    paint_icon(
        ui.painter(),
        eframe::egui::Rect::from_min_size(top_left, Vec2::splat(14.0)),
        Icon::File,
        if active {
            palette.accent
        } else {
            palette.tab_inactive_fg
        },
    );
}

pub(crate) fn draw_file_badge(ui: &mut egui::Ui, palette: &Palette, path: &Path, pos: egui::Pos2) {
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_uppercase())
        .unwrap_or_default();
    let label = match extension.as_str() {
        "JSON" | "JSONC" => "{}",
        "RS" => "RS",
        "SQL" => "DB",
        "MD" => "MD",
        "TXT" => "TXT",
        "XML" | "HTML" => "<>",
        _ => "",
    };
    let rect = eframe::egui::Rect::from_min_size(pos, Vec2::new(22.0, 16.0));
    let color = match extension.as_str() {
        "JSON" | "JSONC" => palette.accent,
        "SQL" => palette.bookmark,
        "MD" => palette.dirty,
        _ => palette.tab_inactive_fg,
    };
    if label.is_empty() {
        paint_icon(
            ui.painter(),
            eframe::egui::Rect::from_min_size(pos + Vec2::new(3.0, 1.0), Vec2::splat(14.0)),
            Icon::File,
            color,
        );
    } else {
        ui.painter().rect_filled(
            rect,
            3.0,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28),
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(9.0),
            color,
        );
    }
}

fn draw_highlighted_line(
    ui: &mut egui::Ui,
    palette: &Palette,
    row: eframe::egui::Rect,
    x: f32,
    text: &str,
    query: &str,
    case_sensitive: bool,
) {
    let font = FontId::proportional(11.0);
    let y = row.center().y;
    let clip = eframe::egui::Rect::from_min_max(
        egui::pos2(x, row.top()),
        egui::pos2(row.right() - 5.0, row.bottom()),
    );
    let painter = ui.painter().with_clip_rect(clip);
    let matches = query_match_ranges(text, query, case_sensitive);
    let mut cursor = 0usize;
    let mut pen_x = x;
    for (start, end) in matches {
        if start > cursor {
            let galley = painter.layout_no_wrap(
                text[cursor..start].to_owned(),
                font.clone(),
                palette.tab_fg,
            );
            painter.galley(
                egui::pos2(pen_x, y - galley.size().y * 0.5),
                galley.clone(),
                palette.tab_fg,
            );
            pen_x += galley.size().x;
        }
        let galley = painter.layout_no_wrap(text[start..end].to_owned(), font.clone(), palette.fg);
        painter.rect_filled(
            eframe::egui::Rect::from_min_size(
                egui::pos2(pen_x, y - galley.size().y * 0.5),
                galley.size(),
            ),
            2.0,
            palette.match_bg,
        );
        painter.galley(
            egui::pos2(pen_x, y - galley.size().y * 0.5),
            galley.clone(),
            palette.fg,
        );
        pen_x += galley.size().x;
        cursor = end;
    }
    if cursor < text.len() {
        let galley = painter.layout_no_wrap(text[cursor..].to_owned(), font, palette.tab_fg);
        painter.galley(
            egui::pos2(pen_x, y - galley.size().y * 0.5),
            galley,
            palette.tab_fg,
        );
    }
}

fn query_match_ranges(text: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = if case_sensitive {
        query.chars().collect()
    } else {
        query.chars().flat_map(char::to_lowercase).collect()
    };
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut matches = Vec::new();
    let mut index = 0usize;
    while index + needle.len() <= chars.len() {
        let found = (0..needle.len()).all(|offset| {
            let ch = chars[index + offset].1;
            if case_sensitive {
                ch == needle[offset]
            } else {
                ch.to_lowercase().eq(needle[offset].to_lowercase())
            }
        });
        if found {
            let start = chars[index].0;
            let last = chars[index + needle.len() - 1];
            matches.push((start, last.0 + last.1.len_utf8()));
            index += needle.len();
        } else {
            index += 1;
        }
    }
    matches
}

pub(crate) fn draw_clipped_text(
    ui: &egui::Ui,
    pos: egui::Pos2,
    right: f32,
    text: &str,
    font: FontId,
    color: Color32,
) {
    let rect = eframe::egui::Rect::from_min_max(
        egui::pos2(pos.x, pos.y - 14.0),
        egui::pos2(right.max(pos.x), pos.y + 14.0),
    );
    ui.painter()
        .with_clip_rect(rect)
        .text(pos, egui::Align2::LEFT_CENTER, text, font, color);
}

fn show_recent_folders(
    ui: &mut egui::Ui,
    app: &mut FerriteApp,
    palette: &Palette,
    action: &mut Option<ExplorerAction>,
) {
    ui.label(RichText::new("最近打开的文件夹").strong().size(11.0));
    let recents = app.config.recent_folders.clone();
    if recents.is_empty() {
        ui.label(RichText::new("暂无记录").weak().small());
    }
    for folder in recents {
        let selected = app.workspace.folder() == Some(folder.as_path());
        let response = explorer_path_row(ui, palette, &folder, selected);
        if response.clicked() {
            *action = Some(ExplorerAction::OpenFolder(folder.clone()));
        }
        response.context_menu(|ui| {
            if ui.button("打开文件夹").clicked() {
                *action = Some(ExplorerAction::OpenFolder(folder.clone()));
                ui.close_menu();
            }
            if ui.button("从最近列表移除").clicked() {
                app.config.forget_recent_folder(&folder);
                app.save_config();
                ui.close_menu();
            }
        });
    }
}

fn show_empty_workspace(
    ui: &mut egui::Ui,
    app: &mut FerriteApp,
    palette: &Palette,
    pick_folder: &mut bool,
    action: &mut Option<ExplorerAction>,
) {
    show_empty_state(
        ui,
        palette,
        Icon::Folder,
        "尚未打开文件夹",
        "打开文件夹后即可浏览和搜索文件",
    );
    if ui.button("打开文件夹…").clicked() {
        *pick_folder = true;
    }
    ui.add_space(10.0);
    ui.label(RichText::new("最近打开").strong().size(11.0));
    let recents = app.config.recent_folders.clone();
    if recents.is_empty() {
        ui.label(RichText::new("暂无记录").weak().small());
    }
    for folder in recents {
        if explorer_path_row(ui, palette, &folder, false).clicked() {
            *action = Some(ExplorerAction::OpenFolder(folder));
        }
    }
}

pub(crate) fn show_empty_state(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    title: &str,
    hint: &str,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 132.0), Sense::hover());
    let center = rect.center();
    paint_icon(
        ui.painter(),
        eframe::egui::Rect::from_center_size(center - Vec2::new(0.0, 30.0), Vec2::splat(30.0)),
        icon,
        palette.tab_inactive_fg,
    );
    ui.painter().text(
        center - Vec2::new(0.0, 3.0),
        egui::Align2::CENTER_CENTER,
        title,
        FontId::proportional(12.0),
        palette.fg,
    );
    ui.painter().text(
        center + Vec2::new(0.0, 18.0),
        egui::Align2::CENTER_CENTER,
        hint,
        FontId::proportional(10.0),
        palette.tab_inactive_fg,
    );
}

fn show_loading_results(ui: &mut egui::Ui, palette: &Palette) {
    for index in 0..5 {
        let y = ui.cursor().min.y;
        let width = ui.available_width() * if index % 2 == 0 { 0.82 } else { 0.58 };
        ui.painter().rect_filled(
            eframe::egui::Rect::from_min_size(
                egui::pos2(ui.cursor().min.x + 30.0, y),
                Vec2::new(width, 9.0),
            ),
            3.0,
            palette.hover_bg,
        );
        ui.add_space(27.0);
    }
}

fn explorer_path_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    path: &Path,
    selected: bool,
) -> egui::Response {
    let label = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 27.0), Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, 3.0, palette.accent_alpha(30));
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, palette.hover_bg);
    }
    paint_icon(
        ui.painter(),
        eframe::egui::Rect::from_min_size(rect.min + Vec2::new(5.0, 6.0), Vec2::splat(14.0)),
        Icon::Folder,
        palette.accent,
    );
    draw_clipped_text(
        ui,
        rect.min + Vec2::new(26.0, 13.5),
        rect.right() - 5.0,
        &label,
        FontId::proportional(11.5),
        palette.fg,
    );
    response.on_hover_text(path.display().to_string())
}

pub(crate) fn explorer_icon(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    tooltip: &str,
    enabled: bool,
) -> egui::Response {
    paint_explorer_button(ui, palette, icon, tooltip, enabled, false)
}

fn explorer_icon_state(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    tooltip: &str,
    active: bool,
) -> egui::Response {
    paint_explorer_button(ui, palette, icon, tooltip, true, active)
}

/// Shared size for explorer title-bar and tree-row icon buttons.
const fn explorer_button_size() -> f32 {
    22.0
}

/// Painted glyph size inside explorer icon buttons.
const fn explorer_icon_size() -> f32 {
    14.0
}

/// Draws a 1px vertical separator taking an exact fixed slot in a right-to-left
/// icon row, so adjacent buttons stay evenly spaced.
fn explorer_group_divider(ui: &mut egui::Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(9.0, explorer_button_size()), Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.center().x, rect.center().y - 7.0),
            egui::pos2(rect.center().x, rect.center().y + 7.0),
        ],
        egui::Stroke::new(1.0_f32, palette.indent_guide),
    );
}

fn paint_explorer_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    tooltip: &str,
    enabled: bool,
    active: bool,
) -> egui::Response {
    // Fixed dimensions keep adjacent controls from shifting between frames.
    let (rect, response) = ui.allocate_exact_size(
        Vec2::splat(explorer_button_size()),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hovered = response.hovered() && enabled;
    let pressed = response.is_pointer_button_down_on() && enabled;
    if pressed {
        ui.painter().rect_filled(rect, 5.0, palette.pressed_bg);
    } else if active {
        ui.painter()
            .rect_filled(rect, 5.0, palette.accent_alpha(42));
    } else if hovered {
        ui.painter().rect_filled(rect, 5.0, palette.hover_bg);
    }
    let color = if !enabled {
        palette.gutter_fg
    } else if active {
        palette.accent
    } else if hovered {
        palette.fg
    } else {
        palette.tab_inactive_fg
    };
    paint_icon(
        ui.painter(),
        eframe::egui::Rect::from_center_size(rect.center(), Vec2::splat(explorer_icon_size())),
        icon,
        color,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn segmented_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(48.0, 25.0), Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, 5.0, palette.accent_alpha(40));
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 5.0, palette.hover_bg);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.0),
        if active {
            palette.accent
        } else {
            palette.tab_inactive_fg
        },
    );
    response.on_hover_text(tooltip)
}

fn compact_toggle(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(25.0), Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, 5.0, palette.accent_alpha(40));
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 5.0, palette.hover_bg);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.5),
        if active {
            palette.accent
        } else {
            palette.tab_inactive_fg
        },
    );
    response.on_hover_text(tooltip)
}

#[cfg(test)]
mod tests {
    use super::query_match_ranges;

    #[test]
    fn result_highlights_are_case_aware_and_unicode_safe() {
        assert_eq!(
            query_match_ranges("\"pmdsd\": \"value\"", "PMDSD", false),
            vec![(1, 6)]
        );
        assert!(query_match_ranges("abc", "B", true).is_empty());
        assert_eq!(query_match_ranges("匹配中文匹配", "匹配", false).len(), 2);
    }

    #[test]
    fn empty_query_does_not_produce_highlight_ranges() {
        assert!(query_match_ranges("anything", "", false).is_empty());
    }
}
