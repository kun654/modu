//! 主题配色与 egui 样式：沿用原界面（styles.css）的浅色 / 深色调色板。

use egui::{Color32, FontFamily, FontId, Stroke, TextStyle, Theme, Visuals};

#[derive(Clone, Copy)]
pub struct Palette {
    pub surface: Color32,
    pub surface_2: Color32,
    pub surface_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub danger: Color32,
    pub code_bg: Color32,
    pub on_accent: Color32,
}

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Light => Palette {
            surface: rgb(0xffffff),
            surface_2: rgb(0xeef1f4),
            surface_hover: rgb(0xe9edf1),
            border: rgb(0xe1e5ea),
            text: rgb(0x1f2328),
            muted: rgb(0x59636e),
            faint: rgb(0x8b949e),
            accent: rgb(0x2f6feb),
            accent_soft: rgb(0xe7effd),
            danger: rgb(0xcf222e),
            code_bg: rgb(0xf5f6f8),
            on_accent: Color32::WHITE,
        },
        Theme::Dark => Palette {
            surface: rgb(0x191d23),
            surface_2: rgb(0x222831),
            surface_hover: rgb(0x2a313c),
            border: rgb(0x2c333e),
            text: rgb(0xe6edf3),
            muted: rgb(0x9aa4b2),
            faint: rgb(0x6e7781),
            accent: rgb(0x6aa5ff),
            accent_soft: rgb(0x1d2c44),
            danger: rgb(0xff7b72),
            code_bg: rgb(0x14181e),
            on_accent: Color32::WHITE,
        },
    }
}

pub fn style_for(theme: Theme) -> egui::Style {
    let p = palette(theme);
    let dark = theme == Theme::Dark;
    let mut style = egui::Style::default();
    let v: &mut Visuals = &mut style.visuals;
    *v = if dark { Visuals::dark() } else { Visuals::light() };

    v.dark_mode = dark;
    v.panel_fill = p.surface;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.window_corner_radius = 10.into();
    v.menu_corner_radius = 8.into();
    v.extreme_bg_color = p.code_bg;
    v.faint_bg_color = p.surface_2;
    v.code_bg_color = p.code_bg;
    v.hyperlink_color = p.accent;
    v.weak_text_color = Some(p.muted);
    v.error_fg_color = p.danger;
    v.warn_fg_color = if dark { rgb(0xd29922) } else { rgb(0x9a6700) };
    v.indent_has_left_vline = false;
    v.collapsing_header_frame = false;

    let radius = egui::CornerRadius::same(6);
    v.widgets.noninteractive = egui::style::WidgetVisuals {
        bg_fill: p.surface,
        weak_bg_fill: p.surface,
        bg_stroke: Stroke::new(1.0_f32, p.border),
        corner_radius: egui::CornerRadius::same(8),
        fg_stroke: Stroke::new(1.0_f32, p.text),
        expansion: 0.0,
    };
    v.widgets.inactive = egui::style::WidgetVisuals {
        bg_fill: p.surface,
        weak_bg_fill: p.surface,
        bg_stroke: Stroke::new(1.0_f32, p.border),
        corner_radius: radius,
        fg_stroke: Stroke::new(1.0_f32, p.text),
        expansion: 0.0,
    };
    v.widgets.hovered = egui::style::WidgetVisuals {
        bg_fill: p.surface_hover,
        weak_bg_fill: p.surface_hover,
        bg_stroke: Stroke::new(1.0_f32, p.border),
        corner_radius: radius,
        fg_stroke: Stroke::new(1.0_f32, p.text),
        expansion: 0.0,
    };
    v.widgets.active = egui::style::WidgetVisuals {
        bg_fill: p.accent_soft,
        weak_bg_fill: p.accent_soft,
        bg_stroke: Stroke::new(1.0_f32, p.accent),
        corner_radius: radius,
        fg_stroke: Stroke::new(1.0_f32, p.text),
        expansion: 0.0,
    };
    v.widgets.open = egui::style::WidgetVisuals {
        bg_fill: p.surface_2,
        weak_bg_fill: p.surface_2,
        bg_stroke: Stroke::new(1.0_f32, p.border),
        corner_radius: radius,
        fg_stroke: Stroke::new(1.0_f32, p.text),
        expansion: 0.0,
    };

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 26.0;
    style.spacing.indent = 16.0;

    style.text_styles = [
        (TextStyle::Heading, FontId::new(28.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(15.5, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
    ]
    .into();

    style
}

/// 笔记预览区使用比正文更小的字号（原 CSS：13.5px / 标题 22px / 代码 12px）。
pub fn apply_note_preview_text_styles(ui: &mut egui::Ui) {
    let styles = &mut ui.style_mut().text_styles;
    styles.insert(TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional));
    styles.insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
    styles.insert(TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace));
    styles.insert(TextStyle::Button, FontId::new(12.0, FontFamily::Proportional));
    styles.insert(TextStyle::Small, FontId::new(11.0, FontFamily::Proportional));
}
