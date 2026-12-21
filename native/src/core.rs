//! 与界面无关的核心逻辑：文档扫描、笔记存储、设置持久化、链接解析。

use egui_commonmark_backend::pulldown::parser_options;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const UNTITLED: &str = "无标题笔记";
const APP_ID: &str = "com.myviewer.app";

/// 笔记绑定索引：笔记 ID → 打开文档的规范化绝对路径（文档 key）。
pub type NoteBindings = std::collections::BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteMeta {
    pub id: String,
    pub title: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// "light" | "dark"；缺省时跟随系统
    pub theme: Option<String>,
    /// 旧版单文件夹字段，仅用于迁移到 `open_folders`，不再写回
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_folder: Option<String>,
    /// 同时打开的文件夹列表（按打开顺序）
    pub open_folders: Vec<String>,
    /// 左侧文件树中已关闭（隐藏）的文件/文件夹：根文件夹路径 → 相对路径列表
    pub closed_items: BTreeMap<String, Vec<String>>,
    /// 笔记栏宽度（逻辑像素）；缺省时用默认宽度，加载时按窗口可用空间夹紧
    pub notes_width: Option<f32>,
    pub show_files: bool,
    pub show_notes: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: None,
            last_folder: None,
            open_folders: Vec::new(),
            closed_items: BTreeMap::new(),
            notes_width: None,
            show_files: true,
            show_notes: true,
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn modified_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------- 应用数据目录 ----------

/// 与 Tauri 版保持一致的跨平台应用数据目录：
/// Windows `%APPDATA%\com.myviewer.app`，macOS `~/Library/Application Support/com.myviewer.app`，
/// Linux `$XDG_DATA_HOME/com.myviewer.app` 或 `~/.local/share/com.myviewer.app`。
pub fn data_dir() -> Result<PathBuf, String> {
    let base = if cfg!(target_os = "windows") {
        let appdata = std::env::var_os("APPDATA").ok_or("无法定位应用数据目录：缺少 APPDATA 环境变量")?;
        PathBuf::from(appdata)
    } else if cfg!(target_os = "macos") {
        let home = std::env::var_os("HOME").ok_or("无法定位应用数据目录：缺少 HOME 环境变量")?;
        PathBuf::from(home).join("Library/Application Support")
    } else {
        match std::env::var_os("XDG_DATA_HOME") {
            Some(dir) => PathBuf::from(dir),
            None => {
                let home = std::env::var_os("HOME").ok_or("无法定位应用数据目录：缺少 HOME 环境变量")?;
                PathBuf::from(home).join(".local/share")
            }
        }
    };
    Ok(base.join(APP_ID))
}

pub fn notes_dir() -> Result<PathBuf, String> {
    let dir = data_dir()?.join("notes");
    fs::create_dir_all(&dir).map_err(|e| format!("创建笔记目录失败：{e}"))?;
    Ok(dir)
}

/// 默认文档库路径（不创建目录）。
pub fn default_library_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("library"))
}

/// 未打开文件夹时拖入文档的默认存放目录（应用数据目录下 `library/`）。
pub fn library_dir() -> Result<PathBuf, String> {
    let dir = default_library_path()?;
    fs::create_dir_all(&dir).map_err(|e| format!("创建默认文档库失败：{e}"))?;
    Ok(dir)
}

fn settings_file() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("settings.json"))
}

pub fn load_settings() -> Settings {
    settings_file()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_settings(settings: &Settings) -> Result<(), String> {
    let path = settings_file()?;
    write_settings(&path, settings)
}

fn write_settings(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建设置目录失败：{e}"))?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(|e| format!("序列化设置失败：{e}"))?;
    fs::write(path, text).map_err(|e| format!("保存设置失败：{e}"))
}

// ---------- 系统主题 ----------

/// 未显式保存主题时，读取当前系统的深色模式偏好作为默认值；无法判断时返回 None。
#[cfg(target_os = "windows")]
pub fn system_dark_mode() -> Option<bool> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    let key = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            KEY_READ,
        )
        .ok()?;
    let light_theme: u32 = key.get_value("AppsUseLightTheme").ok()?;
    Some(light_theme == 0)
}

#[cfg(target_os = "macos")]
pub fn system_dark_mode() -> Option<bool> {
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleInterfaceStyle"])
        .output()
        .ok()?;
    if !out.status.success() {
        // 键不存在即浅色
        return Some(false);
    }
    Some(
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .eq_ignore_ascii_case("dark"),
    )
}

#[cfg(target_os = "linux")]
pub fn system_dark_mode() -> Option<bool> {
    if let Some(theme) = std::env::var_os("GTK_THEME") {
        if theme.to_string_lossy().to_ascii_lowercase().contains("dark") {
            return Some(true);
        }
    }
    let out = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).contains("prefer-dark"))
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn system_dark_mode() -> Option<bool> {
    None
}

// ---------- Markdown 文档 ----------

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown"))
        .unwrap_or(false)
}

/// 递归扫描 `root` 下的 Markdown 文件，返回以 `/` 分隔的相对路径（已排序）。
/// 跳过隐藏目录、`node_modules` 与符号链接；无权限读取的子目录会被忽略。
pub fn scan_markdown(root: &Path) -> std::io::Result<Vec<String>> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if file_type.is_dir() {
                if name.starts_with('.') || name == "node_modules" {
                    continue;
                }
                let _ = walk(root, &entry.path(), out);
            } else if file_type.is_file() && is_markdown(&entry.path()) {
                let rel = entry
                    .path()
                    .strip_prefix(root)
                    .map(|p| {
                        p.components()
                            .map(|c| c.as_os_str().to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .unwrap_or_default();
                if !rel.is_empty() {
                    out.push(rel);
                }
            }
        }
        Ok(())
    }

    let mut out = Vec::new();
    walk(root, root, &mut out)?;
    out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    Ok(out)
}

pub fn read_markdown(path: &Path) -> Result<String, String> {
    if !is_markdown(path) {
        return Err("只能打开 Markdown 文件（.md / .markdown）".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("读取文件失败：{e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

// ---------- 导入拖入的文件 ----------

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    /// 导入后的相对路径（`/` 分隔）。
    pub imported: Vec<String>,
    pub renamed: usize,
    pub skipped_unsupported: usize,
    pub skipped_same: usize,
    pub failed: usize,
}

fn validate_dest_dir(dest_rel_dir: &str) -> Result<PathBuf, String> {
    let mut clean = PathBuf::new();
    if dest_rel_dir.is_empty() {
        return Ok(clean);
    }
    for component in Path::new(dest_rel_dir).components() {
        match component {
            std::path::Component::Normal(part) => clean.push(part),
            _ => return Err("非法的目标目录".into()),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("非法的目标目录".into());
    }
    Ok(clean)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn join_rel(prefix: &str, rel: &str) -> String {
    if prefix.is_empty() {
        rel.to_string()
    } else {
        format!("{prefix}/{rel}")
    }
}

fn import_directory(
    source: &Path,
    dest_dir: &Path,
    normalized_rel_dir: &str,
    summary: &mut ImportSummary,
) {
    let Some(dir_name) = source.file_name() else {
        summary.skipped_unsupported += 1;
        return;
    };
    let dir_label = dir_name.to_string_lossy();
    if dir_label.starts_with('.') || dir_label == "node_modules" {
        summary.skipped_unsupported += 1;
        return;
    }
    let files = match scan_markdown(source) {
        Ok(files) if !files.is_empty() => files,
        _ => {
            summary.skipped_unsupported += 1;
            return;
        }
    };
    let mut dest_name = dir_name.to_os_string();
    let mut dest_path = dest_dir.join(&dest_name);
    if dest_path.exists() && same_file(source, &dest_path) {
        summary.skipped_same += 1;
        return;
    }
    if dest_path.exists() {
        let mut n = 1u32;
        loop {
            let mut candidate = dir_name.to_os_string();
            candidate.push(format!(" ({n})"));
            let candidate_path = dest_dir.join(&candidate);
            if !candidate_path.exists() {
                dest_name = candidate;
                dest_path = candidate_path;
                break;
            }
            n += 1;
        }
        summary.renamed += 1;
    }
    let folder_rel = join_rel(normalized_rel_dir, &dest_name.to_string_lossy());
    let mut copied = 0usize;
    for rel in files {
        let dest_file = dest_path.join(&rel);
        let created = dest_file
            .parent()
            .map(fs::create_dir_all)
            .unwrap_or(Ok(()));
        match created.and_then(|_| fs::copy(source.join(&rel), &dest_file)) {
            Ok(_) => {
                copied += 1;
                summary.imported.push(join_rel(&folder_rel, &rel));
            }
            Err(_) => summary.failed += 1,
        }
    }
    if copied == 0 {
        let _ = fs::remove_dir_all(&dest_path);
    }
}

/// 把外部拖入的 Markdown 文件或包含 Markdown 的文件夹复制到 `root` 下的 `dest_rel_dir`
/// （空串表示根目录）。
/// 文件：非 Markdown 跳过；同名文件自动重命名为 `name (1).md`、`name (2).md`…；
/// 源文件已在目标目录（同一文件）时跳过。
/// 文件夹：递归复制其中的 `.md` / `.markdown` 并保留子目录（跳过非 Markdown、隐藏目录、
/// `node_modules` 与符号链接），以文件夹名放入目标目录；同名文件夹自动重命名为 `name (1)`…；
/// 不含 Markdown 的文件夹跳过。
pub fn import_markdown_files(
    root: &Path,
    dest_rel_dir: &str,
    sources: &[PathBuf],
) -> Result<ImportSummary, String> {
    let rel_dir = validate_dest_dir(dest_rel_dir)?;
    let dest_dir = root.join(&rel_dir);
    if !dest_dir.is_dir() {
        return Err("目标文件夹不存在".into());
    }
    let normalized_rel_dir = rel_dir
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    let mut summary = ImportSummary::default();
    for source in sources {
        if source.is_dir() {
            import_directory(source, &dest_dir, &normalized_rel_dir, &mut summary);
            continue;
        }
        if !source.is_file() || !is_markdown(source) {
            summary.skipped_unsupported += 1;
            continue;
        }
        let Some(file_name) = source.file_name() else {
            summary.skipped_unsupported += 1;
            continue;
        };
        let mut dest_name = file_name.to_os_string();
        let mut dest_path = dest_dir.join(&dest_name);
        if dest_path.exists() && same_file(source, &dest_path) {
            summary.skipped_same += 1;
            continue;
        }
        if dest_path.exists() {
            let stem = source.file_stem().unwrap_or(file_name);
            let ext = source.extension().and_then(|e| e.to_str());
            let mut n = 1u32;
            loop {
                let mut candidate = stem.to_os_string();
                candidate.push(format!(" ({n})"));
                if let Some(ext) = ext {
                    candidate.push(".");
                    candidate.push(ext);
                }
                let candidate_path = dest_dir.join(&candidate);
                if !candidate_path.exists() {
                    dest_name = candidate;
                    dest_path = candidate_path;
                    break;
                }
                n += 1;
            }
            summary.renamed += 1;
        }
        match fs::copy(source, &dest_path) {
            Ok(_) => {
                summary
                    .imported
                    .push(join_rel(&normalized_rel_dir, &dest_name.to_string_lossy()));
            }
            Err(_) => summary.failed += 1,
        }
    }
    Ok(summary)
}

// ---------- 链接与图片路径 ----------

/// 提取 Markdown 中所有链接目标（去重、保持出现顺序），用于注册 egui_commonmark 的 link hook。
pub fn extract_links(markdown: &str) -> Vec<String> {
    use pulldown_cmark::{Event, Parser, Tag};
    let mut out: Vec<String> = Vec::new();
    for event in Parser::new_ext(markdown, parser_options()) {
        if let Event::Start(Tag::Link { dest_url, .. }) = event {
            let url = dest_url.into_string();
            if !url.is_empty() && !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

pub fn is_external_link(href: &str) -> bool {
    let lower = href.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

/// 是否带有 URL scheme（如 `javascript:`、`file:`）或以 `//` 开头。
pub fn has_scheme(href: &str) -> bool {
    if href.starts_with("//") {
        return true;
    }
    let mut chars = href.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
            return false;
        }
    }
    false
}

/// 归一化相对路径；若 `..` 超出根目录则返回 None。
pub fn normalize_relative(path: &str) -> Option<String> {
    let replaced = path.replace('\\', "/");
    let mut out: Vec<&str> = Vec::new();
    for part in replaced.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            out.pop()?;
        } else {
            out.push(part);
        }
    }
    Some(out.join("/"))
}

pub fn percent_decode(s: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// 把文档内的相对链接解析为相对文件夹根目录的路径；非 `.md` / 外链 / 锚点返回 None。
pub fn resolve_doc_link(doc_rel: &str, href: &str) -> Option<String> {
    if href.starts_with('#') || has_scheme(href) {
        return None;
    }
    let raw = href.split(['#', '?']).next().unwrap_or("");
    if raw.is_empty() || !is_markdown(Path::new(raw)) {
        return None;
    }
    let decoded = percent_decode(raw);
    if decoded.starts_with('/') {
        return normalize_relative(&decoded);
    }
    let doc_dir = match doc_rel.rfind('/') {
        Some(i) => &doc_rel[..i],
        None => "",
    };
    if doc_dir.is_empty() {
        normalize_relative(&decoded)
    } else {
        normalize_relative(&format!("{doc_dir}/{decoded}"))
    }
}

/// 对 URI 路径做百分号编码（保留字母数字与 `/ : - _ . ~`）。
fn percent_encode_uri_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 把本地目录转成 percent-encoded 的 `file://` URI 前缀（以 `/` 结尾）。
/// Windows 盘符 → `file:///D:/.../`；UNC `\\server\share` → `file://server/share/.../`；Unix → `file:///.../`。
pub fn path_to_file_uri(dir: &Path) -> String {
    let s = dir.to_string_lossy().replace('\\', "/");
    let encoded = percent_encode_uri_path(&s);
    let trimmed = encoded.trim_end_matches('/');
    if let Some(unc) = trimmed.strip_prefix("//") {
        format!("file://{unc}/")
    } else if trimmed.starts_with('/') {
        format!("file://{trimmed}/")
    } else if trimmed.is_empty() {
        "file:///".to_string()
    } else {
        format!("file:///{trimmed}/")
    }
}

/// 把 `file://` URI 解析为本地路径（去掉 `?`/`#` 后缀并做百分号解码）。
/// 仅接受绝对路径或 Windows UNC；其他形态返回 None。
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let uri = uri.split(['?', '#']).next().unwrap_or("");
    let rest = uri.strip_prefix("file://")?;
    let rest = percent_decode(rest);
    if cfg!(target_os = "windows") {
        let rest = rest.trim_start_matches('/');
        let bytes = rest.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'/'
        {
            return Some(PathBuf::from(rest));
        }
        let mut parts = rest.split('/');
        let (Some(server), Some(share)) = (parts.next(), parts.next()) else {
            return None;
        };
        if server.is_empty() || share.is_empty() {
            return None;
        }
        Some(PathBuf::from(format!("//{rest}")))
    } else {
        rest.starts_with('/').then(|| PathBuf::from(rest))
    }
}

/// 解析并校验 `file://` 图片 URI：必须是真实存在的普通文件，且规范化后位于 `roots` 任一目录内。
/// 规范化会解析 `..` 与符号链接，因此越界路径与逃逸链接都会被拒绝。
pub fn resolve_local_image(uri: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let path = file_uri_to_path(uri).ok_or("不支持的图片地址")?;
    let canonical = fs::canonicalize(&path).map_err(|e| format!("读取图片失败：{e}"))?;
    if !canonical.is_file() {
        return Err("图片不是普通文件".into());
    }
    let allowed = roots
        .iter()
        .filter_map(|root| fs::canonicalize(root).ok())
        .any(|root| canonical.starts_with(root));
    if !allowed {
        return Err("图片路径超出允许的目录".into());
    }
    Ok(canonical)
}

/// 文档内相对图片（如 `../images/a.png`）以文档所在目录为基准，
/// 因此把它作为 egui_commonmark 的隐式 URI 前缀即可让相对路径自然生效。
pub fn doc_image_scheme(folder: &Path, doc_rel: &str) -> String {
    let dir = match Path::new(doc_rel).parent() {
        Some(p) if !p.as_os_str().is_empty() => folder.join(p),
        _ => folder.to_path_buf(),
    };
    path_to_file_uri(&dir)
}

// ---------- 笔记 ----------

pub fn note_bindings_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("note_bindings.json"))
}

/// 读取绑定索引；文件缺失、损坏或含非法条目时忽略对应内容，不影响笔记本身。
pub fn load_note_bindings(path: &Path) -> NoteBindings {
    let Ok(text) = fs::read_to_string(path) else {
        return NoteBindings::new();
    };
    let Ok(raw) = serde_json::from_str::<NoteBindings>(&text) else {
        return NoteBindings::new();
    };
    raw.into_iter()
        .filter(|(id, doc)| valid_note_id(id) && !doc.is_empty())
        .collect()
}

/// 原子保存绑定索引（先写同目录临时文件再 rename）。
pub fn save_note_bindings(path: &Path, bindings: &NoteBindings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建绑定索引目录失败：{e}"))?;
    }
    let text = serde_json::to_string_pretty(bindings)
        .map_err(|e| format!("序列化笔记绑定失败：{e}"))?;
    let tmp = path.with_file_name(format!(
        ".note_bindings.{}.{}.tmp",
        std::process::id(),
        now_ms()
    ));
    if let Err(e) = fs::write(&tmp, text) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("保存笔记绑定失败：{e}"));
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("保存笔记绑定失败：{e}"));
    }
    Ok(())
}

/// 打开文档的稳定标识：规范化绝对路径，分隔符统一为 `/` 并去掉 Windows verbatim 前缀。
pub fn doc_key(folder: &Path, rel: &str) -> String {
    let full = folder.join(rel);
    let path = fs::canonicalize(&full).unwrap_or(full);
    let text = path.to_string_lossy().replace('\\', "/");
    if let Some(rest) = text.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else if let Some(rest) = text.strip_prefix("//?/") {
        rest.to_string()
    } else {
        text
    }
}

pub fn note_title(content: &str) -> String {
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // 只有 `#` 号的行不算标题，继续找下一行
        let title = line.trim_start_matches('#').trim();
        if title.is_empty() {
            continue;
        }
        return title.chars().take(80).collect();
    }
    UNTITLED.to_string()
}

pub fn valid_note_id(id: &str) -> bool {
    let Some(stem) = id.strip_suffix(".md") else {
        return false;
    };
    !stem.is_empty()
        && stem.len() <= 64
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn sort_notes(notes: &mut [NoteMeta]) {
    notes.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| b.id.cmp(&a.id)));
}

pub fn list_notes_in(dir: &Path) -> std::io::Result<Vec<NoteMeta>> {
    let mut notes = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(id) = file_name.to_str() else { continue };
        if !valid_note_id(id) {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        let content = String::from_utf8_lossy(&bytes);
        let updated_at = entry.metadata().map(|m| modified_ms(&m)).unwrap_or(0);
        notes.push(NoteMeta {
            id: id.to_string(),
            title: note_title(&content),
            updated_at,
        });
    }
    sort_notes(&mut notes);
    Ok(notes)
}

pub fn read_note_in(dir: &Path, id: &str) -> Result<String, String> {
    if !valid_note_id(id) {
        return Err("非法的笔记 ID".into());
    }
    let bytes = fs::read(dir.join(id)).map_err(|e| format!("读取笔记失败：{e}"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn create_note_in(dir: &Path) -> Result<NoteMeta, String> {
    let stamp = now_ms();
    for attempt in 0..1000u32 {
        let id = if attempt == 0 {
            format!("note-{stamp}.md")
        } else {
            format!("note-{stamp}-{attempt}.md")
        };
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(&id))
        {
            Ok(_) => {
                return Ok(NoteMeta {
                    id,
                    title: UNTITLED.to_string(),
                    updated_at: now_ms(),
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("新建笔记失败：{e}")),
        }
    }
    Err("新建笔记失败：无法生成唯一文件名".into())
}

pub fn save_note_in(dir: &Path, id: &str, content: &str) -> Result<NoteMeta, String> {
    if !valid_note_id(id) {
        return Err("非法的笔记 ID".into());
    }
    let path = dir.join(id);
    if !path.is_file() {
        return Err("笔记不存在".into());
    }
    // 先写同目录临时文件再原子替换，避免写入中断留下半截笔记
    let tmp = dir.join(format!(".{id}.{}.{}.tmp", std::process::id(), now_ms()));
    if let Err(e) = fs::write(&tmp, content) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("保存笔记失败：{e}"));
    }
    if let Err(e) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("保存笔记失败：{e}"));
    }
    let updated_at = fs::metadata(&path)
        .map(|m| modified_ms(&m))
        .unwrap_or_else(|_| now_ms());
    Ok(NoteMeta {
        id: id.to_string(),
        title: note_title(content),
        updated_at,
    })
}

pub fn delete_note_in(dir: &Path, id: &str) -> Result<(), String> {
    if !valid_note_id(id) {
        return Err("非法的笔记 ID".into());
    }
    fs::remove_file(dir.join(id)).map_err(|e| format!("删除笔记失败：{e}"))
}

// ---------- 时间显示 ----------

/// 笔记列表的相对时间显示（对应 Tauri 版的 formatTime）。
pub fn format_time(updated_ms: u64, now_ms: u64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    if updated_ms == 0 {
        return String::new();
    }
    let diff = now_ms.saturating_sub(updated_ms);
    if updated_ms <= now_ms && diff < 60_000 {
        return "刚刚".into();
    }
    if updated_ms <= now_ms && diff < 3_600_000 {
        return format!("{} 分钟前", diff / 60_000);
    }
    let (Some(t), Some(n)) = (
        Local.timestamp_millis_opt(updated_ms.min(i64::MAX as u64) as i64).single(),
        Local.timestamp_millis_opt(now_ms.min(i64::MAX as u64) as i64).single(),
    ) else {
        return String::new();
    };
    if t.date_naive() == n.date_naive() {
        format!("今天 {}", t.format("%H:%M"))
    } else if t.year() == n.year() {
        format!("{}-{} {}", t.month(), t.day(), t.format("%H:%M"))
    } else {
        format!("{}-{}-{}", t.year(), t.month(), t.day())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_lists_markdown_recursively_and_skips_noise() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for rel in [
            "a.md",
            "b.txt",
            "c.markdown",
            "sub/d.md",
            "sub/deep/e.MD",
            ".git/x.md",
            "node_modules/pkg/y.md",
            "sub/.hidden/z.md",
        ] {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "# t").unwrap();
        }
        let files = scan_markdown(root).unwrap();
        assert_eq!(
            files,
            vec!["a.md", "c.markdown", "sub/d.md", "sub/deep/e.MD"]
        );
    }

    #[test]
    fn import_markdown_files_copies_and_auto_renames() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("docs");
        let src_dir = tmp.path().join("src");
        fs::create_dir_all(root.join("guide/advanced")).unwrap();
        fs::create_dir_all(&src_dir).unwrap();
        let src = src_dir.join("note.md");
        fs::write(&src, "# one").unwrap();
        let png = src_dir.join("pic.png");
        fs::write(&png, "png").unwrap();
        let folder = src_dir.join("folder");
        fs::create_dir(&folder).unwrap();

        let first =
            import_markdown_files(&root, "guide/advanced", &[src.clone(), png, folder]).unwrap();
        assert_eq!(first.imported, vec!["guide/advanced/note.md"]);
        assert_eq!(first.renamed, 0);
        assert_eq!(first.skipped_unsupported, 2);
        assert_eq!(
            fs::read_to_string(root.join("guide/advanced/note.md")).unwrap(),
            "# one"
        );

        let second = import_markdown_files(&root, "guide/advanced", &[src.clone()]).unwrap();
        assert_eq!(second.imported, vec!["guide/advanced/note (1).md"]);
        assert_eq!(second.renamed, 1);

        let third = import_markdown_files(&root, "guide/advanced", &[src.clone()]).unwrap();
        assert_eq!(third.imported, vec!["guide/advanced/note (2).md"]);
        assert_eq!(third.renamed, 1);

        let same = import_markdown_files(
            &root,
            "guide/advanced",
            &[root.join("guide/advanced/note.md")],
        )
        .unwrap();
        assert!(same.imported.is_empty());
        assert_eq!(same.skipped_same, 1);

        let root_copy = import_markdown_files(&root, "", &[src]).unwrap();
        assert_eq!(root_copy.imported, vec!["note.md"]);
        assert_eq!(fs::read_to_string(root.join("note.md")).unwrap(), "# one");
    }

    #[test]
    fn import_markdown_folder_preserves_structure_and_auto_renames() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("docs");
        let src = tmp.path().join("course");
        fs::create_dir_all(root.join("guide")).unwrap();
        fs::create_dir_all(src.join("week1/deep")).unwrap();
        fs::create_dir_all(src.join(".git")).unwrap();
        fs::create_dir_all(src.join("node_modules/pkg")).unwrap();
        fs::write(src.join("intro.md"), "# intro").unwrap();
        fs::write(src.join("week1/notes.markdown"), "# notes").unwrap();
        fs::write(src.join("week1/deep/x.md"), "# deep").unwrap();
        fs::write(src.join("week1/pic.png"), "png").unwrap();
        fs::write(src.join(".git/hidden.md"), "# hidden").unwrap();
        fs::write(src.join("node_modules/pkg/readme.md"), "# dep").unwrap();

        let first = import_markdown_files(&root, "guide", &[src.clone()]).unwrap();
        assert_eq!(
            first.imported,
            vec![
                "guide/course/intro.md",
                "guide/course/week1/deep/x.md",
                "guide/course/week1/notes.markdown",
            ]
        );
        assert_eq!(first.renamed, 0);
        assert_eq!(first.skipped_unsupported, 0);
        assert_eq!(
            fs::read_to_string(root.join("guide/course/week1/notes.markdown")).unwrap(),
            "# notes"
        );
        assert!(!root.join("guide/course/week1/pic.png").exists());
        assert!(!root.join("guide/course/.git").exists());
        assert!(!root.join("guide/course/node_modules").exists());

        // 同名文件夹整体重命名为 `course (1)`，不混合已有目录内容
        let second = import_markdown_files(&root, "guide", &[src.clone()]).unwrap();
        assert_eq!(
            second.imported,
            vec![
                "guide/course (1)/intro.md",
                "guide/course (1)/week1/deep/x.md",
                "guide/course (1)/week1/notes.markdown",
            ]
        );
        assert_eq!(second.renamed, 1);

        // 拖入工作区内同一文件夹：跳过
        let same =
            import_markdown_files(&root, "guide", &[root.join("guide/course")]).unwrap();
        assert!(same.imported.is_empty());
        assert_eq!(same.skipped_same, 1);

        // 不含 Markdown 的文件夹、隐藏文件夹跳过，且不创建空目录
        let assets = tmp.path().join("assets");
        fs::create_dir_all(assets.join("nested")).unwrap();
        fs::write(assets.join("nested/pic.png"), "png").unwrap();
        let hidden = tmp.path().join(".secret");
        fs::create_dir_all(&hidden).unwrap();
        fs::write(hidden.join("a.md"), "# a").unwrap();
        let none = import_markdown_files(&root, "", &[assets, hidden]).unwrap();
        assert!(none.imported.is_empty());
        assert_eq!(none.skipped_unsupported, 2);
        assert!(!root.join("assets").exists());
        assert!(!root.join(".secret").exists());
    }

    #[test]
    fn import_markdown_files_rejects_bad_target_and_missing_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("x.md");
        fs::write(&src, "x").unwrap();
        assert!(import_markdown_files(tmp.path(), "../escape", &[src.clone()]).is_err());
        assert!(import_markdown_files(tmp.path(), "missing", &[src]).is_err());
    }

    #[test]
    fn read_markdown_rejects_non_markdown_and_strips_bom() {
        let tmp = tempfile::tempdir().unwrap();
        let md = tmp.path().join("doc.md");
        fs::write(&md, b"\xEF\xBB\xBF# Title\nbody").unwrap();
        assert_eq!(read_markdown(&md).unwrap(), "# Title\nbody");

        let txt = tmp.path().join("note.txt");
        fs::write(&txt, "hello").unwrap();
        assert!(read_markdown(&txt).is_err());
    }

    #[test]
    fn note_bindings_roundtrip_and_filter_invalid_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("note_bindings.json");
        assert!(load_note_bindings(&path).is_empty());

        let mut bindings = NoteBindings::new();
        bindings.insert("note-1.md".into(), "D:/docs/a.md".into());
        bindings.insert("note-2.md".into(), "D:/docs/b.md".into());
        save_note_bindings(&path, &bindings).unwrap();
        assert_eq!(load_note_bindings(&path), bindings);
        let leftovers: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());

        fs::write(
            &path,
            r#"{"note-2.md":"D:/b.md","../bad.md":"D:/c.md","note-3.md":""}"#,
        )
        .unwrap();
        let loaded = load_note_bindings(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded.get("note-2.md").map(String::as_str), Some("D:/b.md"));

        fs::write(&path, "not json").unwrap();
        assert!(load_note_bindings(&path).is_empty());
    }

    #[test]
    fn doc_key_is_canonical_absolute_and_normalized() {
        let tmp = tempfile::tempdir().unwrap();
        let doc = tmp.path().join("guide").join("reading.md");
        fs::create_dir_all(doc.parent().unwrap()).unwrap();
        fs::write(&doc, "# t").unwrap();
        let key = doc_key(tmp.path(), "guide/reading.md");
        assert!(!key.contains('\\'));
        assert!(!key.starts_with("//?/"));
        assert!(key.ends_with("/guide/reading.md"));
        assert_eq!(
            key,
            doc_key(&tmp.path().join("guide"), "../guide/./reading.md")
        );
    }

    #[test]
    fn note_ids_are_validated_against_traversal() {
        assert!(valid_note_id("note-1730000000000.md"));
        assert!(valid_note_id("a_b-1.md"));
        for bad in ["../evil.md", "a/b.md", "x.txt", "note .md", "..md", ".md", "a\\b.md"] {
            assert!(!valid_note_id(bad), "{bad} should be rejected");
        }
    }

    #[test]
    fn note_title_uses_first_heading_or_line() {
        assert_eq!(note_title(""), UNTITLED);
        assert_eq!(note_title("\n\n   \n"), UNTITLED);
        assert_eq!(note_title("# Hello\nworld"), "Hello");
        assert_eq!(note_title("  ##   Spaced Title  \n"), "Spaced Title");
        assert_eq!(note_title("plain first line\nmore"), "plain first line");
        assert_eq!(note_title("###\nnext"), "next");
        assert_eq!(note_title(&"x".repeat(200)).chars().count(), 80);
    }

    #[test]
    fn notes_crud_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        assert!(list_notes_in(dir).unwrap().is_empty());

        let created = create_note_in(dir).unwrap();
        assert!(dir.join(&created.id).is_file());
        assert_eq!(created.title, UNTITLED);
        assert_eq!(list_notes_in(dir).unwrap().len(), 1);

        let content = "# 买菜清单\n\n- 牛奶\n- 鸡蛋\n";
        let saved = save_note_in(dir, &created.id, content).unwrap();
        assert_eq!(saved.title, "买菜清单");
        assert_eq!(read_note_in(dir, &created.id).unwrap(), content);

        let listed = list_notes_in(dir).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "买菜清单");

        delete_note_in(dir, &created.id).unwrap();
        assert!(list_notes_in(dir).unwrap().is_empty());
        assert!(read_note_in(dir, &created.id).is_err());
        assert!(save_note_in(dir, "missing.md", "x").is_err());
    }

    #[test]
    fn list_notes_ignores_foreign_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("random.txt"), "x").unwrap();
        fs::write(dir.join("bad name.md"), "x").unwrap();
        create_note_in(dir).unwrap();
        assert_eq!(list_notes_in(dir).unwrap().len(), 1);
    }

    #[test]
    fn extract_links_dedupes_and_collects_inline_and_reference_links() {
        let md = "见 [外部](https://example.com) 和 [站内](./notes.md#section)，\n\
                 再来一次 [外部2](https://example.com)。\n\n\
                 [引用][r]\n\n[r]: guide/other.md\n";
        assert_eq!(
            extract_links(md),
            vec!["https://example.com", "./notes.md#section", "guide/other.md"]
        );
        assert!(extract_links("没有链接").is_empty());
    }

    #[test]
    fn link_classification() {
        assert!(is_external_link("https://example.com"));
        assert!(is_external_link("HTTP://example.com"));
        assert!(is_external_link("mailto:a@b.c"));
        assert!(!is_external_link("./a.md"));
        assert!(!is_external_link("#anchor"));
        assert!(has_scheme("javascript:alert(1)"));
        assert!(has_scheme("//cdn.example.com/x.md"));
        assert!(has_scheme("file:///x.md"));
        assert!(!has_scheme("./a:b.md"));
        assert!(!has_scheme("guide/reading.md"));
    }

    #[test]
    fn normalize_and_resolve_relative_doc_links() {
        assert_eq!(normalize_relative("a/./b/../c.md").as_deref(), Some("a/c.md"));
        assert_eq!(normalize_relative("\\a\\b.md").as_deref(), Some("a/b.md"));
        assert_eq!(normalize_relative("../escape.md"), None);

        assert_eq!(resolve_doc_link("README.md", "guide/reading.md").as_deref(), Some("guide/reading.md"));
        assert_eq!(resolve_doc_link("README.md", "/guide/reading.md").as_deref(), Some("guide/reading.md"));
        assert_eq!(resolve_doc_link("guide/notes.md", "./reading.md").as_deref(), Some("guide/reading.md"));
        assert_eq!(
            resolve_doc_link("guide/reading.md", "../images/../README.md#top").as_deref(),
            Some("README.md")
        );
        assert_eq!(resolve_doc_link("guide/a/b.md", "%E8%AF%B4%E6%98%8E.md").as_deref(), Some("guide/a/说明.md"));
        assert_eq!(resolve_doc_link("guide/reading.md", "../../out.md"), None);
        assert_eq!(resolve_doc_link("guide/reading.md", "https://example.com/a.md"), None);
        assert_eq!(resolve_doc_link("guide/reading.md", "#heading"), None);
        assert_eq!(resolve_doc_link("guide/reading.md", "image.png"), None);
    }

    #[test]
    fn image_scheme_points_at_document_directory() {
        let folder = Path::new("D:/docs");
        let root_scheme = doc_image_scheme(folder, "README.md");
        assert!(root_scheme.starts_with("file://"));
        assert!(root_scheme.ends_with("/docs/"));
        let sub_scheme = doc_image_scheme(folder, "guide/reading.md");
        assert!(sub_scheme.ends_with("/docs/guide/"));
        assert!(doc_image_scheme(folder, "guide/advanced/x.md").ends_with("/docs/guide/advanced/"));
    }

    #[test]
    fn settings_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nested/settings.json");
        assert_eq!(
            serde_json::from_str::<Settings>("{}").unwrap_or_default(),
            Settings::default()
        );
        assert!(serde_json::from_str::<Settings>("{}").is_ok());
        let s = Settings {
            theme: Some("dark".into()),
            last_folder: None,
            open_folders: vec!["D:/docs".into(), "D:/notes".into()],
            closed_items: BTreeMap::from([(
                "D:/docs".to_string(),
                vec!["guide".to_string(), "old.md".to_string()],
            )]),
            notes_width: Some(412.5),
            show_files: false,
            show_notes: false,
        };
        write_settings(&path, &s).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"openFolders\""));
        assert!(!raw.contains("\"lastFolder\""));
        assert!(raw.contains("\"closedItems\""));
        assert!(raw.contains("\"notesWidth\""));
        assert!(raw.contains("\"showFiles\""));
        assert!(raw.contains("\"showNotes\""));
        let back: Settings = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn legacy_settings_keep_defaults_for_new_fields() {
        let s: Settings =
            serde_json::from_str(r#"{"theme":"dark","lastFolder":"D:/docs"}"#).unwrap();
        assert_eq!(s.theme.as_deref(), Some("dark"));
        assert_eq!(s.last_folder.as_deref(), Some("D:/docs"));
        assert!(s.open_folders.is_empty());
        assert!(s.closed_items.is_empty());
        assert_eq!(s.notes_width, None);
        assert!(s.show_files);
        assert!(s.show_notes);

        let s: Settings =
            serde_json::from_str(r#"{"openFolders":["D:/docs","D:/notes"]}"#).unwrap();
        assert_eq!(s.open_folders, vec!["D:/docs".to_string(), "D:/notes".to_string()]);
        assert_eq!(s.last_folder, None);

        let s: Settings =
            serde_json::from_str(r#"{"notesWidth":null,"showNotes":false}"#).unwrap();
        assert_eq!(s.notes_width, None);
        assert!(s.show_files);
        assert!(!s.show_notes);

        assert!(serde_json::from_str::<Settings>(r#"{"notesWidth":"wide"}"#).is_err());
        assert!(serde_json::from_str::<Settings>(r#"{"showFiles":1}"#).is_err());
    }

    #[test]
    fn format_time_relative_and_absolute() {
        let now: u64 = 1_700_000_000_000;
        assert_eq!(format_time(0, now), "");
        assert_eq!(format_time(now - 30_000, now), "刚刚");
        assert_eq!(format_time(now - 120_000, now), "2 分钟前");
        let old = format_time(now - 2 * 86_400_000, now);
        assert!(!old.is_empty() && !old.contains("分钟前") && old != "刚刚");
    }

    #[test]
    fn extract_links_matches_renderer_options() {
        // YAML 元数据块不在渲染端选项内：`---` 是分隔线，其间的链接应被提取（与渲染结果一致）
        assert_eq!(extract_links("---\n[go](b.md)\n---\n"), vec!["b.md"]);
        // 表格链接（渲染端启用的选项）仍能提取
        assert_eq!(extract_links("| a |\n| - |\n| [t](t.md) |\n"), vec!["t.md"]);
    }

    #[test]
    fn save_note_replaces_atomically_without_leaving_temp_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let created = create_note_in(dir).unwrap();
        save_note_in(dir, &created.id, "第一版").unwrap();
        let saved = save_note_in(dir, &created.id, "第二版").unwrap();
        assert_eq!(saved.title, "第二版");
        assert_eq!(read_note_in(dir, &created.id).unwrap(), "第二版");
        assert!(save_note_in(dir, "missing.md", "x").is_err());
        let names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![created.id]);
    }

    #[test]
    fn file_uri_roundtrip_encodes_special_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("100% 说明 #1");
        fs::create_dir_all(&dir).unwrap();
        let uri = path_to_file_uri(&dir);
        assert!(uri.starts_with("file://"));
        assert!(!uri.contains(' ') && !uri.contains('#'));
        assert!(uri.contains("%25"));
        let back = file_uri_to_path(&uri).unwrap();
        assert_eq!(
            fs::canonicalize(back).unwrap(),
            fs::canonicalize(&dir).unwrap()
        );
    }

    #[test]
    fn resolve_local_image_enforces_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("docs");
        let guide = docs.join("guide");
        fs::create_dir_all(&guide).unwrap();
        let img = guide.join("说明 文件.png");
        fs::write(&img, b"png").unwrap();
        let secret = tmp.path().join("secret.png");
        fs::write(&secret, b"png").unwrap();
        let roots = vec![docs.clone()];

        // 百分号编码 + 查询串/片段；`..` 归一化后仍在根内
        let uri = format!(
            "{}%E8%AF%B4%E6%98%8E%20%E6%96%87%E4%BB%B6.png?v=1#frag",
            path_to_file_uri(&guide)
        );
        assert_eq!(
            resolve_local_image(&uri, &roots).unwrap(),
            fs::canonicalize(&img).unwrap()
        );
        let uri = format!(
            "{}../guide/%E8%AF%B4%E6%98%8E%20%E6%96%87%E4%BB%B6.png",
            path_to_file_uri(&guide)
        );
        assert!(resolve_local_image(&uri, &roots).is_ok());

        // `..` 越出根目录、显式指向根外、文件不存在 → 拒绝
        let uri = format!("{}../secret.png", path_to_file_uri(&docs));
        assert!(resolve_local_image(&uri, &roots).is_err());
        let uri = format!("{}secret.png", path_to_file_uri(tmp.path()));
        assert!(resolve_local_image(&uri, &roots).is_err());
        let uri = format!("{}missing.png", path_to_file_uri(&guide));
        assert!(resolve_local_image(&uri, &roots).is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn unc_file_uri_roundtrip() {
        assert_eq!(
            path_to_file_uri(Path::new(r"\\server\share\docs")),
            "file://server/share/docs/"
        );
        assert_eq!(
            file_uri_to_path("file://server/share/docs/a%20b.png").unwrap(),
            PathBuf::from(r"\\server\share\docs\a b.png")
        );
    }
}
