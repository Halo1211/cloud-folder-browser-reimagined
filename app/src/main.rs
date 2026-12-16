#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Cloud Folder Browser Reimagined")
        .with_inner_size([1000.0, 625.0])
        .with_min_inner_size([900.0, 560.0]);
    if let Some(icon) = cfb_app::app::App::icon_data() {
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
