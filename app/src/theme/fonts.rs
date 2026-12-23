//! Font loading: Segoe UI from the host Windows installation when present,
//! egui's bundled defaults otherwise.

use std::sync::Arc;

/// Named family for the semibold face of the shell font.
pub const SEMIBOLD: &str = "semibold";

/// The semibold family; bound by [`install_fonts`] in every context.
pub fn semibold_family() -> egui::FontFamily {
    egui::FontFamily::Name(SEMIBOLD.into())
}

/// Installs the shell font. Segoe UI is the WinForms font, but it may not be
/// redistributable, so it is only read from the system at runtime.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(bytes) = read_font("segoeui.ttf") {
        fonts.font_data.insert(
            "segoe-ui".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        bind_segoe_ui(&mut fonts);
    }
    // WinForms uses Segoe UI Semibold for titles and the compare buttons. The
    // family is always bound so named-family text never hits an unbound font;
    // without the face it falls back to the regular family list.
    let fallback = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut semibold = fallback;
    if let Some(bytes) = read_font("seguisb.ttf").or_else(|| read_font("segoeuib.ttf")) {
        fonts.font_data.insert(
            "segoe-ui-semibold".to_owned(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        semibold.insert(0, "segoe-ui-semibold".to_owned());
    }
    fonts
        .families
        .insert(egui::FontFamily::Name(SEMIBOLD.into()), semibold);
    ctx.set_fonts(fonts);
}

fn read_font(name: &str) -> Option<Vec<u8>> {
    let windows = std::env::var_os("WINDIR")?;
    let path = std::path::Path::new(&windows).join("Fonts").join(name);
    std::fs::read(path).ok()
}

/// Segoe UI is the shell font, but it is proportional: it may only fill
/// missing glyphs in the monospace family, never head it.
fn bind_segoe_ui(fonts: &mut egui::FontDefinitions) {
    if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        list.insert(0, "segoe-ui".to_owned());
    }
    if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        list.push("segoe-ui".to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::bind_segoe_ui;

    #[test]
    fn segoe_ui_does_not_replace_the_monospace_face() {
        let mut fonts = egui::FontDefinitions::default();
        bind_segoe_ui(&mut fonts);
        assert_ne!(
            fonts.families[&egui::FontFamily::Monospace]
                .first()
                .map(String::as_str),
            Some("segoe-ui")
        );
        assert_eq!(
            fonts.families[&egui::FontFamily::Proportional]
                .first()
                .map(String::as_str),
            Some("segoe-ui")
        );
    }
}
