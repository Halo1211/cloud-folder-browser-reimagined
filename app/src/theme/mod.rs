//! WinForms palette and egui styling.
//!
//! Colors mirror `app/src/styles.css`, which in turn mirrors the WinForms
//! `Theming/AppTheme.cs` palette.

use egui::{Color32, FontFamily, FontId, Stroke, TextStyle, Visuals};

pub mod fonts;

pub use crate::model::ThemeMode;

/// Every color the shell uses, in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub window: Color32,
    pub surface: Color32,
    pub surface_raised: Color32,
    pub border: Color32,
    pub frame_border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub selection: Color32,
    pub input: Color32,
    pub accent_text: Color32,
}

const fn rgb(value: u32) -> Color32 {
    Color32::from_rgb(
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
    )
}

/// Light palette (`styles.css` default theme).
pub const LIGHT: Palette = Palette {
    window: rgb(0xf6f5f1),
    surface: rgb(0xffffff),
    surface_raised: rgb(0xf1efea),
    border: rgb(0xd3cfc6),
    frame_border: rgb(0x8d8d8d),
    text: rgb(0x25231f),
    muted: rgb(0x69655d),
    accent: rgb(0x9a5b13),
    accent_hover: rgb(0x7c460b),
    danger: rgb(0xb42318),
    success: rgb(0x287a4b),
    selection: rgb(0xf4e6d0),
    input: rgb(0xffffff),
    accent_text: rgb(0xffffff),
};

/// Dark palette (`styles.css` dark theme).
pub const DARK: Palette = Palette {
    window: rgb(0x171714),
    surface: rgb(0x20201d),
    surface_raised: rgb(0x2a2925),
    border: rgb(0x3e3c36),
    frame_border: rgb(0x646464),
    text: rgb(0xf3f1eb),
    muted: rgb(0xaba69c),
    accent: rgb(0xd6a15b),
    accent_hover: rgb(0xe5b879),
    danger: rgb(0xe85b50),
    success: rgb(0x5cb87e),
    selection: rgb(0x453825),
    input: rgb(0x191916),
    accent_text: rgb(0x071922),
};

pub fn palette(dark: bool) -> Palette {
    if dark { DARK } else { LIGHT }
}

/// Applies the palette for the requested mode to the whole context.
///
/// Both light and dark visuals are installed so switching the preference
/// (including following the OS) takes effect without rebuilding styles.
pub fn apply(ctx: &egui::Context, mode: ThemeMode) {
    ctx.set_visuals_of(egui::Theme::Light, visuals(LIGHT, false));
    ctx.set_visuals_of(egui::Theme::Dark, visuals(DARK, true));
    let preference = match mode {
        ThemeMode::System => egui::ThemePreference::System,
        ThemeMode::Light => egui::ThemePreference::Light,
        ThemeMode::Dark => egui::ThemePreference::Dark,
    };
    ctx.set_theme(preference);
    apply_style(ctx);
}

fn apply_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        use TextStyle::{Body, Button, Heading, Monospace, Small};
        style
            .text_styles
            .insert(Heading, FontId::new(17.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(Body, FontId::new(13.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(Button, FontId::new(13.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(Small, FontId::new(11.5, FontFamily::Proportional));
        style
            .text_styles
            .insert(Monospace, FontId::new(12.5, FontFamily::Monospace));
        style.spacing.item_spacing = egui::vec2(6.0, 4.0);
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.spacing.interact_size.y = 22.0;
        style.spacing.menu_margin = egui::Margin::same(4);
    });
}

fn visuals(p: Palette, dark: bool) -> Visuals {
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.dark_mode = dark;
    v.panel_fill = p.window;
    v.window_fill = p.window;
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.extreme_bg_color = p.input;
    v.faint_bg_color = p.surface_raised;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.weak_bg_fill = p.surface;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.bg_fill = p.surface_raised;
    v.widgets.inactive.weak_bg_fill = p.surface_raised;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    // Form controls (text edit, combo, drag value) draw their frame with
    // this stroke; the WinForms FixedSingle border is `--frame-border`.
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.frame_border);
    v.widgets.hovered.bg_fill = p.selection;
    v.widgets.hovered.weak_bg_fill = p.selection;
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.accent_hover);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.accent);
    v.widgets.active.bg_fill = p.accent;
    v.widgets.active.weak_bg_fill = p.accent;
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.accent_text);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    // The WinForms theme rounds buttons, fields and dialogs (6-8 px in the old
    // stylesheet); egui's default is a 2 px radius.
    for widget in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::same(6);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::{DARK, LIGHT, palette};

    #[test]
    fn light_palette_matches_the_winforms_theme() {
        assert_eq!(LIGHT.window, egui::Color32::from_rgb(0xf6, 0xf5, 0xf1));
        assert_eq!(LIGHT.accent, egui::Color32::from_rgb(0x9a, 0x5b, 0x13));
        assert_eq!(LIGHT.text, egui::Color32::from_rgb(0x25, 0x23, 0x1f));
        assert_eq!(palette(false), LIGHT);
    }

    #[test]
    fn dark_palette_matches_the_winforms_theme() {
        assert_eq!(DARK.window, egui::Color32::from_rgb(0x17, 0x17, 0x14));
        assert_eq!(DARK.accent, egui::Color32::from_rgb(0xd6, 0xa1, 0x5b));
        assert_eq!(palette(true), DARK);
    }
}
