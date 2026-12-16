//! Font loading: Segoe UI from the host Windows installation when present,
//! egui's bundled defaults otherwise.

use std::sync::Arc;

/// Installs the shell font. Segoe UI is the WinForms font, but it may not be
/// redistributable, so it is only read from the system at runtime.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(bytes) = read_segoe_ui() {
        fonts.font_data.insert(
            "segoe-ui".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            if let Some(list) = fonts.families.get_mut(&family) {
                list.insert(0, "segoe-ui".to_owned());
            }
        }
    }
    ctx.set_fonts(fonts);
}

fn read_segoe_ui() -> Option<Vec<u8>> {
    let windows = std::env::var_os("WINDIR")?;
    let path = std::path::Path::new(&windows)
        .join("Fonts")
        .join("segoeui.ttf");
    std::fs::read(path).ok()
}
