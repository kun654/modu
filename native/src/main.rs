// 发布版不额外弹出控制台窗口（调试版保留，便于查看日志）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod core;
mod image_loader;
mod theme;

use std::sync::Arc;

/// 嵌入子集化的中文字体（GB2312 + ASCII + 常用标点/符号，约 1.9MB）。
/// 全量 CJK 字体有 8~16MB，加载进内存的代价约为字体的 2.4 倍，因此只带子集。
/// 字体为 Noto Sans SC（SIL Open Font License 1.1，见 assets/fonts/OFL.txt）。
const FONT_OTF: &[u8] = include_bytes!("../assets/fonts/NotoSansSC-Regular-subset.otf");
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "cjk".to_owned(),
        Arc::new(egui::FontData::from_static(FONT_OTF)),
    );
    // 界面文字优先用 Noto Sans SC（中英文风格统一）；等宽字体保留默认等宽字形，中文回退到 Noto
    fonts
        .families
        .get_mut(&egui::FontFamily::Proportional)
        .expect("默认字体族缺失")
        .insert(0, "cjk".to_owned());
    fonts
        .families
        .get_mut(&egui::FontFamily::Monospace)
        .expect("默认字体族缺失")
        .push("cjk".to_owned());
    ctx.set_fonts(fonts);
}

fn load_icon() -> Option<Arc<egui::IconData>> {
    let image = image::load_from_memory(ICON_PNG).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    Some(Arc::new(egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    }))
}

fn main() {
    let config = egui_software_backend::SoftwareBackendAppConfiguration::new()
        .title(Some("小MD XiaoMD".to_owned()))
        .app_id(Some("com.myviewer.app".to_owned()))
        .inner_size(Some(egui::vec2(1260.0, 820.0)))
        .min_inner_size(Some(egui::vec2(900.0, 600.0)))
        .icon(load_icon());
    egui_software_backend::run_app_with_software_backend(config, move |ctx| {
        install_fonts(&ctx);
        app::MyViewer::new(&ctx)
    })
    .expect("启动 小MD XiaoMD 失败");
}
