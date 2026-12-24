# MyViewer 设计文档

> 本地单用户 Markdown 阅读器 + 随手笔记桌面应用。
> 本文档在完成实现后整理，并在补做 feature-dev 的 **Phase 4（架构评审）** 与 **Phase 6（独立代码审查）** 后更新。第 8 节记录审查发现；高优先级 H1–H6、笔记原子写、对应测试与 README 更正已于 2026-12-20 完成（见 8.5），其余中低优先级项保留记录、未修改。

## 1. 需求与范围

**原始需求**：从零开发一个本地单用户 Markdown 阅读器 + 笔记桌面应用：能打开/浏览本地 Markdown 文件夹并渲染阅读，能随手记笔记并本地保存，界面简洁，资源占用小，一份代码多端可用。

**澄清后的范围**

| 项 | 决定 |
| --- | --- |
| 平台 | 桌面三端：Windows / macOS / Linux |
| 笔记形态 | 独立笔记库 + 列表（不混在打开的文档文件夹里） |
| 额外功能 | 深色 / 浅色主题、代码高亮、按目录分组折叠的递归文件树 |
| 技术栈 | 初始选 Tauri（Rust + 系统 WebView）；后因资源目标改为纯 Rust 原生（egui + 软件渲染） |
| 资源目标 | 相对 Tauri 版「压缩十倍且不影响用户体验」 |

**非目标**：多用户/账号、云同步、编辑原 Markdown 文档、插件系统、移动端。

**编码约定（用户 CLAUDE.md）**：简洁优先（只写解决问题所需的最少代码，不做推测性设计）、精准改动（不重构没坏的东西）、多步骤先列「步骤 → 验证项」、不确定先提问。本文档第 8 节也按此约定区分「必须修 / 建议改 / 可接受」。

## 2. 演进：两代架构

### 2.1 第一代：Tauri 版（仅保留在本地开发目录作行为参照，未纳入本仓库）

- Rust 后端（`src-tauri/src/lib.rs`，382 行，6 个单元测试）+ 原生 JS 前端（`src/main.js` 443 行、`markdown.js` 70 行、`api.js` 25 行、`styles.css` 766 行、`index.html` 59 行，共 1,745 行）。
- 后端命令：扫描/读取 Markdown，设置 asset 目录白名单，笔记 CRUD；前端用 markdown-it（`html:false`、`linkify:true`）+ highlight.js 渲染，Tauri CSP 限制资源来源。
- 实测资源（Windows 11，WebView2，7 个进程合计）：工作集 320.2 MB、私有提交 179 MB、任务管理器「内存」（私有工作集）75 MB。

### 2.2 为什么重写、怎么选型

- 目标是把资源占用压缩约 10 倍。瓶颈在 WebView2 的运行时进程（常驻内存与浏览器内核），继续在 Tauri 内优化无法达标，因此整栈重写为**纯 Rust 原生 GUI**：`native/`。
- 候选与取舍：
  - **egui + egui_software_backend（选中）**：单进程、不依赖 WebView/GPU 驱动；egui_commonmark 现成支持 pulldown-cmark 渲染，egui_extras 提供图片加载，rfd/open 提供对话框与系统打开；纯 Rust 一套代码。
  - **Slint / iced / GTK / Qt**：要么引入额外运行时或 C/C++ 依赖，要么缺少现成的 Markdown 渲染生态，体积/内存不占优。
- 重写后实测（同上机器、单进程）：空闲 27.0 MB / 15.6 MB / 14.7 MB；打开文件夹 27.2 / 15.8 / 14.9；阅读文档（图片 + 代码高亮）36.7 / 24.5 / 23.7；阅读 + 笔记编辑 40.9 / 26.8 / 25.9。产物为单个可执行文件 6,475,776 字节（约 6.5 MB）。
- **达成度如实表述**：工作集约 7.8–11.9 倍、私有提交约 6.7–11.5 倍、任务管理器「内存」约 2.9–5.1 倍。空闲与列表状态在工作集与提交上达到约 10 倍；阅读 + 编辑时因文档、图片缓存与中文字体只做到约 6.7 倍（提交）/ 2.9 倍（任务管理器内存）——系统图形 DLL 映射与字体/图片是剩余大头，并非所有场景都达到 10 倍。

## 3. 原生版架构

### 3.1 总览

```
main.rs（窗口、字体、图标、启动软件渲染后端）
  └─ app.rs  MyViewer：全部状态 + 四块面板自绘，实现 egui_software_backend::App
       ├─ core.rs         与界面无关的纯逻辑：数据目录、设置、系统主题查询、扫描/读取、链接与图片路径、笔记 CRUD、时间格式
       ├─ image_loader.rs 受限 file:// 图片字节加载器（目录边界校验 + 缓存）
       ├─ theme.rs        浅/深色 Palette 与 egui Style
       └─ vendor/egui_commonmark_backend（0.23.0 vendored + 最小补丁 + highlight.rs 自写高亮器）
```

- **单进程、无异步运行时、无自建线程**（egui_extras 图片解码按自身实现启动短生命周期线程）；事件驱动，只在输入/定时器到来时重绘（空闲不重绘）。
- 模块依赖单向：`main → app → {core, theme, image_loader, vendored backend}`；`core.rs` 不依赖 egui，可单元测试。
- 关键依赖（`native/Cargo.toml`）：`egui 0.34`、`egui-winit 0.34`（关闭默认特性，仅开 `clipboard`）、`egui_extras 0.34`（仅显式开 `image`）、`egui_commonmark 0.23`、`egui_commonmark_backend 0.23`（直接引用其 `parser_options`）、`egui_software_backend 0.0.3`、`image 0.25`（仅 `png`）、`pulldown-cmark 0.13`、`serde/serde_json`、`chrono`（`clock,std`）、`rfd 0.18`、`open 5`、Windows 专用 `winreg 0.56`；dev 依赖 `tempfile 3`。
- 构建配置：workspace 成员 `vendor/egui_commonmark_backend`，`[patch.crates-io]` 指向它；release 设为 `opt-level="s"`、`lto=true`、`codegen-units=1`、`strip=true`、`panic="abort"`（体积优先）。`Cargo.lock` 已提交；`native/.cargo/config.toml` 配了 rsproxy 国内镜像（海外/CI 可删）。

### 3.2 模块职责

**`main.rs`（59 行）**
- 发布版 `windows_subsystem = "windows"` 不弹控制台；调试版保留。
- `install_fonts`：嵌入 Noto Sans SC Regular 子集（GB2312 + ASCII + 常用标点/UI 字符共 7,301 字，1,862,912 字节，OFL 1.1）。比例字体族把 `cjk` 插到最前；等宽字体族保留默认等宽字形、末尾回退到 `cjk`。单字重：标题/加粗只靠字号与颜色。
- 窗口：标题 MyViewer、app_id `com.myviewer.app`、初始 1260×820、最小 900×600、内嵌 PNG 图标；启动 `run_app_with_software_backend`。

**`theme.rs`（148 行）**
- `Palette`：12 个语义色（surface / surface_2 / surface_hover / border / text / muted / faint / accent / accent_soft / danger / code_bg / on_accent），浅/深两套，沿用旧版 CSS 调色。
- `style_for(theme)`：生成 egui `Style`（面板/控件填充、圆角、描边、文字层级 Headings 28 / Body 15.5 / Monospace 13 / Button 13.5 / Small 11.5）。
- `apply_note_preview_text_styles`：笔记预览区更小字号（标题 22 / 正文 13.5 / 等宽 12）。

**`core.rs`（1,329 行，含 23 个单元测试）**
- 数据目录：Windows `%APPDATA%\com.myviewer.app`，macOS `~/Library/Application Support/com.myviewer.app`，Linux `$XDG_DATA_HOME` 或 `~/.local/share/com.myviewer.app`。笔记在 `notes/` 子目录，设置在同级 `settings.json`，笔记绑定索引在同级 `note_bindings.json`；`default_library_path()` 返回同级 `library/` 路径（不创建），`library_dir()` 返回并创建该目录（未打开文件夹时拖入文档的默认文档库）。
- `Settings { theme: Option<String>, last_folder: Option<String>, open_folders: Vec<String>, closed_items: BTreeMap<String, Vec<String>>, notes_width: Option<f32>, show_files: bool, show_notes: bool }`（JSON 蛇形转 camelCase；`#[serde(default)]` + 手写 `Default`：缺字段用默认值，`show_files` / `show_notes` 默认 `true`，旧版仅含 `theme`/`lastFolder` 的设置可直接读取；`last_folder` 仅作旧配置迁移来源，`skip_serializing_if = "Option::is_none"` 不再写回，新配置写 `openFolders` 数组；`closed_items` 序列化为 `closedItems`，键为根文件夹路径、值为被关闭的相对路径列表）；读取失败（包括字段类型错误，如 `notesWidth: "wide"`）静默回退整个默认设置。
- `system_dark_mode()`：读取当前系统深/浅色，无法判断返回 `None`。Windows 用 `winreg` 读 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`（0 = 深色）；macOS 调 `defaults read -g AppleInterfaceStyle`（键不存在 = 浅色）；Linux 先看 `GTK_THEME` 是否含 `dark`，再查 `gsettings get org.gnome.desktop.interface color-scheme` 是否为 `prefer-dark`。
- `scan_markdown`：递归扫描 `.md/.markdown`（扩展名大小写不敏感），跳过隐藏目录、`node_modules` 与符号链接；返回以 `/` 分隔的相对路径，按小写路径排序（稳定兜底）。
- `read_markdown`：只接受 Markdown 扩展名；`from_utf8_lossy` 容错读取并去掉开头 BOM。
- 拖入导入：`import_markdown_files(root, dest_rel_dir, sources) -> Result<ImportSummary, String>`。`validate_dest_dir` 只接受由普通路径分量组成的相对目录（空串 = 根目录，拒绝绝对路径/`..`）并要求目标目录已存在；逐个源路径处理：普通文件用 `is_markdown()` 过滤（非 Markdown 计 `skipped_unsupported`），同名按 `stem (n).ext`（n 从 1 递增）自动改名并计 `renamed`，与目标同路径（`canonicalize` 后相等）计 `skipped_same`。文件夹交由 `import_directory`：顶层文件夹名为隐藏目录或 `node_modules` 时跳过；用 `scan_markdown` 递归收集 `.md`/`.markdown`（忽略非 Markdown、隐藏目录、`node_modules` 与符号链接），无结果计 `skipped_unsupported`；与目标为同一文件夹计 `skipped_same`；目标同名文件/目录存在时把整个文件夹改名为 `name (n)`（不合并已有目录，计一次 `renamed`）；随后按扫描到的相对路径逐文件 `create_dir_all` + `fs::copy` 保留子目录结构，成功以 `/` 分隔的相对路径（含顶层文件夹名）记入 `imported`，单个文件失败计 `failed`，全部失败时删除新建目录。两类源共用 `join_rel` 拼相对路径；不因单个文件失败中止整批。返回 `ImportSummary { imported, renamed, skipped_unsupported, skipped_same, failed }`。
- 链接：`extract_links` 与渲染端共用 `egui_commonmark_backend::pulldown::parser_options()` 解析并预先收集文档中所有链接目标以注册 link hook；`is_external_link` 只认 `http://`/`https://`/`mailto:`；`has_scheme` 用于拦掉 `javascript:`/`data:`/`file:` 等；`normalize_relative` 解析 `.`/`..` 且越界返回 `None`；`resolve_doc_link` 处理相对/根相对/百分号编码链接并只接受 `.md/.markdown`；`percent_decode` 解码 `%XX`。
- 图片路径：`percent_encode_uri_path` / `path_to_file_uri` 生成百分号编码、带尾 `/` 的 `file://` 前缀并支持 Windows UNC（`\\server\share\...` → `file://server/share/...`）；`file_uri_to_path` 去掉 `?`/`#` 后缀并解码，解析 Windows 盘符/UNC 与 Unix 绝对路径；`resolve_local_image(uri, roots)` 规范化目标与各允许根目录后，要求是普通文件且位于任一允许根目录内，拒绝 `../` 越界、符号链接逃逸与目录外 `file://`；`doc_image_scheme(folder, doc_rel)` 取文档所在目录 URI 作为隐式前缀。
- 笔记：文件即纯 `.md`，ID 形如 `note-<毫秒时间戳>.md`（冲突时追加序号，最多 1000 次）；`valid_note_id` 白名单 `[A-Za-z0-9_-]{1,64}.md` 防路径穿越；`note_title` 取第一条非空且不全是 `#` 的行（去开头 `#` 与空白，最多 80 字符，兜底「无标题笔记」）；`list_notes_in` 读每个文件求标题、用文件 mtime 作 `updated_at`，按时间倒序、ID 倒序兜底；`save_note_in` 先写同目录临时文件 `.{id}.{pid}.{ms}.tmp` 再 `rename` 原子替换（失败清理临时文件并返回错误）；`delete_note_in` 删除。错误统一为中文 `String`。
- 笔记绑定：`NoteBindings = BTreeMap<笔记 ID, 文档 key>`；`note_bindings_path()` 返回 `data_dir()/note_bindings.json`；`load_note_bindings(path)` 文件缺失或 JSON 损坏时返回空表，并过滤非法笔记 ID 与空路径；`save_note_bindings(path, &bindings)` 创建父目录、写 pretty JSON 到同目录 `.note_bindings.{pid}.{ms}.tmp` 后 rename 原子替换（失败清理临时文件）；`doc_key(folder, rel)` 对 `folder.join(rel)` 做 `canonicalize`（失败时回退为拼接路径），把 `\` 统一为 `/` 并去掉 Windows verbatim 前缀（`//?/UNC/` → `//`，`//?/` → 去掉），得到跨调用稳定的文档标识。
- `format_time`：刚刚 / N 分钟前 / 今天 HH:MM / M-D HH:MM / YYYY-M-D。

**`image_loader.rs`（118 行，含 1 个单元测试）**
- `ImageLoader { roots: RwLock<Vec<PathBuf>>, cache: Mutex<HashMap<String, Result<Arc<[u8]>, String>>> }`，实现 egui `BytesLoader`（ID 由 `generate_loader_id!` 生成）。
- 仅处理 `file://` URI：先查缓存，否则在允许根目录下调用 `core::resolve_local_image` 并读文件字节（`Bytes::Shared(Arc<[u8]>)`）；失败以 `LoadError::Loading(中文原因)` 返回，绝不对 `file://` 返回 `NotSupported`，从而不会回落到 `egui_extras::FileLoader` 直接读盘；其他 scheme 返回 `NotSupported`。
- `set_roots` 在启动恢复、打开文件夹时由 `app.update_image_roots` 更新（所有已打开根文件夹 + 笔记目录）并清空缓存；缓存不主动淘汰。

**`app.rs`（4,737 行，含 40 个单元测试）**
- 布局常量与纯函数：`NARROW_BREAKPOINT` 1100；笔记栏宽度 `NOTES_MIN_WIDTH` 220 / `NOTES_MAX_WIDTH` 520、阅读区最小内容宽 `READER_MIN_WIDTH` 200；搜索框宽 `SEARCH_WIDTH` 190、结果浮层宽 `SEARCH_POPUP_WIDTH` 420、最大高 `SEARCH_POPUP_MAX_HEIGHT` 560。`layout_metrics(content_width)` 返回 `LayoutMetrics { narrow, left_width, default_notes_width, reader_pad_x }`（窄：210/300/26，宽：250/340/40）；`notes_max_width(content_width, m, files_visible)` 按 `content_width - 可见左栏 - (2 * reader_pad_x + 200)` 计算上限并夹紧到 `[220, 520]`；`resolve_notes_width(saved, max, default)` 把保存值（缺失/非正/非有限回退默认）夹紧到可用范围；`dragged_notes_width(start_or_current, drag_dx, max)` 向左拖变宽并夹紧。`NotesDrag { start_width, press_x }` 记录一次拖动的起点。搜索纯函数：`search_open_folders(folders, query_lower)`（遍历每个根已过滤的 `files`，相对路径或正文转为小写后做子串匹配，命中返回 `SearchHit { root, rel, snippet }`）、`search_snippet`（取首个命中行并围绕关键字裁剪上下文，过长加省略号）、`truncate_chars`、`match_ranges`（大小写不敏感地列出原文中所有命中字节区间）、`highlight_job`（把文本按命中区间组装为 egui `LayoutJob`，关键字用 accent 色 + `accent_soft` 背景）、`search_result_item`（两行结果项：路径 + 可选摘要，hover 提示完整路径）。
- 全部状态集中在 `MyViewer`：
  - 配置/主题/布局：`notes_dir`、`settings`、`notes_width_dirty`、`notes_drag`、`theme`、`applied_theme`、`image_loader: Arc<ImageLoader>`
  - 文档：`folders: Vec<OpenFolder { path, files }>`（按打开顺序登记的根文件夹，全部显示在虚拟 `library` 容器下；`files` 已过滤被关闭项）、`active_root: Option<PathBuf>`（当前文档所属根）、`active_file`、`doc_markdown`、`doc_links`、`doc_image_scheme`、`reader_hint`、`doc_cache: CommonMarkCache`；`settings.closed_items` 保存每个根下被关闭的相对路径（文件或目录，目录隐藏整棵子树）
  - 搜索：`search_query`（输入框内容）、`search_results: Vec<SearchHit>`、`search_applied_query`（上次检索的 trim + 小写关键字）、`search_dirty`（根/文件列表变化时置位，下次顶栏刷新重算结果）
  - 笔记：`notes`、`note_bindings: core::NoteBindings`、`note_bindings_path: Option<PathBuf>`、`notes_scope`(Doc/Unbound/All)、`active_note`、`note_content`、`note_mode`(Edit/Preview)、`note_dirty`、`note_status`、`save_due`、`focus_editor`、`confirm_delete`、`note_cache: CommonMarkCache`
  - 外部拖入：`drop_zones: Vec<DropZone>`（每行命中区 + 所属根文件夹 + 目标相对目录，空串 = 该根目录）、`drag_preview: Option<DragPreview { pos, target, name, count }>`
  - 浮层：`toast(消息, 截止时间)`
- `resolve_theme(saved, system_dark)`：显式保存的 `dark`/`light` 优先，否则按 `system_dark` 取深/浅色（未知按浅色）。
- 启动 `MyViewer::new`：先 `egui_extras::install_image_loaders(ctx)`（FileLoader / ImageCrateLoader），再 `ctx.add_bytes_loader(image_loader)`（后注册者优先尝试）；读设置并用 `take_saved_folders` 取 `openFolders`（为空时回退旧 `lastFolder` 单个路径，并清空旧字段），未保存主题偏好时调用 `core::system_dark_mode()` 得初始主题；初始化笔记目录与列表、读取 `note_bindings.json`（路径与内容保存在 `note_bindings_path` / `note_bindings`，测试注入临时路径避免触碰真实用户数据）、逐个用 `scan_folder_filtered` 扫描并静默恢复存在的根文件夹（跳过重复与已删除目录，按 `settings.closed_items` 隐藏已关闭项），写回 `settings.open_folders` 保持设置一致；`update_image_roots` 写入所有允许目录并首次 `apply_theme`。
- 每帧 `App::ui`：未保存主题偏好且 `ctx.system_theme()` 有值时同步运行中系统主题 → 主题变更时 `apply_theme` → `tick()`（到点保存、清理过期 toast、用 `request_repaint_after` 排下一次唤醒）→ `begin_external_drag(&ctx)`（读取 `raw.hovered_files` / `raw.dropped_files`，悬停时每 16ms 请求重绘并更新跟随预览；返回本次 drop 的文件与光标位置）→ 笔记存在时响应 `Ctrl/Cmd+S` 立即保存 → `topbar`（返回搜索框矩形；结束时 `refresh_search` 在关键字或 `search_dirty` 变化时重算 `search_results`）→ **在顶栏之后**计算布局（`content_width`、`layout_metrics`、`notes_max_width`、`resolve_notes_width`），避免切换按钮与布局相差一帧 → `show_files` 时画 `files_panel`（同时收集本帧命中区）→ `show_notes` 时画 `notes_panel` 并记下其矩形 → `reader_panel` → 笔记栏可见时在阅读区之后注册 `notes_resize_handle`（处理拖动与边界线绘制）→ `finish_external_drop(drop_pos, dropped_files)`（若本次有 drop：按松手位置求目标，导入并刷新对应根文件列表）→ `drag_overlay` 绘制拖动跟随卡片 → `search_overlay` 绘制搜索结果浮层（关键字非空时；点击结果调用 `open_file` 并清空搜索框）→ 删除确认模态 → toast 浮层。窗口内容宽度 < 1100 时切窄布局（左栏 210 / 笔记默认 300，正文左右边距 26；否则 250 / 340 / 40）。
- 面板自绘（不引入额外 UI 框架）：
  - 顶栏：应用名、打开文件夹按钮（追加根文件夹；扫描失败只 toast）、面板切换按钮「文档」「笔记」（`panel_toggle_button`：可见时用 accent 填充高亮，隐藏时为透明底；点击后翻转 `settings.show_files` / `show_notes` 并立即写入 `settings.json`，失败 toast）、右上角搜索框（`TextEdit::singleline`，190×30，hint「搜索已打开文档…」，`id_salt("doc_search")`）、当前文件夹/数量（单根显示完整路径，多根显示「已打开 N 个文件夹」并 hover 列出全部路径，均截断 + hover 全文）、主题切换按钮（切换后把偏好写入 `settings.theme` 并保存，此后不再跟随系统）。搜索框位于 `right_to_left` 布局最右端；`topbar` 返回其矩形供 `search_overlay` 定位。
  - 搜索浮层（`search_overlay`）：关键字非空时用 `Area(Order::Foreground)` 在搜索框下方右对齐显示，宽 420，圆角 8 + 边框与阴影；内容为「找到 N 篇文档」+ 可滚动结果列表（最大高度 `SEARCH_POPUP_MAX_HEIGHT`，并受窗口底部限制），无结果时显示「未找到匹配的文档」。每个结果项显示相对路径（当前打开文档用 accent 色），内容命中时第二行显示首个命中行的上下文摘要；两者均通过 `LayoutJob` 将关键字（忽略大小写）高亮为 accent 色 + `accent_soft` 背景，hover 提示完整路径。点击结果调用 `open_file(root, rel)`，仅在文档确实打开后清空搜索框与结果并 `request_repaint()`。
  - 文件栏：标题行显示「文档」；滚动区顶层始终是虚拟根 `library`（`show_library_root`，`CollapsingHeader` `id_salt("library_root")`、加粗 13px），其下没有登记文件夹时显示「尚未打开文件夹」。默认文档库目录（`core::default_library_path()`）作为根打开时其文件树直接显示在 `library` 下（不重复套一层同名文件夹）；外部登记的根用 `show_folder_root` 以文件夹名作为 `library` 子节点显示（`id_salt(("root", root.as_os_str()))`、hover 完整路径与「右键可关闭此文件夹」、「关闭此文件夹」菜单移除该根并清理其 `closedItems`）。文件夹下无可见文档时显示「没有可显示的 Markdown 文件」。`build_file_tree(&folder.files)` 把 `/` 分隔的相对路径构建为 `FileNode::{Dir { name, path, children }, File { name, rel }}` 嵌套树（补全中间目录），同层目录优先、目录/文件各按名称忽略大小写再按原串码点排序（`compare_names`）；`show_file_tree` 递归渲染所有根下的目录和文件，目录 `CollapsingHeader` 的 `id_salt(("dir", root.as_os_str(), path.as_str()))` 含根路径避免不同根同名目录冲突；**任意层级的目录与文件行都带右键菜单**——目录「关闭此文件夹」（collect 为 `close_item(root, rel_dir)`）、文件「关闭此文件」（`close_item(root, rel)`）；文件行项 28px、仅 `active_root == root && active_file == rel` 时选中高亮、hover 提示完整相对路径；折叠状态仅保存在 egui 运行时内存（不入设置）。
    - 文件夹与文档操作：`open_folder_dialog` 起始目录取当前文档根或最后一个根；`load_folder_with` 分三种情况——(1) 已是登记的根：若有 `closed_items` 项则清空该项并重新 `scan_markdown` 恢复全部，否则 toast「这个文件夹已经打开了」；(2) 位于已登记根内部（`relative_inside` 规范化求相对路径）：不重复登记，`unhide_closed_item` 移除覆盖该路径的关闭项并 `scan_folder_filtered` 重扫该根，toast「已重新打开文件夹」，否则同样提示已打开；(3) 外部新文件夹：`scan_folder_filtered` 成功后追加 `OpenFolder`（仍显示在 `library` 下，不复制原文件夹），不重置当前文档与笔记编辑态，无文档打开时把提示切为「从左侧选择一篇文档开始阅读。」，随后 `save_open_folders` 把当前所有根路径写入 `settings.openFolders` 并保存（失败 toast）。`close_folder_with(folder, save)` 只按 `same_folder` 找到并移除该根（外部登记的 `library` 子文件夹），同时移除该根的 `closed_items` 项；若移除的是当前文档所在根，先 `flush_note_save`（失败中止并保留根/文档/未保存笔记），成功后 `reset_reader` 清空文档与笔记编辑态并恢复空状态提示（还有根 → 选择文档提示，否则打开文件夹提示）；关闭非当前文档根不影响当前文档与笔记；若当前本就无文档，按剩余根数刷新空状态提示；随后 `update_image_roots`、保存 `openFolders`。`close_item_with(root, rel, save)` 处理文件和任意层级子目录：若 `rel` 覆盖当前活动文档先 `flush_note_save`（失败中止且不写入关闭项）；把 `rel` 追加到 `settings.closed_items[root]`（已覆盖则不重复），从该根 `files` 移除 `rel` 及所有下级，活动文档被隐藏时 `reset_reader(SELECT_DOC_HINT)`（根仍保留），最后保存设置。右键菜单在当前帧记录 `close_root`/`close_item`，`files_panel` 结束后调用并 `request_repaint()`。
    - 外部拖入的目标与预览：目标类型 `DropTarget::{ ImportDir { folder: PathBuf, dir: String }, DefaultLibrary }`，`DropZone { rect, folder, dir }`。渲染时收集——文件行 → 所属根 + `parent_rel_dir(rel)`；目录标题 → 所属根 + `path`，命中区与 2px 下划线用整行矩形 `row_rect = Rect::from_min_size(header_rect.min, (available_width, header_rect.height))`；外部根的标题行 → 所属根 + `""`（拖入命中且强调色 + 下划线）；默认库根打开时虚拟 `library` 标题行 → 默认库根 + `""`；每个外部根区块的空白矩形兜底为该根根目录；只有一个根时再把整个滚动视口作为该根兜底（保留旧空白处归根目录行为），多根时根区之外空白不命中。`MyViewer::drop_target_at(pos)`：**没有根文件夹**时直接返回 `Some(DropTarget::DefaultLibrary)`（不看光标位置，也不要求文档栏可见）；有根时若 `show_files == false` 返回 `None`，否则按 `DropZone` 顺序命中（纵向放宽 1px）。拖动经过时 `drag_target` 给对应根/目录标题换强调色并画整行下划线；默认文档库目标不再画全列表描边（保持卡片提示）。
    - `begin_external_drag` 在悬停时每帧调用 `external_drag_cursor_pos`（Windows：`GetCursorPos` + `FindWindowW("MyViewer")` + `ClientToScreen` 换算客户区物理像素再除以 `pixels_per_point`，因为 `egui_software_backend` 没有填充 `egui_winit::ViewportInfo::inner_rect`；其它平台回退 `pointer.latest_pos()`），生成 `DragPreview`（首文件名或「N 个文件」、当前 `DropTarget`）；`drag_overlay` 用 `Area(Order::Tooltip, interactable(false))` 在光标右侧 `(18,14)` 画半透明卡片（220 宽、圆角 8、1px 描边——有效目标为强调色、无效为边框色、阴影 offset [2,3] blur 10），第二行提示：「松开导入到 {根名} 根目录」/「松开导入到 {根名} / {目录}」/「松开导入到默认文档库」；无有效目标时文档栏隐藏「请先显示左侧文档栏」、其它「拖到左侧文件树选择文件夹」。松手后 `finish_external_drop` 计算目标（没有根文件夹时直接 `DefaultLibrary`，不依赖光标位置），`handle_external_drop(target, sources)`：`ImportDir` 先确认该根仍打开，调用 `core::import_markdown_files` 复制文件或递归复制文件夹中的 Markdown 并统计改名/跳过/失败（跳过项 toast 为「跳过 N 个非 Markdown/无文档文件夹」），目标标签为「{根名} 根目录」或「{根名} / {目录}」，成功后 `scan_folder_filtered` 仅刷新该根 `files`（保留关闭项、新导入项可见）；`DefaultLibrary` 模式以 `core::library_dir()` 为根导入到默认文档库根目录（文件夹以自身目录名落在库根），成功后 `load_folder(library)` 追加根并保存 `openFolders`，再 `open_file(&library, 首个导入文档)`（拖入文件夹时为其中按扫描顺序的第一篇 Markdown），toast「已导入 N 个文件到 默认文档库（…）」；没有可导入文件时只 toast「未导入文件：…」、不打开文件夹。`DefaultLibrary` 仅在没有任何根文件夹时触发。
  - 阅读区：顶部路径 + 右侧「关闭」按钮 + 分隔线；header 内容约束在 22px 高的行内（`allocate_ui_with_layout(vec2(avail_w, 22.0), right_to_left(..))`，按钮先占右侧、路径在其余宽度内左对齐截断），避免水平布局撑满面板高度挤掉正文。「关闭」按钮 `frame(false)`、min_size 36×22、hover 提示「关闭当前文档」，点击调用 `close_file()` → `reset_reader("从左侧选择一篇文档开始阅读。")` 清空 `active_file`/`doc_markdown`/`doc_links`/`doc_image_scheme` 并恢复空状态提示，当帧 `request_repaint()` 后提前返回；空文档提示「（空文档）」；正文限宽 860 居中，上下留白；`ScrollArea` 按文件 ID 记住滚动位置；每帧把 `doc_links` 注册为 link hook 再 `CommonMarkViewer::show`，读取前把 `doc_cache` 临时移出避免借用冲突、读完放回；点击 hook 后交给 `handle_doc_link`：外链 `open::that_detached`；站内链接按当前文档相对路径解析，命中 `active_root` 对应根文件夹的 `files` 则 `open_file(&root, rel)`，否则 toast「未找到文档」；锚点、非 Markdown、带 scheme 的忽略。
  - 笔记栏（`notes_panel` 返回面板矩形，关闭 egui 自带分隔线）：标题行「笔记」+ 新建按钮；页签「本文档 / 未关联 / 全部」（无打开文档时不显示「本文档」，只显示「未关联 / 全部」），有文档时下方显示「当前文档：{相对路径}」（截断 + hover 全文）。`notes_scope` 为 `Doc / Unbound / All`，有效视图经 `effective_notes_scope` 把无文档时的 `Doc` 回退为 `All`。`note_is_unbound` 把无绑定和绑定目标文件已不存在的失效绑定视为未关联；`note_in_scope` / `notes_for_scope` 做 Doc（绑定等于当前文档 key）/ Unbound（`note_is_unbound`）/ All 过滤。全部视图由 `group_notes_for_all` 分为「当前文档（仅打开文档时有）」「其他文档（有效绑定且非当前文档，按文档 key 二级分组）」「未关联（无绑定或失效绑定）」三部分；组头显示数量，当前文档组默认展开，其他文档组、其下各文档子组、未关联组默认折叠（`CollapsingHeader` + `id_salt` 在会话内记忆）；包含当前编辑笔记的组用 `.open(Some(true))` 强制展开。`show_note_items` / `note_item`：全部视图与未关联视图附绑定徽标（有效绑定「关联：文档名」，失效绑定「关联已失效：文档名」，不再显示重复的「（已失效）」后缀）；当前文档视图不显示徽标。Doc 空状态提示「这篇文档还没有关联笔记，点击右上角「新建」记一条。」，Unbound 为空提示「没有未关联的笔记。」，全部为空保留原提示。列表（编辑状态下高度占笔记栏 28%，否则占满）；选中笔记后下方出现「编辑 / 预览」分段按钮、保存状态文字与删除按钮，以及文档绑定行：有打开文档时显示「已关联到：… / 未关联文档」，右侧按钮按状态为「关联到本文档」「改绑到本文档」或「取消关联」。切换过滤视图或绑定状态变化后，当前编辑的笔记若不属于当前可见范围（`note_in_scope` 为假）会先 `flush_note_save` 再退出编辑（笔记保留）；保存失败则退回 All 视图并保留未保存内容。在「未关联」视图新建笔记不自动绑定当前文档，避免刚创建就从列表消失；其余有文档视图新建仍自动绑定。编辑器是等宽字体 `TextEdit`，`id_salt(("note_textarea", note_id))` 使每条笔记拥有独立撤销栈（新建/切笔记/进入编辑时请求焦点）；预览用 `CommonMarkViewer`（最大图宽 220，隐式 URI 前缀指向笔记目录，字号更小），预览内只处理外链。
  - 笔记栏拖动缩放（`notes_resize_handle`）：在笔记栏左边界**笔记栏一侧** 8px 注册 `Id::new("notes_resize")` 的 `Sense::drag()` 交互（命中区不越过边界左侧，避免遮挡阅读区滚动条右侧 10px 滚动条）；`on_hover_and_drag_cursor(ResizeHorizontal)` 给出 `↔` 光标。边界线由该函数绘制：普通 1px `border`、悬停 2px `muted`、拖动中 2px `accent`。宽度不累加帧间 `pointer.delta()`，而是按下时记录 `NotesDrag { start_width, press_x }`（`start_width` 为当时解析后的可见宽度，`press_x` 取 `pointer.press_origin()`），之后每帧按绝对指针位置算 `start_width - (pointer_x - press_x)` 并夹紧到 `[220, notes_max_width]`：同一帧内按下前的指针跳跃不计入，按下后的移动计入。松手帧取 `i.events` 中主键松开事件本身的位置（`drag_stopped_by(Primary)`），忽略同帧稍后到达的其它指针移动。拖动中指针离开窗口或窗口失焦（`!focused || !has_pointer`）时调用 `ctx.stop_dragging()`、结束拖动并落盘。宽度变化时 `request_repaint()`，让下一帧按新宽度重排面板（本帧面板已按旧宽度/位置绘制）；若宽度越界回弹/夹紧后与当前值相同则不置脏、不重绘。`notes_width_dirty` 仅在宽度实际变化时置位，松手（或失焦/移出窗口）时 `commit_notes_resize(core::save_settings)` 保存一次，失败保留脏标记并 toast。
  - 删除：点删除只设 `confirm_delete`，弹出模态确认（取消/删除），确认后调用 `delete_active_note`。
  - toast：底部居中、3.2 秒自动消失、不拦截点击。
- 保存生命周期：编辑触发 `on_note_edited` → `note_dirty=true`、状态「保存中…」、`save_due = now + 600ms`；`tick` 到点、输入框失焦且有脏数据、`Ctrl+S`、关窗 `on_exit` 都会 `flush_note_save() -> bool`：写文件（原子 rename）→ 更新内存中标题/mtime 并重排列表、状态「已保存」、返回 `true`；失败时保留 `note_dirty` 与当前内容、状态「保存失败」并 toast、返回 `false`。`new_note`/`select_note` 先调用它，失败则中止切换/新建；恢复后可通过失焦、`Ctrl+S` 或关窗重试。笔记栏缩放同理：`notes_width_dirty` 在松手/移出/失焦时经 `commit_notes_resize` 落盘，失败 toast 并保留脏标记，`on_exit` 兜底再尝试一次。
- 绑定生命周期：`new_note` 在文档打开时用 `active_doc_key()`（基于 `active_root`）自动把新笔记写入绑定索引（写入失败则删除刚创建的笔记文件并中止，避免出现不在当前视图的幽灵笔记）；`bind_active_note_to_current_doc` / `unbind_active_note` 先保存正文再经 `set_note_binding(note_id, Some/None)` 克隆索引、写入临时文件 + rename，成功才替换内存索引，失败保留旧状态并 toast；`delete_active_note` 成功后移除对应绑定并尽力落盘（失败 toast，内存已清理）；`clear_active_note` 统一清空当前笔记、编辑内容、脏标记、状态与焦点（用于删除/取消关联/文档上下文切换）。打开另一篇文档（切换到不同 `(active_root, rel)`，含站内链接跳转与默认库拖入自动打开）、关闭文档、关闭当前文档所在的根文件夹前都先 `flush_note_save()`，失败则中止该上下文切换；打开/追加新根文件夹与关闭其他根文件夹不影响当前文档，不触发笔记 flush 或编辑态清理；`reset_reader` 额外清空 `active_root`、把 `notes_scope` 置为 All 并清空当前笔记。三态视图下绑定动作（改绑/取消关联）后若当前笔记不再属于当前视图（如未关联视图关联到当前文档），保存后清除编辑态；在未关联视图新建笔记保持未绑定。
**`vendor/egui_commonmark_backend/`**
- 上游 `egui_commonmark_backend 0.23.0`（MIT/Apache-2.0）直接放入 vendor，上游代码 1,297 行；改动：
  1. `lib.rs` 增加 `mod highlight;`
  2. `misc.rs` 的 `simple_highlighting` 改为调用 `crate::highlight::highlight`
  3. `misc.rs` 的 `Image::new`：`file://` 与相对图片 URI 去掉 `?`/`#` 后缀后再使用/拼接（避免查询串破坏扩展名识别与路径解析）
  4. 新增 `src/highlight.rs`（1,165 行，其中约 120 行测试），自写多语言轻量高亮器
- 高亮器设计：每种语言一个 `Spec`（关键字、类型名、函数/类型定义触发词、行/块注释、引号、`#` 规则、宏/装饰器/属性等开关），通用状态机 `scan_code` 按字节扫描并产出 token 区间；`scan_html` / `scan_diff` / `scan_markdown` 是专用扫描；未知语言退化为纯文本。支持 Rust、JS/TS、JSON、Bash、Python、C/C++、Go、Java、C#、Kotlin、Swift、PHP、Ruby、Lua、SQL、HTML/XML/SVG/Vue、CSS、YAML、TOML、Diff、Markdown、Dockerfile。配色取旧版 CSS 的 `--hl-*` 变量（浅/深两套），由 egui 当前主题决定。`scan_html` 的属性名分支不再把 `@` 当作可进入条件（修复 H1 死循环），并有回归测试覆盖 `<div @click="x">`、`<user@example.com>`、`<a @b-c:d.e>`。
- 为什么不用 syntect：syntect 默认特性会让产物增加约 12 MB（接近现有 6.5 MB 的 1.8 倍），且两个 `CommonMarkCache` 各持一份语法集/主题集，与省内存目标冲突；egui_extras 内置高亮只支持 5 种语言，相对旧版是明显回退。自定义词法器零新增二进制体积。

### 3.3 关键数据流

1. **打开/关闭文件夹与文件树项**：`rfd` 选目录 → 若已是登记根则清空其 `closedItems` 并重扫恢复全部；若是已登记根内的目录则移除覆盖该路径的关闭项并重扫该根（不重复登记）；否则 `scan_folder_filtered` 追加 `OpenFolder`（仅登记为 `library` 子级、不复制文件）→ 更新图片允许目录（所有根 + 笔记目录）→ 保存 `openFolders`；不切换或清空当前阅读状态。左侧栏任意层级右键：目录/文件 →「关闭此文件夹/关闭此文件」→ `close_item_with` 隐藏该项及下级（活动文档被隐藏时先 flush 笔记，失败中止）并写入 `settings.closedItems` 持久化，不删除磁盘文件；外部登记的 `library` 子文件夹右键 →「关闭此文件夹」→ `close_folder_with` 只移除该根及其 `closedItems`，若为当前文档所在根先 flush 笔记失败中止，随后更新提示、图片根目录并保存 `openFolders`。重启时 `scan_folder_filtered` 按 `closedItems` 过滤，已关闭项继续隐藏；再次通过「打开文件夹」选择被关闭目录或重新拖入新内容才会恢复/出现。
2. **打开文档**：按点击文件所属根传入 `(folder, rel)` → `read_markdown`（失败只 toast，不改状态）→ 若切到不同文档（`active_root` 或 `rel` 不同），先 flush 当前笔记（失败保持原文档与原笔记）、清空当前笔记、`notes_scope = Doc` → 记录 `active_root`/`active_file`，缓存正文、`extract_links`（与渲染端同解析选项）、按该根计算图片 URI 前缀 → 下一帧渲染并检测链接点击。图片相对/本地 `file://` URI 先由补丁去掉 `?/#`，再经后注册的受限 `ImageLoader` 做路径规范化与根目录校验后读字节，最后由 `ImageCrateLoader` 解码（仅 PNG/BMP）。打开同一文档只重载正文，不清空正在编辑的笔记，也不强制切回 Doc 页签。
3. **笔记**：独立于打开的文档文件夹，全部保存在应用数据目录的纯 `.md`；写入为临时文件 + rename 原子替换；保存失败时保留脏标记并阻止切换/新建；编辑器按笔记 ID 隔离 `TextEdit` 状态（撤销栈互不串扰）；不提供 Markdown 文档的编辑功能。与文档的关联单独存于 `note_bindings.json`，不修改笔记 `.md` 内容；无文档打开时只能浏览/编辑/新建未绑定笔记，手动绑定/改绑/取消仅在文档打开且选中笔记时可用。
4. **主题**：未保存偏好时，启动用 `core::system_dark_mode()` 得到初始主题，运行中遇到 `ctx.system_theme()` 变化则跟随；手动切换后写入 `settings.theme` 并保存，下一帧 `App::ui` 发现 `applied_theme != theme` 时重设 egui 主题与全局样式并重绘。
5. **面板显隐与笔记栏宽度**：顶栏「文档」「笔记」按钮翻转 `settings.show_files` / `show_notes` 并立即保存；隐藏的面板不创建 `Panel`，不占布局空间，阅读区自动占用其位置。笔记栏可见时宽度按 `settings.notes_width → notes_max_width(当前内容宽度, 布局, 文档列表是否可见) → resolve_notes_width` 计算（窗口变窄/显示文档列表时视觉夹紧而不改写保存值，条件恢复后回到保存值）；拖动中只更新内存设置，松手/移出/失焦时一次性保存（`settings.json` 的 `notesWidth`），重启后恢复同一宽度。
6. **窗口外拖入文件/文件夹**：`egui-winit` 把系统拖放转为 `raw.hovered_files`（悬停期间持续存在）/`raw.dropped_files`（松手一帧）；winit 0.30.13 Windows 的 `IDropTarget::DragOver`/`Drop` 丢弃了光标坐标，且软件渲染后端不更新 `ViewportInfo::inner_rect`，所以悬停期间每 16ms 请求重绘并主动轮询光标位置（Windows 用 `GetCursorPos` + 客户区原点换算）得到 `DragPreview`。有根文件夹时按光标命中目标层（外部根/目录标题行 → 该根下的目录、文件行 → 所在目录、默认库 `library` 标题行 → 默认库根目录；单根树内空白 → 根目录，多根空白处无效），松手帧用同一位置重新命中 `drop_zones` 后 `import_markdown_files` 复制（文件同名自动改名；文件夹只递归复制其中的 Markdown、保留子目录，同名文件夹整体改名）并 `scan_folder_filtered` 只刷新该根的文件树；没有根文件夹时目标恒为应用数据目录下默认文档库 `library/`（窗口内任意位置有效、不区分层级），拖入的 Markdown 文件或文件夹内 Markdown 复制进库后 `load_folder(library)` 追加根文件夹并打开第一个导入文档。所有根都显示在 `library` 容器下，拖入产生的新文件/文件夹因此出现在 `library` 内且不再受旧关闭项隐藏。两种模式都保留源文件；`ImportDir` 不修改 `settings.json`，默认库模式通过追加根写入 `openFolders`。
7. **笔记绑定文档**：每个笔记最多一个 `note_bindings[note_id]`；打开/切换/跳转文档、关闭当前文档所在根文件夹或关闭包含当前文档的文件/目录都视为文档上下文变化，先 flush 笔记、失败中止，再清理编辑态并切换视图（有文档默认回到 Doc，关闭后回到 All）。追加新根、关闭其他根、关闭不影响当前文档的文件树项、浏览其他根文件树不改变当前文档上下文。绑定文件是独立的 `note_bindings.json`（不嵌入笔记、不改 `.md`），每次手动关联/改绑/取消/新建自动关联/删除清理都整表原子写入；启动读取失败或条目非法按未绑定处理。文档 key 用规范绝对路径而非「文件夹+相对路径」防止不同文件夹同相对路径碰撞，但移动/重命名文档会变成失效绑定（All 视图中标记并允许手动改绑）。
8. **搜索已打开文档**：顶栏搜索框每次变化后 `refresh_search` 把关键字 `trim().to_lowercase()` 与 `search_applied_query` 比较（或 `search_dirty` 为真，根/文件夹/关闭项变化及拖入刷新时置位）；有变化时同步遍历 `folders` 中所有根当前可见的 `files`（已排除关闭项），读取文件正文并向结果列表写入路径/内容命中项。`search_overlay` 每帧只读取缓存的 `search_results`，不会每帧重读磁盘；点击结果用保存的 `(root, rel)` 调用 `open_file`（复用笔记 flush/文档切换/渲染流程），成功后清空搜索状态。

## 4. 关键设计决策与取舍

| 决策 | 备选 | 选择理由 | 代价 / 风险 |
| --- | --- | --- | --- |
| egui + 软件渲染（softbuffer） | 保留 Tauri；Slint/iced/GTK | 单进程、无 WebView/GPU 依赖、产物 6.5 MB、内存达标 | CPU 整窗重渲染；大文档无虚拟化；平台集成较少（见第 8 节） |
| vendored egui_commonmark_backend + 自写高亮器 | 接受 syntect；仅 5 种语言 | 体积/内存；支持 20+ 语言 | 需维护 vendor 补丁（高亮入口、图片 URI、HTML 词法器修复）；词法级高亮不保证语义正确 |
| 字体子集 + 单 Regular 字重 | 完整 Noto Sans SC（8–16 MB）；系统字体 | 嵌入体积小、三端渲染一致 | 无真粗体；缺生僻字；无生成脚本，子集不可复现 |
| 笔记 = 应用数据目录下的纯 `.md` 文件 | SQLite/JSON 库 | 可读、可备份、无额外依赖；文件名即时间戳 ID | mtime 排序受复制/同步影响（已有 ID 兜底）；启动读全文件取标题；保存失败需用户重试（不自动退避重试） |
| 笔记绑定：单笔记单文档 + 本文档/未关联/全部三态 + 全部按绑定分组折叠 + 独立 `note_bindings.json` | 绑定写进笔记 frontmatter；多对多标签；按文件夹+相对路径做 key；存 SQLite | 笔记文件保持纯 Markdown，旧笔记无需迁移（默认未绑定）；一个文档可挂多条笔记；规范绝对路径避免不同文件夹同名相对路径碰撞；独立小 JSON 原子覆盖写入简单可靠 | 每条笔记最多一个文档（用户确认的取舍）；文档移动/重命名后绑定失效需手动改绑；索引与笔记两文件非事务一致（索引损坏只丢绑定不丢笔记；删除笔记后清理失败会留脏条目） |
| 设置 = `settings.json`（手写路径） | 引入 dirs crate | 少一个依赖，三端路径明确 | 读取失败静默回退默认；无版本迁移 |
| 面板显隐用顶栏切换按钮、隐藏即不占位 | 折叠成窄条/保留占位；侧栏菜单 | 一键切换、阅读区获得完整宽度、状态随设置持久化 | 隐藏后需点顶栏按钮恢复；阅读区空状态提示仍写「从左侧选择文档」（文档列表隐藏时略不贴切） |
| 笔记栏宽度用自绘 8px 拖动柄 + 全局保存一个宽度 | egui `SidePanel::resizable`；按布局分别记忆 | 命中区只在笔记栏一侧不挡阅读区滚动条；悬停/拖动高亮与 `↔` 光标可控；窗口变窄自动夹紧保证阅读区最小宽度 | `notesWidth` 单值全局共享，不按文件夹/布局区分；无双击复位 |
| 文件栏按目录层级用 `CollapsingHeader` 展示，折叠状态仅运行时 | 平铺分组列表（旧版）；把折叠状态另存设置 | 层级直观、可逐级收起且不新增设置字段 | 折叠状态重启后重置为全展开；`build_file_tree` 每帧重建（见第 8 节性能项） |
| 关闭文档只清空当前阅读状态（`close_file`） | 关闭按钮退出应用或关闭文件夹；多标签页 | 一键回到空状态，文件树（全部根）与笔记不受影响 | 仍为单文档阅读，无标签页/关闭快捷键 |
| 统一 `library` 容器与关闭项持久化：`library` 下显示默认库内容及外部登记的根文件夹，右键任意层级文件/文件夹可关闭 | 单根替换；顶部统一关闭；文档标签页；每个根独立顶级节点 | 左侧只有一个清晰的 `library` 容器；外部文件夹只登记为子级不复制；任意层级右键关闭并持久化到 `closedItems`；关闭当前文档或其所在目录先 flush 笔记失败中止；新增根/关闭无关项不打断阅读 | 文档栏隐藏时无法右键关闭；不提供快捷键/顶栏关闭入口或「关闭全部」；多根时树外空白拖入无效；根数量未设上限；多根逐根重建树未缓存 |
| 打开根列表持久化到 `openFolders`，关闭项持久化到 `closedItems` 并迁移旧 `lastFolder` | 继续只保存单个 `lastFolder`；不持久化多根/关闭项 | 重启恢复全部根及关闭状态；旧配置自动迁移；`lastFolder` 不再写回 | 配置字段变更（旧版不识别 `openFolders`/`closedItems` 会忽略）；超过 1 个根的旧版只会恢复首个根；多根扫描失败时静默跳过该根；`closedItems` 中失效根键不会自动清理（影响很小） |
| 外部拖入按光标位置判定目标层，复制 + 自动重命名；未打开文件夹时进入默认文档库 | 只导入根目录；移动（剪切）；弹窗询问目标/覆盖；无文件夹时打开首个文件所在目录；松散无根文档模式；文件夹合并导入/仅打开文件夹 | 拖到目录标题 / 文件行 / 单根树内空白即可分别导入对应目录或根目录；默认库 `library` 标题行可作为默认库根目录目标；多根时按所属根判定并只刷新该根文件树；保留源文件更安全；`name (1).md` 避免覆盖数据，文件夹同名整体改名 `name (1)` 避免混合已有目录；文件夹保留子目录结构且只收 Markdown；无根文件夹时用固定默认文档库，落点稳定且不把无关目录扫入文件树 | 默认文档库位于应用数据目录 `library/`（不在设置中开放位置选择）；目标只覆盖当前显示的文件树行（折叠目录需放到标题行）；单根空白处算根目录，多根空白处（树外）无效；仅支持 `.md/.markdown`（文件夹内图片等附件不复制）；文件夹同名不合并；默认库拖入追加根文件夹而非替换；Windows 光标定位依赖窗口标题 `MyViewer` 与轮询 `GetCursorPos`（软件后端无 `inner_rect`） |
| 链接/图片路径手写解析（core.rs）+ 受限 `ImageLoader` | 引入 url/path 库；直接使用 egui_extras `FileLoader` | 规则简单、可测、无额外依赖；图片目录边界可强制执行 | 大小写/NFC 尚未处理；文件字节缓存不淘汰（见第 8 节） |
| 顶栏右上角搜索框 + 前景浮层结果列表，关键字内联高亮 | 独立搜索页/侧栏；`egui` 弹出窗口；高亮全文阅读区 | 不占主布局，随输入即时显示匹配文件，点击直接打开到中间阅读区；只读当前可见的已打开文件，避免扫描未打开目录/关闭项 | 结果浮层不会因点击外部自动收起（清空关键字或点结果退出）；每次关键字变化同步读文件，超大库可能短暂卡顿；无全文索引/正则/多关键词；不搜索笔记与已关闭项 |
| 全部 UI 在 `app.rs` 单文件 | 按面板拆多个模块 | 状态集中在 `MyViewer`，方法短，纯逻辑已外提；拆分需跨模块传状态 | 文件 4,737 行（含界面/拖动/多根文件树/关闭/搜索/外部拖入预览/绑定测试）；评审认为当前可接受 |
| 错误统一为 `String` | 自定义错误枚举 | 只用于 toast，无需分类处理 | 调用方无法区分错误类型（当前也不需要） |
| 无异步/无线程 | tokio/后台扫描 | 本地小文件夹同步扫描足够，代码最少 | 超大目录会阻塞 UI 一瞬；图片解码由 egui_extras 内部短生命周期线程完成 |
| 单元测试覆盖纯逻辑 + 笔记保存/撤销回归 + 手工 E2E | 全 UI 自动化框架 | 无额外测试框架依赖 | 完整 UI 流程与平台行为仍靠脚本/人工验证，未入 CI |

## 5. 验证与实测

### 5.1 自动化测试

`cd native && cargo test --workspace`：**72 个单元测试 + 1 个 doctest 通过**（`myviewer` 64 个 [core 23 + image_loader 1 + app 40] + `egui_commonmark_backend` 8 个）。

- `core.rs` 23 个：递归扫描与过滤、读取与 BOM/非 Markdown 拒绝、笔记 ID 防穿越、笔记标题规则、笔记 CRUD 往返、忽略外来文件、链接提取去重、链接提取与渲染选项一致（前置元数据内链接）、外链/scheme 分类、相对路径归一化与站内链接解析、图片 scheme 指向文档目录、设置 JSON 往返（含 `openFolders` / `closedItems` / `notesWidth` / `showFiles` / `showNotes` camelCase 字段，并断言旧 `lastFolder` 不再写回）、旧设置缺新字段取默认（`openFolders`/`closedItems` 初始为空、`notesWidth: null` → `None`、`showFiles`/`showNotes` 默认 `true`；字段类型错误返回反序列化错误）、时间格式、原子保存笔记且不残留临时文件、`path_to_file_uri`/`file_uri_to_path` 百分号编码往返、`resolve_local_image` 目录边界（允许/拒绝 `../`、目录外、缺失）、Windows UNC 往返；拖入导入 3 个：`import_markdown_files_copies_and_auto_renames`（嵌套目标复制、跳过 PNG 与空文件夹、同名依次 `note (1).md`/`note (2).md`、源文件已在目标目录跳过、根目录导入）、`import_markdown_folder_preserves_structure_and_auto_renames`（递归复制 Markdown 并保留子目录、跳过非 Markdown/`.git`/`node_modules`、同名文件夹整体重命名为 `course (1)`、同一文件夹跳过、无 Markdown 与隐藏文件夹跳过且不创建空目录）、`import_markdown_files_rejects_bad_target_and_missing_dir`（拒绝 `../` 与不存在目录）；笔记绑定 2 个：`note_bindings_roundtrip_and_filter_invalid_entries`（缺失文件读为空、保存往返且不残留 `.tmp`、过滤非法 ID 与空值、损坏 JSON 回退空表）、`doc_key_is_canonical_absolute_and_normalized`（规范化绝对路径、`/` 分隔、去 `\\?\` 前缀、等价 `.`/`..` 路径得到同一 key）。
- `image_loader.rs` 1 个：受限 `BytesLoader` 仅加载允许根目录内图片（含百分号编码空格路径），拒绝目录外 `file://`，非 `file://` 返回 `NotSupported`。
- `app.rs` 40 个：原 3 个（主题解析优先保存的偏好；保存失败保留脏内容并阻止切换/新建、恢复后重试成功；切换笔记后 `Ctrl/Cmd+Z` 不撤销出上一条笔记的内容，已用旧共享 `id_salt` 验证测试会失败）。搜索 2 个：`search_open_folders_matches_title_and_content_case_insensitively`（仅标题命中无摘要、内容命中保留原文大小写摘要、点击命中 `(root, rel)` 可打开到阅读区、空/无匹配返回空）；`search_snippet_and_highlight_cover_long_lines_and_chinese`（长行首尾加省略号并裁剪、英文多位置与中文命中区间）。拖入修复测试：`drag_in_unhides_stale_closed_items`（关闭项同名旧文件被删后拖入文件/文件夹，导入项从 `closedItems` 取消隐藏、刷新列表、设置落盘并可打开）。笔记三态与分组 2 个：`notes_scope_unbound_and_grouped_all`（Doc/Unbound/All 过滤、失效绑定归入未关联、当前/其他/未关联分组与文档子组顺序、无文档时无当前组、徽标有效/失效文案）；`new_note_in_unbound_scope_stays_unbound`（未关联视图新建不自动绑定、关联到当前文档后退出编辑并归入当前文档组）。
  - 面板显隐/笔记栏宽度 11 个：纯函数 5 个：断点布局切换（900/1099.5 窄、1100 宽）；`notes_max_width` 在 900 且文档列表可见时夹紧到 438、隐藏时 520，各种宽度下阅读区保留 `2*pad_x + 200`；`resolve_notes_width` 缺失/非正/NaN/±Inf 回退默认并夹紧；`dragged_notes_width` 方向与 220/520 限位；`commit_notes_resize` 只在脏时保存一次、失败保留脏标记并 toast。
  - 合成窗口事件（`egui::Context::run_ui`）6 个：悬停返回 `ResizeHorizontal` 光标、按下+拖动+松手帧位移计入并夹紧 520、仅松手时保存一次；拖动中 `PointerGone` 立即结束拖动并保存，之后指针回窗不再改宽/重复保存；按下帧的指针跳跃不计入；按下帧内按下之后的移动计入；松手帧同批出现的松手后指针移动不影响宽度；拖动中窗口失焦结束拖动并保存，重新聚焦后移动不改宽。
  - 分级文件树/关闭文档 2 个：`file_tree_nests_directories_and_sorts_dirs_first`（多层嵌套、补全中间目录、每层目录优先、忽略大小写且同小写按原串排序、空输入）；`close_file_clears_document_state`（`close_file` 清空 `active_root`/`active_file`/正文/链接/图片 scheme 并恢复空状态提示）。
  - 多根文件夹与右键关闭 7 个：`close_folder_clears_only_that_root_when_active`（关闭当前文档所在根：只移除该根、清空阅读状态、保存其余根到 `openFolders` 并清空旧 `last_folder`；另一根保留；保存闭包调用一次）；`closing_inactive_root_keeps_active_document_and_other_roots`（关闭非当前文档所在根：当前文档、笔记编辑态与另一根保持，索引只留剩余根）；`closing_active_root_flushes_note_and_aborts_on_save_failure`（关闭当前根前先 flush 笔记，保存失败时中止关闭并保留根/文档/笔记；恢复后重试成功）；`opening_multiple_roots_appends_deduplicates_and_keeps_document`（追加新根并持久化、重复文件夹按规范化路径去重且 toast、不重置当前文档与笔记）；`take_saved_folders_migrates_legacy_last_folder`（优先 `openFolders` 并去重/去空，缺省回退旧 `lastFolder` 单路径，读取后清空 legacy 字段）；`closing_last_root_without_active_doc_restores_open_folder_hint`（无文档时关闭最后一个根恢复「打开文件夹」提示而非「选择文档」提示）；`external_drop_refreshes_only_target_root`（拖入文件到某根目录只刷新该根 `files`，其他根不变，源文件保留）。
  - 外部拖入 2 个：`drop_target_hits_rows_then_root`（目录行/文件行命中各自带 `folder` 的目标目录、单根树内空白命中该根根目录 `""`、多根空白与树外为 `None`；`parent_rel_dir` 对嵌套文件与根文件分别得到父目录与空串）；`no_folder_drop_targets_default_library`（未打开任何根时无论光标位置与文档栏显隐都返回 `DropTarget::DefaultLibrary`；打开根后恢复按根矩形/树外判定 `ImportDir`/`None`）。
  - 任意层级关闭与持久化 5 个：`close_item_hides_subtree_persists_and_clears_active_document`（关闭 `course` 目录隐藏 `course/b.md` 与 `course/week1/a.md`、清空活动文档与提示、保存闭包收到 `closedItems` 写入 `course`）；`closing_inactive_item_keeps_active_document`（关闭无关项不影响当前文档/根/正文）；`closing_active_item_flushes_note_and_aborts_on_save_failure`（关闭覆盖活动文档的文件/目录先保存笔记，失败不写入关闭项且保留根/文档/脏内容，恢复后关闭成功并落盘）；`scan_folder_filtered_hides_closed_subtrees`（按根键过滤目录整棵子树，不误伤同前缀 `course2/`）；`reopening_folder_unhides_closed_items`（「打开文件夹」选择被关闭的子目录时清除覆盖它的关闭项并重扫原根、不重复登记；重新选择整个根时清除全部关闭项并重扫）。`notes_for_scope_filters_by_document_and_keeps_all`（Doc 只保留匹配文档 key 的笔记、All 返回全部、无文档回退全部、失效 key 不匹配且 `bound_doc_name` 标「已失效」）；`opening_document_binds_new_note_and_switch_filters_notes`（打开文档默认 Doc；新建自动绑定并立即落盘；切换文档清空编辑态并只显示新文档笔记；关闭文档回到 All 且编辑态清空）；`binding_actions_rebind_unbind_and_delete_cleanup`（改绑落盘、Doc 视图取消关联退出编辑但保留笔记、重新关联后删除笔记同步清理索引与文件）；`document_switch_flushes_dirty_note_and_aborts_on_save_failure`（保存失败时切换文档中止并保留原文档/笔记/内容；保存恢复后先落盘旧笔记再切换并清空编辑态）；`new_note_rolls_back_when_binding_save_fails`（绑定索引路径不可写时新建失败，删除刚创建的笔记文件且不加入列表）。
- `highlight.rs` 8 个：section 无丢字（含中文）、Rust、JS、Bash、JSON、HTML+Diff、未知语言纯文本、HTML `@` 字符终止性（`<div @click="x">`、`<user@example.com>`、`<a @b-c:d.e>`）。
- doctest 1 个：上游 `CommonMarkCache::add_link_hook` 文档示例。

测试薄弱点：高亮器 20+ 语言只有 8 个测试；`scan_markdown`（Markdown 高亮）无测试；`settings_roundtrip` 首条断言偏弱（随后有 `is_ok` 与完整往返断言）；顶栏两个切换按钮没有单独单元测试（由 E2E 覆盖）；完整 GUI 流程仍靠脚本 E2E；系统主题缺失任一平台真机验证。

### 5.2 端到端验证（Windows 11）

用临时 PowerShell 脚本向窗口发送 `PostMessage` 鼠标/键盘消息并配合 `PrintWindow` 截图完成：

已核验：窗口与四块面板渲染、文件分组折叠与打开文档、标题/列表/表格/引用/代码高亮（Rust/JS/Bash/JSON）/本地图片、滚轮滚动、站内链接跳转（reading.md → notes.md）、主题切换与重启后持久化、笔记新建/编辑/预览/删除（取消与确认）、编辑自动保存、关窗落盘、窄窗口布局（940×680）。

修复后补充验证（2026-12-20，独立测试目录）：
- 图片边界：目录内 `ok.png` 与 `sub/space%20pic.png` 正常显示（绿/蓝）；`../secret.png` 与绝对 `file:///.../secret.png` 均不显示（仅警告图标），未泄露红图。阅读区截图确认。
- H1：含 `<div @click="x">`、`<user@example.com>` 的 HTML 代码块正常渲染并滚到「结束标记」，未卡死。
- H5：文档开头 `---\n[goto a](a.md)\n---` 内的链接可点击并跳转到 `a.md`。
- 笔记保存：新建两条笔记并键入，自动落盘为两个 `.md` 文件，内容正确，目录中无 `.tmp` 残留。

本功能补充验证（2026-12-20，临时 PowerShell 脚本 + `PrintWindow` 截图 + 像素边界检测；脚本与截图不入库）：
- 面板显隐：旧格式设置（仅 `theme`/`lastFolder`）启动时显示两栏且不改写设置文件；点顶栏「文档」「笔记」切换后 `settings.json` 立即出现 `showFiles`/`showNotes` 并正确翻转；截图竖线边界与预期一致（默认 250/920；隐藏文档仅 920；隐藏笔记仅 249；两者都隐藏无分界线、阅读区占满）；重启后显隐保持。
- 拖动缩放与高亮：悬停边界显示 2px `muted` 边线，拖动中为 2px `accent`；拖动 340→440、超限夹紧 520、反向夹紧 220、再回 520 全部逐帧保存正确；`notesWidth` 只在松手帧保存一次。
- 窄窗口与夹紧：900px 宽（窄布局）保存 520 时视觉夹紧到 438（边界 462）保证阅读区；隐藏文档列表后恢复 520（边界 380）；再显示文档列表视觉回到 438 而保存值仍为 520；在 900px 下拖动得到 418 并保存；回到 1260px 后恢复 520。
- 持久化与非法值：拖到 380 重启仍为 380 且边界 880；两栏都隐藏时重启仍隐藏，恢复后仍为 380；`notesWidth: -30` 启动回退默认 340、边界 920，设置文件保持原样。
- 滚动条不受影响：宽度 380 时在阅读区右缘（滚动条区域，边界左侧）滚轮滚动有效。
- 稳定性：修复松手帧批量事件问题（见 8.6）后，另用脚本连续 30 + 50 次快速拖动并在松手后立即发送指针移动消息，保存宽度与预期全部一致（0 次偏差）；完整 E2E 多次运行通过。
- 局限：E2E 用合成 `PostMessage` 鼠标消息（窗口需置于前台，脚本通过 `AttachThreadInput` + `SetForegroundWindow` 强制到前台），不能覆盖真实 IME/触控板/多显示器 DPI。

分级文件树与关闭文档补充验证（2026-12-20，Release 构建，独立临时设置指向 `sample-docs`，结束后恢复用户 `settings.json` 与 `notes/`）：
- 层级与排序：`sample-docs` 初始显示 `guide` → `advanced` → `markdown-cheatsheet.md`，`guide` 下 `notes.md`、`reading.md`，根目录 `README.md` 排在所有目录之后；点 `guide`、`advanced` 标题分别收起/展开（收起 `guide` 隐藏整棵子树仅剩 `guide` 与根文件；收起 `advanced` 仅隐藏其下文件），再次点击恢复。
- 打开与关闭：点击 `notes.md`、`guide/advanced/markdown-cheatsheet.md` 正文渲染正常、对应行选中高亮，阅读区顶部左侧显示相对路径、右侧显示「关闭」；点「关闭」后阅读区回到「从左侧选择一篇文档开始阅读。」空状态、选中高亮清除，文件树展开状态保留；再次打开 `reading.md` 并再次关闭均正常。
- 窄窗口：窗口外框 916×719（客户区 900×680）下窄布局（左栏 210 / 笔记 300）文件树仍完整显示（`markdown-cheatsheet…` 截断），点击 `README.md` 正常渲染（含目录内图片），点窄布局「关闭」按钮（阅读区右边距 26）正常清空。
- 发现并修复：首版阅读区 header 用 `ui.with_layout` 直接包一层水平布局，子布局撑满剩余高度使路径/「关闭」垂直居中、正文区域高度为 0（截图中文档正文空白）；改为 `allocate_ui_with_layout(vec2(avail_w, 22.0), ...)` 限定行高后复测，header 回到顶部、分隔线与正文位置正常。

关闭文件夹补充验证（2026-12-20，同上 Release 构建与恢复流程）：
- 入口与状态：已打开 `sample-docs` 时左侧栏标题行右侧显示「关闭文件夹」；先打开 `guide/notes.md`（正文渲染、行高亮），再点「关闭文件夹」：左侧文件树清空并显示「尚未打开文件夹」、标题按钮消失、顶栏路径变为「尚未打开文件夹」、阅读区回到「打开一个本地 Markdown 文件夹，从左侧选择文档开始阅读。」空状态、选中高亮清除。
- 持久化：点击后 `settings.json` 写入 `"lastFolder": null`（其余设置与笔记文件保留）；不改写设置直接重启，仍保持未打开文件夹状态且无「关闭文件夹」按钮；验证后已恢复用户设置与 `notes/` 备份。

外部拖入导入补充验证（2026-12-20，Release 构建，独立临时目录 `dnd-root` 与辅助源文件 `dnd-src`，结束后恢复用户 `settings.json` 与 `notes/`）：
- 真实 OLE 拖放：临时 WinForms 辅助窗口以 `DataObject(FileDrop)` + `DoDragDrop(..., Copy)` 发起窗口外拖动，测试脚本用 `SetCursorPos` + `mouse_event` 驱动光标并在悬停/松手时 `PrintWindow` 截图（不是应用内伪造事件）。悬停期间卡片跟随光标并带阴影/半透明背景，目标目录标题变为强调色且整行 2px 下划线；根目录目标在文件树周围显示强调色圆角描边；树外（阅读区）目标显示普通边框卡片与「拖到左侧文件树选择文件夹」提示，无高亮。
- 目录标题 → 该目录：拖 `one/imported.md` 到 `advanced` 标题行，松手后 `guide/advanced/imported.md` 出现且内容正确；toast「已导入 1 个文件到 guide/advanced」。
- 同名冲突自动重命名：拖 `two/notes.md` 到 `guide` 标题行，生成 `guide/notes (1).md`（内容正确、原 `guide/notes.md` 未覆盖），toast「已导入 1 个文件到 guide（1 个自动重命名）」。
- 多文件 + 根目录 + 跳过：拖 `three/root-drop.md` 与 `three/pic.png` 到文件树下方空白处，仅 `root-drop.md` 复制到根目录，toast「已导入 1 个文件到 根目录（跳过 1 个非 Markdown/文件夹）」；悬停卡片显示「root-drop.md 等 2 个文件 / 松开导入到根目录」，根区域强调色描边。
- 无效区域忽略：拖 `three/pic.png` 到阅读区中部，松手后 toast「请将文件拖到左侧文件树中的文件夹」，不复制任何文件。
- 文件行 → 所在目录：拖 `one/imported.md` 到 `guide/reading.md` 文件行（目标为 `guide`，`guide` 标题高亮下划线、卡片提示「松开导入到 guide」），松手生成 `guide/imported.md`，toast「已导入 1 个文件到 guide」；文件树即时刷新且新文件可见。
- 源文件均保留在 `dnd-src`；拖入过程不修改 `settings.json`（仅验证脚本为指向 `dnd-root` 改写 `lastFolder`/`theme`，验证后已恢复用户备份）。

未打开文件夹时的默认文档库拖入（2026-12-20，`lastFolder: null` 启动，验证前删除 `library/`，结束后恢复用户 `settings.json`/`notes/` 并清理测试库）：
- 初次拖入：把 `imported.md` 拖到阅读区中部，卡片显示强调色「松开导入到默认文档库」、左侧空文件栏显示强调色整块描边；松手后复制到 `%APPDATA%\com.myviewer.app\library\imported.md`，左侧文件树出现并选中 `imported.md`、阅读区渲染正文、顶栏路径变为默认库路径、toast「已导入 1 个文件到 默认文档库」，`settings.json` 的 `lastFolder` 更新为默认库路径。
- 关闭文件夹后再次拖入：点左侧「关闭文件夹」回到「尚未打开文件夹」，拖 `notes.md` 到左侧空白区，同样进入默认文档库并打开 `notes.md`，树中列出 `imported.md`、`notes.md`。
- 仅非 Markdown：关闭文件夹后拖 `pic.png`，悬停仍显示默认库目标、松手 toast「未导入文件：跳过 1 个非 Markdown/文件夹」，不打开文件夹，`lastFolder` 保持 `null`，库中无新增文件。
- 同名冲突：仍无文件夹时再次拖 `imported.md`，生成库内 `imported (1).md` 并自动打开，toast「已导入 1 个文件到 默认文档库（1 个自动重命名）」，原 `imported.md` 未覆盖。
- 多文件 + 跳过：关闭文件夹后拖 `root-drop.md` 与 `pic.png`，仅导入 `root-drop.md` 并打开，toast「已导入 1 个文件到 默认文档库（跳过 1 个非 Markdown/文件夹）」；库中最终为 `imported.md`、`imported (1).md`、`notes.md`、`root-drop.md`，内容与源文件一致，`dnd-src` 源文件保持完整。
- 说明：E2E 脚本最初一轮因辅助源窗口首次启动等待不足导致第一拖未发起（脚本时序问题，非应用逻辑），调大就绪等待后全部通过。

包含 Markdown 的文件夹拖入（2026-12-20，E2E 使用隔离 `APPDATA` 临时目录，不触碰真实 `%APPDATA%\com.myviewer.app` 下的用户设置、笔记与文档库）：
- 未打开文件夹拖入文件夹：源文件夹 `course/` 含 `intro.md`、`week1/notes.md`、`week1/deep/x.md`、`week1/pic.png`、`.git/hidden.md`、`node_modules/pkg/readme.md`。拖到阅读区中部，悬停卡片显示「course / 松开导入到默认文档库」、左侧空文件栏强调色整块描边；松手后仅复制 3 个 Markdown 到库内 `course/intro.md`、`course/week1/deep/x.md`、`course/week1/notes.md`（非 Markdown、`.git`、`node_modules` 未复制），自动打开默认库并阅读首篇 `course/intro.md`，toast「已导入 3 个文件到 默认文档库」，`lastFolder` 更新为默认库路径。
- 同名文件夹整体重命名：点「关闭文件夹」后再拖 `course/`，库中出现 `course (1)/`（结构完整，原 `course/` 未覆盖、未合并），自动打开 `course (1)/intro.md`，toast「已导入 3 个文件到 默认文档库（1 个自动重命名）」。
- 已打开文件夹拖到根目录：默认库打开时拖 `more/`（`more.md` + `sub/second.md`）到文件树空白处，生成 `library/more/more.md`、`library/more/sub/second.md`，文件树刷新并 toast「已导入 2 个文件到 根目录」。
- 无 Markdown 文件夹：关闭文件夹后拖 `assets/`（仅 `nested/pic.png`），松手 toast「未导入文件：跳过 1 个非 Markdown/无文档文件夹」，不打开文件夹，`lastFolder` 保持 `null`，库中未创建 `assets/`。
- 已打开普通文件夹拖到目录标题行：以 `guide/reading.md` + `README.md` 为工作区启动，拖 `course/` 到 `guide` 标题行（整行下划线、卡片「course / 松开导入到 guide」），生成 `guide/course/intro.md`、`guide/course/week1/deep/x.md`、`guide/course/week1/notes.md`，toast「已导入 3 个文件到 guide」；源文件夹保持完整。
- 说明：首轮 E2E 因辅助源窗口首次就绪时序导致第一拖未发起（脚本问题，非应用逻辑），重跑全部通过；通过 PowerShell `APPDATA` 覆写隔离应用数据目录后未改动真实用户数据。旧记录中的 toast 文案「非 Markdown/文件夹」已改为「非 Markdown/无文档文件夹」。

笔记关联文档补充验证（2026-12-21，Release 构建，`APPDATA` 指向独立临时目录 `myviewer-bind-e2e\appdata`，结束后核对真实 `%APPDATA%\com.myviewer.app` 与验证前备份逐文件一致；临时脚本、截图与测试目录不入库）：
- 打开文档与页签：工作区含 `docs/a.md`、`docs/b.md` 且笔记为空；打开 `a.md` 后右侧显示「本文档 / 全部」页签与「当前文档：a.md」，默认选中「本文档」并显示「这篇文档还没有关联笔记，点击右上角「新建」记一条。」。
- 新建自动绑定：点「＋ 新建」后笔记出现在本文档列表、编辑器获得焦点，工具栏第二行显示「已关联到：a.md」与「取消关联」；`note_bindings.json` 立即写入 `note-a → docs/a.md` 的规范化路径（`C:/.../docs/a.md`，无 `\\?\` 前缀），笔记仍为空 `.md` 且目录无 `.tmp` 残留。
- 切换文档过滤：点左侧 `b.md` 后显示 `b` 的正文与「当前文档：b.md」，切回默认「本文档」视图为空状态提示，上一文档的笔记不会出现；选择「全部」后显示全部笔记，已绑定的笔记项第二行显示「关联：a.md」。
- 改绑：在「全部」视图中选中该笔记，工具栏显示「已关联到：a.md」与「改绑到本文档」；点击后索引更新为 `docs/b.md`、列表标记变为「关联：b.md」、按钮变为「取消关联」并 toast「已关联到当前文档」；再切「本文档」可见该笔记且保持选中。
- 取消关联：在「本文档」视图点击「取消关联」后绑定索引变为 `{}`、当前编辑态清空并回到空状态提示、笔记文件保留；切「全部」可见无标记的未绑定笔记，选中后工具栏显示「未关联文档」与「关联到本文档」，点击后重新绑定到当前文档 `b.md` 并更新列表标记。
- 关闭文档与重启：点击阅读区「关闭」后页签与「当前文档」行消失、编辑态清空，列表直接显示全部笔记及「关联：b.md」标记；结束进程后以同一隔离 `APPDATA` 重启，未打开文档时仍显示全部笔记及 `b.md` 绑定标记，点开 `b.md` 默认「本文档」视图直接显示该笔记（索引持久化生效）。
- 窄笔记栏：`notesWidth: 220` 时页签、当前文档、绑定行（「已关联到：b.md」与「取消关联」）与编辑器均正常显示无截断遮挡。
- 发现并修复：首版「本文档 / 全部」页签的 `Frame` 直接放在纵向布局中，两个页签上下堆叠；在 `ui.horizontal` 中包裹后恢复并排分段样式（截图复验）。

多根文件夹与右键关闭补充验证（2026-12-21，debug 构建，隔离 `APPDATA` 指向 `%TEMP%\myviewer-e2e-multiroot\appdata`，结束后核对真实 `%APPDATA%\com.myviewer.app` 437 个文件 hash 完全一致；临时脚本、截图与测试目录不入库；因用户进程占用 release exe，本轮 E2E 使用 debug 构建，release 暂未重建）：
- 多根恢复：隔离设置写入 `openFolders` 含 `docs-a` 与 `docs-b` 两目录，启动后左侧栏上下显示两个根文件夹树，根行加粗、hover 显示完整路径与「右键可关闭此文件夹」，顶栏显示「已打开 2 个文件夹」。
- 打开文档：点击 `docs-a/a.md` 后阅读区渲染 Doc A，选中高亮仅出现在 `docs-a` 树下。
- 右键关闭非当前根：右键 `docs-b` 根行弹出「关闭此文件夹」菜单并点击，左侧只剩 `docs-a` 树且仍打开 Doc A，阅读区与笔记状态不受影响；`settings.json` 的 `openFolders` 仅剩 `docs-a`。
- 重启恢复：结束进程后以同一隔离设置重启，只恢复 `docs-a` 一个根。
- 关闭当前根（最后一个）：重新打开 `docs-a/a.md` 后右键 `docs-a` 根行关闭，左侧/顶栏回到尚未打开文件夹，阅读区回到「打开一个本地 Markdown 文件夹，从左侧选择文档开始阅读。」空状态，`settings.json` 的 `openFolders` 为空数组。
- 验证中发现并修复：仅无活动文档时关闭最后一个根，阅读区提示仍为「从左侧选择一篇文档开始阅读。」；`close_folder_with` 在无活动文档时按剩余根数刷新提示，新增 `closing_last_root_without_active_doc_restores_open_folder_hint` 并复验通过。
- 说明：首轮脚本用 `Set-Content -Encoding UTF8` 写入带 BOM 的设置文件导致 serde 静默回退默认设置（显示「尚未打开文件夹」），改用无 BOM UTF-8 写入后正常；右键菜单坐标需按截图换算，首轮点击曾落到文件行而非根行。

统一 `library` 容器与任意层级右键关闭补充验证（2026-12-21，debug 构建，隔离 `APPDATA` 指向 `%TEMP%\myviewer-e2e-library\appdata`，使用独立临时库目录与外部登记目录；结束后核对真实 `%APPDATA%\com.myviewer.app` 871 个文件 hash 与验证前一致；临时脚本、截图与测试目录不入库）：
- 布局：`openFolders` 包含默认库 `library` 与外部目录 `external-docs`，启动后左侧只有一个 `library` 根；默认库的 `proj1/course/week1/deep.md`、`proj1/course/notes.md`、`proj1/other.md` 直接显示在 `library` 下的目录树中，`external-docs` 以注册文件夹名作为 `library` 子节点显示其 `ext.md`，没有复制外部目录。
- 右键关闭深层文件：点击打开 `proj1/course/notes.md` 后右键该文件行弹出「关闭此文件」，点击后文件从树中消失、阅读区清空并回到「从左侧选择一篇文档开始阅读。」，笔记栏回到「全部」；`settings.json` 的 `closedItems[library]` 写入 `proj1/course/notes.md`。
- 重启持久化：结束进程后以同一隔离 `APPDATA` 重启，`notes.md` 仍隐藏，`deep.md` 与 `other.md` 保留，外部登记根与 `openFolders` 不变。
- 右键关闭目录及活动文档：打开 `proj1/course/week1/deep.md` 后右键 `course` 目录行弹出「关闭此文件夹」，点击后 `course` 整棵子树（含 `week1/deep.md`）消失、活动文档清空，`closedItems[library]` 追加 `proj1/course`；重启后仍隐藏，`other.md` 与 `external-docs/ext.md` 保留。
- 右键关闭根下文件：右键 `other.md` 弹出「关闭此文件」，点击后 `proj1` 下显示「没有可显示的 Markdown 文件」，`closedItems[library]` 追加 `proj1/other.md`，`openFolders` 不变；再次重启仍隐藏且 `external-docs/ext.md` 正常显示。
- 恢复路径（单元测试覆盖）：`reopening_folder_unhides_closed_items` 验证「打开文件夹」选择被关闭的子目录会移除覆盖它的 `closedItems` 并重扫原根、不重复登记，选择整个根会清除该根全部关闭项；拖入按 `scan_folder_filtered` 刷新，新导入项正常显示、旧关闭项保持隐藏。

搜索文档补充验证（2026-12-21，debug 构建，隔离 `APPDATA` 指向 `%TEMP%\myviewer-e2e-search\appdata`，临时库含 `proj1/course/notes.md`、`proj1/other.md`、`needle-title.md`；临时脚本、截图与测试目录不入库）：
- 顶栏搜索框位于窗口右上角，初始截图显示占位提示「搜索已打开文档…」，与文档/笔记切换按钮、路径、主题按钮无重叠。
- 输入 `needle` 后浮层显示「找到 2 篇文档」：`needle-title.md`（路径命中，关键字高亮）与 `proj1/course/notes.md`（正文命中，第二行摘要 `…document mentions needle inside content.`，`needle` 高亮），未匹配的 `other.md` 不出现。
- 点击 `notes.md` 结果后中间阅读区打开该文档并渲染「Course Notes」，左侧对应文件行选中、右侧笔记栏切到「本文档」并显示当前文档路径；搜索框清空、结果浮层收起。
- 长列表验证（2026-12-23，debug 构建，临时库增加 `many-needle-01.md`～`many-needle-20.md` 共 22 条命中）：首次实现仅显示约 8 条且第 8 条被浮层底部裁切（`Area` 沿用首次默认约 400px 高度限制）；修复后浮层高度随结果增长到上限 560px，可见 12 条完整结果并保留滚动区，底部摘要与高亮正常、无错位。

笔记三态与分组折叠验证（2026-12-24，debug 构建，隔离 `APPDATA` 指向 `%TEMP%\myviewer-e2e-notes\appdata`，临时库含 `a.md`/`b.md`，笔记含 `A Note`（绑定 `a.md`）、`B Note`（绑定 `b.md`）、`Free Note`（未绑定）、`Stale Note`（绑定缺失路径）；临时脚本、截图与测试目录不入库）：
- 无文档启动：右侧笔记栏只显示「未关联 / 全部」两个页签，全部视图显示折叠的「已关联文档（2）」「未关联（2）」两组。
- 打开 `a.md`：页签变为「本文档 / 未关联 / 全部」并显示「当前文档：a.md」，默认本文档视图只显示 `A Note`（无徽标）。
- 切「未关联」：显示 `Free Note` 与 `Stale Note`，后者第二行标「关联已失效：missing.md」。
- 切「全部」：展开的「当前文档（1）」显示 `A Note` 与「关联：a.md」；「其他文档（1）」「未关联（2）」折叠。逐级展开其他文档与 `b.md` 子组后显示 `B Note` 与「关联：b.md」；展开未关联组显示两条笔记及失效徽标。
- 全部视图选中 `Free Note` 进入编辑（工具栏显示未关联文档与「关联到本文档」）；切回「本文档」后编辑态先退出，列表只剩 `A Note`。逐项截图核对布局与折叠状态。

未人工验证（重要）：真实中文输入法 IME、`Ctrl+V` 粘贴（合成输入中文会乱码，测试笔记内容直接以 `.md` 文件写入）、真实按键的 `Ctrl+S`、系统文件夹选择框（rfd）、外链唤起系统浏览器、深色系统下的默认主题（本机为浅色系统）、**macOS 与 Linux 的编译与运行**、macOS/Linux 真实窗口外拖放。

### 5.3 资源占用测量

方法（Windows PowerShell）：稳定后按进程统计 `WorkingSet64`（工作集）、`PrivateMemorySize64`（私有提交）与 `Win32_PerfRawData_PerfProc_Process.WorkingSetPrivate`（任务管理器「内存」列，私有工作集）。

| 状态 | 工作集 | 私有提交 | 任务管理器「内存」 |
| --- | --- | --- | --- |
| 原生：仅启动（空配置） | 27.0 MB | 15.6 MB | 14.7 MB |
| 原生：打开文件夹（列表） | 27.2 MB | 15.8 MB | 14.9 MB |
| 原生：阅读文档（含图片、代码高亮） | 36.7 MB | 24.5 MB | 23.7 MB |
| 原生：阅读 + 笔记编辑 | 40.9 MB | 26.8 MB | 25.9 MB |
| Tauri：WebView2，7 进程合计 | 320.2 MB | 179 MB | 75 MB |

上表为修复后（2026-12-20）Release 重新实测；修复前测得 36.4 / 24.1 / 23.3 与 42.5 / 30.0 / 27.4，差异可能来自测量波动与测试笔记文本/缓存状态不同。只在一台 Windows 11 机器、常规大小文档上测量；未测 macOS/Linux、超大文档、高 DPI，也未测 macOS 磁盘映像/代码签名对体积的影响。

## 6. 已知限制（当前版本）

- 单字重字体：无真正粗体；子集外的生僻字缺字（emoji 依赖 egui 默认回退字体，未逐字验证）。
- 内嵌原始 HTML 按纯文本显示，不渲染、不执行（与旧版一致）。
- 图片仅启用 PNG/BMP 解码；远程图片、`data:` 图片、JPG/GIF/WebP/SVG 不显示（受限目录内的 PNG 可显示）。
- 裸 URL 不会被自动转成链接（旧版 `linkify:true` 支持）。
- 默认主题跟随系统：启动时用 `core::system_dark_mode()` 读取系统深浅色，运行中同步 `ctx.system_theme()` 变化；手动切换后以保存的偏好为准。仅在 Windows 浅色系统实测，深色系统与 macOS/Linux 的探测命令未实测。
- 跨平台只到「依赖支持 + 代码按平台分支」层面，**未在 macOS/Linux 构建或运行验证**；Linux 构建需要额外系统开发库，运行需要桌面 portal/zenity、xdg-open 等（README 未写全）。
- 软件渲染性能风险：每帧整窗重渲染、Markdown 每帧重新解析、图片按原分辨率解码且缓存不淘汰（`ImageLoader` 的文件字节缓存亦不淘汰）；大文档/大图/HiDPI 下可能明显变慢或占内存。
- 不应用系统级功能：不支持 `Cmd+Q` 类退出钩子之外的强杀保护；`panic="abort"` 下 UI 崩溃不会执行关窗落盘。
- 笔记栏宽度只保存一个全局值（`notesWidth`），不按文件夹或布局分别记忆；不支持双击复位；窗口变窄或重新显示文档列表时按可用空间视觉夹紧但不改写保存值，条件恢复后回到保存宽度。拖动中按 `Esc` 会结束拖动并保留当前宽度（非回滚）。
- 面板显隐状态保存在本机 `settings.json`；两栏都隐藏时顶栏按钮仍可恢复；文档列表隐藏时阅读区空状态提示文案仍为「从左侧选择文档」。`settings.json` 中字段类型错误（如 `notesWidth: "wide"`）会使整个设置文件解析失败并回退默认设置（既有设计）；`notesWidth: -30` 等越界数值只回退默认宽度。
- 文件树目录折叠/展开状态仅保存在运行时内存，重启后全部恢复默认展开；文件树每次绘制按当前根 `files` 重建，不缓存构建结果；窄左栏中长文件名截断显示（hover 可看完整相对路径）；左侧栏统一为 `library` 根容器，其下默认库内容直接显示、外部登记文件夹作为子节点显示；不提供根/子节点排序或拖拽重排，根数量未设上限。
- 关闭文档（`close_file`）只清空当前阅读状态，不关闭任何根文件夹或应用，也不关闭文件夹选择目录；仍为单文档阅读，不提供多标签页或关闭快捷键。
- 右键关闭任意层级文件/文件夹（`close_item_with`）会把相对路径写入 `settings.closedItems` 并持久化，目录隐藏整棵子树；关闭不影响当前文档的项保持阅读状态，关闭覆盖当前文档的项先 flush 笔记（失败中止）；不删除磁盘文件；左侧「文档」栏隐藏时无法右键关闭；设置保存失败时界面仍保持已隐藏状态并 toast。重新显示需要再次通过「打开文件夹」选择被关闭的目录/根或重新拖入新内容，不提供点击已关闭项恢复的列表或快捷键；已关闭项不会因拖入新文件被批量恢复。外部登记的 `library` 子文件夹右键关闭（`close_folder_with`）只移除该根及其 `closedItems` 并保存 `openFolders`；旧版 `lastFolder` 仅在 `openFolders` 为空时作为迁移来源读取一次，不再写回。`closedItems` 中已不存在根的旧键不会主动清理。
- 外部拖入导入接收 `.md` / `.markdown` 普通文件与包含 Markdown 的文件夹；文件夹只递归复制 Markdown 并保留子目录（跳过非 Markdown、隐藏目录、`node_modules`、符号链接），无 Markdown 的文件夹跳过；不显示逐文件导入清单，只 toast 汇总计数。
- 拖入目标分两种模式：已打开文件夹时仅覆盖当前展开的文件树行与该根树内空白（外部根/目录标题 → 该目录、文件行 → 所在目录、默认库 `library` 标题行 → 默认库根目录；单根时树内空白 → 根目录，多根时树外空白无效），拖入只刷新目标根的文件列表并过滤已关闭项；折叠目录不自动展开，文档栏隐藏或树外松手无效；未打开任何文件夹时窗口内任意位置有效、不区分光标位置，统一复制到应用数据目录下默认文档库 `library/` 根目录，随后追加默认库根文件夹（不替换其他根；无其他根时即当前根）并打开第一个导入文档（文件夹以自身目录名落在库根）。全部为不支持项或无 Markdown 的文件夹时仅提示跳过、不打开根（会先创建 `library/` 目录）。
- 同名冲突自动重命名：文件按 `name (1).md`、`name (2).md` 递增，文件夹整体按 `name (1)` 递增（不与已有同名目录合并），不提供覆盖确认或改名前预览；复制不保留额外文件元数据，单个文件复制失败只计数提示；默认文档库位置固定在应用数据目录下，暂不支持设置或选择；导入到默认库后无自动清理/回收站机制。
- 外部拖放光标定位在 Windows 依赖 `GetCursorPos` + `FindWindowW`（窗口标题 `MyViewer`，见 `main.rs`）+ `ClientToScreen`，修改窗口标题需同步；macOS / Linux 回退到 egui 指针位置（`pointer.latest_pos()`），未在真机验证真实拖放，也未验证高 DPI 下的坐标换算。
- 笔记与文档绑定：每条笔记最多绑定一个文档，同一文档可绑定多条笔记；绑定按文档规范绝对路径记录，文档移动/重命名后绑定失效（笔记保留，「全部」中显示「已失效」，可手动改绑/取消）；绑定索引 `note_bindings.json` 损坏或缺失时全部按未绑定处理；不提供自动跟随重命名、绑定搜索或跨设备同步；已有笔记默认未绑定。手动绑定/取消仅在打开文档并选中笔记时可用，绑定保存失败时保留原绑定并 toast（新建笔记自动绑定失败会回滚删除该空笔记）。
- 搜索文档：仅搜索当前已打开文件夹中未关闭的 Markdown 文档（相对路径或正文子串、忽略大小写），不搜索笔记、已关闭项或未打开目录；不支持正则、多关键词/分词、全文索引；关键字变化或文件列表变化时在主线程同步读盘重算，极大目录/大文件可能短暂阻塞；结果只显示首个命中行摘要，浮层无点击外部自动关闭和键盘上下选择；点击结果会切换文档并按既有规则 flush 当前笔记，失败时保留搜索状态。
- 多根与 `library` 容器：所有已打开根按顺序位于 `library` 下，重复路径（规范化后）被忽略并 toast；通过「打开文件夹」选择已登记根时清除该根全部关闭项并重扫，选择已登记根内目录时只恢复覆盖该目录的关闭项且不重复登记；外部根的数量与扫描仍在主线程同步进行，无法访问的目录启动时静默跳过；顶栏多根时只显示「已打开 N 个文件夹」，完整路径在 hover 提示中；关闭项按相对路径记录，文件夹改名/移动后旧关闭项失效并自然不再隐藏新路径。
- 旧版 Tauri 实现未纳入本仓库（仅保留在本地开发目录），不再是主实现。

## 7. Phase 4 架构评审结论（补做）

三个架构评审子代理分别从「最小改动/务实平衡」「干净架构/可维护性」「技术决策与跨平台风险」审查，结论合并如下：

**判定保留（不做重构）**
- 模块边界与依赖方向合格：`core.rs` 与界面无关、`theme.rs` 集中配色、`main.rs` 只做装配、vendor 补丁范围小（高亮入口 + 图片 URI 去查询/片段 + HTML 词法器修复）。`core.rs` 的 `String` 错误在当前纯 toast 场景下不属于过度设计。
- 自写高亮器 + vendor 补丁保留（syntect +12 MB 与内存目标冲突；内置高亮仅 5 种语言）。
- `app.rs` 单文件当前可接受（状态集中、方法短）；不引入 MVC/trait 抽象。
- 字体子集、图标、纯 `.md` 笔记存储保留。
- `opt-level="s"` + LTO + strip + panic=abort 的发布配置合理。

**建议调整（按优先级）**
1. 修复笔记保存失败流转（丢稿风险，见 8 节 H3）；笔记写入改原子写（临时文件 + rename）。
2. 图片路径：补百分号解码、明确并收紧 `file://`/目录边界策略；修正 README 安全声明；处理 UNC 路径。
3. 跨平台：software backend 依赖层面支持 Win32/X11/Wayland/CoreGraphics，但需补 Linux 构建/运行依赖说明（pkg-config、libwayland-client 开发包、xdg-portal/zenity、xdg-open）并做三端 CI 构建 + 真机冒烟；Linux Wayland 剪贴板可能缺 `wayland-data-control`，需验证。
4. 默认主题在首帧后读取系统主题（或在 backend 传入窗口主题），解决跟随系统失效。
5. 性能：文件树构建结果缓存而非每帧重建；笔记预览不要每帧 clone + 重新提取链接；限制图片解码尺寸/淘汰缓存；评估大文档的按块渲染；对 HiDPI、大文档做基准测试。
6. 版本与可复现：`egui_commonmark_backend` 固定 `=0.23.0`（当前 `egui_commonmark = "0.23"` + patch 只匹配 0.23.0）；`Cargo.toml` 补 `rust-version = "1.92"`；补字体子集生成脚本；高亮器加全语言 smoke 测试。
7. 路径兼容：站内链接大小写感知比较（Windows/macOS）与 macOS NFC/NFD 归一化。
8. 移出或说明 `native/.cargo/config.toml` 的 rsproxy 镜像配置。

**裁定「现状可接受」**：`panel` 结构与限宽 860 的阅读列、toast + 模态的反馈方式、六成路径手写解析的总体思路（补齐上述缺口即可）。

**本轮落地情况（2026-12-20）**：建议 1（保存失败流转 + 原子写）、2（百分号解码/UNC/目录边界/README 安全声明）、4（默认主题跟随系统）已完成，见 8.5；建议 3、5、6 其余项、7、8 未做。

## 8. Phase 6 独立代码审查发现（补做；高优先级已于 2026-12-20 修复）

三个代码审查子代理分别从「简洁性/DRY」「bug/功能正确性」「与旧版对齐/约定/安全/文档」审查；以下为去重合并、按严重度排序的结果。**8.1 的 H1–H6 与原子写在 2026-12-20 已修复并补测试（见 8.5）；8.2/8.3 除文档更正与原子写外未改。**

### 8.1 高优先级（建议必须修）

| # | 位置 | 问题与触发场景 | 置信度 |
| --- | --- | --- | --- |
| H1 | `vendor/egui_commonmark_backend/src/highlight.rs:965-972` | **`scan_html` 死循环**：属性名分支进入条件包含 `ch == b'@'`，但内层 `while` 只接受标识符字符及 `- : .`，`@` 时 `k == j`、`j = k` 原地不动。阅读含 `html/xml/svg/xhtml/vue` 代码块且出现 `<div @click="x">` 或 `<user@example.com>` 的文档 → 界面永久卡死。已核对源码确认。最小修复：外层去掉 `\|\| ch == b'@'`（让 `@` 走 `else` 的 `j += char_len`）。 | 高 |
| H2 | `native/src/app.rs:665-671` | **笔记撤销栈串写**：`TextEdit` 固定 `id_salt("note_textarea")`，切换/新建笔记不清 egui `TextEditState` 的撤销栈。编辑笔记 A → 切到 B 或新建 → 按 `Ctrl+Z`，撤销恢复的是 A 的旧文本，`resp.changed()` 触发防抖保存把 A 的内容写入 B。修复：`id_salt(("note_textarea", note.id))`，或在切换/新建/删除时清除该 id 的状态。 | 高（基于 egui 0.34 Undoer 不随外部文本重置；未在 GUI 中复现） |
| H3 | `native/src/app.rs:233-297` | **保存失败丢稿且不重试**：`flush_note_save` 先把 `save_due` 清空；写入失败时保留 `note_dirty` 但不再排程重试；`new_note`/`select_note` 不检查结果就继续切走并重置内容、`note_dirty=false`、状态「已保存」。触发：磁盘满、文件只读、笔记被外部删除时编辑后切笔记/新建 → 未保存内容静默丢失，失败状态被覆盖。修复：`flush_note_save` 返回成功与否；失败时中止切换/新建、保留 dirty 与错误状态；未成功前不要清 `save_due`。 | 高 |
| H4 | `native/src/app.rs:58-62` | **默认跟随系统主题失效**：在首帧前调用 `ctx.system_theme()`，此时 backend 传入 `theme=None`，egui 尚未收到系统主题，结果恒为 Light；之后也不会更新。系统为深色时首次启动仍显示浅色（旧版用 `prefers-color-scheme`）。修复：在 `ui()` 首帧取 `ctx.system_theme()` 或在 backend 传入窗口主题；如需运行中跟随，周期检查。 | 高（静态分析；未在深色系统实测） |
| H5 | `native/src/core.rs:159-171` | **链接提取与渲染口径不一致**：`extract_links` 用 `Options::all()`，渲染端用 `parser_options()`。例如 `---\n[go](b.md)\n---` 被提取端当作 YAML 元数据忽略，渲染端却按分隔线 + 段落渲染出链接；该链接没有注册 link hook，点击走 `hyperlink_to` 兜底（egui-winit 未开 `links` feature，实际无效），站内跳转失效。同样影响 wikilinks 等选项差异。修复：两边共用 `egui_commonmark_backend::pulldown::parser_options()`。 | 中高 |
| H6 | `native/src/core.rs:267-285`、`misc.rs:227-234`、`README.md:90` | **图片路径安全边界不成立 + 百分号编码图片加载失败**：`egui_extras` 的 `FileLoader` 直接 `fs::read`，不做目录限制；`misc.rs` 对含 `://` 或 `data:` 的图片 URI 原样透传，`![x](file:///C:/Users/x/a.png)` 或 `![x](../../../a.png)` 可显示文件夹外本地图片，README「仅能访问打开文件夹下相对路径」不实。另外图片路径未做 `percent_decode`，`![x](a%20b.png)` 按字面读取失败；`\\server\share` 的 UNC 路径会拼成 `file://///server/share/` 而失效。笔记预览同样使用相对/file scheme。修复：解码与规范化图片路径、校验必须位于文档根目录内（或明确策略并修正文档）；UNC 单独处理或改本地路径。 | 高（代码路径确定，未做攻击实测） |

> H1–H6 与原子写均已修复并通过单元测试/脚本验证，见 8.5。

### 8.2 中优先级

1. **笔记写入非原子**（`native/src/core.rs:390`）：直接 `fs::write`，崩溃/断电可能留下截断文件；建议写临时文件后 rename。
2. **裸 URL 自动链接丢失**：旧版 `linkify:true` 会把 `https://example.com` 变链接；新版只开启 GFM 选项不含 autolink，`sample-docs/guide/reading.md:9` 的「自动链接」示例不成立。修复：预处理 autolink 或更正示例/README。
3. **图片格式缩减**：仅 `image/png`，egui_commonmark 未开 `http/svg/gif/webp/embedded_image`；JPG/GIF/WebP/SVG 相对图片、远程图片、`data:` 图片均不显示（旧版 WebView 可用）。至少应在 README 限制中写明，或按需启用 jpeg 等特性。
4. **跨平台可行性未验证**：softbuffer 0.4.8 支持 Win32/X11/Wayland/CoreGraphics，但 `native/` 只在 Windows 构建运行；Linux 需 `pkg-config`、`libwayland-client` 开发包、`libxkbcommon`（winit），`rfd` 需 xdg-portal/zenity 与 libdbus，`open` 走 xdg-open；Linux 纯 Wayland 无 XWayland 时剪贴板可能缺失。README 的构建前提只写了 Windows MSVC；应补依赖并做三端 CI 构建 + 真机冒烟。
5. **跨平台路径**：站内链接按 `self.files` 精确匹配（`app.rs:217`），Windows 大小写不一致或 macOS NFD/NFC 不一致时误报「未找到文档」；`scan_markdown` 跳过非 UTF-8 文件名（Linux 可能遇到，建议文档注明）；UNC 见 H6。
6. **软件渲染性能风险**：每帧整窗重新生成/哈希全部 primitive；`CommonMarkViewer::show` 每帧重新解析并布局整篇文档（无虚拟化）；`egui_extras` 图片按原分辨率解码且缓存永不淘汰，软件后端还另存一份纹理，大图常驻约为像素数据的 2–3 份；`build_file_tree` 每帧重建并 clone 文件名/目录名、`note_preview` 每帧 clone 全文并重新提取链接。建议：缓存文件树构建结果、缩放/淘汰图片、大文档分块渲染，并补大文档 + HiDPI 基准。风险中高，尚未基准测试。
7. **高亮器与字体可维护性**：20+ 语言的配置表仅 7 个测试；`scan_markdown`（`highlight.rs:1019-1048`）不跟踪围栏代码块，围栏内 `#` 行会被当标题；语言串 `{ rust }`/`{ .rust }` 去花括号后残留空格会导致不高亮（`highlight.rs:126-134`）；配置表含不可达项（Swift `def_type` 的 `actor` 不在 keywords、PHP `array` 同时在 keywords/types、YAML `~` 不会命中）；字体子集没有生成脚本，不可复现。
8. **退出保护有限**：`panic="abort"` 下只有 `CloseRequested` 触发 `on_exit` 落盘；macOS `Cmd+Q`、任务管理器强杀、崩溃可能丢失最近 600ms 的编辑（切焦点已会保存，可再加「失焦即存」或编辑停顿落盘缩短窗口）。
9. **文档与实现不一致**（README 各项与原子写已在本轮修正，见 8.5；`native/.cargo/config.toml` 的 rsproxy 说明与 `sample-docs` 示例文案未改）：
   - `README.md:46` 写「edition 2024，建议 1.92+」，实际 `native/Cargo.toml` 是 `edition = "2021"`（依赖要求 Rust 1.92，但 `Cargo.toml` 未声明 `rust-version`）。
   - `README.md:68-69` vendor 说明只列 `highlight.rs`，实际补丁还改了 `lib.rs` 与 `misc.rs`。
   - `README.md:27`「同目录下的 settings.json」实际位于 `notes/` 的上一级 `data_dir()`。
   - `README.md:80` 字体约 1.8 MB 与 `main.rs:10` 注释约 1.9MB 不一致（实际 1,862,912 字节）；README:81 「emoji 会缺字」不准确（egui 默认保留 emoji 回退字体，未完全验证）。
   - `README.md:90` 第三条安全声明不实（见 H6）。
   - `sample-docs/guide/notes.md:20` 说标题取「第一行」，实际跳过空行与纯 `#` 行；`reading.md:9` 自动链接示例不成立。
   - `native/.cargo/config.toml` 强制 rsproxy，README 只在「国内网络」提示，海外环境需说明可删除。

### 8.3 低优先级 / 清理建议（不影响功能）

- `list_item` 的 `indent` 参数恒传 0（`app.rs:414,430,852,863`），`tooltip` 恒为 `Some(rel)`；文件栏根目录/分组两个重复分支已由分级文件树 `show_file_tree` 统一（2026-12-20）；`list_item` 与 `note_item` 的选中/悬停行背景重复（可抽 `row_bg`）；`note_preview` 每帧 clone + extract 可缓存；外链打开与 toast 处理两处重复（`app.rs:209-213,718-723`，可抽 `open_external`）。
- `install_fonts` 保留的默认比例字体实际不再使用（`cjk` 插到最前且含 ASCII），可精简；`APP_ID` 在 `core.rs:9` 与 `main.rs:49` 重复。
- `applied_theme` 镜像字段可删（在初始化和切换处直接应用主题）；`doc_cache` 的 `mem::take` 可直接 `&mut self.doc_cache` 借用（未编译验证）；`confirm_delete` 存 `NoteMeta` 副本而非 id；编辑器的 `.margin(margin)` 在 `.frame(Frame::NONE.inner_margin(margin))` 后会被 egui 忽略（可删）；`theme.rs:65` 的 `v.dark_mode = dark` 在 `Visuals::dark()/light()` 后冗余；`core.rs` 中 `UNTITLED`、`data_dir`、`has_scheme`、`normalize_relative`、`path_to_file_uri`、`note_title`、`valid_note_id` 只在 crate 内部/测试使用，可降为私有。
- `highlight.rs` 21 个 `Spec` 大量重复 `false/EMPTY/None` 默认值（可用默认 `Spec` + 结构体更新或宏）；`core.rs:597-601` 的 `settings_roundtrip` 首条断言是恒真式（`unwrap_or_default() == default()`），应删或改逐字段断言；vendor `Cargo.toml` 中 `syntect`/`data-url` 可选依赖在当前特性下不参与编译（为保持上游最小 diff 可保留）。
- 可接受的行为差异（旧版 → 新版）：文件树同层排序由 `localeCompare('zh-CN')`（拼音）改为忽略大小写后按原串码点（目录优先）；阅读区滚动按文件保留（旧版每次回顶）；`Ctrl+S` 仅在脏时写盘（旧版总写盘并刷新排序）；失效 `lastFolder` 保留在设置里（旧版清除）；输入框 hint 少了「自动保存」；越界站内链接静默忽略（旧版 toast「未找到文档」）；主题按钮文字由图标改为「深色/浅色」；笔记预览内链静默忽略。这些影响很小，当前判定可接受。

### 8.4 已核实无问题

- `highlight.rs` 中所有 `&text[i..j]` 切片都在 UTF-8 边界上；`scan_diff`/`scan_markdown` 的行内字节偏移正确；`scan_html` 在 `<` 后无标签名时不丢字符、不越界（唯一例外是 H1）。
- 原始 HTML 由 egui_commonmark 按纯文本事件渲染，不执行、不渲染（与旧版 `html:false` 一致）。
- `javascript:` / `data:` / `vbscript:` / `//` 等非 http/https/mailto 链接被忽略；兜底的 `hyperlink_to` 因 egui-winit 未启用 `links` feature 实际无操作。
- 笔记 ID 白名单校验在读写删路径都生效，无路径穿越。
- link hook 每帧由渲染端重置、`doc_cache` 取放、`confirm_delete` 模态与 `should_close`、`Ctrl+S` 的 `consume_key` 时机、`format_time`、`resolve_doc_link` 的越界返回 `None`、`path_to_file_uri` 基本格式未见功能性错误。
- 评审已对照核验 README 的内存表倍数、高亮语言列表、构建命令与示例文档中的其余说明。

### 8.5 高优先级修复记录（2026-12-20）

| 项 | 修复内容 | 位置 | 验证 |
| --- | --- | --- | --- |
| H1 | `scan_html` 属性名分支不再把 `@` 作为进入条件，`@` 走单字符推进 | `vendor/.../highlight.rs:965` | `html_with_at_sign_terminates_and_covers_text`；E2E 含 `@click` 的 HTML 代码块正常渲染 |
| H2 | `TextEdit` 使用 `id_salt(("note_textarea", note_id))`，每条笔记独立撤销栈 | `app.rs:702-718` | `undo_stack_does_not_leak_between_notes`（在旧共享 `id_salt` 下实测失败）；GUI 撤销未脚本化 |
| H3 | `flush_note_save() -> bool`：失败保留 `note_dirty` 与内容、状态「保存失败」；`new_note`/`select_note` 失败即中止；恢复后经失焦/`Ctrl+S`/关窗重试 | `app.rs:269-339` | `failed_save_keeps_dirty_content_and_blocks_switching`；E2E 正常保存路径 |
| H4 | 新增 `core::system_dark_mode()`（Windows `winreg` / macOS `defaults` / Linux `GTK_THEME` + `gsettings`）；`resolve_theme` 决定初始主题；未保存偏好时运行中同步 `ctx.system_theme()`；手动切换保存偏好 | `core.rs:101-150`、`app.rs:19-31, 77-85, 841-846` | `resolve_theme_prefers_saved_theme`；浅色系统下默认启动为浅色（深色系统、macOS/Linux 未实测） |
| H5 | `extract_links` 改用 `egui_commonmark_backend::pulldown::parser_options()`，与渲染端一致 | `core.rs:215`、`Cargo.toml` | `extract_links_matches_renderer_options`；E2E 点击前置元数据区域内链接成功跳转 `a.md` |
| H6 | `path_to_file_uri` 百分号编码 + UNC；`file_uri_to_path` 去查询/片段并解码；`resolve_local_image` canonicalize 后限定在当前文件夹或笔记目录内；受限 `ImageLoader` 后注册优先于 `FileLoader`；vendor `Image::new` 去掉相对/`file://` URI 的 `?/#`；笔记预览隐式前缀指向笔记目录 | `core.rs:323-405`、`image_loader.rs`、`vendor/.../misc.rs:230,237`、`app.rs:135-143, 732-765` | `file_uri_roundtrip_encodes_special_paths`、`resolve_local_image_enforces_roots`、`unc_file_uri_roundtrip`、`loader_serves_only_allowed_roots`；E2E 目录内 PNG 与 `%20` 路径显示，`../` 与绝对 `file://` 越界图片被拒绝 |
| 原子写 | `save_note_in` 写同目录临时文件后 `rename`，失败清理 | `core.rs:504` | `save_note_replaces_atomically_without_leaving_temp_files`；E2E 笔记保存后无 `.tmp` 残留 |

README 已同步更正：`settings.json` 位置、Rust 版本/edition 说明、vendor 补丁描述与 `image_loader.rs`、字体体积（约 1.9 MB）与移除不实的 emoji 缺字说法、图片格式限制（PNG/BMP）、受限图片加载的安全声明、资源占用表（按新构建重测并去除重复的“最终复测”行）。

### 8.6 本功能复审与修复记录（笔记栏拖动缩放 + 面板显隐，2026-12-20）

复审（3 个并行子代理：简洁/DRY、正确性、约定/文档）发现并修复：

| 问题 | 触发场景 | 修复 | 验证 |
| --- | --- | --- | --- |
| 布局滞后一帧：`ui()` 在 `topbar` 之前就用旧 `show_files`/`show_notes` 计算布局；拖动改宽后本帧面板已按旧宽度绘制却未请求重绘 | 点击切换按钮当帧仍按旧状态布局；快速拖动/指针停止后最后一帧宽度不显示 | 布局参数改到 `topbar` 之后计算；宽度实际变化时 `ctx.request_repaint()` | 单元测试/E2E 各边界像素与重启值 |
| 按下帧指针跳跃误计入：`drag_delta()` 是整帧指针位移，含按下前移入柄内的距离 | 指针从别处移入柄内并按下（E2E 中 Park→手柄）宽度瞬间跳变 | 改为绝对计算：按下时记录 `NotesDrag { start_width, press_x }`，之后 `start_width - (pointer_x - press_x)`，按下前位移天然不计；按下后同帧移动也能计入 | `notes_resize_ignores_pointer_jump_on_press_frame`、`notes_resize_applies_movement_after_press_within_press_frame`；E2E |
| 松手帧批量事件污染最终宽度（最终 E2E 复验时实测发现）：UI 线程延迟时，松手事件与松手后的指针移动（如脚本紧接着把指针移回 Park）落进同一帧；旧实现用帧末 `pointer.delta()`，把松手后位移也算进去 | 完整 E2E 中 `D-380` 曾保存成 256、`B-520-again` 曾保存成 400（日志确认松手帧含 `BPrimary-` + 后续 `M(620,420)`） | 松手帧只取 `i.events` 中主键松开事件自身的位置套用同一绝对公式，忽略松手后移动；非主键释放（如失焦/Esc）不计位移 | `notes_resize_release_frame_ignores_pointer_motion_after_release`；E2E 多次通过；连续 30 + 50 次「松手后立即移动」压力测试 0 偏差 |
| 验证缺口：失焦结束拖动、指针移出后回窗不应继续改宽/重复保存 | 拖动中 Alt-Tab / 拖出窗口再回来 | 补充测试；`pointer_lost` 走 `stop_dragging` + 清空 `notes_drag` + 落盘 | `notes_resize_handle_commits_when_pointer_leaves_during_drag`（含回窗后帧）、`notes_resize_commits_when_focus_lost_during_drag` |

**保留未改（低影响）**：`toggle_show_files`/`toggle_show_notes` 与 `toggle_theme` 的保存+toast 代码重复很小，未抽公共函数；顶栏按钮无独立单元测试（E2E 覆盖）；文档列表隐藏时阅读区提示文案未改；`settings.json` 字段类型错误回退整个默认值属既有设计；未实现双击复位或拖动中 `Esc` 回滚（需求未要求，且用户明确选择「不复位」）；无键盘缩放快捷键。文档（README/DESIGN）已按本功能同步更新；临时 E2E 脚本与截图位于系统临时目录，不入库。

### 8.7 本功能实现与验证记录（分级文件树 + 关闭文档 + 关闭文件夹，2026-12-20）

- **范围**：本轮先做「关闭当前文档」与「左侧文件栏改为分级可折叠文件树」；随后按用户澄清（「左侧栏的文件夹移出」= 关闭已打开的文件夹，而非阅读区关闭按钮）补充左侧栏「关闭文件夹」。此前讨论的「随笔侧栏（默认隐藏）+ 随笔关联文档」方案未实现，相关代码未改动。
- **实现**：`close_file` + 阅读区顶部右侧「关闭」按钮；`FileNode` / `compare_names` / `build_file_tree` / `show_file_tree` 替换旧平铺 `group_files`（并删除因此不再使用的 `basename`）；目录折叠状态交给 egui 运行时内存，不新增设置字段。关闭文件夹：`files_panel` 标题行右侧「关闭文件夹」按钮（仅已打开文件夹时显示）+ `close_folder()` / `close_folder_with(save)`，清空 `folder`/`files`、更新图片根目录、`reset_reader` 为无文件夹提示、`settings.last_folder = None` 并保存（`close_folder_with` 注入保存闭包便于单测）。
- **修复**：阅读区 header 初版用 `ui.with_layout`（`right_to_left` 内嵌 `left_to_right`）撑满 CentralPanel 剩余高度，E2E 截图发现路径/「关闭」垂直居中、正文被挤成 0 高度（显示空白）；改为 `allocate_ui_with_layout(vec2(avail_w, 22.0), ...)` 固定行高后恢复，复测截图 header 置顶、正文正常渲染。
- **验证**：`cargo test --workspace` 通过 — `myviewer` 36 个（`app.rs` 17 / `core.rs` 18 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 44 个单元测试）；`cargo build --release` 生成 `native/target/release/myviewer.exe`（6,486,016 字节，2026-12-20 16:22）；Windows 11 `PostMessage` + `PrintWindow` E2E（`sample-docs`，1260×820 与 900×680 窄布局）覆盖层级、目录折叠/展开、打开/关闭/再打开、窄布局关闭按钮，以及「打开文档后点击左侧『关闭文件夹』→ 文件树/阅读区/顶栏清空、`lastFolder` 置 `null`、重启保持未打开状态」，截图逐项核对；验证后已恢复用户 `%APPDATA%\com.myviewer.app\settings.json` 与 `notes/` 备份。
- **未做/取舍**：目录折叠状态不持久化；`build_file_tree` 每帧重建（当前文件量小，缓存留作后续性能项）；未新增关闭快捷键或多标签页；`close_file` 不影响文件树与笔记；关闭文件夹不删除磁盘文件，文档栏隐藏时需先显示文档栏或从顶栏重新打开文件夹。
- **仓库状态**：README / DESIGN 已同步；基线仓库 `https://github.com/kun654/tinyviewer` 仍为旧提交，上一功能与本功能改动均留在工作区，未提交/推送。

### 8.8 本功能实现与验证记录（窗口外拖入文件 + OneNote 风格预览，2026-12-20）

- **用户确认**：复制文件（保留源文件）、同名自动重命名；拖动交互参考 OneNote——悬浮半透明文件卡片带阴影跟随光标，目标目录强调色文字 + 2px 下划线，根目录强调色描边，无效目标给出提示。
- **实现**：`core::import_markdown_files` / `ImportSummary` / `validate_dest_dir` / `same_file`（复制、过滤、同名递增重命名、同文件跳过、失败计数；目标目录必须是 `root` 内已存在的相对目录）；`app.rs` 新增 `DropZone` / `DragPreview` 状态与 `begin_external_drag`、`drop_target_at`、`finish_external_drop`、`handle_external_drop`、`drag_overlay`、`external_drag_cursor_pos`；`files_panel` / `show_file_tree` 收集命中区并绘制目标高亮、根区域描边；`App::ui` 在 `tick` 后处理悬停预览、布局完成后执行落盘导入并绘制预览卡片。
- **E2E 发现并修复**：
  1. 初版光标换算读 `i.viewport().inner_rect`，但 `egui_software_backend 0.0.3` 未调用 `egui_winit::update_viewport_info`，`inner_rect` 恒为 `None`，悬停无预览、松手被当作无效目标；改为 Win32 `GetCursorPos` + `FindWindowW("MyViewer")` + `ClientToScreen` 直接求客户区坐标（物理像素差除以 `pixels_per_point`）。
  2. 初版用目录 `CollapsingHeader` 的 `header_response.rect` 作命中区，但默认样式只按文字宽度分配，光标位于 `guide` 标题右侧空白（x=80）时未命中 `guide` 而落入根目录区域，同名冲突文件被复制到根目录；改为用 `ui.available_width()` 构造整行 `row_rect` 同时用作命中区和 2px 下划线。
  3. 验证脚本辅助源窗口首次就绪慢于固定等待导致首轮拖放未发起（与展示无关），改为等待窗口就绪后再按下。
- **验证**：`cargo test --workspace` 通过——`myviewer` 39 个（`app.rs` 18 / `core.rs` 20 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 47 个单元测试）；`cargo build --release` 生成 `native/target/release/myviewer.exe`（6,501,376 字节，2026-12-20 17:00）；真实 OLE 拖放 E2E 覆盖高级目录标题、guide 标题同名改名、根目录多文件跳过、阅读区无效落点、文件行归父目录 5 组场景（见 5.2），源文件保留、拷贝内容正确；验证后已恢复用户设置与 `notes/` 备份。
- **未做/取舍**：只接受 `.md/.markdown` 普通文件且不递归文件夹；折叠目录不自动展开；拖入仅对文件树有效；空白处无条件归根目录；Windows 光标定位依赖窗口标题 `MyViewer`；macOS/Linux 真实拖放与高 DPI 未验证；未做多选导入确认、覆盖询问或拖入撤销。目录折叠/显隐等既有行为未改；仓库仍未提交/推送。

### 8.9 补充：未打开文件夹时的默认文档库拖入（2026-12-20）

- **背景**：用户反馈「没打开文件夹时拖入文件没效果」，并明确「文档是复制只读，随便什么工作目录都能用」——即不需要用户先打开文件夹，也不应把首次拖入文件所在目录猜成工作目录。改为：未打开文件夹时拖入的 Markdown 复制到固定的默认文档库 `应用数据目录/library/`（`core::library_dir()`），随后把该库作为当前文件夹打开并阅读第一个导入文档。
- **实现**：`core::library_dir()` 创建/返回默认库目录；`app.rs` 新增 `DropTarget::{ImportDir(String), DefaultLibrary}`；`MyViewer::drop_target_at` 在 `folder.is_none()` 时恒返回 `DefaultLibrary`（忽略光标位置和文档栏显隐），`finish_external_drop` 对应不依赖光标位置；`handle_external_drop` 统一计算 `(folder, dest, dest_label)`，`DefaultLibrary` 模式以库目录为根导入、成功时 `load_folder(library)` + `open_file(首个导入文件)`，无可导入文件时保持未打开文件夹；`drag_overlay` 提示「松开导入到默认文档库」，`files_panel` 对根目录/默认库目标画整块强调色描边。已打开文件夹时行为不变。
- **验证**：`cargo test --workspace` 通过——`myviewer` 40 个（`app.rs` 19 / `core.rs` 20 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 48 个单元测试）；`cargo build --release` 生成 `native/target/release/myviewer.exe`（6,502,400 字节，2026-12-20 19:02）；真实 OLE 拖放 E2E 在 `lastFolder: null` 下覆盖初次拖入并打开文档、关闭文件夹后再拖入、仅非 Markdown 跳过、默认库同名自动重命名、多文件跳过 PNG（见 5.2）；验证后恢复用户 `settings.json`/`notes/` 并删除临时库目录。
- **取舍/未做**：无文件夹模式统一导入默认库根目录，不做光标层级判定；默认库路径固定且暂不可配置；仅非 Markdown 拖入仍会先创建空 `library/` 目录但不打开文件夹；不引入松散文档/多根文件模型（改动面大）；Windows 光标定位依赖窗口标题 `MyViewer`、macOS/Linux 未验证等既有取舍沿用。仓库仍未提交/推送。

### 8.10 补充：包含 Markdown 的文件夹拖入（2026-12-20）

- **背景**：用户提出「包含md文件的文件夹也能拖入」，在 8.8/8.9 文件拖入基础上扩展支持拖入文件夹（文件夹内只收 Markdown、保留子目录）。
- **实现**：`core::import_markdown_files` 对 `source.is_dir()` 分发到 `import_directory`：跳过顶层隐藏文件夹与 `node_modules`；用 `scan_markdown` 递归收集 `.md`/`.markdown`（自动跳过非 Markdown、隐藏目录、`node_modules`、符号链接），无结果计 `skipped_unsupported`；与目标同一文件夹计 `skipped_same`；目标同名文件/目录存在时整体重命名为 `name (n)`（不合并已有目录，只计一次 `renamed`）；按相对路径 `create_dir_all` + `fs::copy` 保留子目录结构，单个文件失败计 `failed`，全部失败时清理新建目录；`imported` 记录实际复制的文档相对路径（含顶层文件夹名）。`join_rel` 统一拼 `/` 相对路径。`app.rs` 仅将跳过项 toast 更新为「跳过 N 个非 Markdown/无文档文件夹」，目标判定、预览、默认库打开首篇文档（拖入文件夹时为其中按扫描顺序的第一篇 Markdown）复用既有逻辑。
- **验证**：`cargo test --workspace` 通过——`myviewer` 41 个（`app.rs` 19 / `core.rs` 21 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 49 个单元测试 + 1 个 doctest）；`cargo build --release` 生成 `native/target/release/myviewer.exe`（6,511,104 字节，2026-12-20 19:12）；真实 OLE 拖放 E2E 使用隔离 `APPDATA` 覆盖：未打开文件夹拖入文件夹并打开首篇文档、同名文件夹整体重命名、打开文件夹时拖到根目录空白区、无 Markdown 文件夹跳过提示、打开普通文件夹时拖到目录标题行按层导入（见 5.2）。
- **取舍/未做**：文件夹只复制 Markdown 文档，不复制图片等附件（与单文件拖入只接受 Markdown 一致）；同名文件夹整体重命名而不与已有目录合并；隐藏目录、`node_modules`、符号链接按扫描规则跳过；拖入图片附件支持留待后续决定。既有拖放与默认库行为未改；仓库仍未提交/推送。

### 8.11 补充：右侧笔记与打开的文档绑定（2026-12-21）

- **需求与确认**：用户提出「右侧笔记和打开 md 文档绑定如何设计，打开一个 md 文档右侧笔记栏显示和它绑定的笔记」，确认采用推荐方案「单笔记单文档 + 本文档/全部 + 独立绑定索引」：每条笔记最多绑定一个文档、一个文档可绑定多条笔记，已有笔记默认未绑定；打开文档默认显示与其绑定的笔记并可切到全部；无文档时显示全部且不能手动绑定。
- **实现**：`core.rs` 新增 `NoteBindings`、`note_bindings_path()`、`load_note_bindings`（容错并过滤非法条目）、`save_note_bindings`（临时文件 + rename 原子写）、`doc_key`（规范绝对路径、`/` 统一、去 Windows verbatim 前缀）；`app.rs` 新增 `NotesScope::{Doc, All}`、`note_bindings` / `note_bindings_path` / `notes_scope` 状态、`active_doc_key`、`clear_active_note`、`set_note_binding`、`bind_active_note_to_current_doc`、`unbind_active_note`、`notes_for_scope`、`bound_doc_name`。`notes_panel` 在打开文档时显示「本文档 / 全部」页签与当前文档路径，Doc 视图过滤绑定笔记，All 视图为已绑定笔记显示「关联：文档名（已失效）」第二行；`note_toolbar` 增加绑定状态与「关联到本文档 / 改绑到本文档 / 取消关联」；`new_note` 在文档打开时自动绑定（失败删除新空笔记回滚）；`delete_active_note` 清理绑定。`open_file`（不同文档，含站内链接与默认库拖入自动打开）、`close_file`、`load_folder`、`close_folder_with` 都在切换文档上下文前 `flush_note_save`，失败即中止；`reset_reader` 清空笔记编辑态并回到 All。切回 Doc 页签时若当前笔记不属于本文档，先保存再退出编辑，保存失败退回 All 并保留内容。
- **验证**：`cargo test --workspace` 通过——`myviewer` 48 个（`app.rs` 24 / `core.rs` 23 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 56 个单元测试 + 1 个 doctest）；`cargo build --release` 生成 `native/target/release/myviewer.exe`（6,543,872 字节，2026-12-21 08:32）；隔离 `APPDATA` 的 `PostMessage` + `PrintWindow` E2E 覆盖打开文档默认 Doc 视图、新建自动绑定落盘、切换文档过滤、全部视图徽标、改绑、取消关联、从全部手动关联、关闭文档回到全部、重启后绑定持久化及 220px 窄笔记栏（见 5.2）；验证后核对真实用户应用数据未改动。首轮 E2E 发现页签在纵向布局中上下堆叠，包裹横向布局后复验通过。
- **取舍/未做**：单笔记最多绑定一个文档（用户确认）；不自动跟随文档重命名/移动，失效绑定在全部视图标注并可手动改绑；索引与笔记文件非事务；不提供绑定搜索/分组；手动绑定需文档打开；未对真实键鼠输入下的连续编辑和绑定操作组合做额外脚本化。仓库此前拖入相关改动已提交为 `260ca6b`；本功能改动尚在工作区，未提交/推送。

### 8.12 补充：多根文件夹与右键关闭单一文件夹（2026-12-21）

- **需求演进**：用户认为左侧文档栏组织不佳，并指出顶部关闭粒度过粗；澄清核心诉求为「当前打开两个文件夹不能只关闭其中一个」。讨论过左侧多根树 + 文档标签页方案后用户认为体验不好，最终确认采用「左侧多根树：多个文件夹都显示在左栏，右键根文件夹行关闭该文件夹」，只卸载该根，不引入文档标签页。
- **实现**：`app.rs` 用 `OpenFolder { path, files }` + `folders: Vec<OpenFolder>` 替换单个 `folder`/`files`，新增 `active_root: Option<PathBuf>` 与 `same_folder`（路径规范化去重）；`MyViewer::new` 经 `take_saved_folders` 恢复全部根（校验存在、去重，兼容旧 `lastFolder`）；`load_folder_with` 扫描后追加根、不重置当前文档/笔记、保存 `openFolders`；`files_panel` 逐根绘制 `show_folder_root`（`CollapsingHeader` 加粗根名、hover 完整路径与右键提示、根间分隔线）并从 `header_response.context_menu` 收集「关闭此文件夹」，移除原左侧「关闭文件夹」按钮；`show_file_tree` 按根传入 `root`/`active_root` 生成跨根唯一 `id_salt`；`close_folder_with` 仅移除目标根，若为当前文档所在根则先 flush 笔记（失败中止）再 `reset_reader`，否则不影响当前文档/笔记（无活动文档时同步空状态提示），随后更新图片根目录并保存 `openFolders`；`DropZone`/`DropTarget::ImportDir` 携带所属 `folder`，拖入只刷新目标根文件列表，单根树内空白吸附该根、多根树外空白无效，无根时默认库拖入改为追加根并打开首篇；顶栏单根显示完整路径、多根显示「已打开 N 个文件夹」+ hover 列表；`core.rs` 的 `Settings` 新增 `open_folders: Vec<String>`（`openFolders`），旧 `last_folder` 保留为只读迁移字段且 `skip_serializing_if` 不再写回。
- **验证**：`cargo test --workspace` 通过——`myviewer` 54 个（`app.rs` 30 / `core.rs` 23 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 62 个单元测试 + 1 个 doctest）；隔离 `APPDATA` 的 `PostMessage` + `PrintWindow` E2E（debug 构建）覆盖两根本地恢复显示、打开 `docs-a/a.md`、右键 `docs-b` 根行关闭仅移除该根且 Doc A 保持、`openFolders` 落盘与重启只恢复 `docs-a`、右键关闭最后的 `docs-a` 后空状态与 `openFolders: []`（见 5.2）；E2E 中发现并修复无活动文档关闭最后根时提示未恢复的问题，补单测并复验；验证后核对真实 `%APPDATA%\com.myviewer.app` 未改动。
- **构建状态**：首次 `cargo build --release` 因用户正在运行的 `native/target/release/myviewer.exe`（PID 60348，explorer.exe 启动）占用文件而失败（os error 5），未擅自结束用户进程；后续经用户确认关闭该进程（`taskkill /PID 60348` 发送关闭信号）后重建成功，`native/target/release/myviewer.exe`（6,559,232 字节，2026-12-21 11:44）已包含本轮改动；debug 构建 `native/target/debug/myviewer.exe` 为 29,029,376 字节（2026-12-21 11:33），E2E 使用 debug 构建验证。
- **取舍/未做**：未实现文档标签页；关闭根只通过右键菜单（无快捷键/顶栏入口）；根间不拖拽排序；`openFolders` 不做跨版本降级迁移；多根同时显示时每个根独立重建文件树（未缓存）。
- **仓库状态**：README / DESIGN 已同步；8.11 与 8.12 改动均在工作区，未提交/推送。

### 8.13 补充：统一 `library` 容器与任意层级右键关闭/持久化（2026-12-21）

- **需求演进**：用户反馈「只能关闭顶部 library 文件夹，子级的关闭不了」，随后澄清不是关闭 `library`，而是要任意层级的文件和文件夹都能右键关闭，且重启后不再次出现；参考 OneNote 的关闭体验，通过顶栏「打开文件夹」或拖入加入的文件夹默认归入 `library` 子级。确认「只登记为 `library` 子级，不复制文件」。
- **实现**：`Settings` 新增 `closed_items: BTreeMap<String, Vec<String>>`（camelCase `closedItems`，根路径 → 被关闭相对路径）；`core::default_library_path()` 提供不创建目录的默认库路径。`app.rs` 左侧改为虚拟根 `library`（`show_library_root`）：默认库根内容直接显示在 `library` 下，外部登记根用 `show_folder_root` 作为 `library` 子文件夹显示，`show_folder_contents` 复用文件树渲染；`show_file_tree` 为任意层级目录增加「关闭此文件夹」、文件增加「关闭此文件」右键菜单，收集 `close_item(root, rel)`。新增 `close_item_with`（覆盖活动文档时先保存笔记、失败中止；写入 `closedItems` 并从该根 `files` 移除 `rel` 及下级；活动文档被隐藏时 `reset_reader(SELECT_DOC_HINT)`；保存设置）与持久化辅助 `closed_key` / `path_within` / `is_closed_path` / `scan_folder_filtered` / `relative_inside` / `unhide_closed_item`。`MyViewer::new`、`handle_external_drop` 刷新、新根扫描统一用 `scan_folder_filtered`；`load_folder_with` 选择已登记根时清空该根 `closedItems` 并重扫，选择根内目录时移除覆盖该目录的关闭项并重扫（不重复登记），否则只登记新外部根；`close_folder_with` 同时清理该根 `closedItems`；默认库根打开时虚拟 `library` 标题行作为拖入默认库根目录的命中区。根级关闭/文本空状态改为「没有可显示的 Markdown 文件」。
- **验证**：`cargo test --workspace` 通过——`myviewer` 59 个（`app.rs` 35 / `core.rs` 23 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 67 个单元测试 + 1 个 doctest）；隔离 `APPDATA` 的 `PostMessage` + `PrintWindow` E2E（debug 构建）覆盖统一 `library` 容器、外部文件夹不复制登记、右键关闭深层文件 `proj1/course/notes.md`、右键关闭目录 `course` 及其子树并清空活动文档、右键关闭根下文件 `other.md`、三次重启关闭状态持久化、外部根保留（见 5.2）；验证前后真实 `%APPDATA%\com.myviewer.app` 871 个文件 hash 一致。`cargo build --release` 成功生成 `native/target/release/myviewer.exe`（6,579,712 字节，2026-12-21 12:17）；debug 为 29,148,160 字节（12:12）。
- **取舍/未做**：不提供「已关闭项目」列表或快捷键恢复，恢复入口为「打开文件夹」选择被关闭目录/根或再次拖入；`closedItems` 以相对路径记录，目录移动/改名后旧关闭项失效不误隐藏新路径；已登记根内未关闭的子目录通过「打开文件夹」选择时只提示已包含，不单独登记；未实现拖入时按路径自动取消旧关闭项（新导入项因不会覆盖旧文件自然可见）；根内文件树的折叠状态仍不持久化。
- **仓库状态**：README / DESIGN 已同步；8.13 改动已提交为 `94f8239`（分支 `feat/library-tree-close`，未推送）。

### 8.14 补充：顶栏搜索已打开文档（2026-12-21）

- **需求**：在应用右上角提供搜索功能，检索当前已打开的文件中标题或内容文本命中关键字的文档，结果以列表展示并高亮关键字，点击结果在中间阅读区打开。
- **搜索语义**：范围取 `self.folders` 各根当前的 `files` 列表（因此自动排除 `closedItems` 隐藏项与未打开目录）；关键字 `trim` 后转小写，对相对路径或正文 `to_lowercase().contains(..)` 做单关键词子串匹配（忽略大小写）；路径命中但正文未命中不显示摘要，正文命中取首个匹配行围绕关键字裁剪上下文（前 18 字符 / 后 18 字符并加省略号）。每次关键字变化或文件列表变化（`search_dirty`）时同步读文件重算，UI 每帧只读缓存；未匹配路径/正文的文件不会出现在结果中。
- **UI**：`topbar` 改为返回搜索框矩形；在原有 `right_to_left` 布局最右端加入 `TextEdit::singleline`（`SEARCH_WIDTH` 190、hint「搜索已打开文档…」）。`search_overlay` 在搜索框下方右对齐绘制前景 `Area` 浮层（`SEARCH_POPUP_WIDTH` 420、圆角 8、边框阴影、结果可滚动最大高 560 并受窗口底部约束；按当前结果数计算列表实际高度并通过 `ui.set_min_height` 显式撑开，避免 egui `Area` 沿用上一帧/默认 400px 高度导致候选列表被截短，结果变化时 `refresh_search` 返回 true 并 `request_repaint` 让尺寸在下一帧稳定）；标题 + 内容摘要两行结果由 `highlight_job`（`LayoutJob` + `TextFormat`）将关键字区间标为 accent 色 + `accent_soft` 背景；当前打开文档路径用 accent 色，hover 显示完整路径。点击结果调用 `open_file(root, rel)`，仅在打开成功后清空查询与结果。
- **验证**：`cargo test --workspace` 通过——`myviewer` 61 个（`app.rs` 37 / `core.rs` 23 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 69 个单元测试 + 1 个 doctest）；新增 `search_open_folders_matches_title_and_content_case_insensitively` 与 `search_snippet_and_highlight_cover_long_lines_and_chinese`；隔离 `APPDATA` 的 debug E2E 验证搜索浮层、标题/内容命中高亮与点击结果打开文档，以及 22 条命中的长列表高度/滚动（见 5.2）。`cargo build`（debug）与 `cargo build --release` 成功，release 生成 `native/target/release/myviewer.exe`（6,592,000 字节，2026-12-24 00:22）已包含本轮搜索改动、列表高度修复及拖入取消旧关闭项修复（见 8.15）。
- **取舍/未做**：结果浮层不因点击外部自动关闭；无键盘上下选择/回车打开、无清除按钮与 `Ctrl+F` 焦点快捷键；不支持正则、多关键词、全文索引、笔记搜索或已关闭项搜索；同步读盘仅在关键字/文件列表变化时发生。README / DESIGN 已同步；本轮搜索改动已提交（分支 `feat/library-tree-close`，未推送）。

### 8.15 修复：拖入文件因旧关闭项被隐藏（2026-12-24）

- **现象**：用户反馈「删了 library 下几个文件，之后拖入打不开文件」。检查本机只读 `settings.json` 发现 `closedItems` 仍保留同名路径（如 `00-目录.md`、`go` 及多次自动重命名产生的 `go (1)` 等）；这些文件/目录此前通过右键关闭进入 `closedItems`，之后在磁盘上被删除或移动，但拖入同名文件/文件夹时 `import_markdown_files` 复制到原相对路径（或自动重命名路径），随后 `scan_folder_filtered` 仍按 `closedItems` 将其过滤，新导入项出现在磁盘但不出现在左侧文件树中，因此无法打开。
- **修复**：`handle_external_drop` 拆出可注入保存函数的 `handle_external_drop_with`；导入成功后对 `summary.imported` 每条相对路径调用 `unhide_closed_item(&mut self.settings.closed_items, &closed_key(&folder), rel)`，取消覆盖该导入路径的旧关闭项（含等于/祖先路径），非默认库模式下落盘设置后再 `scan_folder_filtered` 刷新；默认库模式由 `load_folder_with` 保存。旧关闭路径若仍存在于磁盘且不覆盖导入路径，仍保持隐藏。
- **验证**：`cargo test --workspace` 通过——`myviewer` 62 个（`app.rs` 38 / `core.rs` 23 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 70 个单元测试 + 1 个 doctest）；新增 `drag_in_unhides_stale_closed_items` 覆盖关闭项同名旧文件被删后拖入文件与文件夹、刷新列表、设置落盘及打开。`cargo build --release` 成功生成 `native/target/release/myviewer.exe`（6,592,000 字节，2026-12-24 00:22）。
- **说明**：未改动用户 `%APPDATA%\com.myviewer.app` 现有数据；重启新版后再拖入同名项即可取消旧关闭项恢复显示，或在顶栏「打开文件夹」重新选择 library 目录一次清除该根全部关闭项。README / DESIGN 已同步；改动已提交（分支 `feat/library-tree-close`，未推送）。

### 8.16 笔记栏三态过滤与全部视图分组折叠（2026-12-24）

- **需求**：用户反馈右侧笔记栏中已绑定与未绑定笔记总是平铺、难查找与编辑；在给出 A–E 方案并推荐 B+A 后，用户选择「按推荐方案实现：B + A（三态过滤 + 分组折叠）」。
- **实现**：`NotesScope` 由 `Doc / All` 扩展为 `Doc / Unbound / All`（「本文档 / 未关联 / 全部」）；`effective_notes_scope` 在无打开文档时将 `Doc` 回退为 `All`，页签区无文档时隐藏「本文档」。新增纯函数 `doc_key_is_live` / `doc_key_name` / `note_is_unbound`（无绑定或绑定文档已不存在）/ `note_in_scope` / `group_notes_for_all`（`AllNotesGroups { current, others: Vec<BoundDocGroup>, unbound }`，保持原笔记排序）与 `note_badge`（「关联：文档名」/「关联已失效：文档名」）；`notes_for_scope` 支持 Unbound。`notes_panel` 在关键字视图（Doc/Unbound）平铺显示过滤结果，全部视图调用 `show_all_note_groups`：当前文档组默认展开、其他文档组及其按文档 key 的二级子组与未关联组默认折叠（`CollapsingHeader` + `id_salt` 会话内记忆），含当前编辑笔记的组 `.open(Some(true))` 保持展开；`show_note_items` 统一笔记项渲染与徽标。切换视图/绑定状态变化后若当前编辑笔记不在可见范围，先 `flush_note_save` 再退出编辑，保存失败退回 All；`unbind_active_note` / `bind_active_note_to_current_doc` 同步应用该规则；在 Unbound 视图新建笔记不自动绑定当前文档，避免新笔记从当前列表消失。`bound_doc_name` 复用 `doc_key_name`，工具栏展示保持原样。
- **验证**：`cargo test --workspace` 通过——`myviewer` 64 个（`app.rs` 40 / `core.rs` 23 / `image_loader.rs` 1）+ `egui_commonmark_backend` 8 个 + 1 个 doctest（共 72 个单元测试 + 1 个 doctest）；新增 `notes_scope_unbound_and_grouped_all` 与 `new_note_in_unbound_scope_stays_unbound`。隔离 `APPDATA` 的 debug E2E 覆盖无文档两页签、打开文档默认本文档、未关联过滤与失效徽标、全部视图三组及文档子组逐级展开/折叠、选中未绑定笔记编辑后切本文档自动退出编辑（见 5.2）；`cargo build --release` 成功生成 `native/target/release/myviewer.exe`（6,599,680 字节，2026-12-24 10:37）。
- **取舍/未做**：折叠状态仅保存在 egui 运行时内存（重启恢复默认：当前文档展开，其他/未关联折叠），不写入 `settings.json`；全部视图的「当前文档」组仍带绑定徽标（与旧版 All 视图一致）；不支持搜索/置顶/手动排序；无效绑定按「未关联」处理以便集中整理，但仍显示「关联已失效」徽标；未关联视图新建不自动绑定属于新增行为。README / DESIGN 已同步；改动已提交（分支 `feat/library-tree-close`，未推送）。

## 9. 流程回顾（feature-dev Phase 对照）

| Phase | 当时情况 | 现在 |
| --- | --- | --- |
| 1 Discovery | 做了需求澄清（3 次提问、范围确认） | ✅ |
| 2 Codebase Exploration | 从零项目，未跑探索子代理 | 不适用（无既有代码）；旧版代码在实现中被参照 |
| 3 Clarifying Questions | 做了多轮技术选型/范围提问 | ✅ |
| 4 Architecture Design | **缺失**（直接给出方案并实现，未跑 2–3 个架构子代理对比） | ✅ 本次补做（第 7 节） |
| 5 Implementation | 实现了 Tauri 版与原生重写 | ✅ |
| 6 Quality Review | **缺失**（未跑独立审查子代理） | ✅ 本次补做（第 8 节）；高优先级 H1–H6 已修复；新功能记录见 8.6–8.7 |
| 7 Summary | 部分（README/示例文档） | ✅ 本文档 |

## 10. 后续建议（按优先级）

1. **已完成（2026-12-20 及 2026-12-21）**：H1–H6、笔记原子写、对应单元测试与 README 准确化（见 8.5）；「笔记栏拖动缩放」与「文档列表/笔记栏一键显隐」（见 8.6）；「关闭文档 + 分级文件树」（见 8.7）；「窗口外拖入文件/文件夹 + OneNote 风格预览 + 未打开文件夹时的默认文档库导入」（见 8.8–8.10）；「右侧笔记与打开文档绑定（单笔记单文档 + 本文档/全部 + 独立绑定索引）」（见 8.11）；「多根文件夹 + 右键根行关闭单一文件夹 + `openFolders` 持久化」（见 8.12）；「统一 `library` 容器 + 任意层级右键关闭文件/文件夹 + `closedItems` 持久化与恢复」（见 8.13）；「顶栏右上角搜索已打开文档（路径/正文匹配 + 关键字高亮 + 点击打开）」（见 8.14）；「拖入时取消覆盖导入路径的旧关闭项」（见 8.15）；「笔记三态过滤（本文档/未关联/全部）与全部视图分组折叠」（见 8.16）。原生版基线已上传私有仓库 `https://github.com/kun654/tinyviewer`，8.10 及以前已提交（`260ca6b`），8.11–8.13 已提交为 `94f8239`（分支 `feat/library-tree-close`，未推送）；8.14 搜索改动与 8.15 修复已提交（未推送）；8.16 笔记栏优化已提交（未推送）；release 已重建（6,599,680 字节，2026-12-24 10:37）并包含 8.14–8.16。
2. **随后（未做）**：裸 URL 自动链接与图片格式决定（补齐或写明限制）；`sample-docs` 示例更正（「自动链接」示例与笔记标题说明）；`egui_commonmark_backend` 锁定 `=0.23.0` 与 `rust-version`；`native/.cargo/config.toml` 的 rsproxy 说明。
3. **发布三端前**：在 macOS/Linux 真机构建与冒烟（IME、剪贴板、文件夹对话框、外链、Ctrl/Cmd+S、默认主题探测），补 CI 三端 `cargo check`；验证大文档/大图/HiDPI 性能，按需做图片尺寸限制、缓存淘汰、文件树缓存与大文档分块渲染。
4. **可选**：补字体子集生成脚本、高亮器全语言 smoke 测试、清理低优先级项。
