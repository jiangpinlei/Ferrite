# 参与 Ferrite 开发

> [English version](CONTRIBUTING.md) | **简体中文**

感谢愿意改进 Ferrite！本文说明本地开发、编码规范、测试要求与提交前检查。

## 1. 开发环境

- Rust stable（根 `Cargo.toml` 声明 `rust-version = "1.80"`）与 Cargo。
- 运行桌面应用需要可用的图形环境与 OpenGL 驱动。
- 仓库默认使用官方 crates.io。如需国内镜像加速，可在本地创建 `.cargo/config.toml` 配置（该文件已加入 `.gitignore`，请勿提交个人镜像配置），提交 PR 前确认没有改动仓库级依赖源。
- **Windows GNU 工具链提示**：`eframe 0.29` 通过 `egui-winit` 引入 `webbrowser`，上游在 Windows 上使用 `raw-dylib` 链接 `shlwapi`，需要完整的 `dlltool` + GNU `as`。仓库已用 `vendor/webbrowser`（零 `unsafe`、仅标准库的本地实现）通过 `[patch.crates-io]` 替换它，因此普通 GNU 工具链无需额外安装 `as.exe` 即可构建。Windows 上使用 `x86_64-pc-windows-msvc` 工具链同样受支持。

```bash
cargo build --workspace                 # debug 构建
cargo build --release --workspace       # release 构建（LTO）
cargo run -p ferrite-app                # 启动桌面程序（可追加文件路径）
cargo run -p ferrite-cli -- --help      # 运行 CLI
```

## 2. 提交前检查（质量门禁）

每次提交前至少运行：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

如仓库位于 rust-best-practices 技能环境中，再运行完整门禁（含源码 `unwrap/expect/panic!/unsafe` 扫描）：

```bash
python <rust-best-practices>/scripts/rust_check.py .
```

CI（`.github/workflows/ci.yml`）在 Windows 上执行 `fmt`、`clippy -D warnings`、`test --workspace` 与 `build --release --workspace`，与本地门禁一致。

## 3. 编码规范

本项目遵循 rust-best-practices 的硬性规则：

| 规则 | 要求 |
|------|------|
| 生产代码零 panic | 禁止 `unwrap()`、`expect()`、`panic!`、`todo!`、`unimplemented!()`；测试模块与测试夹具中允许使用 |
| 零 `unsafe` | 除 `ferrite-core/src/source.rs` 中带 `SAFETY` 说明的 `mmap` 调用外不得引入 `unsafe`；新增 `unsafe` 需先讨论并逐条写明安全前提 |
| 显式错误处理 | 所有 `Result` 通过 `?`、`match` 或 `if let Err` 处理，禁止用 `let _ =` 丢弃 `must_use` 返回值 |
| 错误类型 | 每个 crate 使用 `thiserror` 单一错误枚举，提供稳定的 `snake_case` `code()`；`Result` 返回函数带 `# Errors` 文档段 |
| 公开 API 文档 | 所有 `pub` 项有 `///` 文档；可运行示例放在 `# Examples` 中并作为文档测试运行；crate 级文档含示例 |
| lib/bin 分离 | 逻辑放在库（`lib.rs` 及模块）中，`main.rs` 只做参数收集、输出与退出码映射 |
| 可测试 I/O | 命令行/数据处理入口使用泛型或 `dyn Write`，便于用 `Vec<u8>` 做无进程测试 |
| 零拷贝优先 | 借用优先（`Cow` / 切片 / `&str`），只有跨 Piece 或跨行时才分配 |
| 确定性 | 输出排序、文件遍历、语言加载均按确定顺序；测试不依赖哈希遍历顺序或绝对耗时 |
| 命名 | 类型 `CamelCase`、函数/变量/模块 `snake_case`、常量 `SCREAMING_SNAKE_CASE` |
| 依赖纪律 | 只引入必要 crate，并在 `Cargo.toml`/文档中说明用途；版本在 workspace 统一声明 |

### 错误码清单（节选）

| 来源 | 典型错误码 |
|------|-----------|
| `ferrite-core` | `io_error`、`out_of_bounds`、`invalid_range`、`not_char_boundary`、`line_out_of_bounds`、`invalid_utf8`、`invalid_pattern`、`missing_path`、`invalid_column` |
| `ferrite-syntax` | `invalid_definition`、`duplicate_language`、`io_error`、`json_error` |
| `ferrite-plugin` | `duplicate_command`、`invalid_manifest`、`io_error`、`json_error` |
| `ferrite-config` | `io_error`、`json_error` |
| `ferrite-app` | `app_launch_failed`、`app_io_failed` |
| `ferrite-cli` | `usage_error`、`unknown_option`、`missing_value`、`invalid_value`、`missing_argument`、`unknown_subcommand`、`non_utf8_argument`、`bench_setup_failed`（并转发 `ferrite-core` / `ferrite-config` 的错误码） |

## 4. 测试要求

- **三层测试**：单元测试（模块内 `#[cfg(test)]`）、集成测试（`crates/*/tests/`）、文档测试（`///` 示例）。
- 每个公开函数至少一个正向用例；每个错误变体至少被一个测试触达（用 `matches!(result, Err(Error::Variant { .. }))` 断言，而不是只看 `is_err()`）。
- 核心算法覆盖正反路径与边界矩阵：空文档/空行/末尾换行、CRLF/CR/LF 混合、多字节与 CJK、超长行截断、选区起点等于终点、行索引增量与全量重建一致、撤销合并边界、编码往返、正则特殊字符与非法模式。
- 文件相关测试使用系统临时目录下的唯一路径，并在结束时清理；不读写用户真实文件或真实配置。
- 不写依赖绝对耗时的断言（如“必须小于 10 ms”），性能用 `ferrite-cli bench` 观测；测试只验证结构与不变量。
- 修改 CLI 输出格式或配置字段时同步更新 `docs/`、`README.md` 与 `README.zh-CN.md`，并调整对应断言。

## 5. 常见扩展任务

### 5.1 新增内置语言

1. 在 `crates/ferrite-syntax/src/builtins.rs` 增加一个构造器函数（参考 `rust`/`python`）并在 `definitions()` 中注册，或在 `plugins/*/languages/*.json` 中提供 JSON 定义（无需重编译）。
2. 为词法规则补充 `crates/ferrite-syntax/src/lexer.rs` 的单元测试（关键字、字符串、注释、数字、跨行状态）。
3. 如为内置语言，补充 `LanguageRegistry::with_builtins()` 的检测测试（扩展名/文件名 → 语言 id）。

### 5.2 新增 CLI 子命令

1. 在 `crates/ferrite-cli/src/args.rs` 的 `Command` 枚举加变体，实现解析函数并在 `parse()` 中分派；为参数、别名、缺值/非法值/未知选项写测试。
2. 在 `crates/ferrite-cli/src/commands.rs`（或新模块）实现 `cmd_*<W: Write>(..., out: &mut W) -> Result<u8, CliError>`，让 `execute` 分派。
3. 同步更新 `HELP` 文本、`README.md` 与 `README.zh-CN.md` 的 CLI 表格及 `docs/` 中相关说明。
4. 用临时文件写端到端测试，断言退出码、stdout 内容与错误码。

### 5.3 新增内置命令（桌面端）

1. 在 `crates/ferrite-app/src/commands.rs` 的 `BUILTIN_COMMANDS` 中声明 `BuiltinCommand { id, title, category, shortcut, action }`，并实现对应的 `FerriteApp::cmd_*` 方法。
2. 在 `crates/ferrite-app/src/panels.rs` 的对应菜单中调用 `menu_command(ui, self, "your.command.id")`。
3. 如需快捷键，在 `app.rs::handle_shortcuts` 中按修饰键优先级添加匹配，并同步 `SHORTCUTS` 帮助表与文档。
4. 命令应通过 `self.command_enabled(id)` / 状态检查处理“无活动文档”等场景，避免静默失败。

### 5.4 编写原生插件

参考 [docs/PLUGINS.md](docs/PLUGINS.md) 与 `crates/ferrite-text-tools/src/lib.rs`：只依赖 `ferrite-plugin`，用 `CommandRegistry` 注册命令，用 mock `PluginContext` 做单测。

## 6. 提交与 Pull Request

- 提交信息建议使用 Conventional Commits 风格（`feat:`、`fix:`、`docs:`、`refactor:`、`test:`、`chore:`），说明“做了什么”和“为什么”。
- 一个 PR 聚焦一件事；包含行为变化时同时更新测试与文档。
- 提交前确认 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全部通过；若改动了依赖，检查 `Cargo.lock` 变更并说明理由。
- 不要提交构建产物、个人配置或 `.ferrite-bench/` 等临时目录（已在 `.gitignore` 中忽略）。

## 7. 许可

贡献的代码默认以 MIT 许可发布，与项目根目录 `LICENSE` 一致。
