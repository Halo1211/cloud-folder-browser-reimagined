#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Cloud Folder Browser Reimagined")
        .with_inner_size([1000.0, 625.0])
        .with_min_inner_size([900.0, 560.0]);
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        centered: true,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Cloud Folder Browser",
        options,
        Box::new(|cc| Ok(Box::new(cfb_app::app::App::new(cc)))),
    )
}

/// Window icon from the same 32x32 asset the WinForms app used.
fn load_icon() -> Option<egui::IconData> {
    let image = image::load_from_memory(include_bytes!("../assets/icon-32.png")).ok()?;
    let image = image.into_rgba8();
    Some(egui::IconData {
        rgba: image.as_raw().clone(),
        width: image.width(),
        height: image.height(),
    })
}
