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

**`core.rs`（843 行，含 17 个单元测试）**
- 数据目录：Windows `%APPDATA%\com.myviewer.app`，macOS `~/Library/Application Support/com.myviewer.app`，Linux `$XDG_DATA_HOME` 或 `~/.local/share/com.myviewer.app`。笔记在 `notes/` 子目录，设置在同级 `settings.json`。
- `Settings { theme: Option<String>, last_folder: Option<String> }`（JSON 蛇形转 camelCase，缺字段用默认值）；读取失败静默回退默认。
- `system_dark_mode()`：读取当前系统深/浅色，无法判断返回 `None`。Windows 用 `winreg` 读 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`（0 = 深色）；macOS 调 `defaults read -g AppleInterfaceStyle`（键不存在 = 浅色）；Linux 先看 `GTK_THEME` 是否含 `dark`，再查 `gsettings get org.gnome.desktop.interface color-scheme` 是否为 `prefer-dark`。
- `scan_markdown`：递归扫描 `.md/.markdown`（扩展名大小写不敏感），跳过隐藏目录、`node_modules` 与符号链接；返回以 `/` 分隔的相对路径，按小写路径排序（稳定兜底）。
- `read_markdown`：只接受 Markdown 扩展名；`from_utf8_lossy` 容错读取并去掉开头 BOM。
- 链接：`extract_links` 与渲染端共用 `egui_commonmark_backend::pulldown::parser_options()` 解析并预先收集文档中所有链接目标以注册 link hook；`is_external_link` 只认 `http://`/`https://`/`mailto:`；`has_scheme` 用于拦掉 `javascript:`/`data:`/`file:` 等；`normalize_relative` 解析 `.`/`..` 且越界返回 `None`；`resolve_doc_link` 处理相对/根相对/百分号编码链接并只接受 `.md/.markdown`；`percent_decode` 解码 `%XX`。
- 图片路径：`percent_encode_uri_path` / `path_to_file_uri` 生成百分号编码、带尾 `/` 的 `file://` 前缀并支持 Windows UNC（`\\server\share\...` → `file://server/share/...`）；`file_uri_to_path` 去掉 `?`/`#` 后缀并解码，解析 Windows 盘符/UNC 与 Unix 绝对路径；`resolve_local_image(uri, roots)` 规范化目标与各允许根目录后，要求是普通文件且位于任一允许根目录内，拒绝 `../` 越界、符号链接逃逸与目录外 `file://`；`doc_image_scheme(folder, doc_rel)` 取文档所在目录 URI 作为隐式前缀。
- 笔记：文件即纯 `.md`，ID 形如 `note-<毫秒时间戳>.md`（冲突时追加序号，最多 1000 次）；`valid_note_id` 白名单 `[A-Za-z0-9_-]{1,64}.md` 防路径穿越；`note_title` 取第一条非空且不全是 `#` 的行（去开头 `#` 与空白，最多 80 字符，兜底「无标题笔记」）；`list_notes_in` 读每个文件求标题、用文件 mtime 作 `updated_at`，按时间倒序、ID 倒序兜底；`save_note_in` 先写同目录临时文件 `.{id}.{pid}.{ms}.tmp` 再 `rename` 原子替换（失败清理临时文件并返回错误）；`delete_note_in` 删除。错误统一为中文 `String`。
- `format_time`：刚刚 / N 分钟前 / 今天 HH:MM / M-D HH:MM / YYYY-M-D。

**`image_loader.rs`（118 行，含 1 个单元测试）**
- `ImageLoader { roots: RwLock<Vec<PathBuf>>, cache: Mutex<HashMap<String, Result<Arc<[u8]>, String>>> }`，实现 egui `BytesLoader`（ID 由 `generate_loader_id!` 生成）。
- 仅处理 `file://` URI：先查缓存，否则在允许根目录下调用 `core::resolve_local_image` 并读文件字节（`Bytes::Shared(Arc<[u8]>)`）；失败以 `LoadError::Loading(中文原因)` 返回，绝不对 `file://` 返回 `NotSupported`，从而不会回落到 `egui_extras::FileLoader` 直接读盘；其他 scheme 返回 `NotSupported`。
- `set_roots` 在启动恢复、打开文件夹时由 `app.update_image_roots` 更新（当前文件夹 + 笔记目录）并清空缓存；缓存不主动淘汰。

**`app.rs`（1,136 行，含 3 个单元测试）**
- 全部状态集中在 `MyViewer`：
  - 配置/主题：`notes_dir`、`settings`、`theme`、`applied_theme`、`image_loader: Arc<ImageLoader>`
  - 文档：`folder`、`files`、`active_file`、`doc_markdown`、`doc_links`、`doc_image_scheme`、`reader_hint`、`doc_cache: CommonMarkCache`
  - 笔记：`notes`、`active_note`、`note_content`、`note_mode`(Edit/Preview)、`note_dirty`、`note_status`、`save_due`、`focus_editor`、`confirm_delete`、`note_cache: CommonMarkCache`
  - 浮层：`toast(消息, 截止时间)`
- `resolve_theme(saved, system_dark)`：显式保存的 `dark`/`light` 优先，否则按 `system_dark` 取深/浅色（未知按浅色）。
- 启动 `MyViewer::new`：先 `egui_extras::install_image_loaders(ctx)`（FileLoader / ImageCrateLoader），再 `ctx.add_bytes_loader(image_loader)`（后注册者优先尝试）；读设置，未保存主题偏好时调用 `core::system_dark_mode()` 得初始主题；初始化笔记目录与列表、静默恢复上次文件夹；`update_image_roots` 写入允许目录并首次 `apply_theme`。
- 每帧 `App::ui`：未保存主题偏好且 `ctx.system_theme()` 有值时同步运行中系统主题 → 主题变更时 `apply_theme` → `tick()`（到点保存、清理过期 toast、用 `request_repaint_after` 排下一次唤醒）→ 笔记存在时响应 `Ctrl/Cmd+S` 立即保存 → `topbar`、`files_panel`、`notes_panel`、`reader_panel` → 删除确认模态 → toast 浮层。窗口内容宽度 < 1100 时切窄布局（左栏 210 / 笔记栏 300，正文左右边距 26；否则 250 / 340 / 40）。
- 面板自绘（不引入额外 UI 框架）：
  - 顶栏：应用名、打开文件夹按钮、当前路径（截断 + hover 全文）、主题切换按钮（切换后把偏好写入 `settings.theme` 并保存，此后不再跟随系统）。
  - 文件栏：空状态/无匹配提示；根目录文件直接列，其他目录按 `group_files` 折叠分组（组名带数量），行项 28px、选中高亮、hover 提示完整相对路径。
  - 阅读区：文档路径头 + 分隔线；空文档提示「（空文档）」；正文限宽 860 居中，上下留白；`ScrollArea` 按文件 ID 记住滚动位置；每帧把 `doc_links` 注册为 link hook 再 `CommonMarkViewer::show`，读取前把 `doc_cache` 临时移出避免借用冲突、读完放回；点击 hook 后交给 `handle_doc_link`：外链 `open::that_detached`；站内链接解析、命中 `files` 则 `open_file`，否则 toast「未找到文档」；锚点、非 Markdown、带 scheme 的忽略。
  - 笔记栏：列表（编辑状态下高度占笔记栏 28%，否则占满）+ 新建按钮；选中笔记后下方出现「编辑 / 预览」分段按钮、保存状态文字与删除按钮；编辑器是等宽字体 `TextEdit`，`id_salt(("note_textarea", note_id))` 使每条笔记拥有独立撤销栈（新建/切笔记/进入编辑时请求焦点）；预览用 `CommonMarkViewer`（最大图宽 220，隐式 URI 前缀指向笔记目录，字号更小），预览内只处理外链。
  - 删除：点删除只设 `confirm_delete`，弹出模态确认（取消/删除），确认后调用 `delete_active_note`。
  - toast：底部居中、3.2 秒自动消失、不拦截点击。
- 保存生命周期：编辑触发 `on_note_edited` → `note_dirty=true`、状态「保存中…」、`save_due = now + 600ms`；`tick` 到点、输入框失焦且有脏数据、`Ctrl+S`、关窗 `on_exit` 都会 `flush_note_save() -> bool`：写文件（原子 rename）→ 更新内存中标题/mtime 并重排列表、状态「已保存」、返回 `true`；失败时保留 `note_dirty` 与当前内容、状态「保存失败」并 toast、返回 `false`。`new_note`/`select_note` 先调用它，失败则中止切换/新建；恢复后可通过失焦、`Ctrl+S` 或关窗重试。

**`vendor/egui_commonmark_backend/`**
- 上游 `egui_commonmark_backend 0.23.0`（MIT/Apache-2.0）直接放入 vendor，上游代码 1,297 行；改动：
  1. `lib.rs` 增加 `mod highlight;`
  2. `misc.rs` 的 `simple_highlighting` 改为调用 `crate::highlight::highlight`
  3. `misc.rs` 的 `Image::new`：`file://` 与相对图片 URI 去掉 `?`/`#` 后缀后再使用/拼接（避免查询串破坏扩展名识别与路径解析）
  4. 新增 `src/highlight.rs`（1,165 行，其中约 120 行测试），自写多语言轻量高亮器
- 高亮器设计：每种语言一个 `Spec`（关键字、类型名、函数/类型定义触发词、行/块注释、引号、`#` 规则、宏/装饰器/属性等开关），通用状态机 `scan_code` 按字节扫描并产出 token 区间；`scan_html` / `scan_diff` / `scan_markdown` 是专用扫描；未知语言退化为纯文本。支持 Rust、JS/TS、JSON、Bash、Python、C/C++、Go、Java、C#、Kotlin、Swift、PHP、Ruby、Lua、SQL、HTML/XML/SVG/Vue、CSS、YAML、TOML、Diff、Markdown、Dockerfile。配色取旧版 CSS 的 `--hl-*` 变量（浅/深两套），由 egui 当前主题决定。`scan_html` 的属性名分支不再把 `@` 当作可进入条件（修复 H1 死循环），并有回归测试覆盖 `<div @click="x">`、`<user@example.com>`、`<a @b-c:d.e>`。
- 为什么不用 syntect：syntect 默认特性会让产物增加约 12 MB（接近现有 6.5 MB 的 1.8 倍），且两个 `CommonMarkCache` 各持一份语法集/主题集，与省内存目标冲突；egui_extras 内置高亮只支持 5 种语言，相对旧版是明显回退。自定义词法器零新增二进制体积。

### 3.3 关键数据流

1. **选择文件夹**：`rfd` 选目录 → `scan_markdown` → 替换文件列表、更新图片允许目录（`update_image_roots`）、清空当前阅读状态 → 保存 `last_folder` 到设置；扫描失败只 toast，不破坏当前状态。
2. **打开文档**：`read_markdown` → 缓存正文、`extract_links`（与渲染端同解析选项）、计算图片 URI 前缀 → 下一帧渲染并检测链接点击。图片相对/本地 `file://` URI 先由补丁去掉 `?/#`，再经后注册的受限 `ImageLoader` 做路径规范化与根目录校验后读字节，最后由 `ImageCrateLoader` 解码（仅 PNG/BMP）。
3. **笔记**：独立于打开的文档文件夹，全部保存在应用数据目录；写入为临时文件 + rename 原子替换；保存失败时保留脏标记并阻止切换/新建；编辑器按笔记 ID 隔离 `TextEdit` 状态（撤销栈互不串扰）；不提供 Markdown 文档的编辑功能。
4. **主题**：未保存偏好时，启动用 `core::system_dark_mode()` 得到初始主题，运行中遇到 `ctx.system_theme()` 变化则跟随；手动切换后写入 `settings.theme` 并保存，下一帧 `App::ui` 发现 `applied_theme != theme` 时重设 egui 主题与全局样式并重绘。

## 4. 关键设计决策与取舍

| 决策 | 备选 | 选择理由 | 代价 / 风险 |
| --- | --- | --- | --- |
| egui + 软件渲染（softbuffer） | 保留 Tauri；Slint/iced/GTK | 单进程、无 WebView/GPU 依赖、产物 6.5 MB、内存达标 | CPU 整窗重渲染；大文档无虚拟化；平台集成较少（见第 8 节） |
| vendored egui_commonmark_backend + 自写高亮器 | 接受 syntect；仅 5 种语言 | 体积/内存；支持 20+ 语言 | 需维护 vendor 补丁（高亮入口、图片 URI、HTML 词法器修复）；词法级高亮不保证语义正确 |
| 字体子集 + 单 Regular 字重 | 完整 Noto Sans SC（8–16 MB）；系统字体 | 嵌入体积小、三端渲染一致 | 无真粗体；缺生僻字；无生成脚本，子集不可复现 |
| 笔记 = 应用数据目录下的纯 `.md` 文件 | SQLite/JSON 库 | 可读、可备份、无额外依赖；文件名即时间戳 ID | mtime 排序受复制/同步影响（已有 ID 兜底）；启动读全文件取标题；保存失败需用户重试（不自动退避重试） |
| 设置 = `settings.json`（手写路径） | 引入 dirs crate | 少一个依赖，三端路径明确 | 读取失败静默回退默认；无版本迁移 |
| 链接/图片路径手写解析（core.rs）+ 受限 `ImageLoader` | 引入 url/path 库；直接使用 egui_extras `FileLoader` | 规则简单、可测、无额外依赖；图片目录边界可强制执行 | 大小写/NFC 尚未处理；文件字节缓存不淘汰（见第 8 节） |
| 全部 UI 在 `app.rs` 单文件 | 按面板拆多个模块 | 状态集中在 `MyViewer`，方法短，纯逻辑已外提；拆分需跨模块传状态 | 文件 1,136 行；评审认为当前可接受 |
| 错误统一为 `String` | 自定义错误枚举 | 只用于 toast，无需分类处理 | 调用方无法区分错误类型（当前也不需要） |
| 无异步/无线程 | tokio/后台扫描 | 本地小文件夹同步扫描足够，代码最少 | 超大目录会阻塞 UI 一瞬；图片解码由 egui_extras 内部短生命周期线程完成 |
| 单元测试覆盖纯逻辑 + 笔记保存/撤销回归 + 手工 E2E | 全 UI 自动化框架 | 无额外测试框架依赖 | 完整 UI 流程与平台行为仍靠脚本/人工验证，未入 CI |

## 5. 验证与实测

### 5.1 自动化测试

`cd native && cargo test --workspace`：**29 个单元测试 + 1 个 doctest 通过**。

- `core.rs` 17 个：递归扫描与过滤、读取与 BOM/非 Markdown 拒绝、笔记 ID 防穿越、笔记标题规则、笔记 CRUD 往返、忽略外来文件、链接提取去重、链接提取与渲染选项一致（前置元数据内链接）、外链/scheme 分类、相对路径归一化与站内链接解析、图片 scheme 指向文档目录、设置 JSON 往返、时间格式、原子保存笔记且不残留临时文件、`path_to_file_uri`/`file_uri_to_path` 百分号编码往返、`resolve_local_image` 目录边界（允许/拒绝 `../`、目录外、缺失）、Windows UNC 往返。
- `image_loader.rs` 1 个：受限 `BytesLoader` 仅加载允许根目录内图片（含百分号编码空格路径），拒绝目录外 `file://`，非 `file://` 返回 `NotSupported`。
- `app.rs` 3 个：主题解析优先保存的偏好；保存失败保留脏内容并阻止切换/新建、恢复后重试成功；切换笔记后按 `Ctrl/Cmd+Z` 不会撤销出上一条笔记的内容（已用旧共享 `id_salt` 验证该测试会失败，返回 `"first"` 写入第二条笔记）。
- `highlight.rs` 8 个：section 无丢字（含中文）、Rust、JS、Bash、JSON、HTML+Diff、未知语言纯文本、HTML `@` 字符终止性（`<div @click="x">`、`<user@example.com>`、`<a @b-c:d.e>`）。
- doctest 1 个：上游 `CommonMarkCache::add_link_hook` 文档示例。

测试薄弱点：高亮器 20+ 语言只有 8 个测试；`scan_markdown`（Markdown 高亮）无测试；`settings_roundtrip` 第一条断言恒真；完整 GUI 流程仍靠脚本 E2E；系统主题缺失任一平台真机验证。

### 5.2 端到端验证（Windows 11）

用临时 PowerShell 脚本向窗口发送 `PostMessage` 鼠标/键盘消息并配合 `PrintWindow` 截图完成：

已核验：窗口与四块面板渲染、文件分组折叠与打开文档、标题/列表/表格/引用/代码高亮（Rust/JS/Bash/JSON）/本地图片、滚轮滚动、站内链接跳转（reading.md → notes.md）、主题切换与重启后持久化、笔记新建/编辑/预览/删除（取消与确认）、编辑自动保存、关窗落盘、窄窗口布局（940×680）。

修复后补充验证（2026-12-20，独立测试目录）：
- 图片边界：目录内 `ok.png` 与 `sub/space%20pic.png` 正常显示（绿/蓝）；`../secret.png` 与绝对 `file:///.../secret.png` 均不显示（仅警告图标），未泄露红图。阅读区截图确认。
- H1：含 `<div @click="x">`、`<user@example.com>` 的 HTML 代码块正常渲染并滚到「结束标记」，未卡死。
- H5：文档开头 `---\n[goto a](a.md)\n---` 内的链接可点击并跳转到 `a.md`。
- 笔记保存：新建两条笔记并键入，自动落盘为两个 `.md` 文件，内容正确，目录中无 `.tmp` 残留。

未人工验证（重要）：真实中文输入法 IME、`Ctrl+V` 粘贴（合成输入中文会乱码，测试笔记内容直接以 `.md` 文件写入）、真实按键的 `Ctrl+S`、系统文件夹选择框（rfd）、外链唤起系统浏览器、深色系统下的默认主题（本机为浅色系统）、**macOS 与 Linux 的编译与运行**。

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
5. 性能：文件夹分组结果缓存而非每帧重建；笔记预览不要每帧 clone + 重新提取链接；限制图片解码尺寸/淘汰缓存；评估大文档的按块渲染；对 HiDPI、大文档做基准测试。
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
6. **软件渲染性能风险**：每帧整窗重新生成/哈希全部 primitive；`CommonMarkViewer::show` 每帧重新解析并布局整篇文档（无虚拟化）；`egui_extras` 图片按原分辨率解码且缓存永不淘汰，软件后端还另存一份纹理，大图常驻约为像素数据的 2–3 份；`group_files` 每帧重建并 clone 文件名、`note_preview` 每帧 clone 全文并重新提取链接。建议：缓存分组、缩放/淘汰图片、大文档分块渲染，并补大文档 + HiDPI 基准。风险中高，尚未基准测试。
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

- `list_item` 的 `indent` 参数恒传 0（`app.rs:414,430,852,863`），`tooltip` 恒为 `Some(rel)`；文件栏根目录/分组两个分支重复同一段列表循环（`410-438`）；`list_item` 与 `note_item` 的选中/悬停行背景重复（可抽 `row_bg`）；`note_preview` 每帧 clone + extract 可缓存；外链打开与 toast 处理两处重复（`app.rs:209-213,718-723`，可抽 `open_external`）。
- `install_fonts` 保留的默认比例字体实际不再使用（`cjk` 插到最前且含 ASCII），可精简；`APP_ID` 在 `core.rs:9` 与 `main.rs:49` 重复。
- `applied_theme` 镜像字段可删（在初始化和切换处直接应用主题）；`doc_cache` 的 `mem::take` 可直接 `&mut self.doc_cache` 借用（未编译验证）；`confirm_delete` 存 `NoteMeta` 副本而非 id；编辑器的 `.margin(margin)` 在 `.frame(Frame::NONE.inner_margin(margin))` 后会被 egui 忽略（可删）；`theme.rs:65` 的 `v.dark_mode = dark` 在 `Visuals::dark()/light()` 后冗余；`core.rs` 中 `UNTITLED`、`data_dir`、`has_scheme`、`normalize_relative`、`path_to_file_uri`、`note_title`、`valid_note_id` 只在 crate 内部/测试使用，可降为私有。
- `highlight.rs` 21 个 `Spec` 大量重复 `false/EMPTY/None` 默认值（可用默认 `Spec` + 结构体更新或宏）；`core.rs:597-601` 的 `settings_roundtrip` 首条断言是恒真式（`unwrap_or_default() == default()`），应删或改逐字段断言；vendor `Cargo.toml` 中 `syntect`/`data-url` 可选依赖在当前特性下不参与编译（为保持上游最小 diff 可保留）。
- 可接受的行为差异（旧版 → 新版）：目录组排序由 `localeCompare('zh-CN')`（拼音）改为 Unicode 码点；阅读区滚动按文件保留（旧版每次回顶）；`Ctrl+S` 仅在脏时写盘（旧版总写盘并刷新排序）；失效 `lastFolder` 保留在设置里（旧版清除）；输入框 hint 少了「自动保存」；越界站内链接静默忽略（旧版 toast「未找到文档」）；主题按钮文字由图标改为「深色/浅色」；笔记预览内链静默忽略。这些影响很小，当前判定可接受。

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

## 9. 流程回顾（feature-dev Phase 对照）

| Phase | 当时情况 | 现在 |
| --- | --- | --- |
| 1 Discovery | 做了需求澄清（3 次提问、范围确认） | ✅ |
| 2 Codebase Exploration | 从零项目，未跑探索子代理 | 不适用（无既有代码）；旧版代码在实现中被参照 |
| 3 Clarifying Questions | 做了多轮技术选型/范围提问 | ✅ |
| 4 Architecture Design | **缺失**（直接给出方案并实现，未跑 2–3 个架构子代理对比） | ✅ 本次补做（第 7 节） |
| 5 Implementation | 实现了 Tauri 版与原生重写 | ✅ |
| 6 Quality Review | **缺失**（未跑独立审查子代理） | ✅ 本次补做（第 8 节）；高优先级 H1–H6 已修复 |
| 7 Summary | 部分（README/示例文档） | ✅ 本文档 |

## 10. 后续建议（按优先级）

1. **已完成（2026-12-20）**：H1–H6、笔记原子写、对应单元测试与 README 准确化（见 8.5）。
2. **随后（未做）**：裸 URL 自动链接与图片格式决定（补齐或写明限制）；`sample-docs` 示例更正（「自动链接」示例与笔记标题说明）；`egui_commonmark_backend` 锁定 `=0.23.0` 与 `rust-version`；`native/.cargo/config.toml` 的 rsproxy 说明。
3. **发布三端前**：在 macOS/Linux 真机构建与冒烟（IME、剪贴板、文件夹对话框、外链、Ctrl/Cmd+S、默认主题探测），补 CI 三端 `cargo check`；验证大文档/大图/HiDPI 性能，按需做图片尺寸限制、缓存淘汰、文件夹分组缓存与大文档分块渲染。
4. **可选**：补字体子集生成脚本、高亮器全语言 smoke 测试、清理低优先级项。
