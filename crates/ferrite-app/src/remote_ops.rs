//! Remote explorer file-management actions and completion handling.

use std::fs;
use std::path::{Path, PathBuf};

use ferrite_config::SshConnection;

use crate::app::{
    ClipboardSource, ConfirmDialog, DeleteEntryConfirm, EntryDialog, EntryDialogKind, EntryTarget,
    ExplorerClipboard, FerriteApp, RemoteSelection,
};
use crate::file_ops;
use crate::remote::{self, RemoteChange, RemoteOp, RemoteOpOutcome};

impl FerriteApp {
    fn remote_connection(&self, connection_id: u64) -> Option<SshConnection> {
        self.config
            .ssh_connections
            .iter()
            .find(|connection| connection.id == connection_id)
            .cloned()
    }

    /// Opens the new-file dialog for a remote folder.
    pub(crate) fn open_new_file_remote(&mut self, connection_id: u64, dir: String) {
        self.open_entry_dialog(
            EntryDialogKind::NewFile,
            EntryTarget::Remote {
                connection_id,
                path: dir,
            },
            String::new(),
        );
    }

    /// Opens the new-folder dialog for a remote folder.
    pub(crate) fn open_new_folder_remote(&mut self, connection_id: u64, dir: String) {
        self.open_entry_dialog(
            EntryDialogKind::NewFolder,
            EntryTarget::Remote {
                connection_id,
                path: dir,
            },
            String::new(),
        );
    }

    /// Opens the rename dialog for a remote entry.
    pub(crate) fn open_remote_rename(&mut self, connection_id: u64, path: String, _is_dir: bool) {
        let name = remote::remote_name(&path).to_owned();
        self.open_entry_dialog(
            EntryDialogKind::Rename,
            EntryTarget::Remote {
                connection_id,
                path,
            },
            name,
        );
    }

    /// Opens the move dialog asking for a destination remote directory.
    pub(crate) fn open_remote_move_to(&mut self, connection_id: u64, path: String) {
        let parent = remote::remote_parent(&path);
        self.open_entry_dialog(
            EntryDialogKind::MoveTo,
            EntryTarget::Remote {
                connection_id,
                path,
            },
            parent,
        );
    }

    /// Opens the copy dialog asking for a destination remote directory.
    pub(crate) fn open_remote_copy_to(&mut self, connection_id: u64, path: String) {
        let parent = remote::remote_parent(&path);
        self.open_entry_dialog(
            EntryDialogKind::CopyTo,
            EntryTarget::Remote {
                connection_id,
                path,
            },
            parent,
        );
    }

    /// Stores a remote path on the explorer clipboard.
    pub(crate) fn set_remote_clipboard(
        &mut self,
        connection_id: u64,
        path: String,
        is_dir: bool,
        cut: bool,
    ) {
        let label = if cut { "剪切" } else { "复制" };
        let name = remote::remote_name(&path).to_owned();
        self.explorer_clipboard = Some(ExplorerClipboard {
            source: ClipboardSource::Remote {
                connection_id,
                path,
                is_dir,
            },
            cut,
        });
        self.status_message = format!("已{label}远程项：{name}");
    }

    /// Pastes the remote clipboard entry into a directory on the same connection.
    pub(crate) fn paste_remote_into(&mut self, connection_id: u64, dir: String) {
        let Some(clipboard) = self.explorer_clipboard.clone() else {
            self.status_message = "剪贴板为空，请先复制或剪切文件".to_owned();
            return;
        };
        let ClipboardSource::Remote {
            connection_id: source_connection,
            path: source_path,
            is_dir,
        } = clipboard.source
        else {
            self.status_message =
                "本地项目不能直接粘贴到远程文件夹，请使用“上传本地文件”".to_owned();
            return;
        };
        if source_connection != connection_id {
            self.status_message = "暂不支持在不同 SSH 连接之间粘贴".to_owned();
            return;
        }
        let Some(connection) = self.remote_connection(connection_id) else {
            self.status_message = "SSH 连接不存在".to_owned();
            return;
        };
        let name = remote::remote_name(&source_path).to_owned();
        let mut dest = remote::join_remote_path(&dir, &name);
        if dest == source_path {
            if clipboard.cut {
                self.status_message = "源路径与目标路径相同".to_owned();
                return;
            }
            dest = self.unique_remote_destination(connection_id, &dir, &name, is_dir);
        }
        if clipboard.cut {
            let from_parent = remote::remote_parent(&source_path);
            if is_dir && remote::remote_is_within(&dir, &source_path) {
                self.status_message = "不能把远程文件夹移动到它自身内部".to_owned();
                return;
            }
            let password = self
                .remote
                .secret_for(&connection.location(&source_path))
                .map(str::to_owned);
            self.remote.explorer_error = None;
            self.remote.start_op(
                connection_id,
                connection.location(&source_path),
                RemoteOp::Rename {
                    from: source_path.clone(),
                    to: dest.clone(),
                },
                RemoteChange::Rename {
                    from: source_path.clone(),
                    to: dest.clone(),
                    from_parent,
                    to_parent: dir.clone(),
                    is_dir,
                },
                password,
            );
            self.explorer_clipboard = None;
            self.status_message = format!("正在移动远程 {name} → {dest}…");
        } else {
            if is_dir && remote::remote_is_within(&dir, &source_path) {
                self.status_message = "不能把远程文件夹复制到它自身内部".to_owned();
                return;
            }
            let password = self
                .remote
                .secret_for(&connection.location(&source_path))
                .map(str::to_owned);
            self.remote.explorer_error = None;
            self.remote.start_op(
                connection_id,
                connection.location(&source_path),
                RemoteOp::Copy {
                    from: source_path.clone(),
                    to: dest.clone(),
                },
                RemoteChange::Copy {
                    from: source_path.clone(),
                    to: dest.clone(),
                    dest_parent: dir.clone(),
                },
                password,
            );
            self.status_message = format!("正在复制远程 {name} → {dest}…");
        }
    }

    /// Opens the delete confirmation for a remote entry.
    pub(crate) fn request_delete_remote(&mut self, connection_id: u64, path: String, is_dir: bool) {
        let (open_tabs, dirty_tabs) = self.remote_tabs_under(connection_id, &path);
        self.confirm_dialog = Some(ConfirmDialog::DeleteEntry(DeleteEntryConfirm {
            target: EntryTarget::Remote {
                connection_id,
                path,
            },
            is_dir,
            open_tabs,
            dirty_tabs,
        }));
    }

    /// Opens the delete confirmation for a saved SSH connection.
    pub(crate) fn request_delete_connection(&mut self, connection_id: u64) {
        let Some(connection) = self.remote_connection(connection_id) else {
            return;
        };
        self.confirm_dialog = Some(ConfirmDialog::DeleteConnection {
            id: connection_id,
            name: connection.display_name(),
        });
    }

    /// Picks local files and queues them for upload into `dir`.
    pub(crate) fn upload_local_files_to_remote(&mut self, connection_id: u64, dir: String) {
        let Some(paths) = rfd::FileDialog::new()
            .set_title("上传文件到远程文件夹")
            .pick_files()
        else {
            return;
        };
        if paths.is_empty() {
            return;
        }
        self.start_upload(connection_id, dir, paths);
    }

    /// Picks a local folder and queues it for recursive upload into `dir`.
    pub(crate) fn upload_local_folder_to_remote(&mut self, connection_id: u64, dir: String) {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("上传文件夹到远程文件夹")
            .pick_folder()
        else {
            return;
        };
        self.start_upload(connection_id, dir, vec![folder]);
    }

    fn start_upload(&mut self, connection_id: u64, dir: String, paths: Vec<PathBuf>) {
        let Some(connection) = self.remote_connection(connection_id) else {
            self.status_message = "SSH 连接不存在".to_owned();
            return;
        };
        let count = paths.len();
        let password = self
            .remote
            .secret_for(&connection.location(&dir))
            .map(str::to_owned);
        self.remote.explorer_error = None;
        self.remote.start_op(
            connection_id,
            connection.location(&dir),
            RemoteOp::Upload {
                dir: dir.clone(),
                local_paths: paths,
            },
            RemoteChange::Upload {
                dir: dir.clone(),
                count,
            },
            password,
        );
        self.status_message = format!("正在上传 {count} 项到 {dir}…");
    }

    /// Picks a local destination and queues the remote file/folder download.
    pub(crate) fn download_remote_to_local(
        &mut self,
        connection_id: u64,
        path: String,
        is_dir: bool,
    ) {
        let Some(connection) = self.remote_connection(connection_id) else {
            self.status_message = "SSH 连接不存在".to_owned();
            return;
        };
        let name = remote::remote_name(&path).to_owned();
        let local = if is_dir {
            let Some(parent) = rfd::FileDialog::new()
                .set_title("选择下载文件夹的保存位置")
                .pick_folder()
            else {
                return;
            };
            parent.join(&name)
        } else {
            let Some(file) = rfd::FileDialog::new()
                .set_title("下载到本地")
                .set_file_name(&name)
                .save_file()
            else {
                return;
            };
            file
        };
        let password = self
            .remote
            .secret_for(&connection.location(&path))
            .map(str::to_owned);
        self.remote.explorer_error = None;
        self.remote.start_op(
            connection_id,
            connection.location(&path),
            RemoteOp::Download {
                path: path.clone(),
                local: local.clone(),
                is_dir,
            },
            RemoteChange::Download { local, is_dir },
            password,
        );
        self.status_message = format!("正在下载远程 {name}…");
    }

    /// Drops a cached directory listing and reloads it when expanded.
    pub(crate) fn refresh_remote_dir(&mut self, connection_id: u64, dir: String) {
        let Some(connection) = self.remote_connection(connection_id) else {
            return;
        };
        self.invalidate_remote_dir_cache(connection_id, &connection, &dir);
        self.status_message = format!("正在刷新远程目录 {dir}…");
    }

    fn invalidate_remote_dir_cache(
        &mut self,
        connection_id: u64,
        connection: &SshConnection,
        dir: &str,
    ) {
        let should_reload = match self.remote.trees.get_mut(&connection_id) {
            Some(tree) => {
                tree.listings.remove(dir);
                tree.expanded_dirs.contains(dir)
                    || (tree.expanded && dir == connection.start_path())
            }
            None => false,
        };
        if should_reload {
            self.request_ssh_dir_pub(connection_id, connection, dir.to_owned());
        }
    }

    fn request_ssh_dir_pub(&mut self, id: u64, connection: &SshConnection, path: String) {
        if !self.remote.needs_dir_load(id, &path) {
            return;
        }
        let target = connection.location(path);
        let password = self.remote.secret_for(&target).map(str::to_owned);
        self.remote.start_list_target(id, target, password);
    }

    /// Handles submission of the entry dialog for remote targets.
    pub(crate) fn submit_remote_entry(
        &mut self,
        kind: EntryDialogKind,
        connection_id: u64,
        path: &str,
        input: &str,
    ) -> Result<(), String> {
        match kind {
            EntryDialogKind::NewFile => {
                let name = file_ops::validate_entry_name(input)?;
                let Some(connection) = self.remote_connection(connection_id) else {
                    return Err("SSH 连接不存在".to_owned());
                };
                let dir = path.to_owned();
                let file_path = remote::join_remote_path(&dir, name);
                let target = connection.location(file_path.clone());
                let password = self.remote.secret_for(&target).map(str::to_owned);
                {
                    let tree = self.remote.trees.entry(connection_id).or_default();
                    if dir == connection.start_path() {
                        tree.expanded = true;
                    }
                    tree.expanded_dirs.insert(dir.clone());
                }
                self.remote
                    .start_create_target(connection_id, target, dir, password);
                self.status_message = format!("正在新建远程文件 {file_path}…");
                Ok(())
            }
            EntryDialogKind::NewFolder => {
                let name = file_ops::validate_entry_name(input)?;
                let Some(connection) = self.remote_connection(connection_id) else {
                    return Err("SSH 连接不存在".to_owned());
                };
                let dir = path.to_owned();
                let new_path = remote::join_remote_path(&dir, name);
                let target = connection.location(new_path.clone());
                let password = self.remote.secret_for(&target).map(str::to_owned);
                self.remote.explorer_error = None;
                self.remote.start_op(
                    connection_id,
                    target,
                    RemoteOp::MakeDir {
                        path: new_path.clone(),
                    },
                    RemoteChange::MakeDir {
                        dir: dir.clone(),
                        path: new_path.clone(),
                    },
                    password,
                );
                self.status_message = format!("正在新建远程文件夹 {new_path}…");
                Ok(())
            }
            EntryDialogKind::Rename => {
                let name = file_ops::validate_entry_name(input)?;
                let Some(connection) = self.remote_connection(connection_id) else {
                    return Err("SSH 连接不存在".to_owned());
                };
                let parent = remote::remote_parent(path);
                let new_path = remote::join_remote_path(&parent, name);
                if new_path == path {
                    return Ok(());
                }
                let is_dir = self.remote_entry_is_dir(connection_id, path, None);
                let target = connection.location(path.to_owned());
                let password = self.remote.secret_for(&target).map(str::to_owned);
                self.remote.explorer_error = None;
                self.remote.start_op(
                    connection_id,
                    target,
                    RemoteOp::Rename {
                        from: path.to_owned(),
                        to: new_path.clone(),
                    },
                    RemoteChange::Rename {
                        from: path.to_owned(),
                        to: new_path.clone(),
                        from_parent: parent.clone(),
                        to_parent: parent,
                        is_dir,
                    },
                    password,
                );
                self.status_message = format!("正在重命名远程项：{name}…");
                Ok(())
            }
            EntryDialogKind::MoveTo | EntryDialogKind::CopyTo => {
                let dest_dir = file_ops::normalize_remote_dir(input)?;
                let Some(connection) = self.remote_connection(connection_id) else {
                    return Err("SSH 连接不存在".to_owned());
                };
                let is_dir = self.remote_entry_is_dir(connection_id, path, None);
                let name = remote::remote_name(path).to_owned();
                let mut dest = remote::join_remote_path(&dest_dir, &name);
                if dest == path {
                    if kind == EntryDialogKind::MoveTo {
                        return Err("源路径与目标路径相同".to_owned());
                    }
                    dest = self.unique_remote_destination(connection_id, &dest_dir, &name, is_dir);
                }
                if kind == EntryDialogKind::MoveTo
                    && is_dir
                    && remote::remote_is_within(&dest_dir, path)
                {
                    return Err("不能把文件夹移动到它自身内部".to_owned());
                }
                if kind == EntryDialogKind::CopyTo
                    && is_dir
                    && remote::remote_is_within(&dest_dir, path)
                {
                    return Err("不能把文件夹复制到它自身内部".to_owned());
                }
                let password = self
                    .remote
                    .secret_for(&connection.location(path.to_owned()))
                    .map(str::to_owned);
                self.remote.explorer_error = None;
                if kind == EntryDialogKind::MoveTo {
                    let from_parent = remote::remote_parent(path);
                    self.remote.start_op(
                        connection_id,
                        connection.location(path.to_owned()),
                        RemoteOp::Rename {
                            from: path.to_owned(),
                            to: dest.clone(),
                        },
                        RemoteChange::Rename {
                            from: path.to_owned(),
                            to: dest.clone(),
                            from_parent,
                            to_parent: dest_dir,
                            is_dir,
                        },
                        password,
                    );
                    self.status_message = format!("正在移动远程 {name} → {dest}…");
                } else {
                    self.remote.start_op(
                        connection_id,
                        connection.location(path.to_owned()),
                        RemoteOp::Copy {
                            from: path.to_owned(),
                            to: dest.clone(),
                        },
                        RemoteChange::Copy {
                            from: path.to_owned(),
                            to: dest.clone(),
                            dest_parent: dest_dir,
                        },
                        password,
                    );
                    self.status_message = format!("正在复制远程 {name} → {dest}…");
                }
                Ok(())
            }
        }
    }

    /// Picks a non-existing name inside `dir` for a remote copy, appending
    /// " (2)", " (3)"… when the cached listing already has the name.
    fn unique_remote_destination(
        &self,
        connection_id: u64,
        dir: &str,
        name: &str,
        is_dir: bool,
    ) -> String {
        let exists = |candidate: &str| -> bool {
            self.remote
                .trees
                .get(&connection_id)
                .and_then(|tree| tree.listings.get(dir))
                .is_some_and(|state| state.entries.iter().any(|entry| entry.name == candidate))
        };
        if !exists(name) {
            return remote::join_remote_path(dir, name);
        }
        let (stem, extension) = if is_dir {
            (name.to_owned(), String::new())
        } else {
            match name.rfind('.') {
                Some(index) if index > 0 => (name[..index].to_owned(), name[index..].to_owned()),
                _ => (name.to_owned(), String::new()),
            }
        };
        for number in 2u32.. {
            let candidate = format!("{stem} ({number}){extension}");
            if !exists(&candidate) {
                return remote::join_remote_path(dir, &candidate);
            }
        }
        unreachable!("u32 copy counter cannot be exhausted in practice")
    }

    fn remote_entry_is_dir(&self, connection_id: u64, path: &str, fallback: Option<bool>) -> bool {
        if let Some(fallback) = fallback {
            return fallback;
        }
        let parent = remote::remote_parent(path);
        let name = remote::remote_name(path);
        self.remote
            .trees
            .get(&connection_id)
            .and_then(|tree| tree.listings.get(&parent))
            .and_then(|state| state.entries.iter().find(|entry| entry.name == name))
            .map(|entry| entry.is_dir)
            .unwrap_or(false)
    }

    fn remote_tabs_under(&self, connection_id: u64, path: &str) -> (usize, usize) {
        let Some(connection) = self.remote_connection(connection_id) else {
            return (0, 0);
        };
        let mut open_tabs = 0;
        let mut dirty_tabs = 0;
        for tab in &self.tabs {
            let Some(target) = tab.remote.as_ref() else {
                continue;
            };
            if !same_remote_server(target, &connection) {
                continue;
            }
            if remote::remote_is_within(&target.path, path) {
                open_tabs += 1;
                if tab.editor.is_dirty() {
                    dirty_tabs += 1;
                }
            }
        }
        (open_tabs, dirty_tabs)
    }

    /// Queues recursive remote deletion; affected tabs stay open until the
    /// server confirms success so a failed delete never loses editor state.
    pub(crate) fn perform_delete_remote(&mut self, connection_id: u64, path: &str) {
        let Some(connection) = self.remote_connection(connection_id) else {
            self.status_message = "SSH 连接不存在".to_owned();
            return;
        };
        if self.remote_selected.as_ref().is_some_and(|selected| {
            selected.connection_id == connection_id
                && remote::remote_is_within(&selected.path, path)
        }) {
            self.remote_selected = None;
        }
        if matches!(&self.explorer_clipboard, Some(clip) if matches!(&clip.source, ClipboardSource::Remote { connection_id: clip_connection, path: clip_path, .. } if *clip_connection == connection_id && remote::remote_is_within(clip_path, path)))
        {
            self.explorer_clipboard = None;
        }
        let parent = remote::remote_parent(path);
        let password = self
            .remote
            .secret_for(&connection.location(path.to_owned()))
            .map(str::to_owned);
        self.remote.explorer_error = None;
        self.remote.start_op(
            connection_id,
            connection.location(path.to_owned()),
            RemoteOp::Delete {
                path: path.to_owned(),
            },
            RemoteChange::Delete {
                path: path.to_owned(),
                parent,
            },
            password,
        );
        self.status_message = format!("正在删除远程：{}…", remote::remote_name(path));
    }

    fn close_remote_tabs_under(&mut self, connection: &SshConnection, path: &str) {
        let indices: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(index, tab)| {
                let target = tab.remote.as_ref()?;
                (same_remote_server(target, connection)
                    && remote::remote_is_within(&target.path, path))
                .then_some(index)
            })
            .collect();
        for index in indices.into_iter().rev() {
            self.remove_tab_at(index);
        }
    }

    /// Applies the result of a queued remote file-management operation.
    pub(crate) fn finish_remote_op(&mut self, outcome: RemoteOpOutcome) {
        let RemoteOpOutcome {
            connection_id,
            change,
            result,
            ..
        } = outcome;
        if let Err(err) = result {
            let detail = format!("{err}（{}）", err.code());
            self.status_message = format!("远程操作失败：{detail}");
            self.remote.explorer_error = Some(format!("远程操作失败：{detail}"));
            self.reopen_remote_dialog_after_failure(connection_id, &change, &detail);
            return;
        }
        let Some(connection) = self.remote_connection(connection_id) else {
            return;
        };
        self.remote.explorer_error = None;
        match change {
            RemoteChange::MakeDir { dir, path } => {
                if let Some(tree) = self.remote.trees.get_mut(&connection_id) {
                    if dir == connection.start_path() {
                        tree.expanded = true;
                    }
                    tree.expanded_dirs.insert(dir.clone());
                }
                self.remote_selected = Some(RemoteSelection {
                    connection_id,
                    path: path.clone(),
                    is_dir: true,
                });
                self.status_message = format!("已新建远程文件夹：{}", remote::remote_name(&path));
                self.invalidate_remote_dir_cache(connection_id, &connection, &dir);
            }
            RemoteChange::Rename {
                from,
                to,
                from_parent,
                to_parent,
                is_dir,
            } => {
                if let Some(tree) = self.remote.trees.get_mut(&connection_id) {
                    tree.rename_prefix(&from, &to);
                }
                self.retarget_remote_tabs(&connection, &from, &to, is_dir);
                if let Some(selected) = self.remote_selected.clone() {
                    if selected.connection_id == connection_id
                        && remote::remote_is_within(&selected.path, &from)
                    {
                        let new_path = if selected.path == from {
                            to.clone()
                        } else {
                            let rest = selected
                                .path
                                .strip_prefix(&from)
                                .unwrap_or_default()
                                .trim_start_matches('/');
                            remote::join_remote_path(&to, rest)
                        };
                        self.remote_selected = Some(RemoteSelection {
                            path: new_path,
                            ..selected
                        });
                    }
                }
                self.invalidate_remote_dir_cache(connection_id, &connection, &from_parent);
                if to_parent != from_parent {
                    self.invalidate_remote_dir_cache(connection_id, &connection, &to_parent);
                }
                let verb = if to_parent == from_parent {
                    "重命名"
                } else {
                    "移动"
                };
                self.status_message = format!(
                    "已{verb}远程项：{} → {}",
                    remote::remote_name(&from),
                    remote::remote_name(&to)
                );
            }
            RemoteChange::Delete { path, parent } => {
                self.close_remote_tabs_under(&connection, &path);
                if let Some(tree) = self.remote.trees.get_mut(&connection_id) {
                    tree.remove_prefix(&path);
                }
                self.status_message = format!("已删除远程：{}", remote::remote_name(&path));
                self.invalidate_remote_dir_cache(connection_id, &connection, &parent);
            }
            RemoteChange::Copy {
                from,
                to,
                dest_parent,
            } => {
                self.remote_selected = Some(RemoteSelection {
                    connection_id,
                    path: to.clone(),
                    is_dir: self.remote_entry_is_dir(connection_id, &to, None),
                });
                self.status_message = format!(
                    "已复制远程项：{} → {}",
                    remote::remote_name(&from),
                    remote::remote_name(&to)
                );
                self.invalidate_remote_dir_cache(connection_id, &connection, &dest_parent);
            }
            RemoteChange::Upload { dir, count } => {
                self.status_message = format!("已上传 {count} 项到 {dir}");
                self.invalidate_remote_dir_cache(connection_id, &connection, &dir);
            }
            RemoteChange::Download { local, is_dir } => {
                let kind = if is_dir { "文件夹" } else { "文件" };
                self.status_message = format!("已下载{kind}到：{}", local.display());
            }
        }
    }

    fn reopen_remote_dialog_after_failure(
        &mut self,
        connection_id: u64,
        change: &RemoteChange,
        detail: &str,
    ) {
        match change {
            RemoteChange::MakeDir { dir, path } => {
                self.entry_dialog = Some(EntryDialog {
                    kind: EntryDialogKind::NewFolder,
                    target: EntryTarget::Remote {
                        connection_id,
                        path: dir.clone(),
                    },
                    input: remote::remote_name(path).to_owned(),
                    error: Some(format!("无法新建文件夹：{detail}")),
                    focus: true,
                });
                self.focus_editor = false;
            }
            RemoteChange::Rename {
                from,
                to,
                from_parent,
                to_parent,
                ..
            } => {
                let (kind, input) = if from_parent == to_parent {
                    (EntryDialogKind::Rename, remote::remote_name(to).to_owned())
                } else {
                    (EntryDialogKind::MoveTo, to_parent.clone())
                };
                self.entry_dialog = Some(EntryDialog {
                    kind,
                    target: EntryTarget::Remote {
                        connection_id,
                        path: from.clone(),
                    },
                    input,
                    error: Some(format!("无法完成操作：{detail}")),
                    focus: true,
                });
                self.focus_editor = false;
            }
            RemoteChange::Copy {
                from, dest_parent, ..
            } => {
                self.entry_dialog = Some(EntryDialog {
                    kind: EntryDialogKind::CopyTo,
                    target: EntryTarget::Remote {
                        connection_id,
                        path: from.clone(),
                    },
                    input: dest_parent.clone(),
                    error: Some(format!("无法复制：{detail}")),
                    focus: true,
                });
                self.focus_editor = false;
            }
            _ => {}
        }
    }

    fn retarget_remote_tabs(
        &mut self,
        connection: &SshConnection,
        from: &str,
        to: &str,
        is_dir: bool,
    ) {
        let mut updates = Vec::new();
        for (index, tab) in self.tabs.iter().enumerate() {
            let Some(target) = tab.remote.as_ref() else {
                continue;
            };
            if !same_remote_server(target, connection) {
                continue;
            }
            let matches =
                target.path == from || (is_dir && remote::remote_is_within(&target.path, from));
            if !matches {
                continue;
            }
            let new_path = if target.path == from {
                to.to_owned()
            } else {
                let rest = target
                    .path
                    .strip_prefix(from)
                    .unwrap_or_default()
                    .trim_start_matches('/');
                remote::join_remote_path(to, rest)
            };
            let mut new_target = target.clone();
            new_target.path = new_path;
            updates.push((index, new_target));
        }
        if updates.is_empty() {
            return;
        }
        for (index, new_target) in updates {
            let old_cache =
                remote::cache_path(&self.tabs[index].remote.clone().unwrap_or_default());
            let new_cache = remote::cache_path(&new_target);
            let cache_moved = old_cache != new_cache && move_cache_file(&old_cache, &new_cache);
            let tab = &mut self.tabs[index];
            tab.remote = Some(new_target.clone());
            tab.display_name = remote::display_name(&new_target);
            if cache_moved {
                tab.editor.document_mut().set_path(new_cache);
            }
        }
        self.refresh_window_title();
        self.persist_session();
    }
}

fn same_remote_server(target: &ferrite_config::RemoteLocation, connection: &SshConnection) -> bool {
    target.host == connection.host
        && target.effective_port() == connection.effective_port()
        && target.user == connection.user
}

fn move_cache_file(old: &Path, new: &Path) -> bool {
    if !old.exists() {
        return false;
    }
    if let Some(parent) = new.parent() {
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    fs::rename(old, new).is_ok()
}
