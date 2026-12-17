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
                // Both dark-theme fills are light, so white text would fail
                // contrast; pick the text colour from the fill's luminance.
                let text_color = if fill.r() as u32 + fill.g() as u32 + fill.b() as u32 > 3 * 150 {
                    egui::Color32::from_rgb(0x10, 0x14, 0x10)
                } else {
                    egui::Color32::WHITE
                };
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
