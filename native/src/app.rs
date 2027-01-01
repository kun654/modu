//! 主界面：顶栏 + 左侧文档列表 + 中间 Markdown 阅读区 + 右侧笔记栏（纯 egui 自绘，软件渲染）。

use crate::core::{self, NoteMeta, Settings};
use crate::image_loader::ImageLoader;
use crate::theme::{apply_note_preview_text_styles, palette, style_for, Palette};
use egui::{
    Align, Align2, Color32, CursorIcon, FontFamily, FontId, Id, Key, Layout, Margin, Modifiers,
    RichText, ScrollArea, Sense, Stroke, TextEdit, Theme, Ui, UiBuilder,
};
use egui::text::{LayoutJob, TextFormat};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use egui_software_backend::SoftwareBackend;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SAVE_DELAY: Duration = Duration::from_millis(600);
const TOAST_DURATION: Duration = Duration::from_millis(3200);
const NARROW_BREAKPOINT: f32 = 1100.0;
const NOTES_MIN_WIDTH: f32 = 220.0;
const NOTES_MAX_WIDTH: f32 = 520.0;
const READER_MIN_WIDTH: f32 = 200.0;
const SEARCH_WIDTH: f32 = 190.0;
const SEARCH_POPUP_WIDTH: f32 = 420.0;
const SEARCH_POPUP_MAX_HEIGHT: f32 = 560.0;
const OPEN_FOLDER_HINT: &str = "打开一个本地 Markdown 文件夹，从左侧选择文档开始阅读。";
const SELECT_DOC_HINT: &str = "从左侧选择一篇文档开始阅读。";

#[derive(Debug, Clone, Copy, PartialEq)]
struct LayoutMetrics {
    narrow: bool,
    left_width: f32,
    default_notes_width: f32,
    reader_pad_x: f32,
}

fn layout_metrics(content_width: f32) -> LayoutMetrics {
    let narrow = content_width < NARROW_BREAKPOINT;
    if narrow {
        LayoutMetrics {
            narrow,
            left_width: 210.0,
            default_notes_width: 300.0,
            reader_pad_x: 26.0,
        }
    } else {
        LayoutMetrics {
            narrow,
            left_width: 250.0,
            default_notes_width: 340.0,
            reader_pad_x: 40.0,
        }
    }
}

/// 笔记栏宽度上限：保证阅读区至少保留 `READER_MIN_WIDTH` 与两侧留白，再夹紧到 [220, 520]。
fn notes_max_width(content_width: f32, m: LayoutMetrics, files_visible: bool) -> f32 {
    let left_width = if files_visible { m.left_width } else { 0.0 };
    (content_width - left_width - (2.0 * m.reader_pad_x + READER_MIN_WIDTH))
        .clamp(NOTES_MIN_WIDTH, NOTES_MAX_WIDTH)
}

/// 把持久化的笔记栏宽度解析为当前可用值；缺失或非正数/非有限值回退默认宽度。
fn resolve_notes_width(saved: Option<f32>, max_width: f32, default_width: f32) -> f32 {
    let max_width = max_width.max(NOTES_MIN_WIDTH);
    match saved {
        Some(w) if w.is_finite() && w > 0.0 => w.clamp(NOTES_MIN_WIDTH, max_width),
        _ => default_width.clamp(NOTES_MIN_WIDTH, max_width),
    }
}

/// 一次笔记栏拖动：按下时的宽度与指针位置，用于按绝对位移计算新宽度。
#[derive(Debug, Clone, Copy)]
struct NotesDrag {
    start_width: f32,
    press_x: f32,
}

/// 拖动笔记栏左边界：指针向左（drag_dx < 0）笔记栏变宽，且夹紧在 [220, max_width]。
fn dragged_notes_width(current: f32, drag_dx: f32, max_width: f32) -> f32 {
    (current - drag_dx).clamp(NOTES_MIN_WIDTH, max_width.max(NOTES_MIN_WIDTH))
}

fn resolve_theme(saved: Option<&str>, system_dark: Option<bool>) -> Theme {
    match saved {
        Some("dark") => Theme::Dark,
        Some("light") => Theme::Light,
        _ => {
            if system_dark == Some(true) {
                Theme::Dark
            } else {
                Theme::Light
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoteMode {
    Edit,
    Preview,
}

/// 笔记栏过滤视图：当前文档关联、未关联（含失效绑定）或全部笔记。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotesScope {
    Doc,
    Unbound,
    All,
}

/// 左侧栏中一个已打开的根文件夹及其 Markdown 文件列表。
#[derive(Debug, Clone)]
struct OpenFolder {
    path: PathBuf,
    files: Vec<String>,
}

pub struct MyViewer {
    notes_dir: Option<PathBuf>,
    settings: Settings,
    notes_width_dirty: bool,
    notes_drag: Option<NotesDrag>,
    theme: Theme,
    applied_theme: Option<Theme>,
    image_loader: Arc<ImageLoader>,

    // 文档
    folders: Vec<OpenFolder>,
    active_root: Option<PathBuf>,
    active_file: Option<String>,
    doc_markdown: String,
    doc_links: Vec<String>,
    doc_image_scheme: String,
    reader_hint: String,
    doc_cache: CommonMarkCache,

    // 搜索
    search_query: String,
    search_results: Vec<SearchHit>,
    search_applied_query: String,
    search_dirty: bool,

    // 笔记
    notes: Vec<NoteMeta>,
    note_bindings: core::NoteBindings,
    note_bindings_path: Option<PathBuf>,
    notes_scope: NotesScope,
    active_note: Option<NoteMeta>,
    note_content: String,
    note_mode: NoteMode,
    note_dirty: bool,
    note_status: String,
    save_due: Option<Instant>,
    focus_editor: bool,
    confirm_delete: Option<NoteMeta>,
    note_cache: CommonMarkCache,

    // 外部拖入
    drop_zones: Vec<DropZone>,
    drag_preview: Option<DragPreview>,

    // 浮层
    toast: Option<(String, Instant)>,
}

impl MyViewer {
    pub fn new(ctx: &egui::Context) -> Self {
        let mut settings = core::load_settings();
        let saved_folders = take_saved_folders(&mut settings);
        // 先安装内置加载器，再注册受限的 file:// 加载器（后注册者优先尝试），
        // 避免阅读区与笔记预览的本地图片绕过目录校验直接读盘
        egui_extras::install_image_loaders(ctx);
        let image_loader = Arc::new(ImageLoader::default());
        ctx.add_bytes_loader(image_loader.clone());
        let system_dark = if settings.theme.is_none() {
            core::system_dark_mode()
        } else {
            None
        };
        let theme = resolve_theme(settings.theme.as_deref(), system_dark);
        let note_bindings_path = core::note_bindings_path().ok();
        let note_bindings = note_bindings_path
            .as_deref()
            .map(core::load_note_bindings)
            .unwrap_or_default();
        let mut app = Self {
            notes_dir: core::notes_dir().ok(),
            settings,
            notes_width_dirty: false,
            notes_drag: None,
            theme,
            applied_theme: None,
            image_loader,
            folders: Vec::new(),
            active_root: None,
            active_file: None,
            doc_markdown: String::new(),
            doc_links: Vec::new(),
            doc_image_scheme: String::new(),
            reader_hint: OPEN_FOLDER_HINT.into(),
            doc_cache: CommonMarkCache::default(),
            search_query: String::new(),
            search_results: Vec::new(),
            search_applied_query: String::new(),
            search_dirty: true,
            notes: Vec::new(),
            note_bindings,
            note_bindings_path,
            notes_scope: NotesScope::All,
            active_note: None,
            note_content: String::new(),
            note_mode: NoteMode::Edit,
            note_dirty: false,
            note_status: String::new(),
            save_due: None,
            focus_editor: false,
            confirm_delete: None,
            note_cache: CommonMarkCache::default(),
            drop_zones: Vec::new(),
            drag_preview: None,
            toast: None,
        };

        match &app.notes_dir {
            Some(dir) => match core::list_notes_in(dir) {
                Ok(notes) => app.notes = notes,
                Err(e) => app.toast(format!("读取笔记列表失败：{e}")),
            },
            None => app.toast("无法定位应用数据目录，笔记功能不可用"),
        }

        // 恢复上次打开的文件夹列表；已删除的目录静默忽略
        for dir in saved_folders {
            let path = PathBuf::from(dir);
            if app.folders.iter().any(|f| same_folder(&f.path, &path)) {
                continue;
            }
            if let Ok(files) = scan_folder_filtered(&path, &app.settings.closed_items) {
                app.folders.push(OpenFolder { path, files });
            }
        }
        if !app.folders.is_empty() {
            app.reader_hint = SELECT_DOC_HINT.into();
        }
        app.settings.open_folders = app
            .folders
            .iter()
            .map(|f| f.path.to_string_lossy().into_owned())
            .collect();
        app.settings.last_folder = None;

        app.update_image_roots();
        app.apply_theme(ctx);
        app
    }

    fn update_image_roots(&self) {
        let roots: Vec<PathBuf> = self
            .folders
            .iter()
            .map(|f| f.path.clone())
            .chain(self.notes_dir.iter().cloned())
            .collect();
        self.image_loader.set_roots(roots);
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        ctx.set_theme(self.theme);
        ctx.set_global_style(style_for(self.theme));
        self.applied_theme = Some(self.theme);
    }

    fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.theme = match self.theme {
            Theme::Light => Theme::Dark,
            Theme::Dark => Theme::Light,
        };
        self.settings.theme = Some(
            match self.theme {
                Theme::Light => "light",
                Theme::Dark => "dark",
            }
            .into(),
        );
        if let Err(e) = core::save_settings(&self.settings) {
            self.toast(e);
        }
        ctx.request_repaint();
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + TOAST_DURATION));
    }

    fn toggle_show_files(&mut self) {
        self.settings.show_files = !self.settings.show_files;
        if let Err(e) = core::save_settings(&self.settings) {
            self.toast(e);
        }
    }

    fn toggle_show_notes(&mut self) {
        self.settings.show_notes = !self.settings.show_notes;
        if let Err(e) = core::save_settings(&self.settings) {
            self.toast(e);
        }
    }

    fn commit_notes_resize(&mut self, save: impl FnOnce(&Settings) -> Result<(), String>) {
        if !self.notes_width_dirty {
            return;
        }
        match save(&self.settings) {
            Ok(()) => self.notes_width_dirty = false,
            Err(e) => self.toast(e),
        }
    }

    // ---------- 定时任务：笔记防抖保存、toast 过期 ----------

    fn tick(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if let Some(due) = self.save_due {
            if now >= due {
                self.flush_note_save();
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
        if let Some((_, until)) = &self.toast {
            if now >= *until {
                self.toast = None;
            } else {
                ctx.request_repaint_after(*until - now);
            }
        }
    }

    // ---------- 文档 ----------

    fn open_folder_dialog(&mut self) {
        let start = self
            .active_root
            .clone()
            .or_else(|| self.folders.last().map(|f| f.path.clone()));
        let mut dialog = rfd::FileDialog::new();
        if let Some(folder) = start {
            dialog = dialog.set_directory(folder);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.load_folder(dir);
        }
    }

    fn load_folder(&mut self, dir: PathBuf) {
        self.load_folder_with(dir, core::save_settings);
    }

    fn load_folder_with(&mut self, dir: PathBuf, save: impl FnOnce(&Settings) -> Result<(), String>) {
        // 已登记的根文件夹：再次通过「打开文件夹」选择它时恢复其中全部已关闭项
        if let Some(index) = self.folders.iter().position(|f| same_folder(&f.path, &dir)) {
            let root = self.folders[index].path.clone();
            let key = closed_key(&root);
            if self.settings.closed_items.remove(&key).is_some() {
                match core::scan_markdown(&root) {
                    Ok(files) => {
                        self.folders[index].files = files;
                        self.search_dirty = true;
                        if let Err(e) = save(&self.settings) {
                            self.toast(e);
                        }
                    }
                    Err(e) => self.toast(format!("扫描文件夹失败：{e}")),
                }
            } else {
                self.toast("这个文件夹已经打开了");
            }
            return;
        }

        // 位于已登记根文件夹内部的目录：不重复登记为根，恢复覆盖该目录的关闭项
        if let Some((index, rel, key)) = self.folders.iter().enumerate().find_map(|(i, f)| {
            let rel = relative_inside(&f.path, &dir)?;
            Some((i, rel, closed_key(&f.path)))
        }) {
            if unhide_closed_item(&mut self.settings.closed_items, &key, &rel) {
                let root = self.folders[index].path.clone();
                match scan_folder_filtered(&root, &self.settings.closed_items) {
                    Ok(files) => {
                        self.folders[index].files = files;
                        self.search_dirty = true;
                        if let Err(e) = save(&self.settings) {
                            self.toast(e);
                        }
                        self.toast("已重新打开文件夹");
                    }
                    Err(e) => self.toast(format!("扫描文件夹失败：{e}")),
                }
            } else {
                self.toast("这个文件夹已经打开了");
            }
            return;
        }

        // 外部文件夹：只登记为 library 的子级，不复制、不移动原文件
        match scan_folder_filtered(&dir, &self.settings.closed_items) {
            Ok(files) => {
                self.folders.push(OpenFolder { path: dir, files });
                self.search_dirty = true;
                if self.active_file.is_none() {
                    self.reader_hint = SELECT_DOC_HINT.into();
                }
                self.update_image_roots();
                self.save_open_folders(save);
            }
            Err(e) => self.toast(format!("扫描文件夹失败：{e}")),
        }
    }

    fn save_open_folders(&mut self, save: impl FnOnce(&Settings) -> Result<(), String>) {
        self.settings.open_folders = self
            .folders
            .iter()
            .map(|f| f.path.to_string_lossy().into_owned())
            .collect();
        self.settings.last_folder = None;
        if let Err(e) = save(&self.settings) {
            self.toast(e);
        }
    }

    fn reset_reader(&mut self, hint: &str) {
        self.active_root = None;
        self.active_file = None;
        self.doc_markdown.clear();
        self.doc_links.clear();
        self.doc_image_scheme.clear();
        self.doc_cache.link_hooks_clear();
        self.reader_hint = hint.to_string();
        self.notes_scope = NotesScope::All;
        self.clear_active_note();
    }

    fn close_file(&mut self) {
        if !self.flush_note_save() {
            return;
        }
        let hint = if self.folders.is_empty() {
            OPEN_FOLDER_HINT
        } else {
            SELECT_DOC_HINT
        };
        self.reset_reader(hint);
    }

    fn close_folder(&mut self, folder: &Path) {
        self.close_folder_with(folder, core::save_settings);
    }

    fn close_folder_with(
        &mut self,
        folder: &Path,
        save: impl FnOnce(&Settings) -> Result<(), String>,
    ) {
        let Some(index) = self
            .folders
            .iter()
            .position(|f| same_folder(&f.path, folder))
        else {
            return;
        };
        let closes_active = self
            .active_root
            .as_deref()
            .is_some_and(|root| same_folder(root, folder));
        if closes_active && !self.flush_note_save() {
            return;
        }
        let root_path = self.folders[index].path.clone();
        self.folders.remove(index);
        self.search_dirty = true;
        self.settings.closed_items.remove(&closed_key(&root_path));
        if closes_active {
            let hint = if self.folders.is_empty() {
                OPEN_FOLDER_HINT
            } else {
                SELECT_DOC_HINT
            };
            self.reset_reader(hint);
        } else if self.active_file.is_none() {
            self.reader_hint = if self.folders.is_empty() {
                OPEN_FOLDER_HINT
            } else {
                SELECT_DOC_HINT
            }
            .into();
        }
        self.update_image_roots();
        self.save_open_folders(save);
    }

    fn close_item(&mut self, root: &Path, rel: &str) {
        self.close_item_with(root, rel, core::save_settings);
    }

    fn close_item_with(
        &mut self,
        root: &Path,
        rel: &str,
        save: impl FnOnce(&Settings) -> Result<(), String>,
    ) {
        if rel.is_empty() {
            return;
        }
        let Some(index) = self
            .folders
            .iter()
            .position(|f| same_folder(&f.path, root))
        else {
            return;
        };
        let root_path = self.folders[index].path.clone();
        let hides_active = self
            .active_root
            .as_deref()
            .is_some_and(|r| same_folder(r, &root_path))
            && self
                .active_file
                .as_deref()
                .is_some_and(|f| path_within(f, rel));
        if hides_active && !self.flush_note_save() {
            return;
        }
        let entry = self
            .settings
            .closed_items
            .entry(closed_key(&root_path))
            .or_default();
        if !is_closed_path(entry, rel) {
            entry.push(rel.to_string());
        }
        self.folders[index].files.retain(|f| !path_within(f, rel));
        self.search_dirty = true;
        if hides_active {
            self.reset_reader(SELECT_DOC_HINT);
        }
        if let Err(e) = save(&self.settings) {
            self.toast(e);
        }
    }

    fn begin_external_drag(&mut self, ctx: &egui::Context) -> (Vec<PathBuf>, Option<egui::Pos2>) {
        let (hovered, dropped) = ctx.input(|i| {
            let hovered: Vec<PathBuf> = i
                .raw
                .hovered_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect();
            let dropped: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect();
            (hovered, dropped)
        });
        let last_pos = self.drag_preview.as_ref().map(|p| p.pos);
        let cursor_pos = if !hovered.is_empty() || !dropped.is_empty() {
            external_drag_cursor_pos(ctx)
        } else {
            None
        };
        if !hovered.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(16));
            if let Some(pos) = cursor_pos.or(last_pos) {
                let target = self.drop_target_at(pos);
                let count = hovered.len();
                let name = hovered
                    .first()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "文件".into());
                self.drag_preview = Some(DragPreview {
                    pos,
                    target,
                    name,
                    count,
                });
            } else {
                self.drag_preview = None;
            }
        } else {
            self.drag_preview = None;
        }
        (dropped, cursor_pos.or(last_pos))
    }

    fn drop_target_at(&self, pos: egui::Pos2) -> Option<DropTarget> {
        if self.folders.is_empty() {
            return Some(DropTarget::DefaultLibrary);
        }
        if !self.settings.show_files {
            return None;
        }
        drop_target_at(pos, &self.drop_zones)
    }

    fn finish_external_drop(&mut self, drop_pos: Option<egui::Pos2>, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        let target = if self.folders.is_empty() {
            Some(DropTarget::DefaultLibrary)
        } else {
            drop_pos.and_then(|pos| self.drop_target_at(pos))
        };
        self.handle_external_drop(target, sources);
    }

    fn handle_external_drop(&mut self, target: Option<DropTarget>, sources: Vec<PathBuf>) {
        self.handle_external_drop_with(target, sources, core::save_settings);
    }

    fn handle_external_drop_with(
        &mut self,
        target: Option<DropTarget>,
        sources: Vec<PathBuf>,
        save: impl FnOnce(&Settings) -> Result<(), String>,
    ) {
        let library_mode = self.folders.is_empty();
        let (folder, dest, dest_label) = match target {
            Some(DropTarget::DefaultLibrary) => {
                let dir = match core::library_dir() {
                    Ok(dir) => dir,
                    Err(e) => {
                        self.toast(e);
                        return;
                    }
                };
                (dir, String::new(), "默认文档库".to_string())
            }
            Some(DropTarget::ImportDir { folder, dir }) => {
                if !self.folders.iter().any(|f| f.path == folder) {
                    self.toast("请先打开文件夹后再拖入文件");
                    return;
                }
                let label = if dir.is_empty() {
                    format!("{} 根目录", folder_name(&folder))
                } else {
                    format!("{} / {}", folder_name(&folder), dir)
                };
                (folder, dir, label)
            }
            None => {
                self.toast("请将文件拖到左侧文件树中的文件夹");
                return;
            }
        };
        let summary = match core::import_markdown_files(&folder, &dest, &sources) {
            Ok(summary) => summary,
            Err(e) => {
                self.toast(e);
                return;
            }
        };
        let mut extras = Vec::new();
        if summary.renamed > 0 {
            extras.push(format!("{} 个自动重命名", summary.renamed));
        }
        if summary.skipped_unsupported > 0 {
            extras.push(format!(
                "跳过 {} 个非 Markdown/无文档文件夹",
                summary.skipped_unsupported
            ));
        }
        if summary.skipped_same > 0 {
            extras.push(format!("跳过 {} 个已在目标目录", summary.skipped_same));
        }
        if summary.failed > 0 {
            extras.push(format!("{} 个复制失败", summary.failed));
        }
        if summary.imported.is_empty() {
            if !extras.is_empty() {
                self.toast(format!("未导入文件：{}", extras.join("，")));
            }
            return;
        }
        let mut msg = format!("已导入 {} 个文件到 {}", summary.imported.len(), dest_label);
        if !extras.is_empty() {
            msg.push_str(&format!("（{}）", extras.join("，")));
        }
        // 导入的文件/文件夹若仍记录在关闭项中（例如同名旧文件被关闭后又删除），
        // 取消对应关闭项，否则扫描刷新后新导入项会继续被隐藏而无法打开
        let key = closed_key(&folder);
        let mut unhidden = false;
        for rel in &summary.imported {
            if unhide_closed_item(&mut self.settings.closed_items, &key, rel) {
                unhidden = true;
            }
        }
        if library_mode {
            self.load_folder_with(folder.clone(), save);
            if self.folders.iter().any(|f| f.path == folder) {
                if let Some(first) = summary.imported.first() {
                    self.open_file(&folder, first);
                }
                self.toast(msg);
            }
            return;
        }
        let save_err = if unhidden {
            save(&self.settings).err()
        } else {
            None
        };
        match scan_folder_filtered(&folder, &self.settings.closed_items) {
            Ok(files) => {
                if let Some(root) = self.folders.iter_mut().find(|f| f.path == folder) {
                    root.files = files;
                    self.search_dirty = true;
                    match save_err {
                        Some(e) => self.toast(e),
                        None => self.toast(msg),
                    }
                } else {
                    self.toast("已复制文件，但对应文件夹已关闭");
                }
            }
            Err(e) => self.toast(format!("已复制文件，但刷新文件列表失败：{e}")),
        }
    }

    fn drag_overlay(&self, ctx: &egui::Context, p: &Palette) {
        let Some(drag) = &self.drag_preview else { return };
        let screen = ctx.content_rect();
        let card_w = 220.0;
        let mut pos = drag.pos + egui::vec2(18.0, 14.0);
        if pos.x + card_w + 8.0 > screen.right() {
            pos.x = (drag.pos.x - card_w - 14.0).max(screen.left() + 8.0);
        }
        if pos.y + 72.0 + 8.0 > screen.bottom() {
            pos.y = (drag.pos.y - 72.0).max(screen.top() + 8.0);
        }
        let valid = drag.target.is_some();
        egui::Area::new(Id::new("external_drag_preview"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pos)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(
                        p.surface.r(),
                        p.surface.g(),
                        p.surface.b(),
                        238,
                    ))
                    .stroke(Stroke::new(1.0_f32, if valid { p.accent } else { p.border }))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(10, 8))
                    .shadow(egui::Shadow {
                        offset: [2, 3],
                        blur: 10,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 36),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(200.0);
                        let title = if drag.count <= 1 {
                            drag.name.clone()
                        } else {
                            format!("{} 等 {} 个文件", drag.name, drag.count)
                        };
                        ui.add(
                            egui::Label::new(RichText::new(title).size(12.5).color(p.text))
                                .truncate()
                                .selectable(false),
                        );
                        let dest = match &drag.target {
                            Some(DropTarget::ImportDir { folder, dir }) if dir.is_empty() => {
                                format!("松开导入到 {} 根目录", folder_name(folder))
                            }
                            Some(DropTarget::ImportDir { folder, dir }) => {
                                format!("松开导入到 {} / {dir}", folder_name(folder))
                            }
                            Some(DropTarget::DefaultLibrary) => "松开导入到默认文档库".to_string(),
                            None if !self.settings.show_files => "请先显示左侧文档栏".to_string(),
                            None => "拖到左侧文件树选择文件夹".to_string(),
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(dest)
                                    .size(11.5)
                                    .color(if valid { p.accent } else { p.faint }),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    });
            });
    }

    fn active_doc_key(&self) -> Option<String> {
        let folder = self.active_root.as_ref()?;
        let rel = self.active_file.as_deref()?;
        Some(core::doc_key(folder, rel))
    }

    fn open_file(&mut self, folder: &Path, rel: &str) {
        match core::read_markdown(&folder.join(rel)) {
            Ok(text) => {
                let same_doc = self.active_root.as_deref() == Some(folder)
                    && self.active_file.as_deref() == Some(rel);
                if !same_doc {
                    // 文档上下文变更前先落盘当前笔记；失败则保持原文档与原笔记不动
                    if !self.flush_note_save() {
                        return;
                    }
                    self.clear_active_note();
                    self.notes_scope = NotesScope::Doc;
                }
                self.active_root = Some(folder.to_path_buf());
                self.active_file = Some(rel.to_string());
                self.doc_links = core::extract_links(&text);
                self.doc_image_scheme = core::doc_image_scheme(folder, rel);
                self.doc_markdown = text;
                self.doc_cache.link_hooks_clear();
            }
            Err(e) => self.toast(e),
        }
    }

    fn handle_doc_link(&mut self, href: String) {
        if core::is_external_link(&href) {
            if let Err(e) = open::that_detached(&href) {
                self.toast(format!("无法打开链接：{e}"));
            }
            return;
        }
        let Some(root) = self.active_root.clone() else { return };
        let Some(doc) = self.active_file.clone() else { return };
        let Some(rel) = core::resolve_doc_link(&doc, &href) else { return };
        let exists = self
            .folders
            .iter()
            .find(|f| f.path == root)
            .is_some_and(|f| f.files.iter().any(|f| f == &rel));
        if exists {
            self.open_file(&root, &rel);
        } else {
            let raw = href.split(['#', '?']).next().unwrap_or(&href);
            self.toast(format!("未找到文档：{}", core::percent_decode(raw)));
        }
    }

    // ---------- 笔记 ----------

    fn on_note_edited(&mut self) {
        self.note_dirty = true;
        self.note_status = "保存中…".into();
        self.save_due = Some(Instant::now() + SAVE_DELAY);
    }

    fn flush_note_save(&mut self) -> bool {
        self.save_due = None;
        if !self.note_dirty {
            return true;
        }
        let (Some(dir), Some(note)) = (self.notes_dir.clone(), self.active_note.clone()) else {
            self.note_status = "保存失败".into();
            return false;
        };
        match core::save_note_in(&dir, &note.id, &self.note_content) {
            Ok(meta) => {
                self.note_dirty = false;
                if let Some(i) = self.notes.iter().position(|n| n.id == meta.id) {
                    self.notes[i] = meta.clone();
                }
                self.active_note = Some(meta);
                core::sort_notes(&mut self.notes);
                self.note_status = "已保存".into();
                true
            }
            Err(e) => {
                self.note_status = "保存失败".into();
                self.toast(e);
                false
            }
        }
    }

    fn clear_active_note(&mut self) {
        self.save_due = None;
        self.note_dirty = false;
        self.active_note = None;
        self.note_content.clear();
        self.note_mode = NoteMode::Edit;
        self.note_status.clear();
        self.focus_editor = false;
    }

    fn set_note_binding(&mut self, note_id: &str, doc_key: Option<String>) -> bool {
        let mut next = self.note_bindings.clone();
        match doc_key {
            Some(key) => {
                next.insert(note_id.to_string(), key);
            }
            None => {
                next.remove(note_id);
            }
        }
        if next == self.note_bindings {
            return true;
        }
        let Some(path) = self.note_bindings_path.clone() else {
            self.toast("无法定位应用数据目录，笔记绑定功能不可用");
            return false;
        };
        if let Err(e) = core::save_note_bindings(&path, &next) {
            self.toast(e);
            return false;
        }
        self.note_bindings = next;
        true
    }

    fn bind_active_note_to_current_doc(&mut self) {
        let Some(note) = self.active_note.clone() else { return };
        let Some(key) = self.active_doc_key() else { return };
        if !self.flush_note_save() {
            return;
        }
        if self.set_note_binding(&note.id, Some(key)) {
            let doc_key = self.active_doc_key();
            let scope = effective_notes_scope(self.notes_scope, doc_key.as_deref());
            if !note_in_scope(&self.note_bindings, doc_key.as_deref(), scope, &note.id) {
                self.clear_active_note();
            }
            self.toast("已关联到当前文档");
        }
    }

    fn unbind_active_note(&mut self) {
        let Some(note) = self.active_note.clone() else { return };
        if !self.flush_note_save() {
            return;
        }
        if !self.set_note_binding(&note.id, None) {
            return;
        }
        let doc_key = self.active_doc_key();
        let scope = effective_notes_scope(self.notes_scope, doc_key.as_deref());
        if !note_in_scope(&self.note_bindings, doc_key.as_deref(), scope, &note.id) {
            self.clear_active_note();
        }
        self.toast("已取消关联");
    }

    fn new_note(&mut self) {
        if !self.flush_note_save() {
            return;
        }
        let Some(dir) = self.notes_dir.clone() else {
            self.toast("无法定位应用数据目录，笔记功能不可用");
            return;
        };
        match core::create_note_in(&dir) {
            Ok(meta) => {
                // 在「未关联」视图新建时保持未绑定，避免刚创建就从当前列表消失
                if self.notes_scope != NotesScope::Unbound {
                    if let Some(key) = self.active_doc_key() {
                        if !self.set_note_binding(&meta.id, Some(key)) {
                            let _ = core::delete_note_in(&dir, &meta.id);
                            return;
                        }
                    }
                }
                self.notes.insert(0, meta.clone());
                self.active_note = Some(meta);
                self.note_content.clear();
                self.note_mode = NoteMode::Edit;
                self.note_dirty = false;
                self.note_status = "已保存".into();
                self.focus_editor = true;
            }
            Err(e) => self.toast(e),
        }
    }

    fn select_note(&mut self, id: &str) {
        if self.active_note.as_ref().is_some_and(|n| n.id == id) {
            return;
        }
        if !self.flush_note_save() {
            return;
        }
        let Some(meta) = self.notes.iter().find(|n| n.id == id).cloned() else { return };
        let Some(dir) = self.notes_dir.clone() else { return };
        match core::read_note_in(&dir, id) {
            Ok(content) => {
                self.active_note = Some(meta);
                self.note_content = content;
                self.note_mode = NoteMode::Edit;
                self.note_dirty = false;
                self.note_status = "已保存".into();
                self.focus_editor = true;
            }
            Err(e) => self.toast(e),
        }
    }

    fn delete_active_note(&mut self) {
        let Some(note) = self.active_note.clone() else { return };
        let Some(dir) = self.notes_dir.clone() else { return };
        match core::delete_note_in(&dir, &note.id) {
            Ok(()) => {
                self.clear_active_note();
                self.notes.retain(|n| n.id != note.id);
                if self.note_bindings.contains_key(&note.id) {
                    self.note_bindings.remove(&note.id);
                    let saved = match &self.note_bindings_path {
                        Some(path) => core::save_note_bindings(path, &self.note_bindings),
                        None => Err("无法定位应用数据目录，笔记绑定功能不可用".into()),
                    };
                    if let Err(e) = saved {
                        self.toast(format!("笔记已删除，但清理绑定失败：{e}"));
                    }
                }
            }
            Err(e) => self.toast(e),
        }
    }

    fn set_note_mode(&mut self, mode: NoteMode) {
        self.note_mode = mode;
        if mode == NoteMode::Edit {
            self.focus_editor = true;
        }
    }

    // ---------- 面板 ----------

    fn topbar(&mut self, ui: &mut Ui, p: &Palette) -> egui::Rect {
        let mut search_rect = egui::Rect::NOTHING;
        egui::Panel::top("topbar")
            .exact_size(48.0)
            .frame(egui::Frame::new().fill(p.surface).inner_margin(Margin::symmetric(14, 0)))
            .show_inside(ui, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new("小MD XiaoMD").size(15.0).color(p.text).strong());
                    ui.add_space(4.0);

                    let open_btn = egui::Button::new(RichText::new("打开文件夹").size(13.0).color(p.on_accent))
                        .fill(p.accent)
                        .stroke(Stroke::NONE)
                        .corner_radius(6)
                        .min_size(egui::vec2(0.0, 30.0));
                    if ui.add(open_btn).clicked() {
                        self.open_folder_dialog();
                    }

                    ui.add_space(8.0);
                    let files_tip = if self.settings.show_files {
                        "隐藏文档列表"
                    } else {
                        "显示文档列表"
                    };
                    if panel_toggle_button(ui, p, "文档", self.settings.show_files, files_tip).clicked()
                    {
                        self.toggle_show_files();
                    }
                    ui.add_space(2.0);
                    let notes_tip = if self.settings.show_notes {
                        "隐藏笔记栏"
                    } else {
                        "显示笔记栏"
                    };
                    if panel_toggle_button(ui, p, "笔记", self.settings.show_notes, notes_tip).clicked()
                    {
                        self.toggle_show_notes();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let search_resp = ui.add_sized(
                            egui::vec2(SEARCH_WIDTH, 30.0),
                            TextEdit::singleline(&mut self.search_query)
                                .id_salt("doc_search")
                                .font(FontId::proportional(13.0))
                                .margin(Margin::symmetric(8, 5))
                                .hint_text(RichText::new("搜索已打开文档…").size(12.5).color(p.faint)),
                        );
                        search_rect = search_resp.rect;

                        ui.add_space(8.0);
                        let (label, tip) = match self.theme {
                            Theme::Light => ("深色", "切换到深色主题"),
                            Theme::Dark => ("浅色", "切换到浅色主题"),
                        };
                        let theme_btn = egui::Button::new(RichText::new(label).size(13.0).color(p.text))
                            .frame(false)
                            .min_size(egui::vec2(36.0, 30.0));
                        if ui.add(theme_btn).on_hover_text(tip).clicked() {
                            self.toggle_theme(ui.ctx());
                        }
                        ui.add_space(6.0);

                        let (path_text, path_tip) = if self.folders.is_empty() {
                            (
                                "尚未打开文件夹".to_string(),
                                "尚未打开文件夹".to_string(),
                            )
                        } else if self.folders.len() == 1 {
                            let path = self.folders[0].path.to_string_lossy().into_owned();
                            (path.clone(), path)
                        } else {
                            let list = self
                                .folders
                                .iter()
                                .map(|f| f.path.to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join("\n");
                            (format!("已打开 {} 个文件夹", self.folders.len()), list)
                        };
                        let color = if self.folders.is_empty() { p.faint } else { p.muted };
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let label = egui::Label::new(RichText::new(&path_text).size(12.5).color(color))
                                .truncate()
                                .selectable(false);
                            ui.add(label).on_hover_text(&path_tip);
                        });
                    });
                });
            });
        if self.refresh_search() {
            ui.ctx().request_repaint();
        }
        search_rect
    }

    fn refresh_search(&mut self) -> bool {
        let query = self.search_query.trim().to_lowercase();
        if query == self.search_applied_query && !self.search_dirty {
            return false;
        }
        self.search_results = search_open_folders(&self.folders, &query);
        self.search_applied_query = query;
        self.search_dirty = false;
        true
    }

    fn search_overlay(&mut self, ctx: &egui::Context, p: &Palette, anchor: egui::Rect) {
        if self.search_applied_query.is_empty() {
            return;
        }
        let popup_outer_w = SEARCH_POPUP_WIDTH + 16.0;
        let screen = ctx.content_rect();
        let x = (anchor.right() - popup_outer_w).max(screen.left() + 8.0);
        let y = anchor.bottom() + 6.0;
        let list_max_h = (screen.bottom() - y - 64.0).clamp(80.0, SEARCH_POPUP_MAX_HEIGHT);
        let list_total_h = self
            .search_results
            .iter()
            .map(search_result_height)
            .sum::<f32>()
            + 2.0 * self.search_results.len().saturating_sub(1) as f32;
        let list_h = list_total_h.min(list_max_h);
        let query = self.search_applied_query.clone();
        let mut clicked: Option<usize> = None;
        egui::Area::new(Id::new("search_results"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(x, y))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(8, 8))
                    .shadow(egui::Shadow {
                        offset: [2, 3],
                        blur: 10,
                        spread: 0,
                        color: Color32::from_rgba_unmultiplied(0, 0, 0, 36),
                    })
                    .show(ui, |ui| {
                        let content_top = ui.cursor().top();
                        ui.set_width(SEARCH_POPUP_WIDTH);
                        if self.search_results.is_empty() {
                            ui.label(
                                RichText::new("未找到匹配的文档")
                                    .size(12.5)
                                    .color(p.faint),
                            );
                        } else {
                            ui.label(
                                RichText::new(format!("找到 {} 篇文档", self.search_results.len()))
                                    .size(11.5)
                                    .color(p.faint),
                            );
                            ui.add_space(4.0);
                            // Area 会按上一帧内容尺寸限制本帧可用高度，显式给出最小高度，
                            // 让结果变多时列表能长到最大高度，而不是停在首次的默认高度。
                            ui.set_min_height((ui.cursor().top() - content_top) + list_h);
                            ScrollArea::vertical()
                                .id_salt("search_results_scroll")
                                .max_height(list_h)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for (i, hit) in self.search_results.iter().enumerate() {
                                        let active = self
                                            .active_root
                                            .as_deref()
                                            .is_some_and(|r| same_folder(r, &hit.root))
                                            && self.active_file.as_deref() == Some(hit.rel.as_str());
                                        if search_result_item(ui, p, hit, &query, active).clicked() {
                                            clicked = Some(i);
                                        }
                                    }
                                });
                        }
                    });
            });
        if let Some(i) = clicked {
            let Some(hit) = self.search_results.get(i).cloned() else { return };
            self.open_file(&hit.root, &hit.rel);
            let opened = self
                .active_root
                .as_deref()
                .is_some_and(|r| same_folder(r, &hit.root))
                && self.active_file.as_deref() == Some(hit.rel.as_str());
            if opened {
                self.search_query.clear();
                self.search_results.clear();
                self.search_applied_query.clear();
                self.search_dirty = false;
                ctx.request_repaint();
            }
        }
    }

    fn files_panel(&mut self, ui: &mut Ui, p: &Palette, width: f32) {
        let drag_target = self.drag_preview.as_ref().and_then(|d| d.target.clone());
        let default_library = core::default_library_path().ok();
        let mut drop_zones: Vec<DropZone> = Vec::new();
        let mut clicked: Option<(PathBuf, String)> = None;
        let mut close_root: Option<PathBuf> = None;
        let mut close_item: Option<(PathBuf, String)> = None;
        egui::Panel::left("files")
            .exact_size(width)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.surface))
            .show_inside(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 8 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("文档").size(12.0).color(p.muted));
                    });

                egui::Frame::new()
                    .inner_margin(Margin { left: 8, right: 8, top: 2, bottom: 10 })
                    .show(ui, |ui| {
                        let h = ui.available_height();
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), h),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                let viewport_rect = ui.max_rect();
                                ScrollArea::vertical()
                                    .id_salt("files_list")
                                    .max_height(h)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        show_library_root(
                                            ui,
                                            p,
                                            &self.folders,
                                            default_library.as_deref(),
                                            self.active_root.as_deref(),
                                            self.active_file.as_deref(),
                                            &mut clicked,
                                            &mut close_root,
                                            &mut close_item,
                                            &mut drop_zones,
                                            drag_target.as_ref(),
                                        );
                                        // 只有一个文件夹时保留「拖到文件树空白处 → 根目录」的旧行为
                                        if self.folders.len() == 1 {
                                            drop_zones.push(DropZone {
                                                rect: viewport_rect,
                                                folder: self.folders[0].path.clone(),
                                                dir: String::new(),
                                            });
                                        }
                                    });
                            },
                        );
                    });
            });
        self.drop_zones = drop_zones;
        if let Some((folder, rel)) = clicked {
            self.open_file(&folder, &rel);
            ui.ctx().request_repaint();
        }
        if let Some(root) = close_root {
            self.close_folder(&root);
            ui.ctx().request_repaint();
        }
        if let Some((root, rel)) = close_item {
            self.close_item(&root, &rel);
            ui.ctx().request_repaint();
        }
    }

    fn reader_panel(&mut self, ui: &mut Ui, p: &Palette, m: LayoutMetrics) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface))
            .show_inside(ui, |ui| {
                let Some(rel) = self.active_file.clone() else {
                    self.empty_reader(ui, p);
                    return;
                };

                let header_pad: i8 = if m.narrow { 26 } else { 36 };
                let mut close_clicked = false;
                egui::Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin { left: header_pad, right: header_pad, top: 8, bottom: 8 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 22.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                let close_btn = egui::Button::new(
                                    RichText::new("关闭").size(12.0).color(p.muted),
                                )
                                .frame(false)
                                .min_size(egui::vec2(36.0, 22.0));
                                if ui.add(close_btn).on_hover_text("关闭当前文档").clicked() {
                                    close_clicked = true;
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    let label = egui::Label::new(
                                        RichText::new(&rel).size(12.0).color(p.faint),
                                    )
                                    .truncate()
                                    .selectable(false);
                                    ui.add(label).on_hover_text(&rel);
                                });
                            },
                        );
                    });
                if close_clicked {
                    self.close_file();
                    ui.ctx().request_repaint();
                    return;
                }
                let y = ui.cursor().top() + 0.5;
                ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0_f32, p.border));

                let pad_x = m.reader_pad_x;
                let avail = ui.available_size();
                let mut cache = std::mem::take(&mut self.doc_cache);
                for url in &self.doc_links {
                    cache.add_link_hook(url.clone());
                }
                let clicked: Option<String>;
                {
                    let markdown = &self.doc_markdown;
                    let scheme = &self.doc_image_scheme;
                    ui.allocate_ui_with_layout(avail, Layout::top_down(Align::LEFT), |ui| {
                        ScrollArea::vertical()
                            .id_salt(("doc_reader", rel.as_str()))
                            .max_height(avail.y)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let avail_w = ui.available_width();
                                let outer_w = avail_w.min(860.0);
                                let inner_w = (outer_w - 2.0 * pad_x).max(READER_MIN_WIDTH);
                                let indent = ((avail_w - outer_w) * 0.5).max(0.0) + pad_x;
                                ui.with_layout(Layout::left_to_right(Align::TOP), |ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    ui.add_space(indent);
                                    ui.vertical(|ui| {
                                        ui.set_width(inner_w);
                                        ui.add_space(28.0);
                                        if markdown.trim().is_empty() {
                                            ui.label(RichText::new("（空文档）").size(13.0).color(p.faint));
                                        } else {
                                            CommonMarkViewer::new()
                                                .default_implicit_uri_scheme(scheme.as_str())
                                                .show(ui, &mut cache, markdown);
                                        }
                                        ui.add_space(96.0);
                                    });
                                });
                            });
                    });
                    clicked = self
                        .doc_links
                        .iter()
                        .find(|u| cache.get_link_hook(u) == Some(true))
                        .cloned();
                }
                self.doc_cache = cache;
                if let Some(href) = clicked {
                    self.handle_doc_link(href);
                }
            });
    }

    fn empty_reader(&self, ui: &mut Ui, p: &Palette) {
        let rect = ui.max_rect();
        let hint = self.reader_hint.clone();
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(((rect.height() - 56.0) * 0.42).max(16.0));
                let w = (rect.width() - 48.0).clamp(120.0, 360.0);
                ui.allocate_ui_with_layout(egui::vec2(w, 0.0), Layout::top_down(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&hint).size(13.5).color(p.faint)).wrap());
                });
            });
        });
    }

    fn notes_panel(&mut self, ui: &mut Ui, p: &Palette, width: f32) -> egui::Rect {
        egui::Panel::right("notes")
            .exact_size(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(p.surface))
            .show_inside(ui, |ui| {
                let active_rel = self.active_file.clone();
                let doc_key = self.active_doc_key();
                let tab_scope = effective_notes_scope(self.notes_scope, doc_key.as_deref());
                egui::Frame::new()
                    .inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 8 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("笔记").size(12.0).color(p.muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().button_padding = egui::vec2(8.0, 2.0);
                                let btn = egui::Button::new(RichText::new("＋ 新建").size(12.0).color(p.text))
                                    .corner_radius(6)
                                    .min_size(egui::vec2(0.0, 22.0));
                                if ui.add(btn).clicked() {
                                    self.new_note();
                                }
                            });
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            egui::Frame::new()
                                .fill(p.surface_2)
                                .corner_radius(6)
                                .inner_margin(Margin::same(2))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    if doc_key.is_some()
                                        && seg_button(ui, p, "本文档", tab_scope == NotesScope::Doc).clicked()
                                    {
                                        self.notes_scope = NotesScope::Doc;
                                    }
                                    if seg_button(ui, p, "未关联", tab_scope == NotesScope::Unbound).clicked()
                                    {
                                        self.notes_scope = NotesScope::Unbound;
                                    }
                                    if seg_button(ui, p, "全部", tab_scope == NotesScope::All).clicked() {
                                        self.notes_scope = NotesScope::All;
                                    }
                                });
                        });
                        if let Some(rel) = &active_rel {
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("当前文档：{rel}")).size(11.0).color(p.faint),
                                )
                                .truncate()
                                .selectable(false),
                            )
                            .on_hover_text(rel);
                        }
                    });

                let mut scope = effective_notes_scope(self.notes_scope, doc_key.as_deref());
                // 切换过滤视图或绑定变化后，当前编辑的笔记若不属于可见范围则先保存并退出编辑；
                // 保存失败就退回全部视图，避免未保存的内容被隐藏
                if scope != NotesScope::All {
                    if let Some(active_id) = self.active_note.as_ref().map(|n| n.id.clone()) {
                        if !note_in_scope(
                            &self.note_bindings,
                            doc_key.as_deref(),
                            scope,
                            &active_id,
                        ) {
                            if self.flush_note_save() {
                                self.clear_active_note();
                            } else {
                                self.notes_scope = NotesScope::All;
                                scope = NotesScope::All;
                            }
                        }
                    }
                }
                let visible_notes =
                    notes_for_scope(&self.notes, &self.note_bindings, doc_key.as_deref(), scope);
                let all_groups = if scope == NotesScope::All {
                    Some(group_notes_for_all(
                        &self.notes,
                        &self.note_bindings,
                        doc_key.as_deref(),
                    ))
                } else {
                    None
                };
                let active_id = self.active_note.as_ref().map(|n| n.id.clone());

                let editing = self.active_note.is_some();
                let list_max_h = if editing {
                    (ui.available_height() * 0.28).max(72.0)
                } else {
                    ui.available_height()
                };

                egui::Frame::new()
                    .inner_margin(Margin { left: 8, right: 8, top: 2, bottom: 8 })
                    .show(ui, |ui| {
                        let mut clicked: Option<String> = None;
                        ScrollArea::vertical()
                            .id_salt("notes_list")
                            .max_height(list_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if scope == NotesScope::All {
                                    if self.notes.is_empty() {
                                        ui.add_space(4.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("还没有笔记，点击右上角「新建」随手记一条。")
                                                    .size(12.5)
                                                    .color(p.faint),
                                            )
                                            .wrap(),
                                        );
                                    } else if let Some(groups) = &all_groups {
                                        show_all_note_groups(
                                            ui,
                                            p,
                                            groups,
                                            doc_key.as_deref(),
                                            active_id.as_deref(),
                                            &self.note_bindings,
                                            &mut clicked,
                                        );
                                    }
                                } else if visible_notes.is_empty() {
                                    ui.add_space(4.0);
                                    let empty = if scope == NotesScope::Doc {
                                        "这篇文档还没有关联笔记，点击右上角「新建」记一条。"
                                    } else {
                                        "没有未关联的笔记。"
                                    };
                                    ui.add(
                                        egui::Label::new(RichText::new(empty).size(12.5).color(p.faint))
                                            .wrap(),
                                    );
                                } else {
                                    show_note_items(
                                        ui,
                                        p,
                                        &visible_notes,
                                        active_id.as_deref(),
                                        &self.note_bindings,
                                        scope == NotesScope::Unbound,
                                        &mut clicked,
                                    );
                                }
                            });
                        if let Some(id) = clicked {
                            self.select_note(&id);
                        }
                    });

                if !editing {
                    return;
                }

                // 列表与编辑区之间的分隔线
                let sep_y = ui.cursor().top();
                ui.painter()
                    .hline(ui.max_rect().x_range(), sep_y, Stroke::new(1.0_f32, p.border));
                ui.add_space(1.0);

                self.note_toolbar(ui, p);
                match self.note_mode {
                    NoteMode::Edit => self.note_editor(ui, p),
                    NoteMode::Preview => self.note_preview(ui, p),
                }
            })
            .response
            .rect
    }

    /// 笔记栏左边界上的自定义拖动柄：只覆盖笔记栏一侧 8px，不遮挡阅读区滚动条。
    fn notes_resize_handle(
        &mut self,
        ui: &mut Ui,
        p: &Palette,
        notes_rect: egui::Rect,
        max_width: f32,
        default_width: f32,
        save: impl FnOnce(&Settings) -> Result<(), String>,
    ) {
        let hit_rect = egui::Rect::from_min_max(
            egui::pos2(notes_rect.left(), notes_rect.top()),
            egui::pos2(
                (notes_rect.left() + 8.0).min(notes_rect.right()),
                notes_rect.bottom(),
            ),
        );
        let resp = ui
            .interact(hit_rect, Id::new("notes_resize"), Sense::drag())
            .on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
        // 拖到窗口外松手、或拖动中窗口失焦时，egui 收不到松手事件，这里主动结束拖动并落盘
        let pointer_lost = resp.dragged() && !ui.input(|i| i.focused && i.pointer.has_pointer());
        if pointer_lost {
            ui.ctx().stop_dragging();
        } else {
            // 宽度按「按下时的宽度与指针位置」计算，而不是累加每帧的指针位移：
            // 同一帧可能批量包含按下前的指针跳跃、松手后的其它移动等事件。
            let current =
                resolve_notes_width(self.settings.notes_width, max_width, default_width);
            let pointer_x = ui.input(|i| i.pointer.latest_pos().map(|p| p.x));
            let next_width = if resp.drag_started() {
                let press_x = ui.input(|i| i.pointer.press_origin().map(|p| p.x));
                let press_x = press_x.or(pointer_x);
                let drag = press_x.map(|press_x| NotesDrag {
                    start_width: current,
                    press_x,
                });
                self.notes_drag = drag;
                drag.zip(pointer_x).map(|(drag, x)| {
                    dragged_notes_width(drag.start_width, x - drag.press_x, max_width)
                })
            } else if resp.dragged() {
                let drag = self.notes_drag.or_else(|| {
                    pointer_x.map(|press_x| NotesDrag {
                        start_width: current,
                        press_x,
                    })
                });
                self.notes_drag = drag;
                drag.zip(pointer_x).map(|(drag, x)| {
                    dragged_notes_width(drag.start_width, x - drag.press_x, max_width)
                })
            } else if resp.drag_stopped_by(egui::PointerButton::Primary) {
                // 松手帧可能同时带来松手之后的指针移动（例如脚本紧接着 Park），
                // 必须取主键松开事件本身的位置，而不是帧末的指针位置
                let release_x = ui.input(|i| {
                    i.events.iter().rev().find_map(|e| match e {
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            ..
                        } => Some(pos.x),
                        _ => None,
                    })
                });
                self.notes_drag
                    .take()
                    .zip(release_x)
                    .map(|(drag, x)| {
                        dragged_notes_width(drag.start_width, x - drag.press_x, max_width)
                    })
            } else {
                None
            };
            if let Some(width) = next_width {
                if width != current {
                    self.settings.notes_width = Some(width);
                    self.notes_width_dirty = true;
                    // 本帧面板已按旧宽度绘制，请求下一帧按新宽度重排
                    ui.ctx().request_repaint();
                }
            }
        }
        if pointer_lost || resp.drag_stopped() {
            self.notes_drag = None;
            self.commit_notes_resize(save);
        }
        let stroke = if resp.dragged() && !pointer_lost {
            Stroke::new(2.0_f32, p.accent)
        } else if resp.hovered() {
            Stroke::new(2.0_f32, p.muted)
        } else {
            Stroke::new(1.0_f32, p.border)
        };
        ui.painter()
            .vline(notes_rect.left(), notes_rect.y_range(), stroke);
    }

    fn note_toolbar(&mut self, ui: &mut Ui, p: &Palette) {
        #[derive(Clone, Copy)]
        enum BindAction {
            Bind,
            Unbind,
        }
        let doc_key = self.active_doc_key();
        let active_id = self.active_note.as_ref().map(|n| n.id.clone());
        let active_binding = active_id
            .as_ref()
            .and_then(|id| self.note_bindings.get(id).cloned());
        let bound_current =
            matches!((&active_binding, &doc_key), (Some(bound), Some(key)) if bound == key);
        let current_info = if bound_current {
            format!(
                "已关联到：{}",
                self.active_file.as_deref().unwrap_or("当前文档")
            )
        } else if let Some(bound) = &active_binding {
            format!("已关联到：{}", bound_doc_name(bound))
        } else {
            "未关联文档".to_string()
        };
        let mut bind_action: Option<BindAction> = None;
        egui::Frame::new()
            .inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 8 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    egui::Frame::new()
                        .fill(p.surface_2)
                        .corner_radius(6)
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if seg_button(ui, p, "编辑", self.note_mode == NoteMode::Edit).clicked() {
                                self.set_note_mode(NoteMode::Edit);
                            }
                            if seg_button(ui, p, "预览", self.note_mode == NoteMode::Preview).clicked() {
                                self.set_note_mode(NoteMode::Preview);
                            }
                        });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().button_padding = egui::vec2(8.0, 2.0);
                        let del = egui::Button::new(RichText::new("删除").size(12.0).color(p.danger))
                            .corner_radius(6)
                            .min_size(egui::vec2(0.0, 22.0));
                        if ui.add(del).clicked() {
                            self.confirm_delete = self.active_note.clone();
                        }
                        if !self.note_status.is_empty() {
                            let status = egui::Label::new(RichText::new(&self.note_status).size(11.0).color(p.faint))
                                .truncate()
                                .selectable(false);
                            ui.add(status);
                        }
                    });
                });
                if doc_key.is_some() && active_id.is_some() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().button_padding = egui::vec2(6.0, 1.0);
                            let (label, action) = if bound_current {
                                ("取消关联", BindAction::Unbind)
                            } else if active_binding.is_some() {
                                ("改绑到本文档", BindAction::Bind)
                            } else {
                                ("关联到本文档", BindAction::Bind)
                            };
                            let color = if bound_current { p.muted } else { p.accent };
                            let btn = egui::Button::new(RichText::new(label).size(11.5).color(color))
                                .frame(false)
                                .min_size(egui::vec2(0.0, 20.0));
                            if ui
                                .add(btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                bind_action = Some(action);
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                let label = ui.add(
                                    egui::Label::new(
                                        RichText::new(&current_info).size(11.0).color(p.faint),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                                if let Some(bound) = &active_binding {
                                    label.on_hover_text(bound);
                                }
                            });
                        });
                    });
                }
            });
        if let Some(action) = bind_action {
            match action {
                BindAction::Bind => self.bind_active_note_to_current_doc(),
                BindAction::Unbind => self.unbind_active_note(),
            }
        }
    }

    fn note_editor(&mut self, ui: &mut Ui, p: &Palette) {
        let avail = ui.available_size();
        let margin = Margin { left: 14, right: 14, top: 6, bottom: 18 };
        // 每条笔记独立的 TextEdit 状态，避免切换笔记后撤销栈把上一条笔记的内容写进当前笔记
        let note_id = self
            .active_note
            .as_ref()
            .map(|n| n.id.as_str())
            .unwrap_or("");
        let resp = ui.add_sized(
            avail,
            TextEdit::multiline(&mut self.note_content)
                .id_salt(("note_textarea", note_id))
                .frame(egui::Frame::NONE.inner_margin(margin))
                .font(FontId::new(13.0, FontFamily::Monospace))
                .margin(margin)
                .hint_text(RichText::new("随手记点什么…（支持 Markdown）").color(p.faint)),
        );
        if self.focus_editor {
            self.focus_editor = false;
            resp.request_focus();
        }
        if resp.changed() {
            self.on_note_edited();
        }
        if resp.lost_focus() && self.note_dirty {
            self.flush_note_save();
        }
    }

    fn note_preview(&mut self, ui: &mut Ui, p: &Palette) {
        let content = self.note_content.clone();
        let links = core::extract_links(&content);
        let image_scheme = self
            .notes_dir
            .as_ref()
            .map(|dir| core::path_to_file_uri(dir));
        let avail = ui.available_size();
        let clicked: Option<String>;
        {
            let cache = &mut self.note_cache;
            for url in &links {
                cache.add_link_hook(url.clone());
            }
            egui::Frame::new()
                .inner_margin(Margin { left: 14, right: 14, top: 4, bottom: 20 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt("note_preview")
                        .max_height((avail.y - 24.0).max(48.0))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            apply_note_preview_text_styles(ui);
                            if content.trim().is_empty() {
                                ui.label(RichText::new("（空白笔记）").size(12.5).color(p.faint));
                            } else {
                                let mut viewer =
                                    CommonMarkViewer::new().max_image_width(Some(220));
                                if let Some(scheme) = &image_scheme {
                                    viewer = viewer.default_implicit_uri_scheme(scheme.as_str());
                                }
                                viewer.show(ui, cache, &content);
                            }
                        });
                });
            clicked = links
                .iter()
                .find(|u| cache.get_link_hook(u) == Some(true))
                .cloned();
        }
        if let Some(href) = clicked {
            if core::is_external_link(&href) {
                if let Err(e) = open::that_detached(&href) {
                    self.toast(format!("无法打开链接：{e}"));
                }
            }
        }
    }

    fn confirm_modal(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some(note) = self.confirm_delete.clone() else { return };
        let resp = egui::Modal::new(Id::new("confirm_delete")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.label(
                RichText::new(format!("确定删除笔记「{}」吗？删除后无法恢复。", note.title))
                    .size(14.0)
                    .color(p.text),
            );
            ui.add_space(16.0);
            let mut action = 0u8;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let del = egui::Button::new(RichText::new("删除").size(13.0).color(p.on_accent))
                    .fill(p.danger)
                    .stroke(Stroke::NONE)
                    .corner_radius(6)
                    .min_size(egui::vec2(68.0, 30.0));
                if ui.add(del).clicked() {
                    action = 2;
                }
                let cancel = egui::Button::new(RichText::new("取消").size(13.0).color(p.text))
                    .corner_radius(6)
                    .min_size(egui::vec2(68.0, 30.0));
                if ui.add(cancel).clicked() {
                    action = 1;
                }
            });
            action
        });
        if resp.inner == 2 {
            self.delete_active_note();
            self.confirm_delete = None;
        } else if resp.inner == 1 || resp.should_close() {
            self.confirm_delete = None;
        }
    }

    fn toast_overlay(&mut self, ctx: &egui::Context, p: &Palette) {
        let Some((msg, _)) = &self.toast else { return };
        egui::Area::new(Id::new("toast"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, egui::vec2(0.0, -22.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(p.text)
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(16, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(560.0);
                        ui.add(egui::Label::new(RichText::new(msg).size(13.0).color(p.surface)).wrap());
                    });
            });
    }
}

impl egui_software_backend::App for MyViewer {
    fn ui(&mut self, ui: &mut egui::Ui, _backend: &mut SoftwareBackend) {
        let ctx = ui.ctx().clone();
        // 未保存主题偏好时跟随系统运行中切换（首帧初始值由 core::system_dark_mode 提供）
        if self.settings.theme.is_none() {
            if let Some(theme) = ctx.system_theme() {
                self.theme = theme;
            }
        }
        if self.applied_theme != Some(self.theme) {
            self.apply_theme(&ctx);
        }
        self.tick(&ctx);
        let (dropped_files, drop_pos) = self.begin_external_drag(&ctx);

        if self.active_note.is_some()
            && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S))
        {
            self.flush_note_save();
        }

        let p = palette(self.theme);
        let search_rect = self.topbar(ui, &p);

        // 顶栏切换按钮可能刚改了 show_files / show_notes，布局参数必须在顶栏之后计算
        let content_width = ctx.content_rect().width();
        let m = layout_metrics(content_width);
        let notes_max = notes_max_width(content_width, m, self.settings.show_files);
        let notes_width =
            resolve_notes_width(self.settings.notes_width, notes_max, m.default_notes_width);

        if self.settings.show_files {
            self.files_panel(ui, &p, m.left_width);
        } else {
            self.drop_zones.clear();
        }
        let notes_rect = if self.settings.show_notes {
            Some(self.notes_panel(ui, &p, notes_width))
        } else {
            None
        };
        self.reader_panel(ui, &p, m);
        if let Some(rect) = notes_rect {
            self.notes_resize_handle(
                ui,
                &p,
                rect,
                notes_max,
                m.default_notes_width,
                core::save_settings,
            );
        }

        let had_drop = !dropped_files.is_empty();
        self.finish_external_drop(drop_pos, dropped_files);
        if had_drop {
            ctx.request_repaint();
        }
        self.drag_overlay(&ctx, &p);
        self.search_overlay(&ctx, &p, search_rect);
        self.confirm_modal(&ctx, &p);
        self.toast_overlay(&ctx, &p);
    }

    fn on_exit(&mut self, _ctx: &egui::Context) {
        // 关闭窗口前把防抖中的笔记落盘，避免丢失最后几个字
        self.flush_note_save();
        self.commit_notes_resize(core::save_settings);
    }
}

// ---------- 纯函数与小部件 ----------

/// 搜索命中的已打开文档：`snippet` 为内容命中时的摘要行（标题命中但内容未命中时为 None）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct SearchHit {
    root: PathBuf,
    rel: String,
    snippet: Option<String>,
}

fn search_open_folders(folders: &[OpenFolder], query_lower: &str) -> Vec<SearchHit> {
    if query_lower.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for folder in folders {
        for rel in &folder.files {
            let title_hit = rel.to_lowercase().contains(query_lower);
            let content = core::read_markdown(&folder.path.join(rel)).unwrap_or_default();
            let content_hit = content.to_lowercase().contains(query_lower);
            if title_hit || content_hit {
                hits.push(SearchHit {
                    root: folder.path.clone(),
                    rel: rel.clone(),
                    snippet: content_hit.then(|| search_snippet(&content, query_lower)),
                });
            }
        }
    }
    hits
}

fn search_snippet(content: &str, query_lower: &str) -> String {
    let Some(line) = content.lines().find(|l| l.to_lowercase().contains(query_lower)) else {
        return String::new();
    };
    let line = line.trim();
    let lower = line.to_lowercase();
    let Some(match_byte) = lower.find(query_lower) else {
        return truncate_chars(line, 72);
    };
    if lower.len() != line.len() {
        return truncate_chars(line, 72);
    }
    let chars: Vec<char> = line.chars().collect();
    let match_char = line[..match_byte].chars().count();
    let query_chars = query_lower.chars().count();
    let context = 18usize;
    let start = match_char.saturating_sub(context);
    let end = (match_char + query_chars + context).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for c in &chars[start..end] {
        out.push(if *c == '\t' { ' ' } else { *c });
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}

fn match_ranges(text: &str, query_lower: &str) -> Vec<(usize, usize)> {
    if query_lower.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut from = 0;
    while let Some(pos) = lower[from..].find(query_lower) {
        let start = from + pos;
        let end = start + query_lower.len();
        ranges.push((start, end));
        from = end;
    }
    ranges
}

fn highlight_job(
    text: &str,
    query_lower: &str,
    font_size: f32,
    base: Color32,
    highlight: Color32,
    highlight_bg: Color32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font_id = FontId::proportional(font_size);
    let ranges = match_ranges(text, query_lower);
    let mut pos = 0;
    for (start, end) in ranges {
        if start > pos {
            job.append(
                &text[pos..start],
                0.0,
                TextFormat { font_id: font_id.clone(), color: base, ..Default::default() },
            );
        }
        job.append(
            &text[start..end],
            0.0,
            TextFormat {
                font_id: font_id.clone(),
                color: highlight,
                background: highlight_bg,
                ..Default::default()
            },
        );
        pos = end;
    }
    if pos < text.len() {
        job.append(
            &text[pos..],
            0.0,
            TextFormat { font_id, color: base, ..Default::default() },
        );
    }
    job
}

fn search_result_height(hit: &SearchHit) -> f32 {
    if hit.snippet.is_some() { 44.0 } else { 30.0 }
}

fn search_result_item(
    ui: &mut Ui,
    p: &Palette,
    hit: &SearchHit,
    query_lower: &str,
    active: bool,
) -> egui::Response {
    let width = ui.available_width();
    let height = search_result_height(hit);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, p.surface_hover);
    }
    let title_color = if active { p.accent } else { p.text };
    let title_job = highlight_job(
        &hit.rel,
        query_lower,
        13.0,
        title_color,
        p.accent,
        p.accent_soft,
    );
    let text_rect = rect.shrink2(egui::vec2(8.0, 0.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::top_down(Align::LEFT)),
    );
    child.spacing_mut().item_spacing.y = 0.0;
    if hit.snippet.is_some() {
        child.add_space(4.0);
        child.add(egui::Label::new(title_job).truncate().selectable(false));
        if let Some(snippet) = &hit.snippet {
            let snippet_job = highlight_job(
                snippet,
                query_lower,
                11.5,
                if active { p.muted } else { p.faint },
                p.accent,
                p.accent_soft,
            );
            child.add(egui::Label::new(snippet_job).truncate().selectable(false));
        }
    } else {
        child.add_space(6.0);
        child.add(egui::Label::new(title_job).truncate().selectable(false));
    }
    let tip = hit.root.join(&hit.rel).to_string_lossy().into_owned();
    resp.on_hover_text(tip)
}

/// 文件树一行的外部拖入命中区；`folder` 是所属根文件夹，`dir` 是松手后导入的目标相对目录（空串表示根目录）。
#[derive(Debug, Clone, PartialEq)]
struct DropZone {
    rect: egui::Rect,
    folder: PathBuf,
    dir: String,
}

/// 外部拖入松手后的目标：已打开文件夹时导入到指定根的相对目录，
/// 未打开文件夹时导入到应用数据目录下的默认文档库。
#[derive(Debug, Clone, PartialEq, Eq)]
enum DropTarget {
    ImportDir { folder: PathBuf, dir: String },
    DefaultLibrary,
}

/// 拖动窗口外文件经过窗口时的跟随预览与当前目标层。
#[derive(Debug, Clone, PartialEq)]
struct DragPreview {
    pos: egui::Pos2,
    target: Option<DropTarget>,
    name: String,
    count: usize,
}

fn parent_rel_dir(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn drop_target_at(pos: egui::Pos2, zones: &[DropZone]) -> Option<DropTarget> {
    for zone in zones {
        if zone.rect.expand2(egui::vec2(0.0, 1.0)).contains(pos) {
            return Some(DropTarget::ImportDir {
                folder: zone.folder.clone(),
                dir: zone.dir.clone(),
            });
        }
    }
    None
}

fn same_folder(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn closed_key(root: &Path) -> String {
    root.to_string_lossy().into_owned()
}

/// `rel` 等于 `closed` 或位于该已关闭目录之下。
fn path_within(rel: &str, closed: &str) -> bool {
    rel == closed
        || rel
            .strip_prefix(closed)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn is_closed_path(closed: &[String], rel: &str) -> bool {
    closed.iter().any(|c| path_within(rel, c))
}

fn scan_folder_filtered(
    dir: &Path,
    closed: &BTreeMap<String, Vec<String>>,
) -> std::io::Result<Vec<String>> {
    let mut files = core::scan_markdown(dir)?;
    if let Some(list) = closed.get(&closed_key(dir)) {
        files.retain(|rel| !is_closed_path(list, rel));
    }
    Ok(files)
}

/// `path` 位于 `root` 内部时返回以 `/` 分隔的相对路径（不含 root 自身）。
fn relative_inside(root: &Path, path: &Path) -> Option<String> {
    let root = std::fs::canonicalize(root).ok()?;
    let path = std::fs::canonicalize(path).ok()?;
    let rel = path.strip_prefix(&root).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// 取消覆盖 `rel` 的关闭项；返回是否有变化。
fn unhide_closed_item(
    closed: &mut BTreeMap<String, Vec<String>>,
    key: &str,
    rel: &str,
) -> bool {
    let Some(list) = closed.get_mut(key) else {
        return false;
    };
    let before = list.len();
    list.retain(|c| !path_within(rel, c));
    let changed = list.len() != before;
    if list.is_empty() {
        closed.remove(key);
    }
    changed
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn take_saved_folders(settings: &mut Settings) -> Vec<String> {
    let folders = if !settings.open_folders.is_empty() {
        std::mem::take(&mut settings.open_folders)
    } else {
        settings.last_folder.take().into_iter().collect()
    };
    settings.last_folder = None;
    folders
}

#[cfg(target_os = "windows")]
fn external_drag_cursor_pos(ctx: &egui::Context) -> Option<egui::Pos2> {
    use std::ffi::c_void;
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetCursorPos(lp_point: *mut Point) -> i32;
        fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
        fn ClientToScreen(hwnd: *mut c_void, lp_point: *mut Point) -> i32;
    }
    let mut pt = Point { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return None;
    }
    // 软件渲染后端没有填充 ViewportInfo::inner_rect，按窗口标题找到窗口再换算客户区坐标
    let title: Vec<u16> = "小MD XiaoMD".encode_utf16().chain(std::iter::once(0)).collect();
    let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
    if hwnd.is_null() {
        return None;
    }
    let mut origin = Point { x: 0, y: 0 };
    if unsafe { ClientToScreen(hwnd, &mut origin) } == 0 {
        return None;
    }
    let ppp = ctx.input(|i| i.pixels_per_point).max(0.01);
    Some(egui::pos2(
        (pt.x - origin.x) as f32 / ppp,
        (pt.y - origin.y) as f32 / ppp,
    ))
}

#[cfg(not(target_os = "windows"))]
fn external_drag_cursor_pos(ctx: &egui::Context) -> Option<egui::Pos2> {
    ctx.input(|i| i.pointer.latest_pos())
}

/// 文件树节点：目录可逐级折叠，文件保留相对路径用于打开和提示。
#[derive(Debug, Clone, PartialEq)]
enum FileNode {
    Dir {
        name: String,
        path: String,
        children: Vec<FileNode>,
    },
    File {
        name: String,
        rel: String,
    },
}

fn compare_names(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn build_file_tree(files: &[String]) -> Vec<FileNode> {
    fn insert(nodes: &mut Vec<FileNode>, parent: &str, parts: &[&str], rel: &str) {
        let Some((first, rest)) = parts.split_first() else {
            return;
        };
        if rest.is_empty() {
            nodes.push(FileNode::File {
                name: (*first).to_string(),
                rel: rel.to_string(),
            });
            return;
        }
        let path = if parent.is_empty() {
            (*first).to_string()
        } else {
            format!("{parent}/{first}")
        };
        let index = match nodes
            .iter()
            .position(|node| matches!(node, FileNode::Dir { name, .. } if name == first))
        {
            Some(index) => index,
            None => {
                nodes.push(FileNode::Dir {
                    name: (*first).to_string(),
                    path: path.clone(),
                    children: Vec::new(),
                });
                nodes.len() - 1
            }
        };
        if let FileNode::Dir { children, .. } = &mut nodes[index] {
            insert(children, &path, rest, rel);
        }
    }

    fn sort(nodes: &mut [FileNode]) {
        nodes.sort_by(|a, b| match (a, b) {
            (FileNode::Dir { name: a, .. }, FileNode::Dir { name: b, .. })
            | (FileNode::File { name: a, .. }, FileNode::File { name: b, .. }) => compare_names(a, b),
            (FileNode::Dir { .. }, FileNode::File { .. }) => std::cmp::Ordering::Less,
            (FileNode::File { .. }, FileNode::Dir { .. }) => std::cmp::Ordering::Greater,
        });
        for node in nodes {
            if let FileNode::Dir { children, .. } = node {
                sort(children);
            }
        }
    }

    let mut tree = Vec::new();
    for rel in files {
        let parts: Vec<&str> = rel.split('/').collect();
        insert(&mut tree, "", &parts, rel);
    }
    sort(&mut tree);
    tree
}

fn is_default_library_folder(folder: &OpenFolder, default_library: Option<&Path>) -> bool {
    default_library.is_some_and(|library| same_folder(&folder.path, library))
}

#[allow(clippy::too_many_arguments)]
fn show_library_root(
    ui: &mut Ui,
    p: &Palette,
    folders: &[OpenFolder],
    default_library: Option<&Path>,
    active_root: Option<&Path>,
    active_file: Option<&str>,
    clicked: &mut Option<(PathBuf, String)>,
    close_root: &mut Option<PathBuf>,
    close_item: &mut Option<(PathBuf, String)>,
    zones: &mut Vec<DropZone>,
    drag_target: Option<&DropTarget>,
) {
    let row_width = ui.available_width();
    let response = egui::CollapsingHeader::new(
        RichText::new("library")
            .size(13.0)
            .color(p.text)
            .strong(),
    )
    .id_salt("library_root")
    .default_open(true)
    .show(ui, |ui| {
        if folders.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new("尚未打开文件夹").size(12.5).color(p.faint));
            return;
        }
        for (index, folder) in folders.iter().enumerate() {
            if index > 0 {
                ui.add_space(4.0);
                let y = ui.cursor().top();
                ui.painter()
                    .hline(ui.max_rect().x_range(), y, Stroke::new(1.0_f32, p.border));
                ui.add_space(4.0);
            }
            if is_default_library_folder(folder, default_library) {
                show_folder_contents(
                    ui,
                    p,
                    folder,
                    active_root,
                    active_file,
                    clicked,
                    close_item,
                    zones,
                    drag_target,
                );
            } else {
                show_folder_root(
                    ui,
                    p,
                    folder,
                    active_root,
                    active_file,
                    clicked,
                    close_root,
                    close_item,
                    zones,
                    drag_target,
                );
            }
        }
    });
    let library_root = folders
        .iter()
        .find(|f| is_default_library_folder(f, default_library));
    if let Some(folder) = library_root {
        let rect = response.header_response.rect;
        let row_rect = egui::Rect::from_min_size(rect.min, egui::vec2(row_width, rect.height()));
        zones.push(DropZone {
            rect: row_rect,
            folder: folder.path.clone(),
            dir: String::new(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn show_folder_contents(
    ui: &mut Ui,
    p: &Palette,
    folder: &OpenFolder,
    active_root: Option<&Path>,
    active_file: Option<&str>,
    clicked: &mut Option<(PathBuf, String)>,
    close_item: &mut Option<(PathBuf, String)>,
    zones: &mut Vec<DropZone>,
    drag_target: Option<&DropTarget>,
) {
    let root = folder.path.as_path();
    if folder.files.is_empty() {
        ui.add_space(2.0);
        ui.label(
            RichText::new("没有可显示的 Markdown 文件")
                .size(12.0)
                .color(p.faint),
        );
    } else {
        let tree = build_file_tree(&folder.files);
        show_file_tree(
            ui,
            p,
            root,
            &tree,
            active_root,
            active_file,
            clicked,
            close_item,
            zones,
            drag_target,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn show_folder_root(
    ui: &mut Ui,
    p: &Palette,
    folder: &OpenFolder,
    active_root: Option<&Path>,
    active_file: Option<&str>,
    clicked: &mut Option<(PathBuf, String)>,
    close_root: &mut Option<PathBuf>,
    close_item: &mut Option<(PathBuf, String)>,
    zones: &mut Vec<DropZone>,
    drag_target: Option<&DropTarget>,
) {
    let root = folder.path.as_path();
    let target = matches!(
        drag_target,
        Some(DropTarget::ImportDir { folder: target_root, dir })
            if target_root.as_path() == root && dir.is_empty()
    );
    let color = if target { p.accent } else { p.text };
    let row_width = ui.available_width();
    let section_top = ui.cursor().top();
    let response = egui::CollapsingHeader::new(
        RichText::new(folder_name(root))
            .size(13.0)
            .color(color)
            .strong(),
    )
    .id_salt(("root", root.as_os_str()))
    .default_open(true)
    .show(ui, |ui| {
        show_folder_contents(
            ui,
            p,
            folder,
            active_root,
            active_file,
            clicked,
            close_item,
            zones,
            drag_target,
        );
    });
    let rect = response.header_response.rect;
    let row_rect = egui::Rect::from_min_size(rect.min, egui::vec2(row_width, rect.height()));
    let path_tip = format!("{}\n右键可关闭此文件夹", root.to_string_lossy());
    let header = response.header_response.on_hover_text(path_tip);
    header.context_menu(|ui| {
        if ui.button("关闭此文件夹").clicked() {
            *close_root = Some(folder.path.clone());
            ui.close();
        }
    });
    zones.push(DropZone {
        rect: row_rect,
        folder: folder.path.clone(),
        dir: String::new(),
    });
    if target {
        ui.painter().hline(
            row_rect.x_range(),
            row_rect.bottom() + 1.0,
            Stroke::new(2.0_f32, p.accent),
        );
    }
    let section_bottom = ui.cursor().top();
    if section_bottom > section_top {
        zones.push(DropZone {
            rect: egui::Rect::from_min_max(
                egui::pos2(ui.max_rect().left(), section_top),
                egui::pos2(ui.max_rect().right(), section_bottom),
            ),
            folder: folder.path.clone(),
            dir: String::new(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn show_file_tree(
    ui: &mut Ui,
    p: &Palette,
    root: &Path,
    nodes: &[FileNode],
    active_root: Option<&Path>,
    active_file: Option<&str>,
    clicked: &mut Option<(PathBuf, String)>,
    close_item: &mut Option<(PathBuf, String)>,
    zones: &mut Vec<DropZone>,
    drag_target: Option<&DropTarget>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for node in nodes {
        match node {
            FileNode::File { name, rel } => {
                let active =
                    active_root == Some(root) && active_file == Some(rel.as_str());
                let resp = list_item(ui, p, name, active, Some(rel), 0.0);
                resp.context_menu(|ui| {
                    if ui.button("关闭此文件").clicked() {
                        *close_item = Some((root.to_path_buf(), rel.clone()));
                        ui.close();
                    }
                });
                zones.push(DropZone {
                    rect: resp.rect,
                    folder: root.to_path_buf(),
                    dir: parent_rel_dir(rel).to_string(),
                });
                if resp.clicked() {
                    *clicked = Some((root.to_path_buf(), rel.clone()));
                }
            }
            FileNode::Dir { name, path, children } => {
                let target = matches!(
                    drag_target,
                    Some(DropTarget::ImportDir { folder: target_root, dir })
                        if target_root.as_path() == root && dir == path
                );
                let color = if target { p.accent } else { p.muted };
                let row_width = ui.available_width();
                let response = egui::CollapsingHeader::new(RichText::new(name).size(12.0).color(color))
                    .id_salt(("dir", root.as_os_str(), path.as_str()))
                    .default_open(true)
                    .show(ui, |ui| {
                        show_file_tree(
                            ui,
                            p,
                            root,
                            children,
                            active_root,
                            active_file,
                            clicked,
                            close_item,
                            zones,
                            drag_target,
                        );
                    });
                let rect = response.header_response.rect;
                // 折叠头只占文字宽度，拖入命中与高亮下划线按整行计算
                let row_rect = egui::Rect::from_min_size(rect.min, egui::vec2(row_width, rect.height()));
                let header = response.header_response.on_hover_text(format!("{path}\n右键可关闭此文件夹"));
                header.context_menu(|ui| {
                    if ui.button("关闭此文件夹").clicked() {
                        *close_item = Some((root.to_path_buf(), path.clone()));
                        ui.close();
                    }
                });
                zones.push(DropZone {
                    rect: row_rect,
                    folder: root.to_path_buf(),
                    dir: path.clone(),
                });
                if target {
                    ui.painter().hline(
                        row_rect.x_range(),
                        row_rect.bottom() + 1.0,
                        Stroke::new(2.0_f32, p.accent),
                    );
                }
            }
        }
    }
}

fn list_item(
    ui: &mut Ui,
    p: &Palette,
    text: &str,
    active: bool,
    tooltip: Option<&str>,
    indent: f32,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 28.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if active {
        ui.painter().rect_filled(rect, 6.0, p.accent_soft);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, p.surface_hover);
    }
    let color = if active { p.accent } else { p.text };
    let text_rect = rect.shrink2(egui::vec2(8.0 + indent, 0.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.add(
        egui::Label::new(RichText::new(text).size(13.5).color(color))
            .truncate()
            .selectable(false),
    );
    match tooltip {
        Some(tip) => resp.on_hover_text(tip),
        None => resp,
    }
}

fn effective_notes_scope(scope: NotesScope, doc_key: Option<&str>) -> NotesScope {
    if scope == NotesScope::Doc && doc_key.is_none() {
        NotesScope::All
    } else {
        scope
    }
}

fn doc_key_is_live(key: &str) -> bool {
    std::path::Path::new(key).is_file()
}

fn doc_key_name(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

fn note_is_unbound(bindings: &core::NoteBindings, id: &str) -> bool {
    match bindings.get(id) {
        Some(key) => !doc_key_is_live(key),
        None => true,
    }
}

fn note_in_scope(
    bindings: &core::NoteBindings,
    doc_key: Option<&str>,
    scope: NotesScope,
    id: &str,
) -> bool {
    match scope {
        NotesScope::All => true,
        NotesScope::Doc => matches!(
            (bindings.get(id), doc_key),
            (Some(bound), Some(key)) if bound.as_str() == key
        ),
        NotesScope::Unbound => note_is_unbound(bindings, id),
    }
}

fn notes_for_scope(
    notes: &[NoteMeta],
    bindings: &core::NoteBindings,
    doc_key: Option<&str>,
    scope: NotesScope,
) -> Vec<NoteMeta> {
    match (scope, doc_key) {
        (NotesScope::Doc, Some(key)) => notes
            .iter()
            .filter(|n| bindings.get(&n.id).is_some_and(|d| d.as_str() == key))
            .cloned()
            .collect(),
        (NotesScope::Unbound, _) => notes
            .iter()
            .filter(|n| note_is_unbound(bindings, &n.id))
            .cloned()
            .collect(),
        _ => notes.to_vec(),
    }
}

fn note_badge(bindings: &core::NoteBindings, id: &str) -> Option<String> {
    bindings.get(id).map(|key| {
        if doc_key_is_live(key) {
            format!("关联：{}", doc_key_name(key))
        } else {
            format!("关联已失效：{}", doc_key_name(key))
        }
    })
}

struct BoundDocGroup {
    key: String,
    notes: Vec<NoteMeta>,
}

#[derive(Default)]
struct AllNotesGroups {
    current: Vec<NoteMeta>,
    others: Vec<BoundDocGroup>,
    unbound: Vec<NoteMeta>,
}

fn group_notes_for_all(
    notes: &[NoteMeta],
    bindings: &core::NoteBindings,
    doc_key: Option<&str>,
) -> AllNotesGroups {
    let mut groups = AllNotesGroups::default();
    for note in notes {
        match bindings.get(&note.id) {
            Some(key) if doc_key.is_some_and(|current| current == key.as_str()) => {
                groups.current.push(note.clone());
            }
            Some(key) if doc_key_is_live(key) => {
                if let Some(group) = groups.others.iter_mut().find(|g| g.key == *key) {
                    group.notes.push(note.clone());
                } else {
                    groups.others.push(BoundDocGroup {
                        key: key.clone(),
                        notes: vec![note.clone()],
                    });
                }
            }
            _ => groups.unbound.push(note.clone()),
        }
    }
    groups
}

fn bound_doc_name(key: &str) -> String {
    let name = doc_key_name(key);
    if doc_key_is_live(key) {
        name.to_string()
    } else {
        format!("{name}（已失效）")
    }
}

fn show_note_items(
    ui: &mut Ui,
    p: &Palette,
    notes: &[NoteMeta],
    active_id: Option<&str>,
    bindings: &core::NoteBindings,
    show_badge: bool,
    clicked: &mut Option<String>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for n in notes {
        let active = active_id == Some(n.id.as_str());
        let badge = if show_badge {
            note_badge(bindings, &n.id)
        } else {
            None
        };
        if note_item(ui, p, n, active, badge.as_deref()).clicked() {
            *clicked = Some(n.id.clone());
        }
    }
}

fn show_all_note_groups(
    ui: &mut Ui,
    p: &Palette,
    groups: &AllNotesGroups,
    doc_key: Option<&str>,
    active_id: Option<&str>,
    bindings: &core::NoteBindings,
    clicked: &mut Option<String>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let group_color = p.muted;
    let has_active = |notes: &[NoteMeta]| {
        active_id.is_some_and(|id| notes.iter().any(|n| n.id == id))
    };
    if doc_key.is_some() {
        let active_here = has_active(&groups.current);
        egui::CollapsingHeader::new(
            RichText::new(format!("当前文档（{}）", groups.current.len()))
                .size(12.0)
                .color(group_color)
                .strong(),
        )
        .id_salt(("notes_group", "current"))
        .default_open(true)
        .open(if active_here { Some(true) } else { None })
        .show(ui, |ui| {
            if groups.current.is_empty() {
                ui.label(RichText::new("暂无关联笔记").size(11.5).color(p.faint));
            } else {
                show_note_items(ui, p, &groups.current, active_id, bindings, true, clicked);
            }
        });
        ui.add_space(4.0);
    }
    let other_total: usize = groups.others.iter().map(|g| g.notes.len()).sum();
    let active_in_others = groups.others.iter().any(|g| has_active(&g.notes));
    let other_title = if doc_key.is_some() {
        "其他文档"
    } else {
        "已关联文档"
    };
    egui::CollapsingHeader::new(
        RichText::new(format!("{other_title}（{other_total}）"))
            .size(12.0)
            .color(group_color)
            .strong(),
    )
    .id_salt(("notes_group", "others"))
    .default_open(false)
    .open(if active_in_others { Some(true) } else { None })
    .show(ui, |ui| {
        if groups.others.is_empty() {
            ui.label(RichText::new("暂无已关联文档的笔记").size(11.5).color(p.faint));
        } else {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, doc) in groups.others.iter().enumerate() {
                if i > 0 {
                    ui.add_space(2.0);
                }
                let active_here = has_active(&doc.notes);
                egui::CollapsingHeader::new(
                    RichText::new(format!(
                        "{}（{}）",
                        doc_key_name(&doc.key),
                        doc.notes.len()
                    ))
                    .size(12.0)
                    .color(p.muted),
                )
                .id_salt(("notes_doc_group", doc.key.as_str()))
                .default_open(false)
                .open(if active_here { Some(true) } else { None })
                .show(ui, |ui| {
                    show_note_items(ui, p, &doc.notes, active_id, bindings, true, clicked);
                });
            }
        }
    });
    ui.add_space(4.0);
    let active_in_unbound = has_active(&groups.unbound);
    egui::CollapsingHeader::new(
        RichText::new(format!("未关联（{}）", groups.unbound.len()))
            .size(12.0)
            .color(group_color)
            .strong(),
    )
    .id_salt(("notes_group", "unbound"))
    .default_open(false)
    .open(if active_in_unbound { Some(true) } else { None })
    .show(ui, |ui| {
        if groups.unbound.is_empty() {
            ui.label(RichText::new("暂无未关联笔记").size(11.5).color(p.faint));
        } else {
            show_note_items(ui, p, &groups.unbound, active_id, bindings, true, clicked);
        }
    });
}

fn note_item(
    ui: &mut Ui,
    p: &Palette,
    note: &NoteMeta,
    active: bool,
    badge: Option<&str>,
) -> egui::Response {
    let width = ui.available_width();
    let height = if badge.is_some() { 40.0 } else { 28.0 };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if active {
        ui.painter().rect_filled(rect, 6.0, p.accent_soft);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, p.surface_hover);
    }
    let color = if active { p.accent } else { p.text };
    let time = core::format_time(
        note.updated_at,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
    );
    let text_rect = rect.shrink2(egui::vec2(8.0, 0.0));
    if let Some(badge) = badge {
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(text_rect)
                .layout(Layout::top_down(Align::LEFT)),
        );
        child.spacing_mut().item_spacing.y = 0.0;
        child.add_space(4.0);
        child.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !time.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new(&time).size(11.0).color(p.faint))
                            .selectable(false),
                    );
                    ui.add_space(6.0);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&note.title).size(13.5).color(color))
                            .truncate()
                            .selectable(false),
                    );
                });
            });
        });
        child.add_space(1.0);
        child.add(
            egui::Label::new(RichText::new(badge).size(10.5).color(p.faint))
                .truncate()
                .selectable(false),
        );
    } else {
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(text_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !time.is_empty() {
                ui.add(
                    egui::Label::new(RichText::new(&time).size(11.0).color(p.faint))
                        .selectable(false),
                );
                ui.add_space(6.0);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(RichText::new(&note.title).size(13.5).color(color))
                        .truncate()
                        .selectable(false),
                );
            });
        });
    }
    let tip = match badge {
        Some(badge) => format!("{} · {}", note.title, badge),
        None => note.title.clone(),
    };
    resp.on_hover_text(tip)
}

fn panel_toggle_button(
    ui: &mut Ui,
    p: &Palette,
    text: &str,
    visible: bool,
    tip: &str,
) -> egui::Response {
    let (color, fill) = if visible {
        (p.accent, p.accent_soft)
    } else {
        (p.muted, Color32::TRANSPARENT)
    };
    let btn = egui::Button::new(RichText::new(text).size(13.0).color(color))
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(6)
        .min_size(egui::vec2(40.0, 30.0));
    ui.add(btn)
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip)
}

fn seg_button(ui: &mut Ui, p: &Palette, text: &str, active: bool) -> egui::Response {
    let color = if active { p.text } else { p.muted };
    let fill = if active { p.surface } else { Color32::TRANSPARENT };
    let btn = egui::Button::new(RichText::new(text).size(12.0).color(color))
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(4)
        .min_size(egui::vec2(0.0, 22.0));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app(notes_dir: PathBuf) -> MyViewer {
        let note_bindings_path = notes_dir.join("note_bindings.json");
        MyViewer {
            notes_dir: Some(notes_dir),
            settings: Settings::default(),
            notes_width_dirty: false,
            notes_drag: None,
            theme: Theme::Light,
            applied_theme: Some(Theme::Light),
            image_loader: Arc::new(ImageLoader::default()),
            folders: Vec::new(),
            active_root: None,
            active_file: None,
            doc_markdown: String::new(),
            doc_links: Vec::new(),
            doc_image_scheme: String::new(),
            reader_hint: String::new(),
            doc_cache: CommonMarkCache::default(),
            search_query: String::new(),
            search_results: Vec::new(),
            search_applied_query: String::new(),
            search_dirty: true,
            notes: Vec::new(),
            note_bindings: core::NoteBindings::new(),
            note_bindings_path: Some(note_bindings_path),
            notes_scope: NotesScope::All,
            active_note: None,
            note_content: String::new(),
            note_mode: NoteMode::Edit,
            note_dirty: false,
            note_status: String::new(),
            save_due: None,
            focus_editor: false,
            confirm_delete: None,
            note_cache: CommonMarkCache::default(),
            drop_zones: Vec::new(),
            drag_preview: None,
            toast: None,
        }
    }

    fn open_root(app: &mut MyViewer, path: &Path, files: &[&str]) {
        app.folders.push(OpenFolder {
            path: path.to_path_buf(),
            files: files.iter().map(|f| (*f).to_string()).collect(),
        });
    }

    #[test]
    fn resolve_theme_prefers_saved_theme() {
        assert_eq!(resolve_theme(Some("dark"), Some(false)), Theme::Dark);
        assert_eq!(resolve_theme(Some("light"), Some(true)), Theme::Light);
        assert_eq!(resolve_theme(None, Some(true)), Theme::Dark);
        assert_eq!(resolve_theme(None, Some(false)), Theme::Light);
        assert_eq!(resolve_theme(None, None), Theme::Light);
    }

    #[test]
    fn failed_save_keeps_dirty_content_and_blocks_switching() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let a = core::create_note_in(&dir).unwrap();
        let b = core::create_note_in(&dir).unwrap();
        let mut app = test_app(dir.clone());
        app.notes = vec![a.clone(), b.clone()];
        app.active_note = Some(a.clone());
        app.note_content = "未保存的新内容".into();
        app.note_dirty = true;
        app.save_due = Some(Instant::now());
        std::fs::remove_file(dir.join(&a.id)).unwrap();

        assert!(!app.flush_note_save());
        assert!(app.note_dirty);
        assert_eq!(app.note_status, "保存失败");
        assert_eq!(app.note_content, "未保存的新内容");
        assert!(app.save_due.is_none());

        // 保存失败时切换/新建都应中止，不能静默丢稿
        app.select_note(&b.id);
        assert_eq!(
            app.active_note.as_ref().map(|n| n.id.as_str()),
            Some(a.id.as_str())
        );
        assert_eq!(app.note_content, "未保存的新内容");
        assert!(app.note_dirty);
        app.new_note();
        assert_eq!(app.notes.len(), 2);
        assert_eq!(
            app.active_note.as_ref().map(|n| n.id.as_str()),
            Some(a.id.as_str())
        );

        // 文件恢复后重试保存成功
        std::fs::write(dir.join(&a.id), "").unwrap();
        assert!(app.flush_note_save());
        assert!(!app.note_dirty);
        assert_eq!(app.note_status, "已保存");
        assert_eq!(core::read_note_in(&dir, &a.id).unwrap(), "未保存的新内容");
    }

    #[test]
    fn notes_for_scope_filters_by_document_and_keeps_all() {
        let meta = |id: &str| NoteMeta {
            id: id.into(),
            title: id.into(),
            updated_at: 1,
        };
        let notes = vec![meta("a.md"), meta("b.md"), meta("c.md")];
        let mut bindings = core::NoteBindings::new();
        bindings.insert("a.md".into(), "D:/docs/a.md".into());
        bindings.insert("b.md".into(), "D:/docs/b.md".into());
        let doc = Some("D:/docs/a.md");
        let filtered = notes_for_scope(&notes, &bindings, doc, NotesScope::Doc);
        assert_eq!(
            filtered.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            vec!["a.md"]
        );
        let all = notes_for_scope(&notes, &bindings, doc, NotesScope::All);
        assert_eq!(all.len(), 3);
        // 未打开文档时即使视图标记为 Doc 也回退全部
        assert_eq!(notes_for_scope(&notes, &bindings, None, NotesScope::Doc).len(), 3);
        // 失效/未绑定的文档 key 不匹配任何笔记
        assert!(notes_for_scope(&notes, &bindings, Some("D:/docs/missing.md"), NotesScope::Doc).is_empty());
        assert!(bound_doc_name("D:/docs/missing.md").ends_with("（已失效）"));
    }

    #[test]
    fn notes_scope_unbound_and_grouped_all() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("a.md"), "# A").unwrap();
        std::fs::write(docs.join("b.md"), "# B").unwrap();
        let key_a = core::doc_key(&docs, "a.md");
        let key_b = core::doc_key(&docs, "b.md");
        let meta = |id: &str| NoteMeta {
            id: id.into(),
            title: id.into(),
            updated_at: 1,
        };
        let notes = vec![meta("a-note"), meta("free"), meta("b-note"), meta("stale")];
        let mut bindings = core::NoteBindings::new();
        bindings.insert("a-note".into(), key_a.clone());
        bindings.insert("b-note".into(), key_b.clone());
        bindings.insert("stale".into(), "D:/docs/missing.md".into());
        let ids = |list: Vec<NoteMeta>| list.into_iter().map(|n| n.id).collect::<Vec<_>>();

        assert_eq!(
            ids(notes_for_scope(&notes, &bindings, Some(&key_a), NotesScope::Doc)),
            vec!["a-note"]
        );
        assert_eq!(
            ids(notes_for_scope(&notes, &bindings, Some(&key_a), NotesScope::Unbound)),
            vec!["free", "stale"]
        );
        assert_eq!(
            ids(notes_for_scope(&notes, &bindings, None, NotesScope::Doc)),
            vec!["a-note", "free", "b-note", "stale"]
        );
        assert!(note_in_scope(&bindings, Some(&key_a), NotesScope::Doc, "a-note"));
        assert!(!note_in_scope(&bindings, Some(&key_a), NotesScope::Doc, "free"));
        assert!(note_in_scope(&bindings, Some(&key_a), NotesScope::Unbound, "free"));
        assert!(!note_in_scope(&bindings, Some(&key_a), NotesScope::Unbound, "a-note"));

        let groups = group_notes_for_all(&notes, &bindings, Some(&key_a));
        assert_eq!(ids(groups.current), vec!["a-note"]);
        assert_eq!(groups.others.len(), 1);
        assert_eq!(groups.others[0].key, key_b);
        assert_eq!(ids(groups.others[0].notes.clone()), vec!["b-note"]);
        assert_eq!(ids(groups.unbound), vec!["free", "stale"]);

        // 未打开文档时全部视图没有当前文档分组，有效绑定按文档归入已关联组
        let groups = group_notes_for_all(&notes, &bindings, None);
        assert!(groups.current.is_empty());
        assert_eq!(
            groups
                .others
                .iter()
                .map(|g| g.key.as_str())
                .collect::<Vec<_>>(),
            vec![key_a.as_str(), key_b.as_str()]
        );
        assert_eq!(ids(groups.unbound), vec!["free", "stale"]);

        assert_eq!(
            note_badge(&bindings, "a-note").as_deref(),
            Some("关联：a.md")
        );
        assert_eq!(
            note_badge(&bindings, "stale").as_deref(),
            Some("关联已失效：missing.md")
        );
        assert_eq!(note_badge(&bindings, "free"), None);
    }

    #[test]
    fn new_note_in_unbound_scope_stays_unbound() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("a.md"), "# A").unwrap();
        let mut app = test_app(notes_dir);
        open_root(&mut app, &docs, &["a.md"]);
        app.open_file(&docs, "a.md");
        app.notes_scope = NotesScope::Unbound;

        app.new_note();
        let note = app.active_note.clone().expect("应新建笔记");
        assert!(!app.note_bindings.contains_key(&note.id));
        let doc_key = app.active_doc_key();
        let visible = notes_for_scope(
            &app.notes,
            &app.note_bindings,
            doc_key.as_deref(),
            NotesScope::Unbound,
        );
        assert!(visible.iter().any(|n| n.id == note.id));
        assert!(app.active_note.is_some());

        // 未关联视图里关联到当前文档后，笔记离开该视图并退出编辑
        app.bind_active_note_to_current_doc();
        assert!(app.note_bindings.contains_key(&note.id));
        assert!(app.active_note.is_none());
        let groups = group_notes_for_all(&app.notes, &app.note_bindings, doc_key.as_deref());
        assert!(groups.current.iter().any(|n| n.id == note.id));
    }

    #[test]
    fn opening_document_binds_new_note_and_switch_filters_notes() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs_dir = tmp.path().join("docs");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&docs_dir).unwrap();
        std::fs::write(docs_dir.join("a.md"), "# A").unwrap();
        std::fs::write(docs_dir.join("b.md"), "# B").unwrap();
        let mut app = test_app(notes_dir.clone());
        open_root(&mut app, &docs_dir, &["a.md", "b.md"]);

        app.open_file(&docs_dir, "a.md");
        assert_eq!(app.notes_scope, NotesScope::Doc);
        app.new_note();
        let first = app.active_note.clone().unwrap();
        let key_a = core::doc_key(&docs_dir, "a.md");
        assert_eq!(bound_doc_name(&key_a), "a.md");
        assert_eq!(
            app.note_bindings.get(&first.id).map(String::as_str),
            Some(key_a.as_str())
        );
        // 绑定立即落盘
        assert_eq!(
            core::load_note_bindings(&notes_dir.join("note_bindings.json")),
            app.note_bindings
        );
        assert_eq!(
            notes_for_scope(&app.notes, &app.note_bindings, Some(&key_a), NotesScope::Doc).len(),
            1
        );

        // 切换文档：清空编辑态，本文档视图只显示新文档关联的笔记（暂无）
        app.open_file(&docs_dir, "b.md");
        assert_eq!(app.active_file.as_deref(), Some("b.md"));
        assert!(app.active_note.is_none());
        assert_eq!(app.notes_scope, NotesScope::Doc);
        let key_b = core::doc_key(&docs_dir, "b.md");
        assert!(
            notes_for_scope(&app.notes, &app.note_bindings, Some(&key_b), NotesScope::Doc).is_empty()
        );
        app.new_note();
        let second = app.active_note.clone().unwrap();
        assert_eq!(
            app.note_bindings.get(&second.id).map(String::as_str),
            Some(key_b.as_str())
        );
        assert_eq!(
            notes_for_scope(&app.notes, &app.note_bindings, Some(&key_b), NotesScope::Doc).len(),
            1
        );

        // 关闭文档回到全部视图
        app.close_file();
        assert!(app.active_file.is_none());
        assert_eq!(app.notes_scope, NotesScope::All);
        assert!(app.active_note.is_none());
        assert_eq!(
            notes_for_scope(&app.notes, &app.note_bindings, None, NotesScope::All).len(),
            2
        );
    }

    #[test]
    fn binding_actions_rebind_unbind_and_delete_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs_dir = tmp.path().join("docs");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&docs_dir).unwrap();
        std::fs::write(docs_dir.join("a.md"), "# A").unwrap();
        std::fs::write(docs_dir.join("b.md"), "# B").unwrap();
        let mut app = test_app(notes_dir.clone());
        open_root(&mut app, &docs_dir, &["a.md", "b.md"]);
        app.open_file(&docs_dir, "a.md");
        app.new_note();
        let note = app.active_note.clone().unwrap();
        let key_a = core::doc_key(&docs_dir, "a.md");
        let key_b = core::doc_key(&docs_dir, "b.md");

        // 改绑到当前文档
        app.open_file(&docs_dir, "b.md");
        app.select_note(&note.id);
        assert!(app.note_bindings.get(&note.id).is_some_and(|k| k == &key_a));
        app.bind_active_note_to_current_doc();
        assert!(app.note_bindings.get(&note.id).is_some_and(|k| k == &key_b));
        assert_eq!(
            core::load_note_bindings(&notes_dir.join("note_bindings.json")),
            app.note_bindings
        );

        // 在本文档视图取消关联：退出编辑，但笔记保留
        app.notes_scope = NotesScope::Doc;
        app.unbind_active_note();
        assert!(app.note_bindings.get(&note.id).is_none());
        assert!(app.active_note.is_none());
        assert_eq!(app.notes.len(), 1);

        // 重新关联后删除笔记，应同步清理绑定索引
        app.notes_scope = NotesScope::All;
        app.select_note(&note.id);
        app.bind_active_note_to_current_doc();
        assert!(app.note_bindings.contains_key(&note.id));
        app.delete_active_note();
        assert!(!app.note_bindings.contains_key(&note.id));
        assert!(app.notes.is_empty());
        assert!(core::load_note_bindings(&notes_dir.join("note_bindings.json")).is_empty());
        assert!(!notes_dir.join(&note.id).exists());
    }

    #[test]
    fn new_note_rolls_back_when_binding_save_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs_dir = tmp.path().join("docs");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&docs_dir).unwrap();
        std::fs::write(docs_dir.join("a.md"), "# A").unwrap();
        let mut app = test_app(notes_dir.clone());
        open_root(&mut app, &docs_dir, &["a.md"]);
        app.open_file(&docs_dir, "a.md");
        // 绑定索引路径指向目录，使原子 rename 失败
        let blocked = notes_dir.join("blocked");
        std::fs::create_dir_all(&blocked).unwrap();
        app.note_bindings_path = Some(blocked);

        app.new_note();
        assert!(app.notes.is_empty());
        assert!(app.active_note.is_none());
        assert!(app.note_bindings.is_empty());
        assert!(core::list_notes_in(&notes_dir).unwrap().is_empty());
        assert!(app
            .toast
            .as_ref()
            .is_some_and(|(msg, _)| msg.contains("保存笔记绑定失败")));
    }

    #[test]
    fn document_switch_flushes_dirty_note_and_aborts_on_save_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs_dir = tmp.path().join("docs");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&docs_dir).unwrap();
        std::fs::write(docs_dir.join("a.md"), "# A").unwrap();
        std::fs::write(docs_dir.join("b.md"), "# B").unwrap();
        let mut app = test_app(notes_dir.clone());
        open_root(&mut app, &docs_dir, &["a.md", "b.md"]);
        app.open_file(&docs_dir, "a.md");
        app.new_note();
        let note_id = app.active_note.clone().unwrap().id;
        app.note_content = "未保存内容".into();
        app.note_dirty = true;
        app.save_due = Some(Instant::now());

        // 让保存失败：切换应中止，保留原文档与未保存内容
        std::fs::remove_dir_all(&notes_dir).unwrap();
        app.open_file(&docs_dir, "b.md");
        assert_eq!(app.active_file.as_deref(), Some("a.md"));
        assert!(app.active_note.is_some());
        assert!(app.note_dirty);
        assert_eq!(app.note_content, "未保存内容");

        // 恢复目录后切换成功：先保存旧笔记，再打开新文档并退出笔记编辑态
        std::fs::create_dir_all(&notes_dir).unwrap();
        // 笔记文件缺失时保存会按「笔记不存在」拒绝，恢复空文件模拟磁盘恢复
        std::fs::write(notes_dir.join(&note_id), "").unwrap();
        app.open_file(&docs_dir, "b.md");
        assert_eq!(app.active_file.as_deref(), Some("b.md"));
        assert!(app.active_note.is_none());
        assert!(!app.note_dirty);
        assert_eq!(core::read_note_in(&notes_dir, &note_id).unwrap(), "未保存内容");
    }

    fn editor_frame(
        ctx: &egui::Context,
        app: &mut MyViewer,
        time: f64,
        modifiers: Modifiers,
        events: Vec<egui::Event>,
    ) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 600.0))),
            time: Some(time),
            modifiers,
            events,
            focused: true,
            ..Default::default()
        };
        let _ = ctx.run_ui(raw, |ui| {
            app.note_editor(ui, &palette(Theme::Light));
        });
    }

    #[test]
    fn undo_stack_does_not_leak_between_notes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let a = core::create_note_in(&dir).unwrap();
        let b = core::create_note_in(&dir).unwrap();
        core::save_note_in(&dir, &a.id, "first").unwrap();
        core::save_note_in(&dir, &b.id, "second").unwrap();
        let mut app = test_app(dir.clone());
        app.notes = vec![a.clone(), b.clone()];
        app.select_note(&a.id);
        let ctx = egui::Context::default();

        editor_frame(&ctx, &mut app, 0.0, Modifiers::NONE, vec![]); // 编辑框获取焦点
        editor_frame(
            &ctx,
            &mut app,
            0.1,
            Modifiers::NONE,
            vec![egui::Event::Text("!".into())],
        );
        assert_eq!(app.note_content, "first!");

        // 切到另一条笔记后按 Ctrl/Cmd+Z，不应撤销出上一条笔记的内容
        app.select_note(&b.id);
        assert_eq!(app.note_content, "second");
        editor_frame(&ctx, &mut app, 0.2, Modifiers::NONE, vec![]);
        let undo = egui::Event::Key {
            key: Key::Z,
            physical_key: Some(Key::Z),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        };
        editor_frame(&ctx, &mut app, 0.3, Modifiers::COMMAND, vec![undo]);
        assert_eq!(app.note_content, "second");
    }

    #[test]
    fn file_tree_nests_directories_and_sorts_dirs_first() {
        let files: Vec<String> = [
            "README.md",
            "guide/notes.md",
            "guide/reading.md",
            "guide/advanced/markdown-cheatsheet.md",
            "a/b/c.md",
            "docs/Beta.md",
            "docs/alpha.md",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let tree = build_file_tree(&files);
        let dir = |name: &str, path: &str, children: Vec<FileNode>| FileNode::Dir {
            name: name.into(),
            path: path.into(),
            children,
        };
        let file = |name: &str, rel: &str| FileNode::File {
            name: name.into(),
            rel: rel.into(),
        };
        assert_eq!(
            tree,
            vec![
                dir(
                    "a",
                    "a",
                    vec![dir("b", "a/b", vec![file("c.md", "a/b/c.md")])]
                ),
                dir(
                    "docs",
                    "docs",
                    vec![
                        file("alpha.md", "docs/alpha.md"),
                        file("Beta.md", "docs/Beta.md"),
                    ]
                ),
                dir(
                    "guide",
                    "guide",
                    vec![
                        dir(
                            "advanced",
                            "guide/advanced",
                            vec![file(
                                "markdown-cheatsheet.md",
                                "guide/advanced/markdown-cheatsheet.md"
                            )]
                        ),
                        file("notes.md", "guide/notes.md"),
                        file("reading.md", "guide/reading.md"),
                    ]
                ),
                file("README.md", "README.md"),
            ]
        );
        assert!(build_file_tree(&[]).is_empty());
    }

    #[test]
    fn close_file_clears_document_state() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        app.active_root = Some(tmp.path().to_path_buf());
        app.active_file = Some("guide/reading.md".into());
        app.doc_markdown = "# 标题".into();
        app.doc_links = vec!["notes.md".into()];
        app.doc_image_scheme = "file:///tmp/".into();
        app.reader_hint = "旧提示".into();

        app.close_file();

        assert!(app.active_root.is_none());
        assert!(app.active_file.is_none());
        assert!(app.doc_markdown.is_empty());
        assert!(app.doc_links.is_empty());
        assert!(app.doc_image_scheme.is_empty());
        assert_eq!(app.reader_hint, OPEN_FOLDER_HINT);
    }

    #[test]
    fn close_folder_clears_only_that_root_when_active() {
        let tmp = tempfile::tempdir().unwrap();
        let docs_a = tmp.path().join("docs-a");
        let docs_b = tmp.path().join("docs-b");
        let mut app = test_app(tmp.path().to_path_buf());
        open_root(&mut app, &docs_a, &["guide/reading.md"]);
        open_root(&mut app, &docs_b, &["b.md"]);
        app.active_root = Some(docs_a.clone());
        app.active_file = Some("guide/reading.md".into());
        app.doc_markdown = "# 标题".into();
        app.doc_links = vec!["notes.md".into()];
        app.doc_image_scheme = "file:///tmp/".into();
        app.reader_hint = "旧提示".into();
        app.settings.last_folder = Some("D:/legacy".into());
        let mut saved: Option<Settings> = None;

        app.close_folder_with(&docs_a, |s| {
            saved = Some(s.clone());
            Ok(())
        });

        assert_eq!(app.folders.len(), 1);
        assert_eq!(app.folders[0].path, docs_b);
        assert!(app.active_root.is_none());
        assert!(app.active_file.is_none());
        assert!(app.doc_markdown.is_empty());
        assert!(app.doc_links.is_empty());
        assert!(app.doc_image_scheme.is_empty());
        assert_eq!(app.reader_hint, SELECT_DOC_HINT);
        assert_eq!(
            app.settings.open_folders,
            vec![docs_b.to_string_lossy().into_owned()]
        );
        assert_eq!(app.settings.last_folder, None);
        let saved = saved.expect("应保存设置");
        assert_eq!(saved.open_folders, app.settings.open_folders);
        assert_eq!(saved.last_folder, None);
    }

    #[test]
    fn closing_inactive_root_keeps_active_document_and_other_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let docs_a = tmp.path().join("docs-a");
        let docs_b = tmp.path().join("docs-b");
        std::fs::create_dir_all(&docs_a).unwrap();
        std::fs::create_dir_all(&docs_b).unwrap();
        std::fs::write(docs_a.join("a.md"), "# A").unwrap();
        std::fs::write(docs_b.join("b.md"), "# B").unwrap();
        let notes_dir = tmp.path().join("notes");
        std::fs::create_dir_all(&notes_dir).unwrap();
        let mut app = test_app(notes_dir);
        open_root(&mut app, &docs_a, &["a.md"]);
        open_root(&mut app, &docs_b, &["b.md"]);
        app.open_file(&docs_a, "a.md");
        app.reader_hint = SELECT_DOC_HINT.into();
        let mut saved: Option<Settings> = None;

        app.close_folder_with(&docs_b, |s| {
            saved = Some(s.clone());
            Ok(())
        });

        assert_eq!(app.folders.len(), 1);
        assert_eq!(app.folders[0].path, docs_a);
        assert_eq!(app.active_root.as_deref(), Some(docs_a.as_path()));
        assert_eq!(app.active_file.as_deref(), Some("a.md"));
        assert_eq!(app.doc_markdown, "# A");
        assert_eq!(app.reader_hint, SELECT_DOC_HINT);
        assert_eq!(
            saved.expect("应保存设置").open_folders,
            vec![docs_a.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn external_drop_refreshes_only_target_root() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs_a = tmp.path().join("docs-a");
        let docs_b = tmp.path().join("docs-b");
        let source_dir = tmp.path().join("source");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&docs_a).unwrap();
        std::fs::create_dir_all(&docs_b).unwrap();
        std::fs::create_dir_all(&source_dir).unwrap();
        std::fs::write(docs_a.join("a.md"), "# A").unwrap();
        std::fs::write(docs_b.join("b.md"), "# B").unwrap();
        let source = source_dir.join("new.md");
        std::fs::write(&source, "# New").unwrap();
        let mut app = test_app(notes_dir);
        open_root(&mut app, &docs_a, &["a.md"]);
        open_root(&mut app, &docs_b, &["b.md"]);

        app.handle_external_drop(
            Some(DropTarget::ImportDir {
                folder: docs_b.clone(),
                dir: String::new(),
            }),
            vec![source],
        );

        assert_eq!(app.folders[0].files, vec!["a.md".to_string()]);
        assert_eq!(
            app.folders[1].files,
            vec!["b.md".to_string(), "new.md".to_string()]
        );
        assert!(!docs_a.join("new.md").exists());
        assert!(docs_b.join("new.md").exists());
    }

    #[test]
    fn drag_in_unhides_stale_closed_items() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("library");
        let source_dir = tmp.path().join("source");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(source_dir.join("go")).unwrap();
        let file = source_dir.join("closed.md");
        std::fs::write(&file, "# Closed").unwrap();
        std::fs::write(source_dir.join("go/lesson.md"), "# Lesson").unwrap();
        let mut app = test_app(tmp.path().join("notes"));
        open_root(&mut app, &docs, &[]);
        app.settings.closed_items.insert(
            closed_key(&docs),
            vec!["closed.md".into(), "go".into()],
        );
        let mut saved: Option<Settings> = None;

        app.handle_external_drop_with(
            Some(DropTarget::ImportDir {
                folder: docs.clone(),
                dir: String::new(),
            }),
            vec![file, source_dir.join("go")],
            |s| {
                saved = Some(s.clone());
                Ok(())
            },
        );

        assert_eq!(
            app.folders[0].files,
            vec!["closed.md".to_string(), "go/lesson.md".to_string()]
        );
        assert!(app.settings.closed_items.is_empty());
        assert!(saved.expect("应保存设置").closed_items.is_empty());
        app.open_file(&docs, "closed.md");
        assert_eq!(app.active_file.as_deref(), Some("closed.md"));
        assert_eq!(app.doc_markdown, "# Closed");
    }

    #[test]
    fn close_item_hides_subtree_persists_and_clears_active_document() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(docs.join("course/week1")).unwrap();
        std::fs::write(docs.join("course/week1/a.md"), "# A").unwrap();
        std::fs::write(docs.join("course/b.md"), "# B").unwrap();
        std::fs::write(docs.join("other.md"), "# O").unwrap();
        let mut app = test_app(notes_dir);
        open_root(&mut app, &docs, &["course/b.md", "course/week1/a.md", "other.md"]);
        app.open_file(&docs, "course/week1/a.md");
        let mut saved: Option<Settings> = None;

        app.close_item_with(&docs, "course", |s| {
            saved = Some(s.clone());
            Ok(())
        });

        assert_eq!(app.folders[0].files, vec!["other.md".to_string()]);
        assert!(app.active_file.is_none());
        assert!(app.active_root.is_none());
        assert_eq!(app.reader_hint, SELECT_DOC_HINT);
        let saved = saved.expect("应保存设置");
        assert_eq!(
            saved.closed_items.get(&closed_key(&docs)),
            Some(&vec!["course".to_string()])
        );
    }

    #[test]
    fn closing_inactive_item_keeps_active_document() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(docs.join("course")).unwrap();
        std::fs::write(docs.join("course/a.md"), "# A").unwrap();
        std::fs::write(docs.join("other.md"), "# O").unwrap();
        let mut app = test_app(tmp.path().join("notes"));
        open_root(&mut app, &docs, &["course/a.md", "other.md"]);
        app.open_file(&docs, "other.md");

        app.close_item_with(&docs, "course/a.md", |_| Ok(()));

        assert_eq!(app.folders[0].files, vec!["other.md".to_string()]);
        assert_eq!(app.active_file.as_deref(), Some("other.md"));
        assert_eq!(app.active_root.as_deref(), Some(docs.as_path()));
        assert_eq!(app.doc_markdown, "# O");
    }

    #[test]
    fn closing_active_item_flushes_note_and_aborts_on_save_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(docs.join("course")).unwrap();
        std::fs::write(docs.join("course/a.md"), "# A").unwrap();
        std::fs::write(docs.join("other.md"), "# O").unwrap();
        let mut app = test_app(notes_dir.clone());
        open_root(&mut app, &docs, &["course/a.md", "other.md"]);
        app.open_file(&docs, "course/a.md");
        app.new_note();
        let note_id = app.active_note.clone().unwrap().id;
        app.note_content = "未保存内容".into();
        app.note_dirty = true;
        app.save_due = Some(Instant::now());

        std::fs::remove_dir_all(&notes_dir).unwrap();
        app.close_item_with(&docs, "course/a.md", |_| panic!("保存失败时不应保存设置"));
        assert!(app.settings.closed_items.is_empty());
        assert_eq!(app.folders[0].files.len(), 2);
        assert_eq!(app.active_file.as_deref(), Some("course/a.md"));
        assert!(app.active_note.is_some());
        assert!(app.note_dirty);
        assert_eq!(app.note_content, "未保存内容");

        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::write(notes_dir.join(&note_id), "").unwrap();
        let mut saved: Option<Settings> = None;
        app.close_item_with(&docs, "course/a.md", |s| {
            saved = Some(s.clone());
            Ok(())
        });
        assert_eq!(app.folders[0].files, vec!["other.md".to_string()]);
        assert!(app.active_file.is_none());
        assert!(app.active_note.is_none());
        assert!(!app.note_dirty);
        assert_eq!(core::read_note_in(&notes_dir, &note_id).unwrap(), "未保存内容");
        assert_eq!(
            saved.expect("应保存设置").closed_items.get(&closed_key(&docs)),
            Some(&vec!["course/a.md".to_string()])
        );
    }

    #[test]
    fn scan_folder_filtered_hides_closed_subtrees() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(docs.join("course/week1")).unwrap();
        std::fs::create_dir_all(docs.join("course2")).unwrap();
        std::fs::write(docs.join("course/week1/a.md"), "# A").unwrap();
        std::fs::write(docs.join("course/b.md"), "# B").unwrap();
        std::fs::write(docs.join("course2/c.md"), "# C").unwrap();
        std::fs::write(docs.join("other.md"), "# O").unwrap();
        let mut closed = BTreeMap::new();
        closed.insert(closed_key(&docs), vec!["course".to_string()]);

        let files = scan_folder_filtered(&docs, &closed).unwrap();

        assert_eq!(
            files,
            vec![
                "course2/c.md".to_string(),
                "other.md".to_string()
            ]
        );
    }

    #[test]
    fn reopening_folder_unhides_closed_items() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(docs.join("course/week1")).unwrap();
        std::fs::write(docs.join("course/week1/a.md"), "# A").unwrap();
        std::fs::write(docs.join("course/b.md"), "# B").unwrap();
        std::fs::write(docs.join("other.md"), "# O").unwrap();
        let mut app = test_app(tmp.path().join("notes"));
        open_root(&mut app, &docs, &["other.md"]);
        app.settings
            .closed_items
            .insert(closed_key(&docs), vec!["course".to_string()]);
        let mut saved: Option<Settings> = None;

        // 重新选择被关闭的子文件夹：从原根恢复，不重复登记为根
        app.load_folder_with(docs.join("course"), |s| {
            saved = Some(s.clone());
            Ok(())
        });

        assert_eq!(app.folders.len(), 1);
        assert!(!app.settings.closed_items.contains_key(&closed_key(&docs)));
        assert_eq!(
            app.folders[0].files,
            vec![
                "course/b.md".to_string(),
                "course/week1/a.md".to_string(),
                "other.md".to_string()
            ]
        );
        assert!(saved.expect("应保存设置").closed_items.is_empty());
        assert!(app
            .toast
            .as_ref()
            .is_some_and(|(msg, _)| msg.contains("已重新打开")));

        // 重新选择整个根文件夹：清除其中全部关闭项并重新扫描
        app.settings
            .closed_items
            .insert(closed_key(&docs), vec!["course".to_string(), "other.md".to_string()]);
        app.folders[0].files.clear();
        app.load_folder_with(docs.clone(), |_| Ok(()));
        assert!(!app.settings.closed_items.contains_key(&closed_key(&docs)));
        assert_eq!(app.folders.len(), 1);
        assert_eq!(app.folders[0].files.len(), 3);
    }

    #[test]
    fn closing_last_root_without_active_doc_restores_open_folder_hint() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        open_root(&mut app, tmp.path(), &[]);
        app.reader_hint = SELECT_DOC_HINT.into();
        app.close_folder_with(tmp.path(), |_| Ok(()));
        assert!(app.folders.is_empty());
        assert_eq!(app.reader_hint, OPEN_FOLDER_HINT);
    }

    #[test]
    fn closing_active_root_flushes_note_and_aborts_on_save_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs_a = tmp.path().join("docs-a");
        let docs_b = tmp.path().join("docs-b");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&docs_a).unwrap();
        std::fs::create_dir_all(&docs_b).unwrap();
        std::fs::write(docs_a.join("a.md"), "# A").unwrap();
        std::fs::write(docs_b.join("b.md"), "# B").unwrap();
        let mut app = test_app(notes_dir.clone());
        open_root(&mut app, &docs_a, &["a.md"]);
        open_root(&mut app, &docs_b, &["b.md"]);
        app.open_file(&docs_a, "a.md");
        app.new_note();
        let note_id = app.active_note.clone().unwrap().id;
        app.note_content = "未保存内容".into();
        app.note_dirty = true;
        app.save_due = Some(Instant::now());

        // 保存失败：关闭正在阅读的文件夹应中止，根文件夹、文档与未保存内容都保留
        std::fs::remove_dir_all(&notes_dir).unwrap();
        app.close_folder_with(&docs_a, |_| panic!("保存失败时不应保存设置"));
        assert_eq!(app.folders.len(), 2);
        assert_eq!(app.active_root.as_deref(), Some(docs_a.as_path()));
        assert_eq!(app.active_file.as_deref(), Some("a.md"));
        assert!(app.active_note.is_some());
        assert!(app.note_dirty);
        assert_eq!(app.note_content, "未保存内容");

        // 恢复后关闭成功：先保存笔记，再只移除 docs-a 并清空阅读状态
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::write(notes_dir.join(&note_id), "").unwrap();
        let mut saved: Option<Settings> = None;
        app.close_folder_with(&docs_a, |s| {
            saved = Some(s.clone());
            Ok(())
        });
        assert_eq!(app.folders.len(), 1);
        assert_eq!(app.folders[0].path, docs_b);
        assert!(app.active_root.is_none());
        assert!(app.active_file.is_none());
        assert!(app.active_note.is_none());
        assert!(!app.note_dirty);
        assert_eq!(core::read_note_in(&notes_dir, &note_id).unwrap(), "未保存内容");
        assert_eq!(
            saved.expect("应保存设置").open_folders,
            vec![docs_b.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn opening_multiple_roots_appends_deduplicates_and_keeps_document() {
        let tmp = tempfile::tempdir().unwrap();
        let notes_dir = tmp.path().join("notes");
        let docs_a = tmp.path().join("docs-a");
        let docs_b = tmp.path().join("docs-b");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&docs_a).unwrap();
        std::fs::create_dir_all(&docs_b).unwrap();
        std::fs::write(docs_a.join("a.md"), "# A").unwrap();
        std::fs::write(docs_b.join("b.md"), "# B").unwrap();
        let mut app = test_app(notes_dir);

        app.load_folder_with(docs_a.clone(), |s| {
            assert_eq!(s.open_folders, vec![docs_a.to_string_lossy().into_owned()]);
            Ok(())
        });
        assert_eq!(app.folders.len(), 1);
        assert_eq!(app.reader_hint, SELECT_DOC_HINT);
        app.open_file(&docs_a, "a.md");
        app.load_folder_with(docs_b.clone(), |s| {
            assert_eq!(
                s.open_folders,
                vec![
                    docs_a.to_string_lossy().into_owned(),
                    docs_b.to_string_lossy().into_owned()
                ]
            );
            Ok(())
        });
        assert_eq!(app.folders.len(), 2);
        assert_eq!(app.active_root.as_deref(), Some(docs_a.as_path()));
        assert_eq!(app.active_file.as_deref(), Some("a.md"));
        assert_eq!(app.doc_markdown, "# A");

        let calls = std::cell::Cell::new(0);
        app.load_folder_with(docs_a.clone(), |_| {
            calls.set(calls.get() + 1);
            Ok(())
        });
        assert_eq!(calls.get(), 0);
        assert_eq!(app.folders.len(), 2);
        assert!(app
            .toast
            .as_ref()
            .is_some_and(|(msg, _)| msg.contains("已经打开")));
    }

    #[test]
    fn take_saved_folders_migrates_legacy_last_folder() {
        let mut legacy = Settings {
            last_folder: Some("D:/docs".into()),
            ..Default::default()
        };
        assert_eq!(take_saved_folders(&mut legacy), vec!["D:/docs".to_string()]);
        assert!(legacy.last_folder.is_none());

        let mut both = Settings {
            last_folder: Some("D:/legacy".into()),
            open_folders: vec!["D:/a".into(), "D:/b".into()],
            ..Default::default()
        };
        assert_eq!(
            take_saved_folders(&mut both),
            vec!["D:/a".to_string(), "D:/b".to_string()]
        );
        assert!(both.open_folders.is_empty());
        assert!(both.last_folder.is_none());
    }

    #[test]
    fn drop_target_hits_rows_then_root() {
        let root = PathBuf::from("D:/docs");
        let zone = |y: f32, dir: &str| DropZone {
            rect: egui::Rect::from_min_max(egui::pos2(0.0, y), egui::pos2(200.0, y + 20.0)),
            folder: root.clone(),
            dir: dir.into(),
        };
        let target = |dir: &str| {
            Some(DropTarget::ImportDir {
                folder: root.clone(),
                dir: dir.into(),
            })
        };
        let zones = vec![zone(10.0, "guide"), zone(32.0, "guide/advanced")];
        assert_eq!(drop_target_at(egui::pos2(50.0, 20.0), &zones), target("guide"));
        assert_eq!(
            drop_target_at(egui::pos2(50.0, 42.0), &zones),
            target("guide/advanced")
        );
        assert_eq!(drop_target_at(egui::pos2(50.0, 150.0), &zones), None);
        assert_eq!(drop_target_at(egui::pos2(300.0, 20.0), &zones), None);
        assert_eq!(parent_rel_dir("guide/advanced/x.md"), "guide/advanced");
        assert_eq!(parent_rel_dir("README.md"), "");
    }

    #[test]
    fn no_folder_drop_targets_default_library() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        assert!(app.folders.is_empty());
        // 未打开文件夹时窗口内任意位置都落到默认文档库（不依赖文档栏可见）
        assert_eq!(
            app.drop_target_at(egui::pos2(600.0, 300.0)),
            Some(DropTarget::DefaultLibrary)
        );
        app.settings.show_files = false;
        assert_eq!(
            app.drop_target_at(egui::pos2(0.0, 0.0)),
            Some(DropTarget::DefaultLibrary)
        );

        // 打开文件夹后恢复按文件树层判定
        let root = tmp.path().to_path_buf();
        open_root(&mut app, &root, &[]);
        assert_eq!(app.drop_target_at(egui::pos2(50.0, 150.0)), None);
        app.settings.show_files = true;
        app.drop_zones.push(DropZone {
            rect: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(200.0, 300.0)),
            folder: root.clone(),
            dir: String::new(),
        });
        assert_eq!(
            app.drop_target_at(egui::pos2(50.0, 150.0)),
            Some(DropTarget::ImportDir {
                folder: root.clone(),
                dir: String::new(),
            })
        );
        assert_eq!(app.drop_target_at(egui::pos2(300.0, 150.0)), None);
    }

    #[test]
    fn layout_metrics_switch_at_breakpoint() {
        let m = layout_metrics(900.0);
        assert!(m.narrow);
        assert_eq!(m.left_width, 210.0);
        assert_eq!(m.default_notes_width, 300.0);
        assert_eq!(m.reader_pad_x, 26.0);

        assert!(layout_metrics(1099.5).narrow);

        let m = layout_metrics(1100.0);
        assert!(!m.narrow);
        assert_eq!(m.left_width, 250.0);
        assert_eq!(m.default_notes_width, 340.0);
        assert_eq!(m.reader_pad_x, 40.0);
    }

    #[test]
    fn notes_max_width_reserves_reader_space() {
        // (内容宽度, 文档列表可见, 期望笔记栏上限)
        let cases = [
            (900.0, true, 438.0),
            (900.0, false, 520.0),
            (981.0, true, 519.0),
            (982.0, true, 520.0),
            (1099.0, true, 520.0),
            (1100.0, false, 520.0),
            (1260.0, false, 520.0),
        ];
        for (width, files_visible, expected) in cases {
            let m = layout_metrics(width);
            let got = notes_max_width(width, m, files_visible);
            assert_eq!(got, expected, "width={width} files_visible={files_visible}");
            if got < NOTES_MAX_WIDTH {
                let left = if files_visible { m.left_width } else { 0.0 };
                let reader = width - left - got;
                assert!(
                    reader >= 2.0 * m.reader_pad_x + READER_MIN_WIDTH - 1e-3,
                    "reader too narrow: {reader}"
                );
            }
        }
    }

    #[test]
    fn resolve_notes_width_handles_missing_and_invalid_values() {
        assert_eq!(resolve_notes_width(None, 438.0, 300.0), 300.0);
        assert_eq!(resolve_notes_width(None, 438.0, 340.0), 340.0);
        assert_eq!(resolve_notes_width(None, 250.0, 340.0), 250.0);
        assert_eq!(resolve_notes_width(Some(340.0), 438.0, 300.0), 340.0);
        assert_eq!(resolve_notes_width(Some(120.0), 438.0, 300.0), 220.0);
        assert_eq!(resolve_notes_width(Some(800.0), 438.0, 300.0), 438.0);
        for invalid in [0.0, -50.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                resolve_notes_width(Some(invalid), 438.0, 300.0),
                300.0,
                "invalid={invalid}"
            );
        }
    }

    #[test]
    fn dragged_notes_width_direction_and_limits() {
        assert_eq!(dragged_notes_width(340.0, -30.0, 520.0), 370.0);
        assert_eq!(dragged_notes_width(340.0, 30.0, 520.0), 310.0);
        assert_eq!(dragged_notes_width(340.0, 0.0, 520.0), 340.0);
        assert_eq!(dragged_notes_width(340.0, -500.0, 520.0), 520.0);
        assert_eq!(dragged_notes_width(340.0, 500.0, 520.0), 220.0);
        assert_eq!(dragged_notes_width(500.0, 0.0, 438.0), 438.0);
    }

    #[test]
    fn commit_notes_resize_saves_once_and_keeps_dirty_on_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        let calls = std::cell::Cell::new(0);

        app.commit_notes_resize(|_| {
            calls.set(calls.get() + 1);
            Ok(())
        });
        assert_eq!(calls.get(), 0);

        app.settings.notes_width = Some(400.0);
        app.notes_width_dirty = true;
        app.commit_notes_resize(|s| {
            calls.set(calls.get() + 1);
            assert_eq!(s.notes_width, Some(400.0));
            Ok(())
        });
        assert_eq!(calls.get(), 1);
        assert!(!app.notes_width_dirty);
        assert!(app.toast.is_none());

        app.commit_notes_resize(|_| panic!("clean settings should not be saved"));

        app.notes_width_dirty = true;
        app.commit_notes_resize(|_| Err("保存设置失败".into()));
        assert!(app.notes_width_dirty);
        assert_eq!(
            app.toast.as_ref().map(|(m, _)| m.as_str()),
            Some("保存设置失败")
        );
    }

    fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resize_frame_focused(
        ctx: &egui::Context,
        app: &mut MyViewer,
        time: f64,
        events: Vec<egui::Event>,
        notes_rect: egui::Rect,
        saves: &std::cell::RefCell<Vec<Option<f32>>>,
        focused: bool,
    ) -> CursorIcon {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1260.0, 820.0),
            )),
            time: Some(time),
            events,
            focused,
            ..Default::default()
        };
        let out = ctx.run_ui(raw, |ui| {
            let p = palette(Theme::Light);
            app.notes_resize_handle(ui, &p, notes_rect, 520.0, 340.0, |s| {
                saves.borrow_mut().push(s.notes_width);
                Ok(())
            });
        });
        out.platform_output.cursor_icon
    }

    fn resize_frame(
        ctx: &egui::Context,
        app: &mut MyViewer,
        time: f64,
        events: Vec<egui::Event>,
        notes_rect: egui::Rect,
        saves: &std::cell::RefCell<Vec<Option<f32>>>,
    ) -> CursorIcon {
        resize_frame_focused(ctx, app, time, events, notes_rect, saves, true)
    }

    fn test_notes_rect() -> egui::Rect {
        egui::Rect::from_min_max(egui::pos2(900.0, 48.0), egui::pos2(1240.0, 820.0))
    }

    #[test]
    fn notes_resize_handle_drags_clamps_and_saves_on_release() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        let ctx = egui::Context::default();
        let notes_rect = test_notes_rect();
        let saves = std::cell::RefCell::new(Vec::new());
        let hover = egui::pos2(904.0, 200.0);

        // 悬停：显示水平拖动光标（命中测试使用上一帧注册的控件，故再跑一帧确认）
        resize_frame(
            &ctx,
            &mut app,
            0.0,
            vec![egui::Event::PointerMoved(hover)],
            notes_rect,
            &saves,
        );
        let cursor = resize_frame(&ctx, &mut app, 0.008, vec![], notes_rect, &saves);
        assert_eq!(cursor, CursorIcon::ResizeHorizontal);
        assert_eq!(app.settings.notes_width, None);

        // 按下后向左拖 50px：笔记栏变宽 340 → 390，但松手前不落盘
        resize_frame(&ctx, &mut app, 0.016, vec![pointer_button(hover, true)], notes_rect, &saves);
        assert_eq!(app.settings.notes_width, None);
        let drag1 = hover + egui::vec2(-50.0, 0.0);
        resize_frame(
            &ctx,
            &mut app,
            0.032,
            vec![egui::Event::PointerMoved(drag1)],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(390.0));
        assert!(app.notes_width_dirty);
        assert!(saves.borrow().is_empty());

        // 松手帧的最后一小段位移也要计入：再左移 20px → 410，并保存一次
        let release1 = drag1 + egui::vec2(-20.0, 0.0);
        resize_frame(
            &ctx,
            &mut app,
            0.048,
            vec![pointer_button(release1, false)],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(410.0));
        assert!(!app.notes_width_dirty);
        assert_eq!(*saves.borrow(), vec![Some(410.0)]);

        // 再拖一次到远超上限：夹紧到 520
        resize_frame(
            &ctx,
            &mut app,
            0.064,
            vec![egui::Event::PointerMoved(hover)],
            notes_rect,
            &saves,
        );
        resize_frame(&ctx, &mut app, 0.080, vec![pointer_button(hover, true)], notes_rect, &saves);
        let far_left = egui::pos2(4.0, 200.0);
        resize_frame(
            &ctx,
            &mut app,
            0.096,
            vec![egui::Event::PointerMoved(far_left)],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(520.0));
        resize_frame(
            &ctx,
            &mut app,
            0.112,
            vec![pointer_button(far_left, false)],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(520.0));
        assert!(!app.notes_width_dirty);
        assert_eq!(*saves.borrow(), vec![Some(410.0), Some(520.0)]);
    }

    #[test]
    fn notes_resize_handle_commits_when_pointer_leaves_during_drag() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        let ctx = egui::Context::default();
        let notes_rect = test_notes_rect();
        let saves = std::cell::RefCell::new(Vec::new());
        let hover = egui::pos2(904.0, 200.0);

        resize_frame(
            &ctx,
            &mut app,
            0.0,
            vec![egui::Event::PointerMoved(hover)],
            notes_rect,
            &saves,
        );
        resize_frame(&ctx, &mut app, 0.016, vec![pointer_button(hover, true)], notes_rect, &saves);
        resize_frame(
            &ctx,
            &mut app,
            0.032,
            vec![egui::Event::PointerMoved(hover + egui::vec2(-30.0, 0.0))],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(370.0));
        assert!(app.notes_width_dirty);

        // 按住拖出窗口：没有松手事件，但指针消失后要结束拖动并保存
        resize_frame(
            &ctx,
            &mut app,
            0.048,
            vec![egui::Event::PointerGone],
            notes_rect,
            &saves,
        );
        assert!(!app.notes_width_dirty);
        assert_eq!(*saves.borrow(), vec![Some(370.0)]);

        // 后续帧指针回到窗口内也不应继续改宽或重复保存
        resize_frame(
            &ctx,
            &mut app,
            0.064,
            vec![egui::Event::PointerMoved(hover + egui::vec2(40.0, 0.0))],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(370.0));
        assert_eq!(*saves.borrow(), vec![Some(370.0)]);
    }

    #[test]
    fn notes_resize_ignores_pointer_jump_on_press_frame() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        let ctx = egui::Context::default();
        let notes_rect = test_notes_rect();
        let saves = std::cell::RefCell::new(Vec::new());

        // 上一帧指针在拖动柄边缘，这一批输入先移到柄内再按下：
        // 按下帧的整段指针位移不能算作拖动位移
        resize_frame(
            &ctx,
            &mut app,
            0.0,
            vec![egui::Event::PointerMoved(egui::pos2(900.0, 200.0))],
            notes_rect,
            &saves,
        );
        let press = egui::pos2(907.0, 200.0);
        resize_frame(
            &ctx,
            &mut app,
            0.016,
            vec![egui::Event::PointerMoved(press), pointer_button(press, true)],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, None);
        assert!(!app.notes_width_dirty);

        // 之后的移动才计入：向左 30px → 340 + 30 = 370
        let moved = press + egui::vec2(-30.0, 0.0);
        resize_frame(
            &ctx,
            &mut app,
            0.032,
            vec![egui::Event::PointerMoved(moved)],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(370.0));
        resize_frame(
            &ctx,
            &mut app,
            0.048,
            vec![pointer_button(moved, false)],
            notes_rect,
            &saves,
        );
        assert_eq!(*saves.borrow(), vec![Some(370.0)]);
    }

    #[test]
    fn notes_resize_applies_movement_after_press_within_press_frame() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        let ctx = egui::Context::default();
        let notes_rect = test_notes_rect();
        let saves = std::cell::RefCell::new(Vec::new());

        resize_frame(
            &ctx,
            &mut app,
            0.0,
            vec![egui::Event::PointerMoved(egui::pos2(904.0, 200.0))],
            notes_rect,
            &saves,
        );
        // 同一帧内：按下 → 按下后左移 4px。只计按下后的 4px，不计按下前指针的位置
        let press = egui::pos2(907.0, 200.0);
        let moved = press - egui::vec2(4.0, 0.0);
        resize_frame(
            &ctx,
            &mut app,
            0.016,
            vec![
                pointer_button(press, true),
                egui::Event::PointerMoved(moved),
            ],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(344.0));
        assert!(app.notes_width_dirty);
    }

    #[test]
    fn notes_resize_release_frame_ignores_pointer_motion_after_release() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        let ctx = egui::Context::default();
        let notes_rect = test_notes_rect();
        let saves = std::cell::RefCell::new(Vec::new());
        let hover = egui::pos2(904.0, 200.0);

        resize_frame(
            &ctx,
            &mut app,
            0.0,
            vec![egui::Event::PointerMoved(hover)],
            notes_rect,
            &saves,
        );
        resize_frame(&ctx, &mut app, 0.016, vec![pointer_button(hover, true)], notes_rect, &saves);
        let drag1 = hover - egui::vec2(50.0, 0.0);
        resize_frame(
            &ctx,
            &mut app,
            0.032,
            vec![egui::Event::PointerMoved(drag1)],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(390.0));

        // 松手帧里同批带来松手后的指针移动（如脚本紧接着把指针移回别处）：
        // 只按松手事件位置 834 计算 → 410，不能被后续移动拉偏
        let release_pos = drag1 - egui::vec2(20.0, 0.0);
        resize_frame(
            &ctx,
            &mut app,
            0.048,
            vec![
                pointer_button(release_pos, false),
                egui::Event::PointerMoved(egui::pos2(620.0, 420.0)),
            ],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(410.0));
        assert!(!app.notes_width_dirty);
        assert_eq!(*saves.borrow(), vec![Some(410.0)]);
    }

    #[test]
    fn notes_resize_commits_when_focus_lost_during_drag() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        let ctx = egui::Context::default();
        let notes_rect = test_notes_rect();
        let saves = std::cell::RefCell::new(Vec::new());
        let hover = egui::pos2(904.0, 200.0);

        resize_frame(
            &ctx,
            &mut app,
            0.0,
            vec![egui::Event::PointerMoved(hover)],
            notes_rect,
            &saves,
        );
        resize_frame(&ctx, &mut app, 0.016, vec![pointer_button(hover, true)], notes_rect, &saves);
        resize_frame(
            &ctx,
            &mut app,
            0.032,
            vec![egui::Event::PointerMoved(hover + egui::vec2(-30.0, 0.0))],
            notes_rect,
            &saves,
        );
        assert_eq!(app.settings.notes_width, Some(370.0));
        assert!(app.notes_width_dirty);

        // 拖动中窗口失焦（指针仍在窗口内）：结束拖动并保存
        resize_frame_focused(&ctx, &mut app, 0.048, vec![], notes_rect, &saves, false);
        assert!(!app.notes_width_dirty);
        assert_eq!(*saves.borrow(), vec![Some(370.0)]);

        // 重新获得焦点后指针移动不再改宽
        resize_frame_focused(
            &ctx,
            &mut app,
            0.064,
            vec![egui::Event::PointerMoved(hover + egui::vec2(60.0, 0.0))],
            notes_rect,
            &saves,
            true,
        );
        assert_eq!(app.settings.notes_width, Some(370.0));
        assert_eq!(*saves.borrow(), vec![Some(370.0)]);
    }

    #[test]
    fn search_open_folders_matches_title_and_content_case_insensitively() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("docs");
        std::fs::create_dir_all(docs.join("guide")).unwrap();
        std::fs::write(docs.join("guide/Intro.md"), "# 简介\n没有关键词").unwrap();
        std::fs::write(
            docs.join("guide/usage.md"),
            "第一行\n这里讲 Rust 异步与 Search_Term 的用法\n最后一行",
        )
        .unwrap();
        std::fs::write(docs.join("other.md"), "unrelated").unwrap();
        let mut app = test_app(tmp.path().join("notes"));
        open_root(
            &mut app,
            &docs,
            &["guide/Intro.md", "guide/usage.md", "other.md"],
        );

        // 标题命中（大小写不敏感）：只需要 rel，内容不匹配时没有摘要
        let title_hits = search_open_folders(&app.folders, "intro");
        assert_eq!(title_hits.len(), 1);
        assert_eq!(title_hits[0].rel, "guide/Intro.md");
        assert_eq!(title_hits[0].root, docs);
        assert!(title_hits[0].snippet.is_none());

        // 内容命中：返回摘要行并保留原文大小写
        let content_hits = search_open_folders(&app.folders, "search_term");
        assert_eq!(content_hits.len(), 1);
        assert_eq!(content_hits[0].rel, "guide/usage.md");
        let snippet = content_hits[0].snippet.as_deref().unwrap();
        assert_eq!(snippet, "这里讲 Rust 异步与 Search_Term 的用法");
        assert!(snippet.contains("Search_Term"));
        assert!(snippet.contains("Rust"));

        // 点击命中结果（root + rel）可直接打开到中间阅读区
        app.open_file(&content_hits[0].root, &content_hits[0].rel);
        assert_eq!(app.active_file.as_deref(), Some("guide/usage.md"));
        assert_eq!(app.active_root.as_deref(), Some(docs.as_path()));

        assert!(search_open_folders(&app.folders, "missing").is_empty());
        assert!(search_open_folders(&app.folders, "  ").is_empty());
    }

    #[test]
    fn search_snippet_and_highlight_cover_long_lines_and_chinese() {
        let line = "前面很多内容0123456789abcdefghij rust 关键词后面的内容也很多ABCDEFGHIJ0123456789";
        let snippet = search_snippet(line, "rust");
        assert!(snippet.starts_with('…'));
        assert!(snippet.ends_with('…'));
        assert!(snippet.contains("rust"));
        assert!(snippet.chars().count() < line.chars().count());

        assert_eq!(
            match_ranges("Rust rust RUST", "rust"),
            vec![(0, 4), (5, 9), (10, 14)]
        );
        assert_eq!(match_ranges("前标题后", "标题"), vec![(3, 9)]);
        assert_eq!(match_ranges("没有匹配", "rust"), Vec::new());
        assert_eq!(match_ranges("abc", ""), Vec::new());
    }
}
