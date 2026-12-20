//! 主界面：顶栏 + 左侧文档列表 + 中间 Markdown 阅读区 + 右侧笔记栏（纯 egui 自绘，软件渲染）。

use crate::core::{self, NoteMeta, Settings};
use crate::image_loader::ImageLoader;
use crate::theme::{apply_note_preview_text_styles, palette, style_for, Palette};
use egui::{
    Align, Align2, Color32, CursorIcon, FontFamily, FontId, Id, Key, Layout, Margin, Modifiers,
    RichText, ScrollArea, Sense, Stroke, TextEdit, Theme, Ui, UiBuilder,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use egui_software_backend::SoftwareBackend;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SAVE_DELAY: Duration = Duration::from_millis(600);
const TOAST_DURATION: Duration = Duration::from_millis(3200);
const NARROW_BREAKPOINT: f32 = 1100.0;
const NOTES_MIN_WIDTH: f32 = 220.0;
const NOTES_MAX_WIDTH: f32 = 520.0;
const READER_MIN_WIDTH: f32 = 200.0;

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

pub struct MyViewer {
    notes_dir: Option<PathBuf>,
    settings: Settings,
    notes_width_dirty: bool,
    notes_drag: Option<NotesDrag>,
    theme: Theme,
    applied_theme: Option<Theme>,
    image_loader: Arc<ImageLoader>,

    // 文档
    folder: Option<PathBuf>,
    files: Vec<String>,
    active_file: Option<String>,
    doc_markdown: String,
    doc_links: Vec<String>,
    doc_image_scheme: String,
    reader_hint: String,
    doc_cache: CommonMarkCache,

    // 笔记
    notes: Vec<NoteMeta>,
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
    drop_root_rect: Option<egui::Rect>,
    drag_preview: Option<DragPreview>,

    // 浮层
    toast: Option<(String, Instant)>,
}

impl MyViewer {
    pub fn new(ctx: &egui::Context) -> Self {
        let settings = core::load_settings();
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
        let mut app = Self {
            notes_dir: core::notes_dir().ok(),
            settings,
            notes_width_dirty: false,
            notes_drag: None,
            theme,
            applied_theme: None,
            image_loader,
            folder: None,
            files: Vec::new(),
            active_file: None,
            doc_markdown: String::new(),
            doc_links: Vec::new(),
            doc_image_scheme: String::new(),
            reader_hint: "打开一个本地 Markdown 文件夹，从左侧选择文档开始阅读。".into(),
            doc_cache: CommonMarkCache::default(),
            notes: Vec::new(),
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
            drop_root_rect: None,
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

        // 恢复上次打开的文件夹；失败（例如文件夹已被删除）时静默忽略
        if let Some(dir) = app.settings.last_folder.clone() {
            if let Ok(files) = core::scan_markdown(std::path::Path::new(&dir)) {
                app.folder = Some(PathBuf::from(dir));
                app.files = files;
                app.reader_hint = "从左侧选择一篇文档开始阅读。".into();
            }
        }

        app.update_image_roots();
        app.apply_theme(ctx);
        app
    }

    fn update_image_roots(&self) {
        let roots: Vec<PathBuf> = self
            .folder
            .iter()
            .chain(self.notes_dir.iter())
            .cloned()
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
        let mut dialog = rfd::FileDialog::new();
        if let Some(folder) = &self.folder {
            dialog = dialog.set_directory(folder);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.load_folder(dir);
        }
    }

    fn load_folder(&mut self, dir: PathBuf) {
        match core::scan_markdown(&dir) {
            Ok(files) => {
                self.folder = Some(dir.clone());
                self.files = files;
                self.update_image_roots();
                self.reset_reader("从左侧选择一篇文档开始阅读。");
                self.settings.last_folder = Some(dir.to_string_lossy().into_owned());
                if let Err(e) = core::save_settings(&self.settings) {
                    self.toast(e);
                }
            }
            Err(e) => self.toast(format!("扫描文件夹失败：{e}")),
        }
    }

    fn reset_reader(&mut self, hint: &str) {
        self.active_file = None;
        self.doc_markdown.clear();
        self.doc_links.clear();
        self.doc_image_scheme.clear();
        self.doc_cache.link_hooks_clear();
        self.reader_hint = hint.to_string();
    }

    fn close_file(&mut self) {
        self.reset_reader("从左侧选择一篇文档开始阅读。");
    }

    fn close_folder(&mut self) {
        self.close_folder_with(core::save_settings);
    }

    fn close_folder_with(&mut self, save: impl FnOnce(&Settings) -> Result<(), String>) {
        self.folder = None;
        self.files.clear();
        self.update_image_roots();
        self.reset_reader("打开一个本地 Markdown 文件夹，从左侧选择文档开始阅读。");
        self.settings.last_folder = None;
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
        if self.folder.is_none() {
            return Some(DropTarget::DefaultLibrary);
        }
        if !self.settings.show_files {
            return None;
        }
        drop_target_at(pos, &self.drop_zones, self.drop_root_rect).map(DropTarget::ImportDir)
    }

    fn finish_external_drop(&mut self, drop_pos: Option<egui::Pos2>, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        let target = if self.folder.is_none() {
            Some(DropTarget::DefaultLibrary)
        } else {
            drop_pos.and_then(|pos| self.drop_target_at(pos))
        };
        self.handle_external_drop(target, sources);
    }

    fn handle_external_drop(&mut self, target: Option<DropTarget>, sources: Vec<PathBuf>) {
        let library_mode = self.folder.is_none();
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
            Some(DropTarget::ImportDir(dest)) => {
                let Some(folder) = self.folder.clone() else {
                    self.toast("请先打开文件夹后再拖入文件");
                    return;
                };
                let label = if dest.is_empty() { "根目录".to_string() } else { dest.clone() };
                (folder, dest, label)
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
        if library_mode {
            self.load_folder(folder);
            if self.folder.is_some() {
                if let Some(first) = summary.imported.first() {
                    self.open_file(first);
                }
                self.toast(msg);
            }
            return;
        }
        match core::scan_markdown(&folder) {
            Ok(files) => {
                self.files = files;
                self.toast(msg);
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
                            Some(DropTarget::ImportDir(dir)) if dir.is_empty() => "松开导入到根目录".to_string(),
                            Some(DropTarget::ImportDir(dir)) => format!("松开导入到 {dir}"),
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

    fn open_file(&mut self, rel: &str) {
        let Some(folder) = self.folder.clone() else { return };
        match core::read_markdown(&folder.join(rel)) {
            Ok(text) => {
                self.active_file = Some(rel.to_string());
                self.doc_links = core::extract_links(&text);
                self.doc_image_scheme = core::doc_image_scheme(&folder, rel);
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
        let Some(doc) = self.active_file.clone() else { return };
        let Some(rel) = core::resolve_doc_link(&doc, &href) else { return };
        if self.files.iter().any(|f| f == &rel) {
            self.open_file(&rel);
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
                self.save_due = None;
                self.note_dirty = false;
                self.notes.retain(|n| n.id != note.id);
                self.active_note = None;
                self.note_content.clear();
                self.note_status.clear();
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

    fn topbar(&mut self, ui: &mut Ui, p: &Palette) {
        egui::Panel::top("topbar")
            .exact_size(48.0)
            .frame(egui::Frame::new().fill(p.surface).inner_margin(Margin::symmetric(14, 0)))
            .show_inside(ui, |ui| {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new("MyViewer").size(15.0).color(p.text).strong());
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

                        let path_text = match &self.folder {
                            Some(f) => f.to_string_lossy().into_owned(),
                            None => "尚未打开文件夹".to_string(),
                        };
                        let color = if self.folder.is_some() { p.muted } else { p.faint };
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let label = egui::Label::new(RichText::new(&path_text).size(12.5).color(color))
                                .truncate()
                                .selectable(false);
                            ui.add(label).on_hover_text(&path_text);
                        });
                    });
                });
            });
    }

    fn files_panel(&mut self, ui: &mut Ui, p: &Palette, width: f32) {
        let drag_target = self.drag_preview.as_ref().and_then(|d| d.target.clone());
        let drag_dir = match drag_target.as_ref() {
            Some(DropTarget::ImportDir(dir)) => Some(dir.as_str()),
            _ => None,
        };
        let outline_root = matches!(&drag_target, Some(DropTarget::ImportDir(dir)) if dir.is_empty())
            || matches!(drag_target, Some(DropTarget::DefaultLibrary));
        let mut drop_zones: Vec<DropZone> = Vec::new();
        let mut drop_root_rect: Option<egui::Rect> = None;
        egui::Panel::left("files")
            .exact_size(width)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.surface))
            .show_inside(ui, |ui| {
                let mut close_folder_clicked = false;
                egui::Frame::new()
                    .inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 8 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("文档").size(12.0).color(p.muted));
                            if self.folder.is_some() {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let btn = egui::Button::new(
                                        RichText::new("关闭文件夹").size(12.0).color(p.muted),
                                    )
                                    .frame(false)
                                    .min_size(egui::vec2(0.0, 22.0));
                                    if ui
                                        .add(btn)
                                        .on_hover_text("关闭当前文件夹（不删除磁盘文件）")
                                        .clicked()
                                    {
                                        close_folder_clicked = true;
                                    }
                                });
                            }
                        });
                    });
                if close_folder_clicked {
                    self.close_folder();
                    ui.ctx().request_repaint();
                }

                egui::Frame::new()
                    .inner_margin(Margin { left: 8, right: 8, top: 2, bottom: 10 })
                    .show(ui, |ui| {
                        let h = ui.available_height();
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), h),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                let root_rect = ui.max_rect();
                                drop_root_rect = Some(root_rect);
                                ScrollArea::vertical()
                                    .id_salt("files_list")
                                    .max_height(h)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let mut clicked: Option<String> = None;
                                        if self.folder.is_none() {
                                            ui.add_space(4.0);
                                            ui.label(RichText::new("尚未打开文件夹").size(12.5).color(p.faint));
                                        } else if self.files.is_empty() {
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new("这个文件夹里没有 Markdown 文件")
                                                    .size(12.5)
                                                    .color(p.faint),
                                            );
                                        } else {
                                            let tree = build_file_tree(&self.files);
                                            show_file_tree(
                                                ui,
                                                p,
                                                &tree,
                                                self.active_file.as_deref(),
                                                &mut clicked,
                                                &mut drop_zones,
                                                drag_dir,
                                            );
                                        }
                                        if let Some(rel) = clicked {
                                            self.open_file(&rel);
                                        }
                                    });
                                if outline_root {
                                    ui.painter().rect_stroke(
                                        root_rect.shrink(2.0),
                                        6.0,
                                        Stroke::new(1.5_f32, p.accent),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                            },
                        );
                    });
            });
        self.drop_zones = drop_zones;
        self.drop_root_rect = drop_root_rect;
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
                    });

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
                                } else {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for n in &self.notes {
                                        let active =
                                            self.active_note.as_ref().is_some_and(|a| a.id == n.id);
                                        if note_item(ui, p, n, active).clicked() {
                                            clicked = Some(n.id.clone());
                                        }
                                    }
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
            });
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
        self.topbar(ui, &p);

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
            self.drop_root_rect = None;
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

/// 文件树一行的外部拖入命中区；`dir` 是松手后导入的目标相对目录，空串表示根目录。
#[derive(Debug, Clone, PartialEq)]
struct DropZone {
    rect: egui::Rect,
    dir: String,
}

/// 外部拖入松手后的目标：已打开文件夹时导入到指定相对目录，
/// 未打开文件夹时导入到应用数据目录下的默认文档库。
#[derive(Debug, Clone, PartialEq, Eq)]
enum DropTarget {
    ImportDir(String),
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

fn drop_target_at(
    pos: egui::Pos2,
    zones: &[DropZone],
    root_rect: Option<egui::Rect>,
) -> Option<String> {
    for zone in zones {
        if zone.rect.expand2(egui::vec2(0.0, 1.0)).contains(pos) {
            return Some(zone.dir.clone());
        }
    }
    root_rect.filter(|r| r.contains(pos)).map(|_| String::new())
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
    let title: Vec<u16> = "MyViewer".encode_utf16().chain(std::iter::once(0)).collect();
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

fn show_file_tree(
    ui: &mut Ui,
    p: &Palette,
    nodes: &[FileNode],
    active_file: Option<&str>,
    clicked: &mut Option<String>,
    zones: &mut Vec<DropZone>,
    drag_target: Option<&str>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for node in nodes {
        match node {
            FileNode::File { name, rel } => {
                let active = active_file == Some(rel.as_str());
                let resp = list_item(ui, p, name, active, Some(rel), 0.0);
                zones.push(DropZone {
                    rect: resp.rect,
                    dir: parent_rel_dir(rel).to_string(),
                });
                if resp.clicked() {
                    *clicked = Some(rel.clone());
                }
            }
            FileNode::Dir { name, path, children } => {
                let target = drag_target == Some(path.as_str());
                let color = if target { p.accent } else { p.muted };
                let row_width = ui.available_width();
                let response = egui::CollapsingHeader::new(RichText::new(name).size(12.0).color(color))
                    .id_salt(("dir", path.as_str()))
                    .default_open(true)
                    .show(ui, |ui| {
                        show_file_tree(
                            ui,
                            p,
                            children,
                            active_file,
                            clicked,
                            zones,
                            drag_target,
                        );
                    });
                let rect = response.header_response.rect;
                // 折叠头只占文字宽度，拖入命中与高亮下划线按整行计算
                let row_rect = egui::Rect::from_min_size(rect.min, egui::vec2(row_width, rect.height()));
                zones.push(DropZone {
                    rect: row_rect,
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

fn note_item(ui: &mut Ui, p: &Palette, note: &NoteMeta, active: bool) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 28.0), Sense::click());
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
    resp.on_hover_text(&note.title)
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
        MyViewer {
            notes_dir: Some(notes_dir),
            settings: Settings::default(),
            notes_width_dirty: false,
            notes_drag: None,
            theme: Theme::Light,
            applied_theme: Some(Theme::Light),
            image_loader: Arc::new(ImageLoader::default()),
            folder: None,
            files: Vec::new(),
            active_file: None,
            doc_markdown: String::new(),
            doc_links: Vec::new(),
            doc_image_scheme: String::new(),
            reader_hint: String::new(),
            doc_cache: CommonMarkCache::default(),
            notes: Vec::new(),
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
            drop_root_rect: None,
            drag_preview: None,
            toast: None,
        }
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
        app.active_file = Some("guide/reading.md".into());
        app.doc_markdown = "# 标题".into();
        app.doc_links = vec!["notes.md".into()];
        app.doc_image_scheme = "file:///tmp/".into();
        app.reader_hint = "旧提示".into();

        app.close_file();

        assert!(app.active_file.is_none());
        assert!(app.doc_markdown.is_empty());
        assert!(app.doc_links.is_empty());
        assert!(app.doc_image_scheme.is_empty());
        assert_eq!(app.reader_hint, "从左侧选择一篇文档开始阅读。");
    }

    #[test]
    fn close_folder_clears_folder_and_reader_state() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        app.folder = Some(tmp.path().to_path_buf());
        app.files = vec!["guide/reading.md".into()];
        app.active_file = Some("guide/reading.md".into());
        app.doc_markdown = "# 标题".into();
        app.doc_links = vec!["notes.md".into()];
        app.doc_image_scheme = "file:///tmp/".into();
        app.reader_hint = "旧提示".into();
        app.settings.last_folder = Some("D:/docs".into());
        let mut saved: Option<Settings> = None;

        app.close_folder_with(|s| {
            saved = Some(s.clone());
            Ok(())
        });

        assert!(app.folder.is_none());
        assert!(app.files.is_empty());
        assert!(app.active_file.is_none());
        assert!(app.doc_markdown.is_empty());
        assert!(app.doc_links.is_empty());
        assert!(app.doc_image_scheme.is_empty());
        assert_eq!(
            app.reader_hint,
            "打开一个本地 Markdown 文件夹，从左侧选择文档开始阅读。"
        );
        assert_eq!(app.settings.last_folder, None);
        assert_eq!(saved.expect("应保存设置").last_folder, None);
    }

    #[test]
    fn drop_target_hits_rows_then_root() {
        let zone = |y: f32, dir: &str| DropZone {
            rect: egui::Rect::from_min_max(egui::pos2(0.0, y), egui::pos2(200.0, y + 20.0)),
            dir: dir.into(),
        };
        let zones = vec![zone(10.0, "guide"), zone(32.0, "guide/advanced")];
        let root = Some(egui::Rect::from_min_max(
            egui::pos2(0.0, 0.0),
            egui::pos2(220.0, 300.0),
        ));
        assert_eq!(
            drop_target_at(egui::pos2(50.0, 20.0), &zones, root),
            Some("guide".into())
        );
        assert_eq!(
            drop_target_at(egui::pos2(50.0, 42.0), &zones, root),
            Some("guide/advanced".into())
        );
        assert_eq!(
            drop_target_at(egui::pos2(50.0, 150.0), &zones, root),
            Some(String::new())
        );
        assert_eq!(
            drop_target_at(egui::pos2(300.0, 150.0), &zones, root),
            None
        );
        assert_eq!(drop_target_at(egui::pos2(50.0, 150.0), &zones, None), None);
        assert_eq!(parent_rel_dir("guide/advanced/x.md"), "guide/advanced");
        assert_eq!(parent_rel_dir("README.md"), "");
    }

    #[test]
    fn no_folder_drop_targets_default_library() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = test_app(tmp.path().to_path_buf());
        assert!(app.folder.is_none());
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
        app.folder = Some(tmp.path().to_path_buf());
        assert_eq!(app.drop_target_at(egui::pos2(50.0, 150.0)), None);
        app.settings.show_files = true;
        app.drop_root_rect = Some(egui::Rect::from_min_max(
            egui::pos2(0.0, 0.0),
            egui::pos2(200.0, 300.0),
        ));
        assert_eq!(
            app.drop_target_at(egui::pos2(50.0, 150.0)),
            Some(DropTarget::ImportDir(String::new()))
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
}
