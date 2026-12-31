//! Runs the active file: HTML opens in the default browser, while scripts
//! (batch, shell, PowerShell, Python, Node.js, Ruby, PHP, Lua) run inside an
//! in-app working console that captures stdout/stderr and shows the exit code.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};

use crate::app::FerriteApp;
use crate::theme::Palette;

/// Maximum number of console lines kept in memory.
const MAX_CONSOLE_LINES: usize = 5000;
/// Maximum number of output events drained from the worker threads per frame.
const MAX_EVENTS_PER_FRAME: usize = 600;
/// Repaint interval while a script is running so output appears promptly.
const CONSOLE_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FERRITE_RUN_FILE_ENV: &str = "FERRITE_RUN_FILE";

/// How the active file should be run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunKind {
    /// Open the file in the system default browser.
    Browser,
    /// Execute the file in the in-app working console.
    Console(RunTool),
}

/// Script runners understood by the working console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunTool {
    /// Windows batch file (`.bat` / `.cmd`).
    Batch,
    /// POSIX shell script (`.sh` / `.bash` / `.zsh`).
    Shell,
    /// PowerShell script (`.ps1` / `.psm1` / `.psd1`).
    PowerShell,
    /// Python script (`.py` / `.pyw`).
    Python,
    /// Node.js script (`.js` / `.mjs` / `.cjs`).
    Node,
    /// Ruby script (`.rb`).
    Ruby,
    /// PHP script (`.php`).
    Php,
    /// Lua script (`.lua`).
    Lua,
}

impl RunTool {
    /// Short label used in the console header.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Batch => "CMD / 批处理",
            Self::Shell => "Shell 脚本",
            Self::PowerShell => "PowerShell",
            Self::Python => "Python",
            Self::Node => "Node.js",
            Self::Ruby => "Ruby",
            Self::Php => "PHP",
            Self::Lua => "Lua",
        }
    }
}

/// One line of console output.
#[derive(Debug, Clone)]
struct ConsoleLine {
    kind: ConsoleLineKind,
    text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConsoleLineKind {
    Stdout,
    Stderr,
    Meta,
}

/// Lifecycle state of the working console's process.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum RunStatus {
    /// No run has started yet.
    #[default]
    Idle,
    /// The process is still running.
    Running,
    /// The process exited normally or was terminated; carries the exit code.
    Exited(Option<i32>),
    /// The user stopped the process.
    Stopped,
    /// The process could not be started.
    Failed(String),
}

/// A launch candidate (program, arguments and optional environment entries).
#[derive(Debug, Clone)]
struct LaunchCandidate {
    program: OsString,
    args: Vec<OsString>,
    envs: Vec<(String, String)>,
    display: String,
}

/// A line sent from a stdout/stderr reader thread.
enum ConsoleEvent {
    Line { stderr: bool, text: String },
}

/// In-app working console state.
pub(crate) struct RunConsole {
    /// Whether the console window is visible.
    pub(crate) open: bool,
    /// Script file name shown in the window title.
    title: String,
    /// Command line shown in the header.
    command: String,
    /// Directory in which the script runs.
    working_dir: PathBuf,
    lines: VecDeque<ConsoleLine>,
    /// Current process state.
    pub(crate) status: RunStatus,
    child: Option<Child>,
    receiver: Option<Receiver<ConsoleEvent>>,
    readers: Vec<JoinHandle<()>>,
    /// Exit code observed by `try_wait`, finalized once readers finish.
    pending_exit: Option<Option<i32>>,
    /// When the exit was first observed, used as a drain grace period.
    exit_since: Option<Instant>,
}

impl Default for RunConsole {
    fn default() -> Self {
        Self {
            open: false,
            title: String::new(),
            command: String::new(),
            working_dir: PathBuf::new(),
            lines: VecDeque::new(),
            status: RunStatus::Idle,
            child: None,
            receiver: None,
            readers: Vec::new(),
            pending_exit: None,
            exit_since: None,
        }
    }
}

impl Drop for RunConsole {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl RunConsole {
    /// Returns whether a script process is currently running.
    pub(crate) fn is_running(&self) -> bool {
        matches!(self.status, RunStatus::Running)
    }

    fn reset(&mut self, title: String, working_dir: PathBuf) {
        self.open = true;
        self.title = title;
        self.command.clear();
        self.working_dir = working_dir;
        self.lines.clear();
        self.status = RunStatus::Idle;
        self.child = None;
        self.receiver = None;
        self.readers.clear();
        self.pending_exit = None;
        self.exit_since = None;
    }

    fn push_line(&mut self, kind: ConsoleLineKind, text: String) {
        self.lines.push_back(ConsoleLine { kind, text });
        while self.lines.len() > MAX_CONSOLE_LINES {
            self.lines.pop_front();
        }
    }

    fn push_meta(&mut self, text: impl Into<String>) {
        self.push_line(ConsoleLineKind::Meta, text.into());
    }

    fn output_text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(&line.text);
            out.push('\n');
        }
        out
    }

    fn drain_events(&mut self) -> bool {
        let Some(receiver) = self.receiver.take() else {
            return false;
        };
        let mut more = false;
        let mut keep_receiver = true;
        let mut count = 0;
        loop {
            if count >= MAX_EVENTS_PER_FRAME {
                more = true;
                break;
            }
            match receiver.try_recv() {
                Ok(ConsoleEvent::Line { stderr, text }) => {
                    let kind = if stderr {
                        ConsoleLineKind::Stderr
                    } else {
                        ConsoleLineKind::Stdout
                    };
                    self.push_line(kind, text);
                    count += 1;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    keep_receiver = false;
                    break;
                }
            }
        }
        if keep_receiver {
            self.receiver = Some(receiver);
        }
        more
    }
}

impl FerriteApp {
    /// Runs the active file, saving it first when it has unsaved edits or no
    /// path yet.
    pub(crate) fn run_active_file(&mut self) {
        if self.run_console.is_running() {
            self.run_console.open = true;
            self.status_message = "已有脚本正在运行，已切回工作控制台".to_owned();
            return;
        }
        let Some(tab) = self.active_tab() else {
            self.status_message = "没有可运行的文件".to_owned();
            return;
        };
        if tab.remote.is_some() {
            self.status_message = "SSH 远程文件暂不支持直接运行，请先下载到本地".to_owned();
            self.show_error_dialog(
                "无法运行",
                "SSH 远程文件暂不支持直接运行。\n请先在远程资源管理器中下载该文件到本地，再运行本地副本。",
            );
            return;
        }
        let tab_id = tab.id;
        let Some(file_path) = tab.file_path().map(Path::to_path_buf) else {
            self.status_message = "没有可运行的文件".to_owned();
            return;
        };
        if tab.binary.is_some() {
            self.status_message = "十六进制/二进制视图为只读，不能作为脚本运行".to_owned();
            return;
        }
        let needs_save = tab.editor.is_dirty();
        if needs_save {
            let previous_status = self.status_message.clone();
            if !self.save_tab(tab_id, false) {
                if self.status_message == previous_status {
                    self.status_message = "已取消运行".to_owned();
                }
                return;
            }
        }
        let Some(index) = self.tab_index(tab_id) else {
            return;
        };
        let path = self.tabs[index]
            .file_path()
            .map(Path::to_path_buf)
            .unwrap_or(file_path);
        let language_id = self.tabs[index].language_id.clone();
        let name = self.tabs[index].display_name.clone();
        let Some(kind) = detect_run_kind(&path, Some(&language_id)) else {
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("无扩展名");
            self.status_message = format!("不支持运行此文件类型：{name}（{extension}）");
            self.show_error_dialog(
                "无法运行",
                &format!(
                    "暂不支持运行「{name}」（{extension}）。\n\n\
                     当前支持：\n\
                     • HTML / HTM：在默认浏览器中打开\n\
                     • CMD / BAT：工作控制台（cmd.exe）\n\
                     • Shell（.sh / .bash / .zsh）：工作控制台（需要 bash，Windows 可用 Git Bash）\n\
                     • PowerShell（.ps1）：工作控制台\n\
                     • Python（.py）、Node.js（.js/.mjs/.cjs）、Ruby、PHP、Lua：工作控制台"
                ),
            );
            return;
        };
        match kind {
            RunKind::Browser => self.open_in_browser(&path),
            RunKind::Console(tool) => self.start_console_run(tool, &path, &name),
        }
    }

    /// Opens an HTML file in the system default browser.
    fn open_in_browser(&mut self, path: &Path) {
        if !path.is_file() {
            self.status_message = format!("文件不存在：{}", path.display());
            self.show_error_dialog("无法打开浏览器", &format!("文件不存在：{}", path.display()));
            return;
        }
        let url = file_url(path);
        match webbrowser::open(&url) {
            Ok(()) => {
                self.status_message = format!("已在浏览器中打开 {}", path.display());
            }
            Err(err) => {
                self.status_message = format!("打开浏览器失败：{err}");
                self.show_error_dialog(
                    "无法打开浏览器",
                    &format!("无法在默认浏览器中打开：\n{url}\n\n{err}"),
                );
            }
        }
    }

    /// Starts `tool` for `path` and shows the in-app working console.
    fn start_console_run(&mut self, tool: RunTool, path: &Path, name: &str) {
        let working_dir = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        self.run_console.reset(name.to_owned(), working_dir.clone());

        let candidates = match launch_candidates(tool, path) {
            Ok(candidates) if !candidates.is_empty() => candidates,
            Ok(_) => {
                let message = format!("没有可用于 {} 的启动方式", tool.label());
                self.run_console.push_meta(message.clone());
                self.run_console.status = RunStatus::Failed(message.clone());
                self.status_message = message;
                return;
            }
            Err(message) => {
                self.run_console.push_meta(message.clone());
                self.run_console.status = RunStatus::Failed(message.clone());
                self.status_message = message;
                return;
            }
        };

        let mut last_error = String::new();
        let mut spawned: Option<(Child, LaunchCandidate)> = None;
        for candidate in candidates {
            let mut command = Command::new(&candidate.program);
            command
                .args(&candidate.args)
                .envs(candidate.envs.iter().map(|(key, value)| (key, value)))
                .current_dir(&working_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(CREATE_NO_WINDOW);
            }
            match command.spawn() {
                Ok(child) => {
                    spawned = Some((child, candidate));
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    last_error = format!(
                        "未找到程序 {}：{err}",
                        Path::new(&candidate.program).display()
                    );
                }
                Err(err) => {
                    last_error = format!(
                        "启动 {} 失败：{err}",
                        Path::new(&candidate.program).display()
                    );
                    break;
                }
            }
        }

        let Some((mut child, candidate)) = spawned else {
            let message = if last_error.is_empty() {
                format!("无法启动 {}", tool.label())
            } else {
                last_error
            };
            let hint = tool_missing_hint(tool);
            self.run_console.command = candidate_display_fallback(tool, path);
            self.run_console.push_meta(message.clone());
            if let Some(hint) = hint {
                self.run_console.push_meta(hint.to_owned());
            }
            self.run_console.status = RunStatus::Failed(message.clone());
            self.status_message = format!("运行失败：{message}");
            return;
        };

        self.run_console.command = candidate.display;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (sender, receiver) = mpsc::channel::<ConsoleEvent>();
        let mut readers = Vec::new();
        if let Some(stdout) = stdout {
            let sender = sender.clone();
            readers.push(std::thread::spawn(move || {
                read_stream(stdout, false, &sender);
            }));
        }
        if let Some(stderr) = stderr {
            let sender = sender.clone();
            readers.push(std::thread::spawn(move || {
                read_stream(stderr, true, &sender);
            }));
        }
        drop(sender);

        self.run_console.child = Some(child);
        self.run_console.receiver = Some(receiver);
        self.run_console.readers = readers;
        self.run_console.pending_exit = None;
        self.run_console.exit_since = None;
        self.run_console.status = RunStatus::Running;
        self.run_console
            .push_meta(format!("运行 {}（{}）", name, tool.label()));
        self.status_message = format!("正在运行：{name}");
    }

    /// Stops the running console process, if any.
    pub(crate) fn stop_console_run(&mut self) {
        let Some(mut child) = self.run_console.child.take() else {
            return;
        };
        let _ = child.kill();
        let _ = child.wait();
        self.run_console.receiver = None;
        self.run_console.readers.clear();
        self.run_console.pending_exit = None;
        self.run_console.exit_since = None;
        self.run_console.status = RunStatus::Stopped;
        self.run_console.push_meta("已停止运行");
        self.status_message = "已停止运行".to_owned();
    }

    /// Drains console output and detects process exit. Called every frame.
    pub(crate) fn poll_run_console(&mut self, ctx: &egui::Context) {
        if self.run_console.status == RunStatus::Idle {
            return;
        }
        let more = self.run_console.drain_events();
        if more {
            ctx.request_repaint();
        }
        if matches!(self.run_console.status, RunStatus::Running) {
            if self.run_console.pending_exit.is_none() {
                if let Some(child) = self.run_console.child.as_mut() {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            self.run_console.pending_exit = Some(status.code());
                            self.run_console.exit_since = Some(Instant::now());
                        }
                        Ok(None) => {}
                        Err(err) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            let message = format!("读取进程状态失败：{err}");
                            self.run_console.child = None;
                            self.run_console.push_meta(message.clone());
                            self.run_console.status = RunStatus::Failed(message);
                        }
                    }
                }
            }
            if self.run_console.pending_exit.is_some() {
                self.run_console.child = None;
                let readers_done = self
                    .run_console
                    .readers
                    .iter()
                    .all(|reader| reader.is_finished());
                let grace_elapsed = self
                    .run_console
                    .exit_since
                    .is_some_and(|since| since.elapsed() >= Duration::from_millis(250));
                if readers_done || grace_elapsed {
                    self.run_console.drain_events();
                    let code = self.run_console.pending_exit.take().flatten();
                    self.run_console.exit_since = None;
                    if !readers_done {
                        self.run_console.readers.clear();
                    }
                    self.run_console.status = RunStatus::Exited(code);
                    let title = self.run_console.title.clone();
                    self.status_message = match code {
                        Some(0) => format!("运行完成：{title}（退出码 0）"),
                        Some(code) => format!("运行结束：{title}（退出码 {code}）"),
                        None => format!("运行结束：{title}"),
                    };
                    if code.is_some_and(|code| code != 0) {
                        self.run_console
                            .push_meta(format!("进程退出码：{}", code.unwrap_or(0)));
                    }
                }
            }
        }
        if self.run_console.is_running() {
            ctx.request_repaint_after(CONSOLE_POLL_INTERVAL);
        }
    }

    /// Draws the in-app working console window.
    pub(crate) fn show_run_console(&mut self, ctx: &egui::Context) {
        if !self.run_console.open {
            return;
        }
        let palette = self.palette;
        let mut open = self.run_console.open;
        let mut stop = false;
        let mut clear = false;
        let mut copy = false;
        let mut close_clicked = false;
        let title = if self.run_console.title.is_empty() {
            "工作控制台".to_owned()
        } else {
            format!("工作控制台 - {}", self.run_console.title)
        };
        {
            let console = &self.run_console;
            egui::Window::new(title)
                .id(egui::Id::new("ferrite_run_console"))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_size([760.0, 420.0])
                .min_width(420.0)
                .show(ctx, |ui| {
                    let running = console.is_running();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("状态").strong());
                        let (status_text, status_color) = status_label(&console.status, &palette);
                        ui.colored_label(status_color, status_text);
                        ui.separator();
                        ui.label(RichText::new("工作目录").strong());
                        ui.add(
                            egui::Label::new(
                                RichText::new(console.working_dir.display().to_string())
                                    .monospace(),
                            )
                            .selectable(true),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("命令").strong());
                        let command = if console.command.is_empty() {
                            "（无）"
                        } else {
                            &console.command
                        };
                        ui.add(
                            egui::Label::new(RichText::new(command).monospace()).selectable(true),
                        );
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if running && ui.button("停止").clicked() {
                            stop = true;
                        }
                        if ui.button("清空输出").clicked() {
                            clear = true;
                        }
                        if ui.button("复制输出").clicked() {
                            copy = true;
                        }
                        if ui.button("关闭").clicked() {
                            close_clicked = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{} 行", console.lines.len()))
                                    .small()
                                    .color(palette.tab_inactive_fg),
                            );
                        });
                    });
                    ui.separator();
                    let height = ui.available_height().max(160.0);
                    egui::ScrollArea::vertical()
                        .id_salt("ferrite_run_console_scroll")
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .max_height(height)
                        .show(ui, |ui| {
                            if console.lines.is_empty() {
                                ui.label(
                                    RichText::new("尚无输出")
                                        .color(palette.tab_inactive_fg)
                                        .italics(),
                                );
                            }
                            for line in &console.lines {
                                let color = match line.kind {
                                    ConsoleLineKind::Stdout => palette.fg,
                                    ConsoleLineKind::Stderr => palette.error,
                                    ConsoleLineKind::Meta => palette.accent,
                                };
                                let text = if line.text.is_empty() {
                                    " "
                                } else {
                                    line.text.as_str()
                                };
                                ui.add(
                                    egui::Label::new(RichText::new(text).monospace().color(color))
                                        .selectable(true)
                                        .wrap(),
                                );
                            }
                        });
                });
        }
        self.run_console.open = open && !close_clicked;
        if stop {
            self.stop_console_run();
        }
        if clear {
            self.run_console.lines.clear();
        }
        if copy {
            let output = self.run_console.output_text();
            if output.is_empty() {
                self.status_message = "控制台没有可复制的输出".to_owned();
            } else {
                self.ctx.copy_text(output);
                self.status_message = "已复制控制台输出".to_owned();
            }
        }
    }
}

fn status_label(status: &RunStatus, palette: &Palette) -> (String, egui::Color32) {
    match status {
        RunStatus::Idle => ("就绪".to_owned(), palette.tab_inactive_fg),
        RunStatus::Running => ("运行中…".to_owned(), palette.accent),
        RunStatus::Exited(Some(0)) => ("已完成（退出码 0）".to_owned(), palette.accent),
        RunStatus::Exited(Some(code)) => (format!("已结束（退出码 {code}）"), palette.error),
        RunStatus::Exited(None) => ("已结束".to_owned(), palette.fg),
        RunStatus::Stopped => ("已停止".to_owned(), palette.tab_inactive_fg),
        RunStatus::Failed(message) => (format!("启动失败：{message}"), palette.error),
    }
}

/// Reads lines from a child stream and sends them to the UI thread.
fn read_stream<R: Read>(stream: R, stderr: bool, sender: &mpsc::Sender<ConsoleEvent>) {
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) => break,
            Ok(_) => {
                while matches!(buffer.last(), Some(b'\n' | b'\r')) {
                    buffer.pop();
                }
                let raw = String::from_utf8_lossy(&buffer);
                let text = strip_ansi_codes(&raw);
                if sender.send(ConsoleEvent::Line { stderr, text }).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

/// Detects the run strategy from the file extension, shebang, then language id.
pub(crate) fn detect_run_kind(path: &Path, language_id: Option<&str>) -> Option<RunKind> {
    if let Some(extension) = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
    {
        if let Some(kind) = kind_for_extension(&extension) {
            return Some(kind);
        }
        if let Some(kind) = kind_for_shebang(path) {
            return Some(kind);
        }
    } else if let Some(kind) = kind_for_shebang(path) {
        return Some(kind);
    }
    language_id.and_then(kind_for_language)
}

fn kind_for_extension(extension: &str) -> Option<RunKind> {
    Some(match extension {
        "html" | "htm" | "xhtml" | "shtml" => RunKind::Browser,
        "cmd" | "bat" => RunKind::Console(RunTool::Batch),
        "sh" | "bash" | "zsh" | "ksh" => RunKind::Console(RunTool::Shell),
        "ps1" | "psm1" | "psd1" => RunKind::Console(RunTool::PowerShell),
        "py" | "pyw" => RunKind::Console(RunTool::Python),
        "js" | "mjs" | "cjs" => RunKind::Console(RunTool::Node),
        "rb" => RunKind::Console(RunTool::Ruby),
        "php" => RunKind::Console(RunTool::Php),
        "lua" => RunKind::Console(RunTool::Lua),
        _ => return None,
    })
}

fn kind_for_language(language_id: &str) -> Option<RunKind> {
    Some(match language_id {
        "html" => RunKind::Browser,
        "batch" => RunKind::Console(RunTool::Batch),
        "shell" => RunKind::Console(RunTool::Shell),
        "powershell" => RunKind::Console(RunTool::PowerShell),
        "python" => RunKind::Console(RunTool::Python),
        "javascript" => RunKind::Console(RunTool::Node),
        "ruby" => RunKind::Console(RunTool::Ruby),
        "php" => RunKind::Console(RunTool::Php),
        "lua" => RunKind::Console(RunTool::Lua),
        _ => return None,
    })
}

fn kind_for_shebang(path: &Path) -> Option<RunKind> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut buffer = [0_u8; 256];
    let read = file.read(&mut buffer).ok()?;
    let head = String::from_utf8_lossy(&buffer[..read]);
    let first_line = head.lines().next()?.trim();
    let interpreter = first_line.strip_prefix("#!")?.trim().to_ascii_lowercase();
    if interpreter.is_empty() {
        return None;
    }
    // Keep only the executable name to avoid matching arguments.
    let mut tokens = interpreter.split_whitespace();
    let first = tokens.next().unwrap_or("");
    let base = first.rsplit('/').next().unwrap_or("");
    let program = if base == "env" {
        let command = tokens.find(|token| !token.starts_with('-')).unwrap_or("");
        command.rsplit('/').next().unwrap_or("")
    } else {
        base
    };
    Some(match program {
        "python" | "python3" | "python2" | "py" => RunKind::Console(RunTool::Python),
        "node" | "nodejs" => RunKind::Console(RunTool::Node),
        "ruby" => RunKind::Console(RunTool::Ruby),
        "php" => RunKind::Console(RunTool::Php),
        "lua" | "luajit" => RunKind::Console(RunTool::Lua),
        "pwsh" | "powershell" => RunKind::Console(RunTool::PowerShell),
        "sh" | "bash" | "zsh" | "ksh" | "dash" | "ash" => RunKind::Console(RunTool::Shell),
        _ => return None,
    })
}

/// Returns launch candidates in preference order for `tool` and `path`.
fn launch_candidates(tool: RunTool, path: &Path) -> Result<Vec<LaunchCandidate>, String> {
    launch_candidates_for(tool, path, cfg!(target_os = "windows"))
}

fn launch_candidates_for(
    tool: RunTool,
    path: &Path,
    windows: bool,
) -> Result<Vec<LaunchCandidate>, String> {
    let file_name = path
        .file_name()
        .ok_or_else(|| format!("无效的文件路径：{}", path.display()))?;
    let script_arg = script_arg(file_name);
    let display_path = path.display().to_string();
    let mut candidates = Vec::new();
    match tool {
        RunTool::Batch => {
            if !windows {
                return Err("当前系统无法运行 Windows 批处理脚本（需要 cmd.exe）".to_owned());
            }
            // The quoted script name is supplied through the environment so the
            // `/C` argument itself contains no embedded quotes; `Command`'s
            // Windows quoting wraps the whole argument safely for cmd.exe.
            let command_line: OsString =
                format!("chcp 65001>nul & call %{FERRITE_RUN_FILE_ENV}%").into();
            candidates.push(LaunchCandidate {
                program: "cmd.exe".into(),
                args: vec!["/D".into(), "/S".into(), "/C".into(), command_line],
                envs: vec![(
                    FERRITE_RUN_FILE_ENV.to_owned(),
                    format!("\"{}\"", file_name.to_string_lossy()),
                )],
                display: format!("cmd.exe /D /S /C call \"{display_path}\""),
            });
        }
        RunTool::Shell => {
            if windows {
                for candidate in windows_bash_paths() {
                    candidates.push(shell_candidate(&candidate, &script_arg, &display_path));
                }
                candidates.push(shell_candidate(
                    Path::new("bash"),
                    &script_arg,
                    &display_path,
                ));
            } else {
                candidates.push(shell_candidate(
                    Path::new("bash"),
                    &script_arg,
                    &display_path,
                ));
                candidates.push(shell_candidate(Path::new("sh"), &script_arg, &display_path));
            }
        }
        RunTool::PowerShell => {
            let args = vec![
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-File".into(),
                script_arg.clone(),
            ];
            let programs: &[&str] = if windows {
                &["powershell.exe", "pwsh"]
            } else {
                &["pwsh"]
            };
            for program in programs {
                candidates.push(program_candidate(
                    program,
                    args.clone(),
                    format!("{program} -NoLogo -NoProfile -ExecutionPolicy Bypass -File \"{display_path}\""),
                ));
            }
        }
        RunTool::Python => {
            let args = vec!["-u".into(), script_arg.clone()];
            if windows {
                candidates.push(program_candidate(
                    "python",
                    args.clone(),
                    format!("python -u \"{display_path}\""),
                ));
                candidates.push(program_candidate(
                    "py",
                    vec!["-3".into(), "-u".into(), script_arg.clone()],
                    format!("py -3 -u \"{display_path}\""),
                ));
            } else {
                candidates.push(program_candidate(
                    "python3",
                    args.clone(),
                    format!("python3 -u \"{display_path}\""),
                ));
                candidates.push(program_candidate(
                    "python",
                    args,
                    format!("python -u \"{display_path}\""),
                ));
            }
        }
        RunTool::Node => {
            let args = vec![script_arg.clone()];
            candidates.push(program_candidate(
                "node",
                args,
                format!("node \"{display_path}\""),
            ));
        }
        RunTool::Ruby => {
            let args = vec![script_arg.clone()];
            candidates.push(program_candidate(
                "ruby",
                args,
                format!("ruby \"{display_path}\""),
            ));
        }
        RunTool::Php => {
            let args = vec![script_arg.clone()];
            candidates.push(program_candidate(
                "php",
                args,
                format!("php \"{display_path}\""),
            ));
        }
        RunTool::Lua => {
            let args = vec![script_arg.clone()];
            candidates.push(program_candidate(
                "lua",
                args.clone(),
                format!("lua \"{display_path}\""),
            ));
            candidates.push(program_candidate(
                "luajit",
                args,
                format!("luajit \"{display_path}\""),
            ));
        }
    }
    Ok(candidates)
}

fn script_arg(file_name: &OsStr) -> OsString {
    let name = file_name.to_string_lossy();
    if name.starts_with('-') {
        OsString::from(format!("./{name}"))
    } else {
        OsString::from(name.as_ref())
    }
}

fn windows_bash_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut push_if_present = |path: PathBuf| {
        if path.is_file() && !paths.contains(&path) {
            paths.push(path);
        }
    };
    for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = std::env::var_os(variable) {
            push_if_present(
                PathBuf::from(&root)
                    .join("Git")
                    .join("bin")
                    .join("bash.exe"),
            );
            push_if_present(
                PathBuf::from(&root)
                    .join("Git")
                    .join("usr")
                    .join("bin")
                    .join("bash.exe"),
            );
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        push_if_present(
            PathBuf::from(local)
                .join("Programs")
                .join("Git")
                .join("bin")
                .join("bash.exe"),
        );
    }
    paths
}

fn shell_candidate(program: &Path, script_arg: &OsStr, display_path: &str) -> LaunchCandidate {
    LaunchCandidate {
        program: program.as_os_str().to_os_string(),
        args: vec![script_arg.to_os_string()],
        envs: Vec::new(),
        display: format!("{} \"{display_path}\"", program.display()),
    }
}

fn program_candidate(program: &str, args: Vec<OsString>, display: String) -> LaunchCandidate {
    LaunchCandidate {
        program: OsString::from(program),
        args,
        envs: Vec::new(),
        display,
    }
}

fn candidate_display_fallback(tool: RunTool, path: &Path) -> String {
    match tool {
        RunTool::Batch => format!("cmd.exe /C call \"{}\"", path.display()),
        RunTool::Shell => format!("bash \"{}\"", path.display()),
        RunTool::PowerShell => format!(
            "powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File \"{}\"",
            path.display()
        ),
        RunTool::Python => format!("python -u \"{}\"", path.display()),
        RunTool::Node => format!("node \"{}\"", path.display()),
        RunTool::Ruby => format!("ruby \"{}\"", path.display()),
        RunTool::Php => format!("php \"{}\"", path.display()),
        RunTool::Lua => format!("lua \"{}\"", path.display()),
    }
}

fn tool_missing_hint(tool: RunTool) -> Option<&'static str> {
    match tool {
        RunTool::Batch => Some("请确认系统目录中存在 cmd.exe。"),
        RunTool::Shell => Some(
            "未找到 bash：Windows 请安装 Git for Windows（Git Bash）或 WSL，并确认 bash 可用。",
        ),
        RunTool::PowerShell => Some("请确认已安装 PowerShell（powershell.exe 或 pwsh）。"),
        RunTool::Python => Some("请安装 Python 并确保 python 在 PATH 中。"),
        RunTool::Node => Some("请安装 Node.js 并确保 node 在 PATH 中。"),
        RunTool::Ruby => Some("请安装 Ruby 并确保 ruby 在 PATH 中。"),
        RunTool::Php => Some("请安装 PHP 并确保 php 在 PATH 中。"),
        RunTool::Lua => Some("请安装 Lua 并确保 lua 在 PATH 中。"),
    }
}

/// Converts a local file path to a percent-encoded `file://` URL.
pub(crate) fn file_url(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let raw = absolute.to_string_lossy().replace('\\', "/");
    let raw = raw.strip_prefix("//?/").unwrap_or(&raw);
    let encoded = encode_file_path(raw);
    if raw.starts_with("//") {
        format!("file:{encoded}")
    } else if raw.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

fn encode_file_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b':');
        if keep {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Removes ANSI CSI/OSC escape sequences so console output stays readable.
fn strip_ansi_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('[') => {
                // CSI: parameters until a final byte in @..~
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            Some(']') => {
                // OSC: ends with BEL or ESC backslash
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            Some(other) => {
                // Two-character escape: drop the ESC and keep the following
                // printable character if it is not a control sequence.
                if other.is_control() {
                    continue;
                }
                out.push(other);
            }
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_run_kinds_from_extensions_and_language() {
        assert_eq!(
            detect_run_kind(Path::new("index.html"), None),
            Some(RunKind::Browser)
        );
        assert_eq!(
            detect_run_kind(Path::new("build.CMD"), None),
            Some(RunKind::Console(RunTool::Batch))
        );
        assert_eq!(
            detect_run_kind(Path::new("deploy.sh"), None),
            Some(RunKind::Console(RunTool::Shell))
        );
        assert_eq!(
            detect_run_kind(Path::new("tool.ps1"), None),
            Some(RunKind::Console(RunTool::PowerShell))
        );
        assert_eq!(
            detect_run_kind(Path::new("app.py"), None),
            Some(RunKind::Console(RunTool::Python))
        );
        assert_eq!(
            detect_run_kind(Path::new("server.mjs"), None),
            Some(RunKind::Console(RunTool::Node))
        );
        assert_eq!(
            detect_run_kind(Path::new("notes.txt"), Some("shell")),
            Some(RunKind::Console(RunTool::Shell))
        );
        assert_eq!(
            detect_run_kind(Path::new("page.txt"), Some("html")),
            Some(RunKind::Browser)
        );
        assert_eq!(detect_run_kind(Path::new("notes.txt"), Some("plain")), None);
    }

    #[test]
    fn detects_shebang_for_extensionless_scripts() {
        let dir = std::env::temp_dir().join(format!("ferrite-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let script = dir.join("deploy");
        std::fs::write(&script, "#!/usr/bin/env bash\necho hi\n").expect("write script");
        assert_eq!(
            detect_run_kind(&script, None),
            Some(RunKind::Console(RunTool::Shell))
        );
        std::fs::write(&script, "#!/usr/bin/env python3\nprint('hi')\n").expect("write script");
        assert_eq!(
            detect_run_kind(&script, None),
            Some(RunKind::Console(RunTool::Python))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_batch_candidates_with_environment_path() {
        let path = Path::new(r"D:\work dir\演示 任务.cmd");
        let candidates =
            launch_candidates_for(RunTool::Batch, path, true).expect("batch candidates");
        assert_eq!(candidates.len(), 1);
        let candidate = &candidates[0];
        assert_eq!(candidate.program, OsString::from("cmd.exe"));
        assert_eq!(candidate.args[0], OsString::from("/D"));
        assert_eq!(candidate.args[1], OsString::from("/S"));
        assert_eq!(candidate.args[2], OsString::from("/C"));
        assert!(candidate.args[3]
            .to_string_lossy()
            .contains(&format!("%{FERRITE_RUN_FILE_ENV}%")));
        assert_eq!(
            candidate.envs,
            vec![(
                FERRITE_RUN_FILE_ENV.to_owned(),
                "\"演示 任务.cmd\"".to_owned()
            )]
        );
        assert!(launch_candidates_for(RunTool::Batch, path, false).is_err());
    }

    #[test]
    fn builds_shell_and_python_candidates_and_handles_dash_names() {
        let path = Path::new("/tmp/-dash.sh");
        let unix = launch_candidates_for(RunTool::Shell, path, false).expect("shell");
        assert_eq!(unix[0].program, OsString::from("bash"));
        assert_eq!(unix[0].args, vec![OsString::from("./-dash.sh")]);
        assert_eq!(unix[1].program, OsString::from("sh"));

        let windows = launch_candidates_for(RunTool::Shell, path, true).expect("shell");
        assert!(windows
            .last()
            .is_some_and(|candidate| candidate.program == "bash"));

        let py = launch_candidates_for(RunTool::Python, Path::new("x.py"), true).expect("py");
        assert_eq!(py[0].program, OsString::from("python"));
        assert_eq!(py[0].args[0], OsString::from("-u"));
        assert_eq!(py[1].program, OsString::from("py"));
        assert_eq!(py[1].args[1], OsString::from("-u"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn builds_html_file_urls_with_escaping() {
        let path = Path::new(r"C:\Program Files\测试 目录\index #1.html");
        let url = file_url(path);
        assert!(url.starts_with("file:///C:/Program%20Files/"), "{url}");
        assert!(url.ends_with("/index%20%231.html"), "{url}");
        assert!(!url.contains(' '));
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn builds_unix_file_urls_with_escaping() {
        let unix = Path::new("/home/user/a b/c.html");
        assert_eq!(file_url(unix), "file:///home/user/a%20b/c.html");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn spawns_batch_script_with_unicode_name_and_captures_streams() {
        let dir = std::env::temp_dir().join(format!("ferrite-run-bat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let script = dir.join("演示 任务.cmd");
        std::fs::write(
            &script,
            "@echo off\r\necho 中文输出 OK\r\necho done 1>&2\r\nexit /b 3\r\n",
        )
        .expect("write batch script");
        let candidates = launch_candidates(RunTool::Batch, &script).expect("batch candidates");
        let candidate = &candidates[0];
        let mut command = Command::new(&candidate.program);
        command
            .args(&candidate.args)
            .envs(candidate.envs.iter().map(|(key, value)| (key, value)))
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let output = command.output().expect("run batch script");
        assert_eq!(output.status.code(), Some(3));
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stdout.contains("中文输出 OK"), "stdout: {stdout:?}");
        assert!(stderr.contains("done"), "stderr: {stderr:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strips_ansi_escape_sequences() {
        assert_eq!(
            strip_ansi_codes("\u{1b}[31m错误\u{1b}[0m：失败"),
            "错误：失败"
        );
        assert_eq!(strip_ansi_codes("plain text"), "plain text");
        assert_eq!(strip_ansi_codes("\u{1b}]0;title\u{7}ok"), "ok");
    }
}
