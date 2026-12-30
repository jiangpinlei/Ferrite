# Ferrite 架构说明

本文描述 Ferrite 的分层结构、核心数据模型、关键算法以及桌面端和命令行端的组织方式。目标读者是准备阅读或扩展代码的开发者。

## 设计目标

1. **大文件可用**：常见 UTF-8 文本文件打开时不复制到堆，浏览与搜索按需访问；内存占用随文件大小线性但常数很小。
2. **编辑正确**：Piece Table 不搬移原始字节；行索引增量更新；撤销/重做以精确逆操作记录并合并连续输入；所有偏移校验字符边界与范围。
3. **引擎与界面解耦**：`ferrite-core`、`ferrite-syntax`、`ferrite-plugin`、`ferrite-config` 不依赖 GUI；桌面端与 CLI 共享同一套引擎。
4. **扩展友好**：所有用户动作都是命令；语法语言与资源包可运行时加载；插件通过窄接口 `PluginContext` 访问宿主。
5. **可交付的工程规范**：`thiserror` 单一错误枚举 + 稳定 `code()`；生产代码零 `unwrap`/`expect`/`panic!`；除 mmap 一处带 `SAFETY` 注释外零 `unsafe`；lib/bin 分离、泛型 I/O 可测；确定性输出。

## 分层与依赖

```text
┌───────────────────────────────┐     ┌──────────────────────────┐
│ ferrite-app (eframe/egui)     │     │ ferrite-cli (std + serde)│
│  FerriteApp / panels / view   │     │  args / commands / bench │
└───────┬───────────────────────┘     └─────────┬────────────────┘
        │                                       │
        ├──────────────┬───────────────┬────────┤
        ▼              ▼               ▼        ▼
┌───────────────┐ ┌──────────────┐ ┌────────────────┐ ┌──────────────┐
│ ferrite-plugin│ │ ferrite-     │ │ ferrite-config │ │ ferrite-core │
│ 命令/宿主/资源包│ │ syntax       │ │ 配置读写与校验 │ │ 文档引擎      │
└───────┬───────┘ └──────────────┘ └────────────────┘ └──────────────┘
        │
        ▼
┌────────────────────┐
│ ferrite-text-tools │  ← 只依赖 ferrite-plugin，参考原生插件
└────────────────────┘
```

- `ferrite-core` 提供 `Document`（存储 + 行索引 + 编码 + 行尾 + 统计 + 搜索）与 `Editor`（选区、光标、编辑命令、撤销栈）。
- `ferrite-syntax` 提供行级词法分析（`lex_line`）、`LexerState` 跨行状态、语言定义与注册表。
- `ferrite-plugin` 提供 `Command` / `CommandRegistry<C>`、`Plugin<C>` / `PluginHost<C>`、`PluginContext` 与资源包发现。
- `ferrite-text-tools` 是内置参考插件，示范原生插件只依赖 `ferrite-plugin` 而不依赖 GUI。
- `ferrite-config` 管理 `AppConfig`。
- `ferrite-app` 与 `ferrite-cli` 是最终二进制；`ferrite-app` 同时提供 `ferrite_app` 库以便测试，`ferrite-cli` 同样将全部逻辑放在库中。

## 文档引擎（ferrite-core）

### 存储：PieceTable 与惰性来源

`Document` 内部由 `PieceTable` 承载文本：

- **Origin**（只读原始数据）：
  - `Origin::Mapped(Arc<MappedFile>)`：文件内容以只读 `mmap` 存在，`MmapOptions::map` 是仓库中唯一的 `unsafe`，其 `SAFETY` 注释说明：`File` 句柄保存在 `MappedFile` 内、映射只读、保存采用临时文件 + 原子重命名因此不会截断已映射文件，所有访问都经过带边界检查的切片。
  - `Origin::Memory(Arc<[u8]>)`：解码后的非 UTF-8 内容或内存文档。
- **Add buffer**：可变增长的追加区，所有新插入的文本追加到这里，之后不再修改。
- **Piece 列表**：每个 `Piece { source, start, len }` 指向 Origin 或 Add buffer 的一段，替换操作只切分并替换 Piece，不移动原始字节。

读取路径统一为 `Document::slice(range) -> Cow<'_, [u8]>` / `contiguous_bytes()`：未编辑的文件返回借用切片（零拷贝），跨多个 Piece 时才分配拼接。UTF-8 编码的 `Document::open` 路径为：

```text
metadata(len) → MappedFile::open(path, 0, len)
  → BOM 检查 / simdutf8 整文件校验
  → PieceTable::from_mapped（1 个指向整个映射的 Piece）
  → LineIndex::build（memchr2 扫描 \r 与 \n）
  → LineEnding::detect（读取文件头部探测字节）
```

非 UTF-8 文件在打开时由 `encoding` 模块探测并按 `Encoding` 解码为 UTF-8 存入 `Origin::Memory`，回写时通过 `encode_chunk` 分块编码到临时文件再原子替换。UTF-8 文件默认走 `Origin::Mapped` 零拷贝内存映射；`Document::save` 在原子替换前调用 `PieceTable::detach_from_file` 把原始字节复制为 `Origin::Memory` 并释放映射（Windows 在映射仍存活时拒绝覆盖重命名目标文件）。

### 行索引

`LineIndex` 只保存 `starts: Vec<usize>`（每行起始字节偏移）：

- 构建：`scan_break_ends` 遍历 Piece Table 的分块，用 `memchr2(b'\r', b'\n')` 定位换行，正确处理 `\r\n` 跨块边界与末尾孤立 `\r`。
- 查询：`line_of_offset` 二分（`partition_point`）；`line_col(offset)` 返回零基行与字节列；`offset_at_line_col` 将列对齐到字符边界。
- 增量更新：`apply_replace` 只重新扫描被编辑行到编辑结束行之间的片段，后续行首偏移整体加 `delta`；编辑行前的检查点不受影响。
- 行内容边界由 `line_bounds` 计算，`content_end` 排除行尾符。

### 编辑与撤销

`Editor` 持有一个 `Document`、`Selection { anchor, head }`、`UndoStack`、`tab_width`、`desired_col`（上下移动时保持期望列）、`revision` 与 `last_edit_offset`：

- `move_caret(Motion, extend)` 支持 Left/Right（按扩展字素簇）、Up/Down（保持期望列）、WordLeft/WordRight、Home/End、DocStart/DocEnd、PageUp/PageDown。
- 编辑类方法：`insert_text`、`insert_newline`、`backspace`、`delete_forward`、`insert_tab`、`unindent_lines`、`indent_lines`、`replace_range`、`apply_replace` 等。所有替换先生成 `EditRecord { pos, inserted, removed, ... }` 再更新缓冲区与行索引。
- `replace_many(&[(Range<usize>, &str)]) -> Result<()>` 用于列模式等“一处修改对应多行”的场景：按区间起点降序（从文档尾部向前）依次应用，保证前面的偏移不受后面的修改影响，并包在 `undo.begin_group()` / `end_group()` 内，因此整组修改只占一步撤销（`Editor::apply_replace` 内部不会再合并分组外的记录）；任一编辑失败时停止并返回首个错误，已应用部分仍作为一组可整体撤销。
- `UndoStack` 记录精确逆操作；连续同类编辑（纯插入、退格删除、向前删除）在非分组状态下请求 `coalesce` 合并为一个撤销步。`begin_edit_group` / `end_edit_group` 用于“全部替换”“缩进多行”等需要原子撤销的操作，分组内禁止合并。
- 每次编辑递增 `revision` 并记录 `last_edit_offset`，供界面高亮缓存做精确失效。

### 搜索

`search.rs` 将普通查询转义后与正则统一编译为 `regex::bytes::Regex`（`unicode(true)`，大小写不敏感时前置 `(?i)`，全词匹配时组装 `\b(?:…)\b`），并通过 `SearchOptions { case_sensitive, whole_word, regex, extended, match_newline }` 控制：`extended` 启用扩展模式（查询先经 `expand_escapes` 展开 `\n`、`\r`、`\t`、`\0`、`\\`、`\xHH`、`\uHHHH`、`\u{...}`，未知转义原样保留，再按字面量转义编译；非法转义返回结构化错误），`match_newline` 仅作用于正则模式，控制 `multi_line(true)` 与 `dot_matches_new_line(true)`。替换模板在普通模式下保持字面，在扩展/正则模式下先展开转义，再（正则）用 `captures.expand` 展开 `$1` / `${name}`。

- 连续文档（未编辑的映射文件、内存文档）：直接在整块字节上运行正则，天然支持任意匹配边界。
- 多 Piece 文档 + 字面量查询：使用 1 MiB 滑动窗口，窗口间保留至少 `max(64 KiB, 4 × 查询长度 + 64)` 字节的重叠，保证跨窗口匹配与 Unicode 大小写折叠安全，内存有界。
- 多 Piece 文档 + 正则：`a.*b` 等无界匹配无法用固定窗口正确流式化，因此将当前内容物化为临时快照后搜索，保证语义正确。
- 对外 API：`find_next`、`find_previous`、`find_all`、`replace_next`、`replace_all`，以及带范围参数（且只统计完全落在范围内的匹配）的 `find_next_in`、`find_previous_in`、`find_all_in`、`count_matches_in`、`replace_next_in`、`replace_all_in`；无 `_in` 版本等价于对整篇文档调用。全部替换通过 `replace_many` 一次应用，是单个撤销步。
- 流式辅助 `for_each_match(doc, pattern, |m| -> bool)` 供 `find_all` / `count_matches_in` 复用，避免为计数分配全部匹配。

### 统计

`Document::stats()` 单趟流式遍历分块，统计字节、行、Unicode 标量字符与按空白分词的词数，不物化整文档（含 CJK 文本按 `char::is_whitespace` 处理）。

## 语法高亮（ferrite-syntax）

- `LanguageDefinition` 是可通过 JSON 序列化/反序列化的定义：`id`、`name`、`extensions`、`filenames`、`flavor`、`line_comments`、`block_comment`、`keywords`、`types`、`constants`、`builtins`、`case_insensitive`、`string_delimiters`、`triple_quotes`，以及编辑器画像 `indent_width: Option<usize>`、`indent_with_tabs: bool`、`fold: FoldStyle`（均带 `#[serde(default)]`，兼容旧语言包）。`FoldStyle` 含 `None`、`Brace`、`Indent`、`Markup`、`Markdown`，`Language` 通过 `indent_width()` / `indent_with_tabs()` / `fold_style()` 暴露，打开文件、切换语言与另存为时由 `FerriteApp::apply_language_profile` 将该画像应用到 `Editor`（设置 Tab 宽度、Tab/空格缩进、智能换行与冒号后缩进）。
- `LanguageFlavor`：`Plain`、`Generic`（默认）、`Markdown`、`Markup`（HTML/XML 标签）。
- `lex_line(language, line, &mut LexerState)` 只分析一行并更新状态：`LexerState` 保存块注释嵌套深度、三引号字符串定界符与 Markdown 代码围栏状态，因此逐行分析等价于整文件分析。
- `LanguageRegistry` 内置 30 个语言定义（`plain`、`rust`、`c`、`cpp`、`csharp`、`python`、`javascript`、`typescript`、`json`、`toml`、`markdown`、`html`、`xml`、`css`、`go`、`java`、`kotlin`、`swift`、`ruby`、`php`、`lua`、`shell`、`powershell`、`batch`、`sql`、`yaml`、`ini`、`diff`、`dockerfile`、`makefile`）；`load_language_dir` 加载目录中的 `*.json` 语言包并返回 `LanguageLoadReport`（加载/跳过/错误列表）；`detect(path)` 按文件名与扩展名匹配，JSON 家族覆盖 `.json`/`.jsonc`/`.json5`/`.jsonl`/`.ndjson`/`.geojson`/`.topojson`/`.webmanifest`/`.har`/`.avsc`/`.ipynb`/`.mcmeta`/`.code-workspace`/`.map`/`.jsonld` 及 `.eslintrc`、`.prettierrc`、`composer.lock` 等，另有 `Cargo.lock`→TOML、`Dockerfile`、`Makefile`、`Rakefile`、`Gemfile` 等特殊文件名识别。
- 词法输出为 `Vec<TokenSpan { start, end, kind }>`，`TokenKind` 包含 `Plain`、`Keyword`、`Type`、`Constant`、`Builtin`、`String`、`Number`、`Comment`、`Operator`、`Punctuation`、`Function`、`Attribute`、`Heading`、`Link`。

### 代码折叠（ferrite-app/src/folding.rs）

- `FoldRegion { start, end }` 表示隐藏 `start + 1..=end`；`FoldingState { regions, folded, hidden, revision, line_count, language_id, synced }` 仅在文档修订号、行数或语言变化时重算区域，语言变化清空折叠状态，行数变化按编辑所在行平移折叠起点；折叠扫描上限 `FOLD_LIMIT_BYTES = 32 MiB`。
- `compute_regions(text, FoldStyle, language)` 有四种扫描器：`scan_braces`（跳过行/块注释、双引号字符串及仅同行闭合的单引号，括号栈配对，用于 JSON/JSONC/JSON5、SQL 括号块、C 系、JS/TS 等）、`scan_indent`（缩进宽度栈，Tab 按 4 列，用于 Python/YAML/TOML/Lua/Makefile）、`scan_markup`（跳过 `<!-- -->`/`<![CDATA[ ]]>`/`<?`/`<!`，按标签名栈配对并跳过 void 元素，用于 HTML/XML/Vue/Svelte）、`scan_markdown`（ATX 标题层级，区块结束于下一个级别不高于它的标题的上一非空行）。扫描器对 `LF`、`CRLF`（一次推进两字节并 `line += 1`）与孤立 `CR` 都正确递增行号。同一起点的多个区域合并取最外层，单行块不产生区域。
- 可见行序由 `next_visible` / `hidden_block` / `visible_ordinal` / `line_at_ordinal` 映射；滚动、光标导航与高亮缓存均使用该映射；`HighlightCache::prepare_lines` 把非连续可见行合并为连续段调用 `ensure_run`；光标落入隐藏区时 `unfold_enclosing` 自动展开，`toggle_fold` 折叠含光标的区域时会把光标移到块头行末。

### 格式化与压缩（ferrite-text-tools/src/format）

- `FormatKind { Json, JsonLines, Markup, Sql }` 由 `detect_kind(language_id, file_name)` 决定；`FormatOptions { indent_width, indent_with_tabs, eol }` 跟随当前标签的语言缩进画像与文档行尾。
- `format/json.rs`：手写词法/递归下降解析器与打印器，支持标准 JSON、JSONC（`//` 与 `/* */` 注释）、JSON5（尾逗号、单引号字符串、无引号键、十六进制与 `Infinity`/`NaN`）；`parse_document` 接受一个或多个顶层值（允许逗号或空白分隔）；JSONL/NDJSON 按行解析并逐行美化；压缩时输出最紧凑形式；保留对象键顺序，语法错误返回带行列号的 `FormatError`（单一 `thiserror` 枚举，`code()` 为 `snake_case`）。公开的 `format_json`/`minify_json` 不自动修复截断；桌面端调用的 `format_document_detailed`/`minify_document_detailed` 返回 `(String, bool)`，按“严格单根值 → 多行 JSONL 逐行 → 多顶层值序列 → 尾部截断修复候选（按换行边界回退、扫描未闭合括号与引号补全，要求非空白字符保留 ≥ 60%）”回退，布尔值表示是否应用了截断补全。
- `format/sql.rs`：手写 SQL 词法器（字符串单引号转义、双引号/反引号标识符、`--` 与 `/* */` 注释）与格式化/压缩器；识别单行与多词子句（如 `group by`/`order by`/`insert into`/`left join`）前换行、`and`/`or` 多缩进一级换行、多行列清单括号换行与函数/类型括号行内保留；压缩去除注释、按需压缩空白，不改写关键字与字面量。
- `format/markup.rs`：HTML/XML 标签树解析与缩进打印，跳过 `<!-- -->`、`<![CDATA[ ]]>`、`<?...>` 与 `<!DOCTYPE>`，识别 void 元素与自闭合标签，区分块级/行内元素以保留行内空格；压缩模式折叠空白且不破坏 `pre`/`textarea` 内容。
- 桌面端 `edit.format_document` / `edit.minify_document` 对有选区的文档只格式化选区，全文档改写走 `Editor::replace_entire_text` 保持单步撤销，并把行数/字符数变化、截断补全提示或错误原因写入状态栏；工具栏同时提供全部折叠、全部展开、格式化、压缩四个直接入口。

## 扩展机制（ferrite-plugin）

1. **命令**：`Command::new(id, title, category, shortcut, handler)` 是带泛型宿主上下文 `C` 的回调；`CommandRegistry<C>` 保持插入顺序并提供 O(1) id 查找。`execute(id, &mut ctx) -> bool` 返回是否命中。
2. **原生插件**：`Plugin<C>` 提供 `manifest()` 与 `register(&self, &mut CommandRegistry<C>)`；`PluginHost<C>::register_plugin` 以事务语义注册，任何一步失败都会截断回滚并记录错误到 `errors()`。`PluginHost::execute` 分发命令。
3. **资源包**：`discover_asset_packs(dir)` 扫描目录（按名称排序），解析 `plugin.json` 为 `AssetPackManifest`（`id`/`name`/`version` 必填，`description`/`author`/`enabled` 可选），校验失败记录错误并跳过；`AssetPack::load_languages(&mut registry)` 加载其 `languages/` 目录。
4. **宿主上下文**：`PluginContext` 提供 `active_text`、`active_path`、`active_line`、`replace_active_text`、`insert_into_active`、`open_path`、`set_status_message`。桌面端为 `FerriteApp` 实现该 trait；测试中可用轻量 mock。

详细的插件编写与语言包格式见 [PLUGINS.md](PLUGINS.md)。

## 桌面应用（ferrite-app）

### 状态

`FerriteApp` 由 `eframe::App::update` 驱动，核心字段：

- `tabs: Vec<Tab>` 与 `active: usize`：每个 `Tab` 包含 `Editor`、显示名、语言 id、滚动位置（行 + 行内比例 + 水平偏移）、上次测量的 `visible_rows` / `content_width`、`reveal_caret`、`seen_revision`、`HighlightCache`、折叠状态 `folding: FoldingState` 与可选的列选区 `column: Option<ColumnSelection>`（普通选区或行号选择时清空）。
- `host: PluginHost<FerriteApp>` 与 `plugin_packs`：内置 `TextToolsPlugin` + 用户插件目录中的资源包。
- `config: AppConfig`、`config_path`：启动加载，修改后保存；`startup_notes` 收集启动期的配置/插件错误并在界面提示。
- `palette_state`、`search: SearchState`（四标签 `FindTab { Find, Replace, FindFiles, Mark }`、查询与替换文本、`SearchMode { Normal, Extended, Regex }`、反向/全字/大小写/循环/选取范围内选项与冻结范围 `scope`、`match_newline`、`query_history`/`replace_history`（最近 12 条去重）、结果列表 `results: Vec<SearchHit>` 与消息、`field_focused` 焦点记忆）、`goto: GotoState`、`show_about`、`show_plugins`、`show_shortcuts`、`show_preferences`、`prefs_tab`、`fullscreen` 等界面状态。
- `workspace: Workspace` 与 `find_files: FindFilesState`：当前打开的文件夹（懒加载目录树）与文件查找/替换的文件夹、命中列表、扫描/命中文件数、超限标志、耗时、消息与错误（查询与选项统一来自 `SearchState`）。
- `match_cache: MatchCache`：当前查找词在全文中匹配区间的缓存（按文档 revision、查询选项与上限失效；`MAX_HIGHLIGHT_BYTES = 32 MiB`、`MAX_HIGHLIGHT_RANGES = 50_000` 防止大文件上失控）。
- `pending_close` / `confirm_tab`：关闭标签/窗口前的未保存确认队列；`drag_anchor`：普通拖拽选区锚点；`drag_column: Option<ColumnPoint>`：列模式拖拽的锚点；`column_mode: bool`：列模式开关（工具栏/状态栏/菜单/`edit.toggle_column_mode`）；`focus_editor`：切换标签或打开文件后重新聚焦编辑区。

### 模块划分

| 模块 | 职责 |
|------|------|
| `app.rs` | `FerriteApp` 状态、文件打开/保存、标签生命周期、命令执行、快捷键分发、浮动窗口开关；SSH 连接的新增/编辑/删除保存到配置、常驻远程资源管理器的连接展开/目录懒加载/重试/刷新、后台单 worker 队列轮询（下载优先于列目录，其次为远程新建文件）、新建文件弹窗状态（本地/远程统一的文件名校验、独占创建与失败回显）、会话恢复与保存回传 |
| `remote.rs` | SSH 远程文件后端：`RemoteState`（连接表单、每连接 `RemoteTree { expanded, expanded_dirs, listings }`、内存密码与主机绑定、单 worker 任务队列 `pending_lists`/`pending_fetches`/`pending_creates` 与 `mpsc` 接收器）、`SshConnection` 表单校验、`RemoteLocation` 目标校验、缓存路径（`<config_dir>/remote-cache/<fnv64>/<name>`）、密码认证时通过自身 `FERRITE_SSH_ASKPASS` 助手读取临时 secret 文件输出口令（`SSH_ASKPASS_REQUIRE=force`）。网络层为持久 `ssh -s sftp` 子进程 + 自实现最小 SFTP v3 客户端（`SftpSession`：INIT/VERSION、OPENDIR/READDIR/CLOSE、STAT 跟随 symlink、OPEN/READ/WRITE/CLOSE、ATTRS 解析），支持在远端目录创建空文件（STAT 查重后 `OPEN(WRITE\|CREATE\|EXCL)` 再 CLOSE）；按 `user@host:port` + 密码哈希在全局会话池复用连接，失败断线时剔除并重连一次，`close_all_sessions` 在退出时回收子进程；只有展开目录/打开/保存/新建远程文件才访问网络 |
| `remote_panel.rs` | 常驻左侧 SSH 远程资源管理器（与本地资源管理器共用 `ferrite_workspace_sidebar`，由持久化开关 `show_remote_explorer` 二选一）：连接为根节点，目录懒加载递归缩进显示，加载中/失败重试/空目录提示，文件点击打开到编辑器并高亮活动远端文件；紧凑 21 px 行高 + 共享点状层级连接线 + 黄色文件夹与简洁文件图标；右键连接根或目录可“新建文件…”，右键文件可打开 / 复制远程路径；头部提供收起、刷新已展开目录、新建连接与切换本地资源管理器 |
| `commands.rs` | `BUILTIN_COMMANDS` 命令表（75 条，含折叠、格式化与 Markdown 富文本开关）与编辑操作封装 |
| `column.rs` | 列模式（矩形选择）几何与编辑：`ColumnPoint` / `ColumnSelection` / `ColumnBounds`、字符列到字节偏移、逐行列块替换/插入/删除、列块复制文本、方向键与 `Home`/`End` 调整列选区 |
| `folding.rs` | 代码折叠：`FoldRegion` / `FoldingState` / `FoldStyle`，按花括号/缩进/标记/标题四类扫描（含 CRLF/CR 行号）可折叠区域，隐藏区间与可见行序映射、编辑后增量平移与折叠状态同步 |
| `panels.rs` | 菜单栏、工具栏、标签栏、状态栏（含按语言适配的缩进显示；状态消息限定宽度截断并支持悬停查看全文）、四标签查找/替换浮动弹窗（查找、替换、文件查找、标记与结果列表）、工作区侧栏、新建文件弹窗、首选项、命令面板、跳转、信息窗口、确认对话框 |
| `view.rs` | 自绘编辑器视图：布局、软换行、折叠槽与折叠胶囊、输入事件（含引号策略与智能换行）、选择与光标、列选区与多光标绘制、绘制 |
| `tabs.rs` | 标签与 `HighlightCache`（显示行缓存、词法检查点、增量失效）；标签还保存折叠、书签与被“标记全部匹配”选中的 `marks` 区间（按编辑 revision 失效） |
| `text.rs` | 行投影（Tab 展开、空白字符可视化、截断）与偏移映射；`DisplayLine.rich` 保存 Markdown 富文本投影 |
| `markdown.rs` | Markdown 富文本行投影：块级（标题/引用/列表/代码围栏）与行内（粗体/斜体/删除线/行内代码/链接）解析、源码到显示字节的边界映射 `RichLine`（隐藏或替换标记后仍可逆映射光标与选区） |
| `theme.rs` | 深/浅两套 `Palette`（含 `mark_bg` 标记底色）、`accent_alpha`、egui 样式（紧凑字号 12.5/11、按钮内边距 7×2、交互尺寸 30×18）与主题固定 |
| `icons.rs` | 自绘矢量图标：单色 `paint_icon`（全部下拉菜单行的 14px 图标与工具栏禁用态/占位）与双色 `paint_icon_tinted`（固定色板 `t`：纸张、蓝、绿、琥珀、红、钢灰，工具栏 27 个图标各自的着色绘制函数）；菜单图标覆盖全部内置命令（行号、自动换行、空白字符、列模式、`</>` 语法高亮、当前行、缩进参考线、工具栏、A/a 大小写、橡皮擦、排序、折叠 `−`/`+`、全部折叠/展开、格式化花括号、压缩箭头、书签箭头、撤销/重做、查找下一个/上一个、在文件中查找、`#` 计数、标记笔、键盘、信息、插件插头、退出电源等）；`paint_check_mark` 用矢量折线绘制勾选标记，替代 UI 字体中缺失的 `✓` 字形（此前会渲染成空方框） |
| `workspace.rs` | 文件夹工作区：目录读取、懒加载树、排序与刷新；`expand` / `reload_dir` 支持新建文件后展开目标目录并只重读该目录 |
| `find_files.rs` | 递归文件搜索与在文件中替换：`walk_text_files` 统一遍历（跳过 `.git`/`.hg`/`.svn`/`node_modules`/`target`、单文件 8 MiB 上限、NUL 判定二进制）、`search_folder` 结果分组、`replace_folder` 逐文件 `replace_all` + `Editor::save_as` 原子写回、`DEFAULT_MAX_HITS = 5_000` 超限中止与错误收集 |
| `fonts.rs` | 系统字体探测、魔数校验与 egui 字体注册；等宽族首选 Consolas（参考 Notepad++）、回退 Cascadia Mono；`line_number_font` 生成行号专用字号（编辑器字号的 85%，10–30px 钳制）；额外注册粗体/斜体命名字体族（`consolab`/`consolai`/`segoeuib`/`segoeuii` 等，缺失时回退常规字体链）供富文本使用 |
| `icon.rs` | 窗口运行时图标：嵌入 `assets/icon_64.rgba`（64×64 RGBA 记事本图案）；`assets/` 下由 `scripts/generate_icon.py` 生成 `icon.ico`（16–256px 多尺寸）与 `icon.png`，`build.rs` 将 `icon.ico` 在纯 Rust 下编译为含 `.rsrc` 节与 `ADDR32NB` 重定位的 x86-64 COFF 对象并通过 `cargo:rustc-link-arg` 链接进 EXE（原生 `RT_ICON`/`RT_GROUP_ICON` 资源，无需 `rc.exe`/`windres`） |

### 启动流程

1. 配置 `eframe::NativeOptions`（1100×720 初始窗口、520×320 最小尺寸、应用 id `ferrite`、拖放与窗口图标）。
2. `FerriteApp::new`：加载主题、系统字体（等宽首选 `consola.ttf`（Notepad++ 风格）后接 `CascadiaMono.ttf` → `ferrite_mono`，UI 字体 `segoeui.ttf` 等 → `ferrite_ui`，CJK 字体 `msyh.ttc`/`Deng.ttf`/`simhei.ttf` 等 → `ferrite_cjk`，逐个校验字体魔数防止加载非法数据）；`fonts::line_number_font` 为行号提供编辑器字号 85% 的常规等宽字体；读取配置；注册内置插件；扫描用户插件目录；按命令行文件、会话恢复或新建空标签初始化。
3. 每帧 `update` 顺序：处理窗口关闭请求 → 处理拖放文件 → 快捷键 → 刷新匹配缓存 → 菜单栏 → 工具栏 → 标签栏 → 状态栏 → 查找/替换弹窗（含文件查找与标记标签）→ 工作区侧栏（若启用）→ 中央编辑区 → 命令面板/跳转/首选项/信息窗口/确认对话框 → 刷新窗口标题。

### 自绘虚拟化编辑器

编辑区不使用现成的多行文本框，而是自绘以保证大文件下的可控开销：

- `text.rs`：把一行文本投影为 `DisplayLine { text, display, spans, truncated_at, expanded, rich }`——Tab 展开为对齐到 `tab_width` 的空格并把 token span 重映射到展开后的偏移；开启“显示空白字符”时用 `·`/`→` 标记空格与 Tab（光标行换行符用 `↵` 单独绘制）；单行最多投影原 32 KiB（`MAX_DISPLAY_BYTES`），超出按字符边界截断并追加 `…`；同时提供 `orig_to_display`、`display_to_orig`（供点击/选区把显示偏移逆映射回文档字节，富文本行改走 `RichLine` 的边界表）、`x_at_display_byte`、`byte_at_x`（测试用参考实现）、`word_range_at`（双击选词）。
- `markdown.rs`：`build_rich_line(text, code_block, active, tab_width)` 把 Markdown 源码行投影为富文本 `DisplayLine`：识别 ATX 标题（1–6 个 `#`）、引用块 `>`、无序/有序列表、代码围栏行，并把行内 `**粗体**`、`*斜体*`、`***粗斜体***`、`~~删除线~~`、`` `行内代码` ``、`[文字](url)` / `![alt](url)` 解析为带样式的片段。非光标行隐藏标记（标题 `# `、强调符号、链接目标、引用 `>`；列表 `-` 替换为 `•`），光标行（`active`）保留源码并以 `marker` 样式淡显。`RichLine` 保存每个源码字符边界到显示字节的映射表 `map`、显示坐标样式区间 `spans`、`quote`/`code_block` 标志；`orig_to_display` / `display_to_orig` 基于该表在隐藏或替换字符后仍能把光标、选区、查找匹配与点击位置准确对应回源码字节。`HighlightCache` 在富文本模式下以 `rich_caret` 为键：光标行变化时只失效旧、新两行，其余缓存保持有效；语言特征 `LanguageFlavor::Markdown`、`AppConfig::markdown_rich` 与高亮开关/大小上限共同决定是否启用。`view.rs` 的 `build_rich_job` 据此生成 `LayoutJob`：正文用比例字体、标题按级别放大的粗体、代码用等宽字体加 `code_bg` 底色、链接带强调色下划线、删除线渲染贯穿线；`view.rs` 还绘制代码块整行底色与引用块左侧竖条，并在富文本行跳过缩进参考线与括号匹配高亮，光标水平位置改由实际 `Galley` 查询。
- `tabs.rs`：`HighlightCache` 是渲染的支撑结构（富文本 Markdown 另按 `rich_caret` 增量失效）：
  - 只缓存可视行 ± 256 行的 `DisplayLine`，总数超过 16,384 时回收远离视口的条目；
  - 每 128 行保存一个 `LexerState` 检查点，滚动到任意位置最多回溯 128 行重新词法化；
  - `Tab::sync_highlight` 根据 `Editor::revision` 与 `last_edit_offset` 仅从受影响行向下失效；语言、Tab 宽度或高亮开关变化时整体重置。
- `view.rs`：`show_editor_view` 计算布局度量（等宽字体度量、行高、书签槽 + 行号槽 + 20px 折叠槽宽度、按可见行序映射的可视首行、滚动偏移），通过 `allocate_painter(..., Sense::hover())` 分配绘制区域，并用 `ui.interact(rect, editor_view_id(), Sense::click_and_drag())` 以稳定 id 注册交互控件（`allocate_painter` 自动生成的 id 每帧变化，会导致 `Memory::end_pass` 清理焦点、键盘输入失效；改为 `hover` 分配 + 显式 `interact` 后编辑器可稳定保持焦点）。指针输入以 `Response::hovered()` 为准（它已排除浮动弹窗/弹层遮挡），因此点击查找弹窗不会穿透移动光标；拖拽选区过程中仍按指针位置延伸。输入处理包括：点击/Shift 点击/拖拽选区（基于 `Galley::cursor_from_pos` 定位）、双击选词、书签槽点击切换书签、行号槽按行选择、列模式拖拽（`Alt+拖动` 或开启列模式后拖动）、Ctrl+滚轮缩放、滚轮滚动、软换行模式的水平滚动钳制、键盘事件（`Event::Text/Paste/Copy/Cut/Key`，使用 `consume_key` 避免与快捷键冲突）。渲染时只对可视行构造 `LayoutJob`（按 token 着色，`Some(width)` 时启用 `wrap.max_width` 软换行），并绘制当前行高亮、缩进参考线、括号匹配背景、搜索匹配背景、标记匹配背景（`tab.marks()`，绘制在搜索匹配之上、选区之下，使用 `palette.mark_bg`）、普通选区、列选区矩形（逐行按列区间取 `row_rects` 绘制）、行尾 `↵`（空白字符模式下每行行尾单独绘制）、闪烁光标（列选区激活时为选区每行在头列绘制多光标）、行号与书签标记、折叠槽的 `−`/`+` 方框（1.5px 描边、悬停手型光标与强调色高亮，点击切换折叠，展开块绘制块头到结束行的引导线）与折叠行尾的 `… N 行` 胶囊。可见行收集通过 `FoldingState::next_visible` 跳过隐藏块，滚动与 `reveal_caret` 在可见行序空间计算；方向键/翻页若落入隐藏区则展开所属块。自动闭合括号、选区包裹、按词删除由 `apply_text_event` / `handle_editor_key` 处理，其中引号自动配对由当前语言 `string_delimiters` 决定，回车智能缩进与冒号后缩进由 `Editor::insert_newline` 处理，括号匹配由 `matching_bracket` 在有限行数与字节数内扫描得到。
- `column.rs`：列选区模型与列块编辑，`ColumnPoint { line, col }` 的 `col` 是行内容（不含行尾）中的 Unicode 标量字符列；`ColumnSelection { anchor, head }` 通过 `bounds()` 归一化为 `ColumnBounds { line_start, line_end, col_start, col_end }`；`is_empty()` 以 `col_start == col_end` 判定（同一列跨行也被视为零宽块，退化为逐行多光标）。操作包括 `char_byte_offset`、`line_byte_at_col`、`line_span`、`selection_ranges`、`copy_text`（按行取列段以 `\n` 连接）、`delete_selection`（经 `Editor::replace_many` 一次删除各行列块、一步撤销）、`insert_text`（按行替换或补齐插入文本，逐行调用 `replace_many`、支持多行文本、光标落在锚行插入文本之后）、`backspace` / `delete_forward`（有块删块，零宽时逐行删除前一字符/当前字符）、`move_head`（`←/→/↑/↓/Home/End` 更新头点并钳制到文档与行长度范围）。`view.rs` 在文本区 `Alt` 按下或列模式开启时把鼠标位置经 `column_point_at_pos`（布局行 → 字符列，跨软换行与 Tab 展开后的显示偏移会逆映射回原始字节再转字符列）映射为 `ColumnPoint`，按下时建立零宽选区并记录 `drag_column`，拖动时更新 `head`。键盘输入在列选区存在时改走 `column::insert_text` / `backspace` / `delete_forward`，`Alt` 或列模式下的方向键走 `column::move_head`，`Esc` 退出；普通方向键、双击、行号选择、撤销/重做、全选或任何普通编辑都会清除列选区。状态栏在列选区存在时显示“列选择”标签。
- `theme.rs`：深色/浅色两套扁平化 `Palette`（背景、前景、工具栏/侧栏/行号槽、当前行、选区、光标、分隔线、强调色、控件三态、标签活动/非活动/悬停、未保存、匹配、括号、空白字符、缩进参考线、书签、错误与 13 种 token 颜色）；`Palette::apply` 先 `ctx.set_theme(theme)` 固定 egui 主题偏好，再写入自定义 `Visuals` 与紧凑文本样式（Heading 17、Body/Monospace/Button 12.5、Small 10.5，条目间距 6×3、按钮内边距 7×2、交互尺寸 30×18、菜单边距 4、窗口边距 10、浮动滚动条宽 9），避免操作系统浅色主题在帧间覆盖自定义控件配色；`accent_alpha(alpha)` 生成强调色半透明填充，用于选中态图标按钮、开关芯片与列选区提示。`mark_bg` / `match_bg` 以预乘 alpha 定义（暗/亮两套），前者为标记匹配的紫色底，后者为搜索匹配的琥珀底。
- `panels.rs`：菜单栏（9 项，20px 行高；下拉菜单统一由 `menu_row` 自绘：`MenuRow`/`MenuLeading` 描述 22px 行高、5px 左内边距、20px 图标列 + 14px 单色矢量图标（或单选列表的勾选列）、标签、右对齐快捷键与开关项末尾 12px 蓝色勾选标记（与标签间隔 10px），悬停/按下为 4px 圆角背景，禁用项灰显；`menu_command`/`menu_toggle` 通过 `menu_icon` 为每个内置命令映射专属图标，`menu_choice` 绘制编码/语言等单选列表，`menu_action` 绘制非命令项；`recent_submenu` 以 `egui::Area`（`Order::Foreground`）在悬停时展开“最近打开”子菜单，用 `SubmenuState`（`last_pass` 检测父菜单换帧关闭、`hovered_at` 提供 0.22s 离开宽限期避免斜向移入时闪关）与 `request_repaint_after` 控制显隐，`RecentPopupHit` + `handle_recent_popup_press` 在帧首把弹层内的鼠标按下解析为打开最近文件，从而绕开 egui 在按下的同一帧先关闭父菜单、导致弹层收不到释放事件的限制；状态栏中的编码/行尾/语言下拉同样改用 `menu_choice`/`menu_action`）、双色图标工具栏（`TOOLBAR` 表驱动 27 个图标，`icon_button` 为 22×22 按钮内嵌 16×16 图标，启用态调用 `paint_icon_tinted` 着色、禁用态回退单色并灰显，按组插入分隔线，选中态为淡蓝底 + 底部 2px 强调线）、自定义标签栏（25px 高扁平标签：底部 2px 强调条、未保存圆点、悬停关闭按钮、中键关闭、`＋` 新建）、状态栏（左侧文件名/`● 未保存`/`列选择`/`大文件模式` 标签与状态消息；右侧 `Layout::right_to_left` 依次为 `行 X, 列 Y`、编码/行尾/语言三个下拉、按语言适配的缩进宽度（`Tab×N` 或 `N 空格`）、行数 · 字符数，以及 `toggle_chip` 实现的“列模式/空白字符/自动换行”16px 开关芯片，延迟到帧末按 `StatusActions` 统一应用）、四标签查找/替换浮动弹窗（`show_find_dialog` 用 `egui::Area`（`Order::Middle`、`movable(true)`、`default_pos` 居中于标签栏下方、`Frame` 6px 圆角 + 1px 边框 + 投影 + 8px 内边距，内容宽 `FIND_DIALOG_WIDTH = 560`）绘制；`find_tab_button` 标签条兼作标题栏与拖动区域；`form_label` 定宽标签 + `TextEdit`（`FIND_FIELD_WIDTH = 440`）+ `history_menu` 历史下拉；`flat_button` 扁平/强调按钮（18px 高）放在 `horizontal_wrapped` 中，点击后把焦点还给查找或替换输入框；`check_chip` / `radio_chip` 选项与模式芯片；按标签切换替换行、文件夹行与按钮组；状态消息与 `ScrollArea` 结果列表（`max_height` + `min_scrolled_height = FIND_RESULTS_HEIGHT = 170`，避免 `Area` 自动尺寸回馈把视口压小）；区域入口用 `Sense::click` 背景控件吞掉空白处点击，`Escape` 在历史下拉未打开且弹窗持有输入焦点或鼠标悬停时关闭（焦点以 `SearchState::field_focused` 记忆，因为 egui 在帧首处理 Escape 时会先清除焦点）；`show_find_dialog` 末尾对点击/回车请求重绘，使弹窗在中央编辑区之后触发的标记、选区与内容变更当帧可见）、工作区侧栏（递归树行自绘）、首选项窗口（常规/编辑器/外观三页网格）、命令面板、跳转行窗口、插件管理/关于/快捷键窗口、保存/不保存/取消确认对话框。面板方法包括 `search_scope`（冻结选区范围）、`find_step`、`count_matches`、`list_matches_in_current`、`list_matches_in_open_files`、`select_search_hit`、`replace_step`、`replace_all_matches`、`mark_all_matches`、`clear_marks`，分别调用搜索内核的 `_in` 范围 API 并写入状态消息；`flat_widgets` 统一面板与状态栏内按钮的紧凑内边距与透明/悬停/按下三态；`status_label`、`status_separator`、`toolbar_separator` 负责状态栏与工具栏的分段。命令面板直接读取 `CommandRegistry` 中的内置命令与插件命令。

### 输入与命令

- `commands.rs` 定义 `BuiltinCommand { id, title, category, shortcut, action }` 与 `BUILTIN_COMMANDS`；菜单、快捷键、命令面板全部通过命令 id 执行。
- `handle_shortcuts` 使用 `ctx.input_mut(|i| ...)` 按组合键优先级消费：先处理带 Shift 的 `Ctrl+Shift+Z/S/P`，再 `Shift+F3` / `F3`，再其余 `Ctrl` 组合与 `editor_focused` 条件下的 `Ctrl+A`，避免修饰键匹配歧义。
- 插件命令：先查内置命令表，未命中时通过 `std::mem::replace` 临时取出 `PluginHost`，调用 `host.execute(id, &mut self)` 后放回，从而解决 `&mut self` 与 `&mut host` 的借用冲突。

### 错误处理

- `AppError::{Launch, Io}` 带 `code()`（`app_launch_failed` / `app_io_failed`）；`main` 在启动失败时尝试用 `rfd` 弹出错误对话框并返回失败退出码。`--help` / `--version` 走纯文本路径，不初始化 GUI。
- 应用层面对文件打开/保存失败使用确认对话框或状态栏消息（例如 `粘贴失败（…代码）`），不让错误静默丢失。

## 命令行工具（ferrite-cli）

- `main.rs` 只收集 `args_os`、加锁 stdout、调用 `ferrite_cli::run`，按返回值或错误码设置进程退出码；错误输出 `ferrite-cli: error[code]: message`。
- `lib.rs` 的 `run<W: Write>(args: &[OsString], out: &mut W) -> Result<u8, CliError>` 是公共入口：所有逻辑可注入 `Vec<u8>` 做无进程测试。
- `args.rs` 手写解析器：支持 `--name value`、`--name=value`、`--` 终止选项、`OsString` 路径保留非 UTF-8 字节；产出强类型 `Command` 枚举与各子命令参数结构。
- `commands.rs`：`info` / `stats` / `search` / `convert` / `config`。`convert` 通过 `Document::open` 解码、必要时重写行尾、再 `Document::from_text` + `set_encoding` + `set_line_ending` + `save_as` 原子写回。
- `bench.rs`：未指定文件时用确定性 LCG 生成接近源码结构的样本（每 97 行出现一次 `needle`），测量打开、`stats`、前 50 行读取、1000 次均匀分布行/列查找、全文 `find_all`；临时文件由 RAII 守卫在结束时删除，输出人类可读表格或 JSON。

## 测试策略

| 层级 | 位置 | 重点 |
|------|------|------|
| 单元测试 | 各 `src/*.rs` 的 `#[cfg(test)] mod tests` | 行索引增量与重建一致、撤销合并边界、编码往返、词法状态跨行、选区与光标移动、显示投影与截断、布局滚动计算、语言识别与缩进画像、四类折叠扫描与可见行映射、JSON/JSONC/JSON5/JSONL、SQL 与 XML/HTML 格式化压缩、截断自动补全与多根值序列、CRLF 折叠行号、CLI 参数解析分支、错误码 |
| 集成测试 | `crates/ferrite-core/tests/document_io.rs` | 真实临时文件上的打开/保存、各编码与行尾、原子保存、大文件流式搜索，覆盖错误场景 |
| 文档测试 | 各 crate 的 `///` 示例 | 公共 API 的可运行示例（`Result` 函数使用 `# Errors` 段） |

测试使用真实临时目录并在结束时清理；对时间敏感的逻辑（scroll、bench）只断言不变量与结构字段，不依赖绝对耗时。
