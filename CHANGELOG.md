# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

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
