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

**`core.rs`（1,197 行，含 21 个单元测试）**
- 数据目录：Windows `%APPDATA%\com.myviewer.app`，macOS `~/Library/Application Support/com.myviewer.app`，Linux `$XDG_DATA_HOME` 或 `~/.local/share/com.myviewer.app`。笔记在 `notes/` 子目录，设置在同级 `settings.json`；`library_dir()` 返回并创建同级 `library/`（未打开文件夹时拖入文档的默认文档库）。
- `Settings { theme: Option<String>, last_folder: Option<String>, notes_width: Option<f32>, show_files: bool, show_notes: bool }`（JSON 蛇形转 camelCase；`#[serde(default)]` + 手写 `Default`：缺字段用默认值，`show_files` / `show_notes` 默认 `true`，旧版仅含 `theme`/`lastFolder` 的设置可直接读取）；读取失败（包括字段类型错误，如 `notesWidth: "wide"`）静默回退整个默认设置。
- `system_dark_mode()`：读取当前系统深/浅色，无法判断返回 `None`。Windows 用 `winreg` 读 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`（0 = 深色）；macOS 调 `defaults read -g AppleInterfaceStyle`（键不存在 = 浅色）；Linux 先看 `GTK_THEME` 是否含 `dark`，再查 `gsettings get org.gnome.desktop.interface color-scheme` 是否为 `prefer-dark`。
- `scan_markdown`：递归扫描 `.md/.markdown`（扩展名大小写不敏感），跳过隐藏目录、`node_modules` 与符号链接；返回以 `/` 分隔的相对路径，按小写路径排序（稳定兜底）。
- `read_markdown`：只接受 Markdown 扩展名；`from_utf8_lossy` 容错读取并去掉开头 BOM。
- 拖入导入：`import_markdown_files(root, dest_rel_dir, sources) -> Result<ImportSummary, String>`。`validate_dest_dir` 只接受由普通路径分量组成的相对目录（空串 = 根目录，拒绝绝对路径/`..`）并要求目标目录已存在；逐个源路径处理：普通文件用 `is_markdown()` 过滤（非 Markdown 计 `skipped_unsupported`），同名按 `stem (n).ext`（n 从 1 递增）自动改名并计 `renamed`，与目标同路径（`canonicalize` 后相等）计 `skipped_same`。文件夹交由 `import_directory`：顶层文件夹名为隐藏目录或 `node_modules` 时跳过；用 `scan_markdown` 递归收集 `.md`/`.markdown`（忽略非 Markdown、隐藏目录、`node_modules` 与符号链接），无结果计 `skipped_unsupported`；与目标为同一文件夹计 `skipped_same`；目标同名文件/目录存在时把整个文件夹改名为 `name (n)`（不合并已有目录，计一次 `renamed`）；随后按扫描到的相对路径逐文件 `create_dir_all` + `fs::copy` 保留子目录结构，成功以 `/` 分隔的相对路径（含顶层文件夹名）记入 `imported`，单个文件失败计 `failed`，全部失败时删除新建目录。两类源共用 `join_rel` 拼相对路径；不因单个文件失败中止整批。返回 `ImportSummary { imported, renamed, skipped_unsupported, skipped_same, failed }`。
- 链接：`extract_links` 与渲染端共用 `egui_commonmark_backend::pulldown::parser_options()` 解析并预先收集文档中所有链接目标以注册 link hook；`is_external_link` 只认 `http://`/`https://`/`mailto:`；`has_scheme` 用于拦掉 `javascript:`/`data:`/`file:` 等；`normalize_relative` 解析 `.`/`..` 且越界返回 `None`；`resolve_doc_link` 处理相对/根相对/百分号编码链接并只接受 `.md/.markdown`；`percent_decode` 解码 `%XX`。
- 图片路径：`percent_encode_uri_path` / `path_to_file_uri` 生成百分号编码、带尾 `/` 的 `file://` 前缀并支持 Windows UNC（`\\server\share\...` → `file://server/share/...`）；`file_uri_to_path` 去掉 `?`/`#` 后缀并解码，解析 Windows 盘符/UNC 与 Unix 绝对路径；`resolve_local_image(uri, roots)` 规范化目标与各允许根目录后，要求是普通文件且位于任一允许根目录内，拒绝 `../` 越界、符号链接逃逸与目录外 `file://`；`doc_image_scheme(folder, doc_rel)` 取文档所在目录 URI 作为隐式前缀。
- 笔记：文件即纯 `.md`，ID 形如 `note-<毫秒时间戳>.md`（冲突时追加序号，最多 1000 次）；`valid_note_id` 白名单 `[A-Za-z0-9_-]{1,64}.md` 防路径穿越；`note_title` 取第一条非空且不全是 `#` 的行（去开头 `#` 与空白，最多 80 字符，兜底「无标题笔记」）；`list_notes_in` 读每个文件求标题、用文件 mtime 作 `updated_at`，按时间倒序、ID 倒序兜底；`save_note_in` 先写同目录临时文件 `.{id}.{pid}.{ms}.tmp` 再 `rename` 原子替换（失败清理临时文件并返回错误）；`delete_note_in` 删除。错误统一为中文 `String`。
- `format_time`：刚刚 / N 分钟前 / 今天 HH:MM / M-D HH:MM / YYYY-M-D。

**`image_loader.rs`（118 行，含 1 个单元测试）**
- `ImageLoader { roots: RwLock<Vec<PathBuf>>, cache: Mutex<HashMap<String, Result<Arc<[u8]>, String>>> }`，实现 egui `BytesLoader`（ID 由 `generate_loader_id!` 生成）。
- 仅处理 `file://` URI：先查缓存，否则在允许根目录下调用 `core::resolve_local_image` 并读文件字节（`Bytes::Shared(Arc<[u8]>)`）；失败以 `LoadError::Loading(中文原因)` 返回，绝不对 `file://` 返回 `NotSupported`，从而不会回落到 `egui_extras::FileLoader` 直接读盘；其他 scheme 返回 `NotSupported`。
- `set_roots` 在启动恢复、打开文件夹时由 `app.update_image_roots` 更新（当前文件夹 + 笔记目录）并清空缓存；缓存不主动淘汰。

**`app.rs`（2,541 行，含 19 个单元测试）**
- 布局常量与纯函数：`NARROW_BREAKPOINT` 1100；笔记栏宽度 `NOTES_MIN_WIDTH` 220 / `NOTES_MAX_WIDTH` 520、阅读区最小内容宽 `READER_MIN_WIDTH` 200。`layout_metrics(content_width)` 返回 `LayoutMetrics { narrow, left_width, default_notes_width, reader_pad_x }`（窄：210/300/26，宽：250/340/40）；`notes_max_width(content_width, m, files_visible)` 按 `content_width - 可见左栏 - (2 * reader_pad_x + 200)` 计算上限并夹紧到 `[220, 520]`；`resolve_notes_width(saved, max, default)` 把保存值（缺失/非正/非有限回退默认）夹紧到可用范围；`dragged_notes_width(start_or_current, drag_dx, max)` 向左拖变宽并夹紧。`NotesDrag { start_width, press_x }` 记录一次拖动的起点。
- 全部状态集中在 `MyViewer`：
  - 配置/主题/布局：`notes_dir`、`settings`、`notes_width_dirty`、`notes_drag`、`theme`、`applied_theme`、`image_loader: Arc<ImageLoader>`
  - 文档：`folder`、`files`、`active_file`、`doc_markdown`、`doc_links`、`doc_image_scheme`、`reader_hint`、`doc_cache: CommonMarkCache`
  - 笔记：`notes`、`active_note`、`note_content`、`note_mode`(Edit/Preview)、`note_dirty`、`note_status`、`save_due`、`focus_editor`、`confirm_delete`、`note_cache: CommonMarkCache`
  - 外部拖入：`drop_zones: Vec<DropZone>`（每行命中区 + 目标相对目录，空串 = 根目录）、`drop_root_rect: Option<Rect>`（文件树空白区域）、`drag_preview: Option<DragPreview { pos, target, name, count }>`
  - 浮层：`toast(消息, 截止时间)`
- `resolve_theme(saved, system_dark)`：显式保存的 `dark`/`light` 优先，否则按 `system_dark` 取深/浅色（未知按浅色）。
- 启动 `MyViewer::new`：先 `egui_extras::install_image_loaders(ctx)`（FileLoader / ImageCrateLoader），再 `ctx.add_bytes_loader(image_loader)`（后注册者优先尝试）；读设置，未保存主题偏好时调用 `core::system_dark_mode()` 得初始主题；初始化笔记目录与列表、静默恢复上次文件夹；`update_image_roots` 写入允许目录并首次 `apply_theme`。
- 每帧 `App::ui`：未保存主题偏好且 `ctx.system_theme()` 有值时同步运行中系统主题 → 主题变更时 `apply_theme` → `tick()`（到点保存、清理过期 toast、用 `request_repaint_after` 排下一次唤醒）→ `begin_external_drag(&ctx)`（读取 `raw.hovered_files` / `raw.dropped_files`，悬停时每 16ms 请求重绘并更新跟随预览；返回本次 drop 的文件与光标位置）→ 笔记存在时响应 `Ctrl/Cmd+S` 立即保存 → `topbar` → **在顶栏之后**计算布局（`content_width`、`layout_metrics`、`notes_max_width`、`resolve_notes_width`），避免切换按钮与布局相差一帧 → `show_files` 时画 `files_panel`（同时收集本帧命中区与根目录矩形）→ `show_notes` 时画 `notes_panel` 并记下其矩形 → `reader_panel` → 笔记栏可见时在阅读区之后注册 `notes_resize_handle`（处理拖动与边界线绘制）→ `finish_external_drop(drop_pos, dropped_files)`（若本次有 drop：按松手位置求目标，导入并刷新文件列表）→ `drag_overlay` 绘制拖动跟随卡片 → 删除确认模态 → toast 浮层。窗口内容宽度 < 1100 时切窄布局（左栏 210 / 笔记默认 300，正文左右边距 26；否则 250 / 340 / 40）。
- 面板自绘（不引入额外 UI 框架）：
  - 顶栏：应用名、打开文件夹按钮、面板切换按钮「文档」「笔记」（`panel_toggle_button`：可见时用 accent 填充高亮，隐藏时为透明底；点击后翻转 `settings.show_files` / `show_notes` 并立即写入 `settings.json`，失败 toast）、当前路径（截断 + hover 全文）、主题切换按钮（切换后把偏好写入 `settings.theme` 并保存，此后不再跟随系统）。
  - 文件栏：标题行「文档」右侧在已打开文件夹时显示「关闭文件夹」按钮（`frame(false)`、hover 提示「关闭当前文件夹（不删除磁盘文件）」），点击调用 `close_folder()` → `close_folder_with(core::save_settings)` 清空 `folder`/`files`、`update_image_roots()`、`reset_reader("打开一个本地 Markdown 文件夹，从左侧选择文档开始阅读。")`、将 `settings.last_folder` 置 `None` 并保存设置（失败 toast），当帧 `request_repaint()`；空状态/无匹配提示；`build_file_tree(&self.files)` 把 `/` 分隔的相对路径构建为 `FileNode::{Dir { name, path, children }, File { name, rel }}` 嵌套树（补全中间目录），同层目录优先、目录/文件各按名称忽略大小写再按原串码点排序（`compare_names`）；`show_file_tree` 递归渲染，目录用 `CollapsingHeader`（`id_salt(("dir", path))`、`default_open(true)`、不显示数量），折叠状态仅保存在 egui 运行时内存（不入设置）；文件行项 28px、选中高亮、hover 提示完整相对路径；窄左栏中长文件名截断，hover 仍显示完整相对路径。
    - 外部拖入的目标与预览：目标类型 `DropTarget::{ ImportDir(String), DefaultLibrary }`。渲染时收集 `DropZone`——文件行矩形的目标是 `parent_rel_dir(rel)`（所在目录）；目录标题的目标是 `path`，命中区与 2px 下划线用整行矩形 `row_rect = Rect::from_min_size(header_rect.min, (available_width, header_rect.height))`（`CollapsingHeader` 自身只按文字宽度分配，不能用其 `header_response.rect` 作命中区）；列表空白区域记为 `drop_root_rect`（目标根目录 `""`）。`MyViewer::drop_target_at(pos)`：**未打开文件夹**时直接返回 `Some(DropTarget::DefaultLibrary)`（不看光标位置，也不要求文档栏可见）；已打开文件夹时若 `show_files == false` 返回 `None`，否则按 `DropZone`（纵向放宽 1px）→ 根矩形顺序命中并映射为 `DropTarget::ImportDir(dir)`。拖动经过时 `drag_target` 给目录标题换强调色并画整行下划线；目标为根目录或默认文档库时在左侧列表区域画 1.5px 强调色圆角描边。
    - `begin_external_drag` 在悬停时每帧调用 `external_drag_cursor_pos`（Windows：`GetCursorPos` + `FindWindowW("MyViewer")` + `ClientToScreen` 换算客户区物理像素再除以 `pixels_per_point`，因为 `egui_software_backend` 没有填充 `egui_winit::ViewportInfo::inner_rect`；其它平台回退 `pointer.latest_pos()`），生成 `DragPreview`（首文件名或「N 个文件」、当前 `DropTarget`）；`drag_overlay` 用 `Area(Order::Tooltip, interactable(false))` 在光标右侧 `(18,14)` 画半透明卡片（220 宽、圆角 8、1px 描边——有效目标为强调色、无效为边框色、阴影 offset [2,3] blur 10），第二行提示：「松开导入到 {目录}」/「松开导入到根目录」/「松开导入到默认文档库」；无有效目标时文档栏隐藏「请先显示左侧文档栏」、其它「拖到左侧文件树选择文件夹」。松手后 `finish_external_drop` 计算目标（未打开文件夹时直接 `DefaultLibrary`，不依赖光标位置），`handle_external_drop(target, sources)`：调用 `core::import_markdown_files` 复制文件或递归复制文件夹中的 Markdown 并统计改名/跳过/失败（跳过项 toast 为「跳过 N 个非 Markdown/无文档文件夹」），拼接 toast。`DefaultLibrary` 模式以 `core::library_dir()` 为根、`dest = ""` 导入到默认文档库根目录（文件夹以自身目录名落在库根），成功导入后 `load_folder(library)`（设为当前文件夹并保存 `lastFolder`）再 `open_file` 打开第一个导入文档（拖入文件夹时为其中按扫描顺序的第一篇 Markdown），toast「已导入 N 个文件到 默认文档库（…）」；没有可导入文件时只 toast「未导入文件：…」、不打开文件夹。`ImportDir` 模式与之前一致：toast 目标为相对目录或「根目录」，并用 `scan_markdown` 刷新 `self.files`。
  - 阅读区：顶部路径 + 右侧「关闭」按钮 + 分隔线；header 内容约束在 22px 高的行内（`allocate_ui_with_layout(vec2(avail_w, 22.0), right_to_left(..))`，按钮先占右侧、路径在其余宽度内左对齐截断），避免水平布局撑满面板高度挤掉正文。「关闭」按钮 `frame(false)`、min_size 36×22、hover 提示「关闭当前文档」，点击调用 `close_file()` → `reset_reader("从左侧选择一篇文档开始阅读。")` 清空 `active_file`/`doc_markdown`/`doc_links`/`doc_image_scheme` 并恢复空状态提示，当帧 `request_repaint()` 后提前返回；空文档提示「（空文档）」；正文限宽 860 居中，上下留白；`ScrollArea` 按文件 ID 记住滚动位置；每帧把 `doc_links` 注册为 link hook 再 `CommonMarkViewer::show`，读取前把 `doc_cache` 临时移出避免借用冲突、读完放回；点击 hook 后交给 `handle_doc_link`：外链 `open::that_detached`；站内链接解析、命中 `files` 则 `open_file`，否则 toast「未找到文档」；锚点、非 Markdown、带 scheme 的忽略。
  - 笔记栏（`notes_panel` 返回面板矩形，关闭 egui 自带分隔线）：列表（编辑状态下高度占笔记栏 28%，否则占满）+ 新建按钮；选中笔记后下方出现「编辑 / 预览」分段按钮、保存状态文字与删除按钮；编辑器是等宽字体 `TextEdit`，`id_salt(("note_textarea", note_id))` 使每条笔记拥有独立撤销栈（新建/切笔记/进入编辑时请求焦点）；预览用 `CommonMarkViewer`（最大图宽 220，隐式 URI 前缀指向笔记目录，字号更小），预览内只处理外链。
  - 笔记栏拖动缩放（`notes_resize_handle`）：在笔记栏左边界**笔记栏一侧** 8px 注册 `Id::new("notes_resize")` 的 `Sense::drag()` 交互（命中区不越过边界左侧，避免遮挡阅读区滚动条右侧 10px 滚动条）；`on_hover_and_drag_cursor(ResizeHorizontal)` 给出 `↔` 光标。边界线由该函数绘制：普通 1px `border`、悬停 2px `muted`、拖动中 2px `accent`。宽度不累加帧间 `pointer.delta()`，而是按下时记录 `NotesDrag { start_width, press_x }`（`start_width` 为当时解析后的可见宽度，`press_x` 取 `pointer.press_origin()`），之后每帧按绝对指针位置算 `start_width - (pointer_x - press_x)` 并夹紧到 `[220, notes_max_width]`：同一帧内按下前的指针跳跃不计入，按下后的移动计入。松手帧取 `i.events` 中主键松开事件本身的位置（`drag_stopped_by(Primary)`），忽略同帧稍后到达的其它指针移动。拖动中指针离开窗口或窗口失焦（`!focused || !has_pointer`）时调用 `ctx.stop_dragging()`、结束拖动并落盘。宽度变化时 `request_repaint()`，让下一帧按新宽度重排面板（本帧面板已按旧宽度/位置绘制）；若宽度越界回弹/夹紧后与当前值相同则不置脏、不重绘。`notes_width_dirty` 仅在宽度实际变化时置位，松手（或失焦/移出窗口）时 `commit_notes_resize(core::save_settings)` 保存一次，失败保留脏标记并 toast。
  - 删除：点删除只设 `confirm_delete`，弹出模态确认（取消/删除），确认后调用 `delete_active_note`。
  - toast：底部居中、3.2 秒自动消失、不拦截点击。
- 保存生命周期：编辑触发 `on_note_edited` → `note_dirty=true`、状态「保存中…」、`save_due = now + 600ms`；`tick` 到点、输入框失焦且有脏数据、`Ctrl+S`、关窗 `on_exit` 都会 `flush_note_save() -> bool`：写文件（原子 rename）→ 更新内存中标题/mtime 并重排列表、状态「已保存」、返回 `true`；失败时保留 `note_dirty` 与当前内容、状态「保存失败」并 toast、返回 `false`。`new_note`/`select_note` 先调用它，失败则中止切换/新建；恢复后可通过失焦、`Ctrl+S` 或关窗重试。笔记栏缩放同理：`notes_width_dirty` 在松手/移出/失焦时经 `commit_notes_resize` 落盘，失败 toast 并保留脏标记，`on_exit` 兜底再尝试一次。
**`vendor/egui_commonmark_backend/`**
- 上游 `egui_commonmark_backend 0.23.0`（MIT/Apache-2.0）直接放入 vendor，上游代码 1,297 行；改动：
  1. `lib.rs` 增加 `mod highlight;`
  2. `misc.rs` 的 `simple_highlighting` 改为调用 `crate::highlight::highlight`
  3. `misc.rs` 的 `Image::new`：`file://` 与相对图片 URI 去掉 `?`/`#` 后缀后再使用/拼接（避免查询串破坏扩展名识别与路径解析）
  4. 新增 `src/highlight.rs`（1,165 行，其中约 120 行测试），自写多语言轻量高亮器
- 高亮器设计：每种语言一个 `Spec`（关键字、类型名、函数/类型定义触发词、行/块注释、引号、`#` 规则、宏/装饰器/属性等开关），通用状态机 `scan_code` 按字节扫描并产出 token 区间；`scan_html` / `scan_diff` / `scan_markdown` 是专用扫描；未知语言退化为纯文本。支持 Rust、JS/TS、JSON、Bash、Python、C/C++、Go、Java、C#、Kotlin、Swift、PHP、Ruby、Lua、SQL、HTML/XML/SVG/Vue、CSS、YAML、TOML、Diff、Markdown、Dockerfile。配色取旧版 CSS 的 `--hl-*` 变量（浅/深两套），由 egui 当前主题决定。`scan_html` 的属性名分支不再把 `@` 当作可进入条件（修复 H1 死循环），并有回归测试覆盖 `<div @click="x">`、`<user@example.com>`、`<a @b-c:d.e>`。
- 为什么不用 syntect：syntect 默认特性会让产物增加约 12 MB（接近现有 6.5 MB 的 1.8 倍），且两个 `CommonMarkCache` 各持一份语法集/主题集，与省内存目标冲突；egui_extras 内置高亮只支持 5 种语言，相对旧版是明显回退。自定义词法器零新增二进制体积。

### 3.3 关键数据流

1. **选择文件夹**：`rfd` 选目录 → `scan_markdown` → 替换文件列表、更新图片允许目录（`update_image_roots`）、清空当前阅读状态 → 保存 `last_folder` 到设置；扫描失败只 toast，不破坏当前状态。左侧栏「关闭文件夹」反向卸载：清空 `folder`/`files` 与阅读状态、更新图片根目录、清除 `last_folder` 并保存设置。
2. **打开文档**：`read_markdown` → 缓存正文、`extract_links`（与渲染端同解析选项）、计算图片 URI 前缀 → 下一帧渲染并检测链接点击。图片相对/本地 `file://` URI 先由补丁去掉 `?/#`，再经后注册的受限 `ImageLoader` 做路径规范化与根目录校验后读字节，最后由 `ImageCrateLoader` 解码（仅 PNG/BMP）。
3. **笔记**：独立于打开的文档文件夹，全部保存在应用数据目录；写入为临时文件 + rename 原子替换；保存失败时保留脏标记并阻止切换/新建；编辑器按笔记 ID 隔离 `TextEdit` 状态（撤销栈互不串扰）；不提供 Markdown 文档的编辑功能。
4. **主题**：未保存偏好时，启动用 `core::system_dark_mode()` 得到初始主题，运行中遇到 `ctx.system_theme()` 变化则跟随；手动切换后写入 `settings.theme` 并保存，下一帧 `App::ui` 发现 `applied_theme != theme` 时重设 egui 主题与全局样式并重绘。
5. **面板显隐与笔记栏宽度**：顶栏「文档」「笔记」按钮翻转 `settings.show_files` / `show_notes` 并立即保存；隐藏的面板不创建 `Panel`，不占布局空间，阅读区自动占用其位置。笔记栏可见时宽度按 `settings.notes_width → notes_max_width(当前内容宽度, 布局, 文档列表是否可见) → resolve_notes_width` 计算（窗口变窄/显示文档列表时视觉夹紧而不改写保存值，条件恢复后回到保存值）；拖动中只更新内存设置，松手/移出/失焦时一次性保存（`settings.json` 的 `notesWidth`），重启后恢复同一宽度。
6. **窗口外拖入文件/文件夹**：`egui-winit` 把系统拖放转为 `raw.hovered_files`（悬停期间持续存在）/`raw.dropped_files`（松手一帧）；winit 0.30.13 Windows 的 `IDropTarget::DragOver`/`Drop` 丢弃了光标坐标，且软件渲染后端不更新 `ViewportInfo::inner_rect`，所以悬停期间每 16ms 请求重绘并主动轮询光标位置（Windows 用 `GetCursorPos` + 客户区原点换算）得到 `DragPreview`。已打开文件夹时按光标命中目标层（目录标题行 → 该目录、文件行 → 所在目录、树内空白 → 根目录、树外/无效 → 忽略），松手帧用同一位置重新命中 `drop_zones` 后 `import_markdown_files` 复制（文件同名自动改名；文件夹只递归复制其中的 Markdown、保留子目录，同名文件夹整体改名）并 `scan_markdown` 刷新文件树；未打开文件夹时目标恒为应用数据目录下默认文档库 `library/`（窗口内任意位置有效、不区分层级），拖入的 Markdown 文件或文件夹内 Markdown 复制进库后 `load_folder(library)` 设为当前文件夹并打开第一个导入文档。两种模式都保留源文件、不修改 `settings.json`（除默认库模式打开文件夹时写入 `lastFolder`）。

## 4. 关键设计决策与取舍

| 决策 | 备选 | 选择理由 | 代价 / 风险 |
| --- | --- | --- | --- |
| egui + 软件渲染（softbuffer） | 保留 Tauri；Slint/iced/GTK | 单进程、无 WebView/GPU 依赖、产物 6.5 MB、内存达标 | CPU 整窗重渲染；大文档无虚拟化；平台集成较少（见第 8 节） |
| vendored egui_commonmark_backend + 自写高亮器 | 接受 syntect；仅 5 种语言 | 体积/内存；支持 20+ 语言 | 需维护 vendor 补丁（高亮入口、图片 URI、HTML 词法器修复）；词法级高亮不保证语义正确 |
| 字体子集 + 单 Regular 字重 | 完整 Noto Sans SC（8–16 MB）；系统字体 | 嵌入体积小、三端渲染一致 | 无真粗体；缺生僻字；无生成脚本，子集不可复现 |
| 笔记 = 应用数据目录下的纯 `.md` 文件 | SQLite/JSON 库 | 可读、可备份、无额外依赖；文件名即时间戳 ID | mtime 排序受复制/同步影响（已有 ID 兜底）；启动读全文件取标题；保存失败需用户重试（不自动退避重试） |
| 设置 = `settings.json`（手写路径） | 引入 dirs crate | 少一个依赖，三端路径明确 | 读取失败静默回退默认；无版本迁移 |
| 面板显隐用顶栏切换按钮、隐藏即不占位 | 折叠成窄条/保留占位；侧栏菜单 | 一键切换、阅读区获得完整宽度、状态随设置持久化 | 隐藏后需点顶栏按钮恢复；阅读区空状态提示仍写「从左侧选择文档」（文档列表隐藏时略不贴切） |
| 笔记栏宽度用自绘 8px 拖动柄 + 全局保存一个宽度 | egui `SidePanel::resizable`；按布局分别记忆 | 命中区只在笔记栏一侧不挡阅读区滚动条；悬停/拖动高亮与 `↔` 光标可控；窗口变窄自动夹紧保证阅读区最小宽度 | `notesWidth` 单值全局共享，不按文件夹/布局区分；无双击复位 |
| 文件栏按目录层级用 `CollapsingHeader` 展示，折叠状态仅运行时 | 平铺分组列表（旧版）；把折叠状态另存设置 | 层级直观、可逐级收起且不新增设置字段 | 折叠状态重启后重置为全展开；`build_file_tree` 每帧重建（见第 8 节性能项） |
| 关闭文档只清空当前阅读状态（`close_file`） | 关闭按钮退出应用或关闭文件夹；多标签页 | 一键回到空状态，文件树与笔记不受影响 | 仍为单文档阅读，无标签页/关闭快捷键 |
| 关闭文件夹放在左侧栏标题行，并清除 `lastFolder` 记忆 | 放在顶栏；仅本次卸载但重启恢复上次目录 | 作用位置贴近文件树；卸载后重启仍保持「尚未打开文件夹」，需要重新选择目录（不删除磁盘文件） | 文档栏隐藏时无法直接点该按钮（可从顶栏重新打开文件夹）；不写 `lastFolder` 字段（序列化为 `null`） |
| 外部拖入按光标位置判定目标层，复制 + 自动重命名；未打开文件夹时进入默认文档库 | 只导入根目录；移动（剪切）；弹窗询问目标/覆盖；无文件夹时打开首个文件所在目录；松散无根文档模式；文件夹合并导入/仅打开文件夹 | 拖到目录标题 / 文件行 / 空白处即可分别导入对应目录或根目录；保留源文件更安全；`name (1).md` 避免覆盖数据，文件夹同名整体改名 `name (1)` 避免混合已有目录；文件夹保留子目录结构且只收 Markdown；无文件夹时用固定默认文档库而不是猜首个文件所在目录，落点稳定且不把无关目录扫入文件树 | 默认文档库位于应用数据目录 `library/`（不在设置中开放位置选择）；目标只覆盖当前显示的文件树行（折叠目录需放到标题行）；空白处一律算根目录；仅支持 `.md/.markdown`（文件夹内图片等附件不复制）；文件夹同名不合并；Windows 光标定位依赖窗口标题 `MyViewer` 与轮询 `GetCursorPos`（软件后端无 `inner_rect`） |
| 链接/图片路径手写解析（core.rs）+ 受限 `ImageLoader` | 引入 url/path 库；直接使用 egui_extras `FileLoader` | 规则简单、可测、无额外依赖；图片目录边界可强制执行 | 大小写/NFC 尚未处理；文件字节缓存不淘汰（见第 8 节） |
| 全部 UI 在 `app.rs` 单文件 | 按面板拆多个模块 | 状态集中在 `MyViewer`，方法短，纯逻辑已外提；拆分需跨模块传状态 | 文件 2,541 行（含界面/拖动/文件树/关闭/外部拖入预览测试）；评审认为当前可接受 |
| 错误统一为 `String` | 自定义错误枚举 | 只用于 toast，无需分类处理 | 调用方无法区分错误类型（当前也不需要） |
| 无异步/无线程 | tokio/后台扫描 | 本地小文件夹同步扫描足够，代码最少 | 超大目录会阻塞 UI 一瞬；图片解码由 egui_extras 内部短生命周期线程完成 |
| 单元测试覆盖纯逻辑 + 笔记保存/撤销回归 + 手工 E2E | 全 UI 自动化框架 | 无额外测试框架依赖 | 完整 UI 流程与平台行为仍靠脚本/人工验证，未入 CI |

## 5. 验证与实测

### 5.1 自动化测试

`cd native && cargo test --workspace`：**49 个单元测试 + 1 个 doctest 通过**（`myviewer` 41 个 + `egui_commonmark_backend` 8 个）。

- `core.rs` 21 个：递归扫描与过滤、读取与 BOM/非 Markdown 拒绝、笔记 ID 防穿越、笔记标题规则、笔记 CRUD 往返、忽略外来文件、链接提取去重、链接提取与渲染选项一致（前置元数据内链接）、外链/scheme 分类、相对路径归一化与站内链接解析、图片 scheme 指向文档目录、设置 JSON 往返（含 `notesWidth` / `showFiles` / `showNotes` camelCase 字段）、旧设置缺新字段取默认（`notesWidth: null` → `None`、`showFiles`/`showNotes` 默认 `true`；字段类型错误返回反序列化错误）、时间格式、原子保存笔记且不残留临时文件、`path_to_file_uri`/`file_uri_to_path` 百分号编码往返、`resolve_local_image` 目录边界（允许/拒绝 `../`、目录外、缺失）、Windows UNC 往返；拖入导入 3 个：`import_markdown_files_copies_and_auto_renames`（嵌套目标复制、跳过 PNG 与空文件夹、同名依次 `note (1).md`/`note (2).md`、源文件已在目标目录跳过、根目录导入）、`import_markdown_folder_preserves_structure_and_auto_renames`（递归复制 Markdown 并保留子目录、跳过非 Markdown/`.git`/`node_modules`、同名文件夹整体重命名为 `course (1)`、同一文件夹跳过、无 Markdown 与隐藏文件夹跳过且不创建空目录）、`import_markdown_files_rejects_bad_target_and_missing_dir`（拒绝 `../` 与不存在目录）。
- `image_loader.rs` 1 个：受限 `BytesLoader` 仅加载允许根目录内图片（含百分号编码空格路径），拒绝目录外 `file://`，非 `file://` 返回 `NotSupported`。
- `app.rs` 19 个：原 3 个（主题解析优先保存的偏好；保存失败保留脏内容并阻止切换/新建、恢复后重试成功；切换笔记后 `Ctrl/Cmd+Z` 不撤销出上一条笔记的内容，已用旧共享 `id_salt` 验证测试会失败）。
  - 面板显隐/笔记栏宽度新增 11 个：纯函数 5 个：断点布局切换（900/1099.5 窄、1100 宽）；`notes_max_width` 在 900 且文档列表可见时夹紧到 438、隐藏时 520，各种宽度下阅读区保留 `2*pad_x + 200`；`resolve_notes_width` 缺失/非正/NaN/±Inf 回退默认并夹紧；`dragged_notes_width` 方向与 220/520 限位；`commit_notes_resize` 只在脏时保存一次、失败保留脏标记并 toast。
  - 合成窗口事件（`egui::Context::run_ui`）6 个：悬停返回 `ResizeHorizontal` 光标、按下+拖动+松手帧位移计入并夹紧 520、仅松手时保存一次；拖动中 `PointerGone` 立即结束拖动并保存，之后指针回窗不再改宽/重复保存；按下帧的指针跳跃不计入；按下帧内按下之后的移动计入；松手帧同批出现的松手后指针移动不影响宽度；拖动中窗口失焦结束拖动并保存，重新聚焦后移动不改宽。
  - 分级文件树/关闭文档新增 2 个：`file_tree_nests_directories_and_sorts_dirs_first`（多层嵌套、补全中间目录、每层目录优先、忽略大小写且同小写按原串排序、空输入）；`close_file_clears_document_state`（`close_file` 清空 `active_file`/正文/链接/图片 scheme 并恢复空状态提示）。
  - 关闭文件夹新增 1 个：`close_folder_clears_folder_and_reader_state`（清空 `folder`/`files`/阅读状态与 `last_folder`，恢复无文件夹提示，并调用注入的保存闭包一次且保存 `last_folder: None`）。
  - 外部拖入新增 2 个：`drop_target_hits_rows_then_root`（目录行/文件行命中各自目标目录、树内空白命中根目录 `""`、树外与无根矩形为 `None`；`parent_rel_dir` 对嵌套文件与根文件分别得到父目录与空串）；`no_folder_drop_targets_default_library`（未打开文件夹时无论光标位置与文档栏显隐都返回 `DropTarget::DefaultLibrary`；打开文件夹后恢复按根矩形/树外判定 `ImportDir`/`None`）。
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
- 文件树目录折叠/展开状态仅保存在运行时内存，重启后全部恢复默认展开；文件树每次绘制按当前 `files` 重建，不缓存构建结果；窄左栏中长文件名截断显示（hover 可看完整相对路径）。
- 关闭文档（`close_file`）只清空当前阅读状态，不关闭文件夹或应用，也不关闭文件夹选择目录；仍为单文档阅读，不提供多标签页或关闭快捷键。
- 关闭文件夹（`close_folder`）清空文件树与阅读区并清除 `settings.last_folder`（序列化为 `null`）后保存设置，不删除磁盘文件；左侧「文档」栏隐藏时无法直接点击该按钮；设置保存失败时界面仍保持已关闭状态并 toast（与打开文件夹一致）。
- 外部拖入导入接收 `.md` / `.markdown` 普通文件与包含 Markdown 的文件夹；文件夹只递归复制 Markdown 并保留子目录（跳过非 Markdown、隐藏目录、`node_modules`、符号链接），无 Markdown 的文件夹跳过；不显示逐文件导入清单，只 toast 汇总计数。
- 拖入目标分两种模式：已打开文件夹时仅覆盖当前展开的文件树行与树内空白（目录标题 → 该目录、文件行 → 所在目录、空白处 → 根目录，折叠目录不自动展开，空白处无条件归入根目录，文档栏隐藏或树外松手无效）；未打开文件夹时窗口内任意位置有效、不区分光标位置，统一复制到应用数据目录下默认文档库 `library/` 根目录并设为当前文件夹、打开第一个导入文档（文件夹以自身目录名落在库根）。全部为不支持项或无 Markdown 的文件夹时仅提示跳过、不打开文件夹（会先创建 `library/` 目录）。
- 同名冲突自动重命名：文件按 `name (1).md`、`name (2).md` 递增，文件夹整体按 `name (1)` 递增（不与已有同名目录合并），不提供覆盖确认或改名前预览；复制不保留额外文件元数据，单个文件复制失败只计数提示；默认文档库位置固定在应用数据目录下，暂不支持设置或选择；导入到默认库后无自动清理/回收站机制。
- 外部拖放光标定位在 Windows 依赖 `GetCursorPos` + `FindWindowW`（窗口标题 `MyViewer`，见 `main.rs`）+ `ClientToScreen`，修改窗口标题需同步；macOS / Linux 回退到 egui 指针位置（`pointer.latest_pos()`），未在真机验证真实拖放，也未验证高 DPI 下的坐标换算。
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

1. **已完成（2026-12-20）**：H1–H6、笔记原子写、对应单元测试与 README 准确化（见 8.5）；「笔记栏拖动缩放」与「文档列表/笔记栏一键显隐」（见 8.6）；「关闭文档 + 分级文件树」（见 8.7）；「窗口外拖入文件/文件夹 + OneNote 风格预览 + 未打开文件夹时的默认文档库导入」（见 8.8–8.10）；原生版基线已上传私有仓库 `https://github.com/kun654/tinyviewer`（上述功能改动尚在工作区，提交/推送待定）。
2. **随后（未做）**：裸 URL 自动链接与图片格式决定（补齐或写明限制）；`sample-docs` 示例更正（「自动链接」示例与笔记标题说明）；`egui_commonmark_backend` 锁定 `=0.23.0` 与 `rust-version`；`native/.cargo/config.toml` 的 rsproxy 说明。
3. **发布三端前**：在 macOS/Linux 真机构建与冒烟（IME、剪贴板、文件夹对话框、外链、Ctrl/Cmd+S、默认主题探测），补 CI 三端 `cargo check`；验证大文档/大图/HiDPI 性能，按需做图片尺寸限制、缓存淘汰、文件树缓存与大文档分块渲染。
4. **可选**：补字体子集生成脚本、高亮器全语言 smoke 测试、清理低优先级项。
