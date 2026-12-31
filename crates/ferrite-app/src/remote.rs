//! SSH remote file editing backed by the system OpenSSH client.
//!
//! A remote file is mirrored into a local cache buffer under
//! `<config_dir>/remote-cache/<hash>/<name>` and opened like any other local
//! file. Saving writes the cache buffer first and then uploads it to the
//! server. Nothing in this module runs for local files: opening, editing and
//! saving local documents never spawns a process or touches the network, so
//! the local editing hot path keeps its original performance.
//!
//! Each host/user/port keeps one long-lived `ssh -s sftp` subsystem process
//! speaking SFTP v3 over pipes. Directory listing, downloads and uploads reuse
//! that session, so password authentication is paid once instead of on every
//! expanded directory or saved file.
//!
//! Authentication uses OpenSSH's own configuration (`~/.ssh/config`, keys,
//! `ssh-agent`). When a password or key passphrase is supplied, this same
//! executable acts as `SSH_ASKPASS` so the secret never leaves memory during
//! the transfer. Secrets are kept in memory for the session; the user may
//! optionally remember a connection's password in `config.json` (plain text,
//! local only) so a saved connection can browse its files after a restart.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};

use ferrite_config::{remote_cache_dir, RemoteLocation, SshConnection};

/// Environment variable marking an invocation of this executable as the SSH
/// askpass helper rather than the GUI.
pub const ASKPASS_ENV: &str = "FERRITE_SSH_ASKPASS";
/// Environment variable naming the temporary file holding the secret that the
/// askpass helper should print.
pub const ASKPASS_FILE_ENV: &str = "FERRITE_SSH_ASKPASS_FILE";

/// Timeout for establishing the SSH connection, in seconds.
const CONNECT_TIMEOUT_SECS: u32 = 10;

static ASKPASS_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Errors surfaced by the SSH remote backend.
#[derive(Debug)]
pub(crate) enum RemoteError {
    /// The connection form is incomplete or contains unsupported characters.
    InvalidTarget(String),
    /// No `ssh` executable could be found in `PATH`.
    MissingClient,
    /// A local filesystem or process operation failed.
    Io(std::io::Error),
    /// The SSH/SFTP process or server reported a failure.
    Failed {
        /// Process exit code, when available.
        status: Option<i32>,
        /// Trimmed remote stderr output.
        detail: String,
    },
}

impl RemoteError {
    /// Stable machine-readable error code.
    #[must_use]
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::InvalidTarget(_) => "remote_invalid_target",
            Self::MissingClient => "remote_sftp_missing",
            Self::Io(_) => "remote_io",
            Self::Failed { .. } => "remote_sftp_failed",
        }
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTarget(message) => f.write_str(message),
            Self::MissingClient => {
                f.write_str("未找到系统 OpenSSH 客户端 ssh，请先安装并启用 OpenSSH")
            }
            Self::Io(err) => write!(f, "本地操作失败：{err}"),
            Self::Failed { status, detail } => {
                if detail.is_empty() {
                    match status {
                        Some(code) => write!(f, "SSH 会话以错误码 {code} 结束"),
                        None => f.write_str("SSH 会话异常结束"),
                    }
                } else {
                    f.write_str(detail)
                }
            }
        }
    }
}

impl std::error::Error for RemoteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

/// One entry returned by listing a remote directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteEntry {
    /// File or directory name (without any parent prefix).
    pub(crate) name: String,
    /// Whether the entry is a directory (symbolic links follow their target).
    pub(crate) is_dir: bool,
    /// Whether the entry itself is a symbolic link.
    pub(crate) is_link: bool,
    /// Size in bytes reported by SFTP attributes.
    pub(crate) size: u64,
}

/// A file-management operation queued on the background SSH worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoteOp {
    /// Creates one directory at `path`.
    MakeDir { path: String },
    /// Renames or moves `from` to `to` (both absolute remote paths).
    Rename { from: String, to: String },
    /// Deletes `path` recursively (symlinks are unlinked, not followed).
    Delete { path: String },
    /// Copies `from` to `to` recursively.
    Copy { from: String, to: String },
    /// Uploads local files into the remote directory `dir`.
    Upload {
        dir: String,
        local_paths: Vec<PathBuf>,
    },
    /// Downloads a remote file or directory to `local`.
    Download {
        path: String,
        local: PathBuf,
        is_dir: bool,
    },
}

impl RemoteOp {
    fn busy_label(&self) -> String {
        match self {
            Self::MakeDir { path } => format!("正在新建远程文件夹 {}…", remote_name(path)),
            Self::Rename { from, .. } => format!("正在重命名远程 {}…", remote_name(from)),
            Self::Delete { path } => format!("正在删除远程 {}…", remote_name(path)),
            Self::Copy { from, .. } => format!("正在复制远程 {}…", remote_name(from)),
            Self::Upload { dir, .. } => format!("正在上传文件到 {dir}…"),
            Self::Download { path, .. } => format!("正在下载 {path}…"),
        }
    }
}

/// Explorer-visible effect of a completed remote operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoteChange {
    /// A directory was created.
    MakeDir { dir: String, path: String },
    /// A file or directory was renamed or moved.
    Rename {
        from: String,
        to: String,
        from_parent: String,
        to_parent: String,
        is_dir: bool,
    },
    /// A file or directory was deleted.
    Delete { path: String, parent: String },
    /// A file or directory was copied.
    Copy {
        from: String,
        to: String,
        dest_parent: String,
    },
    /// Local files were uploaded into `dir`.
    Upload { dir: String, count: usize },
    /// A remote file or directory was downloaded locally.
    Download { local: PathBuf, is_dir: bool },
}

/// State of one remote directory inside a connection's tree.
#[derive(Debug, Clone, Default)]
pub(crate) struct RemoteDirState {
    /// Entries returned by `ls -la` (empty while loading or after an error).
    pub(crate) entries: Vec<RemoteEntry>,
    /// Whether a listing request for this directory is queued or running.
    pub(crate) loading: bool,
    /// Whether `entries` holds a completed listing.
    pub(crate) loaded: bool,
    /// Last listing failure for this directory.
    pub(crate) error: Option<String>,
}

/// Persistent lazy-loaded directory tree for one saved SSH connection.
#[derive(Debug, Clone, Default)]
pub(crate) struct RemoteTree {
    /// Whether the connection root is expanded in the explorer.
    pub(crate) expanded: bool,
    /// Remote directories currently expanded under this connection.
    pub(crate) expanded_dirs: BTreeSet<String>,
    /// Cached listings keyed by remote directory path.
    pub(crate) listings: BTreeMap<String, RemoteDirState>,
}

impl RemoteTree {
    /// Rekeys expanded folders and cached listings below `from` to `to`
    /// after a remote rename or move.
    pub(crate) fn rename_prefix(&mut self, from: &str, to: &str) {
        let replace = |path: &str| -> String {
            if path == from {
                to.to_owned()
            } else if let Some(rest) = path
                .strip_prefix(from)
                .and_then(|rest| rest.strip_prefix('/'))
            {
                join_remote_path(to, rest)
            } else {
                path.to_owned()
            }
        };
        self.expanded_dirs = self
            .expanded_dirs
            .iter()
            .map(|path| replace(path))
            .collect();
        let listings = std::mem::take(&mut self.listings);
        for (dir, state) in listings {
            self.listings.insert(replace(&dir), state);
        }
    }

    /// Drops expanded folders and cached listings for `path` and everything
    /// below it after a remote delete.
    pub(crate) fn remove_prefix(&mut self, path: &str) {
        self.expanded_dirs
            .retain(|candidate| !remote_is_within(candidate, path));
        self.listings
            .retain(|candidate, _| !remote_is_within(candidate, path));
    }
}

/// A directory listing waiting for the single background worker.
#[derive(Debug)]
struct PendingList {
    connection_id: u64,
    target: RemoteLocation,
    password: Option<String>,
}

/// A file download waiting for the single background worker.
#[derive(Debug)]
struct PendingFetch {
    target: RemoteLocation,
    password: Option<String>,
}

/// A remote file creation waiting for the single background worker.
#[derive(Debug)]
struct PendingCreate {
    connection_id: u64,
    target: RemoteLocation,
    dir: String,
    password: Option<String>,
}

/// A file-management operation waiting for the single background worker.
#[derive(Debug)]
struct PendingOp {
    connection_id: u64,
    target: RemoteLocation,
    op: RemoteOp,
    change: RemoteChange,
    password: Option<String>,
}

/// State of the SSH connection dialog, saved-connection form and persistent
/// remote explorer trees.
#[derive(Debug)]
pub(crate) struct RemoteState {
    /// Whether the connection dialog window is visible.
    pub(crate) dialog_open: bool,
    /// Connection display name in the form.
    pub(crate) name: String,
    /// Host name, IP address or `~/.ssh/config` alias.
    pub(crate) host: String,
    /// TCP port as text so invalid input can be reported in place.
    pub(crate) port: String,
    /// Login user, or empty to use OpenSSH's default.
    pub(crate) user: String,
    /// Password or key passphrase for this run only unless saved.
    pub(crate) password: String,
    /// Whether `password` should be persisted in `config.json`.
    pub(crate) save_password: bool,
    /// Initial remote directory for the connection (empty means `/`).
    pub(crate) path: String,
    /// Validation or save error shown in the connection dialog.
    pub(crate) error: Option<String>,
    /// Progress text while a background task is running.
    pub(crate) busy: Option<String>,
    /// Focus the host field on the next frame.
    pub(crate) focus_host: bool,
    /// Saved connection currently loaded in the form (`None` for a new one).
    pub(crate) editing_id: Option<u64>,
    /// Saved connection highlighted in the dialog list.
    pub(crate) selected_id: Option<u64>,
    /// Error shown at the top of the remote explorer (for example a failed
    /// file download); cleared by the next successful action.
    pub(crate) explorer_error: Option<String>,
    /// Lazy directory trees keyed by saved connection id.
    pub(crate) trees: BTreeMap<u64, RemoteTree>,
    /// In-memory secrets keyed by `user@host` so open tabs keep saving.
    passwords: Vec<(String, String)>,
    /// Receiver for the single active background listing/download task.
    receiver: Option<Receiver<RemoteTaskOutcome>>,
    /// Monotonically increasing request id.
    request: u64,
    /// Listings waiting to run after the active task finishes.
    pending_lists: VecDeque<PendingList>,
    /// Downloads waiting to run after the active task finishes.
    pending_fetches: VecDeque<PendingFetch>,
    /// Remote file creations waiting to run after the active task finishes.
    pending_creates: VecDeque<PendingCreate>,
    /// File-management operations waiting to run after the active task.
    pending_ops: VecDeque<PendingOp>,
}

impl Default for RemoteState {
    fn default() -> Self {
        Self {
            dialog_open: false,
            name: String::new(),
            host: String::new(),
            port: "22".to_owned(),
            user: String::new(),
            password: String::new(),
            save_password: true,
            path: "/".to_owned(),
            error: None,
            busy: None,
            focus_host: false,
            editing_id: None,
            selected_id: None,
            explorer_error: None,
            trees: BTreeMap::new(),
            passwords: Vec::new(),
            receiver: None,
            request: 0,
            pending_lists: VecDeque::new(),
            pending_fetches: VecDeque::new(),
            pending_creates: VecDeque::new(),
            pending_ops: VecDeque::new(),
        }
    }
}

impl RemoteState {
    /// Opens the dialog on the saved-connection list.
    pub(crate) fn open_dialog(&mut self) {
        self.dialog_open = true;
        self.error = None;
        self.focus_host = self.host.trim().is_empty();
        if self.port.trim().is_empty() {
            self.port = "22".to_owned();
        }
        if self.path.trim().is_empty() {
            self.path = "/".to_owned();
        }
    }

    /// Clears the form for a new connection.
    pub(crate) fn reset_form(&mut self) {
        self.editing_id = None;
        self.selected_id = None;
        self.name.clear();
        self.host.clear();
        self.port = "22".to_owned();
        self.user.clear();
        self.password.clear();
        self.save_password = true;
        self.path = "/".to_owned();
        self.error = None;
        self.focus_host = true;
    }

    /// Loads a saved connection into the form.
    pub(crate) fn load_connection(&mut self, connection: &SshConnection) {
        self.editing_id = Some(connection.id);
        self.selected_id = Some(connection.id);
        self.name = connection.name.clone();
        self.host = connection.host.clone();
        self.port = connection.effective_port().to_string();
        self.user = connection.user.clone();
        self.password = connection.password.clone();
        self.save_password = !connection.password.is_empty();
        self.path = connection.start_path();
        self.focus_host = false;
    }

    /// Replaces the in-memory secrets with the ones saved in `connections`.
    pub(crate) fn load_secrets(&mut self, connections: &[SshConnection]) {
        self.passwords.clear();
        for connection in connections {
            if !connection.password.is_empty() {
                self.set_secret(&connection.host_spec(), Some(&connection.password));
            }
        }
    }

    /// Remembers (or forgets) an in-memory secret for `host_spec`.
    pub(crate) fn set_secret(&mut self, host_spec: &str, password: Option<&str>) {
        self.passwords.retain(|(existing, _)| existing != host_spec);
        if let Some(secret) = password.filter(|secret| !secret.is_empty()) {
            self.passwords
                .push((host_spec.to_owned(), secret.to_owned()));
        }
    }

    /// Returns the in-memory secret when one is known for `target`'s host.
    pub(crate) fn secret_for(&self, target: &RemoteLocation) -> Option<&str> {
        self.secret_for_host(&target.host_spec())
    }

    /// Returns the in-memory secret for an explicit `user@host` specification.
    pub(crate) fn secret_for_host(&self, host_spec: &str) -> Option<&str> {
        self.passwords
            .iter()
            .find(|(existing, secret)| existing == host_spec && !secret.is_empty())
            .map(|(_, secret)| secret.as_str())
    }

    /// Validates the connection form and converts it into a saved connection.
    pub(crate) fn validate_form(&self) -> Result<SshConnection, RemoteError> {
        let dir = self.path.trim();
        let dir = if dir.is_empty() { "/" } else { dir };
        let location = parse_target(&self.host, &self.port, &self.user, dir)?;
        let port = location.effective_port();
        let name = self.name.trim();
        Ok(SshConnection {
            id: self.editing_id.unwrap_or(0),
            name: if name.is_empty() {
                location.host_spec()
            } else {
                name.to_owned()
            },
            host: location.host,
            port,
            user: location.user,
            password: if self.save_password {
                self.password.clone()
            } else {
                String::new()
            },
            path: location.path,
        })
    }

    fn begin_task(&mut self, label: String) -> (u64, mpsc::Sender<RemoteTaskOutcome>) {
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        self.busy = Some(label);
        (request, sender)
    }

    /// Expands a connection root so its initial directory is shown.
    pub(crate) fn expand_connection(&mut self, id: u64, root: &str) {
        let tree = self.trees.entry(id).or_default();
        tree.expanded = true;
        tree.expanded_dirs.insert(root.to_owned());
    }

    /// Toggles a connection root and returns whether it is now expanded.
    pub(crate) fn toggle_connection(&mut self, id: u64, root: &str) -> bool {
        let tree = self.trees.entry(id).or_default();
        tree.expanded = !tree.expanded;
        if tree.expanded {
            tree.expanded_dirs.insert(root.to_owned());
        }
        tree.expanded
    }

    /// Toggles a directory under a connection and returns whether it is now
    /// expanded.
    pub(crate) fn toggle_dir(&mut self, id: u64, path: &str) -> bool {
        let tree = self.trees.entry(id).or_default();
        if tree.expanded_dirs.contains(path) {
            tree.expanded_dirs.remove(path);
            false
        } else {
            tree.expanded_dirs.insert(path.to_owned());
            true
        }
    }

    /// Drops all cached state for a removed connection.
    pub(crate) fn remove_tree(&mut self, id: u64) {
        self.trees.remove(&id);
        self.pending_lists
            .retain(|pending| pending.connection_id != id);
        self.pending_creates
            .retain(|pending| pending.connection_id != id);
        self.pending_ops
            .retain(|pending| pending.connection_id != id);
    }

    /// Whether `path` in connection `id` still needs a listing request.
    pub(crate) fn needs_dir_load(&self, id: u64, path: &str) -> bool {
        match self.trees.get(&id).and_then(|tree| tree.listings.get(path)) {
            Some(state) => !state.loading && !state.loaded,
            None => true,
        }
    }

    fn mark_dir_loading(&mut self, connection_id: u64, path: &str) {
        let state = self
            .trees
            .entry(connection_id)
            .or_default()
            .listings
            .entry(path.to_owned())
            .or_default();
        state.loading = true;
        state.error = None;
    }

    /// Lists `target.path` for a connection, queuing behind the active task.
    pub(crate) fn start_list_target(
        &mut self,
        connection_id: u64,
        target: RemoteLocation,
        password: Option<String>,
    ) {
        self.mark_dir_loading(connection_id, &target.path);
        if self.is_busy() {
            if !self.pending_lists.iter().any(|pending| {
                pending.connection_id == connection_id && pending.target.path == target.path
            }) {
                self.pending_lists.push_back(PendingList {
                    connection_id,
                    target,
                    password,
                });
            }
            return;
        }
        self.spawn_list(connection_id, target, password);
    }

    fn spawn_list(&mut self, connection_id: u64, target: RemoteLocation, password: Option<String>) {
        let label = format!("正在读取 {}…", target.label());
        let (request, sender) = self.begin_task(label);
        std::thread::spawn(move || {
            let result = list_remote(&target, password.as_deref());
            let _ = sender.send(RemoteTaskOutcome::List(RemoteListOutcome {
                request,
                connection_id,
                target,
                result,
            }));
        });
    }

    /// Downloads `target.path` into its cache buffer, queuing behind the
    /// active task. File downloads run before queued directory listings.
    pub(crate) fn start_fetch_target(&mut self, target: RemoteLocation, password: Option<String>) {
        self.explorer_error = None;
        if self.is_busy() {
            self.pending_fetches
                .retain(|pending| pending.target != target);
            self.pending_fetches
                .push_back(PendingFetch { target, password });
            return;
        }
        self.spawn_fetch(target, password);
    }

    fn spawn_fetch(&mut self, target: RemoteLocation, password: Option<String>) {
        let cache = cache_path(&target);
        let label = format!("正在打开 {}…", target.label());
        let (request, sender) = self.begin_task(label);
        std::thread::spawn(move || {
            let result = fetch_remote(&target, &cache, password.as_deref());
            let _ = sender.send(RemoteTaskOutcome::Fetch(RemoteFetchOutcome {
                request,
                target,
                cache,
                result,
            }));
        });
    }

    /// Creates an empty remote file for connection `connection_id`, queuing
    /// behind the active task. Creation runs before background directory lists.
    pub(crate) fn start_create_target(
        &mut self,
        connection_id: u64,
        target: RemoteLocation,
        dir: String,
        password: Option<String>,
    ) {
        self.explorer_error = None;
        if self.is_busy() {
            self.pending_creates
                .retain(|pending| pending.target != target);
            self.pending_creates.push_back(PendingCreate {
                connection_id,
                target,
                dir,
                password,
            });
            return;
        }
        self.spawn_create(connection_id, target, dir, password);
    }

    fn spawn_create(
        &mut self,
        connection_id: u64,
        target: RemoteLocation,
        dir: String,
        password: Option<String>,
    ) {
        let label = format!("正在新建 {}…", target.label());
        let (request, sender) = self.begin_task(label);
        std::thread::spawn(move || {
            let result = create_remote_file(&target, password.as_deref());
            let _ = sender.send(RemoteTaskOutcome::Create(RemoteCreateOutcome {
                request,
                connection_id,
                target,
                dir,
                result,
            }));
        });
    }

    /// Queues a file-management operation for connection `connection_id`,
    /// running it as soon as the single background worker is free.
    pub(crate) fn start_op(
        &mut self,
        connection_id: u64,
        target: RemoteLocation,
        op: RemoteOp,
        change: RemoteChange,
        password: Option<String>,
    ) {
        self.explorer_error = None;
        if self.is_busy() {
            self.pending_ops.push_back(PendingOp {
                connection_id,
                target,
                op,
                change,
                password,
            });
            return;
        }
        self.spawn_op(connection_id, target, op, change, password);
    }

    fn spawn_op(
        &mut self,
        connection_id: u64,
        target: RemoteLocation,
        op: RemoteOp,
        change: RemoteChange,
        password: Option<String>,
    ) {
        let label = op.busy_label();
        let (request, sender) = self.begin_task(label);
        std::thread::spawn(move || {
            let result = execute_remote_op(&target, &op, password.as_deref());
            let _ = sender.send(RemoteTaskOutcome::Op(RemoteOpOutcome {
                request,
                connection_id,
                change,
                result,
            }));
        });
    }

    /// Starts the next queued download, operation or listing when the worker
    /// is free.
    pub(crate) fn resume_pending(&mut self) {
        if self.is_busy() {
            return;
        }
        if let Some(fetch) = self.pending_fetches.pop_front() {
            self.spawn_fetch(fetch.target, fetch.password);
            return;
        }
        if let Some(op) = self.pending_ops.pop_front() {
            self.spawn_op(op.connection_id, op.target, op.op, op.change, op.password);
            return;
        }
        if let Some(create) = self.pending_creates.pop_front() {
            self.spawn_create(
                create.connection_id,
                create.target,
                create.dir,
                create.password,
            );
            return;
        }
        if let Some(list) = self.pending_lists.pop_front() {
            self.spawn_list(list.connection_id, list.target, list.password);
        }
    }

    /// Polls the active background task, returning its outcome once.
    pub(crate) fn poll(&mut self) -> Option<RemoteTaskOutcome> {
        let receiver = self.receiver.as_ref()?;
        match receiver.try_recv() {
            Ok(outcome) if outcome.request() == self.request => {
                self.receiver = None;
                self.busy = None;
                Some(outcome)
            }
            Ok(_) => None,
            Err(TryRecvError::Disconnected) => {
                self.receiver = None;
                self.busy = None;
                self.explorer_error = Some("SSH 工作线程意外终止".to_owned());
                None
            }
            Err(TryRecvError::Empty) => None,
        }
    }

    /// Number of background jobs waiting behind the active task.
    pub(crate) fn queued_jobs(&self) -> usize {
        self.pending_fetches.len()
            + self.pending_ops.len()
            + self.pending_creates.len()
            + self.pending_lists.len()
    }

    /// Whether a background listing or download is still running.
    pub(crate) fn is_busy(&self) -> bool {
        self.receiver.is_some()
    }
}

/// Result delivered by a background SSH task.
#[derive(Debug)]
pub(crate) enum RemoteTaskOutcome {
    /// A remote file was downloaded into its cache buffer.
    Fetch(RemoteFetchOutcome),
    /// A remote directory listing finished.
    List(RemoteListOutcome),
    /// A remote empty file creation finished.
    Create(RemoteCreateOutcome),
    /// A remote file-management operation finished.
    Op(RemoteOpOutcome),
}

impl RemoteTaskOutcome {
    fn request(&self) -> u64 {
        match self {
            Self::Fetch(outcome) => outcome.request,
            Self::List(outcome) => outcome.request,
            Self::Create(outcome) => outcome.request,
            Self::Op(outcome) => outcome.request,
        }
    }
}

/// Result delivered by a background remote file-management operation.
#[derive(Debug)]
pub(crate) struct RemoteOpOutcome {
    /// Request id used to drop stale replies.
    pub(crate) request: u64,
    /// Saved connection that owns the affected tree.
    pub(crate) connection_id: u64,
    /// Explorer-visible effect of the operation.
    pub(crate) change: RemoteChange,
    /// Operation result.
    pub(crate) result: Result<(), RemoteError>,
}

/// Result delivered by the background remote file creation.
#[derive(Debug)]
pub(crate) struct RemoteCreateOutcome {
    /// Request id used to drop stale replies.
    pub(crate) request: u64,
    /// Saved connection that owns the created file.
    pub(crate) connection_id: u64,
    /// Remote file target that was created.
    pub(crate) target: RemoteLocation,
    /// Remote directory that contains the new file.
    pub(crate) dir: String,
    /// File creation result.
    pub(crate) result: Result<(), RemoteError>,
}

/// Result delivered by the background remote fetch.
#[derive(Debug)]
pub(crate) struct RemoteFetchOutcome {
    /// Request id used to drop stale replies.
    pub(crate) request: u64,
    /// Validated remote target.
    pub(crate) target: RemoteLocation,
    /// Local cache file that now holds the downloaded bytes.
    pub(crate) cache: PathBuf,
    /// Download result.
    pub(crate) result: Result<(), RemoteError>,
}

/// Result delivered by the background directory listing.
#[derive(Debug)]
pub(crate) struct RemoteListOutcome {
    /// Request id used to drop stale replies.
    pub(crate) request: u64,
    /// Saved connection that owns the listed directory.
    pub(crate) connection_id: u64,
    /// Directory that was listed (its `path` is the requested directory).
    pub(crate) target: RemoteLocation,
    /// Entries on success, or the listing error.
    pub(crate) result: Result<Vec<RemoteEntry>, RemoteError>,
}

/// Parses and validates the connection dialog fields.
pub(crate) fn parse_target(
    host: &str,
    port: &str,
    user: &str,
    path: &str,
) -> Result<RemoteLocation, RemoteError> {
    let host = host.trim();
    if host.is_empty() {
        return Err(RemoteError::InvalidTarget("请填写主机地址".to_owned()));
    }
    if host.starts_with('-') {
        return Err(RemoteError::InvalidTarget(
            "主机地址不能以 - 开头".to_owned(),
        ));
    }
    if host.contains('@') {
        return Err(RemoteError::InvalidTarget(
            "请在“用户名”栏填写用户名，主机栏只写地址或别名".to_owned(),
        ));
    }
    if host.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err(RemoteError::InvalidTarget(
            "主机地址不能包含空白字符".to_owned(),
        ));
    }

    let port_text = port.trim();
    let port = if port_text.is_empty() {
        22
    } else {
        match port_text.parse::<u16>() {
            Ok(0) | Err(_) => {
                return Err(RemoteError::InvalidTarget(
                    "端口必须是 1–65535 之间的数字".to_owned(),
                ))
            }
            Ok(value) => value,
        }
    };

    let user = user.trim();
    if user
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '@')
    {
        return Err(RemoteError::InvalidTarget(
            "用户名不能包含空白字符或 @".to_owned(),
        ));
    }

    let path = path.trim();
    if path.is_empty() {
        return Err(RemoteError::InvalidTarget(
            "请填写远程文件路径，例如 /etc/nginx/nginx.conf".to_owned(),
        ));
    }
    if path.chars().any(|ch| match ch {
        '"' | '\n' | '\r' | '\0' => true,
        _ => ch.is_control(),
    }) {
        return Err(RemoteError::InvalidTarget(
            "远程路径不能包含引号或控制字符".to_owned(),
        ));
    }

    Ok(RemoteLocation {
        host: host.to_owned(),
        port,
        user: user.to_owned(),
        path: path.to_owned(),
    })
}

/// Tab display name for a remote file, e.g. `nginx.conf [root@host]`.
pub(crate) fn display_name(target: &RemoteLocation) -> String {
    format!("{} [{}]", remote_basename(&target.path), target.host_spec())
}

/// Extracts the file name portion of a remote path.
fn remote_basename(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let name = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("remote.txt");
    sanitize_filename(name)
}

/// Makes a remote file name safe for a local Windows/POSIX file name.
fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            ch if ch.is_control() => '_',
            ch => ch,
        })
        .take(120)
        .collect();
    let cleaned = cleaned.trim_end_matches([' ', '.']).to_owned();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "remote.txt".to_owned()
    } else {
        cleaned
    }
}

/// Deterministic 64-bit FNV-1a hash used to key cache directories without
/// depending on randomised standard-library hashers.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Local cache buffer path for `target`.
pub(crate) fn cache_path(target: &RemoteLocation) -> PathBuf {
    let key = format!(
        "{}@{}:{}|{}",
        target.user,
        target.host,
        target.effective_port(),
        target.path
    );
    let hash = fnv1a64(key.as_bytes());
    remote_cache_dir()
        .join(format!("{hash:016x}"))
        .join(remote_basename(&target.path))
}

/// Builds the `ssh` argument list that opens an SFTP subsystem session.
///
/// One long-lived session is kept per host/user/port/secret combination and
/// reused for listing, downloads and uploads, so a slow password login is
/// paid once instead of on every directory expansion or file operation.
fn ssh_args(target: &RemoteLocation, with_password: bool) -> Vec<String> {
    let mut args = vec!["-q".to_owned(), "-o".to_owned()];
    // Passwords need `BatchMode=no`; keys keep `BatchMode=yes` so a missing
    // key fails fast instead of waiting for terminal input.
    if with_password {
        args.push("BatchMode=no".to_owned());
    } else {
        args.push("BatchMode=yes".to_owned());
    }
    args.extend(["-p".to_owned(), target.effective_port().to_string()]);
    let mut options = vec![
        format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"),
        "StrictHostKeyChecking=accept-new".to_owned(),
        "ServerAliveInterval=15".to_owned(),
        "ServerAliveCountMax=3".to_owned(),
        "LogLevel=ERROR".to_owned(),
    ];
    if with_password {
        // An explicit password uses password / keyboard-interactive auth,
        // never a key passphrase prompt.
        options.push("PreferredAuthentications=password,keyboard-interactive".to_owned());
        options.push("NumberOfPasswordPrompts=1".to_owned());
    }
    for option in options {
        args.push("-o".to_owned());
        args.push(option);
    }
    args.push("-s".to_owned());
    args.push(target.host_spec());
    args.push("sftp".to_owned());
    args
}

/// Keeps the temporary askpass secret file alive and removes it on drop.
struct AskpassFile {
    path: PathBuf,
}

impl Drop for AskpassFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Writes the secret to a private temporary file for the askpass helper.
fn write_askpass_secret(secret: &str) -> std::io::Result<AskpassFile> {
    let counter = ASKPASS_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "ferrite-askpass-{}-{counter}.txt",
        std::process::id()
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    file.write_all(secret.as_bytes())?;
    Ok(AskpassFile { path })
}

/// Configures `cmd` to use this executable as the OpenSSH askpass helper.
fn install_askpass(cmd: &mut Command, secret: &str) -> Result<AskpassFile, RemoteError> {
    let guard = write_askpass_secret(secret).map_err(RemoteError::Io)?;
    let executable = std::env::current_exe().map_err(RemoteError::Io)?;
    cmd.env("SSH_ASKPASS", executable)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env(ASKPASS_ENV, "1")
        .env(ASKPASS_FILE_ENV, &guard.path);
    Ok(guard)
}

// SFTP v3 packet types used by the persistent client.
const FXP_INIT: u8 = 1;
const FXP_VERSION: u8 = 2;
const FXP_OPEN: u8 = 3;
const FXP_CLOSE: u8 = 4;
const FXP_READ: u8 = 5;
const FXP_WRITE: u8 = 6;
const FXP_LSTAT: u8 = 7;
const FXP_OPENDIR: u8 = 11;
const FXP_READDIR: u8 = 12;
const FXP_REMOVE: u8 = 13;
const FXP_MKDIR: u8 = 14;
const FXP_RMDIR: u8 = 15;
const FXP_STAT: u8 = 17;
const FXP_RENAME: u8 = 18;
const FXP_STATUS: u8 = 101;
const FXP_HANDLE: u8 = 102;
const FXP_DATA: u8 = 103;
const FXP_NAME: u8 = 104;
const FXP_ATTRS: u8 = 105;

const SFTP_VERSION: u32 = 3;
const PFLAG_READ: u32 = 0x0000_0001;
const PFLAG_WRITE: u32 = 0x0000_0002;
const PFLAG_CREATE: u32 = 0x0000_0008;
const PFLAG_TRUNCATE: u32 = 0x0000_0010;
const PFLAG_EXCLUDE: u32 = 0x0000_0020;

const STATUS_OK: u32 = 0;
const STATUS_EOF: u32 = 1;
const STATUS_NO_SUCH_FILE: u32 = 2;
const STATUS_PERMISSION_DENIED: u32 = 3;
const STATUS_NO_CONNECTION: u32 = 6;

const MAX_SFTP_PACKET: usize = 64 * 1024 * 1024;
const SFTP_READ_CHUNK: usize = 32 * 1024;

/// Parsed SFTP v3 file attributes (only the fields Ferrite needs).
#[derive(Debug, Clone, Copy, Default)]
struct Attrs {
    size: u64,
    perms: u32,
}

impl Attrs {
    fn is_dir(self) -> bool {
        self.perms & 0o170000 == 0o040000
    }

    fn is_link(self) -> bool {
        self.perms & 0o170000 == 0o120000
    }
}

/// A directory entry decoded from an SFTP `SSH_FXP_NAME` packet.
struct RawEntry {
    name: String,
    is_dir: bool,
    is_link: bool,
    size: u64,
}

/// Bounds-checked reader for big-endian SFTP packet payloads.
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    fn bytes_n(&mut self, len: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(len)
            .filter(|end| *end <= self.data.len())
            .ok_or_else(|| "SFTP 响应数据不完整".to_owned())?;
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let raw = self.bytes_n(4)?;
        Ok(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]))
    }

    fn u64(&mut self) -> Result<u64, String> {
        let raw = self.bytes_n(8)?;
        Ok(u64::from_be_bytes([
            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
        ]))
    }

    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let len = self.u32()? as usize;
        self.bytes_n(len)
    }

    fn string(&mut self) -> Result<String, String> {
        Ok(String::from_utf8_lossy(self.bytes()?).into_owned())
    }

    fn attrs(&mut self) -> Result<Attrs, String> {
        let flags = self.u32()?;
        let mut attrs = Attrs::default();
        // SFTP v3 order: size, uid/gid, permissions, atime/mtime, extended.
        if flags & 0x0000_0001 != 0 {
            attrs.size = self.u64()?;
        }
        if flags & 0x0000_0002 != 0 {
            let _ = self.u32()?;
            let _ = self.u32()?;
        }
        if flags & 0x0000_0004 != 0 {
            attrs.perms = self.u32()?;
        }
        if flags & 0x0000_0008 != 0 {
            let _ = self.u32()?;
            let _ = self.u32()?;
        }
        if flags & 0x8000_0000 != 0 {
            let count = self.u32()?;
            if count > 4096 {
                return Err("SFTP 扩展属性数量异常".to_owned());
            }
            for _ in 0..count {
                let _ = self.bytes()?;
                let _ = self.bytes()?;
            }
        }
        Ok(attrs)
    }
}

/// Decoded `SSH_FXP_STATUS` body.
struct SftpStatus {
    code: u32,
    message: String,
}

fn put_u32(buf: &mut Vec<u8>, value: u32) {
    buf.extend_from_slice(&value.to_be_bytes());
}

fn put_u64(buf: &mut Vec<u8>, value: u64) {
    buf.extend_from_slice(&value.to_be_bytes());
}

fn put_bytes(buf: &mut Vec<u8>, bytes: &[u8]) {
    put_u32(buf, bytes.len() as u32);
    buf.extend_from_slice(bytes);
}

fn parse_status(data: &[u8]) -> Result<SftpStatus, String> {
    let mut cursor = Cursor::at(data, 4);
    let code = cursor.u32()?;
    let message = cursor.string()?;
    Ok(SftpStatus { code, message })
}

fn parse_attrs(data: &[u8]) -> Result<Attrs, String> {
    Cursor::at(data, 4).attrs()
}

fn parse_name_packet(data: &[u8]) -> Result<Vec<RawEntry>, String> {
    let mut cursor = Cursor::at(data, 4);
    let count = cursor.u32()?;
    if count > 200_000 {
        return Err("SFTP 目录条目数量异常".to_owned());
    }
    let mut entries = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let name = cursor.string()?;
        let _long_name = cursor.string()?;
        let attrs = cursor.attrs()?;
        entries.push(RawEntry {
            name,
            is_dir: attrs.is_dir(),
            is_link: attrs.is_link(),
            size: attrs.size,
        });
    }
    Ok(entries)
}

fn status_error(code: u32, message: &str) -> RemoteError {
    let summary = match code {
        STATUS_NO_SUCH_FILE => "远程文件或目录不存在",
        STATUS_PERMISSION_DENIED => "没有权限访问该远程路径",
        4 => "远程服务器拒绝了该操作",
        5 => "SFTP 请求无效",
        STATUS_NO_CONNECTION => "SSH 连接已断开",
        8 => "远程服务器不支持该 SFTP 操作",
        _ => "远程操作失败",
    };
    let message = message.trim();
    let detail = if message.is_empty() {
        summary.to_owned()
    } else {
        format!("{summary}（{message}）")
    };
    RemoteError::Failed {
        status: Some(i32::try_from(code).unwrap_or(-1)),
        detail,
    }
}

fn io_failure(err: std::io::Error) -> RemoteError {
    use std::io::ErrorKind;
    if matches!(
        err.kind(),
        ErrorKind::UnexpectedEof
            | ErrorKind::BrokenPipe
            | ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionReset
    ) {
        RemoteError::Failed {
            status: None,
            detail: "SSH 连接已断开".to_owned(),
        }
    } else {
        RemoteError::Io(err)
    }
}

fn lock_session(session: &Mutex<SftpSession>) -> std::sync::MutexGuard<'_, SftpSession> {
    session
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lock_stderr(buffer: &Arc<Mutex<String>>) -> std::sync::MutexGuard<'_, String> {
    buffer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One persistent `ssh -s sftp` child process speaking SFTP v3 over pipes.
struct SftpSession {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    next_id: u32,
    broken: bool,
    stderr_text: Arc<Mutex<String>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl SftpSession {
    fn connect(target: &RemoteLocation, password: Option<&str>) -> Result<Self, RemoteError> {
        let mut cmd = Command::new("ssh");
        cmd.args(ssh_args(target, password.is_some()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let askpass = match password {
            Some(secret) => Some(install_askpass(&mut cmd, secret)?),
            None => None,
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: GUI builds must not flash a console window.
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                RemoteError::MissingClient
            } else {
                RemoteError::Io(err)
            }
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| RemoteError::Io(std::io::Error::other("SSH 标准输入不可用")))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| RemoteError::Io(std::io::Error::other("SSH 标准输出不可用")))?;
        let stderr_text = Arc::new(Mutex::new(String::new()));
        let stderr_thread = child.stderr.take().map(|pipe| {
            let shared = Arc::clone(&stderr_text);
            thread::spawn(move || {
                let mut reader = BufReader::new(pipe);
                let mut buffer = [0u8; 1024];
                let mut collected = String::new();
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => collected.push_str(&String::from_utf8_lossy(&buffer[..n])),
                    }
                }
                if !collected.is_empty() {
                    lock_stderr(&shared).push_str(&collected);
                }
            })
        });
        let mut session = Self {
            child,
            stdin,
            stdout,
            next_id: 0,
            broken: false,
            stderr_text,
            stderr_thread,
        };
        let mut init_body = Vec::with_capacity(4);
        put_u32(&mut init_body, SFTP_VERSION);
        let init_result = match session.send_packet(FXP_INIT, &init_body) {
            Ok(()) => match session.read_packet() {
                Ok((FXP_VERSION, data)) if data.len() >= 4 => Ok(()),
                Ok(_) => Err(session.protocol_error("远程服务器未返回 SFTP 版本握手")),
                Err(err) => Err(err),
            },
            Err(err) => Err(err),
        };
        // Authentication has finished once the subsystem answers; the secret
        // file no longer needs to exist.
        drop(askpass);
        match init_result {
            Ok(()) => Ok(session),
            Err(err) => {
                session.shutdown();
                let detail = session.stderr_summary();
                if detail.is_empty() {
                    Err(err)
                } else {
                    Err(RemoteError::Failed {
                        status: None,
                        detail,
                    })
                }
            }
        }
    }

    fn stderr_summary(&self) -> String {
        let text = lock_stderr(&self.stderr_text).clone();
        summarize_stderr(&text)
    }

    fn protocol_error(&mut self, message: &str) -> RemoteError {
        self.broken = true;
        RemoteError::Failed {
            status: None,
            detail: format!("SFTP 协议错误：{message}"),
        }
    }

    fn shutdown(&mut self) {
        self.broken = true;
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }

    fn send_packet(&mut self, kind: u8, payload: &[u8]) -> Result<(), RemoteError> {
        if self.broken {
            return Err(RemoteError::Failed {
                status: None,
                detail: "SSH 连接已断开".to_owned(),
            });
        }
        let Some(length) = payload
            .len()
            .checked_add(1)
            .and_then(|len| u32::try_from(len).ok())
        else {
            return Err(RemoteError::Failed {
                status: None,
                detail: "SFTP 请求过大".to_owned(),
            });
        };
        let mut packet = Vec::with_capacity(payload.len() + 5);
        packet.extend_from_slice(&length.to_be_bytes());
        packet.push(kind);
        packet.extend_from_slice(payload);
        if let Err(err) = self
            .stdin
            .write_all(&packet)
            .and_then(|()| self.stdin.flush())
        {
            self.broken = true;
            return Err(io_failure(err));
        }
        Ok(())
    }

    fn read_packet(&mut self) -> Result<(u8, Vec<u8>), RemoteError> {
        if self.broken {
            return Err(RemoteError::Failed {
                status: None,
                detail: "SSH 连接已断开".to_owned(),
            });
        }
        let mut header = [0u8; 4];
        if let Err(err) = self.stdout.read_exact(&mut header) {
            self.broken = true;
            return Err(io_failure(err));
        }
        let length = u32::from_be_bytes(header) as usize;
        if length == 0 || length > MAX_SFTP_PACKET {
            self.broken = true;
            return Err(RemoteError::Failed {
                status: None,
                detail: "SFTP 响应长度无效".to_owned(),
            });
        }
        let mut kind = [0u8; 1];
        if let Err(err) = self.stdout.read_exact(&mut kind) {
            self.broken = true;
            return Err(io_failure(err));
        }
        let mut payload = vec![0u8; length - 1];
        if let Err(err) = self.stdout.read_exact(&mut payload) {
            self.broken = true;
            return Err(io_failure(err));
        }
        Ok((kind[0], payload))
    }

    fn request(&mut self, kind: u8, body: &[u8]) -> Result<(u8, Vec<u8>), RemoteError> {
        let id = self.next_id.wrapping_add(1);
        self.next_id = id;
        let mut payload = Vec::with_capacity(body.len() + 4);
        put_u32(&mut payload, id);
        payload.extend_from_slice(body);
        self.send_packet(kind, &payload)?;
        let (response_kind, data) = self.read_packet()?;
        if data.len() < 4 {
            return Err(self.protocol_error("SFTP 响应缺少请求编号"));
        }
        let response_id = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        if response_id != id {
            return Err(self.protocol_error("SFTP 响应编号与请求不匹配"));
        }
        Ok((response_kind, data))
    }

    fn parse_status_packet(&mut self, data: &[u8]) -> Result<SftpStatus, RemoteError> {
        parse_status(data).map_err(|message| self.protocol_error(&message))
    }

    fn status_to_error(&mut self, status: SftpStatus) -> RemoteError {
        if status.code == STATUS_NO_CONNECTION {
            self.broken = true;
        }
        status_error(status.code, &status.message)
    }

    fn expect_ok(&mut self, data: &[u8]) -> Result<(), RemoteError> {
        let status = self.parse_status_packet(data)?;
        if status.code == STATUS_OK {
            Ok(())
        } else {
            Err(self.status_to_error(status))
        }
    }

    fn expect_handle(&mut self, kind: u8, data: &[u8]) -> Result<Vec<u8>, RemoteError> {
        match kind {
            FXP_HANDLE => {
                let mut cursor = Cursor::at(data, 4);
                cursor
                    .bytes()
                    .map(<[u8]>::to_vec)
                    .map_err(|message| self.protocol_error(&message))
            }
            FXP_STATUS => {
                self.expect_ok(data)?;
                Err(self.protocol_error("服务器返回成功状态但没有提供文件句柄"))
            }
            _ => Err(self.protocol_error(&format!("无效的 SFTP 响应类型 {kind}"))),
        }
    }

    fn open_dir(&mut self, path: &str) -> Result<Vec<u8>, RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, path.as_bytes());
        let (kind, data) = self.request(FXP_OPENDIR, &body)?;
        self.expect_handle(kind, &data)
    }

    fn open_file(&mut self, path: &str, flags: u32) -> Result<Vec<u8>, RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, path.as_bytes());
        put_u32(&mut body, flags);
        put_u32(&mut body, 0); // empty ATTRS for CREATE
        let (kind, data) = self.request(FXP_OPEN, &body)?;
        self.expect_handle(kind, &data)
    }

    fn close_handle(&mut self, handle: &[u8]) -> Result<(), RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, handle);
        let (kind, data) = self.request(FXP_CLOSE, &body)?;
        if kind == FXP_STATUS {
            self.expect_ok(&data)
        } else {
            Err(self.protocol_error("关闭远程文件句柄时收到无效响应"))
        }
    }

    fn readdir(&mut self, handle: &[u8]) -> Result<Option<Vec<RawEntry>>, RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, handle);
        let (kind, data) = self.request(FXP_READDIR, &body)?;
        match kind {
            FXP_NAME => {
                let entries =
                    parse_name_packet(&data).map_err(|message| self.protocol_error(&message))?;
                Ok(Some(entries))
            }
            FXP_STATUS => {
                let status = self.parse_status_packet(&data)?;
                if status.code == STATUS_EOF || status.code == STATUS_OK {
                    Ok(None)
                } else {
                    Err(self.status_to_error(status))
                }
            }
            _ => Err(self.protocol_error(&format!("无效的目录响应类型 {kind}"))),
        }
    }

    fn stat_follow(&mut self, path: &str) -> Result<Option<Attrs>, RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, path.as_bytes());
        let (kind, data) = self.request(FXP_STAT, &body)?;
        match kind {
            FXP_ATTRS => {
                let attrs = parse_attrs(&data).map_err(|message| self.protocol_error(&message))?;
                Ok(Some(attrs))
            }
            FXP_STATUS => {
                let status = self.parse_status_packet(&data)?;
                if status.code == STATUS_NO_SUCH_FILE
                    || status.code == STATUS_PERMISSION_DENIED
                    || status.code == STATUS_OK
                {
                    Ok(None)
                } else {
                    Err(self.status_to_error(status))
                }
            }
            _ => Err(self.protocol_error(&format!("无效的属性响应类型 {kind}"))),
        }
    }

    fn list_dir(&mut self, path: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
        let handle = self.open_dir(path)?;
        let mut raw = Vec::new();
        let mut outcome = Ok(());
        loop {
            match self.readdir(&handle) {
                Ok(Some(entries)) => raw.extend(entries),
                Ok(None) => break,
                Err(err) => {
                    outcome = Err(err);
                    break;
                }
            }
        }
        if outcome.is_ok() && !self.broken {
            if let Err(err) = self.close_handle(&handle) {
                outcome = Err(err);
            }
        }
        outcome?;

        let mut entries = Vec::with_capacity(raw.len());
        for item in raw {
            if item.name.is_empty()
                || item.name == "."
                || item.name == ".."
                || item.name.chars().any(char::is_control)
            {
                continue;
            }
            let mut is_dir = item.is_dir;
            let mut size = item.size;
            if item.is_link {
                let child = join_remote_path(path, &item.name);
                if let Some(attrs) = self.stat_follow(&child)? {
                    is_dir = attrs.is_dir();
                    if is_dir {
                        size = 0;
                    }
                }
            }
            entries.push(RemoteEntry {
                name: item.name,
                is_dir,
                is_link: item.is_link,
                size,
            });
        }
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(entries)
    }

    fn download_to(&mut self, remote_path: &str, part: &Path) -> Result<(), RemoteError> {
        let handle = self.open_file(remote_path, PFLAG_READ)?;
        let mut file = match File::create(part) {
            Ok(file) => file,
            Err(err) => {
                if !self.broken {
                    let _ = self.close_handle(&handle);
                }
                return Err(RemoteError::Io(err));
            }
        };
        let mut offset = 0u64;
        let mut outcome = Ok(());
        loop {
            let mut body = Vec::new();
            put_bytes(&mut body, &handle);
            put_u64(&mut body, offset);
            put_u32(&mut body, SFTP_READ_CHUNK as u32);
            let response = match self.request(FXP_READ, &body) {
                Ok(response) => response,
                Err(err) => {
                    outcome = Err(err);
                    break;
                }
            };
            match response {
                (FXP_DATA, data) => {
                    let mut cursor = Cursor::at(&data, 4);
                    let chunk = match cursor.bytes() {
                        Ok(chunk) => chunk,
                        Err(message) => {
                            outcome = Err(self.protocol_error(&message));
                            break;
                        }
                    };
                    if chunk.is_empty() {
                        break;
                    }
                    if let Err(err) = file.write_all(chunk) {
                        outcome = Err(RemoteError::Io(err));
                        break;
                    }
                    offset += chunk.len() as u64;
                }
                (FXP_STATUS, data) => match self.parse_status_packet(&data) {
                    Ok(status) if status.code == STATUS_EOF || status.code == STATUS_OK => break,
                    Ok(status) => {
                        outcome = Err(self.status_to_error(status));
                        break;
                    }
                    Err(err) => {
                        outcome = Err(err);
                        break;
                    }
                },
                (kind, _) => {
                    outcome = Err(self.protocol_error(&format!("无效的读取响应类型 {kind}")));
                    break;
                }
            }
        }
        if outcome.is_ok() {
            if let Err(err) = file.flush() {
                outcome = Err(RemoteError::Io(err));
            }
        }
        drop(file);
        if !self.broken {
            if let Err(err) = self.close_handle(&handle) {
                if outcome.is_ok() {
                    outcome = Err(err);
                }
            }
        }
        outcome
    }

    fn upload_file(&mut self, remote_path: &str, local: &Path) -> Result<(), RemoteError> {
        let handle = self.open_file(remote_path, PFLAG_WRITE | PFLAG_CREATE | PFLAG_TRUNCATE)?;
        let mut file = match File::open(local) {
            Ok(file) => file,
            Err(err) => {
                if !self.broken {
                    let _ = self.close_handle(&handle);
                }
                return Err(RemoteError::Io(err));
            }
        };
        let mut offset = 0u64;
        let mut outcome = Ok(());
        let mut buffer = vec![0u8; SFTP_READ_CHUNK];
        loop {
            let read = match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(err) => {
                    outcome = Err(RemoteError::Io(err));
                    break;
                }
            };
            let mut body = Vec::with_capacity(buffer.len() + 16);
            put_bytes(&mut body, &handle);
            put_u64(&mut body, offset);
            put_bytes(&mut body, &buffer[..read]);
            match self.request(FXP_WRITE, &body) {
                Ok((FXP_STATUS, data)) => {
                    if let Err(err) = self.expect_ok(&data) {
                        outcome = Err(err);
                        break;
                    }
                    offset += read as u64;
                }
                Ok((kind, _)) => {
                    outcome = Err(self.protocol_error(&format!("无效的写入响应类型 {kind}")));
                    break;
                }
                Err(err) => {
                    outcome = Err(err);
                    break;
                }
            }
        }
        if !self.broken {
            if let Err(err) = self.close_handle(&handle) {
                if outcome.is_ok() {
                    outcome = Err(err);
                }
            }
        }
        outcome
    }

    fn create_file(&mut self, remote_path: &str) -> Result<(), RemoteError> {
        if self.stat_follow(remote_path)?.is_some() {
            return Err(RemoteError::Failed {
                status: None,
                detail: "远程文件已存在".to_owned(),
            });
        }
        let handle = self.open_file(remote_path, PFLAG_WRITE | PFLAG_CREATE | PFLAG_EXCLUDE)?;
        self.close_handle(&handle)
    }

    fn lstat(&mut self, path: &str) -> Result<Option<Attrs>, RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, path.as_bytes());
        let (kind, data) = self.request(FXP_LSTAT, &body)?;
        match kind {
            FXP_ATTRS => {
                let attrs = parse_attrs(&data).map_err(|message| self.protocol_error(&message))?;
                Ok(Some(attrs))
            }
            FXP_STATUS => {
                let status = self.parse_status_packet(&data)?;
                if status.code == STATUS_NO_SUCH_FILE || status.code == STATUS_OK {
                    Ok(None)
                } else {
                    Err(self.status_to_error(status))
                }
            }
            _ => Err(self.protocol_error(&format!("无效的属性响应类型 {kind}"))),
        }
    }

    fn make_dir(&mut self, path: &str) -> Result<(), RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, path.as_bytes());
        put_u32(&mut body, 0); // empty ATTRS: server default permissions
        let (kind, data) = self.request(FXP_MKDIR, &body)?;
        match kind {
            FXP_STATUS => self.expect_ok(&data),
            _ => Err(self.protocol_error(&format!("无效的创建目录响应类型 {kind}"))),
        }
    }

    fn simple_path_request(&mut self, kind: u8, path: &str) -> Result<(), RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, path.as_bytes());
        let (response_kind, data) = self.request(kind, &body)?;
        match response_kind {
            FXP_STATUS => self.expect_ok(&data),
            _ => Err(self.protocol_error(&format!("无效的 SFTP 响应类型 {response_kind}"))),
        }
    }

    fn rename_path(&mut self, from: &str, to: &str) -> Result<(), RemoteError> {
        let mut body = Vec::new();
        put_bytes(&mut body, from.as_bytes());
        put_bytes(&mut body, to.as_bytes());
        let (kind, data) = self.request(FXP_RENAME, &body)?;
        match kind {
            FXP_STATUS => self.expect_ok(&data),
            _ => Err(self.protocol_error(&format!("无效的重命名响应类型 {kind}"))),
        }
    }

    /// Moves `temp` over `target`, keeping the previous target intact when the
    /// server refuses to overwrite an existing path on SFTP v3 rename.
    fn replace_remote_file(&mut self, temp: &str, target: &str) -> Result<(), RemoteError> {
        match self.rename_path(temp, target) {
            Ok(()) => Ok(()),
            Err(first_error) => {
                let had_target = match self.lstat(target) {
                    Ok(Some(_)) => true,
                    Ok(None) => false,
                    Err(_) => {
                        let _ = self.delete_path(temp);
                        return Err(first_error);
                    }
                };
                if !had_target {
                    let _ = self.delete_path(temp);
                    return Err(first_error);
                }
                let backup = remote_upload_temp_path(target, "backup");
                self.rename_path(target, &backup).inspect_err(|_| {
                    let _ = self.delete_path(temp);
                })?;
                match self.rename_path(temp, target) {
                    Ok(()) => {
                        let _ = self.delete_path(&backup);
                        Ok(())
                    }
                    Err(err) => {
                        let _ = self.rename_path(&backup, target);
                        let _ = self.delete_path(temp);
                        Err(err)
                    }
                }
            }
        }
    }

    fn delete_path(&mut self, path: &str) -> Result<(), RemoteError> {
        let Some(attrs) = self.lstat(path)? else {
            return Err(RemoteError::Failed {
                status: None,
                detail: format!("远程路径不存在：{path}"),
            });
        };
        if attrs.is_dir() && !attrs.is_link() {
            let entries = self.list_dir(path)?;
            for entry in entries {
                let child = join_remote_path(path, &entry.name);
                self.delete_path(&child)?;
            }
            self.simple_path_request(FXP_RMDIR, path)
        } else {
            self.simple_path_request(FXP_REMOVE, path)
        }
    }

    fn copy_path(&mut self, from: &str, to: &str) -> Result<(), RemoteError> {
        let Some(attrs) = self.lstat(from)? else {
            return Err(RemoteError::Failed {
                status: None,
                detail: format!("远程路径不存在：{from}"),
            });
        };
        if attrs.is_link() {
            return Err(RemoteError::Failed {
                status: None,
                detail: format!("暂不支持复制符号链接：{}", remote_name(from)),
            });
        }
        if attrs.is_dir() {
            self.make_dir(to)?;
            let mut outcome = Ok(());
            match self.list_dir(from) {
                Ok(entries) => {
                    for entry in entries {
                        let child_from = join_remote_path(from, &entry.name);
                        let child_to = join_remote_path(to, &entry.name);
                        if let Err(err) = self.copy_path(&child_from, &child_to) {
                            outcome = Err(err);
                            break;
                        }
                    }
                }
                Err(err) => outcome = Err(err),
            }
            if outcome.is_err() && !self.broken {
                let _ = self.delete_path(to);
            }
            outcome
        } else {
            let result = self.copy_file(from, to);
            if result.is_err() && !self.broken {
                let _ = self.simple_path_request(FXP_REMOVE, to);
            }
            result
        }
    }

    fn copy_file(&mut self, src: &str, dst: &str) -> Result<(), RemoteError> {
        let read_handle = self.open_file(src, PFLAG_READ)?;
        let write_handle = match self.open_file(dst, PFLAG_WRITE | PFLAG_CREATE | PFLAG_EXCLUDE) {
            Ok(handle) => handle,
            Err(err) => {
                if !self.broken {
                    let _ = self.close_handle(&read_handle);
                }
                return Err(err);
            }
        };
        let mut offset = 0u64;
        let mut outcome = Ok(());
        loop {
            let mut read_body = Vec::new();
            put_bytes(&mut read_body, &read_handle);
            put_u64(&mut read_body, offset);
            put_u32(&mut read_body, SFTP_READ_CHUNK as u32);
            let response = match self.request(FXP_READ, &read_body) {
                Ok(response) => response,
                Err(err) => {
                    outcome = Err(err);
                    break;
                }
            };
            match response {
                (FXP_DATA, data) => {
                    let mut cursor = Cursor::at(&data, 4);
                    let chunk = match cursor.bytes() {
                        Ok(chunk) => chunk,
                        Err(message) => {
                            outcome = Err(self.protocol_error(&message));
                            break;
                        }
                    };
                    if chunk.is_empty() {
                        break;
                    }
                    let mut write_body = Vec::with_capacity(chunk.len() + 16);
                    put_bytes(&mut write_body, &write_handle);
                    put_u64(&mut write_body, offset);
                    put_bytes(&mut write_body, chunk);
                    match self.request(FXP_WRITE, &write_body) {
                        Ok((FXP_STATUS, data)) => {
                            if let Err(err) = self.expect_ok(&data) {
                                outcome = Err(err);
                                break;
                            }
                            offset += chunk.len() as u64;
                        }
                        Ok((kind, _)) => {
                            outcome =
                                Err(self.protocol_error(&format!("无效的写入响应类型 {kind}")));
                            break;
                        }
                        Err(err) => {
                            outcome = Err(err);
                            break;
                        }
                    }
                }
                (FXP_STATUS, data) => match self.parse_status_packet(&data) {
                    Ok(status) if status.code == STATUS_EOF || status.code == STATUS_OK => break,
                    Ok(status) => {
                        outcome = Err(self.status_to_error(status));
                        break;
                    }
                    Err(err) => {
                        outcome = Err(err);
                        break;
                    }
                },
                (kind, _) => {
                    outcome = Err(self.protocol_error(&format!("无效的读取响应类型 {kind}")));
                    break;
                }
            }
        }
        if !self.broken {
            if let Err(err) = self.close_handle(&write_handle) {
                if outcome.is_ok() {
                    outcome = Err(err);
                }
            }
            if let Err(err) = self.close_handle(&read_handle) {
                if outcome.is_ok() {
                    outcome = Err(err);
                }
            }
        }
        outcome
    }

    fn upload_tree(&mut self, local: &Path, remote: &str) -> Result<(), RemoteError> {
        let meta = fs::symlink_metadata(local).map_err(RemoteError::Io)?;
        if meta.file_type().is_symlink() {
            return Err(RemoteError::Failed {
                status: None,
                detail: format!("暂不支持上传符号链接：{}", local.display()),
            });
        }
        if meta.is_dir() {
            self.make_dir(remote)?;
            let result = (|| -> Result<(), RemoteError> {
                for entry in fs::read_dir(local).map_err(RemoteError::Io)? {
                    let entry = entry.map_err(RemoteError::Io)?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let child_remote = join_remote_path(remote, &name);
                    self.upload_tree(&entry.path(), &child_remote)?;
                }
                Ok(())
            })();
            if result.is_err() && !self.broken {
                let _ = self.delete_path(remote);
            }
            result
        } else {
            self.upload_file(remote, local)
        }
    }

    fn download_tree(&mut self, remote: &str, local: &Path) -> Result<(), RemoteError> {
        let Some(attrs) = self.lstat(remote)? else {
            return Err(RemoteError::Failed {
                status: None,
                detail: format!("远程路径不存在：{remote}"),
            });
        };
        if attrs.is_link() {
            // Skip symbolic links so recursive downloads never follow cycles.
            return Ok(());
        }
        if attrs.is_dir() {
            fs::create_dir_all(local).map_err(RemoteError::Io)?;
            for entry in self.list_dir(remote)? {
                let child_remote = join_remote_path(remote, &entry.name);
                let child_local = local.join(&entry.name);
                self.download_tree(&child_remote, &child_local)?;
            }
            Ok(())
        } else {
            if let Some(parent) = local.parent() {
                fs::create_dir_all(parent).map_err(RemoteError::Io)?;
            }
            let part = part_path(local);
            let _ = fs::remove_file(&part);
            if let Err(err) = self.download_to(remote, &part) {
                let _ = fs::remove_file(&part);
                return Err(err);
            }
            replace_local_file(&part, local)
        }
    }
}

/// Atomically moves a completed temporary download over `local`.
///
/// The temporary file is removed if the rename fails, and an existing
/// destination is left untouched rather than deleted first.
fn replace_local_file(part: &Path, local: &Path) -> Result<(), RemoteError> {
    if let Err(err) = fs::rename(part, local) {
        let _ = fs::remove_file(part);
        return Err(RemoteError::Io(err));
    }
    Ok(())
}

/// Runs one queued remote file-management operation on the pooled session.
fn execute_remote_op(
    target: &RemoteLocation,
    op: &RemoteOp,
    password: Option<&str>,
) -> Result<(), RemoteError> {
    match op {
        RemoteOp::MakeDir { path } => with_session(target, password, |session| {
            if session.lstat(path)?.is_some() {
                return Err(RemoteError::Failed {
                    status: None,
                    detail: format!("远程已存在同名文件或文件夹：{}", remote_name(path)),
                });
            }
            session.make_dir(path)
        }),
        RemoteOp::Rename { from, to } => with_session(target, password, |session| {
            if from == to {
                return Err(RemoteError::Failed {
                    status: None,
                    detail: "源路径与目标路径相同".to_owned(),
                });
            }
            if session.lstat(to)?.is_some() {
                return Err(RemoteError::Failed {
                    status: None,
                    detail: "目标位置已存在同名文件或文件夹".to_owned(),
                });
            }
            session.rename_path(from, to)
        }),
        RemoteOp::Delete { path } => {
            with_session(target, password, |session| session.delete_path(path))
        }
        RemoteOp::Copy { from, to } => with_session(target, password, |session| {
            if session.lstat(to)?.is_some() {
                return Err(RemoteError::Failed {
                    status: None,
                    detail: "目标位置已存在同名文件或文件夹".to_owned(),
                });
            }
            let Some(source_attrs) = session.lstat(from)? else {
                return Err(RemoteError::Failed {
                    status: None,
                    detail: format!("远程路径不存在：{from}"),
                });
            };
            if source_attrs.is_dir() && to != from && remote_is_within(to, from) {
                return Err(RemoteError::Failed {
                    status: None,
                    detail: "不能把远程文件夹复制到它自身内部".to_owned(),
                });
            }
            session.copy_path(from, to)
        }),
        RemoteOp::Upload { dir, local_paths } => with_session(target, password, |session| {
            for local in local_paths {
                let Some(name) = local
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .filter(|name| !name.is_empty())
                else {
                    return Err(RemoteError::InvalidTarget(format!(
                        "无效的本地文件名：{}",
                        local.display()
                    )));
                };
                let remote_path = join_remote_path(dir, &name);
                if session.lstat(&remote_path)?.is_some() {
                    return Err(RemoteError::Failed {
                        status: None,
                        detail: format!("远程已存在同名文件或文件夹：{name}"),
                    });
                }
                if local.is_dir() {
                    session.upload_tree(local, &remote_path)?;
                } else {
                    session.upload_file(&remote_path, local)?;
                }
            }
            Ok(())
        }),
        RemoteOp::Download {
            path,
            local,
            is_dir,
        } => with_session(target, password, |session| {
            if *is_dir {
                if local.exists() {
                    return Err(RemoteError::Failed {
                        status: None,
                        detail: format!("本地目标已存在：{}", local.display()),
                    });
                }
                session.download_tree(path, local)
            } else {
                if let Some(parent) = local.parent() {
                    fs::create_dir_all(parent).map_err(RemoteError::Io)?;
                }
                let part = part_path(local);
                let _ = fs::remove_file(&part);
                if let Err(err) = session.download_to(path, &part) {
                    let _ = fs::remove_file(&part);
                    return Err(err);
                }
                replace_local_file(&part, local)
            }
        }),
    }
}

type SessionHandle = Arc<Mutex<SftpSession>>;

/// Long-lived SFTP sessions keyed by `user@host:port` plus a hash of the
/// secret, so editing a password opens a fresh authenticated session.
static SESSIONS: OnceLock<Mutex<HashMap<String, SessionHandle>>> = OnceLock::new();

fn session_map() -> &'static Mutex<HashMap<String, SessionHandle>> {
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn session_key(target: &RemoteLocation, password: Option<&str>) -> String {
    let secret = password.map_or(0, |secret| fnv1a64(secret.as_bytes()));
    format!(
        "{}@{}:{}#{secret:016x}",
        target.user,
        target.host,
        target.effective_port()
    )
}

fn acquire_session(
    key: &str,
    target: &RemoteLocation,
    password: Option<&str>,
) -> Result<SessionHandle, RemoteError> {
    {
        let map = session_map().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(handle) = map.get(key) {
            return Ok(Arc::clone(handle));
        }
    }
    let session = SftpSession::connect(target, password)?;
    let handle = Arc::new(Mutex::new(session));
    let mut map = session_map().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = map.get(key) {
        let existing = Arc::clone(existing);
        drop(map);
        lock_session(&handle).shutdown();
        return Ok(existing);
    }
    map.insert(key.to_owned(), Arc::clone(&handle));
    Ok(handle)
}

fn invalidate_session(key: &str, handle: &SessionHandle) {
    {
        let mut map = session_map().lock().unwrap_or_else(|e| e.into_inner());
        let same = map
            .get(key)
            .is_some_and(|existing| Arc::ptr_eq(existing, handle));
        if same {
            map.remove(key);
        }
    }
    lock_session(handle).shutdown();
}

/// Closes every persistent SSH/SFTP child process.
pub(crate) fn close_all_sessions() {
    let handles: Vec<SessionHandle> = {
        let mut map = session_map().lock().unwrap_or_else(|e| e.into_inner());
        map.drain().map(|(_, handle)| handle).collect()
    };
    for handle in handles {
        lock_session(&handle).shutdown();
    }
}

/// Runs `operation` on the pooled session for `target`, transparently
/// reconnecting once if an idle connection was closed by the server.
fn with_session<T>(
    target: &RemoteLocation,
    password: Option<&str>,
    mut operation: impl FnMut(&mut SftpSession) -> Result<T, RemoteError>,
) -> Result<T, RemoteError> {
    let key = session_key(target, password);
    let mut refreshed = false;
    loop {
        let handle = acquire_session(&key, target, password)?;
        let (result, broken) = {
            let mut session = lock_session(&handle);
            let result = operation(&mut session);
            (result, session.broken)
        };
        if !broken {
            return result;
        }
        invalidate_session(&key, &handle);
        if refreshed {
            return result;
        }
        refreshed = true;
    }
}

/// Lists `target.path` on the server.
pub(crate) fn list_remote(
    target: &RemoteLocation,
    password: Option<&str>,
) -> Result<Vec<RemoteEntry>, RemoteError> {
    with_session(target, password, |session| session.list_dir(&target.path))
}

/// Creates a new empty remote file at `target.path`.
pub(crate) fn create_remote_file(
    target: &RemoteLocation,
    password: Option<&str>,
) -> Result<(), RemoteError> {
    with_session(target, password, |session| {
        session.create_file(&target.path)
    })
}

/// Joins a listed directory and an entry name into a remote path.
pub(crate) fn join_remote_path(dir: &str, name: &str) -> String {
    let dir = dir.trim();
    if dir.is_empty() || dir == "/" {
        return format!("/{name}");
    }
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Returns the final path component of a remote path.
pub(crate) fn remote_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/";
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

/// Returns the parent directory of a remote path (`/` for top-level entries).
pub(crate) fn remote_parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_owned();
    }
    match trimmed.rfind('/') {
        Some(0) => "/".to_owned(),
        Some(index) => trimmed[..index].to_owned(),
        None => ".".to_owned(),
    }
}

/// Returns whether `path` is `ancestor` itself or lies inside it.
pub(crate) fn remote_is_within(path: &str, ancestor: &str) -> bool {
    if path == ancestor {
        return true;
    }
    if ancestor == "/" {
        return path.starts_with('/');
    }
    path.strip_prefix(ancestor)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Formats a byte count for the directory browser's size column.
pub(crate) fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else if bytes < GB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    }
}

/// Collapses `ssh` stderr into a concise message for the dialog.
fn summarize_stderr(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("Warning:"))
        .collect();
    lines.join("\n")
}

/// Path used while downloading, renamed into place on success.
fn part_path(cache: &Path) -> PathBuf {
    let mut raw = cache.as_os_str().to_os_string();
    raw.push(".part");
    PathBuf::from(raw)
}

/// Downloads `target.path` into its local cache buffer.
pub(crate) fn fetch_remote(
    target: &RemoteLocation,
    cache: &Path,
    password: Option<&str>,
) -> Result<(), RemoteError> {
    let parent = cache
        .parent()
        .ok_or_else(|| RemoteError::InvalidTarget("无法确定远程缓存目录".to_owned()))?;
    fs::create_dir_all(parent).map_err(RemoteError::Io)?;
    let part = part_path(cache);
    let _ = fs::remove_file(&part);
    if let Err(err) = with_session(target, password, |session| {
        session.download_to(&target.path, &part)
    }) {
        let _ = fs::remove_file(&part);
        return Err(err);
    }
    if part.is_file() {
        replace_local_file(&part, cache)?;
        Ok(())
    } else {
        let _ = fs::remove_file(&part);
        Err(RemoteError::Failed {
            status: None,
            detail: "SSH 会话未生成下载文件".to_owned(),
        })
    }
}

/// Uploads the local cache buffer over `target.path` on the server.
pub(crate) fn upload_remote(
    target: &RemoteLocation,
    cache: &Path,
    password: Option<&str>,
) -> Result<(), RemoteError> {
    if !cache.is_file() {
        return Err(RemoteError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "本地缓存文件不存在",
        )));
    }
    with_session(target, password, |session| {
        // Upload beside the destination under a temporary name first so an
        // interrupted transfer never truncates the existing remote file.
        let temp = remote_upload_temp_path(&target.path, "upload");
        if let Err(err) = session.upload_file(&temp, cache) {
            if !session.broken {
                let _ = session.delete_path(&temp);
            }
            return Err(err);
        }
        session.replace_remote_file(&temp, &target.path)
    })
}

/// Sibling temporary path used for atomic remote uploads and backups.
fn remote_upload_temp_path(target: &str, tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let name = format!(
        ".{}.ferrite-{tag}-{}-{nanos}.tmp",
        remote_name(target),
        std::process::id()
    );
    join_remote_path(&remote_parent(target), &name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> RemoteLocation {
        RemoteLocation {
            host: "192.168.0.140".to_owned(),
            port: 22,
            user: "root".to_owned(),
            path: "/etc/nginx/nginx.conf".to_owned(),
        }
    }

    #[test]
    fn parse_target_trims_fields_and_defaults_port() {
        let target = parse_target("  example.com ", " ", " deploy ", " /srv/app.conf ").unwrap();
        assert_eq!(target.host, "example.com");
        assert_eq!(target.port, 22);
        assert_eq!(target.user, "deploy");
        assert_eq!(target.path, "/srv/app.conf");
        assert_eq!(target.host_spec(), "deploy@example.com");
        assert_eq!(target.label(), "deploy@example.com:/srv/app.conf");

        let no_user = parse_target("my-alias", "2222", "", "notes.md").unwrap();
        assert_eq!(no_user.host_spec(), "my-alias");
        assert_eq!(no_user.effective_port(), 2222);
    }

    #[test]
    fn parse_target_rejects_unsafe_input() {
        assert!(parse_target("", "22", "", "/a").is_err());
        assert!(parse_target("-oProxyCommand=x", "22", "", "/a").is_err());
        assert!(parse_target("root@host", "22", "", "/a").is_err());
        assert!(parse_target("bad host", "22", "", "/a").is_err());
        assert!(parse_target("host", "0", "", "/a").is_err());
        assert!(parse_target("host", "70000", "", "/a").is_err());
        assert!(parse_target("host", "abc", "", "/a").is_err());
        assert!(parse_target("host", "22", "bad user", "/a").is_err());
        assert!(parse_target("host", "22", "", "   ").is_err());
        assert!(parse_target("host", "22", "", "/tmp/\"x").is_err());
        assert!(parse_target("host", "22", "", "/tmp/a\nrm -rf /").is_err());
    }

    #[test]
    fn ssh_arguments_keep_options_before_destination() {
        let target = sample();
        let key_args = ssh_args(&target, false);
        assert_eq!(key_args[0], "-q");
        assert!(key_args
            .windows(2)
            .any(|pair| pair == ["-o", "BatchMode=yes"]));
        assert!(!key_args.iter().any(|arg| arg == "BatchMode=no"));
        assert!(key_args.windows(2).any(|pair| pair == ["-p", "22"]));
        let sub_index = key_args.iter().position(|arg| arg == "-s").unwrap();
        assert_eq!(key_args[sub_index + 1], "root@192.168.0.140");
        assert_eq!(key_args[sub_index + 2], "sftp");
        assert_eq!(key_args.len(), sub_index + 3);

        let password_args = ssh_args(&target, true);
        assert!(!password_args.iter().any(|arg| arg == "BatchMode=yes"));
        assert!(password_args
            .windows(2)
            .any(|pair| pair == ["-o", "BatchMode=no"]));
        assert!(password_args.windows(2).any(|pair| pair
            == [
                "-o",
                "PreferredAuthentications=password,keyboard-interactive"
            ]));
        assert!(password_args
            .windows(2)
            .any(|pair| pair == ["-o", "NumberOfPasswordPrompts=1"]));
        let sub_index = password_args.iter().position(|arg| arg == "-s").unwrap();
        assert_eq!(password_args[sub_index + 2], "sftp");
    }

    #[test]
    fn parses_name_packet_with_binary_handles_and_attrs() {
        let mut packet = Vec::new();
        put_u32(&mut packet, 99); // request id
        put_u32(&mut packet, 4);
        // "." (dir)
        put_bytes(&mut packet, b".");
        put_bytes(&mut packet, b"drwxr-xr-x");
        put_u32(&mut packet, 0x0000_000F);
        put_u64(&mut packet, 4096);
        put_u32(&mut packet, 0);
        put_u32(&mut packet, 0);
        put_u32(&mut packet, 0o040755);
        put_u32(&mut packet, 1);
        put_u32(&mut packet, 2);
        // "sub" (dir)
        put_bytes(&mut packet, b"sub");
        put_bytes(&mut packet, b"drwxr-xr-x");
        put_u32(&mut packet, 0x0000_000F);
        put_u64(&mut packet, 4096);
        put_u32(&mut packet, 0);
        put_u32(&mut packet, 0);
        put_u32(&mut packet, 0o040755);
        put_u32(&mut packet, 1);
        put_u32(&mut packet, 2);
        // "中文 测试.txt" (file)
        put_bytes(&mut packet, "中文 测试.txt".as_bytes());
        put_bytes(&mut packet, b"-rw-r--r--");
        put_u32(&mut packet, 0x0000_000F);
        put_u64(&mut packet, 1234);
        put_u32(&mut packet, 0);
        put_u32(&mut packet, 0);
        put_u32(&mut packet, 0o100644);
        put_u32(&mut packet, 1);
        put_u32(&mut packet, 2);
        // "etc" (symlink)
        put_bytes(&mut packet, b"etc");
        put_bytes(&mut packet, b"lrwxrwxrwx");
        put_u32(&mut packet, 0x0000_0004);
        put_u32(&mut packet, 0o120777);

        let entries = parse_name_packet(&packet).unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].name, ".");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].name, "sub");
        assert!(entries[1].is_dir);
        assert_eq!(entries[2].name, "中文 测试.txt");
        assert!(!entries[2].is_dir);
        assert_eq!(entries[2].size, 1234);
        assert_eq!(entries[3].name, "etc");
        assert!(entries[3].is_link);
        assert!(!entries[3].is_dir);
    }

    #[test]
    fn sftp_cursor_rejects_truncated_and_bad_packets() {
        let empty = Vec::new();
        assert!(parse_status(&empty).is_err());
        let mut short = Vec::new();
        put_u32(&mut short, 1); // request id
        put_u32(&mut short, 0); // status code
        put_u32(&mut short, 5); // claims a 5-byte message, none follows
        assert!(parse_status(&short).is_err());

        let mut name_packet = Vec::new();
        put_u32(&mut name_packet, 1);
        put_u32(&mut name_packet, 0xFFFF_FFFF); // absurd count
        assert!(parse_name_packet(&name_packet).is_err());

        let mut attrs = Vec::new();
        put_u32(&mut attrs, 1);
        put_u32(&mut attrs, 0x0000_0001); // size flag but no u64 follows
        assert!(parse_attrs(&attrs).is_err());
    }

    #[test]
    fn session_key_changes_with_password_and_port() {
        let target = sample();
        let plain = session_key(&target, Some("pw"));
        assert_eq!(plain, session_key(&target, Some("pw")));
        assert_ne!(plain, session_key(&target, Some("other")));
        assert_ne!(session_key(&target, None), plain);
        let mut other_port = target.clone();
        other_port.port = 2222;
        assert_ne!(session_key(&other_port, Some("pw")), plain);
    }

    #[test]
    fn cache_path_is_stable_keyed_by_target_and_sanitized() {
        let target = sample();
        let first = cache_path(&target);
        assert_eq!(first, cache_path(&target));
        assert_eq!(first.file_name().unwrap(), "nginx.conf");
        let mut other = target.clone();
        other.host = "other.example.com".to_owned();
        assert_ne!(cache_path(&other), first);

        let weird = RemoteLocation {
            path: "/var/tmp/a<b>:c?.txt".to_owned(),
            ..sample()
        };
        assert_eq!(
            cache_path(&weird).file_name().unwrap().to_string_lossy(),
            "a_b__c_.txt"
        );
        let dir = RemoteLocation {
            path: "/".to_owned(),
            ..sample()
        };
        assert_eq!(
            cache_path(&dir).file_name().unwrap().to_string_lossy(),
            "remote.txt"
        );
        assert_eq!(display_name(&sample()), "nginx.conf [root@192.168.0.140]");
    }

    #[test]
    fn stderr_summary_skips_warnings_and_blank_lines() {
        let stderr = "Warning: Permanently added 'host' (ED25519) to the list of known hosts.\n\nPermission denied (publickey,password).\n";
        assert_eq!(
            summarize_stderr(stderr),
            "Permission denied (publickey,password)."
        );
    }

    #[test]
    fn askpass_secret_file_roundtrips_and_cleans_up() {
        let guard = write_askpass_secret("s3cr3t pass").unwrap();
        assert_eq!(fs::read_to_string(&guard.path).unwrap(), "s3cr3t pass");
        let path = guard.path.clone();
        drop(guard);
        assert!(!path.exists());
    }

    #[test]
    fn remote_path_joins_children() {
        assert_eq!(join_remote_path("/", "etc"), "/etc");
        assert_eq!(join_remote_path("/etc/", "nginx"), "/etc/nginx");
        assert_eq!(join_remote_path("~", "notes.txt"), "~/notes.txt");
    }

    #[test]
    fn connection_form_validates_and_tracks_secrets() {
        let mut state = RemoteState {
            host: " 192.168.0.140 ".to_owned(),
            user: "root".to_owned(),
            password: "s3cr3t".to_owned(),
            save_password: true,
            ..RemoteState::default()
        };
        let conn = state.validate_form().unwrap();
        assert_eq!(conn.name, "root@192.168.0.140");
        assert_eq!(conn.port, 22);
        assert_eq!(conn.path, "/");
        assert_eq!(conn.password, "s3cr3t");
        assert_eq!(conn.display_name(), "root@192.168.0.140");
        assert_eq!(conn.start_path(), "/");

        state.name = "生产服务器".to_owned();
        state.path = "/etc/nginx".to_owned();
        state.save_password = false;
        let conn = state.validate_form().unwrap();
        assert_eq!(conn.name, "生产服务器");
        assert!(conn.password.is_empty());
        assert_eq!(
            conn.location("/etc/nginx/nginx.conf").label(),
            "root@192.168.0.140:/etc/nginx/nginx.conf"
        );

        state.host.clear();
        assert!(state.validate_form().is_err());

        let mut state = RemoteState::default();
        state.load_secrets(std::slice::from_ref(&conn));
        assert!(state.secret_for(&conn.location("/a")).is_none());
        let with_password = SshConnection {
            password: "pw".to_owned(),
            ..conn
        };
        state.load_secrets(std::slice::from_ref(&with_password));
        assert_eq!(state.secret_for(&with_password.location("/a")), Some("pw"));
        state.set_secret("root@192.168.0.140", None);
        assert!(state.secret_for(&with_password.location("/a")).is_none());
    }

    #[test]
    fn remote_tree_toggles_and_tracks_lazy_loading() {
        let mut state = RemoteState::default();
        assert!(state.toggle_connection(7, "/"));
        assert!(state.trees.get(&7).unwrap().expanded);
        assert!(state.needs_dir_load(7, "/"));

        state
            .trees
            .get_mut(&7)
            .unwrap()
            .listings
            .entry("/".to_owned())
            .or_default()
            .loading = true;
        assert!(!state.needs_dir_load(7, "/"));
        assert!(state.needs_dir_load(7, "/etc"));

        assert!(state.toggle_dir(7, "/etc"));
        assert!(state.trees[&7].expanded_dirs.contains("/etc"));
        assert!(!state.toggle_dir(7, "/etc"));
        assert!(!state.trees[&7].expanded_dirs.contains("/etc"));

        assert!(!state.toggle_connection(7, "/"));
        assert!(!state.trees[&7].expanded);
        state.remove_tree(7);
        assert!(!state.trees.contains_key(&7));
    }

    #[test]
    fn busy_worker_queues_lists_and_prioritizes_deduplicated_fetches() {
        let list_target = parse_target("127.0.0.1", "22", "root", "/").unwrap();
        let fetch_target = parse_target("127.0.0.1", "22", "root", "/etc/hosts").unwrap();
        let mut state = RemoteState {
            busy: Some("mock".to_owned()),
            ..RemoteState::default()
        };
        state.start_list_target(1, list_target.clone(), None);
        state.start_list_target(1, list_target, None);
        assert_eq!(state.pending_lists.len(), 1);
        assert_eq!(state.queued_jobs(), 1);
        assert!(state.trees[&1].listings["/"].loading);

        state.start_fetch_target(fetch_target.clone(), None);
        state.start_fetch_target(fetch_target, None);
        assert_eq!(state.pending_fetches.len(), 1);
        assert_eq!(state.queued_jobs(), 2);

        state.remove_tree(1);
        assert!(state.pending_lists.is_empty());
    }

    #[test]
    fn remote_path_helpers_parse_names_parents_and_descendants() {
        assert_eq!(remote_name("/home/user/notes.txt"), "notes.txt");
        assert_eq!(remote_name("/home/user/"), "user");
        assert_eq!(remote_name("/"), "/");
        assert_eq!(remote_parent("/home/user/notes.txt"), "/home/user");
        assert_eq!(remote_parent("/notes.txt"), "/");
        assert_eq!(remote_parent("/"), "/");
        assert_eq!(remote_parent("notes.txt"), ".");
        assert!(remote_is_within("/opt/app/a.txt", "/opt/app"));
        assert!(remote_is_within("/opt/app", "/opt/app"));
        assert!(!remote_is_within("/opt/application", "/opt/app"));
        assert!(remote_is_within("/etc/hosts", "/"));
    }

    #[test]
    fn remote_tree_rekeys_and_removes_prefixes() {
        let mut tree = RemoteTree {
            expanded: true,
            expanded_dirs: [
                "/work/src".to_owned(),
                "/work/src/bin".to_owned(),
                "/other".to_owned(),
            ]
            .into_iter()
            .collect(),
            ..RemoteTree::default()
        };
        tree.listings
            .insert("/work".to_owned(), RemoteDirState::default());
        tree.listings
            .insert("/work/src".to_owned(), RemoteDirState::default());
        tree.listings
            .insert("/work/src/bin".to_owned(), RemoteDirState::default());
        tree.listings
            .insert("/other".to_owned(), RemoteDirState::default());

        tree.rename_prefix("/work/src", "/work/lib");
        assert!(tree.expanded_dirs.contains("/work/lib"));
        assert!(tree.expanded_dirs.contains("/work/lib/bin"));
        assert!(!tree.expanded_dirs.contains("/work/src"));
        assert!(tree.listings.contains_key("/work/lib"));
        assert!(tree.listings.contains_key("/work/lib/bin"));
        assert!(!tree.listings.contains_key("/work/src"));
        assert!(tree.listings.contains_key("/work"));
        assert!(tree.listings.contains_key("/other"));

        tree.remove_prefix("/work/lib");
        assert!(!tree.expanded_dirs.contains("/work/lib"));
        assert!(!tree.expanded_dirs.contains("/work/lib/bin"));
        assert!(!tree.listings.contains_key("/work/lib"));
        assert!(tree.expanded_dirs.contains("/other"));
        assert!(tree.listings.contains_key("/work"));
    }

    #[test]
    fn busy_worker_queues_operations_until_free() {
        let target = parse_target("127.0.0.1", "22", "root", "/tmp/new").unwrap();
        let (_sender, receiver) = mpsc::channel();
        let mut state = RemoteState {
            busy: Some("mock".to_owned()),
            receiver: Some(receiver),
            ..RemoteState::default()
        };
        state.start_op(
            3,
            target,
            RemoteOp::MakeDir {
                path: "/tmp/new".to_owned(),
            },
            RemoteChange::MakeDir {
                dir: "/tmp".to_owned(),
                path: "/tmp/new".to_owned(),
            },
            None,
        );
        assert_eq!(state.pending_ops.len(), 1);
        assert_eq!(state.queued_jobs(), 1);
        state.remove_tree(3);
        assert!(state.pending_ops.is_empty());
    }
}
