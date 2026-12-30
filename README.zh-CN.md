<div align="center">
  <img src="assets/icon.png" alt="Ferrite 记事本图标" width="96" height="96" />
  <h1>Ferrite</h1>
  <p>快速、可扩展、面向大文件的现代文本编辑器 —— 用 Rust 打造</p>
  <p>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT" /></a>
    <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/rust-1.80%2B-orange.svg" alt="Rust 1.80+" /></a>
    <img src="https://img.shields.io/badge/platform-Windows-blue.svg" alt="Platform: Windows (primary)" />
  </p>
    <a href="https://github.com/jiangpinlei/Ferrite"><img src="https://img.shields.io/badge/GitHub-jiangpinlei%2FFerrite-181717?logo=github" alt="GitHub" /></a>
  </p>
  <p><a href="README.md"><strong>English</strong></a> | <strong>简体中文</strong> · <a href="https://github.com/jiangpinlei/Ferrite/issues">反馈问题</a> · <a href="https://github.com/jiangpinlei/Ferrite/releases">下载发布版</a></p>
</div>

Ferrite 是用 Rust 实现的现代文本编辑器，面向 Notepad++ 的典型工作流：快速打开大文件、多标签编辑、语法高亮、查找替换、代码折叠、格式化与压缩、可扩展插件，以及一套随编辑器一起提供的无界面命令行工具。

工程采用 Cargo workspace 组织，核心逻辑与界面完全解耦，生产代码不使用 `unwrap()` / `expect()` / `panic!`，除内存映射必需的 1 处 `unsafe`（带 `SAFETY` 注释）外不含任何 `unsafe`。

## 特性

- **大文件优先**：UTF-8 文件通过 `mmap` 零拷贝打开，行索引用 `memchr2` 一次扫描建立；编辑使用 Piece Table，只追加不搬移原文件字节；撤销/重做保存精确的逆操作而不是整文档快照。
- **编辑体验**：多标签页（自定义标签、未保存圆点、中键关闭、`Ctrl+Tab` 切换）、工具栏、最近文件、会话恢复、拖放打开、撤销/重做合并、按词/按行/按页光标移动、Tab/Shift+Tab 缩进、复制/删除/上下移动当前行、行注释切换、大小写转换、单词/行首尾/文档首尾移动、括号自动配对与匹配高亮、按词删除、双击选词、行号栏按行选择、书签（`Ctrl+F2` / `F2` / `Shift+F2`）；按文件类型自动适配缩进宽度与 Tab/空格风格，在 `{`、`[`、`(` 或 Python/YAML 冒号后回车自动增加一级缩进并智能排布闭括号，引号是否自动配对也随语言的字符串定界符决定。
- **列模式（矩形选择）**：`Alt+拖动`，或在工具栏 / 状态栏 / `编辑` 菜单开启列模式后直接拖动，即可按矩形区域跨行选择并显示多光标；键入、`Tab`、`Enter` 会逐行批量替换或插入，`Backspace`/`Delete`、复制、剪切、粘贴按列块处理，方向键 / `Home` / `End` 调整列选区，`Esc` 退出；整组修改只占一步撤销。多行批量修改通过引擎的 `replace_many` 一次完成（从后向前应用，保证偏移正确）。
- **查找替换**：`Ctrl+F` / `Ctrl+H` / `Ctrl+Shift+F` 打开可拖动的浮动弹窗，内含“查找 / 替换 / 文件查找 / 标记”四个标签页。支持普通、扩展（`\n`、`\r`、`\t`、`\0`、`\\`、`\xHH`、`\uHHHH`、`\u{...}` 转义）与正则表达式（`$1` / `${name}` 捕获引用，“匹配新行”让 `.` 跨行）三种模式；反向查找、全字匹配、匹配大小写、循环查找、选取范围内（冻结当前选区作为搜索范围）；查找下一个/上一个、计数、在当前文件中查找、查找所有打开文件（结果列表点击跳转，最多列出 2000 条）、替换、全部替换（单步撤销）；查找目标与替换为输入框各自带历史下拉（最近 12 条去重）；“标记”页可标记全部匹配（紫色底色）或清除标记。在文件中查找/替换按目录递归扫描（跳过 `.git`/`.hg`/`.svn`/`node_modules`/`target`，单文件上限 8 MiB），替换时原子写回磁盘并自动重载未修改的已打开标签，命中数超过上限（5,000）时中止且不修改任何文件。
- **视图**：自动换行（按像素宽度软换行、支持点击定位与光标显示）、显示空白字符与换行（空格 `·`、Tab `→`、行尾换行 `↵`）、行号栏、折叠槽（行号右侧 20px 独立列，可折叠区域显示 `−` / `+` 方框与块头到结束行的引导线，折叠后行尾显示 `… N 行` 胶囊）、当前行高亮、缩进参考线、括号匹配高亮、Ctrl+滚轮缩放字号、全屏（`F11`）。
- **语法与语言适配**：内置 30 个语言定义（Plain Text、Rust、C、C++、C#、Python、JavaScript、TypeScript、JSON、TOML、Markdown、HTML、XML、CSS、Go、Java、Kotlin、Swift、Ruby、PHP、Lua、Shell、PowerShell、Batch、SQL、YAML、INI、Diff、Dockerfile、Makefile），打开文件时按文件名与扩展名自动识别；JSON 家族覆盖 `.json` / `.jsonc` / `.json5` / `.jsonl` / `.ndjson` / `.geojson` / `.topojson` / `.webmanifest` / `.har` / `.avsc` / `.ipynb` / `.mcmeta` / `.code-workspace` / `.map` / `.jsonld` 以及 `.eslintrc`、`.prettierrc`、`composer.lock` 等特殊文件名，并兼容 `//` 行注释与 `/* */` 块注释高亮；每个语言自带缩进宽度、Tab/空格风格与折叠策略（花括号 / 缩进 / 标记 / 标题），可从 JSON 资源包加载新语言。
- **Markdown 富文本编辑**：打开 `.md` 文件默认以富文本排版显示，底层仍是纯文本 Markdown 源码——标题按级别放大、`**粗体**`/`*斜体*`/`~~删除线~~`/`` `行内代码` ``/链接/列表/引用块/代码围栏按样式渲染，除光标所在行外隐藏标记符号，光标行以淡色保留源码标记便于直接编辑。可用状态栏“富文本”芯片、*视图 → 切换 Markdown 富文本* 或命令面板（`view.toggle_markdown_rich`）切换；渲染按视口增量投影，超过高亮大小上限的文件自动退回纯文本。
- **代码折叠**：按语言折叠策略识别可折叠块（忽略字符串与注释中的括号、跳过单行块、HTML/XML 标签配对并跳过空元素、Markdown 按标题层级、SQL 按括号块折叠），准确处理 LF / CRLF / CR 行尾行号；可点击折叠槽的 `−`/`+`、`Ctrl+Shift+[` 折叠/展开当前块、`Ctrl+Alt+[` 全部折叠、`Ctrl+Alt+]` 全部展开，也可点击工具栏“全部折叠 / 全部展开”图标；折叠视图的滚动、可见行序光标导航与高亮缓存均按可见行映射，光标进入隐藏区会自动展开所属块，编辑/撤销后仅按文档修订号增量重算区域（超过 32 MiB 的文件跳过折叠扫描以保证大文件打开速度）。
- **格式化与压缩**：`Ctrl+Alt+F` 格式化、`Ctrl+Alt+M` 压缩，或点击工具栏格式化/压缩图标，支持 JSON / JSONC / JSON5 / JSONL（逐行）、SQL、XML / HTML，按当前语言缩进宽度与 Tab/空格风格和文档行尾输出；JSON 系列支持注释、尾逗号、单引号与无引号键等扩展语法并保留键顺序；对多段顶层 JSON 值直接拼接的文件按值序列格式化，对末尾被截断不完整的 JSON 自动补全闭合括号与引号并在状态栏提示“已自动补全不完整的末尾”（公开的严格 `format_json`/`minify_json` 不自动修复）；SQL 支持子句换行、`and`/`or` 缩进与去注释压缩，不改写关键字与字面量；有选区时只处理选区，全文档改写为单步撤销，语法错误在状态栏给出原因与错误码。
- **可扩展**：所有用户操作都是命令（可出现在命令面板中）；支持声明式资源包（`plugin.json` + `languages/*.json`）与原生 Rust 插件（`Plugin` trait + `PluginContext`）。
- **桌面界面**：基于 `egui/eframe`（OpenGL），自绘虚拟化编辑器视图；整体采用扁平紧凑风格（菜单 20px 行高、工具栏 22px 按钮、标签 25px 高、状态栏 16px 芯片、字号 12.5/11，选中态淡蓝填充 + 底部强调线），双色矢量图标工具栏（28 个彩色图标、分组分隔线、禁用态灰显），以及记事本造型应用图标（蓝色装订带、螺旋环、红色页边线与右下折角，内嵌为 EXE 原生图标资源与窗口运行时图标）、9 项完整菜单栏、自定义标签栏、状态栏（左侧文件与状态标签、右侧分组信息 + 三个开关芯片“列模式/空白字符/自动换行” + 编码/行尾/语言下拉 + 行列与缩进/行数/字符数）、文件夹工作区侧栏（懒加载树、刷新、点击打开文件）、可拖动的四标签查找/替换弹窗（历史下拉、选项芯片、模式单选、结果列表）、首选项窗口（常规/编辑器/外观三页）、可拖拽分栏、深色/浅色主题、命令面板、跳转到行、插件管理、关于与快捷键窗口。
- **双前端**：`ferrite` 桌面程序与 `ferrite-cli` 命令行工具共享同一文档引擎。
- **编码支持**：UTF-8、UTF-8 BOM、UTF-16 LE/BE、GB18030、Big5、Shift_JIS、EUC-KR、Windows-1252 的检测、解码与回写；LF/CRLF/CR 行尾检测与转换。

## 工程结构

```text
Ferrite/
├── crates/
│   ├── ferrite-core/       文档引擎：mmap 源、Piece Table、行索引、撤销、编码、搜索、统计
│   ├── ferrite-syntax/     数据驱动词法分析与语言注册表
│   ├── ferrite-plugin/     命令注册表、插件宿主、PluginContext、资源包发现
│   ├── ferrite-text-tools/ 参考原生插件（文档统计、行排序、清理行尾空白、JSON/SQL/XML/HTML 格式化与压缩）
│   ├── ferrite-config/     用户配置加载、校验与原子保存
│   ├── ferrite-app/        桌面应用（egui/eframe）
│   └── ferrite-cli/        命令行工具与基准工具
├── plugins/sample-pack/    资源包示例：为 `.log` 文件增加语法高亮
├── vendor/webbrowser/      本地安全实现（见下文“构建说明”）
├── docs/                   架构、插件与性能文档
├── scripts/                辅助脚本
└── .github/workflows/      CI：fmt / clippy / test / release 构建
```

依赖方向：

```text
ferrite-app ──► ferrite-core, ferrite-syntax, ferrite-plugin, ferrite-text-tools, ferrite-config
ferrite-cli ──► ferrite-core, ferrite-config
ferrite-text-tools ──► ferrite-plugin
ferrite-plugin ──► ferrite-syntax
ferrite-syntax, ferrite-config ──► （仅通用工具 crate）
```

更完整的设计说明见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。

## 快速开始

前置条件：Rust stable（`rust-version = 1.80`）与 Cargo；运行桌面界面需要可用的 OpenGL 环境。Windows 是主要开发与测试平台；界面基于跨平台的 `egui/eframe`，Linux/macOS 可从源码构建使用（尚未纳入持续集成测试矩阵）。

```bash
# 构建全部 release 二进制
cargo build --release --workspace

# 启动桌面编辑器（可传入若干文件路径）
cargo run --release -p ferrite-app -- README.md

# 命令行工具
cargo run --release -p ferrite-cli -- --help
cargo run --release -p ferrite-cli -- bench --size-mib 64
```

构建产物（由 Cargo 的 target 目录决定）：

- `target/release/ferrite.exe`（Linux/macOS 下为 `target/release/ferrite`）
- `target/release/ferrite-cli.exe`（Linux/macOS 下为 `target/release/ferrite-cli`）

如果环境变量 `CARGO_TARGET_DIR` 已被设置，产物会落在该目录的 `release/` 下而不是工程内的 `target/`。可在当前终端取消该变量后重新构建，把产物固定到工程目录：

```bash
# Git Bash
unset CARGO_TARGET_DIR && cargo build --release --workspace

# PowerShell
Remove-Item Env:CARGO_TARGET_DIR; cargo build --release --workspace
```

编译好的 `dist/` 目录用于本地存放 release 二进制副本（已加入 `.gitignore`，不随源码提交）。正式发布的预编译压缩包会在 GitHub Releases 中提供。

### 构建说明

- 仓库默认使用官方 crates.io 源。中国大陆贡献者如需加速，可在本地自行创建 `.cargo/config.toml` 配置镜像（例如清华稀疏索引 `sparse+https://mirrors.tuna.tsinghua.edu.cn/crates.io-index/`）；该文件已加入 `.gitignore`，不会提交到仓库。
- `eframe 0.29` 会通过 `egui-winit` 的 `links` 特性强制引入 `webbrowser 1.2.x`。上游在 Windows 上使用 `#[link(kind = "raw-dylib")]`，这要求 `x86_64-pc-windows-gnu` 工具链同时具备可工作的 `dlltool` 与 GNU `as`；部分精简工具链只带 `dlltool.exe` 而缺少 `as.exe`，导致链接失败。`vendor/webbrowser` 是仅依赖 `std`、零 `unsafe` 的本地兼容实现，只提供 `egui-winit` 唯一用到的 `open()`（通过系统默认程序打开 URL，不经过 shell）。它通过根 `Cargo.toml` 的 `[patch.crates-io]` 接入，其余 GUI 代码与上游完全一致。快捷列表中的“打开链接”场景即由它处理。

## 命令行工具

`ferrite-cli` 不依赖参数解析框架，进程启动快，适合脚本与性能基准。

| 子命令 | 说明 |
|--------|------|
| `info [--json] <FILE>...` | 输出文件字节数、文档长度、行数、编码、行尾、是否内存映射、分片数与解码错误标记 |
| `stats [--json] <FILE>` | 单趟流式统计字节、行、字符、词 |
| `search [选项] <QUERY> <FILE>...` | 搜索匹配；支持 `-s` 区分大小写、`-w` 全词、`-E` 正则、`-m N` 每文件上限、`-c` 计数、`-l` 仅文件名、`--json` NDJSON |
| `convert [选项] <INPUT> <OUTPUT>` | 编码与行尾转换；`--encoding`、`--line-ending`、`-q` |
| `bench [--size-mib N] [--json] [FILE]` | 测量打开、统计扫描、首屏读取、随机访问与全文搜索；未给 `FILE` 时生成 `N` MiB 确定性样本 |
| `config <path\|show>` | 打印配置文件路径或当前生效配置 JSON |

示例：

```bash
# 查看文件信息
ferrite-cli info --json notes.txt

# 区分大小写、全词搜索并显示行号列号
ferrite-cli search -s -w "TODO" src/*.rs

# 统计匹配数量
ferrite-cli search -c "needle" large.log

# 转为 UTF-8 BOM + CRLF
ferrite-cli convert --encoding utf-8-bom --line-ending crlf in.txt out.txt

# 生成 64 MiB 样本并运行基准
ferrite-cli bench --size-mib 64
```

退出码：`0` 成功（`search` 至少一个匹配）；`1` 运行失败（`search` 无匹配）；`2` 命令行用法错误。错误以 `ferrite-cli: error[<code>]: <message>` 输出到 stderr，`code` 为稳定的 `snake_case` 标识。

## 桌面界面

![Ferrite 主窗口](docs/images/main-window.png)

- **菜单栏**：文件（新建/打开/打开文件夹/最近打开/保存/全部保存/另存为/重新加载/运行当前文件/关闭标签页/关闭所有/退出）、编辑（撤销/重做/剪切/复制/粘贴/全选/列选择模式/复制当前行/删除当前行/上移行/下移行/行注释/大写/小写/清理行尾空白/排序/折叠当前块/折叠全部/展开全部/格式化文档/压缩文档/查找/替换/在文件中查找/跳转到行/命令面板）、搜索、视图（自动换行/空白字符/列选择模式/行号/当前行高亮/缩进参考线/语法高亮/书签/主题/字号/工具栏/文件夹侧栏/全屏）、编码（UTF-8、UTF-8 BOM、UTF-16 LE/BE、GB18030、Big5、Shift_JIS、EUC-KR、Windows-1252）、语言、插件、设置（首选项/快捷键）、帮助。下拉菜单统一自绘：每行 22px 高，左侧 14px 单色矢量图标（约 60 个命令各自对应专属图标，不依赖字体符号），右侧对齐快捷键提示，打开/关闭一类的开关项在最右以蓝色矢量勾选标记表示状态，编码/语言等单选列表在左侧勾选列标示当前项；“最近打开”为悬停展开的子菜单，列出带文件图标的最近文件并在悬停时显示完整路径。
- **工具栏**：28 个 16px 双色自绘矢量图标（纸张、绿色运行播放键、蓝色放大镜、琥珀色文件夹、红色剪切、绿色替换等），置于 22px 紧凑按钮内，按“文件/运行 | 剪贴板 | 撤销/重做 | 查找/替换 | 全部折叠/展开 | 格式化/压缩 | 视图开关（自动换行/空白字符/列模式/书签） | 缩放 | 侧栏/主题/设置/命令/全屏”分组，鼠标悬停显示名称与快捷键；不可用的命令（如无选区时的剪切/复制）自动灰显；选中的开关以淡蓝底 + 底部强调线标示。
- **标签栏**：25px 高的自绘扁平标签（活动标签底部 2px 强调条、未保存圆点 `●`、关闭十字）、中键关闭、`＋` 新建标签；标签过多时可横向滚动。
- **状态栏**：左侧显示文件名、`● 未保存`、`列选择`、`大文件模式` 标签与最近一条状态消息；右侧按组排列 `自动换行`、`空白字符`、`列模式` 三个可点击开关芯片，以及总行数 · 字符数、缩进宽度、语言 / 行尾 / 编码三个下拉（就地切换或转换）、`行 X, 列 Y`。
- **运行当前文件**：工具栏绿色播放按钮、`文件 → 运行当前文件`、命令面板或 `F5` 均可运行当前标签页（运行前自动保存未保存的修改，未命名文档会弹出“另存为”）。HTML / HTM 直接用系统默认浏览器打开；CMD / BAT、Shell（`.sh` / `.bash` / `.zsh`，Windows 使用 Git Bash，需要已安装 bash / Git for Windows）、PowerShell、Python、Node.js、Ruby、PHP、Lua 脚本弹出应用内“工作控制台”，显示工作目录与命令、实时输出与退出码，支持停止、清空和复制输出；无扩展名脚本按 shebang 识别，SSH 远程文件暂不支持直接运行。
- **工作区侧栏**：打开文件夹后以懒加载树展示目录；点击栏头按钮可刷新或切换文件夹；点击文件直接在编辑区打开（已打开则切换过去）。右键文件或文件夹可新建文件/新建文件夹、重命名、剪切/复制/粘贴、移动到…、复制到…、删除（带未保存标签页提醒的确认框）、在文件管理器中显示、刷新此目录与复制路径/名称/所在目录；指针在侧栏上时可使用 `F2`、`Delete`、`Ctrl+C/X/V` 快捷操作，重命名或移动后已打开标签页自动跟随新路径，搜索结果同步刷新。
- **SSH 远程资源管理器**：在左侧边栏保存并常驻多个 SSH 连接，展开目录、点击远程文件下载到缓存后编辑、`Ctrl+S` 保存回远端。右键远程文件或文件夹可新建文件/新建文件夹、重命名、剪切/复制/粘贴、移动到…、复制到…（递归流式复制）、删除（递归，符号链接只解除链接）、上传本地文件或文件夹、下载文件或文件夹到本地、刷新此目录、复制远程路径/名称/所在目录，连接右键可编辑或删除连接；重命名/移动会同步更新已打开远程标签页，批量操作在后台单 worker 队列执行并显示进度。
- **会话快照与自动备份**（参考 Notepad++）：关闭窗口时把打开的所有标签页（含未命名文档与未保存编辑）保存到 `%APPDATA%/Ferrite/backup`，下次启动原样恢复标签顺序、活动标签、未保存标记、光标行列与滚动位置；保存、放弃或关闭标签时清理对应备份，程序崩溃后也能从最近一次自动备份恢复。
- **右键菜单**（参考 Notepad++）：编辑区、标签栏与资源管理器侧栏均有右键菜单。编辑区右键先把光标定位到点击处（点在已有选区内时保留选区，方便直接复制/剪切），弹出自绘置顶菜单（靠近窗口底部自动向上翻转），含撤销/重做、剪贴板与全选、列选择模式、行注释，以及「大小写与缩进 / 行操作 / 折叠与书签 / 格式化 / 查找与导航 / 复制路径」分组子菜单；每一行整行可悬停/点击（含右侧快捷键与三角箭头区域，鼠标可直接滑入二级菜单，子菜单越界时自动向左展开并贴底），图标、快捷键、勾选与灰显状态与顶部菜单一致。标签栏菜单提供保存/另存为/重载、关闭左侧·右侧·其他·未修改·全部、打开文件所在文件夹与复制完整路径/文件名/目录路径；侧栏菜单提供打开文件、在文件管理器中打开、复制路径/名称与刷新。
- **查找 / 替换弹窗**：`Ctrl+F` / `Ctrl+H` / `Ctrl+Shift+F` 打开居中的浮动弹窗（`egui::Area` 绘制，带边框与投影，拖动顶部标签条即可移动位置，位置在当前会话内保持），按“查找 / 替换 / 文件查找 / 标记”四个标签组织，行距紧凑、字段与按钮同高（18px）；查找目标与替换为输入框带历史下拉；每组操作一行扁平按钮（查找下一个、计数、在当前文件中查找、查找所有打开文件 / 替换、全部替换 / 在文件中查找、在文件中替换、选择文件夹…、清除结果 / 标记全部、清除标记、计数）；选项芯片为反向查找、全字匹配、匹配大小写、循环查找、选取范围内，模式单选为普通、扩展、正则表达式，另有“匹配新行”（仅正则模式可用）。状态消息与结果列表（当前文件或所有打开文件，含文件名/行/列/预览，点击定位）显示在按钮行下方；点击弹窗空白区域不会穿透到编辑器，`Esc` 先关闭历史下拉再关闭弹窗。
- **文件查找与文件替换**：递归搜索当前文件夹（默认工作区目录或活动文档所在目录，可另选），结果按文件分组展示（行号、列号与内容预览，点击打开并选中）；“在文件中替换”直接原子写回匹配文件、重载未修改的打开标签，替换成功后清空旧结果列表，跳过超限搜索。
- **首选项**：三页设置（常规：会话恢复、大文件与高亮阈值；编辑器：字号、Tab 宽度、自动换行、空白字符、行号、当前行高亮、缩进参考线、自动闭合括号、语法高亮；外观：深色主题、工具栏、工作区侧栏）。修改后点击“应用”或关闭窗口即写入配置文件。
- 每个菜单项与命令面板项都对应一个命令 id；命令面板（`Ctrl+Shift+P`）支持输入过滤、方向键选择、回车执行、Esc 关闭。
- 未保存的标签页在关闭标签、窗口或退出时会弹出“保存/不保存/取消”确认。
- 支持把文件拖入窗口打开；查找替换、在文件中查找、跳转到行、首选项、确认对话框等为浮动/停靠面板并自动聚焦输入框。

![查找替换弹窗](docs/images/find-replace.png)

![在文件中查找弹窗](docs/images/find-in-files.png)

![列模式矩形选择](docs/images/column-mode.png)

![空白字符与换行显示](docs/images/whitespace.png)

![视图菜单：图标与开关勾选](docs/images/view-menu.png)

![JSON 代码折叠与行尾折叠胶囊](docs/images/folding.png)

![JSON 格式化（2 空格缩进）](docs/images/formatting.png)

![Markdown 富文本编辑：标题、粗体、代码块、列表与引用块按排版显示](docs/images/markdown-rich.png)

> 界面截图位于 `docs/images/`：`main-window.png`（深色主题主界面与折叠槽）、`view-menu.png`（视图菜单：每项 14px 自绘矢量图标、开启项右侧蓝色勾选标记、悬停高亮）、`find-replace.png`（替换弹窗：历史下拉、选项芯片、模式单选与当前文件结果列表）、`find-in-files.png`（文件查找弹窗：文件夹行与按文件分组的结果列表）、`column-mode.png`（列模式矩形选区 + 空白字符显示）、`whitespace.png`（空格 `·`、Tab `→`、换行 `↵` 可视化）、`folding.png`（JSONC 折叠槽 `−`/`+` 与 `… N 行` 胶囊）、`formatting.png`（压缩 JSON 一键格式化为 2 空格缩进）。

### 快捷键

| 操作 | 快捷键 |
|------|--------|
| 新建 / 打开 / 保存 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` |
| 另存为 / 全部保存 | `Ctrl+Shift+S` / 文件菜单 |
| 关闭标签页 | `Ctrl+W` |
| 重新加载 | `Ctrl+R` |
| 撤销 / 重做 | `Ctrl+Z` / `Ctrl+Y` 或 `Ctrl+Shift+Z` |
| 剪切 / 复制 / 粘贴 | `Ctrl+X` / `Ctrl+C` / `Ctrl+V` |
| 全选 | `Ctrl+A` |
| 按词删除 | `Ctrl+Backspace` / `Ctrl+Delete` |
| 查找 / 替换 | `Ctrl+F` / `Ctrl+H` |
| 查找下一个 / 上一个 | `F3` / `Shift+F3` |
| 在文件中查找 | `Ctrl+Shift+F` |
| 跳转到行 | `Ctrl+G` |
| 命令面板 | `Ctrl+Shift+P` |
| 复制当前行 / 删除当前行 | `Ctrl+D` / `Ctrl+Shift+L` |
| 上移 / 下移行 | `Ctrl+Shift+↑` / `Ctrl+Shift+↓` |
| 切换行注释 | `Ctrl+/` |
| 折叠 / 展开当前块 | `Ctrl+Shift+[` |
| 全部折叠 / 全部展开 | `Ctrl+Alt+[` / `Ctrl+Alt+]` |
| 格式化文档 / 压缩文档 | `Ctrl+Alt+F` / `Ctrl+Alt+M` |
| 转换为大写 / 小写 | `Ctrl+Shift+U` / `Ctrl+U` |
| 切换书签 / 上一下书签 | `Ctrl+F2` / `F2`、`Shift+F2` |
| 放大 / 缩小 / 重置字号 | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |
| 缩进 / 反缩进 | `Tab` / `Shift+Tab` |
| 切换标签页 | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| 全屏 | `F11` |
| 列选择（矩形） | `Alt+拖动`，或开启列模式后拖动 |
| 调整列选区 / 退出列选区 | 列模式下 `←/→/↑/↓/Home/End` / `Esc` |
| 按单词移动 / 按页移动 | `Ctrl+←/→`、`PageUp` / `PageDown` |
| 按行选择 / 按词选择 | 点击行号栏 / 双击文本 |

> 编辑器获得焦点时，字号缩放也支持 `Ctrl+鼠标滚轮`。

## 配置

配置文件位于：

- Windows：`%APPDATA%/Ferrite/config.json`
- Linux / macOS：`$XDG_CONFIG_HOME/ferrite/config.json` 或 `~/.config/ferrite/config.json`

首次运行自动使用默认值；文件损坏时回退默认值并在启动提示中报告错误码，不会阻止启动。

会话状态保存在配置目录中：`session.json` 记录标签列表（含未命名标签、未保存标记、光标偏移与备份文件名），`backup/*.bak` 保存未保存缓冲区的编辑内容。停止输入约 0.7 秒后自动备份（持续输入时至少每 4 秒备份一次），退出时强制刷新快照；标签保存、放弃修改或关闭后自动删除对应备份。即使程序崩溃，下次启动也会从最近一次自动备份恢复。

| 字段 | 默认值 | 说明 |
|------|--------|------|
| `font_size` | `15.0` | 编辑器字号（逻辑像素，范围 10–36） |
| `tab_width` | `4` | Tab 宽度（1–16） |
| `show_line_numbers` | `true` | 显示行号栏 |
| `syntax_highlighting` | `true` | 启用语法高亮 |
| `highlight_limit_bytes` | `4194304` | 超过该大小的文件默认关闭高亮（64 KiB–256 MiB） |
| `large_file_threshold_bytes` | `16777216` | 大文件提示阈值 |
| `restore_session` | `true` | 类 Notepad++ 的会话快照：完整保留并恢复打开的标签（顺序、活动标签、未命名文档）、`backup/` 中未保存的编辑内容以及光标/滚动位置。退出窗口时写入快照并直接关闭、无需逐个确认；没有会话记录时只新建空白标签（不会打开最近文件列表） |
| `session_files` | `[]` | 旧版仅文件会话列表（`session.json` 不存在时回退使用，按标签顺序，最多 64 个） |
| `session_active` | `0` | 旧版会话活动标签在 `session_files` 中的下标 |
| `recent_files` | `[]` | 最近打开的文件（最多 12 个，与会话相互独立） |

## 扩展与插件

- **资源包（无需编译）**：将含 `plugin.json` 与可选 `languages/*.json` 的目录放入用户插件目录
  `%APPDATA%/Ferrite/plugins/`（或 `~/.config/ferrite/plugins/`）即可在下次启动时加载。仓库自带
  `plugins/sample-pack`，加载后可为 `.log` 日志文件增加关键字高亮。
- **原生插件**：实现 `ferrite_plugin::Plugin<C>`，向 `CommandRegistry` 注册命令；宿主以事务方式注册，失败时回滚已注册命令。宿主通过 `PluginContext` 暴露活动文档读写、状态栏消息等能力，插件无需依赖任何 GUI 类型即可单测。

详见 [docs/PLUGINS.md](docs/PLUGINS.md)。

## 性能实测

在同一台 Windows 开发机上用 `ferrite-cli bench` 对固定文件测量（release、LTO、`codegen-units = 1`、热文件缓存，取稳定状态）：

| 文件 | 打开（mmap + 行索引） | 全文统计扫描 | 首屏 50 行 | 随机访问 1000 次 | 全文搜索 `needle` |
|------|----------------------|--------------|-----------|-----------------|-------------------|
| 64 MiB / 1,147,691 行 | 60.1 ms | 62.6 ms（1023.6 MiB/s） | 0.011 ms | 0.6 ms | 7.8 ms（8239.9 MiB/s，11,831 匹配） |
| 256 MiB / 4,589,799 行 | 236.5 ms | 253.0 ms（1011.6 MiB/s） | 0.013 ms | 0.9 ms | 31.3 ms（8111.4 MiB/s，47,317 匹配） |

- `ferrite-cli --version` 中位启动耗时 15.3 ms（最小 13.3 ms）；`ferrite --version`（不创建窗口的最短路径）中位 77.7 ms（最小 75.4 ms）。
- release 体积：`ferrite-cli.exe` 约 1.95 MiB（2,043,904 字节），`ferrite.exe` 约 6.25 MiB（6,552,064 字节，含 30 种语言识别、代码折叠、Markdown 富文本编辑、JSON/SQL/XML/HTML 格式化、27 图标双色矢量工具栏、内嵌多尺寸记事本图标资源与扁平紧凑界面）。
- Markdown 富文本投影响应速度约 94 MiB/s（典型行 0.78 µs）；光标换行时只重新投影新旧两行，其余缓存保持有效。

- 上表为一次干净的单进程测量值；同一台机器连续复测时受后台负载影响，各项可能有约 ±15% 的波动，绝对值请以本机复现为准。

完整方法、内存特征与复现命令见 [docs/PERFORMANCE.md](docs/PERFORMANCE.md)。

## 质量与测试

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python <rust-best-practices>/scripts/rust_check.py .
```

当前工作区共 301 项测试通过（272 项单元/集成测试 + 29 项文档测试，0 失败），覆盖：

- 文档打开/保存往返、各编码与行尾检测、大文件流式搜索、跨块词法状态；
- 撤销/重做合并、选区与多光标动作、替换全部、`replace_many` 多行批量替换（整组单步撤销）、切片边界；
- 搜索内核的扩展模式转义（`\n`/`\t`/`\xHH`/`\u{...}`，非法转义报结构化错误）、普通/扩展/正则三种替换模板、多行锚点与“匹配新行”、带范围的 `find_next_in` / `find_previous_in` / `find_all_in` / `count_matches_in` / `replace_next_in` / `replace_all_in`、范围越界与跨行替换边界；
- 在文件中替换的原子写回、无临时文件残留、扩展转义与命中上限中止保护，查找面板的标签/模式枚举与历史去重；
- 列模式几何（双向拖拽的边界归一化、多字节字符列偏移、超短行截断、列块复制/插入/替换/删除、零宽列光标的前删/后删/上下左右移动、列选区改写后的光标与撤销行为）；
- 桌面端的显示行投影与截断、显示偏移到原始偏移的逆映射、高亮缓存失效与检查点、软换行布局与行矩形拆分、滚动计算、括号匹配与自动配对、按词选区、主题色板与 egui 主题固定、菜单/工具栏命令存在性、全部内置命令的菜单图标映射、图标绘制（含矢量勾选标记）、文件夹树刷新；
- 30 种内置语言与 JSON 家族/特殊文件名的扩展名识别、语言缩进与折叠元数据、按语言适配的 Tab/空格与智能换行（含冒号后缩进）、花括号/缩进/标记/标题四类折叠区域扫描与字符串/注释忽略、CRLF/CR 行尾折叠行号、折叠状态的隐藏行映射与可见行序、非连续可见行的增量高亮缓存、折叠时移出光标；
- JSON/JSONC/JSON5/JSONL、SQL 与 XML/HTML 的格式化与压缩（保留键顺序、注释与扩展语法、多顶层值序列、截断尾部自动补全、SQL 子句换行与字面量保留、自闭合标签、行尾与缩进选项、错误定位）；
- CLI 的参数解析（含错误分支）、搜索输出、转换字节级断言与基准报告结构。

`ferrite-core/src/source.rs` 中有一处 `unsafe` 用于 `memmap2::MmapOptions::map`，已附 `SAFETY` 注释说明文件句柄生命周期与只读映射约束；其余生产代码不含 `unsafe`、`unwrap()`、`expect()`、`panic!`。

## 文档

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — 整体架构、数据模型、关键算法与扩展点（中文）
- [docs/PLUGINS.md](docs/PLUGINS.md) — 资源包格式、语言定义 schema、原生插件接口（中文）
- [docs/PERFORMANCE.md](docs/PERFORMANCE.md) — 性能设计、实测数据与基准复现（中文）
- [CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md) — 贡献指南（中文）/ [English](CONTRIBUTING.md)
- [CHANGELOG.md](CHANGELOG.md) — 版本变更记录 / Changelog

## 参与贡献

欢迎提交 Issue 和 Pull Request！开始前请阅读 [CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md)，并遵守 [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)。发现安全漏洞时请勿公开提 Issue，请按 [SECURITY.md](SECURITY.md) 中的方式报告。

## 许可与第三方声明

- 本项目以 **MIT 许可证** 发布，全文见 [LICENSE](LICENSE)。图标与界面素材为本项目原创，同样采用 MIT 许可。
- 第三方 Rust 依赖的许可证清单及 `encoding_rs` 所需的 BSD-3-Clause 声明见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。感谢 egui/eframe、memmap2、regex、encoding_rs 等开源项目的作者与贡献者。
