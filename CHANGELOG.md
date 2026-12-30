# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [Unreleased]

### Added / 新增

- **Run button & working console**: 工具栏新增绿色“运行”按钮（`file.run`，`F5`，文件菜单与命令面板同步提供），按文件类型执行当前标签页：HTML / HTM 在保存未保存修改后直接用系统默认浏览器打开（`file://` URL，路径正确转义）；CMD / BAT、Shell（`.sh` / `.bash` / `.zsh`，Windows 自动寻找 Git Bash，需已安装 bash）、PowerShell、Python、Node.js、Ruby、PHP、Lua 脚本则弹出应用内“工作控制台”，显示工作目录、完整命令、实时 stdout/stderr（stderr 红色、ANSI 转义序列自动清理）、运行状态与退出码，支持停止进程、清空输出、复制输出；无扩展名脚本按 shebang 识别，未保存文档在运行前自动保存（未命名文档弹出“另存为”）。SSH 远程文件暂不支持直接运行并给出提示；控制台窗口关闭后脚本继续运行，程序退出时自动结束子进程。新增 `runner.rs` 及对应单元测试（含真实 `cmd.exe` 批处理执行测试）。
- **Compact explorer trees and folder “新建文件”**: 本地资源管理器与 SSH 远程资源管理器的目录树统一为 Notepad++ Explorer 式紧凑布局（21 px 行高、14 px 层级缩进、灰色点状连接线、13 px 文件名、黄色文件夹图标与简洁纸张文件图标，行间距为 0），文字裁剪范围放宽以完整显示中文字形。本地工作区根目录、任意文件夹（树视图 / 列表视图 / 名称搜索结果）以及已保存远程连接根目录和远端文件夹的右键菜单均提供“新建文件…”：本地在目标目录独占创建空文件后展开目录、选中并打开；远程通过持久 SFTP 会话以 `SSH_FXF_CREATE | SSH_FXF_EXCL` 创建（先 STAT 检查，重名或失败会保留弹窗并显示错误），成功后打开空文件并刷新所在目录；文件名在本地与远端统一校验。
- **Explorer & remote file management**: 本地资源管理器与 SSH 远程资源管理器的右键菜单现已覆盖完整的文件管理基础操作。本地：新建文件 / 新建文件夹、重命名、删除（带影响打开的标签页与未保存更改提示的确认弹窗，递归删除文件夹并在失败时重试）、剪切 / 复制 / 粘贴（自动生成“名称 (2)”副本、自动拦截把文件夹移入自身）、移动到…（原生文件夹选择器）、复制到…、在文件管理器中显示、刷新此目录、复制路径 / 名称 / 所在目录；重命名或移动后已打开标签页的路径与语言自动跟随，删除后关闭相关标签页。远程（SFTP）：新建文件夹（`SSH_FXP_MKDIR`）、重命名 / 移动到… / 复制到…（`SSH_FXP_RENAME` 与直接流式读写文件的递归复制）、递归删除（`SSH_FXP_REMOVE` / `SSH_FXP_RMDIR`，符号链接仅解除链接、不跟随）、剪切 / 复制 / 粘贴、上传本地文件或文件夹（递归）、下载文件或文件夹到本地（临时 `.part` 原子落盘）、刷新此目录、复制远程路径 / 名称 / 所在目录、删除连接（带确认），并高亮远程选中项；重命名 / 移动远程文件或文件夹会同步更新已打开远程标签页的目标路径与缓存。两种资源管理器均支持键盘快捷操作（指针位于侧栏时 `F2` 重命名、`Delete` 删除、`Ctrl+C/X/V` 复制/剪切/粘贴）。新增 `file_ops.rs`、`explorer_ops.rs`、`remote_ops.rs` 模块与对应单元测试，未引入新依赖。
- **SSH remote explorer («资源管理器» 式常驻侧栏)**: 文件 → SSH 远程连接…（命令面板 `SSH 远程连接…` / `file.open_ssh`）保存多个 SSH 连接（名称 / 主机 / 端口 / 用户名 / 密码 / 起始目录，持久化到 `config.json` 的 `ssh_connections`）。连接以根节点形式常驻左侧 `SSH 远程` 资源管理器（与本地资源管理器共用侧栏，`show_remote_explorer` 持久化上次模式）：点击连接展开根目录，点击子目录递归缩进并懒加载远端目录，加载中 / 失败重试 / 空目录均有提示；SYMLINK 目录（如 `/bin`）通过属性跟随识别为可展开目录。点击任意远程文件即可下载到 `<config_dir>/remote-cache/` 并在编辑器标签打开（标题与状态栏标记 `SSH 远程`），侧栏与目录树保持原位，可同时打开多个远端文件；编辑后 Ctrl+S 先写缓存再上传回远端原路径，会话可恢复远程标签。后台采用单 worker 队列，文件下载优先于后台列目录。后端不再每次操作启动 `sftp -b -`：`remote.rs` 直接用系统 `ssh -s sftp` 建立持久 SFTP v3 会话，按 `user@host:port` + 密码哈希复用同一连接，目录列表 / 下载 / 上传在首次认证后均为毫秒级；连接断开时自动重连一次。认证复用 `~/.ssh/config`、密钥与 ssh-agent，密码可通过本程序自身作为 `SSH_ASKPASS` 助手传递；“记住密码”为可选，勾选时明文保存在本机 `config.json`，不勾选则只在本次运行内存中使用。零新增 Rust 依赖，只有展开目录 / 打开 / 保存远程文件时才访问网络，本地编辑热路径不变；退出时显式关闭所有 SSH 子进程。
- **Markdown rich-text editing**: `.md` tabs render as rich text (scaled bold headings, bold/italic/strikethrough, inline and fenced code with background, links, bullet/numbered lists, blockquotes with a side bar) while the file stays plain Markdown; markup markers are hidden off the caret line and shown dimmed on it. Toggles via the status-bar `富文本` chip, *视图 → 切换 Markdown 富文本*, or `view.toggle_markdown_rich`; persisted as `markdown_rich` (default on). Bold/italic named font families are registered in `fonts.rs`; projection is viewport-virtualized and only re-projects the old/new caret lines on caret movement.

### Changed / 变更

- **Notepad++-style line-number gutter and editor font**: the editor monospace face now prefers Consolas (the face Notepad++ ships with its dark theme and default style) ahead of Cascadia Mono, and gutter line numbers use a dedicated regular-weight face at 85% of the editor size, right-aligned and vertically centred on each line's first row. The light gutter follows Notepad++'s `#E4E4E4` margin with `#808080` digits (dark: `#181818` margin, `#8A8A8A` digits); fold markers and the fold guide use the same quieter tone.

### Fixed / 修复

- **Status bar truncation**: long status messages (remote paths, new-file notices) now ellipsize inside a bounded lane instead of overlapping the encoding / line-ending / language controls on the right; the full text remains available as a tooltip.
- **Atomic save of memory-mapped files on Windows**: `Document::save` now copies a file-mapped original buffer into memory and releases the mapping before writing the temporary file and renaming it over the original. Windows rejects the atomic replace with `Access denied` while a section mapping of the target file is still alive, which could make saving a freshly opened UTF-8 file (including SSH remote cache buffers) fail; undo history and piece offsets are preserved.
- **Explorer sidebar auto-widening**: fixed a feedback loop where the resizable workspace sidebar grew by a few pixels every frame until hitting its 600 px maximum (`explorer_panel.rs`). Approximate `available_width() - constant` reservations in the header, search entry and search summary overflowed the panel's `min_rect`, and egui's `SidePanel` fed that width back into its stored width on the next frame. All three rows now lay out fixed controls right-to-left and let the flexible title/entry/status consume the exact remaining width; verified stable at 300 px across default, search, results, list/tree view and expanded states.

## [0.1.0] - 2026-12-30

First public open-source release under the MIT license.
首个以 MIT 协议公开开源的版本。

### Added / 新增

- **Document engine (`ferrite-core`)**: zero-copy memory-mapped file opening for large files, Piece Table editing, incremental line index, precise inverse-operation undo/redo, encoding detection and round-trip conversion (UTF-8/BOM, UTF-16 LE/BE, GB18030, Big5, Shift_JIS, EUC-KR, Windows-1252) and line-ending conversion (LF/CRLF/CR).
- **Editing & UI (`ferrite-app`)**: multi-tab editor on `egui`/`eframe` with a custom virtualized view, 30 built-in language definitions and extension-based auto-detection, syntax highlighting, smart indentation per language, bracket auto-closing and matching, bookmarks, column/rectangular selection mode, movable four-tab Find / Replace / Find in Files / Mark dialog (Normal, Extended and Regex modes, history dropdowns), dark/light themes, command palette, workspace folder sidebar, preferences and session restore.
- **Code folding**: per-language folding strategies for braces, indentation, markup tags and Markdown headings, plus SQL parenthesized blocks; supports `LF`/`CRLF`/`CR` line endings, fold gutter markers and guide lines, fold-all / unfold-all toolbar buttons and shortcuts, and skips files larger than 32 MiB.
- **Formatting & minification**: JSON / JSONC / JSON5 / JSONL, SQL, and XML / HTML. Includes key-order preservation, multi-root JSON sequence support, automatic completion of truncated JSON tails in editor commands (with a status-bar notice), and selection-only formatting.
- **Plugins**: declarative JSON language asset packs (with a sample `.log` pack in `plugins/sample-pack/`) and a native Rust `Plugin` API with transactional command registration.
- **CLI (`ferrite-cli`)**: `info`, `stats`, `search`, `convert`, `bench` and `config` subcommands with structured `snake_case` error codes and documented exit codes.
- **Quality & release infrastructure**: 301 passing tests (272 unit/integration + 29 doc), CI on Windows (`fmt`, `clippy -D warnings`, `test`, release build), tagged release packaging workflow, bilingual READMEs (English / 简体中文), `CONTRIBUTING` guide and third-party license notices (`THIRD_PARTY_NOTICES.md`).
