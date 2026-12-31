//! Local explorer file-management operations, keyboard shortcuts and shared
//! entry-dialog submission.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use eframe::egui;

use crate::app::{
    apply_language_profile, ClipboardSource, ConfirmDialog, DeleteEntryConfirm, EntryDialog,
    EntryDialogKind, EntryTarget, ExplorerClipboard, FerriteApp,
};
use crate::file_ops;
use crate::remote;

impl FerriteApp {
    /// Opens the shared entry dialog prefilled with `input`.
    pub(crate) fn open_entry_dialog(
        &mut self,
        kind: EntryDialogKind,
        target: EntryTarget,
        input: String,
    ) {
        self.entry_dialog = Some(EntryDialog {
            kind,
            target,
            input,
            error: None,
            focus: true,
        });
        self.focus_editor = false;
    }

    /// Opens the new-file dialog for a local folder.
    pub(crate) fn open_new_file_local(&mut self, dir: PathBuf) {
        self.open_entry_dialog(
            EntryDialogKind::NewFile,
            EntryTarget::Local(dir),
            String::new(),
        );
    }

    /// Opens the new-folder dialog for a local folder.
    pub(crate) fn open_new_folder_local(&mut self, dir: PathBuf) {
        self.open_entry_dialog(
            EntryDialogKind::NewFolder,
            EntryTarget::Local(dir),
            String::new(),
        );
    }

    /// Opens the rename dialog for a local file or folder.
    pub(crate) fn open_rename_local(&mut self, path: PathBuf) {
        let name = file_name_string(&path);
        self.open_entry_dialog(EntryDialogKind::Rename, EntryTarget::Local(path), name);
    }

    /// Stores a local path on the explorer clipboard.
    pub(crate) fn set_local_clipboard(&mut self, path: PathBuf, cut: bool) {
        let label = if cut { "剪切" } else { "复制" };
        let name = file_name_string(&path);
        self.explorer_clipboard = Some(ExplorerClipboard {
            source: ClipboardSource::Local(path),
            cut,
        });
        self.status_message = format!("已{label}：{name}");
    }

    /// Opens the delete confirmation for a local file or folder.
    pub(crate) fn request_delete_local(&mut self, path: PathBuf) {
        let is_dir = fs::symlink_metadata(&path)
            .map(|meta| meta.is_dir())
            .unwrap_or(false);
        let (open_tabs, dirty_tabs) = self.local_tabs_under(&path);
        self.confirm_dialog = Some(ConfirmDialog::DeleteEntry(DeleteEntryConfirm {
            target: EntryTarget::Local(path),
            is_dir,
            open_tabs,
            dirty_tabs,
        }));
    }

    /// Pastes the local clipboard entry into `dir`.
    pub(crate) fn paste_local_into(&mut self, dir: PathBuf) {
        let Some(clipboard) = self.explorer_clipboard.clone() else {
            self.status_message = "剪贴板为空，请先复制或剪切文件".to_owned();
            return;
        };
        let ClipboardSource::Local(src) = clipboard.source else {
            self.status_message = "远程项目不能粘贴到本地文件夹".to_owned();
            return;
        };
        if !dir.is_dir() {
            self.status_message = format!("目标不是文件夹：{}", dir.display());
            return;
        }
        let Some(name) = src.file_name().map(|name| name.to_os_string()) else {
            self.status_message = "无法识别源文件名".to_owned();
            return;
        };
        if clipboard.cut {
            let dst = dir.join(&name);
            if file_ops::same_path(&src, &dst) {
                self.status_message = "源路径与目标路径相同".to_owned();
                return;
            }
            self.release_local_mappings_under(&src);
            match file_ops::move_entry(&src, &dst) {
                Ok(()) => {
                    self.explorer_clipboard = None;
                    self.after_local_move(&src, &dst);
                    self.status_message = format!("已移动：{} → {}", src.display(), dst.display());
                }
                Err(err) => self.report_local_error("移动失败", &err),
            }
        } else {
            let dst = file_ops::copy_destination(&dir, &src);
            match file_ops::copy_entry(&src, &dst) {
                Ok(()) => {
                    self.after_local_copy(&src, &dst);
                    self.status_message = format!("已复制到：{}", dst.display());
                }
                Err(err) => self.report_local_error("复制失败", &err),
            }
        }
    }

    /// Picks a destination folder with the native dialog and moves `path` there.
    pub(crate) fn move_local_with_picker(&mut self, path: PathBuf) {
        let Some(dir) = rfd::FileDialog::new()
            .set_title("移动到文件夹…")
            .pick_folder()
        else {
            return;
        };
        let Some(name) = path.file_name().map(|name| name.to_os_string()) else {
            self.status_message = "无法识别源文件名".to_owned();
            return;
        };
        let dst = dir.join(name);
        self.release_local_mappings_under(&path);
        match file_ops::move_entry(&path, &dst) {
            Ok(()) => {
                if matches!(&self.explorer_clipboard, Some(clip) if matches!(&clip.source, ClipboardSource::Local(src) if file_ops::same_path(src, &path)))
                {
                    self.explorer_clipboard = None;
                }
                self.after_local_move(&path, &dst);
                self.status_message = format!("已移动：{} → {}", path.display(), dst.display());
            }
            Err(err) => self.report_local_error("移动失败", &err),
        }
    }

    /// Picks a destination folder with the native dialog and copies `path` there.
    pub(crate) fn copy_local_with_picker(&mut self, path: PathBuf) {
        let Some(dir) = rfd::FileDialog::new()
            .set_title("复制到文件夹…")
            .pick_folder()
        else {
            return;
        };
        let dst = file_ops::copy_destination(&dir, &path);
        match file_ops::copy_entry(&path, &dst) {
            Ok(()) => {
                self.after_local_copy(&path, &dst);
                self.status_message = format!("已复制到：{}", dst.display());
            }
            Err(err) => self.report_local_error("复制失败", &err),
        }
    }

    /// Re-reads one local directory and requests a fresh explorer search.
    pub(crate) fn refresh_local_dir(&mut self, dir: &Path) {
        self.workspace.reload_dir(dir);
        self.refresh_explorer_search();
        self.status_message = format!("已刷新：{}", dir.display());
    }

    /// Handles submission of the shared entry dialog.
    pub(crate) fn submit_entry_dialog(
        &mut self,
        kind: EntryDialogKind,
        target: &EntryTarget,
        input: &str,
    ) -> Result<(), String> {
        match target {
            EntryTarget::Local(path) => self.submit_local_entry(kind, path, input),
            EntryTarget::Remote {
                connection_id,
                path,
            } => self.submit_remote_entry(kind, *connection_id, path, input),
        }
    }

    fn submit_local_entry(
        &mut self,
        kind: EntryDialogKind,
        path: &Path,
        input: &str,
    ) -> Result<(), String> {
        match kind {
            EntryDialogKind::NewFile => {
                let name = file_ops::validate_entry_name(input)?;
                if !path.is_dir() {
                    return Err(format!("文件夹不存在：{}", path.display()));
                }
                let file_path = path.join(name);
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                match options.open(&file_path) {
                    Ok(_) => {
                        self.workspace.expand(path);
                        self.workspace.reload_dir(path);
                        self.explorer_selected = Some(file_path.clone());
                        self.refresh_explorer_search();
                        self.open_file(&file_path);
                        self.status_message = format!("已新建文件：{name}");
                        Ok(())
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                        Err(format!("文件已存在：{name}"))
                    }
                    Err(err) => Err(format!("无法创建文件：{err}")),
                }
            }
            EntryDialogKind::NewFolder => {
                let folder = file_ops::create_folder(path, input)?;
                self.workspace.expand(path);
                self.workspace.expand(&folder);
                self.workspace.reload_dir(path);
                self.explorer_selected = Some(folder.clone());
                self.refresh_explorer_search();
                self.status_message = format!("已新建文件夹：{}", file_name_string(&folder));
                Ok(())
            }
            EntryDialogKind::Rename => {
                self.release_local_mappings_under(path);
                let dest = file_ops::rename_entry(path, input)?;
                if dest == path {
                    return Ok(());
                }
                let is_dir = dest.is_dir();
                self.workspace.apply_rename(path, &dest);
                self.retarget_local_tabs(path, &dest, is_dir);
                if self
                    .explorer_selected
                    .as_ref()
                    .is_some_and(|selected| file_ops::is_within(selected, path))
                {
                    self.explorer_selected = Some(replace_local_prefix(
                        self.explorer_selected.as_ref().unwrap_or(&dest),
                        path,
                        &dest,
                    ));
                }
                self.refresh_explorer_search();
                self.status_message = format!("已重命名为：{}", file_name_string(&dest));
                Ok(())
            }
            EntryDialogKind::MoveTo | EntryDialogKind::CopyTo => {
                let dest_dir = PathBuf::from(input.trim());
                if !dest_dir.is_dir() {
                    return Err(format!("目标文件夹不存在：{}", dest_dir.display()));
                }
                let name = path
                    .file_name()
                    .map(|name| name.to_os_string())
                    .ok_or_else(|| "无法识别源文件名".to_owned())?;
                let dst = dest_dir.join(name);
                if kind == EntryDialogKind::MoveTo {
                    self.release_local_mappings_under(path);
                    file_ops::move_entry(path, &dst)?;
                    self.after_local_move(path, &dst);
                    self.status_message = format!("已移动：{} → {}", path.display(), dst.display());
                } else {
                    let dst = file_ops::copy_destination(&dest_dir, path);
                    file_ops::copy_entry(path, &dst)?;
                    self.after_local_copy(path, &dst);
                    self.status_message = format!("已复制到：{}", dst.display());
                }
                Ok(())
            }
        }
    }

    fn report_local_error(&mut self, title: &str, message: &str) {
        self.status_message = format!("{title}：{message}");
        self.show_error_dialog(title, message);
    }

    /// Releases Windows file mappings held by local tabs under `path` so a
    /// rename, move or delete of the backing file can succeed while the tabs
    /// stay open.
    fn release_local_mappings_under(&mut self, path: &Path) {
        for tab in &mut self.tabs {
            if tab.remote.is_some() {
                continue;
            }
            let is_under = tab
                .editor
                .document()
                .path()
                .is_some_and(|tab_path| file_ops::is_within(tab_path, path));
            if is_under {
                tab.editor.document_mut().release_file_mapping();
            }
        }
    }

    fn local_tab_indices_under(&self, path: &Path) -> Vec<usize> {
        self.tabs
            .iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                if tab.remote.is_some() {
                    return None;
                }
                tab.editor
                    .document()
                    .path()
                    .is_some_and(|tab_path| file_ops::is_within(tab_path, path))
                    .then_some(index)
            })
            .collect()
    }

    fn local_tabs_under(&self, path: &Path) -> (usize, usize) {
        let mut open_tabs = 0;
        let mut dirty_tabs = 0;
        for tab in &self.tabs {
            if tab.remote.is_some() {
                continue;
            }
            let Some(tab_path) = tab.editor.document().path() else {
                continue;
            };
            if file_ops::is_within(tab_path, path) {
                open_tabs += 1;
                if tab.editor.is_dirty() {
                    dirty_tabs += 1;
                }
            }
        }
        (open_tabs, dirty_tabs)
    }

    /// Deletes a local path from disk and closes any tabs that referenced it.
    pub(crate) fn perform_delete_local(&mut self, path: &Path) {
        let result = match file_ops::trash_entry(path) {
            Ok(()) => Ok(()),
            Err(first_error) => {
                let indices = self.local_tab_indices_under(path);
                if indices.is_empty() {
                    Err(first_error)
                } else {
                    // On Windows memory-mapped documents keep the file locked.
                    // Release mappings first so tabs can stay open; if another
                    // handle still blocks deletion, close clean tabs and retry.
                    // Dirty tabs are only closed after success so a failed
                    // retry never throws away unsaved content.
                    self.release_local_mappings_under(path);
                    let retry = file_ops::trash_entry(path);
                    if retry.is_ok() {
                        Ok(())
                    } else {
                        let clean: Vec<usize> = indices
                            .iter()
                            .copied()
                            .filter(|&index| {
                                self.tabs
                                    .get(index)
                                    .is_some_and(|tab| !tab.editor.is_dirty())
                            })
                            .collect();
                        for index in clean.into_iter().rev() {
                            self.remove_tab_at(index);
                        }
                        match file_ops::trash_entry(path) {
                            Ok(()) => Ok(()),
                            Err(second_error) => {
                                let (_, dirty_left) = self.local_tabs_under(path);
                                if dirty_left > 0 {
                                    Err(format!(
                                        "{first_error}；仍有 {dirty_left} 个未保存标签页占用该文件，请先保存或关闭后重试"
                                    ))
                                } else {
                                    Err(second_error)
                                }
                            }
                        }
                    }
                }
            }
        };
        match result {
            Ok(()) => {
                let indices = self.local_tab_indices_under(path);
                for index in indices.into_iter().rev() {
                    self.remove_tab_at(index);
                }
                self.workspace.apply_delete(path);
                if self
                    .explorer_selected
                    .as_ref()
                    .is_some_and(|selected| file_ops::is_within(selected, path))
                {
                    self.explorer_selected = None;
                }
                if matches!(&self.explorer_clipboard, Some(clip) if matches!(&clip.source, ClipboardSource::Local(src) if file_ops::is_within(src, path)))
                {
                    self.explorer_clipboard = None;
                }
                self.refresh_explorer_search();
                self.status_message = format!("已删除：{}", file_name_string(path));
            }
            Err(err) => self.report_local_error("删除失败", &err),
        }
    }

    fn after_local_copy(&mut self, src: &Path, dst: &Path) {
        self.workspace.reload_dir(file_ops::parent_dir(dst));
        if let Some(parent) = src.parent() {
            if parent != file_ops::parent_dir(dst) {
                self.workspace.reload_dir(parent);
            }
        }
        self.explorer_selected = Some(dst.to_path_buf());
        self.refresh_explorer_search();
    }

    fn after_local_move(&mut self, old: &Path, new: &Path) {
        let is_dir = new.is_dir();
        self.workspace.apply_rename(old, new);
        self.retarget_local_tabs(old, new, is_dir);
        self.explorer_selected = Some(new.to_path_buf());
        self.refresh_explorer_search();
    }

    /// Updates open local tabs after a file or folder was renamed or moved.
    fn retarget_local_tabs(&mut self, old: &Path, new: &Path, is_dir: bool) {
        let mut updates = Vec::new();
        for (index, tab) in self.tabs.iter().enumerate() {
            if tab.remote.is_some() {
                continue;
            }
            let Some(tab_path) = tab.editor.document().path() else {
                continue;
            };
            if file_ops::same_path(tab_path, old) || (is_dir && file_ops::is_within(tab_path, old))
            {
                updates.push((index, replace_local_prefix(tab_path, old, new)));
            }
        }
        if updates.is_empty() {
            return;
        }
        for (index, updated) in updates {
            let language_id = self.detect_language(&updated);
            let tab = &mut self.tabs[index];
            tab.editor.document_mut().set_path(updated.clone());
            tab.disk_stamp = crate::tabs::FileStamp::read(&updated);
            tab.disk_missing = false;
            if let Some(name) = updated.file_name() {
                tab.display_name = name.to_string_lossy().into_owned();
            }
            if tab.language_id != language_id {
                tab.language_id = language_id.clone();
                apply_language_profile(
                    &self.registry,
                    self.config.tab_width,
                    &mut tab.editor,
                    &language_id,
                );
                tab.reset_highlight();
            }
        }
        self.refresh_window_title();
        self.persist_session();
    }

    /// Re-runs an active explorer search after files changed on disk.
    pub(crate) fn refresh_explorer_search(&mut self) {
        if !self.explorer_search.query.trim().is_empty() {
            self.explorer_search.reset();
        }
    }

    /// Applies a confirmed modal action (delete entry or delete connection).
    pub(crate) fn apply_confirm_dialog(&mut self, dialog: ConfirmDialog) {
        match dialog {
            ConfirmDialog::DeleteEntry(info) => match info.target {
                EntryTarget::Local(path) => self.perform_delete_local(&path),
                EntryTarget::Remote {
                    connection_id,
                    path,
                } => {
                    self.perform_delete_remote(connection_id, &path);
                }
            },
            ConfirmDialog::DeleteConnection { id, .. } => {
                self.delete_ssh_connection(id);
            }
        }
    }

    /// Handles F2 / Delete / Ctrl+C / Ctrl+X / Ctrl+V while the pointer is
    /// over the explorer and no text field or editor has keyboard focus.
    pub(crate) fn handle_explorer_shortcuts(&mut self, ctx: &egui::Context) {
        if self.entry_dialog.is_some() || self.confirm_dialog.is_some() {
            return;
        }
        if !(self.config.show_workspace || self.config.show_remote_explorer) {
            return;
        }
        let Some(rect) = self.explorer_panel_rect else {
            return;
        };
        let pointer_over_explorer = ctx
            .pointer_hover_pos()
            .is_some_and(|pos| rect.contains(pos));
        if !pointer_over_explorer || ctx.wants_keyboard_input() {
            return;
        }
        if ctx.memory(|memory| memory.has_focus(crate::view::editor_view_id())) {
            return;
        }
        let (rename, delete, copy, cut, paste) = ctx.input(|input| {
            (
                input.key_pressed(egui::Key::F2),
                input.key_pressed(egui::Key::Delete),
                input.modifiers.command && input.key_pressed(egui::Key::C),
                input.modifiers.command && input.key_pressed(egui::Key::X),
                input.modifiers.command && input.key_pressed(egui::Key::V),
            )
        });
        if self.config.show_remote_explorer {
            self.handle_remote_explorer_shortcut(rename, delete, copy, cut, paste);
        } else {
            self.handle_local_explorer_shortcut(rename, delete, copy, cut, paste);
        }
    }

    fn handle_local_explorer_shortcut(
        &mut self,
        rename: bool,
        delete: bool,
        copy: bool,
        cut: bool,
        paste: bool,
    ) {
        let Some(selected) = self.explorer_selected.clone() else {
            return;
        };
        if rename {
            self.open_rename_local(selected);
        } else if delete {
            self.request_delete_local(selected);
        } else if copy {
            self.set_local_clipboard(selected, false);
        } else if cut {
            self.set_local_clipboard(selected, true);
        } else if paste {
            let dir = if selected.is_dir() {
                selected
            } else {
                file_ops::parent_dir(&selected).to_path_buf()
            };
            self.paste_local_into(dir);
        }
    }

    fn handle_remote_explorer_shortcut(
        &mut self,
        rename: bool,
        delete: bool,
        copy: bool,
        cut: bool,
        paste: bool,
    ) {
        let Some(selected) = self.remote_selected.clone() else {
            return;
        };
        if rename {
            self.open_remote_rename(selected.connection_id, selected.path, selected.is_dir);
        } else if delete {
            self.request_delete_remote(selected.connection_id, selected.path, selected.is_dir);
        } else if copy {
            self.set_remote_clipboard(
                selected.connection_id,
                selected.path,
                selected.is_dir,
                false,
            );
        } else if cut {
            self.set_remote_clipboard(selected.connection_id, selected.path, selected.is_dir, true);
        } else if paste {
            let dir = if selected.is_dir {
                selected.path
            } else {
                remote::remote_parent(&selected.path)
            };
            self.paste_remote_into(selected.connection_id, dir);
        }
    }
}

fn file_name_string(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn replace_local_prefix(path: &Path, old: &Path, new: &Path) -> PathBuf {
    if file_ops::same_path(path, old) {
        return new.to_path_buf();
    }
    if let Ok(rest) = path.strip_prefix(old) {
        return new.join(rest);
    }
    // Case or separator spelling differed (common on Windows); strip the same
    // number of lexical components so the moved tab still retargets.
    let old_components = old.components().count();
    let components: Vec<_> = path.components().collect();
    if components.len() > old_components && file_ops::is_within(path, old) {
        let mut rebuilt = new.to_path_buf();
        for component in &components[old_components..] {
            rebuilt.push(component.as_os_str());
        }
        return rebuilt;
    }
    path.to_path_buf()
}
