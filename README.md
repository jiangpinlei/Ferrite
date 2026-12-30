<div align="center">
  <img src="assets/icon.png" alt="Ferrite notepad icon" width="96" height="96" />
  <h1>Ferrite</h1>
  <p>A fast, extensible, large-file-friendly text editor written in Rust</p>
  <p>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
    <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/rust-1.80%2B-orange.svg" alt="Rust 1.80+" /></a>
    <img src="https://img.shields.io/badge/platform-Windows-blue.svg" alt="Platform: Windows (primary)" />
  </p>
    <a href="https://github.com/jiangpinlei/Ferrite"><img src="https://img.shields.io/badge/GitHub-jiangpinlei%2FFerrite-181717?logo=github" alt="GitHub" /></a>
  </p>
  <p><strong>English</strong> | <a href="README.zh-CN.md"><strong>简体中文</strong></a> · <a href="https://github.com/jiangpinlei/Ferrite/issues">Issues</a> · <a href="https://github.com/jiangpinlei/Ferrite/releases">Releases</a></p>
</div>

Ferrite is a modern text editor built in Rust around the everyday workflows of Notepad++: fast opening of huge files, tabbed editing, syntax highlighting, powerful find & replace (including search/replace in files), code folding, formatting & minification, extensible plugins, and a companion headless CLI tool.

It is organized as a Cargo workspace that cleanly separates the document engine from the GUI. Production code avoids `unwrap()` / `expect()` / `panic!`, and contains a single documented `unsafe` block (the memory mapping call in `ferrite-core/src/source.rs` with a `SAFETY` comment).

## Highlights

- **Large files first**: UTF-8 files are opened zero-copy via `mmap`; the line index is built in one `memchr2` pass. Edits use a Piece Table that appends to an add buffer instead of moving original bytes, and undo/redo stores precise inverse operations rather than full-document snapshots.
- **Editing experience**: tabs (dirty dot, middle-click close, `Ctrl+Tab`), toolbar, recent files, session restore, drag-and-drop, merged undo/redo, word/line/page cursor movement, Tab/Shift+Tab indentation, duplicate/delete/move line, line comment toggle, upper/lowercase, bracket auto-closing and matching highlight, word deletion, line-number selection, bookmarks. Indentation width, tab-vs-spaces style, quote auto-closing and smart newline indentation adapt to the detected file type.
- **Column (rectangular) mode**: `Alt` + drag, or toggle Column Mode from the toolbar / status bar / menu. Type, `Tab`, `Enter`, `Backspace`/`Delete`, copy, cut and paste operate across every selected line. Multi-line edits are applied in a single engine `replace_many` batch and undo as one step.
- **Find & replace**: a movable, Notepad++-style four-tab dialog (Find, Replace, Find in Files, Mark) with Normal / Extended (`\n`, `\r`, `\t`, `\xHH`, `\u{...}` escapes) / Regex (`$1` or `${name}` capture references, "match newline") modes, direction, match whole word, match case, wrap around, "in selection" scope, find/count, find in all open files (up to 2,000 listed hits), replace / replace all in one undo step, and 12-entry deduplicated history dropdowns. Find & Replace in Files skips VCS/dependency folders, caps single files at 8 MiB, writes changes atomically, and reloads unmodified open tabs.
- **Language detection & syntax**: 30 built-in language definitions (Plain Text, Rust, C, C++, C#, Python, JavaScript, TypeScript, JSON, TOML, Markdown, HTML, XML, CSS, Go, Java, Kotlin, Swift, Ruby, PHP, Lua, Shell, PowerShell, Batch, SQL, YAML, INI, Diff, Dockerfile, Makefile). Files are matched by filename and extension automatically; the JSON family covers `.json`, `.jsonc`, `.json5`, `.jsonl`, `.ndjson`, `.geojson`, `.topojson`, `.webmanifest`, `.har`, `.ipynb`, `.code-workspace`, `.jsonld` and special filenames such as `.eslintrc`, `.prettierrc` and `composer.lock`, with comment highlighting and JSONC/JSON5 syntax support. Language packs can also be loaded from JSON without recompiling.
- **Markdown rich-text editing**: Markdown tabs render as formatted rich text while the underlying file stays plain source — headings scale by level, `**bold**`/`*italic*`/`~~strike~~`/`` `code` ``/links/lists/blockquotes/fenced code blocks are styled, and markup markers are hidden on every line except the caret line, which reveals them dimmed for direct editing. Toggle with the status-bar `富文本` chip, *View → 切换 Markdown 富文本* or the command palette (`view.toggle_markdown_rich`); formatting is incremental, virtualized to the viewport and skipped for files above the highlight size limit.
- **Code folding**: per-language folding strategies (braces, indentation, markup tags, Markdown headings), ignoring braces inside strings and comments, matching HTML/XML tag pairs while skipping void elements, and folding SQL parenthesized blocks. Handles `LF`, `CRLF` and `CR` line endings accurately. Click the `−`/`+` boxes in the 20 px fold gutter (with guide lines to the block end), use `Ctrl+Shift+[` for the current block, `Ctrl+Alt+[` / `Ctrl+Alt+]` or the toolbar buttons for fold all / unfold all. Files larger than 32 MiB skip folding scans to keep opening fast.
- **Format & minify**: `Ctrl+Alt+F` to format, `Ctrl+Alt+M` to minify, or click the toolbar buttons. Supports JSON / JSONC / JSON5 / JSONL (line-by-line), **SQL**, and **XML / HTML**, using the language's indent style and the document's line endings.
  - JSON keeps key order and supports comments, trailing commas, single quotes and unquoted keys.
  - Multi-root JSON value sequences (e.g. `{...}, {...}`) format cleanly.
  - Truncated JSON tails are automatically completed when possible (the status bar notes `已自动补全不完整的末尾` / auto-completed incomplete tail); strict library functions `format_json` / `minify_json` never auto-repair.
  - SQL formatting breaks clauses, indents `AND`/`OR`, preserves string literals and keywords, and minification strips comments and extra whitespace.
  - Non-empty selections format only the selected range; full-document formatting undoes in one step and reports syntax errors with line/column in the status bar.
- **Desktop UI**: built on `egui`/`eframe` (OpenGL) with a custom virtualized editor view, flat compact styling, a 28-icon tinted vector toolbar (including fold all / unfold all / format / minify), 9 menus with custom vector icons and toggle checkmarks, custom tab bar, rich status bar, lazy-loaded folder workspace sidebar, preferences window, command palette (`Ctrl+Shift+P`), dark/light themes, and a custom notepad icon embedded as a native Windows executable resource and window icon.
- **Encodings**: detection, decoding and round-trip saving for UTF-8, UTF-8 with BOM, UTF-16 LE/BE, GB18030, Big5, Shift_JIS, EUC-KR and Windows-1252, plus LF / CRLF / CR line-ending conversion.
- **Extensible**: every user action is a command. Supports declarative asset packs (`plugin.json` + `languages/*.json`) and native Rust plugins implementing `Plugin` with transactional command registration.

## Project structure

```text
Ferrite/
├── crates/
│   ├── ferrite-core/       Document engine: mmap source, Piece Table, line index, undo, encodings, search
│   ├── ferrite-syntax/     Data-driven lexer and language registry (30 built-in languages)
│   ├── ferrite-plugin/     Command registry, plugin host, PluginContext, asset pack discovery
│   ├── ferrite-text-tools/ Reference native plugin: stats, line tools, JSON/SQL/XML/HTML format & minify
│   ├── ferrite-config/     Persistent, validated user settings with atomic save
│   ├── ferrite-app/        Desktop GUI (egui/eframe) and custom editor view
│   └── ferrite-cli/        Headless CLI and benchmark harness
├── plugins/sample-pack/    Example asset pack adding syntax highlighting for `.log` files
├── vendor/webbrowser/      Minimal std-only local replacement for `webbrowser` (MIT, zero unsafe)
├── assets/                 Application icon sources (ICO, PNG, RGBA)
├── scripts/                Helper scripts (pure-Python icon generator)
├── docs/                   Architecture, plugins and performance notes (in Chinese)
└── .github/workflows/      CI quality gates and tagged release packaging
```

Dependency direction:

```text
ferrite-app ──► ferrite-core, ferrite-syntax, ferrite-plugin, ferrite-text-tools, ferrite-config
ferrite-cli ──► ferrite-core, ferrite-config
ferrite-text-tools ──► ferrite-plugin
ferrite-plugin ──► ferrite-syntax
ferrite-syntax, ferrite-config ──► (general-purpose utility crates only)
```

## Quick start

Prerequisites: Rust stable (MSRV `1.80`) and Cargo, plus an OpenGL-capable environment for the GUI.

**Windows** is the primary development and CI-tested platform (`x86_64-pc-windows-msvc` and `x86_64-pc-windows-gnu` are both supported). The GUI is built on cross-platform `egui`/`eframe` and can also be built from source on Linux (install GTK3/OpenGL development packages, e.g. `libgtk-3-dev libgl1-mesa-dev` on Debian/Ubuntu) and macOS, though those platforms are not yet covered by CI.

```bash
# Build all release binaries
cargo build --release --workspace

# Launch the desktop editor (optionally pass file paths)
cargo run --release -p ferrite-app -- README.md

# Run the CLI
cargo run --release -p ferrite-cli -- --help
cargo run --release -p ferrite-cli -- bench --size-mib 64
```

Binaries are written to `target/release/` (or `$CARGO_TARGET_DIR/release/` if that variable is set). Prebuilt Windows executables are published as zip archives on **GitHub Releases**.

### Build notes

- Crates are fetched from the default crates.io registry. If you are in mainland China and want a faster mirror, create a local `.cargo/config.toml` pointing `source.crates-io` to a mirror such as Tsinghua's sparse index (`sparse+https://mirrors.tuna.tsinghua.edu.cn/crates.io-index/`). This file is git-ignored so local mirrors never affect other contributors or CI.
- **Why `vendor/webbrowser`?** `eframe 0.29` pulls in `webbrowser 1.2` via `egui-winit`. Upstream declares `shlwapi` with `kind = "raw-dylib"`, which requires both `dlltool` and GNU `as` on minimal `x86_64-pc-windows-gnu` toolchains (some only ship `dlltool`). `vendor/webbrowser` is a safe, std-only local implementation of `open()` that launches URLs without invoking a shell. It is wired in via `[patch.crates-io]` and leaves all GUI behavior unchanged.
- **Icon regeneration**: `python scripts/generate_icon.py` (standard library only) regenerates `assets/icon.ico`, `assets/icon.png` and `assets/icon_64.rgba`. `crates/ferrite-app/build.rs` embeds the multi-size ICO into Windows executables as native `RT_ICON` / `RT_GROUP_ICON` resources without needing `rc.exe` or `windres`.

## Command-line tool (`ferrite-cli`)

`ferrite-cli` uses hand-written argument parsing (no CLI framework overhead) and starts fast, making it suitable for scripts and benchmarks.

| Subcommand | Description |
|------------|-------------|
| `info [--json] <FILE>...` | Bytes, document length, line count, encoding, line endings, mmap status, piece count and decode-error flag |
| `stats [--json] <FILE>` | Single-pass streaming count of bytes, lines, characters and words |
| `search [options] <QUERY> <FILE>...` | Search matches; `-s` case-sensitive, `-w` whole word, `-E` regex, `-m N` per-file limit, `-c` count only, `-l` files-with-matches, `--json` NDJSON |
| `convert [options] <INPUT> <OUTPUT>` | Encoding and line-ending conversion; `--encoding`, `--line-ending`, `-q` |
| `bench [--size-mib N] [--json] [FILE]` | Benchmark open, stats scan, first-screen read, random access and full-text search; generates a deterministic `N` MiB sample when `FILE` is omitted |
| `config <path\|show>` | Print the config file path or the effective configuration JSON |

```bash
ferrite-cli info --json notes.txt
ferrite-cli search -s -w "TODO" src/*.rs
ferrite-cli search -c "needle" large.log
ferrite-cli convert --encoding utf-8-bom --line-ending crlf in.txt out.txt
ferrite-cli bench --size-mib 64
```

Exit codes: `0` on success (`search`: at least one match), `1` on runtime failure (`search`: no matches), `2` for command-line usage errors. Errors print to stderr as `ferrite-cli: error[<code>]: <message>` with a stable `snake_case` code.

## Desktop interface

![Main window](docs/images/main-window.png)

- **Menus**: File, Edit, Search, View, Encoding, Language, Plugins, Settings, Help. Dropdown rows are custom-painted (22 px height, 14 px vector icons, right-aligned shortcuts, vector checkmarks on toggles).
- **Toolbar**: 28 custom 16 px two-tone vector icons in 22 px compact buttons, grouped into Files/Run | Clipboard | Undo/Redo | Find/Replace | Fold All/Unfold All | Format/Minify | View toggles | Zoom | Sidebar/Theme/Settings/Command Palette/Fullscreen, with tooltips and disabled states.
- **Run current file**: the green Play toolbar button, *File → Run Current File*, the command palette or `F5` runs the active tab (unsaved edits are saved first; untitled documents prompt for a save location). HTML / HTM opens directly in the system default browser, while CMD / BAT, Shell (`.sh` / `.bash` / `.zsh`; on Windows via Git Bash when bash is installed), PowerShell, Python, Node.js, Ruby, PHP and Lua scripts open an in-app **working console** that shows the working directory, command line, live stdout/stderr (stderr in red, ANSI escapes stripped) and exit code, with Stop, Clear and Copy Output buttons. Extensionless scripts are detected from their shebang; SSH remote files cannot be run directly and show a hint.
- **Session snapshot & backups** (like Notepad++): closing the window keeps every open tab, including untitled documents and unsaved edits, in `%APPDATA%/Ferrite/backup` so the next launch restores them exactly as they were (tab order, active tab, dirty markers, caret line/column and scroll position). Saving, discarding or closing a tab removes its backup; a crash still recovers the latest automatic backup.
- **Context menus**: Notepad++-inspired right-click menus for the editor, tab bar and workspace sidebar. Right-clicking the editor places the caret at the pointer (keeping an existing selection when right-clicking inside it) and opens a custom popup that flips upward near the bottom edge, with grouped submenus (case/indent, line operations, folding/bookmarks, formatting, search/navigation, path copy), vector icons, shortcut hints and enabled/toggle states. Tab and sidebar menus offer save/reload/close variants, reveal in Explorer, and full-path / filename / directory copy. Both the local workspace explorer and the SSH remote explorer expose full file management: new file / new folder, rename, cut / copy / paste, move to…, copy to…, delete (with tab-impact confirmation and recursive folders), refresh, and copy path / name / directory; the remote explorer additionally uploads local files or folders, downloads files or folders, deletes saved connections, and streams recursive copies directly over SFTP. Open tabs follow renamed or moved files, and `F2` / `Delete` / `Ctrl+C/X/V` work while the pointer is over the sidebar.
- **Find/Replace dialog**: draggable floating window with Find, Replace, Find in Files and Mark tabs, option chips, mode selectors, history dropdowns and clickable result lists.

![Find & Replace](docs/images/find-replace.png)
![Find in Files](docs/images/find-in-files.png)
![Column mode](docs/images/column-mode.png)
![Folding](docs/images/folding.png)
![Formatting](docs/images/formatting.png)
![Markdown rich-text editing](docs/images/markdown-rich.png)

### Keyboard shortcuts

| Action | Shortcut |
|--------|----------|
| New / Open / Save | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` |
| Save As / Save All | `Ctrl+Shift+S` / File menu |
| Close tab / Reload | `Ctrl+W` / `Ctrl+R` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Y` or `Ctrl+Shift+Z` |
| Cut / Copy / Paste / Select All | `Ctrl+X` / `Ctrl+C` / `Ctrl+V` / `Ctrl+A` |
| Delete word left / right | `Ctrl+Backspace` / `Ctrl+Delete` |
| Find / Replace | `Ctrl+F` / `Ctrl+H` |
| Find next / previous | `F3` / `Shift+F3` |
| Find in Files | `Ctrl+Shift+F` |
| Go to line | `Ctrl+G` |
| Command palette | `Ctrl+Shift+P` |
| Duplicate line / Delete line | `Ctrl+D` / `Ctrl+Shift+L` |
| Move line up / down | `Ctrl+Shift+Up` / `Ctrl+Shift+Down` |
| Toggle line comment | `Ctrl+/` |
| Fold / unfold current block | `Ctrl+Shift+[` |
| Fold all / Unfold all | `Ctrl+Alt+[` / `Ctrl+Alt+]` |
| Format document / Minify document | `Ctrl+Alt+F` / `Ctrl+Alt+M` |
| Uppercase / Lowercase | `Ctrl+Shift+U` / `Ctrl+U` |
| Toggle / Next / Previous bookmark | `Ctrl+F2` / `F2` / `Shift+F2` |
| Zoom in / out / reset font size | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` (or `Ctrl` + mouse wheel) |
| Indent / Outdent | `Tab` / `Shift+Tab` |
| Switch tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Fullscreen | `F11` |
| Column (rectangular) selection | `Alt` + drag, or drag with Column Mode enabled |
| Adjust / exit column selection | Arrow keys / `Home` / `End` in column mode, `Esc` to exit |

## Configuration

Configuration is stored at:

- Windows: `%APPDATA%/Ferrite/config.json`
- Linux / macOS: `$XDG_CONFIG_HOME/ferrite/config.json` or `~/.config/ferrite/config.json`

Missing or corrupt files safely fall back to defaults (a corrupt file reports a non-fatal startup notice).

Session state lives next to the config: `session.json` records the tab list (including untitled tabs, dirty flags, caret offsets and backup names) and `backup/*.bak` holds the edited contents of dirty buffers. Dirty buffers are backed up automatically about 0.7 s after typing stops (and at least every 4 s while typing continues), flushed on exit and removed once a tab is saved, discarded or closed. After a crash the last snapshot is restored on the next launch.

| Field | Default | Description |
|-------|---------|-------------|
| `font_size` | `15.0` | Editor font size in logical pixels (10–36) |
| `tab_width` | `4` | Tab width (1–16) |
| `show_line_numbers` | `true` | Show line-number gutter |
| `syntax_highlighting` | `true` | Enable syntax highlighting |
| `highlight_limit_bytes` | `4194304` | Disable highlighting by default above this file size (64 KiB–256 MiB) |
| `large_file_threshold_bytes` | `16777216` | Large-file mode indicator threshold |
| `restore_session` | `true` | Notepad++-style session snapshot: keep and restore every open tab (order, active tab, untitled buffers), unsaved edits from `backup/`, and caret/scroll positions. Closing the window writes the snapshot and exits without prompting; a blank tab is created when no session was recorded (never opens the recent-files list) |
| `session_files` | `[]` | Legacy file-only session list (fallback when `session.json` is absent), in tab order (up to 64 entries) |
| `session_active` | `0` | Index of the active tab within `session_files` |
| `recent_files` | `[]` | Recently opened files (up to 12 entries, managed independently of the session) |

## Plugins

- **Asset packs (no compilation)**: drop a folder containing `plugin.json` and optional `languages/*.json` into `%APPDATA%/Ferrite/plugins/` (Windows) or `~/.config/ferrite/plugins/` (Linux/macOS). See `plugins/sample-pack` for a `.log` syntax pack.
- **Native plugins**: implement `ferrite_plugin::Plugin<C>` and register commands on `CommandRegistry` (registered transactionally, rolled back on error). Host capabilities such as active-document read/write and status-bar messages are exposed through `PluginContext`, so plugins can be unit-tested without any GUI types. See [docs/PLUGINS.md](docs/PLUGINS.md) (in Chinese).

## Performance

Measured with `ferrite-cli bench` (release build, LTO, `codegen-units = 1`, warm file cache, steady-state):

| File | Open (mmap + line index) | Full stats scan | First 50 lines | 1,000 random accesses | Full-text search `needle` |
|------|-------------------------|-----------------|----------------|-----------------------|---------------------------|
| 64 MiB / 1,147,691 lines | 60.1 ms | 62.6 ms (1023.6 MiB/s) | 0.011 ms | 0.6 ms | 7.8 ms (8239.9 MiB/s, 11,831 hits) |
| 256 MiB / 4,589,799 lines | 236.5 ms | 253.0 ms (1011.6 MiB/s) | 0.013 ms | 0.9 ms | 31.3 ms (8111.4 MiB/s, 47,317 hits) |

- Median cold-start time: `ferrite-cli --version` 15.3 ms; `ferrite --version` (no window) 77.7 ms.
- Release binary size (Windows): `ferrite-cli.exe` ~1.95 MiB (2,043,904 bytes), `ferrite.exe` ~6.25 MiB (6,552,064 bytes including the embedded notepad icon and Markdown rich-text mode).
- Markdown rich-text projection runs at ~94 MiB/s (0.78 µs per typical line); moving the caret only re-projects the old and new caret lines.
- Scanning folding regions on a real 24.3 MB SQL file takes ~32 ms (201 fold regions). Numbers vary by roughly ±15% depending on background load. Details and reproduction steps: [docs/PERFORMANCE.md](docs/PERFORMANCE.md) (in Chinese).

## Quality & testing

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The workspace currently passes **301 tests** (272 unit/integration tests + 29 doc tests, 0 failures), covering the document engine, encodings, undo/redo merging, search modes and range operations, atomic file replacement, column-mode geometry, editor view projections and highlight caching, folding scanners (including CRLF/CR line endings and string/comment skipping), JSON/SQL/XML/HTML formatting & minification (including multi-root sequences and truncated-tail recovery), and CLI parsing and exit codes. See [CONTRIBUTING.md](CONTRIBUTING.md) for the coding rules (zero panic macros in production code, a single documented `unsafe` mmap call, and structured error codes).

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Architecture, data model, algorithms and extension points (in Chinese)
- [docs/PLUGINS.md](docs/PLUGINS.md) — Asset pack format, language definition schema and native plugin API (in Chinese)
- [docs/PERFORMANCE.md](docs/PERFORMANCE.md) — Performance design, benchmark data and reproduction commands (in Chinese)
- [CONTRIBUTING.md](CONTRIBUTING.md) / [CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md) — Contribution guide (English / 简体中文)
- [CHANGELOG.md](CHANGELOG.md) — Release history

## Contributing & community

Contributions are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) and abide by the [Code of Conduct](CODE_OF_CONDUCT.md). To report a security vulnerability, please follow [SECURITY.md](SECURITY.md) rather than opening a public issue.

## License & third-party notices

Ferrite is released under the **MIT License** — see [LICENSE](LICENSE). The application icon and artwork are original to Ferrite and also licensed under MIT.

Third-party Rust dependencies use permissive licenses (MIT, Apache-2.0, BSD-3-Clause or Unlicense). Required third-party copyright notices (including the WHATWG BSD-3-Clause notice for `encoding_rs`) are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). Special thanks to the `egui`/`eframe`, `memmap2`, `regex`, `encoding_rs` and wider Rust open-source communities.
