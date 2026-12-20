# MyViewer

本地单用户 **Markdown 阅读器 + 随手笔记** 桌面应用。界面简洁、资源占用小，一套代码可构建 Windows / macOS / Linux 桌面端。

- **技术栈**：纯 Rust 原生 GUI —— `egui` + `egui_software_backend`（CPU 软件渲染，单进程，不依赖 WebView / GPU 驱动）
- **Markdown**：`pulldown-cmark` + `egui_commonmark`，内置多语言轻量代码高亮（沿用原 highlight.js 配色）
- **产物**：单个可执行文件约 6.5 MB（Release）

## 功能

| 功能 | 说明 |
| --- | --- |
| 打开文件夹 | 系统目录选择框（rfd）；记住上次打开的文件夹（`settings.json`） |
| 关闭文件夹 | 左侧栏顶部「关闭文件夹」卸载当前文件夹：文件列表回到「尚未打开文件夹」、清空阅读区、清除记忆的 `lastFolder`（不删除磁盘文件） |
| 浏览文档 | 递归扫描 `.md` / `.markdown`，跳过隐藏目录、`node_modules` 与符号链接；左侧按目录层级折叠展示（目录优先、忽略大小写排序），选中行高亮 |
| 渲染阅读 | 标题、列表、表格、引用、代码高亮；不执行文档内嵌原始 HTML；本地相对路径图片（PNG/BMP）可显示；站内 `.md` 链接可直接跳转；外部链接用系统浏览器打开 |
| 关闭文档 | 阅读区顶部路径右侧「关闭」按钮清空当前文档与选中高亮，回到空状态提示（不影响文件树与笔记） |
| 拖入导入 | 从资源管理器等窗口外拖入 `.md` / `.markdown` 文件，或包含 Markdown 的文件夹：**已打开文件夹**时按光标松手位置选目标（目录标题 → 该目录、文件行 → 所在目录、空白处 → 根目录，树外松手忽略）；**未打开文件夹**时可拖到窗口任意位置，复制到应用数据目录下的默认文档库 `library/` 并自动打开（设为当前文件夹、阅读第一个导入文档）。两种模式都复制并保留源文件；文件夹递归复制其中的 Markdown 并保留子目录（跳过非 Markdown、隐藏目录、`node_modules`、符号链接与无 Markdown 的文件夹），以文件夹名放入目标目录。同名文件自动重命名为 `name (1).md`，同名文件夹整体重命名为 `name (1)`；拖动时显示 OneNote 风格跟随卡片与目标高亮（目标目录强调色 + 下划线、根目录/默认文档库描边、无效目标提示） |
| 随手笔记 | 右侧笔记栏：新建 / 编辑 / 预览 / 删除；600ms 防抖自动保存，`Ctrl+S`（macOS 为 `Cmd+S`）立即保存，关闭窗口前落盘；笔记以独立 `.md` 存于本机应用数据目录 |
| 主题 | 默认跟随系统浅色/深色，可手动切换并记住偏好；代码高亮配色随主题变化 |
| 笔记栏宽度 | 拖动笔记栏左边界缩放（悬停变 `↔` 光标并高亮），范围 220–520 px，窗口变窄时自动夹紧保证阅读区空间；全局记住一个宽度，重启恢复 |
| 面板显隐 | 顶栏「文档」「笔记」按钮一键隐藏 / 展开对应面板；隐藏后完全不占位；显隐状态重启后保持 |

笔记保存位置：

| 平台 | 目录 |
| --- | --- |
| Windows | `%APPDATA%\com.myviewer.app\notes\` |
| macOS | `~/Library/Application Support/com.myviewer.app/notes/` |
| Linux | `~/.local/share/com.myviewer.app/notes/` |

应用数据目录（上述 `notes/` 的上一级）下的 `settings.json` 保存主题偏好、上次打开的文件夹、笔记栏宽度与面板显隐状态（`notesWidth` / `showFiles` / `showNotes`）；旧版设置缺少新字段时按默认值处理。点「关闭文件夹」会清空 `lastFolder`，重启后保持未打开文件夹状态。未打开文件夹时拖入的文档（或文件夹内的 Markdown）复制到应用数据目录下的 `library/`（默认文档库），随后把该库作为当前文件夹打开并写入 `lastFolder`。

## 资源占用（Windows 11 实测）

| 状态 | 工作集 | 私有提交 | 任务管理器「内存」 |
| --- | --- | --- | --- |
| 仅启动（空配置） | 27.0 MB | 15.6 MB | 14.7 MB |
| 打开文件夹（列表） | 27.2 MB | 15.8 MB | 14.9 MB |
| 阅读文档（含图片、代码高亮） | 36.7 MB | 24.5 MB | 23.7 MB |
| 阅读 + 笔记编辑 | 40.9 MB | 26.8 MB | 25.9 MB |

对比旧版 Tauri（WebView2，7 个进程合计）：工作集 320 MB、私有提交 179 MB、任务管理器「内存」75 MB。

- 工作集：约 7.8–11.9 倍下降；私有提交：约 6.7–11.5 倍下降；任务管理器「内存」（私有工作集）：约 2.9–5.1 倍下降。
- 空闲与浏览列表状态在工作集、私有提交两项上达到约 10 倍；阅读文档并编辑笔记时需加载文档、图片缓存与中文字体，按提交计约 6.7 倍，按任务管理器「内存」计约 2.9 倍。
- 指标差异：任务管理器「内存」列是私有工作集（已排除共享/可回收部分），总工作集包含共享的系统 DLL。纯 CPU 渲染仍要映射系统图形 DLL，这部分在 20–30 MB 量级，不会随技术栈消失。

## 开发

前置条件：Rust stable（本 crate 为 edition 2021；依赖要求 Rust 1.92+；Windows 需 MSVC 工具链）。不依赖 Node.js / WebView。

```bash
cd native
cargo run --release        # 运行
cargo build --release      # 构建 → native/target/release/myviewer(.exe)
cargo test --workspace     # 单元测试（扫描 / 笔记读写 / 路径与图片边界 / 高亮器 / 保存与撤销 / 布局、面板显隐、笔记栏拖动 / 文件树、关闭文档与关闭文件夹 / 拖入导入（文件与文件夹）复制、自动重命名与目标判定）
```

> 国内网络：`native/.cargo/config.toml` 已配置 rsproxy 稀疏索引。首次编译约需数分钟。

## 目录结构（原生版，`native/`）

```
native/
├─ Cargo.toml
├─ assets/                     字体子集（SIL OFL 1.1，见 fonts/OFL.txt）与窗口图标 icon.png
├─ src/
│  ├─ main.rs                  窗口创建、字体与图标加载、启动软件渲染后端
│  ├─ app.rs                   界面与状态（分级文件树 / 拖入预览 / 阅读区 / 笔记栏 / 弹窗 / 提示）
│  ├─ core.rs                  文件扫描、拖入导入复制、设置与笔记读写、链接/图片路径解析、系统主题读取（含单元测试）
│  ├─ image_loader.rs          受限的 file:// 图片加载器（仅允许当前文件夹与笔记目录内的本地图片）
│  └─ theme.rs                 浅色 / 深色主题样式
└─ vendor/egui_commonmark_backend/   打过补丁的 egui_commonmark_backend 0.23.0（MIT / Apache-2.0）
   └─ src/
      ├─ highlight.rs          轻量代码高亮器（替代 egui_extras 仅支持 5 种语言的实现）
      ├─ misc.rs               补丁：高亮入口改调 highlight.rs；本地/相对图片 URI 去掉 ?/# 后缀
      └─ lib.rs                补丁：注册 highlight 模块
```

### 代码高亮说明

`egui_extras` 自带的语法高亮只支持 Rust / C / C++ / Python / TOML。`native/vendor/egui_commonmark_backend` 用自有词法器替换了它，支持：
Rust、JavaScript / TypeScript、JSON、Bash / Shell、Python、C / C++、Go、Java、C#、Kotlin、Swift、PHP、Ruby、Lua、SQL、HTML / XML、CSS、YAML、TOML、Diff、Markdown、Dockerfile。
它是逐 token 的轻量高亮，不追求编译器级正确；未知语言按纯文本显示。vendor 补丁同时修复了 HTML 词法器遇到 `@` 字符时死循环的问题。

### 已知限制

- 界面使用单一 Regular 字重的子集字体（约 1.9 MB），标题与加粗只通过字号和颜色区分，没有真正的粗体字形。
- 字体覆盖 GB2312 常用汉字 + ASCII + 常用标点符号，子集外的生僻字会缺字。
- 图片仅启用 PNG（依赖附带启用的 BMP）解码；JPG / GIF / WebP / SVG、远程图片与 `data:` 图片不显示。
- 内嵌原始 HTML 不会渲染也不会执行（与旧版一致）。
- 外部拖入接收 `.md` / `.markdown` 普通文件与包含 Markdown 的文件夹：文件夹只递归复制 Markdown（保留子目录；忽略非 Markdown、隐藏目录、`node_modules` 与符号链接），不含 Markdown 的文件夹跳过；全部为不支持项时只提示跳过，不打开文件夹。
- 已打开文件夹时拖入目标按当前展开的文件树行判定（文件行归入其所在目录、空白处归入根目录，左侧「文档」栏隐藏或树外松手无效）；折叠目录可拖到其标题行，不自动展开。拖入文件夹时先按原文件夹名在目标目录下建立子目录，再把其中 Markdown 按原相对结构复制进去。未打开文件夹时拖入统一进入默认文档库根目录（不区分光标位置，窗口内任意位置有效）；默认文档库位于应用数据目录下 `library/`，尚未提供选择其它默认位置的设置。
- 同名冲突自动重命名：文件按 `name (1).md` 递增，文件夹整体按 `name (1)` 递增（不与已有同名目录合并），不提供覆盖确认。
- 外部拖入的光标定位在 Windows 通过 `GetCursorPos` + 窗口标题 `MyViewer` 换算为窗口内坐标；macOS / Linux 回退到 egui 指针位置，未做真实拖放验证。
- 输入法（IME）与剪贴板走 winit 标准事件，尚未在各平台逐一人工验证。
- 旧版 Tauri 实现未纳入本仓库（仅保留在本地开发目录作行为参照），当前仓库只包含原生版 `native/` 与文档。

## 安全说明

- 文档内嵌原始 HTML 不会执行。
- 笔记 ID 仅允许 `[A-Za-z0-9_-]+.md`，杜绝路径穿越。
- 阅读区与笔记预览的本地图片统一经受限的 `file://` 加载器读取：解析为规范路径后必须位于当前打开的文件夹或笔记目录内，`../` 越界、符号链接逃逸、`file://` 指向目录外均被拒绝；不加载远程图片与 `data:` 图片。
