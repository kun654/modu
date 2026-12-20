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
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            for (dir, items) in group_files(&self.files) {
                                                if dir.is_empty() {
                                                    for rel in &items {
                                                        let active = self.active_file.as_deref() == Some(rel.as_str());
                                                        if list_item(ui, p, basename(rel), active, Some(rel), 0.0).clicked() {
                                                            clicked = Some(rel.clone());
                                                        }
                                                    }
                                                } else {
                                                    let header = RichText::new(format!("{dir}  ({})", items.len()))
                                                        .size(12.0)
                                                        .color(p.muted);
                                                    egui::CollapsingHeader::new(header)
                                                        .id_salt(("dir", dir.as_str()))
                                                        .default_open(true)
                                                        .show(ui, |ui| {
                                                            ui.spacing_mut().item_spacing.y = 2.0;
                                                            for rel in &items {
                                                                let active =
                                                                    self.active_file.as_deref() == Some(rel.as_str());
                                                                if list_item(ui, p, basename(rel), active, Some(rel), 0.0)
                                                                    .clicked()
                                                                {
                                                                    clicked = Some(rel.clone());
                                                                }
                                                            }
                                                        });
                                                }
                                            }
                                        }
                                        if let Some(rel) = clicked {
                                            self.open_file(&rel);
                                        }
                                    });
                            },
                        );
                    });
            });
    }

    fn reader_panel(&mut self, ui: &mut Ui, p: &Palette, narrow: bool) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.surface))
            .show_inside(ui, |ui| {
                let Some(rel) = self.active_file.clone() else {
                    self.empty_reader(ui, p);
                    return;
                };

                let header_pad: i8 = if narrow { 26 } else { 36 };
                egui::Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin { left: header_pad, right: header_pad, top: 8, bottom: 8 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let label = egui::Label::new(RichText::new(&rel).size(12.0).color(p.faint))
                            .truncate()
                            .selectable(false);
                        ui.add(label).on_hover_text(&rel);
                    });
                let y = ui.cursor().top() + 0.5;
                ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0_f32, p.border));

                let pad_x: f32 = if narrow { 26.0 } else { 40.0 };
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
                                let inner_w = (outer_w - 2.0 * pad_x).max(200.0);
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

    fn notes_panel(&mut self, ui: &mut Ui, p: &Palette, width: f32) {
        egui::Panel::right("notes")
            .exact_size(width)
            .resizable(false)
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
            });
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

        if self.active_note.is_some()
            && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S))
        {
            self.flush_note_save();
        }

        let p = palette(self.theme);
        let narrow = ctx.content_rect().width() < 1100.0;
        let (left_w, right_w) = if narrow { (210.0, 300.0) } else { (250.0, 340.0) };

        self.topbar(ui, &p);
        self.files_panel(ui, &p, left_w);
        self.notes_panel(ui, &p, right_w);
        self.reader_panel(ui, &p, narrow);

        self.confirm_modal(&ctx, &p);
        self.toast_overlay(&ctx, &p);
    }

    fn on_exit(&mut self, _ctx: &egui::Context) {
        // 关闭窗口前把防抖中的笔记落盘，避免丢失最后几个字
        self.flush_note_save();
    }
}

// ---------- 纯函数与小部件 ----------

fn basename(rel: &str) -> &str {
    match rel.rfind('/') {
        Some(i) => &rel[i + 1..],
        None => rel,
    }
}

/// 按所在目录分组：根目录文件在最前，其余目录按名称排序（与 Tauri 版一致）。
fn group_files(files: &[String]) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for rel in files {
        let dir = match rel.rfind('/') {
            Some(i) => &rel[..i],
            None => "",
        };
        match groups.iter_mut().find(|(d, _)| d == dir) {
            Some((_, items)) => items.push(rel.clone()),
            None => groups.push((dir.to_string(), vec![rel.clone()])),
        }
    }
    groups.sort_by(|a, b| match (a.0.is_empty(), b.0.is_empty()) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)),
    });
    groups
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
}
