# Ferrite 插件与扩展指南

Ferrite 提供两条互补的扩展路径：

1. **声明式资源包**：只需在用户插件目录放置 JSON 文件，无需编译即可新增或覆盖语言定义。
2. **原生插件**：用 Rust 实现 `ferrite_plugin::Plugin<C>`，向宿主贡献命令；命令自动出现在菜单、命令面板，并可由宿主或测试通过 id 执行。

无论哪种方式，插件都不应依赖 GUI 类型：原生插件只依赖 `ferrite-plugin`（以及运行时需要的其他纯逻辑 crate），因此可以在没有窗口环境的单元测试中运行。

---

## 一、资源包（无需编译）

### 1.1 安装位置与目录结构

用户插件目录由 `ferrite_config::user_plugins_dir()` 确定：

- Windows：`%APPDATA%/Ferrite/plugins/`
- Linux / macOS：`$XDG_CONFIG_HOME/ferrite/plugins/` 或 `~/.config/ferrite/plugins/`

每个一级子目录是一个资源包，结构如下：

```text
<plugins-dir>/
└── sample-pack/
    ├── plugin.json          # 必需：资源包清单
    └── languages/           # 可选：语言定义目录
        └── log.json
        └── ...
```

启动时应用会调用 `discover_asset_packs` 扫描该目录：

- 按目录名升序处理；忽略没有 `plugin.json` 的子目录；
- 清单非法（JSON 解析失败或必填字段为空）时记录错误并跳过该包，其他包继续加载；
- 扫描错误、语言加载错误会收集到启动提示（`startup_notes`）中，并在界面状态/提示区展示错误与稳定错误码；
- `languages/` 下的 `*.json` 按文件名排序加载，非法或重复定义不会阻止其他文件；`id` 与内置语言重复时会**替换**内置定义（`register_or_replace`），因此语言包可以定制现有语言。

仓库自带示例包 `plugins/sample-pack`，复制到用户插件目录即可生效：

```bash
# Windows (Git Bash)
mkdir -p "$APPDATA/Ferrite/plugins"
cp -r plugins/sample-pack "$APPDATA/Ferrite/plugins/"
```

加载后，`.log` 文件会按 `log` 语言高亮 `TRACE`/`INFO`/`ERROR` 等关键字。

### 1.2 `plugin.json` 清单

`AssetPackManifest` 字段（`serde` 反序列化）：

| 字段 | 类型 | 必填 | 默认值 | 说明 |
|------|------|------|--------|------|
| `id` | string | 是 | — | 资源包稳定标识，非空 |
| `name` | string | 是 | — | 展示名称，非空 |
| `version` | string | 是 | — | 语义化版本字符串，非空 |
| `description` | string | 否 | `""` | 描述，插件管理窗口中显示 |
| `author` | string | 否 | `""` | 作者或组织 |
| `enabled` | bool | 否 | `true` | 设为 `false` 时跳过该包的语言加载 |

示例（即 `plugins/sample-pack/plugin.json`）：

```json
{
  "id": "sample-pack",
  "name": "Sample Language Pack",
  "version": "1.0.0",
  "description": "示例资源包：为 Ferrite 增加 .log 日志文件的语法高亮（无需重新编译）",
  "author": "Ferrite Contributors",
  "enabled": true
}
```

### 1.3 `languages/*.json` 语言定义

每个 JSON 文件对应一个 `LanguageDefinition`，除 `id`、`name` 外的字段都有默认值：

| 字段 | 类型 | 默认值 | 说明 |
|------|------|--------|------|
| `id` | string | —（必填） | 语言唯一标识（如 `log`），不区分大小写匹配 |
| `name` | string | —（必填） | 展示名称 |
| `extensions` | string[] | `[]` | 小写扩展名，不带点；重复扩展名会被校验拒绝 |
| `filenames` | string[] | `[]` | 精确文件名（大小写不敏感），如 `Dockerfile` |
| `flavor` | string | `generic` | `plain`、`generic`、`markdown`、`markup` |
| `line_comments` | string[] | `[]` | 行注释起始标记，如 `["//"]` |
| `block_comment` | object? | `null` | `{ "start": "/*", "end": "*/", "nested": false }` |
| `keywords` | string[] | `[]` | 关键字 → `keyword` |
| `types` | string[] | `[]` | 类型名 → `type` |
| `constants` | string[] | `[]` | 常量 → `constant` |
| `builtins` | string[] | `[]` | 内建函数/宏 → `builtin` |
| `case_insensitive` | bool | `false` | 关键字/类型等是否忽略大小写（如日志、SQL） |
| `string_delimiters` | string[] | `[]` | 单字符字符串定界符，如 `["\"", "'"]`；多字符或空字符串会被拒绝 |
| `triple_quotes` | bool | `false` | 识别 Python 风格三引号跨行字符串 |
| `indent_width` | number? | `null` | 打开该语言文件时自动应用的缩进宽度（1–16；`null` 表示沿用首选项默认 Tab 宽度） |
| `indent_with_tabs` | bool | `false` | 缩进使用 Tab 字符还是空格（如 Go/Makefile 为 `true`） |
| `fold` | string | `brace` | 折叠策略：`none`、`brace`（花括号）、`indent`（缩进块）、`markup`（HTML/XML 标签）、`markdown`（标题层级） |

词法分析器还会自动把“标识符后跟 `(`”识别为 `function`，并根据 `flavor` 处理 Markdown 标题/链接/代码围栏或 HTML/XML 标签；`indent_width` / `indent_with_tabs` / `fold` 会在打开、切换语言与另存文件时自动应用到编辑器的缩进与智能换行行为，并决定折叠槽可折叠区域。`TokenKind` 的完整集合：`plain`、`keyword`、`type`、`constant`、`builtin`、`string`、`number`、`comment`、`operator`、`punctuation`、`function`、`attribute`、`heading`、`link`。

示例（`plugins/sample-pack/languages/log.json`）：

```json
{
  "id": "log",
  "name": "Log File",
  "extensions": ["log"],
  "flavor": "generic",
  "line_comments": ["#"],
  "string_delimiters": ["\"", "'"],
  "case_insensitive": true,
  "keywords": ["TRACE", "DEBUG", "INFO", "WARN", "WARNING", "ERROR", "FATAL", "CRITICAL"],
  "types": ["HTTP", "HTTPS", "TCP", "UDP", "GRPC"],
  "constants": ["true", "false", "null", "none"]
}
```

### 1.4 校验与错误码

语言定义在 `LanguageDefinition::validate()` / 编译期被校验，常见拒绝原因：空 `id` 或 `name`、重复扩展名、空或长度大于 1 的字符串定界符、定界符为换行符。错误类型与代码：

| 错误 | `code()` | 触发场景 |
|------|----------|----------|
| `SyntaxError::InvalidDefinition` | `invalid_definition` | 定义字段非法 |
| `SyntaxError::DuplicateLanguage` | `duplicate_language` | `register` 时 id 冲突（语言包使用替换接口，不会触发） |
| `SyntaxError::Io` | `io_error` | 语言目录或文件读取失败 |
| `SyntaxError::Json` | `json_error` | JSON 解析失败 |
| `PluginError::InvalidManifest` | `invalid_manifest` | 清单缺少必填字段 |
| `PluginError::Io` | `io_error` | 插件目录/清单读取失败 |
| `PluginError::Json` | `json_error` | 清单 JSON 非法 |
| `PluginError::DuplicateCommand` | `duplicate_command` | 原生插件注册了重复命令 id |

---

## 二、原生插件（Rust）

原生插件通过 `ferrite-plugin` 的命令与宿主 API 接入。当前版本中，原生插件需要编译链接进宿主（应用内置了参考插件 `ferrite_text_tools::TextToolsPlugin`）；插件宿主接口已按泛型上下文设计，为后续动态加载预留边界。

### 2.1 最小示例

```rust
use ferrite_plugin::{
    Command, CommandRegistry, Plugin, PluginContext, PluginError, PluginManifest,
};

struct ShoutPlugin;

impl<C: PluginContext> Plugin<C> for ShoutPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest::new("example.shout", "Shout", "1.0.0")
            .with_description("把选中的文档内容整体转为大写")
            .with_author("Example")
    }

    fn register(&self, registry: &mut CommandRegistry<C>) -> Result<(), PluginError> {
        registry.register(Command::new(
            "example.shout.upper",
            "转为大写",
            "示例",
            None,
            |ctx: &mut C| {
                let Some(text) = ctx.active_text() else {
                    ctx.set_status_message("没有打开的文档");
                    return;
                };
                ctx.replace_active_text(&text.to_uppercase());
                ctx.set_status_message("已转为大写");
            },
        ))
    }
}
```

接入宿主（与 `ferrite-app` 注册 `TextToolsPlugin` 的方式相同）：

```rust
use ferrite_plugin::PluginHost;

let mut host = PluginHost::new();
if let Err(err) = host.register_plugin(&ShoutPlugin) {
    eprintln!("插件加载失败：{}（{}）", err, err.code());
}
```

### 2.2 接口说明

#### `Plugin<C>`

| 方法 | 说明 |
|------|------|
| `manifest(&self) -> PluginManifest` | 返回 `id`、`name`、`version`、`description`、`author` |
| `register(&self, &mut CommandRegistry<C>) -> Result<(), PluginError>` | 注册命令。宿主以事务方式调用：若中途返回错误，已注册的命令会全部回滚，错误进入 `PluginHost::errors()` |

#### `CommandRegistry<C>`

| 方法 | 说明 |
|------|------|
| `new()` | 创建空注册表 |
| `register(Command<C>)` | 注册命令；id 重复返回 `PluginError::DuplicateCommand` |
| `get(id) -> Option<&Command<C>>` | 按 id 查找 |
| `execute(id, &mut C) -> bool` | 执行命令，返回是否命中 |
| `iter()` / `len()` | 按注册顺序遍历，用于命令面板与插件管理界面 |

`Command::new(id, title, category, shortcut, handler)`：

- `id`：命名空间式唯一标识，建议 `plugin.<插件>.<动作>`；内置命令使用 `file.*`、`edit.*`、`view.*`、`plugins.*`、`help.*`。
- `title`：菜单与命令面板中显示的名称。
- `category`：命令面板分组，例如 `"文本工具"`。
- `shortcut`：仅作为命令面板的提示文本；实际按键绑定由宿主安装（`Shift/Alt/Ctrl` 组合需按宿主约定实现）。
- `handler`: `Fn(&mut C) + Send + Sync + 'static`，在宿主线程同步执行。

#### `PluginContext`

| 方法 | 说明 |
|------|------|
| `active_text(&self) -> Option<String>` | 当前活动文档全文；无文档时为 `None` |
| `active_path(&self) -> Option<PathBuf>` | 活动文档已保存的路径 |
| `active_line(&self) -> Option<usize>` | 光标所在的一基行号 |
| `replace_active_text(&mut self, text: &str)` | 用 `text` 替换活动文档全部内容（作为一个撤销步） |
| `insert_into_active(&mut self, text: &str)` | 在光标处插入文本 |
| `open_path(&mut self, path: &Path)` | 打开文件，失败时在宿主状态区报告错误 |
| `set_status_message(&mut self, message: &str)` | 在状态栏/提示区显示短消息 |

插件应通过 `PluginContext` 而不直接访问 `FerriteApp` 或 `egui` 类型，这样可以用一个实现 `PluginContext` 的结构体在测试中驱动插件。

### 2.3 参考插件 `ferrite-text-tools`

内置插件 `TextToolsPlugin`（`PLUGIN_ID = "ferrite.text_tools"`）提供三个命令，可在命令面板中搜索“文本工具”执行：

| 命令 id | 标题 | 行为 |
|---------|------|------|
| `plugin.text_tools.statistics` | 文档统计 | 在状态栏显示行数、词数、字符数、字节数与光标行 |
| `plugin.text_tools.sort_lines` | 排序行（字典序） | 对全文按行字典序排序（保留行尾风格） |
| `plugin.text_tools.trim_trailing_whitespace` | 清理行尾空白 | 删除每行末尾的空格/Tab，保留原行尾符 |

其实现仅依赖 `ferrite-plugin`，并带有完整文档测试，是编写新插件时的最佳模板。

### 2.4 测试原生插件

使用一个最小的 `PluginContext` 测试替身即可在不启动 GUI 的情况下测试命令：

```rust
use ferrite_plugin::{CommandRegistry, Plugin, PluginContext};
use std::path::{Path, PathBuf};

struct Mock { text: String, message: String }

impl PluginContext for Mock {
    fn active_text(&self) -> Option<String> { Some(self.text.clone()) }
    fn active_path(&self) -> Option<PathBuf> { None }
    fn active_line(&self) -> Option<usize> { Some(1) }
    fn replace_active_text(&mut self, text: &str) { self.text = text.to_owned(); }
    fn insert_into_active(&mut self, text: &str) { self.text.push_str(text); }
    fn open_path(&mut self, _: &Path) {}
    fn set_status_message(&mut self, message: &str) { self.message = message.to_owned(); }
}

// let mut registry = CommandRegistry::new();
// ShoutPlugin.register(&mut registry)?;
// let mut ctx = Mock { text: "hello".into(), message: String::new() };
// assert!(registry.execute("example.shout.upper", &mut ctx));
// assert_eq!(ctx.text, "HELLO");
```

### 2.5 插件开发约定

- 只依赖 `ferrite-plugin` 及纯逻辑 crate，不引用 `ferrite-app` / `egui`。
- 命令处理器应处理“无活动文档”情形并通过 `set_status_message` 给出提示，而不是 panic。
- 错误使用 `thiserror` 结构化枚举并实现 `code()`（参考 `PluginError`），不要使用 `unwrap()` / `expect()`。
- 命令 id 使用命名空间前缀，避免与内置命令或其他插件冲突；重复 id 会使整个插件事务回滚。
- 行为应确定：相同的输入与文档状态产生相同输出，便于文档测试与集成测试断言。

---

## 三、当前边界

- 资源包目前只加载 `languages/` 下的语言定义；`plugin.json` 中的其他元数据用于展示与启停控制。
- 原生插件需要与宿主一同编译；动态库加载与跨 ABI 的稳定接口尚未公开，插件作者应通过 `ferrite-plugin` 的 trait 边界为未来版本保持兼容。
- 命令快捷键展示在命令面板中，插件不能自行注册全局热键；如需新快捷键请在宿主 `commands.rs` / `handle_shortcuts` 中声明命令绑定。
- 大型文档插件命令（如全文排序、全文大小写转换）会读取全文；对超大文件请提示用户或自行按需处理。
