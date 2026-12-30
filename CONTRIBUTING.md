# Contributing to Ferrite

> **English** | [简体中文](CONTRIBUTING.zh-CN.md)

Thank you for considering a contribution to Ferrite! This guide covers the local development setup, coding standards, testing expectations, and pull-request workflow.

## 1. Development environment

- Rust stable via rustup (minimum supported Rust version is declared as `rust-version = "1.80"` in the root `Cargo.toml`) and Cargo.
- An OpenGL-capable environment is required to run the desktop GUI.
- The repository uses the default crates.io registry. Contributors in mainland China may create a local `.cargo/config.toml` pointing `source.crates-io` to a mirror (e.g. `sparse+https://mirrors.tuna.tsinghua.edu.cn/crates.io-index/`). That file is listed in `.gitignore`; please do not commit personal registry mirrors.
- **Windows GNU toolchains**: `eframe 0.29` pulls in `webbrowser` through `egui-winit`, which upstream links to `shlwapi` with `raw-dylib` (requiring both `dlltool` and GNU `as`). The repository already patches `webbrowser` with `vendor/webbrowser` (a std-only, zero-`unsafe` local implementation), so minimal GNU toolchains build out of the box. `x86_64-pc-windows-msvc` works as well.

```bash
cargo build --workspace                 # debug build
cargo build --release --workspace       # release build (LTO)
cargo run -p ferrite-app -- README.md   # launch desktop app (optionally with files)
cargo run -p ferrite-cli -- --help      # run CLI
```

## 2. Pre-commit quality gates

Run these before every commit (they are the same checks CI runs):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI (`.github/workflows/ci.yml`) runs `fmt`, `clippy -D warnings`, `test --workspace` and `build --release` on `windows-latest` for every push to `main` and every pull request.

## 3. Coding standards

| Rule | Requirement |
|------|-------------|
| No panics in production | No `unwrap()`, `expect()`, `panic!`, `todo!` or `unimplemented!()` in non-test code. Tests and fixtures may use them. |
| `unsafe` discipline | The only allowed `unsafe` is the `memmap2` mapping call in `ferrite-core/src/source.rs`, documented with a `SAFETY` comment. New `unsafe` requires prior discussion and explicit safety invariants. |
| Explicit error handling | Handle every `Result` via `?`, `match` or `if let Err`; never discard `#[must_use]` return values with `let _ = ...`. |
| Error types | One `thiserror` error enum per crate with a stable `snake_case` `code()` method; public `Result`-returning functions document `# Errors`. |
| Public API docs | Every `pub` item has `///` documentation; runnable examples go in `# Examples` and run as doc tests. |
| Library/binary split | Put logic in library modules; keep `main.rs` limited to argument collection, I/O wiring and exit-code mapping. |
| Testable I/O | Accept generic `Write` or `&mut impl Write` writers in CLI/handlers so tests can assert into `Vec<u8>` without spawning processes. |
| Zero-copy first | Prefer borrowing (`Cow`, slices, `&str`); allocate only when crossing piece boundaries or lines. |
| Determinism | Sort outputs, file walks and language loading deterministically; tests must not depend on hash iteration order or absolute wall-clock timings. |
| Naming & deps | Rust naming conventions; declare dependency versions once in `[workspace.dependencies]` and add new dependencies only when clearly justified. |

When you modify user-facing CLI output, configuration fields, menus or shortcuts, update both `README.md` (English) and `README.zh-CN.md` (Chinese) along with `docs/` where applicable.

## 4. Testing requirements

- Use unit tests (inside `src/`), integration tests (`crates/*/tests/`) and doc tests (`///` examples) as appropriate.
- Cover happy paths and boundaries: empty files/lines, trailing newlines, mixed `CRLF`/`CR`/`LF`, multi-byte and CJK characters, long-line truncation, selection edge cases, encoding round-trips, invalid regexes and extended escapes.
- Assert specific error variants (`matches!(result, Err(Error::Variant { .. }))`) rather than only `is_err()`.
- Use unique temporary directories for file tests and clean them up; never read or write real user documents or the developer's real config.
- Never assert absolute durations (e.g. "must finish in <10 ms"). Use `ferrite-cli bench` to observe performance changes instead.

## 5. Common extension tasks

### 5.1 Adding a built-in language
1. Add a constructor in `crates/ferrite-syntax/src/builtins.rs` and register it in `definitions()` (or ship a JSON definition in an asset pack under `plugins/`).
2. Add lexer unit tests for keywords, strings, comments, numbers and multi-line states, plus extension/filename detection tests on `LanguageRegistry::with_builtins()`.

### 5.2 Adding a CLI subcommand
1. Add a `Command` variant and parsing branch in `crates/ferrite-cli/src/args.rs` (with tests for flags, aliases, missing/invalid values and unknown options).
2. Implement `cmd_*(..., out: &mut W) -> Result<u8, CliError>` in `commands.rs` and dispatch it from `execute`.
3. Update `HELP`, both READMEs and CLI tests asserting exit codes, stdout and error codes.

### 5.3 Adding a desktop command
1. Declare a `BuiltinCommand` in `crates/ferrite-app/src/commands.rs` and implement its handler on `FerriteApp`.
2. Wire it into menus/toolbar in `panels.rs` and (if needed) keyboard handling in `app.rs::handle_shortcuts`, plus the `SHORTCUTS` help table and docs.
3. Handle disabled/unavailable states through `command_enabled` rather than silently failing.

### 5.4 Writing a native plugin
Depend only on `ferrite-plugin` and see `crates/ferrite-text-tools/src/lib.rs` plus [docs/PLUGINS.md](docs/PLUGINS.md) (in Chinese).

## 6. Commits and pull requests

- Use [Conventional Commits](https://www.conventionalcommits.org/): `feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`. Explain *what* and *why*.
- Keep each PR focused on a single concern. Behavioral changes should include tests and documentation updates in the same PR.
- Ensure all quality gates pass and `Cargo.lock` is committed if dependencies changed (explain why in the PR description).
- Do not commit build artifacts (`target/`, `dist/`, `bench-output/`), personal configs or temporary screenshots — these are git-ignored.

## 7. License

By contributing to Ferrite, you agree that your contributions are licensed under the [MIT License](LICENSE), consistent with the project as a whole.
