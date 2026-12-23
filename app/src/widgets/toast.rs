//! Bottom-right transient messages.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Order, RichText};

use crate::theme::Palette;

const TOAST_LIFETIME: Duration = Duration::from_secs(6);

pub struct Toast {
    pub message: String,
    pub error: bool,
    pub created: Instant,
}

impl Toast {
    pub fn new(message: impl Into<String>, error: bool) -> Self {
        Self {
            message: message.into(),
            error,
            created: Instant::now(),
        }
    }
}

pub fn show(ctx: &egui::Context, toasts: &mut Vec<Toast>, p: &Palette) {
    toasts.retain(|toast| toast.created.elapsed() < TOAST_LIFETIME);
    if toasts.is_empty() {
        return;
    }
    ctx.request_repaint_after(Duration::from_millis(500));
    egui::Area::new(egui::Id::new("toasts"))
        .anchor(Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
        .order(Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            for toast in toasts.iter() {
                let fill = if toast.error { p.danger } else { p.success };
                let text_color = toast_text_color(fill);
                // The icon keeps the meaning readable without colour.
                let icon = if toast.error { "!" } else { "✓" };
                egui::Frame::new()
                    .fill(fill)
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon).strong().color(text_color));
                            ui.label(RichText::new(&toast.message).color(text_color));
                        });
                    });
            }
        });
}

fn relative_luminance(color: egui::Color32) -> f32 {
    let channel = |value: u8| {
        let value = value as f32 / 255.0;
        if value <= 0.039_28 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

fn contrast_ratio(first: egui::Color32, second: egui::Color32) -> f32 {
    let (first, second) = (relative_luminance(first), relative_luminance(second));
    let (lighter, darker) = if first > second {
        (first, second)
    } else {
        (second, first)
    };
    (lighter + 0.05) / (darker + 0.05)
}

/// Picks the text colour with the better WCAG contrast against the fill.
fn toast_text_color(fill: egui::Color32) -> egui::Color32 {
    let dark = egui::Color32::from_rgb(0x10, 0x14, 0x10);
    let light = egui::Color32::WHITE;
    if contrast_ratio(fill, dark) >= contrast_ratio(fill, light) {
        dark
    } else {
        light
    }
}

#[cfg(test)]
mod tests {
    use super::{contrast_ratio, toast_text_color};
    use crate::theme::{DARK, LIGHT};

    #[test]
    fn toast_text_stays_readable_on_every_palette_fill() {
        for palette in [LIGHT, DARK] {
            for fill in [palette.success, palette.danger] {
                let text = toast_text_color(fill);
                let contrast = contrast_ratio(fill, text);
                assert!(contrast >= 4.5, "contrast {contrast} for {fill:?}");
            }
        }
    }
}
