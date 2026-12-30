# Ferrite 性能设计、实测与基准复现

本文说明 Ferrite 针对“启动快、打开大文件快、滚动与搜索流畅”所做的设计取舍，并给出在当前开发环境中的 release 实测数据和复现方法。

## 1. 测量环境与方法

- 平台：Windows x86_64，Rust stable 1.98.1，`x86_64-pc-windows-gnu`。
- 构建配置（根 `Cargo.toml`）：

  ```toml
  [profile.release]
  opt-level = 3
  lto = true
  codegen-units = 1
  strip = "symbols"
  panic = "abort"
  ```

- 测试文件：由确定性脚本生成的类源码 UTF-8 文件（LF 行尾，每 97 行包含一次 `needle`）：
  - 64 MiB：`67,108,897` 字节，`1,147,691` 行；
  - 256 MiB：`268,435,475` 字节，`4,589,799` 行。
- 测量工具：`ferrite-cli bench <FILE>`。文件已存在于磁盘并被操作系统文件缓存热身后运行；每次调用都是独立进程，重新执行 `Document::open`。
- 每个耗时来自进程内 `std::time::Instant`；`open` 包含 `mmap` + UTF-8 校验 + 行索引构建 + 行尾探测，`stats` 是整文件一次流式扫描，`viewport` 是读取前 50 行，`random access` 是 1000 次均匀分布偏移的 `line_col` + 行文本读取，`search` 是全文查找 `needle`。

> 说明：对刚由 `bench` 自己写出的样本文件，`open` 会明显更慢（64 MiB 首次约 536 ms、256 MiB 约 716 ms），主要来自新建文件首次映射/安全软件扫描等系统级冷启动成本。下表使用已存在于磁盘并被文件缓存热身后的稳定状态数据，为一次干净的单进程测量值；同一台机器连续复测时受后台负载影响，`open`/`stats`/`search` 等各项可能出现约 ±15% 的波动（例如 256 MiB 的 `open` 在 4 次连续测量中为 245.9–311.5 ms），绝对值请以本机复现为准。

## 2. 实测结果

### 2.1 大文件操作（release）

| 指标 | 64 MiB / 1,147,691 行 | 256 MiB / 4,589,799 行 |
|------|-----------------------|-------------------------|
| `open`（mmap + 行索引） | **60.1 ms**（约 1.06 GiB/s） | **236.5 ms**（约 1.08 GiB/s） |
| `stats` 全文扫描 | 62.6 ms（1023.6 MiB/s） | 253.0 ms（1011.6 MiB/s） |
| 首屏 50 行读取 | 0.011 ms | 0.013 ms |
| 随机访问 1000 次（`line_col` + 读行） | 0.6 ms | 0.9 ms |
| 全文搜索 `needle` | 7.8 ms（8239.9 MiB/s，11,831 匹配） | 31.3 ms（8111.4 MiB/s，47,317 匹配） |
| `bench` 总计（不含样本生成） | 131.4 ms | 523.3 ms |

观察：

- 行索引构建与文件大小近似线性，256 MiB 的 `open` 约为 64 MiB 的 3.9 倍（文件为 4 倍），来自一次性 `memchr2` 扫描与索引分配。
- 搜索速度达到 8 GiB/s 量级，说明未编辑文件上直接对 mmap 字节运行 `regex::bytes` 的正则引擎路径没有额外拷贝；按“选取范围内”或“在当前文件中查找/标记”调用 `_in` 范围 API 时只扫描限定区间，不产生额外全文拷贝。
- 首屏与随机访问耗时为亚毫秒到约 1.5 毫秒，不随文件总行数线性增长（`line_col` 使用行起始数组二分查找）。

### 2.2 启动与体积

| 指标 | 实测 |
|------|------|
| `ferrite-cli --version` 进程启动（15 次中位） | 15.3 ms（最小 13.3 ms） |
| `ferrite-cli info <64 MiB 文件>` 端到端含进程启动（中位） | 82.2 ms（最小 78.8 ms） |
| `ferrite --version`（不创建窗口的最短 GUI 入口，中位） | 77.7 ms（最小 75.4 ms） |
| `ferrite-cli` release 二进制 | 2,043,904 字节（约 1.95 MiB） |
| `ferrite` release 二进制 | 6,552,064 字节（约 6.25 MiB，含 30 种语言识别与语言画像、代码折叠、Markdown 富文本编辑、JSON/SQL/XML/HTML 格式化、27 图标双色矢量工具栏、原生内嵌记事本多尺寸图标资源、单色矢量菜单图标与自定义菜单行、扁平紧凑界面与完整菜单/侧栏/查找弹窗） |

`ferrite-cli` 手写参数解析并只依赖 `std`、`serde`/`serde_json`、`ferrite-core`、`ferrite-config`，没有异步运行时或大型 CLI 框架，因此启动稳定在十几到二十几毫秒（受系统负载影响）。`ferrite` 的 `--version` 只验证二进制入口与动态加载成本（未创建窗口）；完整 GUI 首帧需要窗口系统与 OpenGL 上下文，在本无头测量环境中未纳入自动计时。

### 2.3 各规模典型行为小结

| 文件规模 | 打开感受 | 内存特征 |
|----------|----------|----------|
| 几 KiB–几 MiB | 毫秒级 | 原文件映射 + 行索引（每行 8 字节） |
| 16–64 MiB | 数十毫秒 | 不复制原文；高亮默认上限 4 MiB 后可关闭 |
| 256 MiB+ | 约 0.2–0.5 秒 | 行索引约 37 MB（4.59M 行）；浏览只触达可见页 |

默认 `highlight_limit_bytes = 4 MiB` 会让更大文件默认关闭语法高亮；`large_file_threshold_bytes = 16 MiB` 标记大文件。即使开启高亮，界面也只对可视行及前后各 256 行词法分析（见第 4 节）。

## 3. 性能从何而来

### 3.1 打开：零拷贝 + 流式索引

- `Document::open` 对 UTF-8 文件只做 `mmap`，不把文件读入 `Vec<u8>`；`Origin::Mapped` 持有映射，文本访问按范围借用。BOM 通过偏移跳过而不是复制。
- 整文件 UTF-8 校验使用 `simdutf8`。
- 行索引用 `memchr::memchr2(b'\r', b'\n')` 批量定位换行，一次遍历得到全部行首；构造后每行仅占 8 字节偏移。
- 非 UTF-8 文件才解码到堆内存；这是支持 GB18030/UTF-16 等编码的必要成本。

### 3.2 编辑：Piece Table + 增量行索引

- 插入文本追加到 add buffer，原文件字节永不搬移；即使编辑 256 MiB 文件，单次按键只追加几个字节并修改少量 Piece 元数据。
- `LineIndex::apply_replace` 只重扫受编辑影响的行，之后的行首偏移整体平移 `delta`，避免整文件重建；连续输入通过撤销合并只保留一个逻辑撤销步。
- 编辑后 `slice()` 可能跨多个 Piece，此时才分配拼接；未编辑时保持零拷贝。

### 3.3 搜索

- 未编辑的连续文档直接交给 `regex::bytes`，无中间拷贝，因此对 256 MiB 的全文扫描约 30 ms。
- 编辑后的多 Piece 文档：字面量查询使用 1 MiB 固定窗口 + 至少 64 KiB（或 4 × 查询长度）重叠流式搜索，内存有界；无界正则（如 `a.*b`）改用临时快照保证正确性。
- 扩展模式先把查询中的 `\n`/`\t`/`\xHH`/`\u{...}` 等转义展开为字面字节再走同一套匹配路径；普通模式与扩展模式仍是字面量查询，可享受流式窗口，只有正则模式才走 `regex::bytes`。
- `find_next_in` / `count_matches_in` / `replace_all_in` 等范围 API 使用 3.3 节同一内核，只在 `range` 内统计完全包含的匹配（跨出范围的匹配被忽略）；界面的“选取范围内”“计数”“标记全部”与替换都复用这些接口。

### 3.4 界面渲染：虚拟化 + 增量高亮

- 编辑器不使用一次性布局整篇文档的控件，而是每帧只布局可视区域内的行（典型 50–100 行）；`show_editor_view` 通过行高与滚动偏移直接计算首行，避免线性扫描。
- `text::build_display_line` 对单行最多投影 32 KiB（超出部分截断并追加 `…`），防止超长行（如压缩后的单行 JSON）拖垮帧时间；Tab 展开与 token 偏移重映射在一次遍历内完成。
- `HighlightCache` 只缓存视口 ±256 行，超过 16,384 行时淘汰远端条目；每 128 行保存一次 `LexerState`，跳转到文件中部最多重词法化 128 行即可继续，而不是从头分析整个文件。
- 编辑后 `Tab::sync_highlight` 根据编辑器 `revision` 与 `last_edit_offset` 仅从受影响行向下失效，其余缓存保持有效；折叠后的非连续可见行通过 `HighlightCache::prepare_lines` 合并为连续段复用同一缓存。
- 折叠扫描与文档语言、行数、修订号绑定：仅在文档变化或语言切换时重算区域；普通滚动、光标移动、折叠/展开只操作可见行序映射，不重扫文本；超过 32 MiB 的文件跳过折叠扫描以保持大文件打开速度（实测 24.3 MB 的 SQL 文件在 release 下完整扫描折叠区域约 32 ms，得到 201 个可折叠区域）。
- 格式化/压缩只在命令触发时运行，按当前语言选择解析器，保持字符串字面量与键的原样输出，不引入额外常驻内存（实测 release 下 512 KB SQL 片段格式化/压缩均约 1 ms；截断 JSON 修复只在严格解析失败后按换行边界回退尝试，上限 80 个切点、候选上限 160 个）。
- 绘制按 token 段构造 `LayoutJob`（等宽字体、ASCII 使用固定字符宽度）并缓存字形布局，避免对每个字符重复测量。
- Markdown 富文本模式（`markdown.rs`）仍按视口虚拟化：只投影可视行 ±256 行的 `DisplayLine`，每行只做单行解析（不构建整篇语法树）。release 实测 4 MiB（137,070 行）Markdown 全量富文本投影 42.5 ms（约 94 MiB/s），典型混合行 0.78 µs/行；光标换行时缓存只失效新旧两行，其余行保留，滚动一屏的 600 行缓存窗口一次性重建约 0.5 ms；在 4 MiB 默认高亮上限内均可用，超过上限自动退回纯文本显示。
- 界面不启动后台线程或异步运行时；快捷键路径只做 O(1) 分发。

### 3.5 CLI

- 参数解析手写、无 `clap` 等重依赖；`ferrite-cli` 仅链接必要 crate，二进制约 1.95 MiB，冷启动约 12–23 ms。
- `bench` 的样本生成器复用单个 `BufWriter`（256 KiB 缓冲）与格式化行；测量自身只做一次遍历的统计与搜索，结果含 `MiB/s` 以便不同文件对比。

### 3.6 内存估算

| 结构 | 开销 |
|------|------|
| 原始文件内容（UTF-8） | 由操作系统按页按需映射，不占堆（常驻内存随访问页增长） |
| 行索引 `starts` | 每行 8 字节；64 MiB/1.15M 行约 8.8 MiB，256 MiB/4.59M 行约 35.0 MiB |
| 高亮行缓存 | 最多 16,384 行 `DisplayLine`，仅视口附近保留；单行投影上限 32 KiB |
| 编辑缓冲 | 仅追加新输入文本；Piece 元数据与撤销记录随编辑次数线性增长 |
| 非 UTF-8 文件 | 解码后的 UTF-8 文本（约原大小）+ 行索引 |

## 4. 基准复现

```bash
# 1) 构建 release
cargo build --release --workspace

# 2) 直接运行内置基准（生成 64 MiB 样本并在结束时删除）
target/release/ferrite-cli bench --size-mib 64

# 3) 对固定文件重复测量（推荐比较时使用）
target/release/ferrite-cli bench path/to/large-file.txt
target/release/ferrite-cli bench --json path/to/large-file.txt

# 4) 单独观察各阶段
target/release/ferrite-cli info --json path/to/large-file.txt
target/release/ferrite-cli stats --json path/to/large-file.txt
target/release/ferrite-cli search -c needle path/to/large-file.txt
```

`bench --json` 输出字段：

| 字段 | 含义 |
|------|------|
| `file`, `generated` | 被测文件路径；是否为临时生成样本 |
| `bytes`, `lines`, `encoding`, `line_ending`, `memory_mapped`, `pieces` | 文件与文档结构 |
| `open_ms` | `Document::open` 耗时 |
| `stats_ms`, `stats_mib_per_s`, `stats_chars`, `stats_words` | 全量统计耗时与结果 |
| `viewport_ms`, `viewport_lines` | 读取前 50 行耗时 |
| `random_access_ms`, `random_access_lookups` | 1000 次随机行/列定位与读行 |
| `search_ms`, `search_mib_per_s`, `search_query`, `search_matches` | 全文搜索耗时、吞吐与命中数 |
| `total_ms` | 基准总耗时（生成样本时包含样本写入时间） |

## 5. 已知边界与后续优化方向

- 打开时仍会完整建立行索引，256 MiB 文件约 0.2–0.5 s；如果未来需要“秒开”GB 级文件，可考虑分块惰性行索引或按需建立索引，代价是行数/滚动条范围需要估算。
- 正则搜索在编辑后的多 Piece 文档上会物化快照；超大且频繁编辑的文件配合复杂正则会增加一次线性拷贝。字面量搜索始终使用有界滑动窗口。
- GUI 完整首帧时间尚未自动化测量；当前只测量了无窗口启动路径与引擎各阶段。
- 文本渲染逐行构造 `LayoutJob` 并为每个 token 段设置格式；在几万行以上的可视区（超大窗口）可能需要进一步限制最大渲染行数。
