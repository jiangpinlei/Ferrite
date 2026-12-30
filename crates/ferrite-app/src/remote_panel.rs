//! Persistent SSH remote explorer shown in the left sidebar.
//!
//! Saved connections are roots of lazy-loaded directory trees. Clicking a
//! directory expands or collapses it in place and lists it on demand;
//! clicking a file downloads it into the editor without closing or replacing
//! the tree, so remote files can be opened, edited and saved at any time.

use eframe::egui::{self, Align, Align2, FontId, Layout, RichText, Sense, Vec2};
use ferrite_config::{RemoteLocation, SshConnection};

use crate::app::{ClipboardSource, ExplorerClipboard, FerriteApp, RemoteSelection};
use crate::explorer_panel::{
    draw_clipped_text, draw_tree_file_icon, draw_tree_guides, explorer_icon, show_empty_state,
    TREE_FONT_SIZE, TREE_INDENT, TREE_ROW_HEIGHT, TREE_SUBTEXT_SIZE,
};
use crate::icons::{paint_icon, Icon};
use crate::remote::{self, RemoteDirState, RemoteEntry, RemoteTree};
use crate::theme::Palette;

/// Action deferred until after the sidebar has been drawn.
enum RemoteExplorerAction {
    NewConnection,
    EditConnection(u64),
    DeleteConnection(u64),
    ToggleConnection(u64),
    ToggleDir(u64, String),
    RetryDir(u64, String),
    NewFile {
        connection_id: u64,
        dir: String,
    },
    NewFolder {
        connection_id: u64,
        dir: String,
    },
    Rename {
        connection_id: u64,
        path: String,
    },
    Delete {
        connection_id: u64,
        path: String,
        is_dir: bool,
    },
    MoveTo {
        connection_id: u64,
        path: String,
    },
    CopyTo {
        connection_id: u64,
        path: String,
    },
    Cut {
        connection_id: u64,
        path: String,
        is_dir: bool,
    },
    CopyEntry {
        connection_id: u64,
        path: String,
        is_dir: bool,
    },
    Paste {
        connection_id: u64,
        dir: String,
    },
    Upload {
        connection_id: u64,
        dir: String,
    },
    UploadFolder {
        connection_id: u64,
        dir: String,
    },
    Download {
        connection_id: u64,
        path: String,
        is_dir: bool,
    },
    RefreshConnection(u64),
    RefreshDir {
        connection_id: u64,
        dir: String,
    },
    RefreshAll,
    OpenFile(RemoteLocation),
    CopyPath(String),
    CopyName(String),
    CopyDirectory(String),
    SwitchLocal,
    CollapseSidebar,
}

impl FerriteApp {
    /// Draws the persistent SSH remote explorer and applies deferred actions.
    pub(crate) fn show_remote_explorer_panel(&mut self, ctx: &egui::Context) {
        let palette = self.palette;
        let connections = self.config.ssh_connections.clone();
        let active_remote = self.active_tab().and_then(|tab| tab.remote.clone());
        let selected = self.remote_selected.clone();
        let clipboard = self.explorer_clipboard.clone();
        let has_expanded = connections.iter().any(|connection| {
            self.remote
                .trees
                .get(&connection.id)
                .is_some_and(|tree| tree.expanded)
        });
        let busy_label = self.remote.busy.clone();
        let queued = self.remote.queued_jobs();
        let explorer_error = self.remote.explorer_error.clone();
        let mut action: Option<RemoteExplorerAction> = None;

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
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if explorer_icon(ui, &palette, Icon::CollapseSidebar, "收起侧栏", true)
                            .clicked()
                        {
                            action = Some(RemoteExplorerAction::CollapseSidebar);
                        }
                        if explorer_icon(
                            ui,
                            &palette,
                            Icon::Refresh,
                            "刷新已展开的远程目录",
                            has_expanded,
                        )
                        .clicked()
                        {
                            action = Some(RemoteExplorerAction::RefreshAll);
                        }
                        if explorer_icon(ui, &palette, Icon::Plus, "新建 SSH 连接", true).clicked()
                        {
                            action = Some(RemoteExplorerAction::NewConnection);
                        }
                        if explorer_icon(ui, &palette, Icon::Folder, "切换到本地资源管理器", true)
                            .clicked()
                        {
                            action = Some(RemoteExplorerAction::SwitchLocal);
                        }
                        let (title_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width().max(60.0), 22.0),
                            Sense::hover(),
                        );
                        draw_clipped_text(
                            ui,
                            title_rect.min + Vec2::new(0.0, 11.0),
                            title_rect.right(),
                            "SSH 远程",
                            FontId::proportional(13.0),
                            palette.fg,
                        );
                    });
                });
                ui.add_space(1.0);

                if let Some(error) = &explorer_error {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(error).small().color(palette.error));
                    });
                    ui.add_space(2.0);
                }
                if self.remote.is_busy() || queued > 0 {
                    ui.horizontal(|ui| {
                        if self.remote.is_busy() {
                            ui.spinner();
                        }
                        if let Some(label) = &busy_label {
                            ui.label(RichText::new(label).small().color(palette.tab_inactive_fg));
                        }
                        if queued > 0 {
                            ui.label(
                                RichText::new(format!("队列 {queued}"))
                                    .small()
                                    .color(palette.tab_inactive_fg),
                            );
                        }
                    });
                    ui.add_space(2.0);
                }

                if connections.is_empty() {
                    show_empty_state(
                        ui,
                        &palette,
                        Icon::Remote,
                        "尚未保存 SSH 连接",
                        "点击右上角 + 新建连接，展开后即可像资源管理器一样浏览远端文件",
                    );
                    if ui.button("新建 SSH 连接…").clicked() {
                        action = Some(RemoteExplorerAction::NewConnection);
                    }
                    return;
                }

                egui::ScrollArea::vertical()
                    .id_salt("ferrite_ssh_tree")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for connection in &connections {
                            let tree = self.remote.trees.get(&connection.id);
                            let expanded = tree.is_some_and(|tree| tree.expanded);
                            let root_selected = selected.as_ref().is_some_and(|selected| {
                                selected.connection_id == connection.id
                                    && selected.path == connection.start_path()
                            });
                            let can_paste = clipboard_can_paste_into(&clipboard, connection.id);
                            show_connection_row(
                                ui,
                                &palette,
                                connection,
                                expanded,
                                root_selected,
                                active_remote.as_ref(),
                                can_paste,
                                &mut action,
                            );
                            if expanded {
                                let root = connection.start_path();
                                let root_state = tree.and_then(|tree| {
                                    let tree: &RemoteTree = tree;
                                    tree.listings.get(&root)
                                });
                                if let Some(tree) = tree {
                                    show_dir_contents(
                                        ui,
                                        &palette,
                                        tree,
                                        connection,
                                        &root,
                                        root_state,
                                        1,
                                        active_remote.as_ref(),
                                        selected.as_ref(),
                                        &clipboard,
                                        &mut action,
                                    );
                                }
                            }
                            ui.add_space(2.0);
                        }
                    });
            });
        self.explorer_panel_rect = Some(panel_response.response.rect);

        match action {
            Some(RemoteExplorerAction::NewConnection) => self.open_new_ssh_connection(),
            Some(RemoteExplorerAction::EditConnection(id)) => self.edit_ssh_connection(id),
            Some(RemoteExplorerAction::DeleteConnection(id)) => {
                self.request_delete_connection(id);
            }
            Some(RemoteExplorerAction::ToggleConnection(id)) => {
                self.ssh_toggle_connection(id);
                if let Some(connection) = self
                    .config
                    .ssh_connections
                    .iter()
                    .find(|connection| connection.id == id)
                {
                    self.remote_selected = Some(RemoteSelection {
                        connection_id: id,
                        path: connection.start_path(),
                        is_dir: true,
                    });
                }
            }
            Some(RemoteExplorerAction::ToggleDir(id, path)) => {
                self.remote_selected = Some(RemoteSelection {
                    connection_id: id,
                    path: path.clone(),
                    is_dir: true,
                });
                self.ssh_toggle_dir(id, path);
            }
            Some(RemoteExplorerAction::RetryDir(id, path)) => self.ssh_retry_dir(id, path),
            Some(RemoteExplorerAction::NewFile { connection_id, dir }) => {
                self.open_new_file_remote(connection_id, dir);
            }
            Some(RemoteExplorerAction::NewFolder { connection_id, dir }) => {
                self.open_new_folder_remote(connection_id, dir);
            }
            Some(RemoteExplorerAction::Rename {
                connection_id,
                path,
            }) => {
                self.open_remote_rename(connection_id, path, true);
            }
            Some(RemoteExplorerAction::Delete {
                connection_id,
                path,
                is_dir,
            }) => {
                self.request_delete_remote(connection_id, path, is_dir);
            }
            Some(RemoteExplorerAction::MoveTo {
                connection_id,
                path,
            }) => {
                self.open_remote_move_to(connection_id, path);
            }
            Some(RemoteExplorerAction::CopyTo {
                connection_id,
                path,
            }) => {
                self.open_remote_copy_to(connection_id, path);
            }
            Some(RemoteExplorerAction::Cut {
                connection_id,
                path,
                is_dir,
            }) => {
                self.set_remote_clipboard(connection_id, path, is_dir, true);
            }
            Some(RemoteExplorerAction::CopyEntry {
                connection_id,
                path,
                is_dir,
            }) => {
                self.set_remote_clipboard(connection_id, path, is_dir, false);
            }
            Some(RemoteExplorerAction::Paste { connection_id, dir }) => {
                self.paste_remote_into(connection_id, dir);
            }
            Some(RemoteExplorerAction::Upload { connection_id, dir }) => {
                self.upload_local_files_to_remote(connection_id, dir);
            }
            Some(RemoteExplorerAction::UploadFolder { connection_id, dir }) => {
                self.upload_local_folder_to_remote(connection_id, dir);
            }
            Some(RemoteExplorerAction::Download {
                connection_id,
                path,
                is_dir,
            }) => {
                self.download_remote_to_local(connection_id, path, is_dir);
            }
            Some(RemoteExplorerAction::RefreshConnection(id)) => {
                self.refresh_ssh_connection(id);
            }
            Some(RemoteExplorerAction::RefreshDir { connection_id, dir }) => {
                self.refresh_remote_dir(connection_id, dir);
            }
            Some(RemoteExplorerAction::RefreshAll) => self.refresh_ssh_explorer(),
            Some(RemoteExplorerAction::OpenFile(target)) => {
                if let Some(connection) = self.config.ssh_connections.iter().find(|connection| {
                    target.host == connection.host
                        && target.effective_port() == connection.effective_port()
                        && target.user == connection.user
                }) {
                    self.remote_selected = Some(RemoteSelection {
                        connection_id: connection.id,
                        path: target.path.clone(),
                        is_dir: false,
                    });
                }
                self.open_ssh_remote_file(target);
            }
            Some(RemoteExplorerAction::CopyPath(path)) => {
                self.ctx.copy_text(path.clone());
                self.status_message = format!("已复制远程路径：{path}");
            }
            Some(RemoteExplorerAction::CopyName(name)) => {
                self.ctx.copy_text(name.clone());
                self.status_message = format!("已复制远程名称：{name}");
            }
            Some(RemoteExplorerAction::CopyDirectory(dir)) => {
                self.ctx.copy_text(dir.clone());
                self.status_message = format!("已复制远程目录：{dir}");
            }
            Some(RemoteExplorerAction::SwitchLocal) => self.switch_explorer_to_local(),
            Some(RemoteExplorerAction::CollapseSidebar) => self.close_explorer_sidebar(),
            None => {}
        }
    }
}

fn clipboard_can_paste_into(clipboard: &Option<ExplorerClipboard>, connection_id: u64) -> bool {
    matches!(
        clipboard,
        Some(clip)
            if matches!(
                &clip.source,
                ClipboardSource::Remote { connection_id: source, .. } if *source == connection_id
            )
    )
}

/// Draws a saved connection root row with expansion chevron and edit button.
#[allow(clippy::too_many_arguments)]
fn show_connection_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    connection: &SshConnection,
    expanded: bool,
    selected: bool,
    active_remote: Option<&RemoteLocation>,
    can_paste: bool,
    action: &mut Option<RemoteExplorerAction>,
) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let has_active = active_remote.is_some_and(|target| {
        target.host == connection.host
            && target.effective_port() == connection.effective_port()
            && target.user == connection.user
    });
    if selected {
        ui.painter()
            .rect_filled(rect, 0.0, palette.accent_alpha(20));
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, palette.hover_bg);
    }
    if has_active || selected {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            0.0,
            palette.accent,
        );
    }
    let edit_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 13.0, rect.center().y),
        Vec2::splat(20.0),
    );
    let edit_response = ui.interact(
        edit_rect,
        ui.id().with(("ferrite_ssh_edit", connection.id)),
        Sense::click(),
    );
    if edit_response.hovered() {
        ui.painter().rect_filled(edit_rect, 4.0, palette.hover_bg);
    }
    paint_icon(
        ui.painter(),
        edit_rect.shrink(4.0),
        Icon::Settings,
        if edit_response.hovered() {
            palette.fg
        } else {
            palette.tab_inactive_fg
        },
    );
    let x = rect.min.x + 4.0;
    paint_icon(
        ui.painter(),
        egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 6.0), Vec2::splat(12.0)),
        if expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        palette.tab_inactive_fg,
    );
    paint_icon(
        ui.painter(),
        egui::Rect::from_min_size(
            egui::pos2(x + 15.0, rect.center().y - 7.5),
            Vec2::splat(15.0),
        ),
        Icon::Remote,
        palette.accent,
    );
    let text_x = x + 36.0;
    draw_clipped_text(
        ui,
        egui::pos2(text_x, rect.center().y - 6.0),
        rect.right() - 28.0,
        &connection.display_name(),
        FontId::proportional(TREE_FONT_SIZE),
        if has_active {
            palette.accent
        } else {
            palette.fg
        },
    );
    let subtitle = format!(
        "{}:{} · {}",
        connection.host_spec(),
        connection.effective_port(),
        connection.start_path()
    );
    draw_clipped_text(
        ui,
        egui::pos2(text_x, rect.center().y + 7.5),
        rect.right() - 28.0,
        &subtitle,
        FontId::proportional(TREE_SUBTEXT_SIZE),
        palette.tab_inactive_fg,
    );
    if edit_response.clicked() {
        *action = Some(RemoteExplorerAction::EditConnection(connection.id));
        return;
    }
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        ui.ctx().memory_mut(|memory| memory.stop_text_input());
        *action = Some(RemoteExplorerAction::ToggleConnection(connection.id));
    }
    response
        .on_hover_text(format!(
            "{} → {}",
            connection.display_name(),
            connection.start_path()
        ))
        .context_menu(|ui| {
            let root = connection.start_path();
            if ui.button("新建文件…").clicked() {
                *action = Some(RemoteExplorerAction::NewFile {
                    connection_id: connection.id,
                    dir: root.clone(),
                });
                ui.close_menu();
            }
            if ui.button("新建文件夹…").clicked() {
                *action = Some(RemoteExplorerAction::NewFolder {
                    connection_id: connection.id,
                    dir: root.clone(),
                });
                ui.close_menu();
            }
            if can_paste && ui.button("粘贴").clicked() {
                *action = Some(RemoteExplorerAction::Paste {
                    connection_id: connection.id,
                    dir: root.clone(),
                });
                ui.close_menu();
            }
            if ui.button("上传本地文件到此目录…").clicked() {
                *action = Some(RemoteExplorerAction::Upload {
                    connection_id: connection.id,
                    dir: root.clone(),
                });
                ui.close_menu();
            }
            if ui.button("上传本地文件夹到此目录…").clicked() {
                *action = Some(RemoteExplorerAction::UploadFolder {
                    connection_id: connection.id,
                    dir: root.clone(),
                });
                ui.close_menu();
            }
            ui.separator();
            if ui
                .button(if expanded {
                    "折叠连接"
                } else {
                    "展开连接"
                })
                .clicked()
            {
                *action = Some(RemoteExplorerAction::ToggleConnection(connection.id));
                ui.close_menu();
            }
            if ui.button("刷新目录").clicked() {
                *action = Some(RemoteExplorerAction::RefreshConnection(connection.id));
                ui.close_menu();
            }
            if ui.button("复制远程根路径").clicked() {
                *action = Some(RemoteExplorerAction::CopyPath(root));
                ui.close_menu();
            }
            ui.separator();
            if ui.button("编辑连接…").clicked() {
                *action = Some(RemoteExplorerAction::EditConnection(connection.id));
                ui.close_menu();
            }
            if ui.button("删除连接…").clicked() {
                *action = Some(RemoteExplorerAction::DeleteConnection(connection.id));
                ui.close_menu();
            }
        });
}

/// Draws loading/error state and entries for a remote directory, recursing
/// into expanded child directories.
#[allow(clippy::too_many_arguments)]
fn show_dir_contents(
    ui: &mut egui::Ui,
    palette: &Palette,
    tree: &RemoteTree,
    connection: &SshConnection,
    dir: &str,
    state: Option<&RemoteDirState>,
    depth: usize,
    active_remote: Option<&RemoteLocation>,
    selected: Option<&RemoteSelection>,
    clipboard: &Option<ExplorerClipboard>,
    action: &mut Option<RemoteExplorerAction>,
) {
    let indent = 4.0 + depth.min(24) as f32 * TREE_INDENT + 20.0;
    let Some(state) = state else {
        show_status_row(ui, palette, indent, "正在读取…");
        return;
    };
    if state.loading && state.entries.is_empty() {
        show_status_row(ui, palette, indent, "正在读取…");
    }
    if let Some(error) = &state.error {
        ui.horizontal_wrapped(|ui| {
            ui.add_space(indent);
            ui.label(
                RichText::new(format!("读取失败：{error}"))
                    .size(11.5)
                    .color(palette.error),
            );
            if ui.small_button("重试").clicked() {
                *action = Some(RemoteExplorerAction::RetryDir(
                    connection.id,
                    dir.to_owned(),
                ));
            }
        });
    }
    let can_paste = clipboard_can_paste_into(clipboard, connection.id);
    for entry in &state.entries {
        let entry_path = remote::join_remote_path(dir, &entry.name);
        let is_selected = selected.is_some_and(|selected| {
            selected.connection_id == connection.id && selected.path == entry_path
        });
        if entry.is_dir {
            let expanded = tree.expanded_dirs.contains(&entry_path);
            let response = remote_dir_row(ui, palette, &entry.name, depth, expanded, is_selected);
            if response.clicked() {
                ui.ctx().memory_mut(|memory| memory.stop_text_input());
                *action = Some(RemoteExplorerAction::ToggleDir(
                    connection.id,
                    entry_path.clone(),
                ));
            }
            let menu_path = entry_path.clone();
            response
                .on_hover_text(entry_path.clone())
                .context_menu(|ui| {
                    remote_dir_menu(ui, action, connection, &menu_path, can_paste);
                });
            if expanded {
                let child_state = tree.listings.get(&entry_path);
                show_dir_contents(
                    ui,
                    palette,
                    tree,
                    connection,
                    &entry_path,
                    child_state,
                    depth + 1,
                    active_remote,
                    selected,
                    clipboard,
                    action,
                );
            }
        } else {
            let target = connection.location(entry_path);
            let active = active_remote == Some(&target);
            let response = remote_file_row(ui, palette, entry, depth, active, is_selected);
            if response.clicked() {
                ui.ctx().memory_mut(|memory| memory.stop_text_input());
                *action = Some(RemoteExplorerAction::OpenFile(target.clone()));
            }
            response.on_hover_text(target.label()).context_menu(|ui| {
                remote_file_menu(ui, action, connection, &target);
            });
        }
    }
}

fn remote_dir_menu(
    ui: &mut egui::Ui,
    action: &mut Option<RemoteExplorerAction>,
    connection: &SshConnection,
    path: &str,
    can_paste: bool,
) {
    if ui.button("新建文件…").clicked() {
        *action = Some(RemoteExplorerAction::NewFile {
            connection_id: connection.id,
            dir: path.to_owned(),
        });
        ui.close_menu();
    }
    if ui.button("新建文件夹…").clicked() {
        *action = Some(RemoteExplorerAction::NewFolder {
            connection_id: connection.id,
            dir: path.to_owned(),
        });
        ui.close_menu();
    }
    if can_paste && ui.button("粘贴").clicked() {
        *action = Some(RemoteExplorerAction::Paste {
            connection_id: connection.id,
            dir: path.to_owned(),
        });
        ui.close_menu();
    }
    ui.separator();
    add_remote_edit_actions(ui, action, connection.id, path, true);
    ui.separator();
    if ui.button("上传本地文件到此文件夹…").clicked() {
        *action = Some(RemoteExplorerAction::Upload {
            connection_id: connection.id,
            dir: path.to_owned(),
        });
        ui.close_menu();
    }
    if ui.button("上传本地文件夹到此文件夹…").clicked() {
        *action = Some(RemoteExplorerAction::UploadFolder {
            connection_id: connection.id,
            dir: path.to_owned(),
        });
        ui.close_menu();
    }
    if ui.button("下载此文件夹到本地…").clicked() {
        *action = Some(RemoteExplorerAction::Download {
            connection_id: connection.id,
            path: path.to_owned(),
            is_dir: true,
        });
        ui.close_menu();
    }
    ui.separator();
    if ui.button("刷新此目录").clicked() {
        *action = Some(RemoteExplorerAction::RefreshDir {
            connection_id: connection.id,
            dir: path.to_owned(),
        });
        ui.close_menu();
    }
    add_remote_copy_actions(ui, action, path);
}

fn remote_file_menu(
    ui: &mut egui::Ui,
    action: &mut Option<RemoteExplorerAction>,
    connection: &SshConnection,
    target: &RemoteLocation,
) {
    if ui.button("打开文件").clicked() {
        *action = Some(RemoteExplorerAction::OpenFile(target.clone()));
        ui.close_menu();
    }
    ui.separator();
    add_remote_edit_actions(ui, action, connection.id, &target.path, false);
    ui.separator();
    if ui.button("下载到本地…").clicked() {
        *action = Some(RemoteExplorerAction::Download {
            connection_id: connection.id,
            path: target.path.clone(),
            is_dir: false,
        });
        ui.close_menu();
    }
    ui.separator();
    add_remote_copy_actions(ui, action, &target.path);
}

fn add_remote_edit_actions(
    ui: &mut egui::Ui,
    action: &mut Option<RemoteExplorerAction>,
    connection_id: u64,
    path: &str,
    is_dir: bool,
) {
    if ui.button("重命名…").clicked() {
        *action = Some(RemoteExplorerAction::Rename {
            connection_id,
            path: path.to_owned(),
        });
        ui.close_menu();
    }
    if ui.button("剪切").clicked() {
        *action = Some(RemoteExplorerAction::Cut {
            connection_id,
            path: path.to_owned(),
            is_dir,
        });
        ui.close_menu();
    }
    if ui.button("复制").clicked() {
        *action = Some(RemoteExplorerAction::CopyEntry {
            connection_id,
            path: path.to_owned(),
            is_dir,
        });
        ui.close_menu();
    }
    if ui.button("移动到…").clicked() {
        *action = Some(RemoteExplorerAction::MoveTo {
            connection_id,
            path: path.to_owned(),
        });
        ui.close_menu();
    }
    if ui.button("复制到…").clicked() {
        *action = Some(RemoteExplorerAction::CopyTo {
            connection_id,
            path: path.to_owned(),
        });
        ui.close_menu();
    }
    if ui.button("删除").clicked() {
        *action = Some(RemoteExplorerAction::Delete {
            connection_id,
            path: path.to_owned(),
            is_dir,
        });
        ui.close_menu();
    }
}

fn add_remote_copy_actions(
    ui: &mut egui::Ui,
    action: &mut Option<RemoteExplorerAction>,
    path: &str,
) {
    if ui.button("复制远程路径").clicked() {
        *action = Some(RemoteExplorerAction::CopyPath(path.to_owned()));
        ui.close_menu();
    }
    if ui.button("复制名称").clicked() {
        *action = Some(RemoteExplorerAction::CopyName(
            remote::remote_name(path).to_owned(),
        ));
        ui.close_menu();
    }
    if ui.button("复制所在目录").clicked() {
        *action = Some(RemoteExplorerAction::CopyDirectory(remote::remote_parent(
            path,
        )));
        ui.close_menu();
    }
}

fn show_status_row(ui: &mut egui::Ui, palette: &Palette, indent: f32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), TREE_ROW_HEIGHT),
        Sense::hover(),
    );
    draw_clipped_text(
        ui,
        egui::pos2(rect.min.x + indent, rect.center().y),
        rect.right() - 4.0,
        text,
        FontId::proportional(11.5),
        palette.tab_inactive_fg,
    );
}

fn remote_dir_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    name: &str,
    depth: usize,
    expanded: bool,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), TREE_ROW_HEIGHT),
        Sense::click(),
    );
    if selected {
        ui.painter()
            .rect_filled(rect, 0.0, palette.accent_alpha(24));
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            0.0,
            palette.accent,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, palette.hover_bg);
    }
    draw_tree_guides(ui, palette, rect, depth);
    let x = rect.min.x + 4.0 + depth.min(24) as f32 * TREE_INDENT;
    paint_icon(
        ui.painter(),
        egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 6.0), Vec2::splat(12.0)),
        if expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
        palette.tab_inactive_fg,
    );
    paint_icon(
        ui.painter(),
        egui::Rect::from_min_size(
            egui::pos2(x + 14.0, rect.center().y - 7.5),
            Vec2::splat(15.0),
        ),
        Icon::Folder,
        palette.folder,
    );
    draw_clipped_text(
        ui,
        egui::pos2(x + 32.0, rect.center().y),
        rect.right() - 4.0,
        name,
        FontId::proportional(TREE_FONT_SIZE),
        if selected { palette.fg } else { palette.tab_fg },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn remote_file_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    entry: &RemoteEntry,
    depth: usize,
    active: bool,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), TREE_ROW_HEIGHT),
        Sense::click(),
    );
    if selected {
        ui.painter()
            .rect_filled(rect, 0.0, palette.accent_alpha(24));
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
            0.0,
            palette.accent,
        );
    } else if active {
        ui.painter()
            .rect_filled(rect, 0.0, palette.accent_alpha(16));
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, palette.hover_bg);
    }
    draw_tree_guides(ui, palette, rect, depth);
    let x = rect.min.x + 4.0 + depth.min(24) as f32 * TREE_INDENT;
    draw_tree_file_icon(
        ui,
        palette,
        egui::pos2(x + 2.0, rect.center().y - 7.0),
        active || selected,
    );
    let size = remote::format_size(entry.size);
    ui.painter().text(
        egui::pos2(rect.right() - 5.0, rect.center().y),
        Align2::RIGHT_CENTER,
        &size,
        FontId::proportional(TREE_SUBTEXT_SIZE),
        palette.tab_inactive_fg,
    );
    draw_clipped_text(
        ui,
        egui::pos2(x + 20.0, rect.center().y),
        rect.right() - 48.0,
        &entry.name,
        FontId::proportional(TREE_FONT_SIZE),
        if active || selected {
            palette.accent
        } else {
            palette.tab_fg
        },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
